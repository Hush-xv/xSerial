//! Reasonix-Desktop `window_motion.rs` adapted for xSerial.
//!
//! In-place window fades on minimize/restore instead of abrupt system zoom
//! animations. Temporary `WS_EX_LAYERED` exists only while a fade is running,
//! and DWM transitions are suppressed only around fades so maximize/snap keep
//! native system animations.
#[cfg(windows)]
mod native {
    use super::super::subclass;
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        KillTimer, LWA_ALPHA, PostMessageW, SC_MINIMIZE, SC_RESTORE, STYLESTRUCT, SW_HIDE,
        SW_MINIMIZE, SW_RESTORE, SW_SHOWNA, SendMessageW, SetLayeredWindowAttributes,
        SetWindowLongPtrW, ShowWindow, WM_APP, WM_NCDESTROY, WM_STYLECHANGED, WM_STYLECHANGING,
        WM_SYSCOMMAND, WM_TIMER, WM_WINDOWPOSCHANGED, WS_EX_LAYERED,
    };

    const SUBCLASS: usize = 0x46414445;
    const FRAME: u32 = WM_APP + 0x46;
    const REQUEST: u32 = WM_APP + 0x47;
    const GUARD: usize = SUBCLASS;
    static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
    static LEAVING: AtomicBool = AtomicBool::new(false);
    static CHANGING: AtomicUsize = AtomicUsize::new(0);
    static ENABLED: AtomicBool = AtomicBool::new(false);

    /// Whether a visibility change is under way; position notifications in the
    /// middle of one are not the final state.
    pub fn changing_visibility() -> bool {
        CHANGING.load(Ordering::Relaxed) != 0
    }

    struct VisibilityChange;

    impl Drop for VisibilityChange {
        fn drop(&mut self) {
            CHANGING.fetch_sub(1, Ordering::Relaxed);
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Target {
        Shown,
        Hidden,
        Minimized,
    }

    #[derive(Clone, Copy)]
    struct Fade {
        start: Option<Instant>,
        from: u8,
        target: Target,
        duration: Duration,
    }

    impl Fade {
        fn new(from: u8, target: Target) -> Self {
            let distance = if target == Target::Shown {
                255 - from
            } else {
                from
            };
            let full_ms = if target == Target::Shown {
                180.0
            } else {
                140.0
            };
            Self {
                start: None,
                from,
                target,
                duration: Duration::from_secs_f64(full_ms * f64::from(distance) / 255_000.0),
            }
        }

        fn sample(&mut self, now: Instant) -> (u8, bool) {
            let elapsed = now.saturating_duration_since(*self.start.get_or_insert(now));
            if elapsed >= self.duration {
                return (if self.target == Target::Shown { 255 } else { 0 }, true);
            }
            let progress = elapsed.as_secs_f64() / self.duration.as_secs_f64();
            let opacity = if self.target == Target::Shown {
                f64::from(self.from) + f64::from(255 - self.from) * (1.0 - (1.0 - progress).powi(3))
            } else {
                f64::from(self.from) * (1.0 - progress * progress)
            };
            (opacity.round() as u8, false)
        }
    }

    #[derive(Default)]
    struct Ticker {
        stopped: AtomicBool,
        pending: AtomicBool,
    }

    struct Motion {
        id: usize,
        enabled: Cell<bool>,
        fade: Cell<Option<Fade>>,
        layered: Cell<bool>,
        opacity: Cell<u8>,
        shown: Cell<bool>,
        suppressed: Cell<bool>,
        destroyed: Cell<bool>,
        ticker: RefCell<Option<Arc<Ticker>>>,
        changed: fn(HWND),
    }

    unsafe fn pin_motion(data: usize) -> Option<Rc<Motion>> {
        let ptr = data as *const Motion;
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `data` holds an `Rc<Motion>` installed by `install` and kept
        // alive until `WM_NCDESTROY` removes the subclass. Incrementing the
        // strong count pins `Motion` across any re-entrant Win32 dispatch.
        unsafe {
            Rc::increment_strong_count(ptr);
            Some(Rc::from_raw(ptr))
        }
    }

    impl Motion {
        fn sync_transitions(&self, hwnd: HWND) {
            let suppress = self.enabled.get() && (self.fade.get().is_some() || !shown(hwnd));
            if self.suppressed.replace(suppress) != suppress {
                suppress_native_transitions(hwnd, suppress);
            }
        }

        fn set_enabled(&self, hwnd: HWND, enabled: bool) {
            if self.enabled.replace(enabled) == enabled {
                return;
            }
            if !enabled {
                if let Some(fade) = self.fade.get() {
                    self.finish(hwnd, fade.target);
                } else {
                    self.stop_clock();
                    self.opaque(hwnd);
                }
            }
            self.sync_transitions(hwnd);
        }

        fn change(&self, hwnd: HWND, target: Target) {
            CHANGING.fetch_add(1, Ordering::Relaxed);
            let guard = VisibilityChange;
            apply(hwnd, target);
            drop(guard);
            if !changing_visibility() {
                self.shown.set(shown(hwnd));
                (self.changed)(hwnd);
            }
        }

        fn alpha(&self, hwnd: HWND, alpha: u8) -> bool {
            unsafe {
                if !self.layered.get() {
                    let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    if style & WS_EX_LAYERED.0 as isize != 0 {
                        return false;
                    }
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
                    self.layered.set(true);
                }
                self.opacity.set(alpha);
                SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA).is_ok()
            }
        }

        fn opaque(&self, hwnd: HWND) {
            if self.layered.replace(false) {
                unsafe {
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                    let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style & !(WS_EX_LAYERED.0 as isize));
                }
            }
        }

        fn stop_clock(&self) {
            if let Some(ticker) = self.ticker.borrow_mut().take() {
                ticker.stopped.store(true, Ordering::Release);
            }
        }

        fn finish(&self, hwnd: HWND, target: Target) {
            self.fade.set(None);
            LEAVING.store(false, Ordering::Relaxed);
            self.stop_clock();
            if target != Target::Shown {
                self.change(hwnd, target);
            }
            self.opaque(hwnd);
            self.sync_transitions(hwnd);
        }

        fn start_clock(&self, hwnd: HWND) -> bool {
            if self.ticker.borrow().is_some() {
                return true;
            }
            let ticker = Arc::new(Ticker::default());
            let clock = ticker.clone();
            let handle = hwnd.0 as usize;
            let id = self.id;
            let spawned = std::thread::Builder::new()
                .name("xserial-window-fade".into())
                .spawn(move || {
                    while !clock.stopped.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(4));
                        if clock.stopped.load(Ordering::Acquire) {
                            break;
                        }
                        if !clock.pending.swap(true, Ordering::AcqRel)
                            && unsafe {
                                PostMessageW(Some(HWND(handle as _)), FRAME, WPARAM(id), LPARAM(0))
                            }
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            if spawned.is_err() {
                return false;
            }
            *self.ticker.borrow_mut() = Some(ticker);
            true
        }

        fn request(&self, hwnd: HWND, target: Target) {
            let previous = self.fade.get();
            if previous.is_some_and(|fade| fade.target == target) {
                return;
            }
            let shown = shown(hwnd);
            if !self.enabled.get() || (!shown && target != Target::Shown) {
                self.finish(hwnd, target);
                if target == Target::Shown {
                    self.change(hwnd, target);
                    self.sync_transitions(hwnd);
                }
                return;
            }
            if previous.is_none() && shown && target == Target::Shown {
                return;
            }
            let from = if previous.is_some() {
                self.opacity.get()
            } else if shown {
                255
            } else {
                0
            };
            if !self.alpha(hwnd, from) {
                self.finish(hwnd, target);
                self.change(hwnd, target);
                self.sync_transitions(hwnd);
                return;
            }
            self.fade.set(Some(Fade::new(from, target)));
            self.sync_transitions(hwnd);
            LEAVING.store(target != Target::Shown, Ordering::Relaxed);
            if target == Target::Shown && !shown {
                self.change(hwnd, target);
            }
            if !self.start_clock(hwnd) {
                self.finish(hwnd, target);
            }
        }
    }

    fn shown(hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
    }

    fn apply(hwnd: HWND, target: Target) {
        unsafe {
            let command = match target {
                Target::Shown if IsIconic(hwnd).as_bool() => SW_RESTORE,
                Target::Shown => SW_SHOWNA,
                Target::Hidden => SW_HIDE,
                Target::Minimized => SW_MINIMIZE,
            };
            let _ = ShowWindow(hwnd, command);
        }
    }

    fn hwnd_of(w: &Window) -> Option<HWND> {
        if let Ok(handle) = HasWindowHandle::window_handle(w)
            && let RawWindowHandle::Win32(raw) = handle.as_raw()
        {
            return Some(HWND(raw.hwnd.get() as *mut _));
        }
        None
    }

    // Let Windows coalesce a discrete layout change with the next pending
    // WM_PAINT. Never draw inside an entity update or cancel the GPUI clock.
    pub fn request_layout_paint(w: &Window) {
        // A visible window can lose focus during a layout change. Its
        // background frame clock may be slower, but the new layout is visible.
        if w.is_visible() && let Some(hwnd) = hwnd_of(w) {
            w.prioritize_next_layout_frame();
            // SAFETY: borrowed live window, no background erase or synchronous paint.
            // GPUI's regular frame request is still pending if invalidation fails.
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    pub fn install_from_window(w: &Window, enabled: bool) {
        ENABLED.store(enabled, Ordering::Relaxed);
        let Some(hwnd) = hwnd_of(w) else {
            return;
        };
        MAIN.store(hwnd.0 as usize, Ordering::Relaxed);
        install(hwnd, |_| {});
    }

    static MAIN:AtomicUsize=AtomicUsize::new(0);
    pub fn tray_show(hwnd:HWND,fade:bool){
        if fade {dispatch(hwnd,Op::Go(Target::Shown))} else {apply(hwnd,Target::Shown)}
    }
    pub fn tray_hide(hwnd:HWND){dispatch(hwnd,Op::Go(Target::Hidden))}
    pub fn set_enabled_from_window(_w: Option<&Window>, enabled: bool) {
        ENABLED.store(enabled, Ordering::Relaxed);
        let hwnd=HWND(MAIN.load(Ordering::Relaxed) as *mut _);
        if !hwnd.0.is_null() {
            dispatch(hwnd, Op::Enable(enabled));
        }
    }

    fn install(hwnd: HWND, changed: fn(HWND)) {
        if subclass::data(hwnd, Some(procedure), SUBCLASS).is_some() {
            return;
        }
        unsafe {
            let motion = Rc::into_raw(Rc::new(Motion {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                enabled: Cell::new(ENABLED.load(Ordering::Relaxed)),
                fade: Cell::new(None),
                layered: Cell::new(false),
                opacity: Cell::new(255),
                shown: Cell::new(shown(hwnd)),
                suppressed: Cell::new(false),
                destroyed: Cell::new(false),
                ticker: RefCell::new(None),
                changed,
            }));
            if !SetWindowSubclass(hwnd, Some(procedure), SUBCLASS, motion as usize).as_bool() {
                drop(Rc::from_raw(motion));
            } else if let Some(pinned) = pin_motion(motion as usize) {
                pinned.sync_transitions(hwnd);
            }
        }
    }

    fn suppress_native_transitions(hwnd: HWND, suppress: bool) {
        let disabled = i32::from(suppress);
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const disabled).cast(),
                size_of_val(&disabled) as u32,
            );
        }
    }

    #[derive(Clone, Copy)]
    enum Op {
        Go(Target),
        Enable(bool),
    }

    impl Op {
        fn encode(self) -> (usize, isize) {
            match self {
                Op::Go(Target::Shown) => (1, 0),
                Op::Go(Target::Hidden) => (2, 0),
                Op::Go(Target::Minimized) => (3, 0),
                Op::Enable(enabled) => (4, isize::from(enabled)),
            }
        }

        fn decode(w: WPARAM, l: LPARAM) -> Option<Self> {
            Some(match w.0 {
                1 => Op::Go(Target::Shown),
                2 => Op::Go(Target::Hidden),
                3 => Op::Go(Target::Minimized),
                4 => Op::Enable(l.0 != 0),
                _ => return None,
            })
        }
    }

    fn dispatch(hwnd: HWND, op: Op) {
        let own = unsafe { GetWindowThreadProcessId(hwnd, None) == GetCurrentThreadId() };
        if own {
            perform(hwnd, op);
        } else {
            let (w, l) = op.encode();
            unsafe {
                SendMessageW(hwnd, REQUEST, Some(WPARAM(w)), Some(LPARAM(l)));
            }
        }
    }

    fn perform(hwnd: HWND, op: Op) {
        let motion = subclass::data(hwnd, Some(procedure), SUBCLASS)
            .and_then(|data| unsafe { pin_motion(data) })
            .filter(|m| !m.destroyed.get());
        match (motion, op) {
            (Some(motion), Op::Enable(enabled)) => {
                motion.set_enabled(hwnd, enabled);
            }
            (Some(motion), Op::Go(target)) => motion.request(hwnd, target),
            (None, Op::Go(target)) => apply(hwnd, target),
            (None, Op::Enable(_)) => {}
        }
    }

    unsafe extern "system" fn procedure(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        let Some(motion) = (unsafe { pin_motion(data) }) else {
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        };
        if msg == WM_STYLECHANGING
            && wparam.0 as i32 == GWL_EXSTYLE.0
            && lparam.0 != 0
            && motion.layered.get()
        {
            let style = unsafe { &mut *(lparam.0 as *mut STYLESTRUCT) };
            style.styleNew |= WS_EX_LAYERED.0;
        }
        if msg == WM_NCDESTROY {
            motion.destroyed.set(true);
            motion.stop_clock();
            let _ = MAIN.compare_exchange(
                hwnd.0 as usize,
                0,
                Ordering::Release,
                Ordering::Relaxed,
            );
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(procedure), SUBCLASS);
                // Drop only the subclass's own Rc reference; `motion` pins
                // this frame (and any outer re-entrant frame) until return.
                drop(Rc::from_raw(data as *const Motion));
                return DefSubclassProc(hwnd, msg, wparam, lparam);
            }
        }
        if motion.destroyed.get() {
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        }
        if msg == REQUEST {
            if let Some(op) = Op::decode(wparam, lparam) {
                perform(hwnd, op);
            }
            return LRESULT(0);
        }
        if msg == FRAME && wparam.0 == motion.id {
            if let Some(ticker) = motion.ticker.borrow().as_ref() {
                ticker.pending.store(false, Ordering::Release);
            }
            if let Some(mut fade) = motion.fade.get() {
                let (alpha, done) = fade.sample(Instant::now());
                motion.fade.set(Some(fade));
                if done || !motion.alpha(hwnd, alpha) {
                    motion.finish(hwnd, fade.target);
                }
            }
            return LRESULT(0);
        }
        if msg == WM_TIMER && wparam.0 == GUARD {
            unsafe {
                let _ = KillTimer(Some(hwnd), GUARD);
            }
            if motion
                .fade
                .get()
                .is_some_and(|fade| fade.target == Target::Shown)
            {
                motion.finish(hwnd, Target::Shown);
            }
            return LRESULT(0);
        }
        if msg == WM_SYSCOMMAND && motion.enabled.get() {
            match wparam.0 as u32 & 0xfff0 {
                SC_MINIMIZE => {
                    motion.request(hwnd, Target::Minimized);
                    return LRESULT(0);
                }
                SC_RESTORE
                    if unsafe { IsIconic(hwnd).as_bool() }
                        || motion
                            .fade
                            .get()
                            .is_some_and(|fade| fade.target != Target::Shown) =>
                {
                    motion.request(hwnd, Target::Shown);
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        if motion.destroyed.get() {
            return result;
        }
        if msg == WM_STYLECHANGED && wparam.0 as i32 == GWL_EXSTYLE.0 && motion.layered.get() {
            motion.alpha(hwnd, motion.opacity.get());
        }
        if msg == WM_WINDOWPOSCHANGED && !changing_visibility() {
            let now = shown(hwnd);
            if motion.shown.replace(now) != now {
                if now && motion.enabled.get() && motion.fade.get().is_none() {
                    if motion.alpha(hwnd, 0) {
                        motion.fade.set(Some(Fade::new(0, Target::Shown)));
                        if !motion.start_clock(hwnd) {
                            motion.finish(hwnd, Target::Shown);
                        }
                    } else {
                        motion.opaque(hwnd);
                    }
                } else if !now && motion.fade.get().is_some() {
                    motion.fade.set(None);
                    LEAVING.store(false, Ordering::Relaxed);
                    motion.stop_clock();
                    motion.opaque(hwnd);
                }
                motion.sync_transitions(hwnd);
            }
        }
        result
    }

    #[cfg(test)]
    mod tests {
        use super::{Fade, Target};
        use std::time::{Duration, Instant};

        #[test]
        fn interrupted_fade_starts_at_the_current_opacity() {
            let start = Instant::now();
            let mut hide = Fade::new(255, Target::Hidden);
            assert_eq!(hide.sample(start), (255, false));
            let now = start + Duration::from_millis(70);
            let opacity = hide.sample(now).0;
            let mut show = Fade::new(opacity, Target::Shown);
            assert_eq!(show.sample(now), (opacity, false));
            assert!(show.sample(now + Duration::from_millis(10)).0 > opacity);
            assert_eq!(show.sample(now + Duration::from_secs(1)), (255, true));
        }

        #[test]
        fn fade_clamps_at_its_destination() {
            let start = Instant::now();
            for target in [Target::Hidden, Target::Minimized] {
                let mut fade = Fade::new(255, target);
                assert_eq!(fade.sample(start), (255, false));
                assert_eq!(fade.sample(start + Duration::from_millis(140)), (0, true));
            }
            assert_eq!(Fade::new(255, Target::Shown).sample(start), (255, true));
        }

        #[test]
        fn a_blocked_window_thread_does_not_consume_the_fade_before_its_first_frame() {
            let created = Instant::now();
            let mut fade = Fade::new(0, Target::Shown);
            let first_frame = created + Duration::from_secs(1);
            assert_eq!(fade.sample(first_frame), (0, false));
            let (alpha, done) = fade.sample(first_frame + Duration::from_millis(90));
            assert!(alpha > 0 && alpha < 255 && !done);
            assert_eq!(
                fade.sample(first_frame + Duration::from_millis(180)),
                (255, true)
            );
        }
    }
}

#[cfg(windows)]
pub(super) use native::{tray_hide,tray_show,changing_visibility, install_from_window, request_layout_paint, set_enabled_from_window};

#[cfg(not(windows))]
pub(super) fn changing_visibility() -> bool {
    false
}

#[cfg(not(windows))]
pub(super) fn install_from_window(_: &gpui_kit::Window, _: bool) {}

#[cfg(not(windows))]
pub(super) fn set_enabled_from_window(_: Option<&gpui_kit::Window>, _: bool) {}

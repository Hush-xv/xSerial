//! Reasonix-Desktop window_state.rs adapted for xSerial.
//!
//! Remember normal Win32 placement rather than minimized/maximized screen bounds,
//! and preserve physical dimensions across mixed-DPI monitor transitions.
//! Stored separately in `xserial.window.json` so `xserial.layout.json` remains
//! strictly backward-compatible.
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowPlacement {
    rect: [i32; 4],
    maximized: bool,
}

impl WindowPlacement {
    fn valid(self) -> bool {
        let [left, top, right, bottom] = self.rect;
        let Some(width) = right.checked_sub(left) else {
            return false;
        };
        let Some(height) = bottom.checked_sub(top) else {
            return false;
        };
        width >= 320 && height >= 200 && width <= 32768 && height <= 32768
    }
}

pub(super) fn path() -> std::io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("xserial.window.json"))
}

fn read(file: &Path) -> Option<WindowPlacement> {
    use std::io::Read;
    let opened = std::fs::File::open(file).ok()?;
    if opened.metadata().ok()?.len() > 4096 {
        return None;
    }
    let saved: WindowPlacement = serde_json::from_reader(opened.take(4096)).ok()?;
    saved.valid().then_some(saved)
}

fn save(file: &Path, saved: WindowPlacement) -> std::io::Result<()> {
    super::atomic_save(file, &serde_json::to_vec_pretty(&saved)?)
}

#[cfg(windows)]
mod native {
    use super::{WindowPlacement, read, save};
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::{
        path::PathBuf,
        sync::{
            OnceLock,
            atomic::{AtomicBool, AtomicIsize, Ordering},
        },
    };
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        UI::{
            HiDpi::GetDpiForWindow,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    };

    const SUBCLASS: usize = 0x5753_5441;
    const TIMER: usize = 0xA673;
    static WINDOW: AtomicIsize = AtomicIsize::new(0);
    static MAXIMIZE_ON_SHOW: AtomicBool = AtomicBool::new(false);
    static FILE: OnceLock<PathBuf> = OnceLock::new();

    fn placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: `length` is initialized to the struct size and `hwnd` is a live window handle.
        unsafe { GetWindowPlacement(hwnd, &mut placement) }.ok()?;
        Some(placement)
    }

    /// A move across DPIs can synchronously send WM_DPICHANGED. GPUI adopts
    /// the new DPI and, for a normal window, applies the suggested scaled
    /// rectangle. Our saved frame is already in physical pixels. Apply it once
    /// more at the destination DPI, keeping WINDOWPLACEMENT's workspace origin
    /// and letting Windows relocate an off-screen window on both passes.
    fn restore(
        saved: &WINDOWPLACEMENT,
        dpi: impl Fn() -> u32,
        mut apply: impl FnMut(&WINDOWPLACEMENT) -> bool,
    ) -> bool {
        let before = dpi();
        if !apply(saved) {
            return false;
        }
        let after = dpi();
        if before != 0 && after != 0 && before != after {
            apply(saved);
        }
        true
    }

    pub fn install_from_window(w: &Window, file: PathBuf) {
        if let Ok(handle) = HasWindowHandle::window_handle(w)
            && let RawWindowHandle::Win32(raw) = handle.as_raw()
        {
            install(HWND(raw.hwnd.get() as *mut _), file);
        }
    }

    /// Restores the saved placement and saves it again as the window moves.
    pub(super) fn install(hwnd: HWND, file: PathBuf) {
        if super::super::ui::settings::desktop_prefs().position && let Some(saved) = read(&file) {
            let [left, top, right, bottom] = saved.rect;
            let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
            let restored = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                showCmd: match (visible, saved.maximized) {
                    (false, _) => SW_HIDE.0 as u32,
                    (true, true) => SW_SHOWMAXIMIZED.0 as u32,
                    (true, false) => SW_SHOWNORMAL.0 as u32,
                },
                rcNormalPosition: RECT {
                    left,
                    top,
                    right,
                    bottom,
                },
                ..Default::default()
            };
            if restore(
                &restored,
                || unsafe { GetDpiForWindow(hwnd) },
                |p| unsafe { SetWindowPlacement(hwnd, p) }.is_ok(),
            ) {
                MAXIMIZE_ON_SHOW.store(saved.maximized && !visible, Ordering::Relaxed);
            }
        }
        let _ = FILE.set(file);
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        unsafe {
            if SetWindowSubclass(hwnd, Some(window_proc), SUBCLASS, 0).as_bool() {
                super::super::desktop_visibility::follow(hwnd);
            }
        }
    }

    /// Before the window is shown: a maximized placement saved while it was
    /// hidden applies now.
    fn prepare_show(hwnd: HWND) {
        if !MAXIMIZE_ON_SHOW.swap(false, Ordering::Relaxed) {
            return;
        }
        if let Some(mut saved) = placement(hwnd) {
            saved.flags = WPF_RESTORETOMAXIMIZED;
            saved.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            unsafe {
                let _ = SetWindowPlacement(hwnd, &saved);
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    /// Saves the current placement (also before the process exits).
    pub fn flush() {
        let hwnd = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
        if hwnd.0.is_null() || super::super::window_motion::changing_visibility() {
            return;
        }
        let Some(file) = FILE.get() else {
            return;
        };
        if let Some(p) = placement(hwnd) {
            let r = p.rcNormalPosition;
            let maximized = MAXIMIZE_ON_SHOW.load(Ordering::Relaxed)
                || unsafe { IsZoomed(hwnd).as_bool() }
                || (unsafe { IsIconic(hwnd).as_bool() }
                    && p.flags.contains(WPF_RESTORETOMAXIMIZED));
            let saved = WindowPlacement {
                rect: [r.left, r.top, r.right, r.bottom],
                maximized,
            };
            if saved.valid()
                && let Err(error) = save(file, saved)
            {
                eprintln!("无法保存窗口状态: {error}");
            }
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        _: usize,
    ) -> LRESULT {
        if super::super::shell_options::message(hwnd,msg,lp){return LRESULT(0)}
        if matches!(msg, WM_WTSSESSION_CHANGE | WM_POWERBROADCAST | WM_NCDESTROY) {
            super::super::desktop_visibility::message(hwnd, msg, wp, lp);
        }
        if msg == WM_NCDESTROY {
            let _ = WINDOW.compare_exchange(
                hwnd.0 as isize,
                0,
                Ordering::Release,
                Ordering::Relaxed,
            );
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER);
                let _ = RemoveWindowSubclass(hwnd, Some(window_proc), SUBCLASS);
                return DefSubclassProc(hwnd, msg, wp, lp);
            }
        }
        if matches!(msg, WM_CLOSE | WM_QUERYENDSESSION | WM_EXITSIZEMOVE) {
            flush();
        }
        let result = unsafe { DefSubclassProc(hwnd, msg, wp, lp) };
        if msg == WM_WINDOWPOSCHANGED && !super::super::window_motion::changing_visibility() {
            if unsafe { IsWindowVisible(hwnd).as_bool() } {
                prepare_show(hwnd);
            }
            unsafe {
                SetTimer(Some(hwnd), TIMER, 500, Some(settled));
            }
        }
        result
    }

    unsafe extern "system" fn settled(hwnd: HWND, _: u32, id: usize, _: u32) {
        unsafe {
            let _ = KillTimer(Some(hwnd), id);
        }
        flush();
    }

    #[cfg(test)]
    mod tests {
        use super::{RECT, SW_HIDE, SW_SHOWNORMAL, WINDOWPLACEMENT, restore};
        use std::cell::Cell;

        #[test]
        fn repeated_restores_keep_the_saved_physical_frame() {
            for (from, to, left, width, height, scaled) in [
                (168, 96, 2700, 1421, 1003, (812, 573)),
                (144, 96, 3900, 1445, 1036, (963, 691)),
                (144, 96, 2700, 907, 804, (605, 536)),
                (96, 144, -1800, 1001, 701, (1502, 1052)),
                (144, 144, 300, 1445, 1036, (1445, 1036)),
            ] {
                let original = RECT {
                    left,
                    top: 16,
                    right: left + width,
                    bottom: 16 + height,
                };
                let mut frame = original;
                for show in [SW_SHOWNORMAL, SW_HIDE] {
                    let saved = WINDOWPLACEMENT {
                        rcNormalPosition: frame,
                        showCmd: show.0 as u32,
                        ..Default::default()
                    };
                    let dpi = Cell::new(from);
                    let mut passes = Vec::new();
                    assert!(restore(
                        &saved,
                        || dpi.get(),
                        |p| {
                            assert_eq!(p.showCmd, saved.showCmd);
                            let old = dpi.replace(to) as i32;
                            let scale = |px: i32| (px * to as i32 + old / 2) / old;
                            frame = p.rcNormalPosition;
                            frame.right = frame.left + scale(frame.right - frame.left);
                            frame.bottom = frame.top + scale(frame.bottom - frame.top);
                            passes.push((frame.right - frame.left, frame.bottom - frame.top));
                            true
                        }
                    ));
                    assert_eq!(passes[0], scaled);
                    assert_eq!(passes.len(), if from == to { 1 } else { 2 });
                    assert_eq!(frame, original);
                }
            }
        }
    }
}

#[cfg(windows)]
pub(super) use native::{flush, install_from_window};

#[cfg(not(windows))]
pub(super) fn install_from_window(_: &gpui_kit::Window, _: PathBuf) {}

#[cfg(not(windows))]
pub(super) fn flush() {}

#[cfg(test)]
mod tests {
    use super::{WindowPlacement, read, save};

    #[test]
    fn placement_roundtrip_and_validation() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let file = dir.path().join("xserial.window.json");

        let valid = WindowPlacement {
            rect: [100, 80, 1540, 980],
            maximized: true,
        };
        save(&file, valid).unwrap();
        assert_eq!(read(&file), Some(valid));

        let invalid = WindowPlacement {
            rect: [100, 100, 120, 120],
            maximized: false,
        };
        assert!(!invalid.valid());
        save(&file, invalid).unwrap();
        assert_eq!(read(&file), None);
    }
}

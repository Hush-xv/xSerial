//! Argus-GPUI memory_report/state.rs adapted for the main window only.
//! Desktop visibility gates drawing only. Serial capture continues while hidden.
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WPARAM},
        System::{
            Diagnostics::Debug::ReadProcessMemory,
            Power::{
                HPOWERNOTIFY, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
            },
            RemoteDesktop::{
                NOTIFY_FOR_THIS_SESSION, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
                WTS_SESSIONSTATE_UNLOCK, WTSActive, WTSDisconnected, WTSFreeMemory, WTSINFOEXW,
                WTSQuerySessionInformationW, WTSRegisterSessionNotification, WTSSessionInfoEx,
                WTSUnRegisterSessionNotification,
            },
            SystemServices::GUID_CONSOLE_DISPLAY_STATE,
            Threading::GetCurrentProcess,
        },
        UI::WindowsAndMessaging::*,
    },
    core::{GUID, PWSTR},
};
static SESSION_EVENTS: AtomicBool = AtomicBool::new(false);
static LOCK: AtomicU8 = AtomicU8::new(0);
static SESSION: AtomicU8 = AtomicU8::new(0);
static DISPLAY: AtomicU8 = AtomicU8::new(0);
const LOCKED: u8 = 1;
const UNLOCKED: u8 = 2;
const DISPLAY_OFF: u8 = 1;
const REMOTE: u8 = 2;

/// Whether nobody can see this session's desktop: the lock screen covers it,
/// or the display it is on is off. A connected remote session has the
/// client's display, whatever the console's own does. An unknown state counts
/// as seen.
fn desktop_unseen(lock: u8, display: u8, session: u8) -> bool {
    lock == LOCKED || (display == DISPLAY_OFF && session != REMOTE)
}

thread_local! {
    static REGISTRATION: Cell<(bool, Option<HPOWERNOTIFY>)> = const { Cell::new((false, None)) };
}

fn register_display(hwnd: HWND) -> windows::core::Result<HPOWERNOTIFY> {
    unsafe {
        RegisterPowerSettingNotification(
            HANDLE(hwnd.0),
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        )
    }
}

pub(super) fn follow(hwnd: HWND) {
    let session = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }
        .inspect_err(|e| eprintln!("WTSRegisterSessionNotification: {e}"))
        .is_ok();
    SESSION_EVENTS.store(session, Relaxed);
    let display = register_display(hwnd)
        .inspect_err(|e| eprintln!("RegisterPowerSettingNotification: {e}"))
        .ok();
    REGISTRATION.set((session, display));
    if session {
        query_session();
    }
    update_clock();
}
fn update_clock() {
    let display = DISPLAY.load(Relaxed);
    let session = match SESSION.load(Relaxed) {
        0 if display == DISPLAY_OFF => query_session().1,
        known => known,
    };
    gpui_windows::set_desktop_unseen(desktop_unseen(LOCK.load(Relaxed), display, session));
}
#[repr(C)]
#[derive(Default)]
struct DisplayChange {
    setting: GUID,
    length: u32,
    state: u32,
}

fn screen(l: LPARAM) -> Option<u8> {
    // Copy the fixed header and DWORD together. Even an invalid message
    // pointer should just leave the previous display state alone.
    let mut data = DisplayChange::default();
    unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            l.0 as *const _,
            (&raw mut data).cast(),
            size_of::<DisplayChange>(),
            None,
        )
    }
    .ok()?;
    (data.setting == GUID_CONSOLE_DISPLAY_STATE && data.length == 4 && data.state <= 2)
        .then(|| data.state as u8 + 1)
}

pub(super) fn message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) {
    match (msg, w.0 as u32) {
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => LOCK.store(LOCKED, Relaxed),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => LOCK.store(UNLOCKED, Relaxed),
        (WM_WTSSESSION_CHANGE, WTS_CONSOLE_CONNECT) => SESSION.store(1, Relaxed),
        (WM_WTSSESSION_CHANGE, WTS_REMOTE_CONNECT) => SESSION.store(REMOTE, Relaxed),
        (WM_WTSSESSION_CHANGE, WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT) => {
            SESSION.store(3, Relaxed)
        }
        (WM_POWERBROADCAST, PBT_POWERSETTINGCHANGE) => {
            let Some(value) = screen(l) else { return };
            DISPLAY.store(value, Relaxed);
        }
        (WM_NCDESTROY, _) => {
            let (session, power) = REGISTRATION.take();
            unsafe {
                if session {
                    let _ = WTSUnRegisterSessionNotification(hwnd);
                }
                if let Some(handle) = power {
                    let _ = UnregisterPowerSettingNotification(handle);
                }
            }
            SESSION_EVENTS.store(false, Relaxed);
            LOCK.store(0, Relaxed);
            DISPLAY.store(0, Relaxed);
            SESSION.store(0, Relaxed);
        }
        _ => return,
    }
    update_clock();
}
fn query_session() -> (u8, u8) {
    let (locked, session) = read_session();
    if SESSION_EVENTS.load(Relaxed) {
        // A notification may have won the race with the query.
        let _ = LOCK.compare_exchange(0, locked, Relaxed, Relaxed);
        let _ = SESSION.compare_exchange(0, session, Relaxed, Relaxed);
        return (LOCK.load(Relaxed), SESSION.load(Relaxed));
    }
    (locked, session)
}

/// What Windows says now, whatever the notifications said.
fn read_session() -> (u8, u8) {
    let mut data = PWSTR::null();
    let mut bytes = 0;
    let result = unsafe {
        WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut data,
            &mut bytes,
        )
    };
    if result.is_err() || data.is_null() {
        return (0, 0);
    }
    unsafe {
        let info = data.0.cast::<WTSINFOEXW>();
        let state = if bytes as usize >= size_of::<WTSINFOEXW>() && (*info).Level == 1 {
            let level = &(*info).Data.WTSInfoExLevel1;
            let locked = match level.SessionFlags as u32 {
                WTS_SESSIONSTATE_LOCK => LOCKED,
                WTS_SESSIONSTATE_UNLOCK => UNLOCKED,
                _ => 0,
            };
            let session = if level.SessionState == WTSDisconnected {
                3
            } else if level.SessionState == WTSActive {
                1 + u8::from(GetSystemMetrics(SM_REMOTESESSION) != 0)
            } else {
                0
            };
            (locked, session)
        } else {
            (0, 0)
        };
        WTSFreeMemory(data.0.cast());
        state
    }
}

//! xSerial sign-in entry adapted from Argus-GPUI autostart.rs.
//! The tray exists only while the main window is hidden.
use super::{
    ui::settings::{desktop_prefs, performance},
    window_motion,
};
use windows::Win32::{
    Foundation::*,
    System::Registry::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows::core::{PCWSTR, w};
const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn read(root: HKEY, key: PCWSTR, name: &str) -> Option<String> {
    let name = wide(name);
    let mut size = 0u32;
    let query = |data: Option<*mut core::ffi::c_void>, size: &mut u32| unsafe {
        RegGetValueW(
            root,
            key,
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            data,
            Some(size),
        )
    };
    if query(None, &mut size).is_err() || size > 64 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    query(Some(buf.as_mut_ptr().cast()), &mut size).ok().ok()?;
    let len = (size as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn write(root: HKEY, key: PCWSTR, name: &str, value: &str) -> Result<(), WIN32_ERROR> {
    let name = wide(name);
    let data = wide(value);
    let result = unsafe {
        RegSetKeyValueW(
            root,
            key,
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            (data.len() * 2) as u32,
        )
    };
    if result.is_ok() { Ok(()) } else { Err(result) }
}

fn command_line() -> Result<String, &'static str> {
    let file = std::env::current_exe().map_err(|_| "无法读取程序路径")?;
    let line = format!("\"{}\"", file.to_str().ok_or("程序路径无效")?);
    if line.encode_utf16().count() >= 260 {
        return Err("启动路径过长");
    }
    Ok(line)
}
pub(super) fn registered() -> bool {
    read(HKEY_CURRENT_USER, RUN, "xSerial").is_some_and(|v| Some(v) == command_line().ok())
}
pub(super) fn register(enable: bool) -> Result<(), &'static str> {
    let ours = command_line()?;
    let old = read(HKEY_CURRENT_USER, RUN, "xSerial");
    if old.as_ref().is_some_and(|s| s != &ours) {
        return Err("启动项属于另一份 xSerial，未修改");
    }
    if enable {
        write(HKEY_CURRENT_USER, RUN, "xSerial", &ours).map_err(|_| "无法写入启动项")?
    } else if old.is_some() {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("xSerial")) }
            .ok()
            .map_err(|_| "无法移除启动项")?;
    }
    Ok(())
}

const TRAY: u32 = WM_APP + 0x570;
thread_local! {
 static EXIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
 static HIDDEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
 static STATUS: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}
fn icon(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut info = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        ..Default::default()
    };
    unsafe {
        info.hIcon = HICON(
            SendMessageW(hwnd, WM_GETICON, Some(WPARAM(ICON_SMALL as usize)), None).0 as *mut _,
        );
        if info.hIcon.0.is_null() {
            info.hIcon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        }
    }
    let tip = STATUS.with(|s| {
        let s = s.borrow();
        if s.is_empty() {
            "xSerial".to_owned()
        } else {
            format!("xSerial · {s}")
        }
    });
    let max_len = info.szTip.len().saturating_sub(1);
    for (dst, src) in info.szTip.iter_mut().take(max_len).zip(tip.encode_utf16()) {
        *dst = src;
    }
    info
}
fn remove(hwnd: HWND) {
    if HIDDEN.replace(false) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &icon(hwnd));
        }
    }
}
fn hwnd_of(w: &gpui_kit::Window) -> Result<HWND, ()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(raw) = HasWindowHandle::window_handle(w) else {
        return Err(());
    };
    let RawWindowHandle::Win32(win) = raw.as_raw() else {
        return Err(());
    };
    Ok(HWND(win.hwnd.get() as *mut _))
}
fn hide_inner(w: &gpui_kit::Window) -> Result<bool, ()> {
    let hwnd = hwnd_of(w)?;
    if HIDDEN.get() {
        return Ok(true);
    }
    if !unsafe { Shell_NotifyIconW(NIM_ADD, &icon(hwnd)).as_bool() } {
        // Never pump a native modal loop inside GPUI's close callback.
        return Err(());
    }
    HIDDEN.set(true);
    window_motion::tray_hide(hwnd);
    Ok(true)
}
pub(super) fn hide(w: &gpui_kit::Window) -> Result<bool, ()> {
    if EXIT.replace(false) || !desktop_prefs().tray {
        return Ok(false);
    }
    hide_inner(w)
}
/// Explicitly minimizes the main window to the system tray on user demand
/// (background capture continues uninterrupted).
pub(super) fn hide_now(w: &gpui_kit::Window) -> Result<bool, ()> {
    hide_inner(w)
}
pub(super) fn update_status(w: &gpui_kit::Window, summary: &str) {
    let changed = STATUS.with(|s| {
        let mut cur = s.borrow_mut();
        if cur.as_str() == summary {
            false
        } else {
            cur.clear();
            cur.push_str(summary);
            true
        }
    });
    if changed
        && HIDDEN.get()
        && let Ok(hwnd) = hwnd_of(w)
    {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &icon(hwnd));
        }
    }
}
fn restore(hwnd: HWND) {
    window_motion::tray_show(hwnd, performance().fade);
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
    remove(hwnd);
}
/// Restores the main window through the tray path when currently tray-hidden.
/// Returns `true` if the window was tray-hidden and restored.
pub(super) fn restore_if_hidden(hwnd: HWND) -> bool {
    if !HIDDEN.get() {
        return false;
    }
    restore(hwnd);
    true
}
pub(super) fn message(hwnd: HWND, msg: u32, lp: LPARAM) -> bool {
    if msg == WM_NCDESTROY {
        remove(hwnd);
        return false;
    }
    if !HIDDEN.get() {
        return false;
    }

    if msg == WM_WINDOWPOSCHANGED
        && !window_motion::changing_visibility()
        && unsafe { IsWindowVisible(hwnd).as_bool() }
    {
        remove(hwnd)
    }
    if msg >= 0xc000 && msg == unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) } {
        if !unsafe { Shell_NotifyIconW(NIM_ADD, &icon(hwnd)).as_bool() } {
            restore(hwnd);
        }
        return true;
    }
    if msg != TRAY {
        return false;
    }
    match lp.0 as u32 {
        WM_LBUTTONUP | WM_LBUTTONDBLCLK => restore(hwnd),
        WM_RBUTTONUP => unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                restore(hwnd);
                return true;
            };
            let mut point = POINT::default();
            let _ = GetCursorPos(&mut point);
            let status_label = STATUS.with(|s| {
                let text = s.borrow();
                if text.is_empty() {
                    "后台运行中".to_owned()
                } else {
                    format!("后台：{text}")
                }
            });
            let status_w = wide(&status_label);
            let _ = AppendMenuW(
                menu,
                MF_STRING | MF_GRAYED,
                0,
                PCWSTR(status_w.as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, 1, w!("显示 xSerial"));
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("退出 xSerial"));
            let _ = SetForegroundWindow(hwnd);
            let choice = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                None,
                hwnd,
                None,
            )
            .0;
            let _ = DestroyMenu(menu);
            if choice != 0 {
                restore(hwnd)
            }
            if choice == 2 {
                EXIT.set(true);
                let _ = SendMessageW(hwnd, WM_CLOSE, None, None);
                EXIT.set(false);
            }
        },
        _ => {}
    }
    true
}

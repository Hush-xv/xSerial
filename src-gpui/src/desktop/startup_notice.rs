//! Single-shot main-window startup failure notice on the launching thread,
//! synced with Reasonix-Desktop commit `e5c33a12`.
use std::cell::Cell;

thread_local! {
    static WINDOW_NOTICE: Cell<Option<(Vec<u16>, Vec<u16>)>> = const { Cell::new(None) };
}

pub(super) fn save_warning(message: &str) {
    if std::env::var_os("XSERIAL_NO_DIALOG").is_none() {
        show_dialog(&wide("xSerial · 请检查配置保存结果"), &wide(message));
    } else {
        eprintln!("{message}");
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Returns whether a user-visible startup failure dialog should be armed for these CLI args.
pub(crate) fn should_arm(args: &[String]) -> bool {
    !args.iter().any(|arg| arg == "--motion-bench")
        && std::env::var_os("XSERIAL_NO_DIALOG").is_none()
}

/// Prepares UTF-16 dialog strings on the launching thread before entering GPUI so that
/// a panic hook can show the notice without locking or complex allocations.
pub(crate) fn arm(title: &str, message: &str) {
    WINDOW_NOTICE.set(Some((wide(title), wide(message))));
}

/// Disarms the notice once the main window is ready or the application exits normally.
pub(crate) fn clear() {
    WINDOW_NOTICE.set(None);
}

/// Consumes the armed notice at most once and displays it on Windows outside tests.
/// Returns `true` if a notice was armed and consumed.
pub(crate) fn report_once(detail: Option<&str>) -> bool {
    let Ok(Some((title, mut message))) = WINDOW_NOTICE.try_with(Cell::take) else {
        return false;
    };
    if let Some(extra) = detail.map(str::trim).filter(|s| !s.is_empty()) {
        // Strip trailing NUL before appending the failure reason.
        if message.last() == Some(&0) {
            message.pop();
        }
        message.extend("\n\n详细信息：".encode_utf16());
        message.extend(extra.encode_utf16());
        message.push(0);
    }
    show_dialog(&title, &message);
    true
}

#[cfg(all(windows, not(test)))]
fn show_dialog(title: &[u16], message: &[u16]) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::PCWSTR;
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(any(not(windows), test))]
fn show_dialog(_title: &[u16], _message: &[u16]) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_once_fires_at_most_once() {
        clear();
        assert!(!report_once(None));
        arm("xSerial", "无法创建主窗口");
        assert!(report_once(Some("device lost")));
        assert!(!report_once(Some("second error")));
    }

    #[test]
    fn clear_disarms_notice_after_window_ready() {
        arm("xSerial", "无法创建主窗口");
        clear();
        assert!(!report_once(None));
    }

    #[test]
    fn bench_flag_skips_startup_dialog() {
        assert!(!should_arm(&["--motion-bench".into()]));
        assert!(should_arm(&["--virtual-pair".into()]));
        assert!(should_arm(&[]));
    }
}

//! Reasonix-Desktop `instance.rs` adapted for xSerial.
//!
//! Single-instance ownership is a held Win32 mutex (`CreateMutexExW`), never
//! merely the existence of its name. Secondary launches forward their working
//! directory and command-line arguments over a bounded `WM_COPYDATA` protocol
//! to bring the running window forward and open any .log/.txt/`.trp`/`.xlog`/`.csv`
//! trace path passed on launch.
//!
//! Passing `--new-window`, `--virtual-pair`, or `--motion-bench` bypasses
//! single-instance enforcement for multi-port workflows and isolated testing.
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub(super) const DEFAULT_ID: &str = "xSerial.Desktop";

/// Resolves the instance identifier, allowing isolated runs to override via
/// `XSERIAL_INSTANCE_ID` without colliding with an active user session.
pub(super) fn identifier() -> String {
    std::env::var("XSERIAL_INSTANCE_ID")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && s.len() <= 96 && !s.contains(['\\', '/', '\0']))
        .unwrap_or_else(|| DEFAULT_ID.to_owned())
}

/// Returns `true` when launch flags explicitly request an independent window.
pub(super) fn should_bypass(args: &[String]) -> bool {
    args.iter()
        .any(|a| matches!(a.as_str(), "--new-window" | "--virtual-pair" | "--motion-bench"))
}

/// Extracts all supported trace file paths from launch or forwarded arguments,
/// resolving relative paths against the launcher's working directory in FIFO order.
pub(super) fn traces_from_args(cwd: &str, args: &[String]) -> Vec<PathBuf> {
    args.iter()
        .filter_map(|raw| {
            let p = Path::new(raw);
            let supported = p.extension().is_some_and(|e| {
                e.eq_ignore_ascii_case("trp")
                    || e.eq_ignore_ascii_case("xlog")
                    || e.eq_ignore_ascii_case("csv")
                    || e.eq_ignore_ascii_case("log")
                    || e.eq_ignore_ascii_case("txt")
            });
            if !supported {
                return None;
            }
            if p.is_absolute() || cwd.is_empty() {
                Some(p.to_path_buf())
            } else {
                Some(Path::new(cwd).join(p))
            }
        })
        .collect()
}

static PENDING_TRACES: OnceLock<Mutex<VecDeque<PathBuf>>> = OnceLock::new();

fn queue_trace(path: PathBuf) {
    PENDING_TRACES
        .get_or_init(|| Mutex::new(VecDeque::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_back(path);
}

pub(super) fn take_pending_traces() -> Vec<PathBuf> {
    let Some(queue) = PENDING_TRACES.get() else {
        return Vec::new();
    };
    let mut guard = queue.lock().unwrap_or_else(|e| e.into_inner());
    guard.drain(..).collect()
}

#[cfg(windows)]
mod native {
    use super::{queue_trace, traces_from_args};
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::marker::PhantomData;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_DATA, ERROR_INVALID_PARAMETER, ERROR_INVALID_WINDOW_HANDLE,
        ERROR_TIMEOUT, GetLastError, HANDLE, HWND, LPARAM, LRESULT, SetLastError, WAIT_ABANDONED,
        WAIT_OBJECT_0, WAIT_TIMEOUT, WIN32_ERROR, WPARAM,
    };
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{
        CreateMutexExW, GetCurrentThreadId, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE,
        WaitForSingleObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW,
        DestroyWindow, FindWindowW, GWLP_USERDATA, GetWindowLongPtrW, GetWindowThreadProcessId,
        IsIconic, MSGFLT_ALLOW, RegisterClassW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT,
        SMTO_NORMAL, SW_RESTORE, SW_SHOW, SendMessageTimeoutW, SetForegroundWindow,
        SetWindowLongPtrW, ShowWindow, WM_CLOSE, WM_COPYDATA, WM_NCDESTROY, WNDCLASSW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use windows::core::{Error, PCWSTR, Result};

    const MESSAGE: usize = 1542;
    const MAX_MESSAGE: usize = 64 * 1024;
    const RETIRING: LRESULT = LRESULT(2);
    const REPLY_WAIT: Duration = Duration::from_millis(250);

    static RECEIVER_HWND: AtomicIsize = AtomicIsize::new(0);

    fn retry_delivery(sent: bool, reply: usize, error: WIN32_ERROR) -> bool {
        if sent {
            reply == RETIRING.0 as usize
        } else {
            error == ERROR_INVALID_WINDOW_HANDLE
        }
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// Ownership stays on the main thread until the event loop has exited.
    pub struct Owner {
        handle: Handle,
        _thread: PhantomData<Rc<()>>,
    }

    impl Drop for Owner {
        fn drop(&mut self) {
            unsafe {
                let _ = ReleaseMutex(self.handle.0);
            }
        }
    }

    pub fn acquire(id: &str, args: &[String]) -> Result<Option<Owner>> {
        acquire_with_timeout(id, args, Duration::from_secs(6), REPLY_WAIT)
    }

    fn acquire_with_timeout(
        id: &str,
        args: &[String],
        timeout: Duration,
        reply_wait: Duration,
    ) -> Result<Option<Owner>> {
        let started = Instant::now();
        let name = wide(&format!("{id}-sim"));
        let handle = Handle(unsafe {
            CreateMutexExW(
                None,
                PCWSTR(name.as_ptr()),
                Default::default(),
                SYNCHRONIZATION_SYNCHRONIZE.0,
            )
        }?);
        let class = wide(&format!("{id}-sic"));
        let title = wide(&format!("{id}-siw"));
        let cwd = std::env::current_dir().unwrap_or_default();
        let payload = format!("{}|{}\0", cwd.to_string_lossy(), args.join("|"));
        if payload.len() > MAX_MESSAGE {
            return Err(Error::from_hresult(ERROR_INVALID_PARAMETER.to_hresult()));
        }
        loop {
            match unsafe { WaitForSingleObject(handle.0, 0) } {
                WAIT_OBJECT_0 | WAIT_ABANDONED => {
                    return Ok(Some(Owner {
                        handle,
                        _thread: PhantomData,
                    }));
                }
                WAIT_TIMEOUT => {}
                _ => return Err(Error::from_thread()),
            }
            if let Ok(window) =
                unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR(title.as_ptr())) }
            {
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(window, Some(&mut pid));
                }
                if pid != 0 {
                    unsafe {
                        let _ = AllowSetForegroundWindow(pid);
                    }
                }
                let packet = COPYDATASTRUCT {
                    dwData: MESSAGE,
                    cbData: payload.len() as u32,
                    lpData: payload.as_ptr().cast_mut().cast(),
                };
                let mut reply = 0usize;
                let sent = unsafe {
                    SetLastError(WIN32_ERROR(0));
                    SendMessageTimeoutW(
                        window,
                        WM_COPYDATA,
                        WPARAM(0),
                        LPARAM((&raw const packet) as isize),
                        SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
                        reply_wait.as_millis() as u32,
                        Some(&mut reply),
                    )
                };
                if sent.0 != 0 && reply == 1 {
                    return Ok(None);
                }
                let error = if sent.0 != 0 {
                    ERROR_INVALID_DATA
                } else {
                    let code = unsafe { GetLastError() };
                    if code.0 == 0 { ERROR_TIMEOUT } else { code }
                };
                if retry_delivery(sent.0 != 0, reply, error) && started.elapsed() < timeout {
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
                match unsafe { WaitForSingleObject(handle.0, 0) } {
                    WAIT_OBJECT_0 | WAIT_ABANDONED => {
                        return Ok(Some(Owner {
                            handle,
                            _thread: PhantomData,
                        }));
                    }
                    _ => return Err(Error::from_hresult(error.to_hresult())),
                }
            }
            if started.elapsed() >= timeout {
                return Err(Error::from_hresult(ERROR_TIMEOUT.to_hresult()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn decode(bytes: &[u8]) -> Option<(String, Vec<String>)> {
        if bytes.is_empty() || bytes.len() > MAX_MESSAGE || bytes.last() != Some(&0) {
            return None;
        }
        let text = std::str::from_utf8(&bytes[..bytes.len() - 1]).ok()?;
        if text.contains('\0') {
            return None;
        }
        let (cwd, rest) = text.split_once('|')?;
        let args: Vec<_> = if rest.is_empty() {
            Vec::new()
        } else {
            rest.split('|').take(129).map(str::to_owned).collect()
        };
        (args.len() <= 128).then_some((cwd.to_owned(), args))
    }

    type Callback = Box<dyn Fn(String, Vec<String>)>;

    unsafe extern "system" fn receive(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let data = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const Callback;
        if message == WM_COPYDATA && !data.is_null() && lparam.0 != 0 {
            let packet = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            if packet.dwData != MESSAGE
                || packet.lpData.is_null()
                || packet.cbData as usize > MAX_MESSAGE
            {
                return LRESULT(0);
            }
            let bytes =
                unsafe { std::slice::from_raw_parts(packet.lpData.cast(), packet.cbData as usize) };
            if let Some((cwd, args)) = decode(bytes) {
                // SAFETY: Pin an extra Rc reference before invoking `cb` so a
                // re-entrant WM_NCDESTROY cannot free the closure mid-call.
                let cb = unsafe {
                    std::rc::Rc::increment_strong_count(data);
                    std::rc::Rc::from_raw(data)
                };
                cb(cwd, args);
                return LRESULT(1);
            }
            return LRESULT(0);
        }
        if message == WM_CLOSE {
            unsafe {
                let _ = DestroyWindow(window);
            }
            return LRESULT(0);
        }
        if message == WM_NCDESTROY && !data.is_null() {
            unsafe {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                drop(std::rc::Rc::from_raw(data));
            }
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn receiver(id: &str, callback: Callback) -> Result<isize> {
        let class = wide(&format!("{id}-sic"));
        let title = wide(&format!("{id}-siw"));
        let module = unsafe { GetModuleHandleW(None) }?;
        let definition = WNDCLASSW {
            lpfnWndProc: Some(receive),
            hInstance: module.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&definition);
        }
        let window = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module.into()),
                None,
            )
        }?;
        unsafe {
            SetWindowLongPtrW(
                window,
                GWLP_USERDATA,
                std::rc::Rc::into_raw(std::rc::Rc::new(callback)) as isize,
            );
        }
        // Best-effort UIPI allowance: same-integrity WM_COPYDATA works even in
        // restricted tokens where ChangeWindowMessageFilterEx returns E_ACCESSDENIED.
        let _ = unsafe { ChangeWindowMessageFilterEx(window, WM_COPYDATA, MSGFLT_ALLOW, None) };
        Ok(window.0 as isize)
    }

    /// Registers the hidden activation receiver bound to the main window handle.
    pub fn install(id: &str, w: &Window) {
        let main_hwnd = HasWindowHandle::window_handle(w)
            .ok()
            .and_then(|h| match h.as_raw() {
                RawWindowHandle::Win32(raw) => Some(raw.hwnd.get()),
                _ => None,
            })
            .unwrap_or(0);
        if let Ok(hwnd) = receiver(
            id,
            Box::new(move |cwd, args| {
                for path in traces_from_args(&cwd, &args) {
                    queue_trace(path);
                }
                if main_hwnd != 0 {
                    let target = HWND(main_hwnd as *mut _);
                    if !super::super::shell_options::restore_if_hidden(target) {
                        unsafe {
                            if IsIconic(target).as_bool() {
                                let _ = ShowWindow(target, SW_RESTORE);
                            } else {
                                let _ = ShowWindow(target, SW_SHOW);
                            }
                            let _ = SetForegroundWindow(target);
                        }
                    }
                }
            }),
        ) {
            RECEIVER_HWND.store(hwnd, Ordering::Release);
        }
    }

    pub fn shutdown() {
        let raw = RECEIVER_HWND.swap(0, Ordering::AcqRel);
        if raw == 0 {
            return;
        }
        let hwnd = HWND(raw as *mut _);
        let creator = unsafe { GetWindowThreadProcessId(hwnd, None) };
        if creator == unsafe { GetCurrentThreadId() } {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        } else {
            unsafe {
                let _ = SendMessageTimeoutW(
                    hwnd,
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG | SMTO_NORMAL,
                    1000,
                    None,
                );
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::System::Threading::CreateMutexW;

        fn unique_id() -> String {
            format!(
                "xserial-instance-test-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
            )
        }

        #[test]
        fn abandoned_owner_is_recovered_even_while_an_old_handle_keeps_the_name_alive() {
            let id = unique_id();
            let named = wide(&format!("{id}-sim"));
            let retained =
                Handle(unsafe { CreateMutexW(None, false, PCWSTR(named.as_ptr())) }.unwrap());
            let worker_id = id.clone();
            std::thread::spawn(move || {
                let named = wide(&format!("{worker_id}-sim"));
                let handle =
                    Handle(unsafe { CreateMutexW(None, false, PCWSTR(named.as_ptr())) }.unwrap());
                assert_eq!(unsafe { WaitForSingleObject(handle.0, 0) }, WAIT_OBJECT_0);
            })
            .join()
            .unwrap();
            let owner = acquire_with_timeout(&id, &[], Duration::from_millis(100), REPLY_WAIT)
                .unwrap()
                .unwrap();
            let worker_id = id.clone();
            assert!(
                std::thread::spawn(move || {
                    acquire_with_timeout(&worker_id, &[], Duration::from_millis(50), REPLY_WAIT)
                        .is_err()
                })
                .join()
                .unwrap()
            );
            drop(owner);
            drop(retained);
            assert!(
                acquire_with_timeout(&id, &[], Duration::from_millis(50), REPLY_WAIT)
                    .unwrap()
                    .is_some()
            );
        }

        #[test]
        fn retry_only_a_refused_or_undeliverable_activation() {
            assert!(retry_delivery(
                true,
                RETIRING.0 as usize,
                ERROR_INVALID_DATA
            ));
            assert!(retry_delivery(false, 0, ERROR_INVALID_WINDOW_HANDLE));
            assert!(!retry_delivery(true, 1, ERROR_INVALID_DATA));
            assert!(!retry_delivery(true, 0, ERROR_INVALID_DATA));
            assert!(!retry_delivery(false, 0, ERROR_TIMEOUT));
            assert!(!retry_delivery(false, RETIRING.0 as usize, ERROR_TIMEOUT));
        }

        #[test]
        fn activation_payload_is_bounded_and_decodes_cwd_and_args() {
            assert_eq!(
                decode(b"C:\\work|xserial.exe|trace.xlog\0").unwrap(),
                (
                    "C:\\work".to_owned(),
                    vec!["xserial.exe".to_owned(), "trace.xlog".to_owned()]
                )
            );
            assert_eq!(decode(b"C:\\work|\0").unwrap(), ("C:\\work".to_owned(), vec![]));
            for payload in [
                b"missing terminator".as_slice(),
                b"cwd|a\0b\0",
                b"no separator\0",
            ] {
                assert!(decode(payload).is_none());
            }
            assert!(decode(&vec![0; MAX_MESSAGE + 1]).is_none());
        }

        #[test]
        fn concurrent_launches_wait_for_the_receiving_window_and_forward_once() {
            use std::sync::mpsc::RecvTimeoutError;
            use windows::Win32::UI::WindowsAndMessaging::{
                DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
            };
            const HUNG: Duration = Duration::from_secs(60);
            let id = unique_id();
            let primary_id = id.clone();
            let (ready, wait_ready) = std::sync::mpsc::channel();
            let (activated, messages) = std::sync::mpsc::channel();
            let (launching, launched) = std::sync::mpsc::channel::<()>();
            let primary = std::thread::spawn(move || {
                let _owner = acquire(&primary_id, &[]).unwrap().unwrap();
                ready.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(100));
                let window = receiver(
                    &primary_id,
                    Box::new(move |_, args| {
                        activated.send(args).unwrap();
                    }),
                )
                .unwrap();
                while launched.recv_timeout(Duration::from_millis(2))
                    == Err(RecvTimeoutError::Timeout)
                {
                    let mut msg = MSG::default();
                    unsafe {
                        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                            DispatchMessageW(&msg);
                        }
                    }
                }
                unsafe {
                    DestroyWindow(HWND(window as *mut _)).unwrap();
                }
            });
            wait_ready.recv().unwrap();
            let launches: Vec<_> = (0..4)
                .map(|i| {
                    let id = id.clone();
                    std::thread::spawn(move || {
                        acquire_with_timeout(&id, &[format!("xserial-{i}")], HUNG, HUNG)
                            .unwrap()
                            .is_none()
                    })
                })
                .collect();
            for launch in launches {
                assert!(launch.join().unwrap());
            }
            drop(launching);
            primary.join().unwrap();
            let mut received: Vec<_> = messages.try_iter().map(|a| a[0].clone()).collect();
            received.sort();
            assert_eq!(
                received,
                ["xserial-0", "xserial-1", "xserial-2", "xserial-3"]
            );
            assert!(acquire(&id, &[]).unwrap().is_some());
        }
    }
}

#[cfg(windows)]
pub(super) use native::{acquire, install, shutdown};

#[cfg(not(windows))]
pub(super) struct Owner;
#[cfg(not(windows))]
pub(super) fn acquire(_: &str, _: &[String]) -> std::io::Result<Option<Owner>> {
    Ok(Some(Owner))
}
#[cfg(not(windows))]
pub(super) fn install(_: &str, _: &gpui_kit::Window) {}
#[cfg(not(windows))]
pub(super) fn shutdown() {}

#[cfg(test)]
mod common_tests {
    use super::{should_bypass, traces_from_args};
    use std::path::PathBuf;

    #[test]
    fn bypass_flags_allow_multi_instance_and_testing() {
        assert!(should_bypass(&["--new-window".into()]));
        assert!(should_bypass(&["--virtual-pair".into()]));
        assert!(should_bypass(&["--virtual-pair".into(), "--motion-bench".into()]));
        assert!(!should_bypass(&[]));
        assert!(!should_bypass(&["session.xlog".into()]));
    }

    #[test]
    fn forwarded_trace_paths_resolve_all_files_against_sender_cwd_in_order() {
        assert_eq!(
            traces_from_args("D:\\logs", &["capture.xlog".into()]),
            vec![PathBuf::from("D:\\logs").join("capture.xlog")]
        );
        assert_eq!(
            traces_from_args(
                "D:\\logs",
                &[
                    "a.trp".into(),
                    "--unknown".into(),
                    "C:\\abs\\b.xlog".into(),
                    "notes.txt".into(),
                    "sub\\c.CSV".into(),
                ]
            ),
            vec![
                PathBuf::from("D:\\logs").join("a.trp"),
                PathBuf::from("C:\\abs\\b.xlog"),
                PathBuf::from("D:\\logs").join("notes.txt"),
                PathBuf::from("D:\\logs").join("sub\\c.CSV"),
            ]
        );
        assert!(traces_from_args("D:\\logs", &["--unknown".into(), "notes.md".into()]).is_empty());
    }
}

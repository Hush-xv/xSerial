//! Windows COM backend with OVERLAPPED I/O, CancelIoEx cancellation, and
//! CM_Register_Notification hotplug watching. All COM I/O runs outside the GUI thread.
use super::{Config, Device};
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use windows_sys::Win32::{
    Devices::{Communication::*, DeviceAndDriverInstallation::*},
    Foundation::{
        CloseHandle, ERROR_IO_PENDING, ERROR_NO_MORE_ITEMS, ERROR_OPERATION_ABORTED,
        GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, WriteFile},
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Registry::*,
        Threading::{
            CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects,
            WaitForSingleObject,
        },
    },
};

struct List(HDEVINFO);
impl Drop for List {
    fn drop(&mut self) {
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

struct EventHandle(HANDLE);
// SAFETY: Win32 event handles may be signaled and waited on across threads.
unsafe impl Send for EventHandle {}
unsafe impl Sync for EventHandle {}

impl EventHandle {
    fn new_manual() -> io::Result<Self> {
        let h = unsafe { CreateEventW(null(), 1, 0, null()) };
        if h.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for EventHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Coordinates cross-thread cancellation without risking `CancelIoEx` on a
/// closed/reused HANDLE. `Port::drop` clears the handle under the lock before
/// closing `File`.
pub(super) struct CancelGate {
    handle: Mutex<Option<isize>>,
    event: EventHandle,
}

impl CancelGate {
    pub(super) fn new() -> io::Result<Self> {
        Ok(Self {
            handle: Mutex::new(None),
            event: EventHandle::new_manual()?,
        })
    }

    fn attach(&self, raw: HANDLE) {
        *self.handle.lock().unwrap_or_else(|e| e.into_inner()) = Some(raw as isize);
    }

    fn detach(&self) {
        *self.handle.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub(super) fn wait_cancel(&self, ms: u32) -> bool {
        // SAFETY: `self.event` lives as long as `CancelGate`.
        unsafe { WaitForSingleObject(self.event.0, ms) == WAIT_OBJECT_0 }
    }

    pub(super) fn cancel(&self) {
        // SAFETY: `self.event` lives as long as `CancelGate`.
        unsafe {
            SetEvent(self.event.0);
        }
        let guard = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(raw) = *guard {
            // SAFETY: `Port::drop` holds this mutex before clearing and closing `File`.
            unsafe {
                CancelIoEx(raw as HANDLE, null());
            }
        }
    }
}

fn string(buf: &[u16]) -> String {
    String::from_utf16_lossy(buf.split(|v| *v == 0).next().unwrap_or_default())
}

pub fn enumerate() -> io::Result<Vec<Device>> {
    let mut ports = Vec::new();
    // SAFETY: the list owns its handle, registry keys are closed immediately;
    // UTF-16 buffer capacities use bytes for registry calls and units for instance IDs.
    unsafe {
        let set = SetupDiGetClassDevsW(&GUID_DEVCLASS_PORTS, null(), null_mut(), DIGCF_PRESENT);
        if set == -1 {
            return Err(io::Error::last_os_error());
        }
        let list = List(set);
        for idx in 0.. {
            let mut info = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as _,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(list.0, idx, &mut info) == 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                    break;
                }
                return Err(err);
            }
            let key =
                SetupDiOpenDevRegKey(set, &info, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_QUERY_VALUE);
            if key as isize == -1 {
                continue;
            }
            let mut port = [0u16; 32];
            let mut bytes = size_of_val(&port) as u32;
            let rc = RegQueryValueExW(
                key,
                windows_sys::core::w!("PortName"),
                null(),
                null_mut(),
                port.as_mut_ptr().cast(),
                &mut bytes,
            );
            RegCloseKey(key);
            if rc != 0 {
                continue;
            }
            let Some(number) = string(&port)
                .strip_prefix("COM")
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| *n > 0)
            else {
                continue;
            };
            let mut id = [0u16; 512];
            let mut title = [0u16; 512];
            if SetupDiGetDeviceInstanceIdW(set, &info, id.as_mut_ptr(), id.len() as _, null_mut())
                == 0
            {
                continue;
            }
            let name = if SetupDiGetDeviceRegistryPropertyW(
                set,
                &info,
                SPDRP_FRIENDLYNAME,
                null_mut(),
                title.as_mut_ptr().cast(),
                size_of_val(&title) as _,
                null_mut(),
            ) != 0
            {
                string(&title)
            } else {
                format!("COM{number}")
            };
            ports.push(Device {
                number,
                name,
                instance: string(&id),
            });
        }
    }
    ports.sort_by_key(|d| d.number);
    Ok(ports)
}

/// Event-driven COM port arrival/removal watcher backed by `CM_Register_Notification`.
pub struct PortWatcher {
    notify: HCMNOTIFICATION,
    counter: *mut AtomicU64,
    seen: u64,
}

// SAFETY: `CM_Unregister_Notification` is thread-safe and `counter` is atomic.
unsafe impl Send for PortWatcher {}

unsafe extern "system" fn on_port_event(
    _notify: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _event_data: *const CM_NOTIFY_EVENT_DATA,
    _event_data_size: u32,
) -> u32 {
    if matches!(
        action,
        CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL | CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL
    ) && !context.is_null()
    {
        // SAFETY: `context` points to a live `AtomicU64` until `CM_Unregister_Notification` returns.
        unsafe {
            (*(context as *const AtomicU64)).fetch_add(1, Ordering::Release);
        }
    }
    0
}

impl PortWatcher {
    pub fn new() -> io::Result<Self> {
        // Standard Windows COM port device interface GUID: {86E0D1E0-8089-11D0-9CE4-08003E301F73}.
        const COMPORT_INTERFACE: windows_sys::core::GUID =
            windows_sys::core::GUID::from_u128(0x86e0_d1e0_8089_11d0_9ce4_0800_3e30_1f73);
        let counter = Box::into_raw(Box::new(AtomicU64::new(0)));
        let mut filter: CM_NOTIFY_FILTER = unsafe { std::mem::zeroed() };
        filter.cbSize = size_of::<CM_NOTIFY_FILTER>() as u32;
        filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE;
        filter.u.DeviceInterface.ClassGuid = COMPORT_INTERFACE;
        let mut notify: HCMNOTIFICATION = null_mut();
        let rc = unsafe {
            CM_Register_Notification(&filter, counter.cast(), Some(on_port_event), &mut notify)
        };
        if rc != CR_SUCCESS || notify.is_null() {
            // SAFETY: registration failed, so no callback can reference `counter`.
            unsafe {
                drop(Box::from_raw(counter));
            }
            return Err(io::Error::other(format!(
                "CM_Register_Notification failed (CR=0x{rc:X})"
            )));
        }
        Ok(Self {
            notify,
            counter,
            seen: 0,
        })
    }

    /// Returns `true` if one or more COM interface arrival/removal events
    /// arrived since the previous check.
    pub fn changed(&mut self) -> bool {
        // SAFETY: `counter` stays valid until `Drop`.
        let current = unsafe { (*self.counter).load(Ordering::Acquire) };
        if current != self.seen {
            self.seen = current;
            true
        } else {
            false
        }
    }
}

impl Drop for PortWatcher {
    fn drop(&mut self) {
        // SAFETY: `CM_Unregister_Notification` waits for any in-flight callback
        // to complete before returning, after which `counter` can be freed safely.
        unsafe {
            CM_Unregister_Notification(self.notify);
            drop(Box::from_raw(self.counter));
        }
    }
}

pub(super) struct Port {
    file: File,
    read_event: EventHandle,
    write_event: EventHandle,
    gate: Arc<CancelGate>,
}

impl Drop for Port {
    fn drop(&mut self) {
        // Detach before `self.file` closes the OS HANDLE.
        self.gate.detach();
    }
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Targeted single-port identity & collision verification: only queries
/// `SetupDiGetDeviceInstanceIdW` for devices whose `PortName` matches
/// `COM{device.number}`, skipping unrelated ports and never reading
/// `SPDRP_FRIENDLYNAME`. Preserves full conflict & hotplug-swap protection.
fn verify(device: &Device) -> io::Result<()> {
    let mut matched = 0usize;
    let mut same_instance = false;
    // SAFETY: `List` destroys `set` on drop; every opened registry key is closed immediately.
    unsafe {
        let set = SetupDiGetClassDevsW(&GUID_DEVCLASS_PORTS, null(), null_mut(), DIGCF_PRESENT);
        if set == -1 {
            return Err(io::Error::last_os_error());
        }
        let list = List(set);
        for idx in 0.. {
            let mut info = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as _,
                ..Default::default()
            };
            if SetupDiEnumDeviceInfo(list.0, idx, &mut info) == 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(ERROR_NO_MORE_ITEMS as i32) {
                    break;
                }
                return Err(err);
            }
            let key =
                SetupDiOpenDevRegKey(set, &info, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_QUERY_VALUE);
            if key as isize == -1 {
                continue;
            }
            let mut port = [0u16; 32];
            let mut bytes = size_of_val(&port) as u32;
            let rc = RegQueryValueExW(
                key,
                windows_sys::core::w!("PortName"),
                null(),
                null_mut(),
                port.as_mut_ptr().cast(),
                &mut bytes,
            );
            RegCloseKey(key);
            if rc != 0 {
                continue;
            }
            let Some(number) = string(&port)
                .strip_prefix("COM")
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| *n > 0)
            else {
                continue;
            };
            if number != device.number {
                continue;
            }
            matched += 1;
            if matched > 1 {
                return Err(io::Error::other("设备已变化或端口冲突，请重新选择"));
            }
            let mut id = [0u16; 512];
            if SetupDiGetDeviceInstanceIdW(set, &info, id.as_mut_ptr(), id.len() as _, null_mut())
                != 0
                && string(&id) == device.instance
            {
                same_instance = true;
            }
        }
    }
    if matched != 1 || !same_instance {
        return Err(io::Error::other("设备已变化或端口冲突，请重新选择"));
    }
    Ok(())
}

pub(super) fn connect(
    device: &Device,
    c: Config,
    gate: Arc<CancelGate>,
    recent_close: bool,
) -> io::Result<Port> {
    if !c.valid() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    verify(device)?;
    let path = format!(r"\\.\COM{}", device.number);
    let file = super::open_with_retry(
        recent_close,
        || {
            OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OVERLAPPED)
                .open(&path)
        },
        |ms| gate.wait_cancel(ms),
    )
    .map_err(|e| {
        if matches!(e.raw_os_error(), Some(5 | 32)) {
            io::Error::other(format!("端口被占用或访问被拒绝 · {e}"))
        } else {
            e
        }
    })?;
    verify(device)?;
    let h = file.as_raw_handle();
    // SAFETY: `file` owns this OVERLAPPED handle throughout. Never pulse the control lines.
    unsafe {
        let mut state = DCB {
            DCBlength: size_of::<DCB>() as _,
            ..Default::default()
        };
        check(GetCommState(h, &mut state))?;
        state.BaudRate = c.baud;
        state.ByteSize = c.bits;
        state.Parity = c.parity;
        state.StopBits = if c.stops == 1 {
            ONESTOPBIT
        } else {
            TWOSTOPBITS
        };
        // DCB fBinary, fParity, fOutxCtsFlow, fDtrControl, fOutX/fInX, fRtsControl.
        // Never inherit a previous application's asserted control lines.
        let line = |mode: u8, shift: u32| u32::from(mode == 2) << shift;
        let mut flags = 1 | (u32::from(c.parity != 0) << 1) | line(c.dtr, 4);
        flags |= if c.flow == 1 {
            (1 << 2) | (2 << 12)
        } else {
            line(c.rts, 12)
        };
        if c.flow == 2 {
            flags |= 3 << 8;
            state.XonChar = 17;
            state.XoffChar = 19;
            state.XonLim = 128;
            state.XoffLim = 128;
        }
        state._bitfield = flags;
        check(SetCommState(h, &state))?;
        let mut actual = state;
        check(GetCommState(h, &mut actual))?;
        if actual.BaudRate != state.BaudRate
            || actual.ByteSize != state.ByteSize
            || actual.Parity != state.Parity
            || actual.StopBits != state.StopBits
            || (actual._bitfield ^ flags) & 0x333f != 0
        {
            return Err(io::Error::other("驱动未接受所选参数"));
        }
        check(SetCommTimeouts(
            h,
            &COMMTIMEOUTS {
                ReadIntervalTimeout: u32::MAX,
                ReadTotalTimeoutMultiplier: u32::MAX,
                ReadTotalTimeoutConstant: 12,
                WriteTotalTimeoutMultiplier: 12000u32.div_ceil(c.baud),
                WriteTotalTimeoutConstant: 500,
            },
        ))?;
    }
    Port::from_file(file, gate)
}

impl Port {
    fn from_file(file: File, gate: Arc<CancelGate>) -> io::Result<Self> {
        let read_event = EventHandle::new_manual()?;
        let write_event = EventHandle::new_manual()?;
        gate.attach(file.as_raw_handle());
        Ok(Self {
            file,
            read_event,
            write_event,
            gate,
        })
    }

    pub(super) fn line_status(&mut self) -> io::Result<(u32, bool)> {
        let mut flags = 0;
        let mut stat = COMSTAT::default();
        // SAFETY: owned live handle and writable status outputs.
        check(unsafe { ClearCommError(self.file.as_raw_handle(), &mut flags, &mut stat) })?;
        Ok((flags, stat.cbInQue != 0))
    }

    /// Asserts a UART line BREAK condition for `duration_ms` (interruptible on close)
    /// and always clears it before returning so TX is never left stuck low.
    pub(super) fn send_break(&mut self, duration_ms: u32) -> io::Result<()> {
        let h = self.file.as_raw_handle();
        // SAFETY: owned live COM handle; ClearCommBreak is always executed even on cancel.
        check(unsafe { SetCommBreak(h) })?;
        // SAFETY: the cancellation event remains owned by this port's gate.
        let wait = match unsafe { WaitForSingleObject(self.gate.event.0, duration_ms.clamp(50, 1000)) } {
            WAIT_TIMEOUT => Ok(()),
            WAIT_OBJECT_0 => Err(io::Error::new(io::ErrorKind::Interrupted, "已取消")),
            _ => Err(io::Error::last_os_error()),
        };
        check(unsafe { ClearCommBreak(h) })?;
        wait
    }

    /// Waits for an in-flight OVERLAPPED operation to finish or cancels it via
    /// `CancelIoEx`, ALWAYS calling `GetOverlappedResult(..., TRUE)` before
    /// returning so the kernel never retains a pointer to the caller's buffer.
    fn finish_overlapped(
        &self,
        io_event: HANDLE,
        ov: &mut OVERLAPPED,
        immediate_ok: i32,
        mut transferred: u32,
    ) -> io::Result<usize> {
        let h = self.file.as_raw_handle();
        if immediate_ok != 0 {
            return Ok(transferred as usize);
        }
        let err = unsafe { GetLastError() };
        if err != ERROR_IO_PENDING {
            return if err == ERROR_OPERATION_ABORTED {
                Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"))
            } else {
                Err(io::Error::from_raw_os_error(err as i32))
            };
        }
        let handles = [io_event, self.gate.event.0];
        let wait = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
        if wait != WAIT_OBJECT_0 {
            // Cancel triggered or wait error: cancel this specific OVERLAPPED and
            // block in GetOverlappedResult until the driver drops buffer references.
            unsafe {
                CancelIoEx(h, ov);
            }
        }
        let ok = unsafe { GetOverlappedResult(h, ov, &mut transferred, 1) };
        if ok != 0 {
            Ok(transferred as usize)
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_OPERATION_ABORTED {
                Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"))
            } else {
                Err(io::Error::from_raw_os_error(err as i32))
            }
        }
    }
}

impl Read for Port {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(u32::MAX as usize) as u32;
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = self.read_event.0;
        let mut transferred = 0u32;
        // SAFETY: `buf` and `ov` stay pinned on this stack frame until
        // `finish_overlapped` completes `GetOverlappedResult(..., TRUE)`.
        let ok = unsafe {
            ResetEvent(self.read_event.0);
            ReadFile(
                self.file.as_raw_handle(),
                buf.as_mut_ptr(),
                len,
                &mut transferred,
                &mut ov,
            )
        };
        self.finish_overlapped(self.read_event.0, &mut ov, ok, transferred)
    }
}

impl Write for Port {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.is_empty() {
            return Ok(0);
        }
        let len = data.len().min(u32::MAX as usize) as u32;
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = self.write_event.0;
        let mut transferred = 0u32;
        // SAFETY: `data` and `ov` stay valid until `finish_overlapped` returns.
        let ok = unsafe {
            ResetEvent(self.write_event.0);
            WriteFile(
                self.file.as_raw_handle(),
                data.as_ptr(),
                len,
                &mut transferred,
                &mut ov,
            )
        };
        self.finish_overlapped(self.write_event.0, &mut ov, ok, transferred)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::FromRawHandle;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_GENERIC_READ, FILE_GENERIC_WRITE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    #[test]
    fn port_watcher_registers_and_unregisters_cleanly() {
        let mut watcher = PortWatcher::new().expect("CM_Register_Notification should succeed");
        assert!(!watcher.changed());
        drop(watcher);
    }

    #[test]
    fn overlapped_pipe_read_write_and_cancel_interrupts_immediately() {
        let name: Vec<u16> = format!(r"\\.\pipe\xserial-ov-test-{}", std::process::id())
            .encode_utf16()
            .chain([0])
            .collect();
        let server_raw = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                4096,
                4096,
                0,
                null(),
            )
        };
        assert_ne!(server_raw, INVALID_HANDLE_VALUE);
        let server_file = unsafe { File::from_raw_handle(server_raw) };

        let client_raw = unsafe {
            CreateFileW(
                name.as_ptr(),
                FILE_GENERIC_READ | FILE_GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            )
        };
        assert_ne!(client_raw, INVALID_HANDLE_VALUE);
        let client_file = unsafe { File::from_raw_handle(client_raw) };

        let mut connect_ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        let _ = unsafe { ConnectNamedPipe(server_file.as_raw_handle(), &mut connect_ov) };

        let gate_s = Arc::new(CancelGate::new().unwrap());
        let gate_c = Arc::new(CancelGate::new().unwrap());
        let mut server = Port::from_file(server_file, gate_s).unwrap();
        let mut client = Port::from_file(client_file, gate_c.clone()).unwrap();

        // 1. Round-trip overlapped write + read
        let payload = b"xSerial OVERLAPPED check 12345";
        assert_eq!(server.write(payload).unwrap(), payload.len());
        let mut dst = [0u8; 64];
        let n = client.read(&mut dst).unwrap();
        assert_eq!(&dst[..n], payload);

        // 2. Blocking overlapped read must be interrupted promptly by CancelIoEx
        let cancel_handle = gate_c;
        let started = Instant::now();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            cancel_handle.cancel();
        });
        let err = client.read(&mut dst).expect_err("read must be cancelled");
        canceller.join().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "cancellation took too long: {:?}",
            started.elapsed()
        );
    }
}

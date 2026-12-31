//! A link owns exactly one worker. Replies never cross connection generations.
use std::{
    io::{self, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
#[cfg(windows)]
mod native;
pub mod network;
#[cfg(windows)]
pub use native::{PortWatcher, enumerate};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub number: u32,
    pub name: String,
    pub instance: String,
}
impl Device {
    pub fn identity(&self) -> String {
        let mut vid = None;
        let mut pid = None;
        for field in self.instance.split(['\\', '&', '+']) {
            if let Some(v) = field.strip_prefix("VID_") {
                vid = Some(v)
            }
            if let Some(p) = field.strip_prefix("PID_") {
                pid = Some(p)
            }
        }
        let (Some(vid), Some(pid)) = (vid, pid) else {
            return self.instance.clone();
        };
        // Windows may invent a location-dependent instance suffix; do not label it a serial.
        let suffix = self.instance.rsplit('\\').next().unwrap_or_default();
        if self.instance.starts_with("USB\\") && !suffix.contains('&') && !suffix.is_empty() {
            format!("VID {vid} · PID {pid} · SN {suffix}")
        } else {
            format!("VID {vid} · PID {pid} · 实例 {suffix}")
        }
    }
}
#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub baud: u32,
    pub bits: u8,
    pub parity: u8,
    pub stops: u8,
    pub flow: u8,
    // 0 clears by default. Legacy 1 also clears. Only 2 asserts.
    pub dtr: u8,
    pub rts: u8,
    pub codec: u8,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            baud: 115200,
            bits: 8,
            stops: 1,
            parity: 0,
            flow: 0,
            dtr: 0,
            rts: 0,
            codec: 0,
        }
    }
}
impl Config {
    pub fn valid(self) -> bool {
        self.baud > 0
            && (5..=8).contains(&self.bits)
            && (1..=2).contains(&self.stops)
            && !(self.bits == 5 && self.stops == 2)
            && self.parity < 5
            && self.flow < 3
            && self.dtr < 3
            && self.rts < 3
            && self.codec < 3
            && (self.flow != 1 || self.rts == 0)
    }
}
/// Each bit is a driver observation, not a byte count or an exact wire offset.
#[derive(Clone, Copy, Debug)]
pub struct LineFault(u32);
impl LineFault {
    pub const LABELS: [&'static str; 5] = ["驱动溢出", "硬件溢出", "校验错误", "帧错误", "BREAK"];
    pub fn bits(self) -> u32 {
        self.0
    }
    pub fn overflow(self) -> bool {
        self.0 & 3 != 0
    }
    pub fn description(self) -> String {
        Self::LABELS
            .iter()
            .enumerate()
            .filter_map(|(i, &s)| (self.0 & (1 << i) != 0).then_some(s))
            .collect::<Vec<_>>()
            .join("、")
    }
}
pub enum Event {
    Line(SystemTime, LineFault),
    Open,
    BreakComplete(u32),
    Rx((SystemTime, Instant), Vec<u8>),
    Written((SystemTime, Instant), usize),
    End(String),
}
// Limit both large transfers and the number of separately timestamped small reads.
// The old 128 slots held 1 MiB only if every read filled the 8 KiB buffer.
pub const RX_BYTES: usize = 1024 * 1024;
pub const EVENT_LIMIT: usize = 4096;
// The slot stays reserved until the consumer drains the completion event.
const BREAK_IN_FLIGHT: u32 = 1;
#[derive(Default)]
struct Meter {
    events: AtomicUsize,
    high_events: AtomicUsize,
    high_bytes: AtomicUsize,
    wait_us: AtomicUsize,
    write_us: AtomicUsize,
}
#[derive(Clone, Copy, Default)]
pub struct Water {
    pub bytes: usize,
    pub events: usize,
    pub peak_bytes: usize,
    pub peak_events: usize,
    pub peak_wait_us: usize,
    pub peak_write_us: usize,
}
impl Water {
    pub fn percent(self) -> usize {
        (self.bytes * 100 / RX_BYTES).max(self.events * 100 / EVENT_LIMIT)
    }
}
#[derive(Clone, Copy, PartialEq)]
enum IoMode {
    Plain,
    Coalesced,
    Tcp,
    Udp,
}
struct Publisher(
    SyncSender<Event>,
    Arc<Meter>,
    Option<Arc<dyn Fn() + Send + Sync>>,
);
impl Publisher {
    fn send(&self, event: Event) -> Result<(), mpsc::SendError<Event>> {
        let n = self.1.events.fetch_add(1, Ordering::Relaxed) + 1;
        let sent = self.0.send(event);
        if sent.is_ok() {
            self.1
                .high_events
                .fetch_max(n.min(EVENT_LIMIT), Ordering::Relaxed);
            if let Some(wake) = &self.2 {
                wake();
            }
        } else {
            self.1.events.fetch_sub(1, Ordering::Relaxed);
        }
        sent
    }
    fn try_send(&self, event: Event) -> Result<(), mpsc::TrySendError<Event>> {
        let n = self.1.events.fetch_add(1, Ordering::Relaxed) + 1;
        let sent = self.0.try_send(event);
        if sent.is_ok() {
            // Wake a sleeping consumer once per burst, including when it drained
            // the preceding event while this producer was publishing.
            if (n == 1 || self.1.events.load(Ordering::Relaxed) == 1)
                && let Some(wake) = &self.2
            {
                wake();
            }
            self.1
                .high_events
                .fetch_max(n.min(EVENT_LIMIT), Ordering::Relaxed);
        } else {
            self.1.events.fetch_sub(1, Ordering::Relaxed);
        }
        sent
    }
}

/// Bounded, cancel-interruptible open retry ONLY for immediate reopen of a port
/// that this same session just closed (handles USB-serial drivers that need
/// 10–80 ms after `CloseHandle` to finalize IRP teardown).
pub(crate) fn open_with_retry<T>(
    recent_close: bool,
    mut open: impl FnMut() -> io::Result<T>,
    mut wait_cancel: impl FnMut(u32) -> bool,
) -> io::Result<T> {
    const RETRIES: usize = 4;
    const STEP_MS: u32 = 25;
    let max_attempts = if recent_close { RETRIES + 1 } else { 1 };
    for attempt in 0..max_attempts {
        match open() {
            Ok(v) => return Ok(v),
            Err(e) => {
                let transient_busy = matches!(e.raw_os_error(), Some(5 | 32))
                    || e.kind() == io::ErrorKind::PermissionDenied;
                if attempt + 1 < max_attempts && transient_busy {
                    if wait_cancel(STEP_MS) {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "已取消"));
                    }
                    continue;
                }
                return Err(e);
            }
        }
    }
    unreachable!()
}
pub struct Link {
    meter: Arc<Meter>,
    tx: SyncSender<(Vec<u8>, usize)>,
    worker: thread::Thread,
    events: Receiver<Event>,
    queued: Arc<AtomicUsize>,
    break_ms: Option<Arc<AtomicU32>>,
    stop: Option<mpsc::Sender<()>>,
    cancel: Option<Arc<dyn Fn() + Send + Sync>>,
}
impl Link {
    pub fn water(&self) -> Water {
        Water {
            bytes: self.queued.load(Ordering::Relaxed).min(RX_BYTES),
            events: self.meter.events.load(Ordering::Relaxed).min(EVENT_LIMIT),
            peak_bytes: self.meter.high_bytes.load(Ordering::Relaxed),
            peak_wait_us: self.meter.wait_us.load(Ordering::Relaxed),
            peak_write_us: self.meter.write_us.load(Ordering::Relaxed),
            peak_events: self.meter.high_events.load(Ordering::Relaxed),
        }
    }
    pub fn try_event(&self) -> Result<Event, TryRecvError> {
        let event = self.events.try_recv()?;
        if matches!(event, Event::BreakComplete(_))
            && let Some(slot) = &self.break_ms
        {
            slot.store(0, Ordering::Release);
        }
        self.meter.events.fetch_sub(1, Ordering::Relaxed);
        if let Event::Rx((_, at), data) = &event {
            self.meter.wait_us.fetch_max(
                at.elapsed().as_micros().min(usize::MAX as u128) as usize,
                Ordering::Relaxed,
            );
            self.queued.fetch_sub(data.len(), Ordering::Relaxed);
        }
        Ok(event)
    }
    pub fn send(&self, data: Vec<u8>) -> bool {
        self.submit(data, 8192)
    }
    /// Requests a physical UART BREAK signal (clamped to 50..=1000 ms).
    /// Acceptance only. The result arrives as BreakComplete or End.
    pub fn send_break(&self, ms: u32) -> bool {
        let Some(slot) = &self.break_ms else {
            return false;
        };
        if self.stop.is_none()
            || slot.compare_exchange(0, ms.clamp(50, 1000), Ordering::AcqRel, Ordering::Acquire).is_err()
        {
            return false;
        }
        self.worker.unpark();
        true
    }
    pub fn break_pending(&self) -> bool {
        self.break_ms.as_ref().is_some_and(|slot| slot.load(Ordering::Acquire) != 0)
    }
    // Preserve packet acknowledgements and inter-packet gaps. Yield to RX
    // between file writes (~20 ms at 8N1, subject to the bounds and driver).
    pub fn send_file(&self, data: Vec<u8>, baud: u32) -> bool {
        self.submit(data, (baud as usize / 500).clamp(64, 2048))
    }
    fn submit(&self, data: Vec<u8>, step: usize) -> bool {
        let sent = self.stop.is_some()
            && !data.is_empty()
            && data.len() <= 8192
            && self.tx.try_send((data, step)).is_ok();
        if sent {
            self.worker.unpark();
        }
        sent
    }
    pub fn close(&mut self) {
        self.stop.take();
        if let Some(cancel) = self.cancel.take() {
            cancel();
        }
        self.worker.unpark();
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        self.close();
    }
}
impl Link {
    #[cfg(test)]
    fn start<T: Read + Write + 'static>(
        open: impl FnOnce() -> io::Result<T> + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_checked(open, |_| Ok(0))
    }
    #[cfg(test)]
    fn start_checked<T: Read + Write + 'static>(
        open: impl FnOnce() -> io::Result<T> + Send + 'static,
        mut status: impl FnMut(&mut T) -> io::Result<u32> + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_io(
            open,
            move |p| Ok((status(p)?, true)),
            |p, buf, _| p.read(buf),
            None,
        )
    }
    #[cfg(test)]
    fn start_io<T: Read + Write + 'static>(
        open: impl FnOnce() -> io::Result<T> + Send + 'static,
        status: impl FnMut(&mut T) -> io::Result<(u32, bool)> + Send + 'static,
        read: fn(&mut T, &mut [u8], bool) -> io::Result<usize>,
        cancel: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Self> {
        Self::start_io_mode(open, status, read, None, cancel, IoMode::Plain, None)
    }
    fn start_io_mode<T: Read + Write + 'static>(
        open: impl FnOnce() -> io::Result<T> + Send + 'static,
        mut status: impl FnMut(&mut T) -> io::Result<(u32, bool)> + Send + 'static,
        read: fn(&mut T, &mut [u8], bool) -> io::Result<usize>,
        on_break: Option<fn(&mut T, u32) -> io::Result<()>>,
        cancel: Option<Arc<dyn Fn() + Send + Sync>>,
        mode: IoMode,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Self> {
        let (tx, requests) = mpsc::sync_channel::<(Vec<u8>, usize)>(1);
        let (result, events) = mpsc::sync_channel(EVENT_LIMIT);
        let meter = Arc::new(Meter::default());
        let result = Publisher(result, meter.clone(), wake);
        let queued = Arc::new(AtomicUsize::new(0));
        let backlog = Arc::clone(&queued);
        let break_ms = on_break.map(|_| Arc::new(AtomicU32::new(0)));
        let break_slot = break_ms.clone();
        let (stop, exit) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("serial-io".into())
            .spawn(move || {
                let pump = || -> io::Result<String> {
                    if exit.try_recv() != Err(TryRecvError::Empty) {
                        return Ok("已取消".into());
                    }
                    let mut port = open()?;
                    if result.send(Event::Open).is_err() {
                        return Ok(String::new());
                    }
                    let mut buf = [0; 8192];
                    let mut writing = None;
                    let mut confirmed = 0;
                    let mut rx_batch: Vec<u8> = Vec::with_capacity(4096);
                    let mut blocked_since = None;
                    let mut rx_batch_since: Option<(SystemTime, Instant)> = None;
                    const COALESCE_BYTES: usize = 4096;
                    const COALESCE_WINDOW: Duration = Duration::from_millis(2);
                    let flush_rx = |rx_batch: &mut Vec<u8>,
                                    rx_batch_since: &mut Option<(SystemTime, Instant)>,
                                    result: &Publisher,
                                    backlog: &Arc<AtomicUsize>|
                     -> Option<String> {
                        if rx_batch.is_empty() {
                            return None;
                        }
                        let stamp = rx_batch_since.take().expect("RX batch has a first byte");
                        let n = rx_batch.len();
                        let overflow = || format!("接收队列溢出 · 至少丢失 {n} B，已断开");
                        let before = backlog.fetch_add(n, Ordering::Relaxed);
                        if before > RX_BYTES - n {
                            backlog.fetch_sub(n, Ordering::Relaxed);
                            rx_batch.clear();
                            return Some(overflow());
                        }
                        let chunk =
                            std::mem::replace(rx_batch, Vec::with_capacity(COALESCE_BYTES));
                        if let Err(err) = result.try_send(Event::Rx(
                            stamp,
                            chunk,
                        )) {
                            backlog.fetch_sub(n, Ordering::Relaxed);
                            return Some(match err {
                                mpsc::TrySendError::Full(_) => overflow(),
                                mpsc::TrySendError::Disconnected(_) => String::new(),
                            });
                        }
                        result.1.high_bytes.fetch_max(before + n, Ordering::Relaxed);
                        None
                    };
                    let mut run = || -> io::Result<String> {
                        while exit.try_recv() == Err(TryRecvError::Empty) {
                            if writing.is_none()
                                && let Some(slot) = &break_slot
                                && let Some(do_break) = on_break
                            {
                                let ms = slot.load(Ordering::Acquire);
                                if ms > BREAK_IN_FLIGHT {
                                    slot.store(BREAK_IN_FLIGHT, Ordering::Release);
                                    do_break(&mut port, ms)
                                        .map_err(|e| io::Error::other(format!("Break 未完成 · {e}")))?;
                                    if result.send(Event::BreakComplete(ms)).is_err() {
                                        break;
                                    }
                                }
                            }
                            if let Some((data, step)) =
                                writing.take().or_else(|| requests.try_recv().ok())
                            {
                                if let Some(msg) = flush_rx(
                                    &mut rx_batch,
                                    &mut rx_batch_since,
                                    &result,
                                    &backlog,
                                ) {
                                    return Ok(msg);
                                }
                                if exit.try_recv() != Err(TryRecvError::Empty) {
                                    break;
                                }
                                let end = (confirmed + step).min(data.len());
                                let start = Instant::now();
                                // Nonblocking sockets may decline a write with WouldBlock.
                                // Keep draining RX between attempts and never re-send any
                                // already-confirmed prefix.
                                let result_write = port.write(&data[confirmed..end]);
                                if matches!(mode, IoMode::Tcp | IoMode::Udp)
                                    && matches!(&result_write, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
                                {
                                    let since = blocked_since.get_or_insert(start);
                                    if since.elapsed() >= Duration::from_secs(3) {
                                        let total = std::mem::take(&mut confirmed);
                                        if total == 0 {
                                            return Ok("网络写入等待超时 · 本包未写入，已停止".into());
                                        }
                                        let _ = result.send(Event::Written(
                                            (SystemTime::now(), Instant::now()),
                                            total,
                                        ));
                                        return Ok(format!(
                                            "网络写入等待超时 · 部分写入 {total}/{} B · 已停止，未重发",
                                            data.len()
                                        ));
                                    }
                                    writing = Some((data, step));
                                } else {
                                    blocked_since = None;
                                    let n = result_write.map_err(|e| {
                                        io::Error::other(format!("写入结果未知，未重发 · {e}"))
                                    })?;
                                    result.1.write_us.fetch_max(
                                        start.elapsed().as_micros().min(usize::MAX as u128) as usize,
                                        Ordering::Relaxed,
                                    );
                                    confirmed += n;
                                    let continue_write = if mode == IoMode::Tcp {
                                        n > 0 && confirmed < data.len()
                                    } else {
                                        confirmed == end && end < data.len()
                                    };
                                    if continue_write {
                                        writing = Some((data, step));
                                    } else {
                                        let total = std::mem::take(&mut confirmed);
                                        if result
                                            .send(Event::Written(
                                                (SystemTime::now(), Instant::now()),
                                                total,
                                            ))
                                            .is_err()
                                        {
                                            break;
                                        }
                                        if total != data.len() {
                                            return Ok(format!(
                                                "部分写入 {total}/{} B · 已停止，未重发",
                                                data.len()
                                            ));
                                        }
                                    }
                                }
                            }
                            let (flags, ready) = status(&mut port)?;
                            if flags & !0x1f != 0 {
                                return Ok(format!("未知通信错误 0x{flags:X} · 已断开"));
                            }
                            if flags != 0 {
                                if let Some(msg) = flush_rx(
                                    &mut rx_batch,
                                    &mut rx_batch_since,
                                    &result,
                                    &backlog,
                                ) {
                                    return Ok(msg);
                                }
                                if let Err(err) = result
                                    .try_send(Event::Line(SystemTime::now(), LineFault(flags)))
                                {
                                    return Ok(match err {
                                        mpsc::TrySendError::Full(_) => {
                                            format!("事件队列溢出 · 线路异常 0x{flags:X} · 已断开")
                                        }
                                        mpsc::TrySendError::Disconnected(_) => String::new(),
                                    });
                                }
                            }
                            if writing.is_some() && !ready {
                                if let Some(msg) = flush_rx(
                                    &mut rx_batch,
                                    &mut rx_batch_since,
                                    &result,
                                    &backlog,
                                ) {
                                    return Ok(msg);
                                }
                                continue;
                            }
                            let n = match read(&mut port, &mut buf, writing.is_none()) {
                                Ok(n) => n,
                                Err(e)
                                    if e.kind() == io::ErrorKind::Interrupted
                                        && exit.try_recv() != Err(TryRecvError::Empty) =>
                                {
                                    break;
                                }
                                Err(e) => return Err(e),
                            };
                            if n == 0 {
                                if blocked_since.is_some() {
                                    thread::park_timeout(Duration::from_millis(2));
                                }
                                if let Some(msg) = flush_rx(
                                    &mut rx_batch,
                                    &mut rx_batch_since,
                                    &result,
                                    &backlog,
                                ) {
                                    return Ok(msg);
                                }
                                continue;
                            }
                            if mode == IoMode::Coalesced {
                                // Low-latency idle path: first packet on an empty queue with no
                                // pending driver bytes goes straight through; bursty small packets
                                // coalesce up to 4 KiB / 2 ms to avoid exhausting 4096 event slots.
                                let should_coalesce = n < COALESCE_BYTES
                                    && (backlog.load(Ordering::Relaxed) > 0
                                        || !rx_batch.is_empty()
                                        || ready);
                                if should_coalesce {
                                    rx_batch.extend_from_slice(&buf[..n]);
                                    let (_, since) = *rx_batch_since.get_or_insert_with(|| (SystemTime::now(), Instant::now()));
                                    if (rx_batch.len() >= COALESCE_BYTES
                                        || since.elapsed() >= COALESCE_WINDOW)
                                        && let Some(msg) = flush_rx(
                                            &mut rx_batch,
                                            &mut rx_batch_since,
                                            &result,
                                            &backlog,
                                        )
                                    {
                                        return Ok(msg);
                                    }
                                    continue;
                                }
                                if let Some(msg) = flush_rx(
                                    &mut rx_batch,
                                    &mut rx_batch_since,
                                    &result,
                                    &backlog,
                                ) {
                                    return Ok(msg);
                                }
                            }
                            // Only this worker adds bytes. Reserve before publishing to the consumer.
                            let overflow = || format!("接收队列溢出 · 至少丢失 {n} B，已断开");
                            let before = backlog.fetch_add(n, Ordering::Relaxed);
                            if before > RX_BYTES - n {
                                backlog.fetch_sub(n, Ordering::Relaxed);
                                return Ok(overflow());
                            }
                            if let Err(err) = result.try_send(Event::Rx(
                                (SystemTime::now(), Instant::now()),
                                buf[..n].to_vec(),
                            )) {
                                backlog.fetch_sub(n, Ordering::Relaxed);
                                return Ok(match err {
                                    mpsc::TrySendError::Full(_) => overflow(),
                                    mpsc::TrySendError::Disconnected(_) => String::new(),
                                });
                            }
                            result.1.high_bytes.fetch_max(before + n, Ordering::Relaxed);
                        }
                        if let Some(msg) = flush_rx(
                            &mut rx_batch,
                            &mut rx_batch_since,
                            &result,
                            &backlog,
                        ) {
                            return Ok(msg);
                        }
                        Ok("已断开".into())
                    };
                    let outcome = run();
                    // Always flush any coalesced RX tail before reporting End or disconnect error.
                    let _ = flush_rx(&mut rx_batch, &mut rx_batch_since, &result, &backlog);
                    // Even a read error or shutdown between writes must report the known prefix.
                    if confirmed != 0 {
                        let _ = result.send(Event::Written(
                            (SystemTime::now(), Instant::now()),
                            confirmed,
                        ));
                    }
                    outcome
                };
                let reason = pump().unwrap_or_else(|e| format!("已断开 · {e}"));
                let _ = result.send(Event::End(reason));
            })?;
        Ok(Self {
            tx,
            worker: worker.thread().clone(),
            events,
            queued,
            break_ms,
            meter,
            stop: Some(stop),
            cancel,
        })
    }
    #[cfg(windows)]
    pub fn open(device: Device, cfg: Config) -> io::Result<Self> {
        Self::open_with_options(device, cfg, false, None)
    }
    #[cfg(windows)]
    pub fn open_with_options(
        device: Device,
        cfg: Config,
        recent_close: bool,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Self> {
        let gate = Arc::new(native::CancelGate::new()?);
        let cancel_gate = gate.clone();
        Self::start_io_mode(
            move || native::connect(&device, cfg, gate, recent_close),
            native::Port::line_status,
            |port, buf, _| port.read(buf),
            Some(native::Port::send_break),
            Some(Arc::new(move || cancel_gate.cancel())),
            IoMode::Coalesced,
            wake,
        )
    }
}
#[cfg(not(windows))]
pub fn enumerate() -> io::Result<Vec<Device>> {
    Err(io::ErrorKind::Unsupported.into())
}
#[cfg(not(windows))]
pub struct PortWatcher;
#[cfg(not(windows))]
impl PortWatcher {
    pub fn new() -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn changed(&mut self) -> bool {
        false
    }
}
#[cfg(not(windows))]
impl Link {
    pub fn open(_: Device, _: Config) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn open_with_options(
        _: Device,
        _: Config,
        _: bool,
        _: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

// Two crossed bounded byte streams exercise the same worker, without a driver or device.
struct Wire(
    SyncSender<Vec<u8>>,
    Receiver<Vec<u8>>,
    Arc<std::sync::OnceLock<thread::Thread>>,
);
impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.1.try_recv() {
            Ok(data) => {
                buf[..data.len()].copy_from_slice(&data);
                Ok(data.len())
            }
            Err(TryRecvError::Empty) => Ok(0),
            Err(_) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}
impl Write for Wire {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0
            .try_send(data.to_vec())
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        if let Some(peer) = self.2.get() {
            peer.unpark();
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub fn virtual_pair() -> io::Result<(Link, Link)> {
    virtual_pair_with_wake(None)
}

/// Notify a desktop consumer on the first queued event, just like native ports.
pub fn virtual_pair_with_wake(wake: Option<Arc<dyn Fn() + Send + Sync>>) -> io::Result<(Link, Link)> {
    let (a, x) = mpsc::sync_channel(128);
    let (b, y) = mpsc::sync_channel(128);
    let left = Arc::new(std::sync::OnceLock::new());
    let right = Arc::new(std::sync::OnceLock::new());
    let start = |wire: Wire| {
        Link::start_io_mode(
            move || Ok(wire),
            |_| Ok((0, true)),
            |wire, buf, idle| {
                let n = wire.read(buf)?;
                if n == 0 && idle {
                    thread::park_timeout(Duration::from_millis(10));
                }
                Ok(n)
            },
            None,
            None,
            IoMode::Plain,
            wake.clone(),
        )
    };
    let first = start(Wire(a, y, right.clone()))?;
    let second = start(Wire(b, x, left.clone()))?;
    let _ = left.set(first.worker.clone());
    let _ = right.set(second.worker.clone());
    Ok((first, second))
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Inject {
        reads: usize,
        size: usize,
        writes: Arc<AtomicUsize>,
    }
    impl Read for Inject {
        fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
            if self.reads == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.reads -= 1;
            if self.size == 0 {
                thread::yield_now();
            }
            dst[..self.size].fill(42);
            Ok(self.size)
        }
    }
    impl Write for Inject {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.writes.fetch_add(1, Ordering::Relaxed);
            Ok(data.len() - 1)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    fn next(link: &Link) -> Event {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            match link.try_event() {
                Ok(e) => return e,
                Err(TryRecvError::Empty) if Instant::now() < until => thread::yield_now(),
                _ => panic!("missing worker event"),
            }
        }
    }
    #[test]
    fn break_is_exclusive_until_receipt_and_failure_never_reports_success() {
        let mut link = Link::start_io_mode(
            || Ok(io::Cursor::new(Vec::<u8>::new())),
            |_| Ok((0, false)),
            |_, _, _| {
                thread::park_timeout(Duration::from_millis(5));
                Ok(0)
            },
            Some(|port: &mut io::Cursor<Vec<u8>>, ms| {
                if port.position() != 0 {
                    return Err(io::Error::other("clear failed"));
                }
                port.set_position(ms as u64);
                Ok(())
            }),
            None, IoMode::Plain, None,
        ).unwrap();
        assert!(matches!(next(&link), Event::Open));
        assert!(link.send_break(250));
        assert!(link.break_pending());
        assert!(!link.send_break(500));
        assert!(matches!(next(&link), Event::BreakComplete(250)));
        assert!(!link.break_pending());
        assert!(link.send_break(250));
        assert!(matches!(next(&link), Event::End(s) if s.contains("clear failed")));
        link.close();
        assert!(!link.send_break(250));
    }

    #[test]
    fn rx_burst_wakes_only_on_first_queued_event() {
        let (tx, _rx) = mpsc::sync_channel(4);
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let p = Publisher(tx, Arc::new(Meter::default()), Some(Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        })));
        for _ in 0..3 {
            assert!(p.try_send(Event::Rx((SystemTime::now(), Instant::now()), vec![1])).is_ok());
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn network_backpressure_keeps_reading_and_never_replays_partial_write() {
        struct Peer(u8);
        impl Read for Peer {
            fn read(&mut self, b:&mut [u8]) -> io::Result<usize> {
                if self.0 == 1 {
                    self.0 = 2;
                    b[0] = 42;
                    return Ok(1);
                }
                thread::park_timeout(Duration::from_millis(1));
                Ok(0)
            }
        }
        impl Write for Peer {
            fn write(&mut self, data:&[u8]) -> io::Result<usize> {
                match self.0 {
                    0 => { self.0 = 1; Err(io::ErrorKind::WouldBlock.into()) }
                    2 => { assert_eq!(data, b"test"); self.0 = 3; Ok(4) }
                    3 => { self.0 = 4; Ok(1) }
                    _ => panic!("unexpected retry"),
                }
            }
            fn flush(&mut self) -> io::Result<()> { Ok(()) }
        }
        let link = Link::start_io_mode(|| Ok(Peer(0)), |_| Ok((0,true)),
            |p,b,_| p.read(b), None, None, IoMode::Udp, None).unwrap();
        assert!(matches!(next(&link), Event::Open));
        assert!(link.send(b"test".to_vec()));
        assert!(matches!(next(&link), Event::Rx(_, d) if d == [42]));
        assert!(matches!(next(&link), Event::Written(_,4)));
        assert!(link.send(b"other".to_vec()));
        assert!(matches!(next(&link), Event::Written(_,1)));
        assert!(matches!(next(&link), Event::End(e) if e.contains("部分写入")));
    }

    #[test]
    fn simulated_six_mbps_receive() {
        let start = Instant::now();
        let mut index = 0;
        let link = Link::start_checked(
            || {
                Ok(Inject {
                    reads: 40,
                    size: 6000,
                    writes: Default::default(),
                })
            },
            move |_| {
                index += 1;
                thread::sleep(
                    (start + Duration::from_millis(index * 10))
                        .saturating_duration_since(Instant::now()),
                );
                Ok(0)
            },
        )
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        for _ in 0..40 {
            assert!(matches!(next(&link),Event::Rx(_,v) if v==[42;6000]));
        }
        println!(
            "simulated 6 Mbps, 240000 B in {:?}, high {} B",
            start.elapsed(),
            link.water().peak_bytes
        );
        assert!(matches!(next(&link), Event::End(_)));
    }
    #[test]
    fn blocked_write_serializes_read_and_shutdown() {
        struct Gate(mpsc::Sender<()>, Receiver<()>);
        impl Write for Gate {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.0.send(()).unwrap();
                self.1.recv_timeout(Duration::from_secs(2)).unwrap();
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl Read for Gate {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                thread::yield_now();
                Ok(0)
            }
        }
        let (tx, entered) = mpsc::channel();
        let (open, rx) = mpsc::channel();
        let mut l = Link::start(move || Ok(Gate(tx, rx))).unwrap();
        assert!(matches!(next(&l), Event::Open));
        assert!(l.send(vec![1]));
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        l.close();
        assert!(matches!(l.try_event(), Err(TryRecvError::Empty)));
        open.send(()).unwrap();
        assert!(matches!(next(&l), Event::Written(_, 1)));
        assert!(matches!(next(&l), Event::End(_)));
    }
    #[test]
    fn virtual_pair_paced_transfer() {
        for baud in [115200usize, 921600, 3000000, 6000000] {
            let (mut a, mut b) = virtual_pair().unwrap();
            assert!(matches!(next(&a), Event::Open));
            assert!(matches!(next(&b), Event::Open));
            let t = Instant::now();
            let mut received = 0;
            for seq in 0..20 {
                let payload = (0..baud / 1000)
                    .map(|i| (seq + i) as u8)
                    .collect::<Vec<_>>();
                assert!(a.send(payload.clone()));
                assert!(matches!(next(&a),Event::Written(_,n) if n==payload.len()));
                assert!(matches!(next(&b),Event::Rx(_,v) if v==payload));
                received += payload.len();
                let deadline = t + Duration::from_millis((seq + 1) as u64 * 10);
                thread::sleep(deadline.saturating_duration_since(Instant::now()));
            }
            println!(
                "8N1 target {baud} bit/s, verified {received} bytes in {:?}, peak {} B",
                t.elapsed(),
                b.water().peak_bytes
            );
            assert_eq!(b.water().bytes, 0);
            a.close();
            b.close();
        }
    }
    #[test]
    fn four_links_duplex_files() {
        let (a, b) = virtual_pair().unwrap();
        let (c, d) = virtual_pair().unwrap();
        let links = [a, b, c, d];
        for link in &links {
            assert!(matches!(next(link), Event::Open));
        }
        let start = Instant::now();
        for seq in 0..20 {
            let payload = |id: usize| {
                (0..6000)
                    .map(|i| (seq + id * 53 + i) as u8)
                    .collect::<Vec<_>>()
            };
            for (id, link) in links.iter().enumerate() {
                assert!(link.send_file(payload(id), 6000000));
            }
            for (id, link) in links.iter().enumerate() {
                let mut rx = Vec::new();
                let mut ack = false;
                while rx.len() < 6000 || !ack {
                    match next(link) {
                        Event::Written(_, 6000) if !ack => ack = true,
                        Event::Rx(_, data) => rx.extend(data),
                        _ => panic!("unexpected acknowledgement or link failure"),
                    }
                }
                assert_eq!(rx, payload(id ^ 1));
            }
            let deadline = start + Duration::from_millis((seq + 1) as u64 * 10);
            thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
        println!(
            "4 endpoints, each 120000 B TX + RX in {:?}",
            start.elapsed()
        );
        for link in &links {
            let w = link.water();
            assert_eq!((w.events, w.bytes), (0, 0));
            println!(
                "peak {} B, {} events, RX {} us, write {} us",
                w.peak_bytes, w.peak_events, w.peak_wait_us, w.peak_write_us
            );
        }
    }

    #[test]
    fn rx_between_file_slices_and_failure_preserve_prefix() {
        struct Probe(usize, bool);
        impl Write for Probe {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                assert_eq!(data.len(), 230);
                self.0 += 1;
                match self.0 {
                    1 => Ok(230),
                    2 => Ok(17),
                    _ => panic!("unexpected retry"),
                }
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        impl Read for Probe {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0 == 0 {
                    thread::yield_now();
                    return Ok(0);
                }
                if self.1 {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                buf[0] = 42;
                Ok(1)
            }
        }
        for broken in [false, true] {
            let link = Link::start(move || Ok(Probe(0, broken))).unwrap();
            assert!(matches!(next(&link), Event::Open));
            assert!(link.send_file(vec![1; 1024], 115200));
            if !broken {
                assert!(matches!(next(&link),Event::Rx(_,v) if v==[42]));
            }
            let expected = if broken { 230 } else { 247 };
            assert!(matches!(next(&link),Event::Written(_,n) if n==expected));
            assert!(matches!(next(&link), Event::End(_)));
        }
    }
    #[test]
    fn short_write_stops_after_one_receipt() {
        let writes = Arc::new(AtomicUsize::new(0));
        let n = writes.clone();
        let link = Link::start(move || {
            Ok(Inject {
                reads: usize::MAX,
                size: 0,
                writes: n,
            })
        })
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        assert!(link.send(vec![1, 2, 3]));
        assert!(matches!(next(&link), Event::Written(_, 2)));
        assert!(matches!(next(&link),Event::End(s) if s.contains("2/3")));
        assert_eq!(writes.load(Ordering::Relaxed), 1);
    }
    #[test]
    fn persistent_faults_preserve_order_until_queue_limit() {
        let owner = Arc::new(AtomicUsize::new(0));
        let writes = owner.clone();
        let link = Link::start_checked(
            move || {
                Ok(Inject {
                    reads: EVENT_LIMIT,
                    size: 1,
                    writes,
                })
            },
            |_| Ok(12),
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while Arc::strong_count(&owner) > 1 {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        assert_eq!(link.water().peak_events, EVENT_LIMIT);
        assert!(matches!(next(&link), Event::Open));
        for _ in 0..(EVENT_LIMIT - 1) / 2 {
            assert!(matches!(next(&link),Event::Line(_,f) if f.bits()==12));
            assert!(matches!(next(&link),Event::Rx(_,v) if v==[42]));
        }
        assert!(matches!(next(&link),Event::Line(_,f) if f.bits()==12));
        assert!(matches!(next(&link),Event::End(s) if s.contains("溢出")));
        assert_eq!(link.water().percent(), 0);
    }
    #[test]
    fn short_packets_exhaust_slots_before_byte_limit() {
        // Open occupies the first slot. Keep the consumer stopped until the worker
        // has observed Full and dropped the injected stream before posting End.
        let owner = Arc::new(AtomicUsize::new(0));
        let writes = owner.clone();
        let link = Link::start(move || {
            Ok(Inject {
                reads: EVENT_LIMIT,
                size: 1,
                writes,
            })
        })
        .unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while Arc::strong_count(&owner) > 1 {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        let w = link.water();
        assert_eq!(w.percent(), 100);
        assert_eq!(w.peak_events, EVENT_LIMIT);
        assert_eq!(w.bytes, EVENT_LIMIT - 1);
        assert!(matches!(next(&link), Event::Open));
        for _ in 1..EVENT_LIMIT {
            assert!(matches!(next(&link),Event::Rx(_,v) if v==[42]));
        }
        assert!(matches!(next(&link),Event::End(s) if s.contains("溢出")));
        assert_eq!(link.water().percent(), 0);
    }
    #[test]
    fn receive_limit_reports_loss_after_intact_prefix() {
        let owner = Arc::new(AtomicUsize::new(0));
        let writes = owner.clone();
        let link = Link::start(move || {
            Ok(Inject {
                reads: 129,
                size: 8192,
                writes,
            })
        })
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        let until = Instant::now() + Duration::from_secs(3);
        while link.queued.load(Ordering::Relaxed) < RX_BYTES {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        // Wait for producer termination before draining the full queue.
        while Arc::strong_count(&owner) > 1 {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        assert_eq!(link.water().peak_bytes, RX_BYTES);
        for _ in 0..128 {
            assert!(matches!(next(&link),Event::Rx(_,v) if v==[42;8192]));
        }
        assert!(matches!(next(&link),Event::End(s) if s.contains("溢出")));
    }
    #[test]
    fn line_flags_precede_data_and_api_failure_is_fatal() {
        let mut calls = 0;
        let link = Link::start_checked(
            || {
                Ok(Inject {
                    reads: 4,
                    size: 2,
                    writes: Default::default(),
                })
            },
            move |_| {
                calls += 1;
                match calls {
                    1 => Ok(0x1f),
                    2 => Ok(0),
                    _ => Err(io::Error::other("status failed")),
                }
            },
        )
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        assert!(
            matches!(next(&link),Event::Line(_,f) if f.overflow() && f.description().contains("BREAK"))
        );
        for _ in 0..2 {
            assert!(matches!(next(&link),Event::Rx(_,v) if v==[42;2]));
        }
        assert!(matches!(next(&link),Event::End(s) if s.contains("status failed")));
    }
    #[test]
    fn broken_pipe_ends_after_final_data() {
        let link = Link::start(|| {
            Ok(Inject {
                reads: 1,
                size: 1,
                writes: Default::default(),
            })
        })
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        assert!(matches!(next(&link),Event::Rx(_,v) if v==[42]));
        assert!(matches!(next(&link), Event::End(_)));
    }
    #[test]
    fn p1_4_coalesced_small_packet_storm_avoids_slot_exhaustion() {
        // 20,000 * 16 B = 320 KiB (> 4.8x EVENT_LIMIT slots if uncoalesced).
        let packets = 20_000usize;
        let link = Link::start_io_mode(
            move || {
                Ok(Inject {
                    reads: packets,
                    size: 16,
                    writes: Default::default(),
                })
            },
            |_| Ok((0, true)),
            |port, buf, _| port.read(buf),
            None,
            None,
            IoMode::Coalesced,
            None,
        )
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        let mut total_bytes = 0usize;
        let mut rx_events = 0usize;
        loop {
            match next(&link) {
                Event::Rx(_, data) => {
                    total_bytes += data.len();
                    rx_events += 1;
                }
                Event::End(reason) => {
                    assert!(
                        !reason.contains("溢出"),
                        "coalesced stream must not overflow slots: {reason}"
                    );
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(total_bytes, packets * 16);
        assert!(
            rx_events < packets / 10,
            "expected coalescing to collapse {packets} packets, got {rx_events} events"
        );
    }
    #[test]
    fn reopen_retry_handles_brief_driver_teardown_and_respects_cancel() {
        // 1. Fresh open (recent_close = false) fails immediately with zero retries.
        let mut tries = 0usize;
        let err = open_with_retry(
            false,
            || -> io::Result<()> {
                tries += 1;
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "busy"))
            },
            |_| false,
        )
        .unwrap_err();
        assert_eq!(tries, 1);
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

        // 2. Immediate reopen succeeds when driver finishes teardown within 2 steps.
        let mut tries = 0usize;
        let mut waits = 0usize;
        let val = open_with_retry(
            true,
            || {
                tries += 1;
                if tries < 3 {
                    Err(io::Error::new(io::ErrorKind::PermissionDenied, "teardown"))
                } else {
                    Ok(42usize)
                }
            },
            |_| {
                waits += 1;
                false
            },
        )
        .unwrap();
        assert_eq!(val, 42);
        assert_eq!(tries, 3);
        assert_eq!(waits, 2);

        // 3. Cancel interrupts retry wait immediately.
        let mut tries = 0usize;
        let err = open_with_retry(
            true,
            || -> io::Result<()> {
                tries += 1;
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "busy"))
            },
            |_| true,
        )
        .unwrap_err();
        assert_eq!(tries, 1);
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);

        // 4. Persistent external occupation fails after bounded retries.
        let mut tries = 0usize;
        let err = open_with_retry(
            true,
            || -> io::Result<()> {
                tries += 1;
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "occupied"))
            },
            |_| false,
        )
        .unwrap_err();
        assert_eq!(tries, 5);
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }
    #[test]
    fn state_wake_callback_fires_on_open_and_end() {
        // Publication precedes the wake, so receiving the event alone is not a barrier.
        let (notify, wakes) = mpsc::channel();
        let mut link = Link::start_io_mode(
            || {
                Ok(Inject {
                    reads: 0,
                    size: 0,
                    writes: Default::default(),
                })
            },
            |_| Ok((0, false)),
            |_, _, _| Ok(0),
            None,
            None,
            IoMode::Plain,
            Some(Arc::new(move || {
                notify.send(()).unwrap();
            })),
        )
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        wakes.recv_timeout(Duration::from_secs(1)).expect("open wake");
        link.close();
        assert!(matches!(next(&link), Event::End(_)));
        wakes.recv_timeout(Duration::from_secs(1)).expect("end wake");
    }
    #[test]
    fn tcp_mode_continues_after_partial_write_and_wouldblock_without_resend() {
        struct PartialTcp {
            plan: std::collections::VecDeque<io::Result<usize>>,
            written: Arc<std::sync::Mutex<Vec<u8>>>,
        }
        impl Read for PartialTcp {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Ok(0)
            }
        }
        impl Write for PartialTcp {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                match self.plan.pop_front().unwrap_or(Ok(buf.len())) {
                    Ok(limit) => {
                        let n = limit.min(buf.len());
                        self.written.lock().unwrap().extend_from_slice(&buf[..n]);
                        Ok(n)
                    }
                    Err(e) => Err(e),
                }
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let written = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = written.clone();
        let mut link = Link::start_io_mode(
            move || {
                Ok(PartialTcp {
                    plan: std::collections::VecDeque::from([
                        Err(io::Error::new(io::ErrorKind::WouldBlock, "full-0")),
                        Ok(3),
                        Err(io::Error::new(io::ErrorKind::WouldBlock, "full-1")),
                        Ok(4),
                        Ok(5),
                    ]),
                    written: sink.clone(),
                })
            },
            |_| Ok((0, true)),
            |_, _, _| Ok(0),
            None,
            None,
            IoMode::Tcp,
            None,
        )
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        let payload = b"ABCDEFGHIJKL".to_vec();
        assert!(link.send(payload.clone()));
        assert!(matches!(next(&link), Event::Written(_, 12)));
        assert_eq!(*written.lock().unwrap(), payload);
        link.close();
        assert!(matches!(next(&link), Event::End(_)));
    }
    #[test]
    fn udp_mode_still_stops_on_partial_write_without_retry() {
        struct ShortUdp;
        impl Read for ShortUdp {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Ok(0)
            }
        }
        impl Write for ShortUdp {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                Ok(3.min(buf.len()))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut link = Link::start_io_mode(
            || Ok(ShortUdp),
            |_| Ok((0, true)),
            |_, _, _| Ok(0),
            None,
            None,
            IoMode::Udp,
            None,
        )
        .unwrap();
        assert!(matches!(next(&link), Event::Open));
        assert!(link.send(b"ABCDEF".to_vec()));
        assert!(matches!(next(&link), Event::Written(_, 3)));
        let Event::End(msg) = next(&link) else {
            panic!("expected End after UDP short write")
        };
        assert!(msg.contains("部分写入 3/6 B"), "unexpected reason: {msg}");
        link.close();
    }

    #[test]
    fn dropping_link_closes_worker_automatically() {
        let (a, b) = virtual_pair().unwrap();
        assert!(matches!(next(&a), Event::Open));
        assert!(matches!(next(&b), Event::Open));
        // Dropping `a` without calling `a.close()` must stop its worker and close the pipe.
        drop(a);
        // Writing to `b` after `a` dropped observes peer closure promptly.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut saw_end = false;
        while Instant::now() < deadline {
            let _ = b.send(vec![0x55]);
            match b.try_event() {
                Ok(Event::End(_)) => {
                    saw_end = true;
                    break;
                }
                Ok(_) => {}
                Err(TryRecvError::Empty) => thread::sleep(Duration::from_millis(10)),
                Err(TryRecvError::Disconnected) => {
                    saw_end = true;
                    break;
                }
            }
        }
        assert!(saw_end, "peer must observe closure when Link is dropped");
    }
}

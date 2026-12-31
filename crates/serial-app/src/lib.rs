//! Serial transport and independent offline capture / verification.
pub mod transport;
pub mod watch;
use serial_core::history::History;
use std::{
    collections::VecDeque,
    fs::{File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub const QUEUE: usize = 4 * 1024 * 1024;
pub const HOT: usize = 16 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;
const SEGMENT: u64 = 64 * 1024 * 1024;
pub const RATES: [u64; 4] = [11_520, 92_160, 300_000, 600_000];

#[derive(Clone)]
pub struct Config {
    pub port: u8,
    pub rate: u64,
    pub duration: Duration,
    pub burst: bool,
    pub folder: Option<PathBuf>,
    /// Absolute byte offset of the first recorded byte, even inside a block.
    pub record_from: u64,
    pub stall: Duration,
    pub limit: usize,
}
impl Config {
    pub fn new(port: u8, rate: u64, seconds: u64) -> Self {
        Self {
            port,
            rate,
            duration: Duration::from_secs(seconds),
            burst: false,
            folder: None,
            record_from: 0,
            stall: Duration::ZERO,
            limit: QUEUE,
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Metrics {
    pub generated: u64,
    pub verified: u64,
    pub recorded: u64,
    pub dropped: u64,
    pub gap_count: u64,
    pub queue_peak: usize,
    pub resident: u64,
    pub skipped: Option<RangeGap>,
    pub max_late_us: u128,
}
#[derive(Default, Clone, Debug)]
pub struct RangeGap {
    pub from: u64,
    pub to: u64,
}
pub struct Snapshot {
    pub history: History,
    pub metrics: Metrics,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            history: History::new(HOT),
            metrics: Metrics::default(),
        }
    }
}
pub type Monitor = Arc<Mutex<Snapshot>>;
struct Block {
    offset: u64,
    data: Arc<[u8]>,
}
#[derive(Default)]
struct Pending {
    chunks: VecDeque<Block>,
    bytes: usize,
    closed: bool,
}
#[derive(Default)]
struct Pipe {
    state: Mutex<Pending>,
    ready: Condvar,
}
impl Pipe {
    fn put(&self, block: Block, limit: usize) -> Option<usize> {
        let mut state = self.state.lock().expect("queue");
        if state.bytes + block.data.len() > limit {
            return None;
        }
        state.bytes += block.data.len();
        state.chunks.push_back(block);
        self.ready.notify_one();
        Some(state.bytes)
    }
    fn take(&self) -> Option<Block> {
        let mut state = self
            .ready
            .wait_while(self.state.lock().expect("queue"), |s| {
                s.chunks.is_empty() && !s.closed
            })
            .expect("queue");
        let block = state.chunks.pop_front()?;
        state.bytes -= block.data.len();
        Some(block)
    }
    fn close(&self) {
        self.state.lock().expect("queue").closed = true;
        self.ready.notify_all();
    }
}

// A deterministic eight-byte little-endian counter keyed by source.
fn generate(port: u8, start: u64, len: usize) -> Arc<[u8]> {
    let mut bytes = Vec::with_capacity(len + 16);
    let skip = (start % 8) as usize;
    for index in start / 8..(start + len as u64).div_ceil(8) {
        bytes.extend_from_slice(&(index ^ ((port as u64 + 1) * 0x102030405060708)).to_le_bytes());
    }
    Arc::from(&bytes[skip..skip + len])
}
fn verify(port: u8, start: u64, bytes: &[u8]) -> io::Result<()> {
    for (i, &b) in bytes.iter().enumerate() {
        let pos = start + i as u64;
        let shift = (pos % 8) * 8;
        let key = ((port as u64 + 1) * 0x102030405060708) >> shift;
        let expected = ((pos / 8) >> shift) as u8 ^ key as u8;
        if b != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("port={port} at={pos} expected={expected} got={b}"),
            ));
        }
    }
    Ok(())
}

/// Preserve a 30 GiB floor, plus a margin on the planned payload.
pub fn check_space(dir: &Path, payload: u64) -> io::Result<()> {
    if available_bytes(dir)? < 30 * 1024 * 1024 * 1024 + payload + payload / 4 {
        return Err(io::Error::other("recording stopped to preserve disk space"));
    }
    Ok(())
}

/// Free space available to the caller, respecting volume quotas.
pub fn available_bytes(dir: &Path) -> io::Result<u64> {
    #[cfg(windows)]
    {
        use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
        let name: Vec<_> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0u64;
        // SAFETY: the UTF-16 path is NUL terminated and the only output points to a live u64.
        if unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                name.as_ptr(),
                &mut free,
                null_mut(),
                null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(free)
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Err(io::Error::other("recording space guard requires Windows"))
    }
}
fn path(dir: &Path, port: u8, no: u64) -> PathBuf {
    dir.join(format!("rx-{port}-{no:05}.bin"))
}
fn write_payload(out: &mut impl Write, bytes: &[u8], sealed: u64) -> io::Result<()> {
    out.write_all(bytes).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "recording failed, sealed prefix {sealed} B, current segment uncertain: {error}"
            ),
        )
    })
}
struct Recorder {
    dir: PathBuf,
    port: u8,
    index: u64,
    file: BufWriter<File>,
    total: u64,
}
impl Recorder {
    fn create(dir: &Path, port: u8) -> io::Result<Self> {
        check_space(dir, 4 * SEGMENT)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path(dir, port, 0))?;
        Ok(Self {
            dir: dir.to_owned(),
            port,
            index: 0,
            file: BufWriter::new(file),
            total: 0,
        })
    }
    fn seal(&mut self) -> io::Result<()> {
        self.file.flush()?;
        self.file.get_ref().sync_all()
    }
    fn write(&mut self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            if self.total > 0 && self.total.is_multiple_of(SEGMENT) {
                self.seal()?;
                check_space(&self.dir, 4 * SEGMENT)?;
                self.index += 1;
                self.file = BufWriter::new(
                    OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(path(&self.dir, self.port, self.index))?,
                );
            }
            let n = data.len().min((SEGMENT - self.total % SEGMENT) as usize);
            write_payload(&mut self.file, &data[..n], self.index * SEGMENT)?;
            self.total += n as u64;
            data = &data[n..];
        }
        Ok(())
    }
}
pub fn replay(dir: &Path, port: u8, expected: u64) -> io::Result<()> {
    replay_from(dir, port, 0, expected)
}
pub fn replay_from(dir: &Path, port: u8, first: u64, expected: u64) -> io::Result<()> {
    first
        .checked_add(expected)
        .ok_or_else(|| io::Error::other("capture range overflow"))?;
    let mut buf = vec![0; CHUNK];
    let mut pos = 0;
    for no in 0..expected.div_ceil(SEGMENT) {
        let mut f = BufReader::new(File::open(path(dir, port, no))?);
        let len = f.get_ref().metadata()?.len();
        if len != (expected - pos).min(SEGMENT) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("incomplete segment {no}, len={len}"),
            ));
        }
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            verify(port, first + pos, &buf[..n])?;
            pos += n as u64;
        }
    }
    if pos != expected {
        return Err(io::Error::other("capture length mismatch"));
    }
    Ok(())
}

fn consume(cfg: &Config, pipe: &Pipe, monitor: &Monitor) -> io::Result<u64> {
    let mut cursor = 0;
    let mut recording = None;
    let mut guard = Instant::now();
    if !cfg.stall.is_zero() {
        thread::sleep(cfg.stall)
    }
    while let Some(block) = pipe.take() {
        verify(cfg.port, block.offset, &block.data)?;
        if block.offset != cursor {
            if cfg.folder.is_some() {
                return Err(io::Error::other(format!(
                    "gap at {cursor}, recording incomplete"
                )));
            }
            let mut state = monitor.lock().expect("snapshot");
            state.metrics.gap_count += 1;
            state.metrics.skipped = Some(RangeGap {
                from: cursor,
                to: block.offset,
            });
        }
        let len = block.data.len() as u64;
        cursor = block.offset + len;
        if let Some(dir) = &cfg.folder {
            if guard.elapsed() >= Duration::from_secs(60) {
                check_space(dir, 4 * SEGMENT)?;
                guard = Instant::now();
            }
            if cursor > cfg.record_from {
                if recording.is_none() {
                    recording = Some(Recorder::create(dir, cfg.port)?);
                }
                let skip = cfg.record_from.saturating_sub(block.offset) as usize;
                recording.as_mut().unwrap().write(&block.data[skip..])?;
            }
        }
        let mut state = monitor.lock().expect("snapshot");
        state.history.push(block.offset, block.data);
        state.metrics.verified += len;
        if let Some(record) = &recording {
            // Only previous, synchronized segments are durable during capture.
            state.metrics.recorded = record.index * SEGMENT;
        }
        state.metrics.resident = state.history.span().end - state.history.span().start;
    }
    if let Some(record) = &mut recording {
        record.seal()?;
        monitor.lock().expect("snapshot").metrics.recorded = record.total;
    }
    Ok(cursor)
}
pub fn run(cfg: Config, monitor: Monitor, stop: Arc<AtomicBool>) -> io::Result<Metrics> {
    if cfg.port >= 4
        || !RATES.contains(&cfg.rate)
        || cfg.duration.is_zero()
        || cfg.duration > Duration::from_secs(28800)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid offline workload",
        ));
    }
    if let Some(dir) = &cfg.folder {
        if cfg.record_from >= cfg.rate * cfg.duration.as_secs() {
            return Err(io::Error::other("capture begins outside simulation"));
        }
        check_space(dir, 4 * SEGMENT)?;
    }
    let pipe = Pipe::default();
    thread::scope(|scope| {
        let reader = scope.spawn(|| consume(&cfg, &pipe, &monitor));
        let tick = Duration::from_millis(if cfg.burst { 100 } else { 10 });
        let mut next = tick.min(cfg.duration);
        let start = Instant::now();
        let mut pos = 0;
        loop {
            if stop.load(Ordering::Acquire) || reader.is_finished() {
                break;
            }
            thread::sleep(next.saturating_sub(start.elapsed()));
            let elapsed = start.elapsed();
            let goal =
                (cfg.rate as u128 * elapsed.min(cfg.duration).as_nanos() / 1_000_000_000) as u64;
            let late = elapsed.saturating_sub(next).as_micros();
            while pos < goal {
                let n = (goal - pos).min(CHUNK as u64) as usize;
                let block = Block {
                    offset: pos,
                    data: generate(cfg.port, pos, n),
                };
                let queued = pipe.put(block, cfg.limit);
                pos += n as u64;
                let mut state = monitor.lock().expect("snapshot");
                let m = &mut state.metrics;
                m.generated = pos;
                m.max_late_us = m.max_late_us.max(late);
                if let Some(used) = queued {
                    m.queue_peak = m.queue_peak.max(used);
                } else {
                    m.dropped += n as u64;
                }
            }
            if elapsed >= cfg.duration {
                break;
            }
            next = (tick * ((elapsed.as_millis() / tick.as_millis() + 1) as u32)).min(cfg.duration);
        }
        pipe.close();
        let cursor = reader
            .join()
            .map_err(|_| io::Error::other("consumer panicked"))??;
        let mut m = monitor.lock().expect("snapshot");
        if cursor < pos {
            m.metrics.gap_count += 1;
            m.metrics.skipped = Some(RangeGap {
                from: cursor,
                to: pos,
            });
        }
        if m.metrics.verified + m.metrics.dropped != pos {
            return Err(io::Error::other("byte accounting mismatch"));
        }
        if m.metrics.dropped > 0 && cfg.folder.is_some() {
            return Err(io::Error::other("capture has gaps"));
        }
        let span = m.history.span();
        if !span.is_empty() {
            let from = span.start.max(span.end.saturating_sub(32768));
            verify(
                cfg.port,
                from,
                &m.history
                    .read(from..span.end)
                    .ok_or_else(|| io::Error::other("history missing"))?,
            )?;
        }
        Ok(m.metrics.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recording_faults() {
        struct Sink(Vec<u8>, Option<io::ErrorKind>);
        impl Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.0.len() >= 6
                    && let Some(kind) = self.1
                {
                    return Err(kind.into());
                }
                let n = bytes.len().min(3);
                self.0.extend_from_slice(&bytes[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let data = b"0123456789";
        let mut short = Sink(vec![], None);
        write_payload(&mut short, data, 0).unwrap();
        assert_eq!(short.0, data);
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::StorageFull] {
            let mut sink = Sink(vec![], Some(kind));
            let err = write_payload(&mut sink, data, SEGMENT).unwrap_err();
            assert_eq!(err.kind(), kind);
            assert!(err.to_string().contains(&SEGMENT.to_string()));
            assert_eq!(sink.0, &data[..6]);
        }
    }
    #[test]
    fn partial_ranges() {
        for n in [1, 7, 8, 9, 60001] {
            for start in 0..8 {
                verify(3, start, &generate(3, start, n)).unwrap();
            }
        }
        let mut bad = generate(1, 238, 128).to_vec();
        bad[100] ^= 1;
        assert!(verify(1, 238, &bad).is_err());
        assert!(verify(2, 238, &bad).is_err());
    }
    #[test]
    fn stalled_port() {
        let mut cfg = Config::new(0, 600_000, 1);
        cfg.limit = 16384;
        cfg.stall = Duration::from_millis(250);
        let m = run(cfg, Monitor::default(), Arc::default()).unwrap();
        assert!(m.dropped > 0 && m.gap_count >= 1);
        assert!(m.queue_peak <= 16384);
        assert_eq!(m.verified + m.dropped, 600000);
    }
    #[test]
    fn no_overwrite_or_truncated_replay() {
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let guard = TempDir(std::env::current_dir().unwrap().join(format!(
            "../../evidence/test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
        let folder = guard.0.clone();
        std::fs::create_dir_all(&folder).unwrap();
        let mut f = Recorder::create(&folder, 0).unwrap();
        f.write(&generate(0, 0, 4567)).unwrap();
        f.seal().unwrap();
        drop(f);
        assert!(Recorder::create(&folder, 0).is_err());
        replay(&folder, 0, 4567).unwrap();
        assert!(replay(&folder, 0, 4568).is_err());
        let mut cfg = Config::new(1, 11520, 1);
        cfg.folder = Some(folder.clone());
        cfg.record_from = 5777;
        let stats = run(cfg, Monitor::default(), Arc::default()).unwrap();
        assert_eq!(stats.recorded, 11520 - 5777);
        replay_from(&folder, 1, 5777, stats.recorded).unwrap();
        assert!(replay_from(&folder, 1, 5778, stats.recorded).is_err());
    }
}

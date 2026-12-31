//! Opt-in per-tab cache. All file I/O runs away from the GPUI and transport threads.
use std::{
    fs::{self, File},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    time::{Duration, Instant, SystemTime},
};
const G: u64 = 1 << 30;
const MAX: usize = 1024 * 1024;
#[derive(Clone)]
pub struct Config {
    pub parent: String,
    pub single: u64,
    pub total: u64,
    pub reserve: u64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            parent: String::new(),
            single: 2,
            total: 8,
            reserve: 1,
        }
    }
}
impl Config {
    fn root(&self) -> io::Result<PathBuf> {
        if self.parent.is_empty() {
            return Ok(std::env::current_exe()?.with_file_name("xSerial-cache"));
        }
        let p = Path::new(&self.parent);
        check(p.is_absolute() && p.is_dir(), "请选择已有的绝对目录")?;
        Ok(p.join("xSerial-cache"))
    }
}
fn check(ok: bool, msg: &str) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(msg))
    }
}
#[derive(Default, Clone)]
pub struct State {
    pub status: String,
    pub interrupted: bool,
    pub missing: Option<u64>,
    pub room: u64,
    pub written: u64,
    pub synced: u64,
    pub done: bool,
    pub free: u64,
    pub path: PathBuf,
}
pub struct Cache {
    tx: Option<SyncSender<Record>>,
    pub received: u64,
    pub state: Arc<Mutex<State>>,
    pub error: String,
    pub start: Instant,
    pub last: State,
    pub base: u64,
}
struct Record {
    ms: u64,
    at: u64,
    offset: u64,
    segment: u64,
    kind: u8,
    data: Vec<u8>,
}
impl Cache {
    pub fn start(base: u64, name: String, cfg: Config) -> Self {
        let (tx, rx) = mpsc::sync_channel(512);
        let state = Arc::new(Mutex::new(State {
            status: "准备缓存".into(),
            ..Default::default()
        }));
        let shared = state.clone();
        let res = std::thread::Builder::new()
            .name("session-cache".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(rx, &shared, name, cfg)
                }))
                .unwrap_or_else(|_| Err(io::Error::other("缓存线程异常退出")));
                let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                shared.clear_poison();
                s.done = true;
                s.status = match result {
                    Ok(()) => "缓存已停止".into(),
                    Err(e) => format!("缓存失败 · {e}"),
                };
            });
        if let Err(e) = res {
            let mut s = state.lock().unwrap();
            s.status = e.to_string();
            s.done = true
        }
        Self {
            tx: Some(tx),
            received: 0,
            state,
            error: String::new(),
            start: Instant::now(),
            last: State::default(),
            base,
        }
    }
    pub fn poll(&mut self) {
        if let Ok(s) = self.state.try_lock() {
            self.last = s.clone();
            if s.done {
                self.tx = None
            }
        }
    }
    pub fn stop(&mut self) {
        self.tx = None
    }
    pub fn running(&self) -> bool {
        self.tx.is_some() && !self.last.done
    }
    pub fn push(&mut self, kind: u8, ms: u64, offset: u64, segment: usize, data: &[u8]) {
        let Some(tx) = &self.tx else { return };
        self.received += data.len() as u64;
        if data.len() > MAX
            || self.received.saturating_sub(self.last.written) > 32 * 1024 * 1024
            || tx
                .try_send(Record {
                    ms,
                    at: self.start.elapsed().as_micros() as u64,
                    offset,
                    segment: segment as u64,
                    kind,
                    data: data.to_vec(),
                })
                .is_err()
        {
            {
                let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
                s.interrupted = true;
                s.missing = Some(offset)
            }
            self.error = format!("记录中断 · 队列满、写入失败或单条超限 · 缺口始于字节 {offset}");
            self.stop();
        }
    }
}
fn usage(base: &Path) -> io::Result<u64> {
    let mut total = 0u64;
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        let p = entry.path();
        if entry.file_type()?.is_dir() {
            let files = match fs::read_dir(p) {
                Ok(v) => v,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            for f in files {
                match f.and_then(|f| f.metadata()) {
                    Ok(m) => total = total.saturating_add(m.len()),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(total)
}
fn run(
    rx: mpsc::Receiver<Record>,
    shared: &Mutex<State>,
    name: String,
    cfg: Config,
) -> io::Result<()> {
    let base = cfg.root()?;
    fs::create_dir_all(&base)?;
    let id = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let p = base.join(format!("session-{id}-{}", std::process::id()));
    fs::create_dir(&p)?;
    let lease = File::create_new(p.join("active.lock"))?;
    lease.try_lock().map_err(io::Error::other)?;
    let mut meta = File::create_new(p.join("manifest.json"))?;
    write!(
        meta,
        "{}",
        serde_json::json!({"format":"XS1","name":name,"created_ns":id.to_string()})
    )?;
    meta.sync_all()?;
    let mut f = BufWriter::with_capacity(MAX, File::create_new(p.join("data.bin"))?);
    let mut index = BufWriter::new(File::create_new(p.join("index.bin"))?);
    let mut flush = Instant::now();
    let mut sync = flush;
    let mut bytes = 0u64;
    let mut pos = 0u64;
    let mut seq = 0u64;
    let mut generation = 0;
    {
        let mut s = shared.lock().unwrap();
        s.path = p.clone();
        s.status = "缓存中".into()
    }
    let mut room = 0;
    let mut space_check = Instant::now();
    let mut previous = None;
    let mut synced_seq = 0;
    loop {
        let event = rx.recv_timeout(Duration::from_millis(100));
        let end = matches!(event, Err(RecvTimeoutError::Disconnected));
        if let Ok(r) = event {
            check(previous.is_none_or(|off| off == r.offset), "缓存偏移不连续")?;
            previous = r.offset.checked_add(r.data.len() as u64);
            let size = 53 + r.data.len() as u64;
            check(
                pos + size + (seq + 1) * 16 <= cfg.single * G,
                "单会话达到容量上限",
            )?;
            if room < size + 16 || space_check.elapsed() >= Duration::from_secs(2) {
                space_check = Instant::now();
                f.flush()?;
                index.flush()?;
                let free = serial_app::available_bytes(&base)?;
                room = (cfg.total * G)
                    .saturating_sub(usage(&base)?)
                    .min(free.saturating_sub(cfg.reserve * G));
                shared.lock().unwrap().room = room;
                room = room.min(4 * 1024 * 1024);
                check(room >= size + 16, "缓存总量或磁盘余量达到限制")?;
                let mut s = shared.lock().unwrap();
                s.free = free;
                s.path = p.clone();
                s.status = "缓存中".into()
            }
            room -= size + 16;
            let mut h = Vec::with_capacity(53);
            for v in [seq, r.offset, r.ms, r.at, r.segment, r.data.len() as u64] {
                h.extend(v.to_le_bytes())
            }
            h.push(r.kind);
            let mut crc = crc32fast::Hasher::new();
            crc.update(&h);
            crc.update(&r.data);
            h.extend(crc.finalize().to_le_bytes());
            index.write_all(&r.offset.to_le_bytes())?;
            index.write_all(&pos.to_le_bytes())?;
            f.write_all(&h)?;
            f.write_all(&r.data)?;
            seq += 1;
            pos += size;
            bytes += r.data.len() as u64;
        }
        if end || flush.elapsed() >= Duration::from_millis(100) {
            f.flush()?;
            index.flush()?;
            shared.lock().unwrap().written = bytes;
            flush = Instant::now();
        }
        if end || (sync.elapsed() >= Duration::from_secs(1) && synced_seq != seq) {
            f.flush()?;
            index.flush()?;
            f.get_ref().sync_all()?;
            index.get_ref().sync_all()?;
            let fields = format!("{generation},{seq},{pos},{bytes}");
            let mut cp = File::create(p.join(format!("checkpoint-{}.json", generation % 2)))?;
            write!(
                cp,
                "{}",
                serde_json::json!({"fields":fields,"crc":crc32fast::hash(fields.as_bytes())})
            )?;
            cp.sync_all()?;
            synced_seq = seq;
            generation += 1;
            sync = Instant::now();
            let mut s = shared.lock().unwrap();
            s.synced = bytes;
            s.written = bytes;
        }
        if end {
            if let Some(offset) = shared.lock().unwrap().missing {
                let mut gap = File::create_new(p.join("interrupted"))?;
                write!(gap, "{offset}")?;
                gap.sync_all()?;
                break;
            }
            File::create_new(p.join("closed"))?.sync_all()?;
            break;
        }
    }
    Ok(())
}
#[derive(PartialEq, Eq, PartialOrd, Ord, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub label: String,
    pub closed: bool,
    pub bytes: u64,
}
pub fn remove(entry: Entry) -> io::Result<()> {
    let p = &entry.path;
    let is_closed = p.join("closed").is_file();
    let is_interrupted = p.join("interrupted").is_file();
    check(
        ((entry.closed && is_closed) || (!entry.closed && is_interrupted))
            && fs::symlink_metadata(p)?.is_dir()
            && p.join("data.bin").metadata()?.len() == entry.bytes,
        "会话状态已变化",
    )?;
    let lease = File::options()
        .read(true)
        .write(true)
        .open(p.join("active.lock"))?;
    lease
        .try_lock()
        .map_err(|_| io::Error::other("会话使用中"))?;
    let known = [
        "data.bin",
        "index.bin",
        "checkpoint-0.json",
        "checkpoint-1.json",
        "manifest.json",
        "closed",
        "interrupted",
        "active.lock",
    ];
    for f in fs::read_dir(p)? {
        let f = f?;
        check(
            f.file_type()?.is_file() && known.iter().any(|s| f.file_name() == *s),
            "含未知文件，保留原目录",
        )?
    }
    // Remove payload files while holding `active.lock`, then release `lease`
    // before removing `active.lock` and the empty directory (Windows NTFS rejects
    // directory renames/deletes while any child handle remains open).
    for name in known.iter().take(7) {
        let f = p.join(name);
        if f.try_exists()? {
            fs::remove_file(f)?
        }
    }
    drop(lease);
    let lock_path = p.join("active.lock");
    if lock_path.try_exists()? {
        fs::remove_file(lock_path)?;
    }
    fs::remove_dir(p)
}
pub fn list(all: bool, cfg: &Config) -> (Vec<Entry>, String) {
    let mut out = vec![];
    let entries = match cfg.root().and_then(fs::read_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (out, String::new()),
        Err(e) => return (out, format!("扫描缓存失败 · {e}")),
    };
    let mut skipped = 0;
    for item in entries {
        let read_entry = || -> io::Result<Option<Entry>> {
            let item = item?;
            let path = item.path();
            if !item.file_name().to_string_lossy().starts_with("session-")
                || !item.file_type()?.is_dir()
            {
                return Ok(None);
            }
            let closed = path.join("closed").try_exists()?;
            if closed && !all {
                return Ok(None);
            }
            let lock = File::options()
                .read(true)
                .write(true)
                .open(path.join("active.lock"))?;
            match lock.try_lock() {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
                Err(e) => return Err(io::Error::other(e)),
            }
            let meta = path.join("manifest.json");
            check(meta.metadata()?.len() < 65536, "清单过大")?;
            let v: serde_json::Value = serde_json::from_slice(&fs::read(meta)?)?;
            check(v["format"] == "XS1", "未知格式")?;
            let bytes = path.join("data.bin").metadata()?.len();
            let label = format!(
                "{} · {} B · {}",
                v["name"].as_str().unwrap_or("串口"),
                bytes,
                if closed { "已结束" } else { "待恢复" }
            );
            Ok(Some(Entry {
                path,
                label,
                closed,
                bytes,
            }))
        };
        match read_entry() {
            Ok(Some(e)) => out.push(e),
            Err(_) => skipped += 1,
            _ => {}
        }
    }
    out.sort();
    out.reverse();
    (
        out,
        if skipped > 0 {
            format!("{skipped} 个会话无法读取，请检查清单和文件权限")
        } else {
            String::new()
        },
    )
}
fn word(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}
fn read(f: &mut File) -> io::Result<(u64, u64, u64, u8, Vec<u8>)> {
    let mut h = [0; 53];
    f.read_exact(&mut h)?;
    let len = word(&h[40..]);
    check(len <= MAX as u64, "记录长度异常")?;
    let mut data = vec![0; len as usize];
    f.read_exact(&mut data)?;
    let mut crc = crc32fast::Hasher::new();
    crc.update(&h[..49]);
    crc.update(&data);
    check(h[49..] == crc.finalize().to_le_bytes(), "校验失败")?;
    Ok((word(&h), word(&h[8..]), word(&h[16..]), h[48], data))
}
pub fn lookup(p: &Path, offset: u64, len: usize) -> io::Result<String> {
    let mut idx = File::open(p.join("index.bin"))?;
    let mut f = File::open(p.join("data.bin"))?;
    let (mut l, mut h) = (0, idx.metadata()?.len() / 16);
    while l < h {
        let m = (l + h) / 2;
        idx.seek(SeekFrom::Start(m * 16))?;
        let mut b = [0; 16];
        idx.read_exact(&mut b)?;
        if word(&b) > offset { h = m } else { l = m + 1 }
    }
    check(l > 0, "没有对应记录")?;
    idx.seek(SeekFrom::Start((l - 1) * 16 + 8))?;
    let mut b = [0; 8];
    idx.read_exact(&mut b)?;
    f.seek(SeekFrom::Start(word(&b)))?;
    let (seq, base, _, kind, data) = read(&mut f)?;
    check(
        seq + 1 == l
            && kind < 2
            && offset >= base
            && (offset - base)
                .checked_add(len as u64)
                .is_some_and(|end| end <= data.len() as u64),
        "原文不可用",
    )?;
    let i = (offset - base) as usize;
    Ok(
        String::from_utf8_lossy(&data[i.saturating_sub(64)..(i + len + 64).min(data.len())])
            .into_owned(),
    )
}
fn checkpoint(p: &Path) -> Option<(u64, u64, u64)> {
    if p.metadata().ok()?.len() > 4096 {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&fs::read(p).ok()?).ok()?;
    let fields = v["fields"].as_str()?;
    if v["crc"].as_u64()? != crc32fast::hash(fields.as_bytes()) as u64 {
        return None;
    }
    let mut values = fields.split(',').map(str::parse::<u64>);
    Some((
        values.next()?.ok()?,
        values.next()?.ok()?,
        values.next()?.ok()?,
    ))
}
pub fn recover(p: &Path, dest: &Path) -> io::Result<String> {
    let lease = File::options()
        .read(true)
        .write(true)
        .open(p.join("active.lock"))?;
    lease
        .try_lock()
        .map_err(|_| io::Error::other("会话仍在使用"))?;
    let mut f = File::open(p.join("data.bin"))?;
    let size = f.metadata()?.len();
    let cp = (0..2)
        .filter_map(|i| checkpoint(&p.join(format!("checkpoint-{i}.json"))))
        .filter(|v| v.2 <= size)
        .max();
    let (_, count, limit) = cp.unwrap_or((0, u64::MAX, size));
    let mut temp =
        tempfile::NamedTempFile::new_in(dest.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let mut out = BufWriter::new(temp.as_file_mut());
    out.write_all(b"time_ms,direction,length,hex\r\n")?;
    let mut n = 0;
    let mut pos = 0;
    let mut next = None;
    let mut rows = 0;
    while pos < limit && n < count {
        let Ok((seq, off, ms, kind, data)) = read(&mut f) else {
            break;
        };
        let end = f.stream_position()?;
        if end > limit || seq != n || next.is_some_and(|v| off != v) {
            break;
        }
        next = off.checked_add(data.len() as u64);
        pos = end;
        n += 1;
        if kind < 2 {
            rows += 1;
            let mut line = vec![];
            super::archive::csv_line(&mut line, ms, kind == 1, &data)?;
            out.write_all(&line)?
        }
    }
    out.flush()?;
    out.get_ref().sync_all()?;
    drop(out);
    check(rows > 0, "无有效收发记录")?;
    temp.persist_noclobber(dest).map_err(|e| e.error)?;
    let status = if !p.join("closed").exists() {
        let mut text = String::new();
        if let Ok(gap) = File::open(p.join("interrupted"))
            && gap.take(32).read_to_string(&mut text).is_ok()
            && let Ok(off) = text.parse::<u64>()
        {
            format!("记录中断于字节 {off}，后续缺失量未知")
        } else {
            "异常结束，未写入量未知".into()
        }
    } else {
        "正常结束".into()
    };
    Ok(format!(
        "{status} · {} · {rows} 条 · 文件内未恢复 {} 字节",
        if cp.is_some() && pos == limit && count == n {
            "已校验检查点"
        } else {
            "仅扫描前缀，完整性未确认"
        },
        size - pos
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_mock_session(dir: &Path, marker: &str, data_len: usize) -> Entry {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("data.bin"), vec![0xAAu8; data_len]).unwrap();
        fs::write(dir.join("index.bin"), []).unwrap();
        fs::write(
            dir.join("manifest.json"),
            r#"{"format":"XS1","name":"COM1"}"#,
        )
        .unwrap();
        fs::write(dir.join("active.lock"), []).unwrap();
        fs::write(dir.join(marker), b"0").unwrap();
        Entry {
            path: dir.to_path_buf(),
            label: "COM1".into(),
            closed: marker == "closed",
            bytes: data_len as u64,
        }
    }

    #[test]
    fn remove_deletes_unclosed_interrupted_session_and_rejects_active_lock() {
        let root = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let interrupted_dir = root.path().join("session-interrupted");
        let entry = write_mock_session(&interrupted_dir, "interrupted", 32);
        // Active exclusive lock on active.lock must block removal.
        let active_lease = File::options()
            .read(true)
            .write(true)
            .open(interrupted_dir.join("active.lock"))
            .unwrap();
        active_lease.try_lock().unwrap();
        assert!(remove(entry.clone()).is_err());
        drop(active_lease);

        // Once unlocked, interrupted session removes cleanly (including Windows NTFS lock file).
        remove(entry).unwrap();
        assert!(!interrupted_dir.exists());

        // Closed session also removes cleanly.
        let closed_dir = root.path().join("session-closed");
        let closed = write_mock_session(&closed_dir, "closed", 16);
        remove(closed).unwrap();
        assert!(!closed_dir.exists());
    }
}

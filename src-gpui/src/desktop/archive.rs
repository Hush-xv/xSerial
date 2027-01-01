use super::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender},
};

pub(super) const ROTATE_PRESETS: [(Option<u64>, &str); 5] = [
    (None, "关闭"),
    (Some(15 * 60), "每 15 分钟"),
    (Some(60 * 60), "每 1 小时"),
    (Some(6 * 60 * 60), "每 6 小时"),
    (Some(24 * 60 * 60), "每 24 小时"),
];

pub(super) const KEEP_PRESETS: [(Option<usize>, &str); 5] = [
    (None, "不限"),
    (Some(10), "保留最近 10 卷"),
    (Some(24), "保留最近 24 卷"),
    (Some(50), "保留最近 50 卷"),
    (Some(100), "保留最近 100 卷"),
];

pub(super) struct Settings {
    pub dir: Entity<InputState>,
    pub size: Entity<InputState>,
    pub format: usize,
    pub scope: usize,
    pub event: Option<monitor::Bucket>,
    pub last: Option<Progress>,
    pub direction: usize,
    pub csv: bool,
    pub rotate: usize,
    pub keep: usize,
    pub busy: bool,
    pub epoch: u64,
    pub saved: bool,
    pub note: String,
}
impl Settings {
    pub fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let dir = commands::library_path()
            .map(|p| p.with_file_name("logs"))
            .unwrap_or_default();
        Self {
            dir: practical::field(&dir.to_string_lossy(), w, cx),
            size: practical::field("4", w, cx),
            format: 0,
            scope: 0,
            event: None,
            last: None,
            direction: 0,
            csv: false,
            rotate: 0,
            keep: 0,
            busy: false,
            epoch: 0,
            saved: false,
            note: String::new(),
        }
    }
    pub(super) fn rotate_duration(&self) -> Option<Duration> {
        ROTATE_PRESETS
            .get(self.rotate)
            .and_then(|(secs, _)| *secs)
            .map(Duration::from_secs)
    }
    pub(super) fn max_volumes(&self) -> Option<usize> {
        KEEP_PRESETS.get(self.keep).and_then(|(cap, _)| *cap)
    }
    fn path(&self, cx: &App) -> PathBuf {
        PathBuf::from(self.dir.read(cx).value().trim())
    }
}
fn recording_key() -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    format!("xserial-{ts}-{}", ID.fetch_add(1, Ordering::Relaxed))
}
fn require_space(free: u64, planned: u64) -> io::Result<u64> {
    let required = planned.saturating_add(16 * 1024 * 1024);
    if free < required {
        return Err(io::Error::other(format!(
            "磁盘空间不足 · 可用 {} MiB · 含预留需 {} MiB，请更换目录",
            free >> 20,
            required.div_ceil(1 << 20)
        )));
    }
    Ok(free)
}
pub(crate) fn preflight(dir: &Path, planned: u64) -> io::Result<u64> {
    require_space(serial_app::available_bytes(dir)?, planned)
}
fn prepare(dir: &Path, planned: u64) -> io::Result<u64> {
    if !dir.is_absolute() {
        return Err(io::Error::other("请输入绝对目录"));
    }
    std::fs::create_dir_all(dir)?;
    preflight(dir, planned)
}
fn exclusive(path: &Path, new: bool) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options.create_new(new).write(new).read(!new).open(path)
}
type Current = std::sync::Mutex<(usize, PathBuf)>;
fn finish_volume(mut out: BufWriter<std::fs::File>, active: &Current) -> io::Result<PathBuf> {
    out.flush()?;
    out.get_ref().sync_all()?;
    drop(out);
    let lock = || {
        active
            .lock()
            .map_err(|_| io::Error::other("无法更新分卷信息"))
    };
    let src = lock()?.1.clone();
    let dest = src.with_extension("");
    let mut temp = tempfile::TempPath::try_from_path(src)?;
    // A failed publication must leave the only copy available for recovery.
    temp.disable_cleanup(true);
    temp.persist_noclobber(&dest).map_err(|e| e.error)?;
    lock()?.1 = dest.clone();
    Ok(dest)
}
fn recover(path: &Path) -> io::Result<String> {
    use std::io::Read;
    let dir = path.parent().ok_or_else(|| io::Error::other("目录无效"))?;
    let original = path.with_extension("");
    let ext = original
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if path.extension().is_none_or(|s| s != "partial") || !matches!(ext, "bin" | "csv") {
        return Err(io::Error::other("请选择 .bin.partial 或 .csv.partial 文件"));
    }
    let mut src = exclusive(path, false)
        .map_err(|e| io::Error::other(format!("无法读取，确认记录已停止 · {e}")))?;
    let size = src.metadata()?.len();
    if size == 0 || (ext == "csv" && size > 64 * 1024 * 1024) {
        return Err(io::Error::other("空文件或 CSV 超过 64 MiB"));
    }
    preflight(dir, size)?;
    let dest = dir.join(format!("{}-recovered.{ext}", recording_key()));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    let kept = if ext == "csv" {
        let mut bytes = Vec::new();
        Read::by_ref(&mut src).take(size).read_to_end(&mut bytes)?;
        let end = bytes.iter().rposition(|&v| v == b'\n').map_or(0, |i| i + 1);
        tmp.write_all(&bytes[..end])?;
        tmp.flush()?;
        let parsed = trp::Trace::load_csv(tmp.path()).map_err(io::Error::other)?;
        if !parsed.csv_warning.is_empty() {
            return Err(io::Error::other(parsed.csv_warning));
        }
        end as u64
    } else {
        let n = io::copy(&mut src, &mut tmp)?;
        if n != size {
            return Err(io::Error::other("文件长度变化，恢复已停止"));
        }
        n
    };
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(&dest).map_err(|e| e.error)?;
    Ok(format!(
        "已恢复 {kept} B · 未提交尾部 {} B · 原件保留 · {}",
        size - kept,
        dest.display()
    ))
}
fn create_file(dir: &Path, name: &str) -> io::Result<(PathBuf, BufWriter<std::fs::File>)> {
    if !dir.is_absolute() {
        return Err(io::Error::other("请输入绝对目录"));
    }
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    let f = std::fs::File::create_new(&path)?;
    Ok((path, BufWriter::new(f)))
}
pub(super) struct Snapshot {
    doc: Arc<Document>,
    meta: Vec<(u64, bool)>,
    first_row: usize,
    ids: Option<Arc<Vec<usize>>>,
    range: std::ops::Range<usize>,
    codec: u8,
}
impl Snapshot {
    pub(super) fn trigger(l: &Lab) -> Self {
        let doc = l.sim().incoming.clone().unwrap_or_else(|| l.doc.clone());
        Self {
            first_row: 0, meta: l.sim().metadata(0..doc.lines(), true),
            range: 0..doc.byte_len(), ids: None, codec: l.sim().codec, doc,
        }
    }
    fn rows(&self) -> impl Iterator<Item = (u64, bool, std::ops::Range<usize>)> + '_ {
        self.meta
            .iter()
            .enumerate()
            .filter_map(|(index, &(ms, tx))| {
                let row = self.first_row + index;
                if self
                    .ids
                    .as_ref()
                    .is_some_and(|v| v.binary_search(&row).is_err())
                {
                    return None;
                }
                let from = self.doc.start(row).max(self.range.start);
                let to = self.doc.start(row + 1).min(self.range.end);
                (to > from).then_some((ms, tx, from..to))
            })
    }
    pub(super) fn save(self, dir: PathBuf, fmt: usize) -> io::Result<String> {
        let (payload, records) = self.rows().fold((0u64, 0u64), |(n, rows), (_, _, range)| {
            (n + range.len() as u64, rows + 1)
        });
        if records == 0 {
            return Err(io::Error::other("没有可导出的内容"));
        }
        let planned = match fmt {
            0 => payload,
            2 => payload * 3,
            _ => payload * 3 + records * 40 + 64,
        };
        prepare(&dir, planned)?;
        let path = dir.join(format!(
            "{}.{}",
            recording_key(),
            ["bin", "txt", "hex", "csv"][fmt]
        ));
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        let mut out = BufWriter::new(tmp.as_file_mut());
        if fmt == 3 {
            writeln!(out, "{CSV_HEADER}")?
        }
        let mut count = 0;
        let mut line = Vec::new();
        for (ms, tx, range) in self.rows() {
            let bytes = self.doc.slice(range);
            count += bytes.len();
            let dir = if tx { "TX" } else { "RX" };
            match fmt {
                0 => out.write_all(&bytes)?,
                1 => writeln!(
                    out,
                    "{} {dir} {}",
                    simulation::clock_text(ms),
                    codec::decode(&bytes, self.codec).trim_end_matches(['\r', '\n'])
                )?,
                2 => writeln!(out, "{}", ui::hexstr(&bytes))?,
                _ => {
                    csv_line(&mut line, ms, tx, &bytes)?;
                    out.write_all(&line)?;
                }
            }
        }
        out.flush()?;
        drop(out);
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&path).map_err(|e| e.error)?;
        Ok(format!("已导出 {count} B · {}", path.display()))
    }
}
pub(super) const CSV_HEADER: &str = "time_ms,direction,length,hex";
pub(super) fn csv_line(out: &mut Vec<u8>, ms: u64, tx: bool, data: &[u8]) -> io::Result<()> {
    out.clear();
    write!(out, "{ms},{},{},", if tx { "TX" } else { "RX" }, data.len())?;
    const HEX: &[u8] = b"0123456789ABCDEF";
    out.reserve(data.len() * 3);
    for &b in data {
        out.extend_from_slice(&[HEX[(b >> 4) as usize], HEX[(b & 15) as usize], b' ']);
    }
    if let Some(tail) = out.last_mut() {
        *tail = b'\n'
    }
    Ok(())
}
const BATCH: usize = 8192;
const FLUSH_INTERVAL: Duration = Duration::from_millis(100);
pub(super) struct Progress {
    pub path: PathBuf,
    pub volume: usize,
    pub bytes: usize,
    pub seconds: u64,
    pub free: usize,
    pub pruned: usize,
}
enum Message {
    Data(Vec<u8>),
    Line(u64, u32),
}
pub(super) struct Recorder {
    current: Arc<std::sync::Mutex<(usize, PathBuf)>>,
    started: Instant,
    csv: bool,
    direction: usize,
    pending: Vec<u8>,
    queue: Option<SyncSender<Message>>,
    done: Receiver<io::Result<usize>>,
    overflow: bool,
    confirmed: Arc<AtomicUsize>,
    free: Arc<AtomicUsize>,
    pruned: Arc<AtomicUsize>,
    commit: Arc<std::sync::atomic::AtomicBool>,
}
struct ClosedVolume {
    path: PathBuf,
    bytes: u64,
    modified: std::time::SystemTime,
}

fn retain_volume(
    completed: &mut VecDeque<ClosedVolume>,
    path: PathBuf,
    cap: usize,
    pruned: &AtomicUsize,
) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(&path)?;
    completed.push_back(ClosedVolume {
        path,
        bytes: meta.len(),
        modified: meta.modified()?,
    });
    while completed.len() > cap {
        let Some(old) = completed.front() else { break };
        // Never advance past a blocked or changed volume to delete a newer one.
        match std::fs::symlink_metadata(&old.path) {
            Ok(m) if m.is_file() && m.len() == old.bytes && m.modified()? == old.modified => {
                std::fs::remove_file(&old.path)?;
                pruned.fetch_add(1, Ordering::Relaxed);
            }
            Ok(_) => return Err(io::Error::other("历史分卷已被替换或修改，保留文件")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        completed.pop_front();
    }
    Ok(())
}

impl Recorder {
    #[cfg(test)]
    fn start(dir: PathBuf, limit: usize, direction: usize, csv: bool) -> io::Result<Self> {
        Self::start_with_policy(dir, limit, direction, csv, None, None)
    }

    fn start_with_policy(
        dir: PathBuf,
        limit: usize,
        direction: usize,
        csv: bool,
        rotate_every: Option<Duration>,
        max_volumes: Option<usize>,
    ) -> io::Result<Self> {
        let (send, recv) = mpsc::sync_channel::<Message>(256);
        let confirmed = Arc::new(AtomicUsize::new(0));
        let flushed = confirmed.clone();
        let free = Arc::new(AtomicUsize::new(0));
        let space = free.clone();
        let pruned = Arc::new(AtomicUsize::new(0));
        let pruned_count = pruned.clone();
        let commit = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let publish = commit.clone();
        let current = Arc::new(std::sync::Mutex::new((0usize, PathBuf::new())));
        let active = current.clone();
        let (tx, done) = mpsc::channel();
        std::thread::Builder::new()
            .name("xserial-archive".into())
            .spawn(move || {
                let run = || -> io::Result<usize> {
                    let key = recording_key();
                    let ext = if csv { "csv" } else { "bin" };
                    let mut number = 0usize;
                    let mut completed = VecDeque::new();
                    let mut publish_volume = |w| -> io::Result<()> {
                        let finished = finish_volume(w, &active)?;
                        if let Some(cap) = max_volumes {
                            retain_volume(&mut completed, finished, cap, &pruned_count)
                                .map_err(|e| io::Error::other(format!("滚动清理失败 · {e}")))?;
                        }
                        Ok(())
                    };
                    let mut next_file = || -> io::Result<_> {
                        number += 1;
                        space.store(prepare(&dir,limit as u64)? as usize,Ordering::Relaxed);
                        let path=dir.join(format!("{key}-part{number:06}.{ext}.partial"));
                        let writer=BufWriter::new(exclusive(&path,true)?);
                        let mut target = active
                            .lock()
                            .map_err(|_| io::Error::other("无法更新分卷信息"))?;
                        target.0 = number;
                        target.1 = path;
                        Ok(writer)
                    };
                    let mut writer = if csv {
                        // Fail early for a bad directory, but never publish a headerless CSV.
                        space.store(prepare(&dir, limit as u64)? as usize, Ordering::Relaxed);
                        None
                    } else {
                        Some(next_file()?)
                    };
                    let mut volume_started = Instant::now();
                    let mut checked=Instant::now();
                    let mut pending = Vec::new();
                    let mut line = Vec::new();
                    let mut rows = 0;
                    let mut diagnostics = None;
                    let mut volume_bytes = 0;
                    let header = CSV_HEADER.len() + 1;
                    let mut total = 0;
                    // The deadline belongs to the oldest unflushed byte, not the last packet.
                    let mut deadline: Option<Instant> = None;
                    loop {
                        let next_rotate = rotate_every.and_then(|d| {
                            (volume_bytes > 0 && writer.is_some() && pending.is_empty())
                                .then(|| volume_started + d)
                        });
                        let wake_at = match (deadline, next_rotate) {
                            (Some(a), Some(b)) => Some(a.min(b)),
                            (a, b) => a.or(b),
                        };
                        let received = if let Some(at) = wake_at {
                            let wait = at.saturating_duration_since(Instant::now());
                            if wait.is_zero() {
                                None
                            } else {
                                match recv.recv_timeout(wait) {
                                    Ok(data) => Some(data),
                                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                                }
                            }
                        } else {
                            let Ok(data) = recv.recv() else { break };
                            Some(data)
                        };
                        let Some(buf) = received else {
                            let now = Instant::now();
                            if deadline.is_some_and(|at| now >= at) {
                                if let Some(w) = writer.as_mut() {
                                    w.flush()?;
                                }
                                flushed.store(total, Ordering::Release);
                                deadline = None;
                            }
                            if rotate_every.is_some_and(|d| {
                                volume_bytes > 0
                                    && pending.is_empty()
                                    && volume_started.elapsed() >= d
                            }) && let Some(mut w) = writer.take()
                            {
                                w.flush()?;
                                flushed.store(total, Ordering::Release);
                                publish_volume(w)?;
                                volume_bytes = 0;
                                rows = 0;
                                deadline = None;
                            }
                            continue;
                        };
                        if checked.elapsed()>=Duration::from_secs(2){
                            space.store(preflight(&dir,BATCH as u64)? as usize,Ordering::Relaxed);
                            checked=Instant::now();
                        }
                        let buf=match buf {
                            Message::Data(bytes)=>bytes,
                            Message::Line(ms,flags)=>{
                                if diagnostics.is_none(){
                                    diagnostics=Some(create_file(&dir,&format!("{key}.events.txt"))?.1);
                                }
                                if let Some(file)=diagnostics.as_mut(){
                                    let event=if flags==0 {"队列溢出"} else {"线路异常"};
                                    if csv {
                                        // Also store the local offset so rolling retention may prune older volumes.
                                        let part = active.lock().map_err(|_| io::Error::other("无法读取分卷信息"))?.0
                                            + usize::from(writer.is_none());
                                        writeln!(file,"time_ms={ms} stored_bytes={total} {event} flags=0x{flags:X} part={part} offset={volume_bytes}")?;
                                    } else {
                                        writeln!(file,"time_ms={ms} stored_bytes={total} {event} flags=0x{flags:X}")?;
                                    }
                                    file.flush()?;
                                }
                                continue;
                            }
                        };
                        deadline.get_or_insert_with(|| Instant::now() + FLUSH_INTERVAL);
                        if csv {
                            pending.extend_from_slice(&buf);
                            let mut stream = pending.as_slice();
                            while stream.len() >= 13 {
                                let n =
                                    u32::from_le_bytes(stream[9..13].try_into().unwrap()) as usize;
                                let Some(frame_end) = 13usize.checked_add(n) else {
                                    return Err(io::Error::other("记录帧长度溢出"));
                                };
                                if stream.len() < frame_end {
                                    break;
                                }
                                let ms = u64::from_le_bytes(stream[..8].try_into().unwrap());
                                csv_line(&mut line, ms, stream[8] != 0, &stream[13..frame_end])?;
                                stream = &stream[frame_end..];
                                let time_due = rotate_every
                                    .is_some_and(|d| volume_started.elapsed() >= d);
                                // Each volume is independently readable. Never split a record.
                                if rows != 0
                                    && (volume_bytes + line.len() > limit
                                        || rows >= 500_000
                                        || time_due)
                                {
                                    if let Some(mut w) = writer.take() {
                                        w.flush()?;
                                        flushed.store(total, Ordering::Release);
                                        publish_volume(w)?;
                                    }
                                    writer = Some(next_file()?);
                                    volume_started = Instant::now();
                                    volume_bytes = 0;
                                    rows = 0;
                                }
                                if writer.is_none() {
                                    writer = Some(next_file()?);
                                    volume_started = Instant::now();
                                }
                                let w = writer.as_mut().unwrap();
                                if rows == 0 {
                                    writeln!(w, "{CSV_HEADER}")?;
                                    total += header;
                                    volume_bytes += header;
                                }
                                w.write_all(&line)?;
                                total += line.len();
                                volume_bytes += line.len();
                                rows += 1;
                            }
                            let used = pending.len() - stream.len();
                            pending.drain(..used);
                            continue;
                        }
                        let mut bytes = &buf[..];
                        while !bytes.is_empty() {
                            let time_due = rotate_every
                                .is_some_and(|d| volume_started.elapsed() >= d);
                            if volume_bytes > 0 && (volume_bytes >= limit || time_due) {
                                if let Some(mut w) = writer.take() {
                                    w.flush()?;
                                    flushed.store(total, Ordering::Release);
                                    publish_volume(w)?;
                                }
                                writer = Some(next_file()?);
                                volume_started = Instant::now();
                                volume_bytes = 0;
                            }
                            if writer.is_none() {
                                writer = Some(next_file()?);
                                volume_started = Instant::now();
                            }
                            let w = writer.as_mut().unwrap();
                            let n = (limit - volume_bytes).min(bytes.len());
                            w.write_all(&bytes[..n])?;
                            bytes = &bytes[n..];
                            volume_bytes += n;
                            total += n;
                        }
                    }
                    if let Some(w) = writer.as_mut() {
                        w.flush()?;
                    }
                    flushed.store(total, Ordering::Release);
                    if !pending.is_empty() {
                        return Err(io::Error::other("记录队列中断 · 已保留完整行"));
                    }
                    if !publish.load(Ordering::Acquire) {
                        return Err(io::Error::other("记录未正常结束 · 请恢复未完成分卷"));
                    }
                    if let Some(file)=diagnostics {file.get_ref().sync_all()?;}
                    if let Some(w) = writer.take() {
                        publish_volume(w)?;
                    }
                    Ok(total)
                };
                let _ = tx.send(run());
            })?;
        Ok(Self {
            csv,
            direction,
            pending: Vec::new(),
            queue: Some(send),
            done,
            overflow: false,
            confirmed,
            free,
            pruned,
            commit,
            current,
            started: Instant::now(),
        })
    }
    pub fn write(&mut self, ms: u64, tx: bool, data: &[u8]) {
        if self.direction != 0 && self.direction != 1 + usize::from(tx) {
            return;
        }
        // Internal framing crosses queue batches. Formatting stays on the file worker.
        if self.csv {
            let Ok(len) = u32::try_from(data.len()) else {
                self.overflow = true;
                self.queue = None;
                return;
            };
            self.enqueue(&ms.to_le_bytes());
            self.enqueue(&[u8::from(tx)]);
            self.enqueue(&len.to_le_bytes());
        }
        self.enqueue(data)
    }
    fn enqueue(&mut self, mut data: &[u8]) {
        // Raw BIN has no frame separators. Preserve the exact order across RX/TX.
        while !data.is_empty() && self.queue.is_some() {
            let n = data.len().min(BATCH - self.pending.len());
            self.pending.extend_from_slice(&data[..n]);
            data = &data[n..];
            if self.pending.len() == BATCH {
                self.submit();
            }
        }
    }
    pub(super) fn line_event(&mut self, ms: u64, flags: u32) {
        self.submit();
        self.send(Message::Line(ms, flags));
    }
    pub(super) fn submit(&mut self) {
        if !self.pending.is_empty() {
            let batch = std::mem::take(&mut self.pending);
            self.send(Message::Data(batch));
        }
    }
    fn send(&mut self, msg: Message) {
        if let Some(tx) = &self.queue
            && let Err(err) = tx.try_send(msg)
        {
            self.overflow = matches!(err, mpsc::TrySendError::Full(_));
            self.queue = None;
        }
    }
    pub fn elapsed(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
    pub fn progress(&self) -> Option<Progress> {
        let current = self.current.lock().ok()?;
        (current.0 > 0).then(|| Progress {
            volume: current.0,
            path: current.1.clone(),
            seconds: self.elapsed(),
            bytes: self.written(),
            free: self.free.load(Ordering::Relaxed),
            pruned: self.pruned.load(Ordering::Relaxed),
        })
    }
    pub fn written(&self) -> usize {
        self.confirmed.load(Ordering::Acquire)
    }
    pub fn state(&self) -> &'static str {
        if self.stopping() {
            "正在停止"
        } else if self.written() == 0 {
            "等待首次写入"
        } else {
            if self.csv {
                "CSV 记录中"
            } else {
                "BIN 记录中"
            }
        }
    }
    pub(super) fn stop(&mut self) {
        self.submit();
        if self.queue.is_some() {
            self.commit.store(true, Ordering::Release);
            self.queue = None;
        }
    }
    pub fn stopping(&self) -> bool {
        self.queue.is_none()
    }
}
impl Console {
    pub(super) fn recover_volume(&mut self, cx: &mut Context<Self>) {
        let target = self.log();
        let e = &mut self.tabs[self.active].opts.export;
        if e.busy {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("恢复未完成分卷".into()),
        });
        e.epoch = e.epoch.wrapping_add(1);
        e.saved = false;
        e.busy = true;
        e.note = "选择 .bin.partial 或 .csv.partial 文件".into();
        self.sync_island(cx);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let mut saved = false;
            let message = match picker.await {
                Ok(Ok(Some(mut paths))) if !paths.is_empty() => {
                    let path = paths.remove(0);
                    let result = cx.background_spawn(async move { recover(&path) }).await;
                    saved = result.is_ok();
                    result.unwrap_or_else(|e| format!("恢复失败 · {e}"))
                }
                Ok(Ok(_)) => "已取消恢复".to_owned(),
                _ => "打开文件选择器失败".to_owned(),
            };
            let _ = weak.update(cx, |s, cx| {
                if let Some(t) = s.tabs.iter_mut().find(|t| t.log == target) {
                    t.opts.export.saved = saved;
                    t.opts.export.busy = false;
                    t.opts.export.note = message;
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(super) fn export_snapshot(&mut self, cx: &mut Context<Self>) {
        let t = &mut self.tabs[self.active];
        let e = &mut t.opts.export;
        if e.busy {
            return;
        }
        let l = t.log.read(cx);
        let sim = l.sim();
        let latest = matches!(e.scope, 0 | 3 | 4);
        let doc = if latest {
            sim.incoming.clone().unwrap_or_else(|| l.doc.clone())
        } else {
            l.doc.clone()
        };
        let mut selected = 0..doc.lines();
        let range = if matches!(e.scope, 3 | 4) {
            let Some(b) = (if e.scope == 4 {
                e.event
            } else {
                sim.monitor.interval()
            }) else {
                e.note = "请先在通信监视器中选择区间".into();
                cx.notify();
                return;
            };
            match sim.monitor.rows_in(b, doc.lines()) {
                Ok(rows) => {
                    let bytes = doc.start(rows.start)..doc.start(rows.end);
                    selected = rows;
                    bytes
                }
                Err(reason) => {
                    e.note = reason.into();
                    cx.notify();
                    return;
                }
            }
        } else if e.scope == 1 {
            l.selection.range()
        } else {
            0..doc.byte_len()
        };
        let ids = if latest { None } else { l.projected() };
        if range.is_empty() || ids.as_ref().is_some_and(|v| v.is_empty()) {
            e.note = "没有可导出的内容".into();
            cx.notify();
            return;
        }
        let data = Snapshot {
            first_row: selected.start,
            meta: sim.metadata(selected, latest),
            doc,
            range,
            ids,
            codec: sim.codec,
        };
        let path = e.path(cx);
        let format = e.format;
        let target = t.log.clone();
        e.epoch = e.epoch.wrapping_add(1);
        e.saved = false;
        e.busy = true;
        e.note = "正在导出…".into();
        self.sync_island(cx);
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move { data.save(path, format) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if let Some(t) = s.tabs.iter_mut().find(|t| t.log == target) {
                    let e = &mut t.opts.export;
                    e.saved = result.is_ok();
                    e.busy = false;
                    e.note = result.unwrap_or_else(|err| format!("导出失败 · {err}"));
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(super) fn toggle_archive(&mut self, cx: &mut Context<Self>) {
        let t = &mut self.tabs[self.active];
        let e = &mut t.opts.export;
        let path = e.path(cx);
        let size = e.size.read(cx).value().trim().parse::<usize>().unwrap_or(0);
        t.log.update(cx, |l, cx| {
            let slot = &mut l.sim_mut().recorder;
            if let Some(r) = slot {
                r.stop();
                e.note = "正在写完剩余数据…".into()
            } else if e.csv && size > 64 {
                e.note = "需要将 CSV 分卷设置为 1～64 MiB".into()
            } else if !(1..=1024).contains(&size) || !path.is_absolute() {
                e.note = "需要绝对目录和 1～1024 MiB 分卷大小".into()
            } else {
                match Recorder::start_with_policy(
                    path,
                    size * 1024 * 1024,
                    e.direction,
                    e.csv,
                    e.rotate_duration(),
                    e.max_volumes(),
                ) {
                    Ok(r) => {
                        e.last = None;
                        *slot = Some(r);
                        e.note = "仅保存开始后的匹配数据".into()
                    }
                    Err(err) => {
                        e.note = err.to_string();
                        l.sim_mut().monitor.archive_error(e.note.clone());
                    }
                }
            }
            cx.notify()
        });
        cx.notify()
    }
}
impl Tab {
    pub(super) fn check_archive(&mut self, cx: &mut Context<Console>) {
        let Some(r) = self.log.read(cx).sim().recorder.as_ref() else {
            return;
        };
        let written = r.written();
        if written > 0 && self.log.read(cx).sim().monitor.failure.is_some() {
            self.log.update(cx, |l, cx| {
                l.sim_mut().monitor.failure = None;
                cx.notify()
            });
            cx.notify();
            return;
        }
        let result = match r.done.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err(io::Error::other("写入线程已退出")),
        };
        let failed = r.overflow || result.is_err();
        let result_nonzero = result.as_ref().is_ok_and(|&n| n > 0);
        self.opts.export.last = r.progress();
        let written = r.written();
        let volume = self.opts.export.last.as_ref().map_or(0, |v| v.volume);
        let pruned = self.opts.export.last.as_ref().map_or(0, |v| v.pruned);
        let vol_summary = if volume > 0 {
            if pruned > 0 {
                format!(" · 共 {volume} 卷（已滚动清理 {pruned} 卷）")
            } else {
                format!(" · 共 {volume} 卷")
            }
        } else {
            String::new()
        };
        let message = match result {
            Ok(n) if r.overflow => format!("自动保存队列已满，已停止，仅写入 {n} B{vol_summary}"),
            Ok(0) if r.csv => "自动保存已停止 · 没有符合条件的数据".into(),
            Ok(n) => format!("自动保存已停止 · {n} B{vol_summary}"),
            Err(_) if r.overflow => {
                format!("自动保存队列已满 · 已确认 {written} B · 请检查未完成分卷")
            }
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                format!("录制写入被拒绝 · 请在录制旁的下拉菜单更换目录 · 已确认 {written} B · {err}")
            }
            Err(err) => format!("自动保存失败 · {err} · 已确认 {written} B · 已写分卷 {volume}"),
        };
        self.opts.export.note = message.clone();
        self.log.update(cx, |l, cx| {
            l.sim_mut().recorder = None;
            if !failed && result_nonzero {
                l.sim_mut().monitor.failure = None;
            }
            if failed {
                l.sim_mut().monitor.archive_error(message.clone());
            }
            l.status = message;
            cx.notify()
        });
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::Recorder;
    use std::{io, time::Duration};
    fn stop(r: &mut Recorder) -> io::Result<usize> {
        r.stop();
        r.done
            .recv_timeout(Duration::from_secs(3))
            .expect("recorder terminal result")
    }
    #[test]
    fn invalid_recording_directory_reports_failure() {
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let path = d.path().join("file");
        std::fs::write(&path, b"original").unwrap();
        let mut r = Recorder::start(path.clone(), 1024, 0, false).unwrap();
        r.write(1, false, b"new");
        assert!(stop(&mut r).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"original");
    }
    #[test]
    fn empty_or_filtered_csv_has_no_spurious_volume_but_keeps_events() {
        for event in [false, true] {
            let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
            let mut r = Recorder::start(d.path().into(), 1024, 1, true).unwrap();
            if event {
                r.write(10, true, b"filtered");
                r.line_event(11, 2);
            }
            assert_eq!(stop(&mut r).unwrap(), 0);
            let files: Vec<_> = std::fs::read_dir(d.path()).unwrap().flatten().collect();
            assert_eq!(files.len(), usize::from(event));
            assert!(files.iter().all(|e| e.path().extension().unwrap() == "txt"));
        }
    }

    #[test]
    fn csv_line_faults_cut_the_correct_row_even_at_equal_timestamps() {
        use crate::desktop::trp::{Trace, timeline::Timeline};
        use serial_core::numeric::{OVERFLOW, RX_ERROR};
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let mut r = Recorder::start(d.path().into(), 1024, 0, true).unwrap();
        r.write(100, false, b"V=1");
        r.line_event(100, 2);
        r.line_event(100, 0);
        r.write(100, false, b"V=2");
        r.write(100, false, b"V=3");
        stop(&mut r).unwrap();
        let trace = Trace::load(&r.progress().unwrap().path).unwrap();
        assert_eq!(trace.csv_cuts, [(1, RX_ERROR | OVERFLOW)]);
        assert_eq!(
            Timeline::build(&trace).cuts.as_slice(),
            &[(1, RX_ERROR | OVERFLOW)]
        );
    }

    #[test]
    fn retained_csv_keeps_fault_locations_when_earlier_volumes_are_pruned() {
        use crate::desktop::trp::Trace;
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let mut r =
            Recorder::start_with_policy(d.path().into(), 70, 0, true, None, Some(1)).unwrap();
        r.write(100, false, b"V=1");
        r.write(100, false, b"V=2");
        r.write(100, false, b"V=3");
        r.line_event(100, 2);
        r.write(100, false, b"V=4");
        stop(&mut r).unwrap();
        let last = r.progress().unwrap();
        assert_eq!((last.volume, last.pruned), (2, 1));
        let trace = Trace::load(&last.path).unwrap();
        assert_eq!(trace.csv_cuts, [(1, serial_core::numeric::RX_ERROR)]);
    }

    #[test]
    fn legacy_event_offsets_require_intact_earlier_parts() {
        use crate::desktop::trp::Trace;
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let first = d.path().join("xserial-123-0-part000001.csv");
        let second = d.path().join("xserial-123-0-part000002.csv");
        let content = format!("{}\n10,RX,1,01\n", super::CSV_HEADER);
        std::fs::write(&second, format!("{content}10,RX,1,02\n")).unwrap();
        let pos = content.len() * 2;
        let events = d.path().join("xserial-123-0.events.txt");
        std::fs::write(
            &events,
            format!("time_ms=10 stored_bytes={pos} 线路异常 flags=0x1\n"),
        )
        .unwrap();
        assert!(Trace::load(&second).unwrap().csv_cuts.is_empty());
        std::fs::write(first, content).unwrap();
        assert_eq!(
            Trace::load(&second).unwrap().csv_cuts,
            [(1, serial_core::numeric::RX_ERROR)]
        );
    }

    #[test]
    fn binary_rollover_preserves_wire_order() {
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let mut r = Recorder::start(d.path().into(), 4, 0, false).unwrap();
        r.write(1, false, b"abc");
        r.write(2, true, b"defghi");
        assert_eq!(stop(&mut r).unwrap(), 9);
        let mut files = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect::<Vec<_>>();
        files.sort();
        assert_eq!(files.len(), 3);
        assert_eq!(
            files
                .iter()
                .flat_map(|p| std::fs::read(p).unwrap())
                .collect::<Vec<_>>(),
            b"abcdefghi"
        );
    }
    #[test]
    fn time_rotation_splits_csv_without_breaking_rows() {
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let mut r = Recorder::start_with_policy(
            d.path().into(),
            1024 * 1024,
            0,
            true,
            Some(Duration::from_millis(60)),
            None,
        )
        .unwrap();
        r.write(1000, false, b"first");
        r.submit();
        let wait_until = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < wait_until {
            let has_csv = std::fs::read_dir(d.path())
                .unwrap()
                .flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "csv"));
            if has_csv {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        r.write(2000, true, b"second");
        assert!(stop(&mut r).unwrap() > 0);
        let files: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(files.len(), 2);
        for p in files {
            let doc = super::trp::Trace::load_csv(&p).unwrap();
            assert_eq!(doc.rows.len(), 1);
        }
    }
    #[test]
    fn retention_error_does_not_advance_the_queue_or_delete_newer_volumes() {
        use super::{AtomicUsize, Ordering, VecDeque, retain_volume};
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let old = d.path().join("old.bin");
        let new = d.path().join("new.bin");
        std::fs::write(&old, b"a").unwrap();
        std::fs::write(&new, b"b").unwrap();
        let count = AtomicUsize::new(0);
        let mut queue = VecDeque::new();
        retain_volume(&mut queue, old.clone(), 1, &count).unwrap();
        std::fs::write(&old, b"changed").unwrap();
        assert!(retain_volume(&mut queue, new.clone(), 1, &count).is_err());
        assert_eq!(queue.front().unwrap().path, old);
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert_eq!(std::fs::read(&old).unwrap(), b"changed");
        assert_eq!(std::fs::read(&new).unwrap(), b"b");
    }

    #[cfg(windows)]
    #[test]
    fn locked_volume_propagates_a_retention_failure_to_the_recorder() {
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let mut r = Recorder::start_with_policy(d.path().into(), 4, 0, false, None, Some(1)).unwrap();
        r.write(1, false, b"AAAAB");
        r.submit();
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while r.progress().is_none_or(|p| p.volume < 2) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let old = std::fs::read_dir(d.path()).unwrap().flatten().map(|p| p.path())
            .find(|p| p.extension().is_some_and(|s| s == "bin")).unwrap();
        let _hold = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().read(true).share_mode(1).open(&old).unwrap()
        };
        let error = stop(&mut r).unwrap_err();
        assert!(error.to_string().contains("滚动清理失败"), "{error}");
        assert_eq!(r.progress().unwrap().pruned, 0);
        assert_eq!(std::fs::read(old).unwrap(), b"AAAA");
    }

    #[test]
    fn rolling_retention_prunes_only_oldest_session_volumes_and_preserves_other_files() {
        let d = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let unrelated = d.path().join("keep-me.bin");
        std::fs::write(&unrelated, b"precious").unwrap();
        let mut r = Recorder::start_with_policy(
            d.path().into(),
            4,
            0,
            false,
            None,
            Some(2),
        )
        .unwrap();
        // 20 bytes / 4 B per volume = 5 volumes -> keep newest 2, prune oldest 3!
        r.write(1, false, b"AAAABBBBCCCCDDDDEEEE");
        assert_eq!(stop(&mut r).unwrap(), 20);
        assert_eq!(r.progress().unwrap().pruned, 3);
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"precious");
        let mut session_files: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p != &unrelated)
            .collect();
        session_files.sort();
        assert_eq!(session_files.len(), 2);
        assert_eq!(
            session_files
                .iter()
                .flat_map(|p| std::fs::read(p).unwrap())
                .collect::<Vec<_>>(),
            b"DDDDEEEE"
        );
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::{Recorder, exclusive, finish_volume, recover, require_space};
    use std::{
        fs,
        io::{BufWriter, Write},
        sync::Mutex,
        time::Duration,
    };
    fn dir() -> tempfile::TempDir {
        tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap()
    }
    #[test]
    fn snapshot_roundtrips_and_reads_old_header() {
        use super::{Document, Snapshot, trp::Trace};
        let d = dir();
        let mut doc = Document::default();
        doc.append_frame(b"\0\xff");
        let snapshot = Snapshot {
            doc: std::sync::Arc::new(doc),
            meta: vec![(1720000000123, false)],
            first_row: 0,
            ids: None,
            range: 0..2,
            codec: 0,
        };
        snapshot.save(d.path().into(), 3).unwrap();
        let path = fs::read_dir(d.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "time_ms,direction,length,hex\n1720000000123,RX,2,00 FF\n"
        );
        assert_eq!(
            Trace::load_csv(&path).unwrap().payload(0).as_ref(),
            b"\0\xff"
        );
        let legacy = d.path().join("old.csv");
        fs::write(&legacy, "time,direction,length,hex\n12:34:56.123,TX,1,AA\n").unwrap();
        assert_eq!(
            Trace::load_csv(&legacy).unwrap().payload(0).as_ref(),
            b"\xaa"
        );
    }
    #[test]
    fn low_space_includes_reserve() {
        assert!(require_space(16 << 20, 1).is_err());
        assert!(require_space((16 << 20) + 1, 1).is_ok());
    }
    #[test]
    fn interrupted_recording_recovery_preserves_source() {
        let d = dir();
        let mut r = Recorder::start(d.path().into(), 1024, 0, false).unwrap();
        r.write(20, false, b"abc");
        r.line_event(21, 2);
        r.write(22, false, b"def");
        r.submit();
        r.queue = None;
        assert!(
            r.done
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .is_err()
        );
        let src = r.progress().unwrap().path;
        assert_eq!(src.extension().unwrap(), "partial");
        recover(&src).unwrap();
        assert_eq!(fs::read(src).unwrap(), b"abcdef");
        for entry in fs::read_dir(d.path()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().unwrap() == "txt" {
                assert!(fs::read_to_string(path).unwrap().contains("stored_bytes=3"))
            } else {
                assert_eq!(fs::read(path).unwrap(), b"abcdef")
            }
        }
    }
    #[test]
    fn publish_collision_preserves_both() {
        let d = dir();
        let path = d.path().join("test.bin.partial");
        fs::write(path.with_extension(""), b"old").unwrap();
        let mut out = BufWriter::new(exclusive(&path, true).unwrap());
        out.write_all(b"new").unwrap();
        assert!(finish_volume(out, &Mutex::new((1, path.clone()))).is_err());
        assert_eq!(fs::read(path.with_extension("")).unwrap(), b"old");
        assert_eq!(fs::read(path).unwrap(), b"new");
    }
    #[test]
    fn csv_tail_is_not_published() {
        let d = dir();
        let path = d.path().join("a.csv.partial");
        let data = b"time_ms,direction,length,hex\n1000,RX,2,00 FF\n1001,RX,";
        fs::write(&path, data).unwrap();
        recover(&path).unwrap();
        let file = fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().unwrap() == "csv")
            .unwrap();
        assert_eq!(fs::read(file).unwrap(), &data[..data.len() - 8]);
        assert_eq!(fs::read(path).unwrap(), data);
    }
    #[test]
    fn csv_rollover_keeps_independent_headers() {
        let d = dir();
        let mut r = Recorder::start(d.path().into(), 56, 0, true).unwrap();
        r.write(1000, false, b"abc");
        r.write(1001, true, b"def");
        r.stop();
        r.done
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        assert_eq!(r.progress().unwrap().volume, 2);
        for p in fs::read_dir(d.path()).unwrap().flatten() {
            let doc = super::trp::Trace::load_csv(&p.path()).unwrap();
            assert_eq!(doc.rows.len(), 1);
        }
    }

    #[test]
    fn timed_rotation_finalizes_idle_volume_and_rolling_prunes_oldest() {
        let d = dir();
        let mut r = Recorder::start_with_policy(
            d.path().into(),
            1024 * 1024,
            0,
            false,
            Some(Duration::from_millis(60)),
            Some(2),
        )
        .unwrap();
        let count_bins = || {
            fs::read_dir(d.path())
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "bin"))
                .count()
        };
        let wait_for_bins = |target: usize| {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while std::time::Instant::now() < deadline {
                if count_bins() >= target {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        // Volume 1: write once, then let idle timer finalize it without more traffic.
        r.write(100, false, b"vol1");
        r.submit();
        wait_for_bins(1);
        assert_eq!(count_bins(), 1);

        // Volume 2
        r.write(200, false, b"vol2");
        r.submit();
        wait_for_bins(2);
        assert_eq!(count_bins(), 2);

        // Volume 3 -> triggers rolling retention (keep 2, prune vol1)
        r.write(300, false, b"vol3");
        r.submit();
        r.stop();
        r.done
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        let progress = r.progress().unwrap();
        assert_eq!(progress.volume, 3);
        assert_eq!(progress.pruned, 1);
        let mut kept: Vec<_> = fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .map(|e| fs::read(e.path()).unwrap())
            .collect();
        kept.sort();
        assert_eq!(kept, vec![b"vol2".to_vec(), b"vol3".to_vec()]);
    }
}

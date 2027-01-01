pub(super) mod csv_events;
pub(super) mod text;
pub(super) mod timeline;
use serial_core::Document;
use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    ops::Range,
    path::{Path, PathBuf},
};

pub const EXTENSIONS: [&str; 3] = ["txt", "csv", "bin"];

// Test the same operation as export under this process's permissions. ACLs alone
// do not indicate whether a folder accepts files created by this application.
pub fn suggest_export(path: PathBuf) -> (PathBuf, String) {
    let Some(parent) = path.parent() else {
        return (path, String::new());
    };
    let Err(error) = tempfile::NamedTempFile::new_in(parent) else {
        return (path, String::new());
    };
    let mut warning = format!(
        "原目录无法创建临时文件 · {} · {}",
        error
            .raw_os_error()
            .map(std::io::Error::from_raw_os_error)
            .unwrap_or(error),
        parent.display()
    );
    if let Ok(exe) = std::env::current_exe()
        && let Some(name) = path.file_name()
    {
        let dir = exe.with_file_name("logs");
        if dir != parent
            && std::fs::create_dir_all(&dir).is_ok()
            && tempfile::NamedTempFile::new_in(&dir).is_ok()
        {
            warning.push_str(" · 请在另存为窗口确认新位置");
            return (dir.join(name), warning);
        }
    }
    (path, warning)
}

pub struct WaveRow {
    pub name: String,
    pub unit: String,
    pub value: f64,
    pub hex: bool,
    pub segment: usize,
    pub reasons: u8,
}
pub struct Record {
    pub wave: Option<Box<WaveRow>>,
    pub time: String,
    pub millis: i64,
    pub ticks: u32,
    pub id: u16,
    pub event: Option<Box<super::xlog::Event>>,
    pub message: String,
    pub(super) payload: Range<usize>,
}

impl Record {
    pub fn is_extension(&self) -> bool {
        self.event.as_ref().is_some_and(|e| e.is_extension())
    }
}

pub struct Trace {
    pub text_encoding: Option<&'static str>,
    pub serial_csv: bool,
    pub(super) colors: std::collections::BTreeMap<usize, super::ansi::Runs>,
    pub csv_crc: u32,
    pub(super) csv_cuts: Vec<(u32, u8)>,
    pub csv_warning: String,
    pub(super) source_rows: Vec<usize>,
    pub rows: Vec<Record>,
    pub ids: Vec<u16>,
    pub capture: Option<super::xlog::Capture>,
    pub raw: Document,
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (part, rest) = self.0.split_at_checked(n).ok_or("记录截断或长度错误")?;
        self.0 = rest;
        Ok(part)
    }
    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn word(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn number(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn record(&mut self, raw: &mut Document) -> Result<Record, String> {
        // Only the envelope observed in the supplied capture is supported.
        if self.number()? != 7 || self.number()? != 7 || self.byte()? != 15 {
            return Err("未知记录头".into());
        }
        let mut fields = [0; 8];
        for field in &mut fields {
            *field = self.word()?;
        }
        let [y, m, weekday, d, h, min, s, ms] = fields;
        let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
        let days = match m {
            2 => 28 + u16::from(leap),
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => 0,
        };
        if y == 0
            || weekday > 6
            || d == 0
            || d > days
            || h >= 24
            || min >= 60
            || s >= 60
            || ms >= 1000
        {
            return Err("无效时间戳".into());
        }
        if self.take(3)? != [255, 254, 255] {
            return Err("未知文本编码".into());
        }
        let mut n = self.byte()? as usize;
        if n == 255 {
            n = self.word()? as usize;
        }
        let text = String::from_utf16(
            &self
                .take(n * 2)?
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        )
        .map_err(|_| "无效 UTF-16")?;
        let ticks = self.number()?;
        let (prefix, message) = text.split_once(',').ok_or("缺少 Ticks")?;
        if prefix.strip_prefix("Ticks=").and_then(|v| v.parse().ok()) != Some(ticks) {
            return Err("Ticks 不一致".into());
        }
        let id = u16::from(self.byte()?);
        let len = self.number()? as usize;
        let start = raw.byte_len();
        raw.append_frame(self.take(len)?);
        let years = i64::from(y) - 1;
        let days = 365 * years + years / 4 - years / 100
            + years / 400
            + [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334][m as usize - 1]
            + i64::from(m > 2 && leap)
            + i64::from(d)
            - 1;
        let millis = (((days * 24 + i64::from(h)) * 60 + i64::from(min)) * 60 + i64::from(s))
            * 1000
            + i64::from(ms);
        Ok(Record {
            wave: None,
            time: format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}:{s:02}.{ms:03}"),
            millis,
            ticks,
            id,
            event: None,
            message: message.into(),
            payload: start..raw.byte_len(),
        })
    }
}

// CSV previews have a byte limit and a binary fallback. Parse the full wire
// stream first so a reset outside the preview still affects the next row.
fn color_messages(
    rows: &mut [Record],
    raw: &Document,
    csv: bool,
) -> std::collections::BTreeMap<usize, super::ansi::Runs> {
    let mut index = super::ansi::Index::default();
    let mut pos = 0;
    let mut colors = std::collections::BTreeMap::new();
    for row in rows.iter() {
        if csv {
            let bytes = raw.slice(row.payload.clone());
            if index.needs_feed(row.id == 1, &bytes) {
                index.feed(pos, row.id == 1, &bytes);
            }
            pos += row.payload.len();
        } else {
            if index.needs_feed(false, row.message.as_bytes()) {
                index.feed(pos, false, row.message.as_bytes());
            }
            pos += row.message.len();
        }
    }
    if index.empty() {
        return colors;
    }
    pos = 0;
    for (i, row) in rows.iter_mut().enumerate() {
        let start = pos;
        let raw_preview;
        let bytes = if csv {
            pos += row.payload.len();
            raw_preview =
                raw.slice(row.payload.start..row.payload.end.min(row.payload.start + 4096));
            let Ok(text) = std::str::from_utf8(&raw_preview) else {
                continue;
            };
            if text.contains('\u{fffd}') || text.trim().is_empty() {
                continue;
            }
            text.trim_end_matches(['\r', '\n']).as_bytes()
        } else {
            pos += row.message.len();
            row.message.as_bytes()
        };
        let (text, map) = super::codec::compact(bytes, Some(&index), start);
        let runs = index.runs(csv && row.id == 1, start, bytes.len(), |n| map.shown(n));
        if !runs.is_empty() {
            colors.insert(i, runs);
        }
        if text.len() != bytes.len() {
            let Ok(text) = String::from_utf8(text.into_owned()) else {
                continue;
            };
            row.message = if csv {
                let mut preview = text.replace(|c: char| c.is_control(), " ");
                if row.payload.len() > 4096 {
                    preview.push('…');
                }
                preview
            } else {
                text
            };
        }
    }
    colors
}

impl Trace {
    pub fn row_number(&self, i: usize) -> usize {
        self.source_rows.get(i).copied().unwrap_or(i + 1)
    }
    pub(super) fn load_csv(path: &Path) -> Result<Self, String> {
        Self::csv_file(path, false, false)
    }

    pub(super) fn replay_csv(path: &Path) -> Result<Self, String> {
        Self::csv_file(path, false, true)
    }

    fn csv_file(path: &Path, allow_text: bool, replay: bool) -> Result<Self, String> {
        let mut text = Vec::new();
        const MAX: u64 = 64 * 1024 * 1024;
        File::open(path)
            .and_then(|f| f.take(MAX + 1).read_to_end(&mut text))
            .map_err(|e| e.to_string())?;
        if text.len() as u64 > MAX {
            return Err("CSV 超过 64 MiB，请按卷打开".into());
        }
        // Decode each line independently so invalid bytes cannot discard other rows.
        let mut lines = text.split_inclusive(|&b| b == b'\n');
        let header = lines
            .next()
            .and_then(|v| std::str::from_utf8(v).ok())
            .unwrap_or_default()
            .trim_start_matches('\u{feff}')
            .trim_end();
        let legacy=match header{
            super::archive::CSV_HEADER=>false,
            "time,direction,length,hex"=>true,
            _ if allow_text => return text::read_csv(&text),
            _ => return Err("需要 xSerial 串口 CSV，表头 time_ms,direction,length,hex 或 time,direction,length,hex".into()),
        };
        let events = if replay { csv_events::offsets(path, &text) } else { Default::default() };
        let mut csv_cuts = Vec::new();
        let mut offset = text.split_inclusive(|&b| b == b'\n').next().map_or(0, |s| s.len() as u64);
        let mut reasons = events.get(&0).copied().unwrap_or_default();
        let mut source_rows = Vec::new();
        let mut issues = Vec::new();
        let mut dropped = 0;
        let mut tail = false;
        let mut raw = Document::default();
        let mut rows = Vec::new();

        let mut day = 0;
        let mut prev = 0;
        let mut buf = Vec::new();
        for (i, bytes) in lines.enumerate() {
            reasons |= events.get(&offset).copied().unwrap_or_default();
            offset += bytes.len() as u64;
            if i >= 500_000 {
                return Err("CSV 超过 50 万条，请按卷打开".into());
            }
            let bad = |why: &str| format!("CSV 第 {} 行 · {why}", i + 2);
            let parse = (|| -> Result<Record, String> {
                let line = std::str::from_utf8(bytes)
                    .map_err(|_| bad("无效编码"))?
                    .trim_end_matches(['\r', '\n']);
                let mut parts = line.splitn(4, ',');
                let stamp = parts.next().unwrap_or_default();
                let id = match parts.next() {
                    Some("RX") => 0,
                    Some("TX") => 1,
                    _ => return Err(bad("方向应为 RX 或 TX")),
                };
                let len = parts
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(|| bad("字节数无效"))?;
                let hex = parts.next().ok_or_else(|| bad("缺少 HEX"))?;
                buf.clear();
                for b in hex.split_ascii_whitespace() {
                    if b.len() != 2 || !b.as_bytes().iter().all(u8::is_ascii_hexdigit) {
                        return Err(bad("无效的 HEX 字节"));
                    }
                    buf.push(u8::from_str_radix(b, 16).map_err(|_| bad("无效 HEX"))?);
                }
                if buf.len() != len {
                    return Err(bad("字节数与 HEX 不符"));
                }
                let (millis, time) = if legacy {
                    let invalid = || bad("需要 HH:mm:ss.SSS");
                    if stamp.len() != 12 || !stamp.is_ascii() {
                        return Err(invalid());
                    }
                    let part = |a, b| stamp[a..b].parse::<u64>().map_err(|_| invalid());
                    let ms =
                        ((part(0, 2)? * 60 + part(3, 5)?) * 60 + part(6, 8)?) * 1000 + part(9, 12)?;
                    if ms >= 86400000 || super::simulation::clock_text(ms) != stamp {
                        return Err(invalid());
                    }
                    if prev > ms + 43200000 {
                        day += 86400000
                    }
                    prev = ms;
                    ((day + ms) as i64, stamp.to_owned())
                } else {
                    let ms = stamp.parse::<u64>().map_err(|_| bad("无效毫秒时间戳"))?;
                    let dt =
                        time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1000000)
                            .map_err(|_| bad("时间越界"))?;
                    let clock = super::simulation::clock_text(ms);
                    let time = if ms < 86400000 {
                        clock
                    } else {
                        format!(
                            "{:04}-{:02}-{:02} {clock}",
                            dt.year(),
                            dt.month() as u8,
                            dt.day()
                        )
                    };
                    (ms as i64, time)
                };
                let start = raw.byte_len();
                raw.append_frame(&buf);
                let mut message = String::from_utf8_lossy(&buf[..len.min(4096)])
                    .trim_end_matches(['\r', '\n'])
                    .replace(|c: char| c.is_control(), " ");
                if message.trim().is_empty() || message.contains('\u{fffd}') {
                    message = super::ui::hexstr(&buf[..len.min(128)]);
                    if len > 128 {
                        message.push('…')
                    }
                } else if len > 4096 {
                    message.push('…')
                }

                Ok(Record {
                    wave: None,
                    time,
                    millis,
                    ticks: 0,
                    id,
                    message,
                    event: None,
                    payload: start..raw.byte_len(),
                })
            })();
            match parse {
                Ok(record) => {
                    rows.push(record);
                    if reasons != 0 {
                        csv_cuts.push(((rows.len() - 1) as u32, reasons));
                        reasons = 0;
                    }
                    source_rows.push(i + 2);
                }
                Err(error) => {
                    dropped += 1;
                    if !bytes.ends_with(b"\n") {
                        tail = true
                    }
                    if issues.len() < 3 {
                        issues.push(error)
                    }
                }
            }
        }
        let csv_warning = if dropped == 0 {
            String::new()
        } else {
            format!(
                "跳过 {dropped} 行{} · {}",
                if tail { "（含未完整尾行）" } else { "" },
                issues.join(" · ")
            )
        };
        if rows.is_empty() {
            return Err(format!("CSV 无有效记录 {csv_warning}"));
        }
        Ok(Self {
            text_encoding: None,
            serial_csv: true,
            colors: color_messages(&mut rows, &raw, true),
            csv_crc: crc32fast::hash(&text),
            csv_cuts,
            csv_warning,
            source_rows,
            rows,
            raw,
            capture: None,
            ids: vec![0, 1],
        })
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        const LIMIT: u64 = 64 * 1024 * 1024;
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("log") || e.eq_ignore_ascii_case("txt")) {
            return text::load(path, LIMIT);
        }
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("xlog"))
        {
            return super::xlog::open(path).map_err(|e| format!("{e:#}"));
        }
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
        {
            return Self::csv_file(path, true, true);
        }
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("trp"))
        {
            return Err("请选择 LOG、TXT、TRP、XLOG 或串口 CSV 日志".into());
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("日志超过 64 MiB".into());
        }
        let mut r = Reader(&bytes);
        if r.number()? != 1 || r.number()? != 2 || r.number()? != 20 {
            return Err("不支持的 TRP 文件头".into());
        }
        let count = r.number()? as usize;
        if count == 0 || count > 500_000 || count > r.0.len() / 38 {
            return Err("记录数无效或超出 50 万条限制".into());
        }
        let mut raw = Document::default();
        let mut rows = Vec::new();
        let mut ids = std::collections::BTreeSet::new();
        for i in 1..=count {
            let record = r.record(&mut raw).map_err(|e| format!("第 {i} 条 · {e}"))?;
            ids.insert(record.id);
            rows.push(record);
        }
        if !r.0.is_empty() {
            return Err("记录数与文件长度不符".into());
        }
        Ok(Self {
            text_encoding: None,
            serial_csv: false,
            colors: color_messages(&mut rows, &raw, false),
            csv_crc: 0,
            csv_cuts: Vec::new(),
            csv_warning: String::new(),
            source_rows: Vec::new(),
            capture: None,
            rows,
            raw,
            ids: ids.into_iter().collect(),
        })
    }
    pub fn payload(&self, i: usize) -> std::borrow::Cow<'_, [u8]> {
        self.raw.slice(self.rows[i].payload.clone())
    }
    pub fn export(
        &self,
        mut path: PathBuf,
        format: usize,
        indices: &[usize],
    ) -> Result<String, String> {
        let ext = EXTENSIONS[format];
        let appended = path.extension().is_none();
        if appended {
            path.set_extension(ext);
        }
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            return Err(format!("请使用 .{ext} 扩展名 · {}", path.display()));
        }
        let dir = path.parent().ok_or("目标目录无效")?;
        let error = |stage: &str, e: std::io::Error| {
            let hint = match e.kind() {
                std::io::ErrorKind::PermissionDenied => " · 请检查写入权限、只读属性或改选目录",
                std::io::ErrorKind::AlreadyExists => " · 请另选文件名",
                _ => "",
            };
            format!("{stage} · {e}{hint} · {}", path.display())
        };
        let planned = if self.capture.is_some() && format == 2 {
            self.raw.byte_len() as u64
        } else {
            indices
                .iter()
                .map(|&i| self.rows[i].payload.len() as u64)
                .sum::<u64>()
        };
        super::archive::preflight(dir, planned).map_err(|e| error("检查可用空间", e))?;
        let mut file =
            tempfile::NamedTempFile::new_in(dir).map_err(|e| error("创建临时文件", e))?;
        self.write_export(BufWriter::new(file.as_file_mut()), format, indices)
            .map_err(|e| error("写入数据", e))?;
        file.as_file()
            .sync_all()
            .map_err(|e| error("同步文件", e))?;
        // Windows only confirms replacement for the exact name shown in Save As.
        if appended {
            file.persist_noclobber(&path)
        } else {
            file.persist(&path)
        }
        .map_err(|e| error("保存目标文件", e.error))?;
        if self.capture.is_some() && format == 2 {
            return Ok(format!(
                "已导出全部 RX · {} B · {}",
                self.raw.byte_len(),
                path.display()
            ));
        }
        Ok(format!("已导出 {} 条 · {}", indices.len(), path.display()))
    }
    fn write_export(
        &self,
        mut out: impl Write,
        format: usize,
        indices: &[usize],
    ) -> std::io::Result<()> {
        if self.capture.is_some() {
            return super::xlog::export(self, out, format, indices);
        }
        if self.text_encoding.is_some() {
            return text::export(self, out, format, indices);
        }
        if format == 1 {
            writeln!(out, "\u{feff}Row,Timestamp,Ticks,ID,Message,HEX")?;
        }
        for &i in indices {
            let r = &self.rows[i];
            match format {
                0 => writeln!(
                    out,
                    "{}\t{}\t{}\t{:02X}\t{}",
                    i + 1,
                    r.time,
                    r.ticks,
                    r.id,
                    r.message
                )?,
                1 => {
                    let guard = if r.message.trim_start().starts_with(['=', '+', '-', '@']) {
                        "'"
                    } else {
                        ""
                    };
                    write!(
                        out,
                        "{},\"{}\",{},{:02X},\"{}{}\",\"",
                        i + 1,
                        r.time,
                        r.ticks,
                        r.id,
                        guard,
                        r.message.replace('"', "\"\"")
                    )?;
                    for (j, b) in self.payload(i).iter().enumerate() {
                        if j > 0 {
                            write!(out, " ")?;
                        }
                        write!(out, "{b:02X}")?;
                    }
                    writeln!(out, "\"")?;
                }
                _ => out.write_all(&self.payload(i))?,
            }
        }
        out.flush()
    }
}

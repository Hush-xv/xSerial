//! Passive analysis. Loading a saved workspace never creates a connection or a send task.
use super::*;
use serde::{Deserialize, Serialize};
use serial_core::{
    numeric::{
        Extractor, Mapping, Series,
        binary::{ClockMode, Decoder, Framing},
    },
    watch::Batch,
};
use std::{io::Read, path::Path, sync::mpsc};
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protocol {
    pub header: String,
    pub length: String,
    pub fields: String,
    pub check: usize,
    pub big: bool,
    pub start: String,
    #[serde(default)]
    pub framing: usize,
    #[serde(default)]
    pub clock_mode: usize,
    #[serde(default)]
    pub clock_spec: String,
}
impl Protocol {
    pub fn example(i: usize) -> Self {
        match i {
            4 => Self {
                header: "AA 55".into(),
                length: "2 u8 +5".into(),
                fields: "VBUS 3 u16le 0.001 0 V\nIBUS 5 i16le 0.001 -0.02 A".into(),
                check: 5, // CRC16/CCITT
                big: false,
                start: "0".into(),
                framing: 1, // COBS
                clock_mode: 1, // FixedRate
                clock_spec: "1000".into(),
            },
            5 => Self {
                header: "AA".into(),
                length: "12".into(),
                fields: "VBUS 5 u16le 0.001 V\nIBUS 7 i16le 0.001 A\nTEMP 9 i16le 0.1 °C".into(),
                check: 6, // CRC8/MAXIM
                big: false,
                start: "0".into(),
                framing: 2, // SLIP
                clock_mode: 2, // Counter
                clock_spec: "1 u32le 1".into(),
            },
            _ => {
                let (head, len, fields, check) = match i {
                    1 => ("01 03", "2 u8 +5", "寄存器0 3 u16be", 1),
                    2 => ("01 04", "2 u8 +5", "输入0 3 u16be", 1),
                    3 => ("AA", "6", "状态 1 u8\n数值 2 i16le 0.1\n标志 4 u8.0.1", 3),
                    _ => (
                        "AA 55",
                        "2 u8 +5",
                        "VBUS 3 u16le 0.001 V\nIBUS 5 i16le 0.001 A\nTEMP 7 i16le 0.1 °C",
                        1,
                    ),
                };
                Self {
                    header: head.into(),
                    length: len.into(),
                    fields: fields.into(),
                    check,
                    big: false,
                    start: "0".into(),
                    framing: 0,
                    clock_mode: 0,
                    clock_spec: String::new(),
                }
            }
        }
    }
    pub fn parse(&self) -> Result<(Decoder, Vec<Mapping>), String> {
        let skip = if self.check == 0 {
            0
        } else {
            self.start
                .trim()
                .parse()
                .map_err(|_| "校验起点应为字节偏移")?
        };
        let framing = Framing::from_index(self.framing)?;
        let clock = ClockMode::parse(self.clock_mode, &self.clock_spec)?;
        let (decoder, maps) = Decoder::parse(
            payload(&self.header, true, 3)?,
            &self.length,
            &self.fields,
            self.check,
            self.big,
            skip,
            checksum::checksum_buf,
        )?;
        let decoder = decoder.with_framing(framing).with_clock(clock)?;
        Ok((decoder, maps))
    }
}
pub type ChartChannel = (String, bool, Option<(f64, f64)>);

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    pub span: usize,
    pub capacity: usize,
    pub custom: usize,
    pub single: bool,
    pub channels: Vec<ChartChannel>,
}
impl Chart {
    pub fn capture(a: &watch::Session) -> Self {
        let t = &a.trend;
        Self {
            span: t.span,
            capacity: t.capacity,
            custom: t.custom_limit,
            single: t.single,
            channels: t
                .channels
                .iter()
                .filter(|c| a.binary_ids.contains(&c.map.id))
                .map(|c| {
                    (
                        c.map.name.clone(),
                        c.visible,
                        t.scales.get(&c.map.id).copied(),
                    )
                })
                .collect(),
        }
    }
    pub fn restore(&self, a: &mut watch::Session) {
        let t = &mut a.trend;
        if t.channels.len() == a.binary_ids.len() {
            t.span = self.span;
            t.capacity = self.capacity;
            t.custom_limit = self.custom;
            t.single = self.single;
            if let Some(w) = &mut a.worker {
                w.send(serial_app::watch::Action::Capacity(
                    trend::capacity_limit(self.capacity, self.custom),
                ));
            }
        }
        for c in &mut t.channels {
            if a.binary_ids.contains(&c.map.id)
                && let Some((_, show, range)) = self.channels.iter().find(|x| x.0 == c.map.name)
            {
                c.visible = *show;
                if let Some(r) = range {
                    t.scales.insert(c.map.id, *r);
                }
            }
        }
        if !t.channels.iter().any(|c| c.visible)
            && let Some(c) = t.channels.first_mut()
        {
            c.visible = true;
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    pub port: PortConfig,
    pub scripts: [String; 2],
    pub reply: bool,
    pub vars: String,
    pub params: [String; 4],
    pub chart: Chart,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileData {
    pub version: u32,
    pub protocol: Protocol,
    pub workspace: Option<Workspace>,
}
impl FileData {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("不支持此配置版本".into());
        }
        self.protocol.parse()?;
        if let Some(w) = &self.workspace {
            if !w.port.valid() || w.port.rts != 0 || w.port.dtr != 0 {
                return Err("串口参数无效或包含控制线状态".into());
            }
            let c = &w.chart;
            if c.span >= trend::SPANS.len()
                || c.capacity > 4
                || (c.capacity == 4 && !(1024..=1_000_000).contains(&c.custom))
                || c.channels.len() > 16
                || c.channels.iter().any(|(_, _, r)| {
                    r.is_some_and(|(a, b)| !a.is_finite() || !b.is_finite() || a >= b)
                })
            {
                return Err("曲线范围或容量无效".into());
            }
            for (i, s) in w.scripts.iter().enumerate() {
                if !s.trim().is_empty() {
                    automation::Plan::parse(
                        i == 1,
                        s,
                        &w.vars,
                        w.params.each_ref().map(String::as_str),
                        w.port.codec,
                    )
                    .map_err(|e| format!("{} · {e}", ["序列", "应答"][i]))?;
                }
            }
        }
        Ok(())
    }
    pub fn save(&self, path: &Path, replace: bool) -> Result<(), String> {
        use std::io::Write;
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        if bytes.len() > 128 * 1024 {
            return Err("配置超过 128 KiB".into());
        }
        let dir = path.parent().ok_or("无效目录")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        if replace {
            return atomic_save(path, &bytes).map_err(|e| e.to_string());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        tmp.write_all(&bytes)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        tmp.persist_noclobber(path)
            .map_err(|e| format!("未覆盖已有文件 · {}", e.error))?;
        Ok(())
    }
    pub fn read(path: &Path) -> Result<Self, String> {
        let mut data = vec![];
        std::fs::File::open(path)
            .and_then(|f| f.take(128 * 1024 + 1).read_to_end(&mut data))
            .map_err(|e| e.to_string())?;
        if data.len() > 128 * 1024 {
            return Err("配置超过 128 KiB".into());
        }
        let value: Self =
            serde_json::from_slice(&data).map_err(|e| format!("无效 JSON · 第 {} 行", e.line()))?;
        value.validate()?;
        Ok(value)
    }
}

pub struct Replay {
    pub channels: Vec<(Mapping, Series)>,
    pub summary: String,
    pub indexed: bool,
}
impl Replay {
    pub fn run(p: &Protocol, path: &Path) -> Result<Self, String> {
        let (decoder, fields) = p.parse()?;
        let indexed = match path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "bin" => true,
            "csv" => false,
            _ => return Err("请选择原始 BIN 或 xSerial CSV".into()),
        };
        let mut x = Extractor::binary(decoder, fields);
        // Keep offline plots bounded independently of the file size. Leave
        // room in the shared sample pool for the real-time channels.
        let limit = (131072 / x.channels.len()).min(65536);
        for (_, s) in &mut x.channels {
            s.limit = limit;
        }
        let t = Instant::now();
        let mut total = 0;
        let mut feed = |bytes: &[u8], ms: u64, elapsed: u64, reasons: u8| -> Result<(), String> {
            if reasons != 0 {
                x.boundary(reasons);
            }
            let at = t
                .checked_add(Duration::from_millis(elapsed))
                .ok_or("时间越界")?;
            x.feed(
                Batch {
                    at,
                    ms,
                    start: total,
                    tx: false,
                    frame: true,
                },
                bytes,
                total,
            );
            total += bytes.len() as u64;
            Ok(())
        };
        if indexed {
            let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
            if f.metadata().map_err(|e| e.to_string())?.len() > 64 * 1024 * 1024 {
                return Err("BIN 超过 64 MiB，请分卷解析".into());
            }
            let mut buf = [0u8; 8192];
            let mut n = 0;
            loop {
                let count = f.read(&mut buf).map_err(|e| e.to_string())?;
                if count == 0 {
                    break;
                }
                if n + count > 64 * 1024 * 1024 {
                    return Err("BIN 超过 64 MiB，请分卷解析".into());
                }
                feed(&buf[..count], n as u64, n as u64, 0)?;
                n += count;
            }
        } else {
            let trace = trp::Trace::replay_csv(path)?;
            if !trace.csv_warning.is_empty() {
                return Err(trace.csv_warning);
            }
            let mut first = None;
            let mut prev = 0;
            let mut cuts = trace.csv_cuts.iter().peekable();
            for (i, r) in trace.rows.iter().enumerate().filter(|(_, r)| r.id == 0) {
                let mut reasons = 0;
                while let Some(&(_, flags)) = cuts.next_if(|(row, _)| *row as usize <= i) {
                    reasons |= flags;
                }
                let ms = u64::try_from(r.millis).map_err(|_| "无效时间")?;
                if ms < prev {
                    return Err("RX 时间倒退，请检查源文件".into());
                }
                prev = ms;
                feed(&trace.payload(i), ms, ms - *first.get_or_insert(ms), reasons)?;
            }
        }
        if total == 0 {
            return Err("文件没有 RX 数据".into());
        }
        let stats = x.binary.unwrap().stats;
        if indexed {
            // A raw BIN has no timestamps. Preserve relative byte distance even for glued frames.
            for (_, s) in &mut x.channels {
                s.index_by_record(t)?;
            }
        }
        let summary = format!(
            "{total} B · 有效 {} · 校验错 {} · 长度错 {} · 噪声 {} B · 尾部 {} B",
            stats.good, stats.bad_sum, stats.bad_len, stats.noise, stats.buffered
        );
        Ok(Self {
            channels: x.channels,
            summary,
            indexed,
        })
    }
}

pub fn workspace_path(name: &str) -> Result<std::path::PathBuf, String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > 40
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || "_- ".contains(c))
    {
        return Err("名称限 1–40 个字母、数字、汉字、空格、_ 或 -".into());
    }
    Ok(commands::library_path()?
        .with_file_name("workspaces")
        .join(format!("ws-{name}.json")))
}

pub struct Partner {
    pub pending: bool,
    pub row: Option<usize>,
    pub description: String,
}
fn good_crc(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && checksum::checksum(&bytes[..bytes.len() - 2], 1, false) == bytes[bytes.len() - 2..]
}
fn modbus(a: &[u8], b: &[u8]) -> bool {
    if a.len() != 8
        || !matches!(a[1], 3 | 4)
        || !good_crc(a)
        || !good_crc(b)
        || a[0] == 0
        || a[0] > 247
        || a[0] != b[0]
    {
        return false;
    }
    let n = u16::from_be_bytes([a[4], a[5]]) as usize;
    (1..=125).contains(&n)
        && ((b.len() == 5 && b[1] == a[1] | 0x80)
            || (b[1] == a[1] && b[2] as usize == n * 2 && b.len() == 5 + n * 2))
}
pub fn partner(
    doc: &Document,
    idx: usize,
    stamp: impl Fn(usize) -> (u64, bool),
    boundary: impl Fn(usize) -> bool,
    timeout: u64,
    matcher: Option<&regex::bytes::Regex>,
) -> Partner {
    let (time, tx) = stamp(idx);
    let mut pending = false;
    let mut msg = "未找到相邻请求".to_string();
    if tx {
        msg = "尚无应答 · 仅检查已记录数据".into()
    }
    let data = |i| doc.slice(doc.start(i)..doc.start(i + 1));
    for step in 1..=1024 {
        let Some(j) = (if tx {
            idx.checked_add(step)
        } else {
            idx.checked_sub(step)
        }) else {
            break;
        };
        if j >= doc.lines() {
            pending = tx;
            break;
        }
        if boundary(if tx { j } else { j + 1 }) {
            msg = "跨连接或线路边界，未配对".into();
            break;
        }
        if doc.start(j).abs_diff(doc.start(idx)) > 65536
            || doc.start(j + 1) - doc.start(j) > 65536
            || doc.start(idx + 1) - doc.start(idx) > 65536
        {
            msg = "超过 64 KiB 关联窗口".into();
            break;
        }
        let (other, dir) = stamp(j);
        let dt = if tx {
            other.checked_sub(time)
        } else {
            time.checked_sub(other)
        };
        let Some(ms) = dt else {
            msg = "时间倒退，无法配对".into();
            break;
        };
        if ms > timeout {
            msg = format!("超时 · 超出 {timeout} ms 响应窗口");
            break;
        }
        if tx && dir {
            msg = "下一条请求前未匹配".into();
            break;
        }
        if !tx && !dir {
            continue;
        }
        let (a, b) = if tx { (idx, j) } else { (j, idx) };
        let response = data(b);
        let request = data(a);
        let explicit = if matcher.is_none()
            && request.len() == 8
            && matches!(request[1], 3 | 4)
            && good_crc(&request)
        {
            if !modbus(&request, &response) {
                msg = "未匹配有效 RTU 响应".into();
                if tx { continue } else { break }
            }
            "RTU 地址、功能与 CRC 匹配"
        } else if let Some(pattern) = matcher {
            if !pattern.is_match(&response) {
                msg = "未匹配响应条件".into();
                if tx { continue } else { break }
            }
            "响应条件匹配"
        } else {
            "按时间推测"
        };
        return Partner {
            row: Some(j),
            pending: false,
            description: format!("{explicit} · {ms} ms · 第 {} 行", j + 1),
        };
    }
    Partner {
        row: None,
        pending,
        description: msg,
    }
}

enum Condition {
    Pattern(regex::bytes::Regex, Vec<u8>),
    Threshold(Box<Extractor>, usize, bool, f64),
    Idle(Duration, Option<(Instant, u64)>),
}
impl Condition {
    fn check(&mut self, at: Instant, origin: u64, tx: bool, bytes: &[u8]) -> Option<u64> {
        match self {
            Self::Idle(timeout, start) => {
                if let Some((sent, pos)) = *start
                    && at.saturating_duration_since(sent) >= *timeout
                {
                    return Some(pos);
                }
                *start = tx.then_some((at, origin));
                None
            }
            _ if tx => None,
            Self::Pattern(pattern, buf) => {
                let prev = buf.len();
                buf.extend_from_slice(bytes);
                let found = pattern
                    .find(buf)
                    .map(|m| origin + (m.end().saturating_sub(prev).max(1) - 1) as u64);
                if buf.len() > 8192 {
                    buf.drain(..buf.len() - 8192);
                }
                found
            }
            Self::Threshold(x, i, above, limit) => {
                // A field may precede the batch containing its CRC. Inspect samples
                // appended by this feed, independent of their wire offset.
                let old = &x.channels[*i].1;
                let count = old.evicted + old.points.len() as u64;
                x.feed(
                    Batch {
                        at,
                        ms: 0,
                        start: origin,
                        tx: false,
                        frame: true,
                    },
                    bytes,
                    origin,
                );
                let series = &x.channels[*i].1;
                let start = count.saturating_sub(series.evicted) as usize;
                series
                    .points
                    .range(start..series.points.len())
                    .find(|v| {
                        if *above {
                            v.value > *limit
                        } else {
                            v.value < *limit
                        }
                    })
                    .map(|v| v.document_end - 1)
            }
        }
    }
}
pub struct Trigger {
    queue: mpsc::SyncSender<(Instant, u64, bool, Vec<u8>)>,
    result: mpsc::Receiver<Result<u64, String>>,
    pub pause: bool,
    pub save: bool,
    overflow: bool,
    idle: bool,
}
impl Trigger {
    pub fn start(
        mode: usize,
        input: &str,
        codec: u8,
        p: &Protocol,
        pause: bool,
        save: bool,
    ) -> Result<Self, String> {
        let mut condition = match mode {
            0 => Condition::Pattern(automation::pattern(input, codec)?, vec![]),
            1 => {
                let tokens = input.split_whitespace().collect::<Vec<_>>();
                let [name, op, value] = tokens.as_slice() else {
                    return Err("示例 VBUS > 5.2".into());
                };
                let (d, f) = p.parse()?;
                let i = f
                    .iter()
                    .position(|v| v.name == *name)
                    .ok_or("协议中没有这个字段")?;
                let limit = value
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or("请填写有限数值")?;
                let mut x = Extractor::binary(d, f);
                for (_, s) in &mut x.channels {
                    s.limit = 8192;
                }
                Condition::Threshold(
                    Box::new(x),
                    i,
                    match *op {
                        ">" => true,
                        "<" => false,
                        _ => return Err("支持 > 或 <".into()),
                    },
                    limit,
                )
            }
            _ => Condition::Idle(
                Duration::from_millis(
                    input
                        .trim()
                        .parse()
                        .ok()
                        .filter(|v| (10..=600000).contains(v))
                        .ok_or("超时范围 10–600000 ms")?,
                ),
                None,
            ),
        };
        let idle = matches!(condition, Condition::Idle(..));
        let (queue, rx) = mpsc::sync_channel::<(Instant, u64, bool, Vec<u8>)>(128);
        let (out, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("xSerial-trigger".into())
            .spawn(move || {
                loop {
                    let item = if let Condition::Idle(limit, Some((start, pos))) = condition {
                        match rx.recv_timeout(limit.saturating_sub(start.elapsed())) {
                            Ok(v) => v,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(_) => {
                                let _ = out.send(Ok(pos));
                                break;
                            }
                        }
                    } else {
                        let Ok(v) = rx.recv() else { break };
                        v
                    };
                    let (at, pos, tx, bytes) = item;
                    if let Some(offset) = condition.check(at, pos, tx, &bytes) {
                        let _ = out.send(Ok(offset));
                        break;
                    }
                    if let Condition::Threshold(x, ..) = &condition
                        && x.channels.iter().any(|(_, s)| s.missed > 0)
                    {
                        let _ = out.send(Err("分析内存不足 · 触发已停止".into()));
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            queue,
            result,
            pause,
            save,
            overflow: false,
            idle,
        })
    }
    pub fn record(&mut self, origin: u64, tx: bool, bytes: &[u8]) {
        if self.overflow || (tx && !self.idle) {
            return;
        }
        let at = Instant::now();
        if self.idle {
            if let Err(e) = self.queue.try_send((at, origin, tx, Vec::new())) {
                self.overflow = matches!(e, mpsc::TrySendError::Full(_));
            }
            return;
        }
        for (i, b) in bytes.chunks(8192).enumerate() {
            if let Err(e) = self
                .queue
                .try_send((at, origin + (8192 * i) as u64, tx, b.to_vec()))
            {
                self.overflow = matches!(e, mpsc::TrySendError::Full(_));
                break;
            }
        }
    }
    pub fn poll(&self) -> Option<Result<u64, String>> {
        match self.result.try_recv() {
            Ok(v) => Some(v),
            _ if self.overflow => Some(Err("分析积压 · 触发已停止".into())),
            Err(mpsc::TryRecvError::Empty) => None,
            _ => Some(Err("触发线程已停止".into())),
        }
    }
}

#[cfg(test)]
mod compat_tests {
    use super::FileData;

    #[test]
    fn legacy_protocol_json_without_framing_or_clock_deserializes() {
        let legacy_json = r#"{
            "version": 1,
            "protocol": {
                "header": "AA 55",
                "length": "2 u8 +5",
                "fields": "VBUS 3 u16le 0.001 V",
                "check": 1,
                "big": false,
                "start": "0"
            },
            "workspace": null
        }"#;
        let legacy: FileData = serde_json::from_str(legacy_json).unwrap();
        legacy.validate().unwrap();
        assert_eq!(legacy.protocol.framing, 0);
        assert_eq!(legacy.protocol.clock_mode, 0);
        assert!(legacy.protocol.clock_spec.is_empty());
    }
}

#[cfg(test)]
mod tests;

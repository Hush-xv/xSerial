//! Incremental RX decoding. Offsets refer to wire bytes, never to projected text.
use super::{Batch, Hit, INVALID, Mapping, RX_ERROR, Sample, Series};
use crate::WIDE;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    #[default]
    Raw,
    Cobs,
    Slip,
}

impl Framing {
    pub const NAMES: [&'static str; 3] = ["原始流", "COBS", "SLIP"];
    pub fn from_index(index: usize) -> Result<Self, String> {
        match index {
            0 => Ok(Self::Raw),
            1 => Ok(Self::Cobs),
            2 => Ok(Self::Slip),
            _ => Err("脱帧方式无效".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ClockMode {
    #[default]
    Host,
    /// Fixed device sampling frequency in Hz (monotonic sample index / hz).
    FixedRate { hz: f64 },
    /// Monotonic 16-bit or 32-bit unsigned device counter embedded in each binary frame.
    Counter {
        offset: usize,
        size: usize,
        big: bool,
        tick_us: f64,
    },
}

impl ClockMode {
    pub const NAMES: [&'static str; 3] = ["主机时间", "固定采样率", "帧内计数器"];

    pub fn parse(mode: usize, spec: &str) -> Result<Self, String> {
        match mode {
            0 => Ok(Self::Host),
            1 => {
                let hz = spec
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1_000_000.0)
                    .ok_or("固定采样率应为 0 < Hz ≤ 1000000")?;
                Ok(Self::FixedRate { hz })
            }
            2 => {
                let tokens: Vec<_> = spec.split_whitespace().collect();
                if !(2..=3).contains(&tokens.len()) {
                    return Err("计数器格式：偏移 类型 [微秒/计数]，如 9 u32le 1".into());
                }
                let f = Number::parse(tokens[0], tokens[1])?;
                if f.kind != b'u' || !matches!(f.size, 2 | 4) || f.shift != 0 || f.bits != f.size as u32 * 8 {
                    return Err("计数器须为完整 u16le/u16be/u32le/u32be".into());
                }
                let tick_us = tokens
                    .get(2)
                    .unwrap_or(&"1")
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.0 && *v <= 1_000_000.0)
                    .ok_or("每计数微秒须为正有限数")?;
                Ok(Self::Counter {
                    offset: f.offset,
                    size: f.size,
                    big: f.big,
                    tick_us,
                })
            }
            _ => Err("时间轴模式无效".into()),
        }
    }
}

#[derive(Default)]
struct ClockTracker {
    anchor: Option<(Instant, u64)>,
    sample_index: u64,
    last_raw: Option<u32>,
    accum_ticks: u64,
    last_time: Option<Instant>,
    last_ms: u64,
}

impl ClockTracker {
    fn reset(&mut self) {
        self.anchor = None;
        self.sample_index = 0;
        self.last_raw = None;
        self.accum_ticks = 0;
        // Intentionally preserve `last_time` / `last_ms` so post-reset timestamps
        // remain monotonic for History::partition_point invariants.
    }

    fn clamp_monotonic(&mut self, time: Instant, ms: u64) -> (Instant, u64) {
        let clamped_time = self.last_time.map_or(time, |prev| time.max(prev));
        let clamped_ms = ms.max(self.last_ms);
        self.last_time = Some(clamped_time);
        self.last_ms = clamped_ms;
        (clamped_time, clamped_ms)
    }

    /// Resolve sample timestamp `(time, ms, device_us, reset_gap)`.
    fn resolve(&mut self, mode: ClockMode, b: Batch, frame: &[u8]) -> (Instant, u64, Option<u64>, bool) {
        match mode {
            ClockMode::Host => {
                let (time, ms) = self.clamp_monotonic(b.at, b.ms);
                (time, ms, None, false)
            }
            ClockMode::FixedRate { hz } => {
                let start_at = self.last_time.map_or(b.at, |prev| b.at.max(prev));
                let start_ms = b.ms.max(self.last_ms);
                let (anchor_at, anchor_ms) = *self.anchor.get_or_insert((start_at, start_ms));
                let elapsed_us = ((self.sample_index as f64) * 1_000_000.0 / hz).round().max(0.0) as u64;
                self.sample_index = self.sample_index.saturating_add(1);
                let raw_time = anchor_at
                    .checked_add(Duration::from_micros(elapsed_us))
                    .unwrap_or(start_at);
                let raw_ms = anchor_ms.saturating_add(elapsed_us / 1000);
                let (time, ms) = self.clamp_monotonic(raw_time, raw_ms);
                (time, ms, Some(elapsed_us), false)
            }
            ClockMode::Counter {
                offset,
                size,
                big,
                tick_us,
            } => {
                if offset + size > frame.len() {
                    let (time, ms) = self.clamp_monotonic(b.at, b.ms);
                    return (time, ms, None, false);
                }
                let raw = match (size, big) {
                    (2, false) => u16::from_le_bytes([frame[offset], frame[offset + 1]]) as u32,
                    (2, true) => u16::from_be_bytes([frame[offset], frame[offset + 1]]) as u32,
                    (4, false) => u32::from_le_bytes([
                        frame[offset],
                        frame[offset + 1],
                        frame[offset + 2],
                        frame[offset + 3],
                    ]),
                    (4, true) => u32::from_be_bytes([
                        frame[offset],
                        frame[offset + 1],
                        frame[offset + 2],
                        frame[offset + 3],
                    ]),
                    _ => {
                        let (time, ms) = self.clamp_monotonic(b.at, b.ms);
                        return (time, ms, None, false);
                    }
                };
                let mut reset_gap = false;
                let base_at = self.last_time.map_or(b.at, |prev| b.at.max(prev));
                let base_ms = b.ms.max(self.last_ms);
                if let Some(prev) = self.last_raw {
                    let (delta, half) = if size == 2 {
                        (raw.wrapping_sub(prev) & 0xFFFF, 0x8000u32)
                    } else {
                        (raw.wrapping_sub(prev), 0x8000_0000u32)
                    };
                    // Several frames can share a coarse device tick.
                    if delta >= half {
                        // Backward jump or MCU reset: start a fresh monotonic segment
                        // anchored at `>= last_time` so History stays sorted.
                        self.anchor = Some((base_at, base_ms));
                        self.accum_ticks = 0;
                        reset_gap = true;
                    } else {
                        self.accum_ticks = self.accum_ticks.saturating_add(delta as u64);
                    }
                } else {
                    self.anchor = Some((base_at, base_ms));
                    self.accum_ticks = 0;
                }
                self.last_raw = Some(raw);
                let (anchor_at, anchor_ms) = self.anchor.unwrap_or((base_at, base_ms));
                let elapsed_us = ((self.accum_ticks as f64) * tick_us).round().max(0.0) as u64;
                let raw_time = anchor_at
                    .checked_add(Duration::from_micros(elapsed_us))
                    .unwrap_or(base_at);
                let raw_ms = anchor_ms.saturating_add(elapsed_us / 1000);
                let (time, ms) = self.clamp_monotonic(raw_time, raw_ms);
                (time, ms, Some(elapsed_us), reset_gap)
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Number {
    offset: usize,
    size: usize,
    big: bool,
    kind: u8,
    shift: u32,
    bits: u32,
}
fn unsigned(s: &str) -> Result<usize, String> {
    s.parse::<usize>()
        .ok()
        .filter(|n| *n <= WIDE)
        .ok_or_else(|| "偏移或长度应为 0–8192".into())
}
impl Number {
    fn parse(offset: &str, format: &str) -> Result<Self, String> {
        let offset = unsigned(offset)?;
        let mut parts = format.split('.');
        let ty = parts.next().unwrap_or_default();
        let big = ty.ends_with("be");
        let core = ty
            .strip_suffix("le")
            .or_else(|| ty.strip_suffix("be"))
            .unwrap_or(ty);
        let kind = core.as_bytes().first().copied().unwrap_or(0);
        let size = match core {
            "u8" | "i8" => 1,
            "u16" | "i16" => 2,
            "u32" | "i32" | "f32" => 4,
            "u64" | "i64" | "f64" => 8,
            _ => return Err("类型示例 u8、i16le、u32be、f32le、u8.2.3".into()),
        };
        if offset + size > WIDE {
            return Err("字段末尾超过 8192 B".into());
        }
        let width = size as u32 * 8;
        let (shift, bits) = match (parts.next(), parts.next(), parts.next()) {
            (None, None, None) => (0, width),
            (Some(s), Some(n), None) if kind != b'f' => (unsigned(s)? as u32, unsigned(n)? as u32),
            _ => return Err("位域应为 整数类型.起始位.位数".into()),
        };
        if bits == 0 || shift + bits > width {
            return Err("位域越界".into());
        }
        Ok(Self {
            offset,
            size,
            big,
            kind,
            shift,
            bits,
        })
    }
    fn end(self) -> usize {
        self.offset + self.size
    }
    fn read(self, frame: &[u8]) -> f64 {
        let mut buf = [0u8; 8];
        buf[..self.size].copy_from_slice(&frame[self.offset..self.end()]);
        if self.big {
            buf[..self.size].reverse()
        }
        let raw = u64::from_le_bytes(buf);
        let pad = 64 - self.bits;
        let v = (raw >> self.shift) << pad;
        match self.kind {
            b'f' if self.size == 4 => f32::from_bits(raw as u32) as f64,
            b'f' => f64::from_bits(raw),
            b'i' => ((v as i64) >> pad) as f64,
            _ => (v >> pad) as f64,
        }
    }
}
enum Length {
    Fixed(usize),
    Variable(Number, i32),
}
pub type Checksum = fn(&[u8], usize, bool) -> ([u8; 4], usize);
/// A single wire frame, independent of the live stream's carry buffer.
pub struct Inspection {
    pub len: usize,
    pub trailer: usize,
    pub expected: Vec<u8>,
    pub valid: bool,
    pub values: Vec<(std::ops::Range<usize>, f64)>,
}
pub struct Decoder {
    head: Vec<u8>,
    length: Length,
    min: usize,
    check: usize,
    big: bool,
    skip: usize,
    trailer: usize,
    checksum: Checksum,
    framing: Framing,
    clock: ClockMode,
    clock_state: ClockTracker,
    fields: Vec<Number>,
    tail: Vec<u8>,
    positions: Vec<u64>,
    decoded: Vec<u8>,
    slip_esc: bool,
    skipping_oversize: bool,
    pub stats: Stats,
}
#[derive(Clone, Default)]
pub struct Stats {
    pub good: u64,
    pub bad_sum: u64,
    pub bad_len: u64,
    pub noise: u64,
    pub buffered: usize,
    pub last: Vec<u8>,
    pub last_len: usize,
    pub valid: bool,
}
impl Decoder {
    pub fn parse(
        head: Vec<u8>,
        length: &str,
        fields: &str,
        check: usize,
        big: bool,
        skip: usize,
        checksum: Checksum,
    ) -> Result<(Self, Vec<Mapping>), String> {
        if !(1..=32).contains(&head.len()) {
            return Err("帧头需要 1–32 字节".into());
        }
        let trailer = match check {
            0 => 0,
            1 | 5 => 2,
            2 => 4,
            3 | 4 | 6 => 1,
            _ => return Err("校验方式无效".into()),
        };
        if skip >= WIDE || check == 0 && skip != 0 {
            return Err("请核对校验起点".into());
        }
        let mut min = head.len().max(skip + 1);
        let length = match length.split_whitespace().collect::<Vec<_>>().as_slice() {
            [fixed] => Length::Fixed(unsigned(fixed)?),
            [at, ty, add] => {
                let f = Number::parse(at, ty)?;
                if f.kind != b'u' || f.size > 4 || f.offset < head.len() {
                    return Err("长度字段应在帧头后，使用 u8、u16 或 u32".into());
                }
                min = min.max(f.end());
                let add = add
                    .parse::<i32>()
                    .ok()
                    .filter(|n| n.unsigned_abs() <= WIDE as u32)
                    .ok_or("长度修正值超出 ±8192")?;
                Length::Variable(f, add)
            }
            _ => return Err("填写总帧长，或 偏移 类型 修正值".into()),
        };
        let mut maps: Vec<Mapping> = vec![];
        let mut spec = vec![];
        for (line, text) in fields.lines().enumerate() {
            if text.trim().is_empty() {
                continue;
            }
            let tokens = text.split_whitespace().collect::<Vec<_>>();
            if !(3..=6).contains(&tokens.len()) {
                return Err(format!(
                    "第 {} 行需 名称 偏移 类型 [倍率] [零偏] [单位]",
                    line + 1
                ));
            }
            let name = tokens[0];
            if maps.len() >= 16 || name.chars().count() > 24 || maps.iter().any(|m| m.name == name)
            {
                return Err("最多 16 个字段，名称不得重复或超过 24 字".into());
            }
            let field = Number::parse(tokens[1], tokens[2]).map_err(|e| format!("{name} · {e}"))?;
            let scale = tokens
                .get(3)
                .unwrap_or(&"1")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v != 0.)
                .ok_or("倍率应为非零有限数")?;
            let (offset, unit) = match tokens.len() {
                3 | 4 => (0.0, ""),
                5 => {
                    if let Ok(v) = tokens[4].parse::<f64>()
                        && v.is_finite()
                    {
                        (v, "")
                    } else {
                        (0.0, tokens[4])
                    }
                }
                6 => {
                    let off = tokens[4]
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or("零偏应为有限数值")?;
                    (off, tokens[5])
                }
                _ => unreachable!(),
            };
            if unit.chars().count() > 12 {
                return Err("单位最多 12 字".into());
            }
            min = min.max(field.end());
            maps.push(Mapping {
                id: 0,
                name: name.into(),
                unit: unit.into(),
                scale,
                offset,
                group: format!("{} {}", tokens[1], tokens[2]),
            });
            spec.push(field)
        }
        min += trailer;
        if maps.is_empty() || min > WIDE || matches!(length,Length::Fixed(v) if v<min) {
            return Err("需至少一个字段，帧长须容纳字段和校验".into());
        }
        Ok((
            Self {
                head,
                length,
                min,
                check,
                big,
                skip,
                trailer,
                checksum,
                framing: Framing::Raw,
                clock: ClockMode::Host,
                clock_state: ClockTracker::default(),
                fields: spec,
                tail: vec![],
                positions: vec![],
                decoded: vec![],
                slip_esc: false,
                skipping_oversize: false,
                stats: Stats::default(),
            },
            maps,
        ))
    }
    pub fn with_framing(mut self, framing: Framing) -> Self {
        self.framing = framing;
        self
    }
    pub fn with_clock(mut self, clock: ClockMode) -> Result<Self, String> {
        if let ClockMode::Counter { offset, size, .. } = clock {
            let end = offset + size;
            if end + self.trailer > WIDE
                || matches!(self.length, Length::Fixed(v) if end + self.trailer > v)
            {
                return Err("计数器字段超出帧长范围".into());
            }
            self.min = self.min.max(end + self.trailer);
        }
        self.clock = clock;
        Ok(self)
    }
    pub fn clock_mode(&self) -> ClockMode {
        self.clock
    }
    pub fn framing(&self) -> Framing {
        self.framing
    }
    fn frame_len(&self, buf: &[u8]) -> Option<i64> {
        match self.length {
            Length::Fixed(n) => Some(n as i64),
            Length::Variable(f, add) => {
                (buf.len() >= f.end()).then(|| f.read(buf) as i64 + add as i64)
            }
        }
    }
    pub fn inspect(&self, bytes: &[u8]) -> Result<Inspection, String> {
        let mut owned = Vec::new();
        let frame_src = match self.framing {
            Framing::Raw => bytes,
            Framing::Cobs => {
                let slice = bytes.strip_suffix(&[0]).unwrap_or(bytes);
                if !decode_cobs(slice, &mut owned) {
                    return Err("COBS 脱帧失败".into());
                }
                owned.as_slice()
            }
            Framing::Slip => {
                let slice = bytes
                    .strip_prefix(&[0xC0])
                    .unwrap_or(bytes);
                let slice = slice.strip_suffix(&[0xC0]).unwrap_or(slice);
                if !decode_slip(slice, &mut owned) {
                    return Err("SLIP 脱帧失败".into());
                }
                owned.as_slice()
            }
        };
        if !frame_src.starts_with(&self.head) {
            return Err("帧头不匹配".into());
        }
        let n = self.frame_len(frame_src).ok_or("长度字段不完整")?;
        if !(self.min as i64..=WIDE as i64).contains(&n) {
            return Err(format!("无效帧长 {n}"));
        }
        let len = n as usize;
        let frame = frame_src
            .get(..len)
            .ok_or_else(|| format!("帧不完整 · 需要 {len} B"))?;
        let trailer = len - self.trailer;
        let expected = if self.trailer > 0 {
            let (buf, sz) = (self.checksum)(&frame[self.skip..trailer], self.check, self.big);
            buf[..sz].to_vec()
        } else {
            vec![]
        };
        Ok(Inspection {
            len,
            trailer,
            valid: expected == frame[trailer..],
            expected,
            values: self
                .fields
                .iter()
                .map(|f| (f.offset..f.end(), f.read(frame)))
                .collect(),
        })
    }
    pub(super) fn clear(&mut self) {
        self.tail.clear();
        self.positions.clear();
        self.decoded.clear();
        self.slip_esc = false;
        self.skipping_oversize = false;
        self.clock_state.reset();
        self.stats.buffered = 0;
    }
    pub(super) fn remove(&mut self, i: usize) {
        self.fields.remove(i);
    }
    fn emit_decoded_frame(
        &mut self,
        meta: FrameMeta,
        frame: &[u8],
        channels: &mut [(Mapping, Series)],
    ) -> bool {
        if !frame.starts_with(&self.head) {
            self.stats.noise += frame.len() as u64;
            return false;
        }
        let Some(n) = self.frame_len(frame) else {
            self.stats.bad_len += 1;
            return false;
        };
        if !(self.min as i64..=WIDE as i64).contains(&n) || frame.len() != n as usize {
            self.stats.bad_len += 1;
            return false;
        }
        let len = n as usize;
        let end = len - self.trailer;
        self.stats.last.clear();
        self.stats.last.extend_from_slice(&frame[..len.min(64)]);
        self.stats.last_len = len;
        if self.trailer > 0 {
            let (sum_buf, sz) = (self.checksum)(&frame[self.skip..end], self.check, self.big);
            if sum_buf[..sz] != frame[end..len] {
                self.stats.bad_sum += 1;
                self.stats.valid = false;
                return false;
            }
        }
        self.stats.good += 1;
        self.stats.valid = true;
        let (time, ms, device_us, reset_gap) = self.clock_state.resolve(self.clock, meta.b, frame);
        for (field, (map, s)) in self.fields.iter().zip(channels.iter_mut()) {
            let value = field.read(frame) * map.scale + map.offset;
            if meta.gap {
                s.pending |= INVALID;
            }
            if reset_gap {
                s.pending |= RX_ERROR;
            }
            if !value.is_finite() {
                s.invalid += 1;
                s.pending |= INVALID;
                continue;
            }
            s.push(Sample {
                document_end: meta.doc_end,
                split_source: true,
                record: meta.record,
                len: meta.doc_end.saturating_sub(meta.record) as usize,
                value,
                device_us,
                gap: false,
                reasons: 0,
                segment: meta.segment,
                hit: Hit {
                    time,
                    ms,
                    end: meta.wire_end,
                    tx: false,
                    delta: None,
                    same: false,
                },
            });
        }
        true
    }
    fn feed_delimited(
        &mut self,
        b: Batch,
        bytes: &[u8],
        origin: u64,
        segment: usize,
        channels: &mut [(Mapping, Series)],
    ) {
        let delim = if self.framing == Framing::Cobs { 0x00 } else { 0xC0 };
        let max_tail = if self.framing == Framing::Slip {
            WIDE * 2
        } else {
            WIDE + 64
        };
        let mut gap = false;
        let mut decoded = std::mem::take(&mut self.decoded);
        for (idx, &byte) in bytes.iter().enumerate() {
            let doc_pos = origin + idx as u64;
            let wire_pos = b.start + idx as u64 + 1;
            if self.skipping_oversize {
                self.skipping_oversize = byte != delim;
                continue;
            }
            if byte == delim {
                if !self.tail.is_empty() {
                    decoded.clear();
                    let ok = if self.framing == Framing::Cobs {
                        decode_cobs(&self.tail, &mut decoded)
                    } else {
                        !self.slip_esc && decode_slip(&self.tail, &mut decoded)
                    };
                    let rec = self.positions.first().copied().unwrap_or(doc_pos);
                    if ok {
                        gap = !self.emit_decoded_frame(
                            FrameMeta {
                                b,
                                record: rec,
                                doc_end: doc_pos + 1,
                                wire_end: wire_pos,
                                segment,
                                gap,
                            },
                            &decoded,
                            channels,
                        );
                    } else {
                        self.stats.noise += self.tail.len() as u64;
                        gap = true;
                    }
                    self.tail.clear();
                    self.positions.clear();
                }
                self.slip_esc = false;
                continue;
            }
            if self.tail.len() >= max_tail {
                // An otherwise valid suffix still belongs to this damaged frame.
                self.skipping_oversize = true;
                self.stats.bad_len += 1;
                self.tail.clear();
                self.positions.clear();
                self.slip_esc = false;
                gap = true;
                continue;
            }
            if self.framing == Framing::Slip {
                if self.slip_esc {
                    self.slip_esc = false;
                } else if byte == 0xDB {
                    self.slip_esc = true;
                }
            }
            self.tail.push(byte);
            self.positions.push(doc_pos);
        }
        self.decoded = decoded;
        if gap {
            for (_, s) in channels.iter_mut() {
                s.pending |= INVALID;
            }
        }
        self.stats.buffered = self.tail.len();
    }
    pub(super) fn feed(
        &mut self,
        b: Batch,
        bytes: &[u8],
        origin: u64,
        segment: usize,
        channels: &mut [(Mapping, Series)],
    ) {
        if self.framing != Framing::Raw {
            self.feed_delimited(b, bytes, origin, segment, channels);
            return;
        }
        let first_head = self.head[0];
        for (i, chunk) in bytes.chunks(WIDE).enumerate() {
            let base = origin + (i * WIDE) as u64;
            self.tail.extend_from_slice(chunk);
            self.positions.extend(base..base + chunk.len() as u64);
            let mut pos = 0;
            let mut gap = false;
            while pos < self.tail.len() {
                let buf = &self.tail[pos..];
                if !buf.starts_with(&self.head) {
                    if buf.len() < self.head.len() && self.head.starts_with(buf) {
                        break;
                    }
                    // Jump directly to the next occurrence of head[0] to avoid O(N*L) rescanning.
                    if let Some(next_rel) = buf[1..].iter().position(|&b| b == first_head) {
                        let skip = next_rel + 1;
                        pos += skip;
                        self.stats.noise += skip as u64;
                    } else {
                        self.stats.noise += buf.len() as u64;
                        pos = self.tail.len();
                    }
                    gap = true;
                    continue;
                }
                let Some(n) = self.frame_len(buf) else {
                    break;
                };
                if !(self.min as i64..=WIDE as i64).contains(&n) {
                    self.stats.bad_len += 1;
                    pos += 1;
                    gap = true;
                    continue;
                }
                let n = n as usize;
                if buf.len() < n {
                    break;
                }
                let end = n - self.trailer;
                self.stats.last.clear();
                self.stats.last.extend_from_slice(&buf[..n.min(64)]);
                self.stats.last_len = n;
                if self.trailer > 0 {
                    let (sum_buf, sz) =
                        (self.checksum)(&buf[self.skip..end], self.check, self.big);
                    if sum_buf[..sz] != buf[end..n] {
                        self.stats.bad_sum += 1;
                        self.stats.valid = false;
                        pos += 1;
                        gap = true;
                        continue;
                    }
                }
                self.stats.good += 1;
                self.stats.valid = true;
                let (time, ms, device_us, reset_gap) =
                    self.clock_state.resolve(self.clock, b, &buf[..n]);
                for (field, (map, s)) in self.fields.iter().zip(channels.iter_mut()) {
                    let value = field.read(buf) * map.scale + map.offset;
                    let last = pos + field.end() - 1;
                    let document_end = self.positions[last] + 1;
                    if gap {
                        s.pending |= INVALID
                    }
                    if reset_gap {
                        s.pending |= RX_ERROR
                    }
                    // Interleaved TX invalidates the contiguous highlight, not the RX value.
                    let split_source = document_end - self.positions[pos + field.offset] != field.size as u64;
                    if !value.is_finite() {
                        s.invalid += 1;
                        s.pending |= INVALID;
                        continue;
                    }
                    let end = b.start + (i * WIDE + chunk.len()) as u64
                        - (self.tail.len() - last - 1) as u64;
                    s.push(Sample {
                        document_end,
                        split_source,
                        record: self.positions[pos],
                        len: field.size,
                        value,
                        device_us,
                        gap: false,
                        reasons: 0,
                        segment,
                        hit: Hit {
                            time,
                            ms,
                            end,
                            tx: false,
                            delta: None,
                            same: false,
                        },
                    })
                }
                gap = false;
                pos += n;
            }
            if gap {
                for (_, s) in channels.iter_mut() {
                    s.pending |= INVALID
                }
            }
            self.tail.drain(..pos);
            self.positions.drain(..pos);
            self.stats.buffered = self.tail.len();
        }
    }
}

#[derive(Clone, Copy)]
struct FrameMeta {
    b: Batch,
    record: u64,
    doc_end: u64,
    wire_end: u64,
    segment: usize,
    gap: bool,
}

fn decode_cobs(mut data: &[u8], out: &mut Vec<u8>) -> bool {
    if data.is_empty() {
        return false;
    }
    while let Some((&code, rest)) = data.split_first() {
        if code == 0 {
            return false;
        }
        let take = code as usize - 1;
        let Some((part, tail)) = rest.split_at_checked(take) else {
            return false;
        };
        let extra = usize::from(code != 255 && !tail.is_empty());
        if out.len() + part.len() + extra > WIDE {
            return false;
        }
        out.extend_from_slice(part);
        if extra == 1 {
            out.push(0);
        }
        data = tail;
    }
    true
}

fn decode_slip(data: &[u8], out: &mut Vec<u8>) -> bool {
    if data.is_empty() {
        return false;
    }
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        i += 1;
        let val = if b == 0xDB {
            let Some(&next) = data.get(i) else {
                return false;
            };
            i += 1;
            match next {
                0xDC => 0xC0,
                0xDD => 0xDB,
                _ => return false,
            }
        } else {
            b
        };
        if out.len() >= WIDE {
            return false;
        }
        out.push(val);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numeric::Extractor;
    use std::time::Instant;
    fn sum(b: &[u8], _: usize, _: bool) -> ([u8; 4], usize) {
        ([b.iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0, 0, 0], 1)
    }
    fn frame() -> Vec<u8> {
        let mut f = vec![
            0xaa, 0x55, 9, 0x88, 0x13, 0xff, 0xfe, 0x3f, 0x80, 0, 0, 0x1c,
        ];
        let (s, n) = sum(&f, 3, false);
        f.extend_from_slice(&s[..n]);
        f
    }
    fn decoder() -> Extractor {
        let (d, mut fields) = Decoder::parse(
            vec![0xaa, 0x55],
            "2 u8 +4",
            "V 3 u16le 0.001 V\nI 5 i16be\nF 7 f32be\nB 11 u8.2.3",
            3,
            false,
            0,
            sum,
        )
        .unwrap();
        for (i, f) in fields.iter_mut().enumerate() {
            f.id = i as u64;
        }
        let mut m = Extractor::binary(d, fields);
        m.connect(Some(1));
        m
    }
    fn feed(m: &mut Extractor, data: &[u8], start: u64) {
        m.feed(
            Batch {
                tx: false,
                frame: true,
                ms: 1,
                at: Instant::now(),
                start,
            },
            data,
            start + 100,
        )
    }
    #[test]
    fn split_and_join_all_boundaries() {
        let f = frame();
        for i in 0..=f.len() {
            let mut m = decoder();
            feed(&mut m, &f[..i], 0);
            feed(&mut m, &[&f[i..], &f].concat(), i as u64);
            for ((_, s), v) in m.channels.iter().zip([5., -2., 1., 7.]) {
                assert_eq!(s.points.len(), 2);
                assert_eq!(s.points[0].value, v);
                assert!(!s.points[1].gap)
            }
            assert_eq!(m.channels[0].1.points[0].document_end, 105);
        }
    }
    #[test]
    fn tx_inside_field_preserves_rx_sample() {
        let f = frame();
        let mut m = decoder();
        feed(&mut m, &f[..4], 0);
        let b = Batch { at: Instant::now(), ms:2, start:4, tx:false, frame:true };
        m.feed(b, &f[4..], 106);
        let series = &m.channels[0].1;
        assert_eq!(series.points.len(), 1);
        assert_eq!(series.points[0].value, 5.);
        assert!(series.points[0].split_source);
        assert_eq!(series.invalid, 0);
    }
    #[test]
    fn corrupt_frame_noise_and_boundary_break_trace() {
        let mut m = decoder();
        let f = frame();
        let mut bad = f.clone();
        bad[3] = 1;
        let bytes = [&f[..], &[0xaa, 0xaa, 0x55, 1], &bad, &f, &f[..3]].concat();
        feed(&mut m, &bytes, 0);
        let stats = &m.binary.as_ref().unwrap().stats;
        assert_eq!(
            (stats.good, stats.bad_len, stats.bad_sum, stats.buffered),
            (2, 1, 1, 3)
        );
        assert!(m.channels[0].1.points[1].gap);
        m.rx_boundary();
        m.remove(1);
        feed(&mut m, &[&f[3..], &f].concat(), bytes.len() as u64);
        assert_eq!(m.channels[1].1.points[2].value, 1.);
        assert!(m.channels[1].1.points[2].gap);
    }
    #[test]
    fn bad_layout_rejected() {
        for (len, fields) in [
            ("4", "v 3 u16le"),
            ("8", "v 2 u8.7.2"),
            ("8", "v 3 u8 NaN"),
            ("1 i8 2", "v 1 u8"),
        ] {
            assert!(Decoder::parse(vec![1], len, fields, 3, false, 0, sum).is_err())
        }
    }

    fn encode_cobs(src: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(src.len() + 2);
        let mut code_pos = 0usize;
        out.push(0);
        let mut code = 1u8;
        for &b in src {
            if b == 0 {
                out[code_pos] = code;
                code_pos = out.len();
                out.push(0);
                code = 1;
            } else {
                out.push(b);
                code += 1;
                if code == 255 {
                    out[code_pos] = code;
                    code_pos = out.len();
                    out.push(0);
                    code = 1;
                }
            }
        }
        out[code_pos] = code;
        out.push(0);
        out
    }

    fn encode_slip(src: &[u8]) -> Vec<u8> {
        let mut out = vec![0xC0];
        for &b in src {
            match b {
                0xC0 => out.extend_from_slice(&[0xDB, 0xDC]),
                0xDB => out.extend_from_slice(&[0xDB, 0xDD]),
                _ => out.push(b),
            }
        }
        out.push(0xC0);
        out
    }

    #[test]
    fn cobs_and_slip_framing_with_offset_calibration_and_device_clock() {
        // Frame: [0xAA, 0x55, u16le temp_raw, u16le counter, sum8] = 7 bytes
        let make_pkt = |raw_temp: u16, cnt: u16| {
            let mut p = vec![0xAA, 0x55];
            p.extend_from_slice(&raw_temp.to_le_bytes());
            p.extend_from_slice(&cnt.to_le_bytes());
            let (s, _) = sum(&p, 3, false);
            p.push(s[0]);
            p
        };

        // 1) COBS + linear offset (0.1 * raw - 40.0) + 16-bit counter wraparound & reset
        let (d, mut fields) = Decoder::parse(
            vec![0xAA, 0x55],
            "7",
            "T 2 u16le 0.1 -40 °C",
            3,
            false,
            0,
            sum,
        )
        .unwrap();
        let d = d
            .with_framing(Framing::Cobs)
            .with_clock(ClockMode::parse(2, "4 u16le 10").unwrap())
            .unwrap();
        fields[0].id = 1;
        let mut m = Extractor::binary(d, fields);
        m.connect(Some(1));

        // 3 packets: counter 65530 -> 5 (wraps +11 ticks = 110 us), then reset to 65000 (gap!)
        let p0 = encode_cobs(&make_pkt(650, 65530));
        let p1 = encode_cobs(&make_pkt(700, 5));
        let p2 = encode_cobs(&make_pkt(750, 50000));
        let wire = [&p0[..], &p1[..], &p2[..]].concat();
        // Split across arbitrary boundary to verify incremental COBS accumulation
        let t0 = Instant::now();
        m.feed(
            Batch { tx: false, frame: true, ms: 100, at: t0, start: 0 },
            &wire[..5],
            0,
        );
        m.feed(
            Batch { tx: false, frame: true, ms: 100, at: t0, start: 5 },
            &wire[5..],
            5,
        );
        let s = &m.channels[0].1;
        assert_eq!(s.points.len(), 3);
        assert!((s.points[0].value - 25.0).abs() < 1e-9);
        assert!((s.points[1].value - 30.0).abs() < 1e-9);
        assert!((s.points[2].value - 35.0).abs() < 1e-9);
        assert_eq!(s.points[0].device_us, Some(0));
        assert_eq!(s.points[1].device_us, Some(110)); // 11 ticks * 10 us
        assert!(!s.points[1].gap);
        assert_eq!(s.points[2].device_us, Some(0)); // reset re-anchored
        assert!(s.points[2].gap);

        // 2) SLIP with escaped 0xC0 / 0xDB bytes + FixedRate 1000 Hz
        let (d2, mut f2) = Decoder::parse(
            vec![0xC0, 0xDB],
            "7",
            "V 2 u16le 0.001 V",
            3,
            false,
            0,
            sum,
        )
        .unwrap();
        let d2 = d2
            .with_framing(Framing::Slip)
            .with_clock(ClockMode::parse(1, "1000").unwrap())
            .unwrap();
        f2[0].id = 2;
        let mut m2 = Extractor::binary(d2, f2);
        m2.connect(Some(1));
        let mut q0 = vec![0xC0, 0xDB, 0xE8, 0x03, 0x00, 0x00];
        q0.push(sum(&q0, 3, false).0[0]);
        let mut q1 = vec![0xC0, 0xDB, 0xD0, 0x07, 0x01, 0x00];
        q1.push(sum(&q1, 3, false).0[0]);
        let slip_wire = [encode_slip(&q0), encode_slip(&q1)].concat();
        m2.feed(
            Batch { tx: false, frame: true, ms: 50, at: t0, start: 0 },
            &slip_wire,
            0,
        );
        let s2 = &m2.channels[0].1;
        assert_eq!(s2.points.len(), 2);
        assert!((s2.points[0].value - 1.0).abs() < 1e-9);
        assert!((s2.points[1].value - 2.0).abs() < 1e-9);
        assert_eq!(s2.points[0].device_us, Some(0));
        assert_eq!(s2.points[1].device_us, Some(1000)); // 1 ms at 1000 Hz
    }

    #[test]
    fn oversize_suffix_with_valid_checksum_is_not_a_new_frame() {
        for (framing, limit) in [(Framing::Cobs, WIDE + 64), (Framing::Slip, WIDE * 2)] {
            let (d, mut fields) =
                Decoder::parse(vec![0xaa, 0x55], "5", "X 2 u16le 1", 3, false, 0, sum).unwrap();
            fields[0].id = 1;
            let mut ext = Extractor::binary(d.with_framing(framing), fields);
            ext.connect(Some(1));
            let packet = |v| {
                let mut data = vec![0xaa, 0x55, v, 0];
                data.push(sum(&data, 3, false).0[0]);
                if framing == Framing::Cobs {
                    encode_cobs(&data)
                } else {
                    encode_slip(&data)[1..].to_vec()
                }
            };
            let mut offset = 0;
            for block in [packet(1), vec![1; limit], vec![1], packet(99), packet(2)] {
                ext.feed(
                    Batch {
                        tx: false,
                        frame: true,
                        ms: 10,
                        at: Instant::now(),
                        start: offset,
                    },
                    &block,
                    offset,
                );
                offset += block.len() as u64;
            }
            let points = &ext.channels[0].1.points;
            assert_eq!(points.iter().map(|p| p.value).collect::<Vec<_>>(), [1., 2.]);
            assert!(points[1].gap);
        }
    }

    #[test]
    fn equal_device_ticks_preserve_elapsed_time_without_a_gap() {
        for spec in ["0 u16le 1000", "0 u32le 1000"] {
            let mut tracker = ClockTracker::default();
            let mode = ClockMode::parse(2, spec).unwrap();
            let batch = Batch {
                tx: false,
                frame: true,
                ms: 1,
                at: Instant::now(),
                start: 0,
            };
            for (tick, elapsed) in [(100u32, 0), (101, 1000), (101, 1000), (102, 2000)] {
                let (_, _, us, reset) = tracker.resolve(mode, batch, &tick.to_le_bytes());
                assert_eq!(us, Some(elapsed));
                assert!(!reset);
            }
        }
    }

    #[test]
    fn cobs_accepts_exact_wide_payload_and_slip_handles_heavy_escaping() {
        // 1) Exact WIDE-byte COBS payload must not suffer +1 off-by-one rejection.
        let wide_payload = vec![0x42u8; WIDE];
        let encoded = encode_cobs(&wide_payload);
        let wire_body = encoded.strip_suffix(&[0]).unwrap();
        let mut out = Vec::new();
        assert!(decode_cobs(wire_body, &mut out));
        assert_eq!(out.len(), WIDE);

        // 2) Heavily escaped SLIP frame exceeding WIDE + 64 wire bytes decodes cleanly.
        let mut raw = vec![0xC0u8; WIDE];
        raw[0] = 0xAA;
        raw[1] = 0x55;
        raw[2] = 0x39;
        raw[3] = 0x05; // 1337 u16le
        let (s, _) = sum(&raw[..WIDE - 1], 3, false);
        raw[WIDE - 1] = s[0];
        let wire = encode_slip(&raw);
        assert!(wire.len() > WIDE + 64);

        let (d, mut fields) = Decoder::parse(
            vec![0xAA, 0x55],
            &WIDE.to_string(),
            "X 2 u16le 1",
            3,
            false,
            0,
            sum,
        )
        .unwrap();
        fields[0].id = 3;
        let mut ext = Extractor::binary(d.with_framing(Framing::Slip), fields);
        ext.connect(Some(1));
        ext.feed(
            Batch { tx: false, frame: true, ms: 10, at: Instant::now(), start: 0 },
            &wire,
            0,
        );
        let series = &ext.channels[0].1;
        assert_eq!(series.points.len(), 1);
        assert!((series.points[0].value - 1337.0).abs() < 1e-9);
    }

    #[test]
    fn clock_tracker_keeps_sample_times_monotonic_across_counter_reset() {
        let make_pkt = |raw_val: u16, cnt: u16| {
            let mut p = vec![0xAA, 0x55];
            p.extend_from_slice(&raw_val.to_le_bytes());
            p.extend_from_slice(&cnt.to_le_bytes());
            let (s, _) = sum(&p, 3, false);
            p.push(s[0]);
            p
        };
        let (d, mut fields) = Decoder::parse(
            vec![0xAA, 0x55],
            "7",
            "V 2 u16le 1 V",
            3,
            false,
            0,
            sum,
        )
        .unwrap();
        let d = d
            .with_clock(ClockMode::parse(2, "4 u16le 1000").unwrap())
            .unwrap();
        fields[0].id = 1;
        let mut ext = Extractor::binary(d, fields);
        ext.connect(Some(1));
        // Send packets where counter advances by 200ms, then resets backward inside the same host Instant!
        let wire = [
            make_pkt(10, 100),
            make_pkt(20, 300), // +200 ms relative to t0
            make_pkt(30, 5),   // device counter reset while host `at` is still t0!
            make_pkt(40, 15),  // +10 ms after reset
        ]
        .concat();
        let t0 = Instant::now();
        ext.feed(
            Batch { tx: false, frame: true, ms: 1000, at: t0, start: 0 },
            &wire,
            0,
        );
        let pts = &ext.channels[0].1.points;
        assert_eq!(pts.len(), 4);
        assert!(pts[2].gap, "counter reset must flag gap");
        for i in 1..pts.len() {
            assert!(
                pts[i].hit.time >= pts[i - 1].hit.time && pts[i].hit.ms >= pts[i - 1].hit.ms,
                "sample timestamps must remain monotonic for binary search"
            );
        }
    }
}

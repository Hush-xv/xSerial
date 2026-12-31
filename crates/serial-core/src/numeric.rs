//! Numeric observations consume committed records in the same offset space as watch hits.
pub mod binary;
use crate::watch::{Batch, Hit};
use regex::{Regex, RegexBuilder};
use std::{collections::VecDeque, sync::Arc};

pub const TEMPLATE: &str = r"(?x)
T=(?<temp>[-+]?[0-9]+[.][0-9]+)\s+
V=(?<volt>[-+]?[0-9]+[.][0-9]+)\s+
I=(?<amp>[-+]?[0-9]+[.][0-9]+)";
pub fn compile(text: &str, simple: bool) -> Result<Regex, String> {
    if text.trim().is_empty() || text.len() > 1024 {
        return Err("请输入 1–1024 字节的表达式".into());
    }
    let pattern = if simple {
        format!(
            r"{}\s*(?<value>[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)",
            regex::escape(text)
        )
    } else {
        text.to_owned()
    };
    let re = RegexBuilder::new(&pattern)
        .size_limit(512 * 1024)
        .dfa_size_limit(512 * 1024)
        .build()
        .map_err(|e| e.to_string())?;
    if !(1..=8).contains(&re.capture_names().flatten().count()) {
        return Err("需要 1–8 个命名组，如 (?<volt>[0-9.]+)".into());
    }
    Ok(re)
}
#[derive(Clone)]
pub struct Mapping {
    pub id: u64,
    pub group: String,
    pub name: String,
    pub unit: String,
    pub scale: f64,
    pub offset: f64,
}
#[derive(Clone, Copy)]
pub struct Sample {
    /// Absolute wire position in the merged RX/TX log. Never reused after clear.
    pub document_end: u64,
    pub split_source: bool,
    pub record: u64,
    pub value: f64,
    pub hit: Hit,
    /// Optional monotonic device-side timestamp in microseconds when a hardware
    /// clock field or fixed sample rate is configured; `None` means host clock.
    pub device_us: Option<u64>,
    pub len: usize,
    pub gap: bool,
    pub segment: usize,
    pub reasons: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TriggerKind {
    /// Fire when value rises to >= threshold; requires falling below
    /// `threshold - hysteresis` to re-arm once cleared.
    Above { threshold: f64, hysteresis: f64 },
    /// Fire when value falls to <= threshold; requires rising above
    /// `threshold + hysteresis` to re-arm once cleared.
    Below { threshold: f64, hysteresis: f64 },
    /// Fire when `|value[k] - value[k-1]| >= delta`.
    Slope { delta: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriggerConfig {
    pub channel_id: u64,
    pub kind: TriggerKind,
    /// Minimum continuous duration (ms) the condition must stay true before firing.
    pub hold_ms: u64,
    /// Number of additional samples to keep capturing after the trigger point
    /// before freezing the viewport.
    pub post_samples: usize,
}

#[derive(Clone, Copy)]
pub struct TriggerHit {
    pub channel_id: u64,
    pub value: f64,
    pub sample: Sample,
    pub captured_post: usize,
    pub frozen: bool,
}

/// O(1), zero-allocation pre/post-trigger state machine running on the watch worker.
pub struct NumericTrigger {
    pub config: TriggerConfig,
    rearmed: bool,
    prev: Option<f64>,
    hold_since: Option<Instant>,
    hit: Option<TriggerHit>,
}

impl NumericTrigger {
    pub fn new(config: TriggerConfig) -> Self {
        Self {
            config,
            rearmed: true,
            prev: None,
            hold_since: None,
            hit: None,
        }
    }

    pub fn hit(&self) -> Option<TriggerHit> {
        self.hit
    }

    pub fn frozen(&self) -> bool {
        self.hit.is_some_and(|h| h.frozen)
    }

    pub fn on_boundary(&mut self) {
        self.prev = None;
        self.hold_since = None;
    }

    /// Inspect a newly appended sample on `channel_id`. Returns `Some(hit)` on
    /// the exact sample where the trigger transitions to `frozen == true`.
    pub fn inspect(&mut self, channel_id: u64, sample: Sample) -> Option<TriggerHit> {
        if channel_id != self.config.channel_id {
            return None;
        }
        if let Some(hit) = &mut self.hit {
            if hit.frozen {
                return None;
            }
            hit.captured_post += 1;
            if hit.captured_post >= self.config.post_samples {
                hit.frozen = true;
                return Some(*hit);
            }
            return None;
        }

        if sample.gap {
            self.prev = None;
            self.hold_since = None;
        }

        let v = sample.value;
        if !v.is_finite() {
            return None;
        }
        let cond = match self.config.kind {
            TriggerKind::Above {
                threshold,
                hysteresis,
            } => {
                let h = hysteresis.abs();
                if !self.rearmed && v <= threshold - h {
                    self.rearmed = true;
                }
                self.rearmed && v >= threshold
            }
            TriggerKind::Below {
                threshold,
                hysteresis,
            } => {
                let h = hysteresis.abs();
                if !self.rearmed && v >= threshold + h {
                    self.rearmed = true;
                }
                self.rearmed && v <= threshold
            }
            TriggerKind::Slope { delta } => {
                self.prev.is_some_and(|p| (v - p).abs() >= delta.abs())
            }
        };
        self.prev = Some(v);

        if !cond {
            self.hold_since = None;
            return None;
        }

        let hold = std::time::Duration::from_millis(self.config.hold_ms);
        let ready = if self.config.hold_ms == 0 {
            true
        } else {
            let start = *self.hold_since.get_or_insert(sample.hit.time);
            sample.hit.time.saturating_duration_since(start) >= hold
        };
        if !ready {
            return None;
        }

        self.rearmed = false;
        self.hold_since = None;
        let frozen = self.config.post_samples == 0;
        let hit = TriggerHit {
            channel_id,
            value: v,
            sample,
            captured_post: 0,
            frozen,
        };
        self.hit = Some(hit);
        frozen.then_some(hit)
    }
}
const BLOCK: usize = 1024;
static REPLAY_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const COST: usize = BLOCK * std::mem::size_of::<Sample>() + 8192;
use std::sync::atomic::Ordering::Relaxed;
struct Block {
    budget: &'static std::sync::atomic::AtomicUsize,
    data: Vec<Sample>,
    groups: Vec<(usize, usize, bool)>,
}
impl Drop for Block {
    fn drop(&mut self) {
        self.budget.fetch_sub(COST, Relaxed);
    }
}
impl Block {
    fn allocate(budget: &'static std::sync::atomic::AtomicUsize) -> Option<Self> {
        budget
            .try_update(Relaxed, Relaxed, |v| {
                (v + COST <= 256 * 1024 * 1024).then_some(v + COST)
            })
            .ok()?;
        Some(Self {
            budget,
            data: Vec::with_capacity(BLOCK),
            groups: Vec::with_capacity(68),
        })
    }
    fn group(&self, start: usize, size: usize) -> (usize, usize, bool) {
        let end = start + size;
        let idx = end / 16 + end / 256 - 1 - usize::from(size == 16 && end.is_multiple_of(256));
        self.groups[idx]
    }
    fn add(&mut self, s: Sample) {
        self.data.push(s);
        let end = self.data.len();
        for size in [16, 256] {
            if end.is_multiple_of(size) {
                let start = end - size;
                let mut lo = start;
                let mut hi = start;
                let mut gap = false;
                for i in start..end {
                    let p = self.data[i];
                    gap |= p.gap;
                    if p.value < self.data[lo].value {
                        lo = i
                    }
                    if p.value > self.data[hi].value {
                        hi = i
                    }
                }
                self.groups.push((lo, hi, gap))
            }
        }
    }
}
#[derive(Clone, Default)]
pub struct History {
    blocks: VecDeque<Arc<Block>>,
    len: usize,
    skip: usize,
}
impl std::ops::Index<usize> for History {
    type Output = Sample;
    fn index(&self, i: usize) -> &Sample {
        let j = i + self.skip;
        &self.blocks[j / BLOCK].data[j % BLOCK]
    }
}
impl History {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn get(&self, i: usize) -> Option<&Sample> {
        (i < self.len).then(|| &self[i])
    }
    pub fn front(&self) -> Option<&Sample> {
        self.get(0)
    }
    pub fn back(&self) -> Option<&Sample> {
        self.get(self.len.checked_sub(1)?)
    }
    pub fn range(&self, r: std::ops::Range<usize>) -> impl DoubleEndedIterator<Item = &Sample> {
        r.map(|i| &self[i])
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Sample> {
        self.range(0..self.len)
    }
    pub fn partition_point(&self, mut pred: impl FnMut(&Sample) -> bool) -> usize {
        let (mut l, mut h) = (0, self.len);
        while l < h {
            let i = (l + h) / 2;
            if pred(&self[i]) { l = i + 1 } else { h = i }
        }
        l
    }
    fn trim(&mut self) {
        self.skip += 1;
        self.len -= 1;
        if self.skip == BLOCK {
            self.blocks.pop_front();
            self.skip = 0
        }
    }
    fn append(&mut self, p: Sample) -> bool {
        if self.blocks.back().is_none_or(|b| b.data.len() == BLOCK) {
            let Some(b) = Block::allocate(&BYTES) else {
                return false;
            };
            self.blocks.push_back(Arc::new(b))
        }
        let b = self.blocks.back_mut().unwrap();
        if Arc::get_mut(b).is_none() {
            let Some(mut new) = Block::allocate(&BYTES) else {
                return false;
            };
            new.data.extend_from_slice(&b.data);
            new.groups.extend_from_slice(&b.groups);
            *b = Arc::new(new)
        }
        Arc::get_mut(b).unwrap().add(p);
        self.len += 1;
        true
    }
    // Reuse the exact extrema and gap flags already maintained by Block::add.
    // Partial groups (including a trimmed head) are read at sample precision.
    fn plot_groups(&self, start: Instant, end: Instant, mut visit: impl FnMut(&Block, usize, usize, usize, usize, bool)) {
        let mut i = self.partition_point(|p| p.hit.time < start) + self.skip;
        let last = self.partition_point(|p| p.hit.time <= end) + self.skip;
        while i < last {
            let block = &self.blocks[i / BLOCK];
            let j = i % BLOCK;
            let size = if j.is_multiple_of(256) && last - i >= 256 {
                256
            } else if j.is_multiple_of(16) && last - i >= 16 {
                16
            } else {
                1
            };
            let (lo, hi, gap) = if size == 1 {
                (j, j, block.data[j].gap)
            } else {
                block.group(j, size)
            };
            visit(block, j, size, lo, hi, gap);
            i += size;
        }
    }

    pub fn plot_limits(&self, (start, end): (Instant, Instant)) -> Option<(f64, f64)> {
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        self.plot_groups(start, end, |block, _, _, lo, hi, _| {
            let min = block.data[lo].value;
            let max = block.data[hi].value;
            if min < low { low = min; }
            if max > high { high = max; }
        });
        (low <= high).then_some((low, high))
    }

    pub fn plot_gaps(&self, (start, end): (Instant, Instant), mut emit: impl FnMut(&Sample)) {
        self.plot_groups(start, end, |block, j, size, _, _, gap| {
            if gap {
                for sample in &block.data[j..j + size] {
                    if sample.gap { emit(sample); }
                }
            }
        });
    }

    pub fn draw(&self, start: Instant, end: Instant, width: usize, emit: impl FnMut(&Sample)) {
        let first = self.partition_point(|p| p.hit.time < start);
        let last = self.partition_point(|p| p.hit.time <= end);
        let span = end.saturating_duration_since(start).as_secs_f64().max(1e-9);
        let col = |s: &Sample| {
            (s.hit.time.saturating_duration_since(start).as_secs_f64() * width.max(1) as f64 / span)
                as usize
        };
        self.draw_columns(first, last, col, emit);
    }

    /// Include one clipping neighbour at each edge. Dense continuous history
    /// can use the block extrema before allocating a raster input. Respect
    /// the rasterizer's reduction threshold independently for each run.
    pub fn plot_samples(&self, (start, end): (Instant, Instant), pixels: usize, mut emit: impl FnMut(&Sample)) {
        let first = self.partition_point(|p| p.hit.time < start);
        let last = self.partition_point(|p| p.hit.time <= end);
        if first > last {
            return;
        }
        if first > 0 {
            emit(&self[first - 1]);
        }
        if pixels > 0 && last - first > pixels.saturating_add(1).saturating_mul(16) {
            // Match reduce_run's operation order at exact column boundaries.
            let scale = pixels as f64 / end.saturating_duration_since(start).as_secs_f64().max(1e-9);
            let col = |s: &Sample| {
                (s.hit.time.saturating_duration_since(start).as_secs_f64() * scale) as usize
            };
            let mut run = first;
            let mut flush = |until: usize| {
                if until == run {
                    return;
                }
                // A clipping neighbour may extend a run across many empty
                // columns. Count those too, or a sparse edge will lose points.
                let left = if run == first && first > 0 && !self[run].gap {
                    0
                } else {
                    col(&self[run])
                };
                let right = if until == last && last < self.len && !self[last].gap {
                    pixels
                } else {
                    col(&self[until - 1])
                };
                if until - run > 4 * (right.saturating_sub(left) + 1) {
                    self.draw_columns(run, until, col, &mut emit);
                } else {
                    self.range(run..until).for_each(&mut emit);
                }
                run = until;
            };
            let mut offset = first;
            self.plot_groups(start, end, |block, j, size, _, _, gap| {
                if gap {
                    for (n, sample) in block.data[j..j + size].iter().enumerate() {
                        if sample.gap {
                            flush(offset + n);
                        }
                    }
                }
                offset += size;
            });
            flush(last);
        } else {
            self.range(first..last).for_each(&mut emit);
        }
        if last < self.len {
            emit(&self[last]);
        }
    }

    fn draw_columns(&self, mut i: usize, last: usize, col: impl Fn(&Sample) -> usize, mut emit: impl FnMut(&Sample)) {
        let mut bucket: Option<(usize, usize, usize, usize, usize)> = None;
        let mut flush = |(_, a, b, c, d): (usize, usize, usize, usize, usize)| {
            let mut prev = None;
            for j in [a, b.min(c), b.max(c), d] {
                if prev != Some(j) {
                    emit(&self[j]);
                    prev = Some(j)
                }
            }
        };
        while i < last {
            let pos = i + self.skip;
            let j = pos % BLOCK;
            let b = &self.blocks[pos / BLOCK];
            let x = col(&b.data[j]);
            let (mut size, mut lo, mut hi) = (1, j, j);
            for k in [256, 16] {
                if j.is_multiple_of(k) && i + k <= last && col(&b.data[j + k - 1]) == x {
                    let (l, h, g) = b.group(j, k);
                    if !g {
                        size = k;
                        lo = l;
                        hi = h;
                        break;
                    }
                }
            }
            if bucket.is_some_and(|v| v.0 != x || b.data[j].gap) {
                flush(bucket.take().unwrap())
            }
            let v = bucket.get_or_insert((x, i, i + (lo - j), i + (hi - j), i));
            if b.data[lo].value < self[v.2].value {
                v.2 = i + (lo - j)
            }
            if b.data[hi].value > self[v.3].value {
                v.3 = i + (hi - j)
            }
            v.4 = i + size - 1;
            i += size
        }
        if let Some(v) = bucket {
            flush(v)
        }
    }
}
use std::time::Instant;
#[derive(Clone, Default)]
pub struct Series {
    pub points: Arc<History>,
    pub limit: usize,
    pub missed: u64,
    pub invalid: u64,
    pub pending: u8,
    pub evicted: u64,
}
pub const CONNECT: u8 = 1;
pub const DISCONNECT: u8 = 2;
pub const OVERFLOW: u8 = 4;
pub const RX_ERROR: u8 = 8;
pub const CLEAR: u8 = 16;
pub const INVALID: u8 = 32;
pub const DECODE: u8 = 64;
pub const UNMATCHED: u8 = 128;
impl Series {
    /// Preflight only. Block allocation still enforces the shared replay budget atomically.
    pub fn replay_fits(counts: impl Iterator<Item = usize>) -> bool {
        let blocks: usize = counts.map(|n| n.div_ceil(BLOCK)).sum();
        blocks.saturating_mul(COST) <= (256usize * 1024 * 1024).saturating_sub(REPLAY_BYTES.load(Relaxed))
    }

    /// Immutable, ordered file samples use the same extrema index as live
    /// channels, but never evict points or spend the receiver's memory budget.
    pub fn from_replay(samples: impl IntoIterator<Item = Sample>) -> Result<Self, &'static str> {

        let mut history = History::default();
        let mut input = samples.into_iter().peekable();
        while input.peek().is_some() {
            let mut block = Block::allocate(&REPLAY_BYTES).ok_or("离线波形内存不足，请减少通道或筛选日志")?;
            for point in input.by_ref().take(BLOCK) {
                block.add(point);
            }
            history.len += block.data.len();
            history.blocks.push_back(Arc::new(block));
        }
        Ok(Self { limit: history.len, points: Arc::new(history), ..Self::default() })
    }

    /// Rebase a private offline BIN series before publishing. The horizontal
    /// axis is a byte offset. No elapsed time can be inferred from a raw file.
    pub fn index_by_record(&mut self, base: Instant) -> Result<(), String> {
        let points = Arc::get_mut(&mut self.points).ok_or("曲线已共享")?;
        for block in &mut points.blocks {
            let block = Arc::get_mut(block).ok_or("曲线块已共享")?;
            for sample in &mut block.data {
                sample.hit.time = base.checked_add(std::time::Duration::from_millis(sample.record)).ok_or("偏移越界")?;
                sample.hit.ms = sample.record;
            }
        }
        Ok(())
    }
    pub(crate) fn push(&mut self, mut point: Sample) {
        let points = Arc::make_mut(&mut self.points);
        let limit = if self.limit == 0 { 65536 } else { self.limit };
        point.reasons = std::mem::take(&mut self.pending);
        point.gap = point.reasons != 0;
        if !points.append(point) {
            self.pending = point.reasons | OVERFLOW;
            self.missed += 1;
            return;
        }
        while points.len() > limit {
            points.trim();
            self.evicted += 1
        }
    }
}
const MAX_TAIL: usize = 8192;

pub struct Extractor {
    segment: usize,
    regex: Option<Regex>,
    pub binary: Option<binary::Decoder>,
    tx: bool,
    codec: u8,
    tail: Vec<u8>,
    skipping_oversize: bool,
    tail_start: u64,
    tail_record: u64,
    // Sparse mapping from line offsets to document bytes after interleaved traffic.
    tail_jumps: Vec<(usize, u64)>,
    pub channels: Vec<(Mapping, Series)>,
}
impl Extractor {
    pub fn new(regex: Regex, tx: bool, codec: u8, fields: Vec<Mapping>) -> Self {
        Self {
            segment: 0,
            regex: Some(regex),
            binary: None,
            tx,
            codec,
            tail: Vec::new(),
            skipping_oversize: false,
            tail_start: 0,
            tail_record: 0,
            tail_jumps: Vec::new(),
            channels: fields.into_iter().map(|m| (m, Series::default())).collect(),
        }
    }
    pub fn binary(decoder: binary::Decoder, fields: Vec<Mapping>) -> Self {
        Self {
            segment: 0, regex: None, binary: Some(decoder), tx: false, codec: 0,
            tail: Vec::new(), tail_start: 0, tail_record: 0,
            skipping_oversize: false,
            tail_jumps: Vec::new(),
            channels: fields.into_iter().map(|m| (m, Series::default())).collect(),
        }
    }
    pub fn remove(&mut self, id: u64) {
        if let Some(i) = self.channels.iter().position(|(m, _)| m.id == id) {
            self.channels.remove(i);
            if let Some(d) = &mut self.binary { d.remove(i); }
        }
    }
    pub fn rx_boundary(&mut self) {
        if !self.tx {
            self.boundary(RX_ERROR);
        }
    }
    pub fn connect(&mut self, id: Option<usize>) {
        if let Some(id) = id {
            self.segment = id;
        }
        self.boundary(if id.is_some() { CONNECT } else { DISCONNECT })
    }
    pub fn boundary(&mut self, reason: u8) {
        if let Some(d) = &mut self.binary { d.clear(); }
        self.tail.clear();
        self.skipping_oversize = false;
        self.tail_jumps.clear();
        for (_, s) in &mut self.channels {
            if !s.points.is_empty() || reason != CONNECT {
                s.pending |= reason;
            }
        }
    }
    pub fn interrupt(&mut self, missed: [u64; 3]) {
        if missed[1] > 0 && let Some(d) = &mut self.binary { d.clear(); }
        self.tail.clear();
        self.skipping_oversize = false;
        self.tail_jumps.clear();
        for (_, s) in &mut self.channels {
            let count = missed[if self.tx { 2 } else { 1 }];
            if count > 0 {
                s.pending |= OVERFLOW;
                s.missed += count;
            }
        }
    }
    fn process_line(&mut self, b: Batch, line: &[u8], base: u64, record: u64) {
        if line.is_empty() {
            return;
        }
        let decoded = decode(line, self.codec);
        let captures = decoded.as_ref().and_then(|s| self.regex.as_ref()?.captures(s));
        for (m, s) in &mut self.channels {
            let point = captures
                .as_ref()
                .and_then(|c| c.name(&m.group))
                .and_then(|v| {
                    let raw = v.as_str();
                    let number = raw.parse::<f64>().ok()? * m.scale + m.offset;
                    if !number.is_finite() {
                        return None;
                    }
                    let end = if self.codec == 2 {
                        encoding_rs::GBK
                            .encode(&decoded.as_ref()?[..v.end()])
                            .0
                            .len()
                    } else {
                        v.end()
                    };
                    if !line.get(..end)?.ends_with(raw.as_bytes()) {
                        return None;
                    }
                    let n = self.tail_jumps.partition_point(|&(offset, _)| offset < end);
                    let (offset, start) = self.tail_jumps[..n].last().copied().unwrap_or((0, record));
                    Some(Sample {
                        record,
                        document_end: start + (end - offset) as u64,
                        split_source: offset > end - raw.len(),
                        value: number,
                        device_us: None,
                        len: raw.len(),
                        gap: false,
                        segment: self.segment,
                        reasons: 0,
                        hit: Hit {
                            tx: b.tx,
                            ms: b.ms,
                            time: b.at,
                            end: base + end as u64,
                            delta: None,
                            same: false,
                        },
                    })
                });
            if let Some(point) = point {
                s.push(point)
            } else {
                let matched = captures.as_ref().and_then(|c| c.name(&m.group)).is_some();
                s.pending |= if decoded.is_none() {
                    DECODE
                } else if matched {
                    INVALID
                } else {
                    UNMATCHED
                };
                if decoded.is_none() || matched {
                    s.invalid += 1
                }
            }
        }
    }
    pub fn feed(&mut self, b: Batch, bytes: &[u8], document_start: u64) {
        self.feed_part(b, bytes, document_start, false)
    }

    // A log row may end at a TX interleave or storage limit. Only the framer
    // knows whether it also completes a delimiter-free text sample.
    pub fn feed_part(&mut self, b: Batch, bytes: &[u8], document_start: u64, complete: bool) {
        if !b.frame || b.tx != self.tx {
            return;
        }
        if let Some(d) = &mut self.binary {
            d.feed(b, bytes, document_start, self.segment, &mut self.channels);
            return;
        }
        let mut offset = 0u64;
        for part in bytes.split_inclusive(|c| matches!(*c, b'\r' | b'\n')) {
            let base = b.start + offset;
            let record = document_start + offset;
            offset += part.len() as u64;
            let terminated = matches!(part.last(), Some(b'\r' | b'\n'));
            let content = if terminated {
                &part[..part.len() - 1]
            } else {
                part
            };
            let finished = terminated || (complete && offset == bytes.len() as u64);
            // Never run the regex on a truncated number or a suffix of the same line.
            if self.skipping_oversize {
                self.skipping_oversize = !finished;
                continue;
            }
            if content.len() > MAX_TAIL - self.tail.len() {
                self.tail.clear();
                self.tail_jumps.clear();
                self.skipping_oversize = !finished;
                for (_, series) in &mut self.channels {
                    series.pending |= OVERFLOW;
                    series.missed += 1;
                }
                continue;
            }
            if self.tail.is_empty() {
                if finished {
                    self.process_line(b, content, base, record);
                    continue;
                }
                self.tail_start = base;
                self.tail_record = record;
            } else if !content.is_empty() {
                let (pos, doc) = self.tail_jumps.last().copied().unwrap_or((0, self.tail_record));
                if doc + (self.tail.len() - pos) as u64 != record {
                    self.tail_jumps.push((self.tail.len(), record));
                }
            }
            self.tail.extend_from_slice(content);
            if finished {
                let mut line = std::mem::take(&mut self.tail);
                self.process_line(b, &line, self.tail_start, self.tail_record);
                self.tail_jumps.clear();
                line.clear();
                self.tail = line;
            }
        }
    }
}
pub fn decode(bytes: &[u8], codec: u8) -> Option<std::borrow::Cow<'_, str>> {
    match codec {
        2 => encoding_rs::GBK.decode_without_bom_handling_and_without_replacement(bytes),
        1 if !bytes.is_ascii() => None,
        _ => std::str::from_utf8(bytes).ok().map(Into::into),
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;
    #[test]
    fn text_tail_limits_are_split_invariant_and_do_not_emit_prefix_or_suffix() {
        let b = Batch { at: Instant::now(), ms: 4, start: 0, tx: false, frame: true };
        for len in [MAX_TAIL - 1, MAX_TAIL, MAX_TAIL + 1, MAX_TAIL + 2] {
            let line = format!("{}V=123\nV=8\n", "x".repeat(len - 5));
            for chunk in [1, MAX_TAIL - 1, MAX_TAIL, line.len()] {
                let mut m = Extractor::new(compile("V=", true).unwrap(), false, 0, vec![
                    Mapping { id: 1, group: "value".into(), name: "V".into(),
                        unit: "V".into(), scale: 1., offset: 0. },
                ]);
                for (i, piece) in line.as_bytes().chunks(chunk).enumerate() {
                    let start = (i * chunk) as u64;
                    m.feed(Batch { start, ..b }, piece, start);
                }
                let s = &m.channels[0].1;
                if len > MAX_TAIL {
                    assert_eq!(s.points.len(), 1, "len={len} chunk={chunk}");
                    assert_eq!(s.missed, 1);
                    assert_eq!(s.points[0].reasons, OVERFLOW);
                } else {
                    assert_eq!(s.points.len(), 2);
                    assert_eq!(s.points[0].value, 123.);
                }
                let last = s.points[s.points.len() - 1];
                assert_eq!(last.value, 8.);
                assert_eq!(last.record, len as u64 + 1);
            }
        }
    }

    #[test]
    fn sample_after_interrupt_starts_new_trace() {
        let mut m = Extractor::new(
            compile("V=", true).unwrap(),
            false,
            0,
            vec![Mapping {
                id: 1,
                group: "value".into(),
                name: "V".into(),
                unit: "V".into(),
                scale: 1.0,
                offset: 0.0,
            }],
        );
        let batch = Batch {
            at: std::time::Instant::now(),
            ms: 4,
            start: 0,
            tx: false,
            frame: true,
        };
        m.feed(batch, b"V=5\nV=", 0);
        m.rx_boundary();
        m.feed(Batch { start: 6, ..batch }, b"2\nV=8\n", 6);
        let s = &m.channels[0].1;
        assert_eq!(s.points.len(), 2);
        assert!(s.points[1].gap);
        assert_eq!(s.points[1].value, 8.0);
    }
    #[test]
    fn text_samples_track_document_gaps_independently_of_rx_offset() {
        let mut m = Extractor::new(compile("V=", true).unwrap(), false, 0, vec![
            Mapping { id: 1, group: "value".into(), name: "V".into(), unit: "V".into(), scale: 1.0, offset: 0.0 }
        ]);
        let b = Batch { at: std::time::Instant::now(), ms: 1, start: 0, tx: false, frame: true };
        m.feed_part(b, b"V=", 0, false);
        m.feed_part(Batch { start: 2, ..b }, b"42", 5, true);
        m.feed_part(Batch { start: 4, ..b }, b"V=3.", 7, false);
        m.feed_part(Batch { start: 8, ..b }, b"30", 14, true);
        m.feed_part(Batch { start: 10, ..b }, b"V=1", 16, true);
        let pts = &m.channels[0].1.points;
        assert_eq!((pts[0].hit.end, pts[0].document_end, pts[0].split_source), (4, 7, false));
        assert_eq!((pts[1].document_end, pts[1].split_source), (16, true));
        assert_eq!((pts[2].document_end, pts[2].split_source), (19, false));
    }

    #[test]
    fn explicit_frames_complete_text_without_newline() {
        let mut m = Extractor::new(compile("V=", true).unwrap(), false, 0, vec![
            Mapping {id:1, group:"value".into(), name:"V".into(), unit:"V".into(), scale:1.0, offset:0.0}
        ]);
        let b = Batch { at: std::time::Instant::now(), ms:1, start:0, tx:false, frame:true };
        m.feed_part(b, b"V=3.", 0, false);
        assert!(m.channels[0].1.points.is_empty());
        m.feed_part(Batch {start:4,..b}, b"30", 4, true);
        m.feed_part(Batch {start:6,..b}, b"V=3.31", 6, true);
        let points = &m.channels[0].1.points;
        assert_eq!(points.len(), 2);
        assert_eq!((points[0].value,points[1].value), (3.3,3.31));
    }
    #[test]
    fn p1_5_cross_packet_partial_line_and_p0_2_safe_draw() {
        let mut m = Extractor::new(
            compile("V=", true).unwrap(),
            false,
            0,
            vec![Mapping {
                id: 1,
                group: "value".into(),
                name: "V".into(),
                unit: "V".into(),
                scale: 1.0,
                offset: 0.0,
            }],
        );
        let t0 = std::time::Instant::now();
        let batch = Batch {
            at: t0,
            ms: 10,
            start: 0,
            tx: false,
            frame: true,
        };
        m.feed(batch, b"V=12.", 0);
        m.feed(Batch { start: 5, ..batch }, b"34\nV=56.78\r", 5);
        let s = &m.channels[0].1;
        assert_eq!(s.points.len(), 2);
        assert!(!s.points[0].gap && !s.points[1].gap);
        assert_eq!(s.points[0].value, 12.34);
        assert_eq!(s.points[1].value, 56.78);
        assert_eq!(s.pending, 0);

        // P0-2: History::draw must never panic when end <= start or sample time < start.
        let mut drawn = 0;
        s.points.draw(t0, t0, 100, |_| drawn += 1);
        assert!(drawn > 0);
        if let Some(earlier) = t0.checked_sub(std::time::Duration::from_secs(1)) {
            s.points.draw(t0, earlier, 100, |_| {});
        }
    }

    #[test]
    fn text_linear_offset_and_numeric_trigger_hysteresis_slope_post_capture() {
        let mut m = Extractor::new(
            compile("T=", true).unwrap(),
            false,
            0,
            vec![Mapping {
                id: 7,
                group: "value".into(),
                name: "Temp".into(),
                unit: "°C".into(),
                scale: 0.1,
                offset: -40.0,
            }],
        );
        let t0 = Instant::now();
        let make_batch = |ms: u64, start: u64| Batch {
            at: t0 + std::time::Duration::from_millis(ms),
            ms,
            start,
            tx: false,
            frame: true,
        };
        m.feed(make_batch(0, 0), b"T=650\nT=700\nT=850\nT=860\nT=870\n", 0);
        let s = &m.channels[0].1;
        assert_eq!(s.points.len(), 5);
        assert!((s.points[0].value - 25.0).abs() < 1e-9);
        assert!((s.points[2].value - 45.0).abs() < 1e-9);

        // Threshold Above 40.0 with 2-sample post-capture freezes on sample 4 (index 4).
        let mut trig = NumericTrigger::new(TriggerConfig {
            channel_id: 7,
            kind: TriggerKind::Above {
                threshold: 40.0,
                hysteresis: 2.0,
            },
            hold_ms: 0,
            post_samples: 2,
        });
        let mut hit = None;
        for i in 0..s.points.len() {
            if let Some(h) = trig.inspect(7, s.points[i]) {
                hit = Some((i, h));
            }
        }
        let (idx, h) = hit.expect("trigger must freeze after 2 post samples");
        assert_eq!(idx, 4);
        assert!(h.frozen);
        assert_eq!(h.captured_post, 2);
        assert!((h.value - 45.0).abs() < 1e-9);

        // Slope trigger fires when |Δy| >= 10.0.
        let mut slope = NumericTrigger::new(TriggerConfig {
            channel_id: 7,
            kind: TriggerKind::Slope { delta: 10.0 },
            hold_ms: 0,
            post_samples: 0,
        });
        assert!(slope.inspect(7, s.points[0]).is_none()); // 25.0
        assert!(slope.inspect(7, s.points[1]).is_none()); // 30.0 (Δ=5)
        let fired = slope.inspect(7, s.points[2]).expect("Δ=15 should fire");
        assert!(fired.frozen);
        assert!((fired.value - 45.0).abs() < 1e-9);
    }
}

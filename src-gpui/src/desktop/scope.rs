//! Bounded numeric projection. A source index always denotes an original event,
//! even when display rows merge multiple events from the same packet.
use std::{collections::VecDeque, ops::{Index, Range}, sync::Arc};
use trice_protocol::{Dictionary, Framing, framing::numeric_packet};
pub const LIMIT: usize = 65536;
const POINT_PAGE: usize = 1024;

#[derive(Clone, Copy)]
pub struct Point {
    pub row: usize,
    pub element: usize,
    pub ms: i64,
    pub data: [f64; 8],
    pub gap: bool,
}

/// Paged copy-on-write ring buffer for `Scope` points.
/// Clones share immutable full pages via `Arc` (O(pages) <= 64 ref-bumps),
/// so concurrent background rasterization only triggers a CoW copy of the
/// single active tail page (~96 KiB) instead of the entire 6.3 MiB buffer.
#[derive(Clone, Default)]
pub struct PointPages {
    pages: VecDeque<Arc<Vec<Point>>>,
    head: usize,
    len: usize,
}

impl PointPages {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn front(&self) -> Option<&Point> {
        self.get(0)
    }

    pub fn back(&self) -> Option<&Point> {
        self.len.checked_sub(1).and_then(|i| self.get(i))
    }

    pub fn get(&self, index: usize) -> Option<&Point> {
        if index >= self.len {
            return None;
        }
        let pos = self.head + index;
        Some(&self.pages[pos / POINT_PAGE][pos % POINT_PAGE])
    }

    pub fn push_back(&mut self, point: Point) {
        let pos = self.head + self.len;
        if self.pages.is_empty() || pos.is_multiple_of(POINT_PAGE) {
            self.pages.push_back(Arc::new(Vec::with_capacity(POINT_PAGE)));
        }
        let tail = self.pages.back_mut().unwrap();
        if Arc::get_mut(tail).is_none() {
            let mut copy = Vec::with_capacity(POINT_PAGE);
            copy.extend_from_slice(tail);
            *tail = Arc::new(copy);
        }
        Arc::get_mut(tail).unwrap().push(point);
        self.len += 1;
    }

    pub fn pop_front(&mut self) {
        if self.len == 0 {
            return;
        }
        self.head += 1;
        self.len -= 1;
        if self.len == 0 {
            self.pages.clear();
            self.head = 0;
        } else if self.head == POINT_PAGE {
            self.pages.pop_front();
            self.head = 0;
        }
    }

    pub fn partition_point(&self, mut pred: impl FnMut(&Point) -> bool) -> usize {
        let mut lo = 0;
        let mut hi = self.len;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if pred(&self[mid]) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = &Point> {
        let start = range.start.min(self.len);
        let end = range.end.min(self.len);
        (start..end).map(|i| &self[i])
    }

    pub fn iter(&self) -> impl Iterator<Item = &Point> {
        self.range(0..self.len)
    }

    pub fn identity(&self) -> usize {
        self.pages
            .front()
            .map_or(0, |page| Arc::as_ptr(page) as usize)
    }
}

impl Index<usize> for PointPages {
    type Output = Point;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index).expect("PointPages index out of bounds")
    }
}
const PLOT_BLOCK: usize = 256;
type Extrema = (f64, f64);
const EMPTY: Extrema = (f64::INFINITY, f64::NEG_INFINITY);

#[derive(Default)]
struct PlotLimits {
    transform: (u64, u64),
    last: Option<(u64, usize, usize, Extrema)>,
    // Absolute sample block number prevents stale hits when the deque wraps.
    blocks: Vec<Option<(u64, Extrema)>>,
}

pub struct Scope {
    pub id: u16,
    pub array: bool,
    pub labels: Vec<String>,
    pub stride: usize,
    pub points: PointPages,
    /// Monotonic revision bumped whenever samples or discontinuities mutate.
    pub revision: u64,
    pub extra: Vec<Scope>,
    pub view: View,
    pub cursor: Option<(usize, usize)>,
    pub errors: usize,
    pub more: bool,
    pub notice: String,
    // Only the display path builds summaries. No allocation or scan on packet arrival.
    limits: std::cell::RefCell<[PlotLimits; 8]>,
    scratch: Vec<f64>,
    gap: bool,
}
impl Scope {
    pub fn new(profile: &Dictionary, id: u16, stride: usize) -> Option<Self> {
        let (array, mut labels) = profile.templates.get(&id)?.channels()?;
        let more = labels.len() > 8;
        labels.truncate(8);
        if array {
            labels.clear();
        }
        Some(Self {
            id,
            array,
            labels,
            stride: if array { stride.min(8) } else { 0 },
            points: Default::default(),
            revision: 0,
            extra: vec![],
            view: View::default(),
            cursor: None,
            errors: 0,
            more,
            notice: String::new(),
            limits: Default::default(),
            scratch: vec![],
            gap: true,
        })
    }
    pub fn packet(
        &mut self,
        profile: &Dictionary,
        mode: Framing,
        wire: &[u8],
        first: usize,
        ms: i64,
        valid: impl Fn(usize) -> bool,
    ) {
        let mut scratch = std::mem::take(&mut self.scratch);
        let result = numeric_packet(
            mode,
            wire,
            profile,
            self.id,
            &mut scratch,
            |ordinal, values| {
self.accept(first+ordinal,ms,values,valid(first+ordinal));
            },
        );
        self.scratch = scratch;
        if result.is_err() {
            self.errors += 1;
            self.gap = true;
        }
    }
    pub fn accept(&mut self,row:usize,ms:i64,values:&[f64],valid:bool){
        // Preserve source timestamps in the log. Never draw backward through a host clock correction.
        let ms = if let Some(last) = self.points.back()
            && ms < last.ms
        {
            self.gap = true;
            self.errors += 1;
            last.ms
        } else {
            ms
        };
                if !valid
                    || values.is_empty()
                    || self.stride > 0 && !values.len().is_multiple_of(self.stride)
                {
                    self.errors += 1;
                    self.gap = true;
                    return;
                }
                let width = if self.stride == 0 {
                    values.len()
                } else {
                    self.stride
                };
                self.more |= width > 8;
                while self.labels.len() < width.min(8) {
                    self.labels.push(format!("CH{}", self.labels.len() + 1));
                }
                for (i, chunk) in values.chunks(width).enumerate() {
                    let mut data = [f64::NAN; 8];
                    let n = chunk.len().min(8);
                    data[..n].copy_from_slice(&chunk[..n]);
                    if self.points.len() == LIMIT {
                        self.points.pop_front();
                    }
                    self.points.push_back(Point {
                        row,
                        element: i * width,
                        ms,
                        data,
                        gap: std::mem::take(&mut self.gap),
                    });
                    self.revision = self.revision.wrapping_add(1);
                }
    }
    pub fn interrupt(&mut self) {
        // Revision advances without a new point, so block positions restart here.
        self.limits = Default::default();
        self.gap = true;
        self.revision = self.revision.wrapping_add(1);
    }
}

#[derive(Clone,PartialEq,serde::Serialize,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    pub id: u16,
    pub col: usize,
    pub name: String,
    pub unit: String,
    pub scale: f64,
    pub offset: f64,
    pub color: usize,
    pub visible: bool,
}
impl Channel {
    pub fn value(&self, p: &Point) -> f64 {
        p.data[self.col] * self.scale + self.offset
    }
}
#[derive(Default)]
pub struct View {
    pub(super) lanes: super::ui::lanes::Layout,
    pub channels: Vec<Channel>,
    pub selected: usize,
    pub page: usize,
    pub focus: bool,
    pub folded: bool,
    pub range: Option<(f64, f64)>,
    pub marks: Option<[f64; 2]>,
    pub active: usize,
    pub tint: usize,
    pub edit: Vec<gpui_kit::Entity<super::InputState>>,
    pub error: String,
    pub nav: Option<f32>,
    pub drag: Option<(f32, f64, f64, usize)>,
}
impl Scope {
    /// Zero-allocation interval measurement matching `waveform::measure` over raw samples.
    pub fn measure(
        &self,
        c: &Channel,
        a: f64,
        b: f64,
        index: bool,
    ) -> Option<crate::desktop::waveform::Measurement> {
        if !a.is_finite() || !b.is_finite() || self.points.is_empty() {
            return None;
        }
        let (lo, hi) = (a.min(b), a.max(b));
        let (first, end) = if index {
            let start = (lo.ceil().max(0.) as usize).min(self.points.len());
            let stop = if hi < 0. {
                0
            } else {
                (hi.floor() as usize).saturating_add(1).min(self.points.len())
            };
            (start, stop)
        } else {
            (
                self.points.partition_point(|pt| (pt.ms as f64) < lo),
                self.points.partition_point(|pt| (pt.ms as f64) <= hi),
            )
        };
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let mut mean = 0.0;
        let mut valid = 0usize;
        let mut missing = 0usize;
        for pt in self.points.range(first..end) {
            let v = c.value(pt);
            if v.is_finite() {
                min = min.min(v);
                max = max.max(v);
                valid += 1;
                mean += (v - mean) / valid as f64;
            } else {
                missing += 1;
            }
        }
        (valid > 0).then_some(crate::desktop::waveform::Measurement {
            min,
            max,
            mean,
            valid,
            missing,
        })
    }

    /// Projects raw samples for channel `c` into `(time, Option<value>)` pairs.
    /// Discontinuity markers (`pt.gap`) break visual lines separately and are not
    /// fabricated as missing observations at `t`, preventing false "missing" counts.
    #[cfg(test)]
    pub fn raw_samples(&self, c: &Channel, index: bool) -> Vec<crate::desktop::waveform::Sample> {
        let mut out = Vec::with_capacity(self.points.len());
        for (i, pt) in self.points.iter().enumerate() {
            let t = if index { i as f64 } else { pt.ms as f64 };
            let v = c.value(pt);
            out.push((t, v.is_finite().then_some(v)));
        }
        out
    }

    pub fn tracks(&self) -> impl Iterator<Item = &Self> {
        std::iter::once(self).chain(&self.extra)
    }
    pub fn track(&self, id: u16) -> &Self {
        self.tracks().find(|t| t.id == id).unwrap_or(self)
    }
    pub fn setup(&mut self) {
        let mut channels = std::mem::take(&mut self.view.channels);
        for t in self.tracks() {
            for (col, name) in t.labels.iter().enumerate() {
                if channels.iter().any(|c| c.id == t.id && c.col == col) {
                    continue;
                }
                channels.push(Channel {
                    id: t.id,
                    col,
                    name: name.clone(),
                    unit: String::new(),
                    scale: 1.,
                    offset: 0.,
                    color: channels.len() % 8,
                    visible: channels.len() < 8,
                });
            }
        }
        if !channels.iter().any(|c| c.visible)
            && let Some(first) = channels.first_mut()
        {
            first.visible = true;
        }
        self.view.channels = channels;
    }
    pub fn merge(&mut self, mut other: Self) {
        let id = other.id;
        if self.id == id {
            std::mem::swap(&mut self.extra, &mut other.extra);
            std::mem::swap(&mut self.view, &mut other.view);
            *self = other;
        } else if let Some(t) = self.extra.iter_mut().find(|t| t.id == id) {
            *t = other
        } else if self.extra.len() < 7 {
            self.extra.push(other)
        } else {
            self.notice = "最多同时观察 8 个 ID".into();
            return;
        }
        let count = self.track(id).labels.len();
        self.view.channels.retain(|c| c.id != id || c.col < count);
        self.setup();
        self.view.selected = self
            .view
            .channels
            .iter()
            .position(|c| c.id == id)
            .unwrap_or(0);
        self.view.page = 0;
        self.view.folded = false;
        self.view.edit.clear();
        self.view.error.clear();
    }
    pub fn extent(&self) -> (f64, f64, bool) {
        let mut lo = i64::MAX;
        let mut hi = i64::MIN;
        let mut count = 1;
        for t in self.tracks() {
            if let (Some(a), Some(b)) = (t.points.front(), t.points.back()) {
                lo = lo.min(a.ms);
                hi = hi.max(b.ms);
                count = count.max(t.points.len());
            }
        }
        if hi <= lo {
            (0., (count - 1).max(1) as f64, true)
        } else {
            (lo as f64, hi as f64, false)
        }
    }
    pub fn window(&self) -> (f64, f64, bool) {
        let (lo, hi, index) = self.extent();
        let (a, b) = self
            .view
            .range
            .filter(|(a, b)| *b >= lo && *a <= hi)
            .unwrap_or((lo, hi));
        (a, b, index)
    }
    pub fn plot_limits(&self, c: &Channel, a: f64, b: f64, index: bool) -> Extrema {
        let (mut i, end) = if index {
            let start = (a.ceil().max(0.) as usize).min(self.points.len());
            let stop = if b < 0. { 0 } else { (b.floor() as usize).saturating_add(1) };
            (start, stop.min(self.points.len()))
        } else {
            (self.points.partition_point(|pt| (pt.ms as f64) < a),
             self.points.partition_point(|pt| (pt.ms as f64) <= b))
        };
        let mut limits = self.limits.borrow_mut();
        let cache = &mut limits[c.col];
        let transform = (c.scale.to_bits(), c.offset.to_bits());
        if cache.transform != transform {
            cache.transform = transform;
            cache.blocks.clear();
            cache.last = None;
        }
        if let Some((rev, first, last, result)) = cache.last
            && (rev, first, last) == (self.revision, i, end)
        {
            return result;
        }
        let first = i;
        let base = self.revision.wrapping_sub(self.points.len() as u64);
        let scan = |start, stop| {
            let mut bounds = EMPTY;
            for point in self.points.range(start..stop) {
                let y = c.value(point);
                if y.is_finite() {
                    bounds.0 = bounds.0.min(y);
                    bounds.1 = bounds.1.max(y);
                }
            }
            bounds
        };
        let mut result = EMPTY;
        while i < end {
            let serial = base.wrapping_add(i as u64);
            let offset = serial as usize % PLOT_BLOCK;
            let stop = (i + PLOT_BLOCK - offset).min(end);
            let bounds = if stop - i == PLOT_BLOCK {
                let block = serial / PLOT_BLOCK as u64;
                let slot = block as usize % (LIMIT / PLOT_BLOCK);
                if cache.blocks.len() <= slot {
                    cache.blocks.resize(slot + 1, None);
                }
                match cache.blocks[slot] {
                    Some((key, bounds)) if key == block => bounds,
                    _ => {
                        let bounds = scan(i, stop);
                        cache.blocks[slot] = Some((block, bounds));
                        bounds
                    }
                }
            } else {
                scan(i, stop)
            };
            result.0 = result.0.min(bounds.0);
            result.1 = result.1.max(bounds.1);
            i = stop;
        }
        cache.last = Some((self.revision, first, end, result));
        result
    }

    pub fn time(&self, i: usize, index: bool) -> f64 {
        if index {
            i as f64
        } else {
            self.points[i].ms as f64
        }
    }
    pub fn nearest(&self, x: f64, index: bool) -> Option<usize> {
        if self.points.is_empty() || !x.is_finite() {
            return None;
        }
        if index {
            return Some((x.round().max(0.) as usize).min(self.points.len() - 1));
        }
        // Match `argus_gpui_logic::waveform::nearest` (0eb0c69d): at equal timestamps
        // the last observation wins from either side, stopping at any explicit gap.
        // Equidistant ties between distinct timestamps prefer the earlier sample.
        let split = self.points.partition_point(|p| (p.ms as f64) <= x);
        let a = split.checked_sub(1);
        let b = (split < self.points.len()).then_some(split);
        let pick = match (a, b) {
            (Some(ia), Some(ib)) => {
                if self.points[ib].gap {
                    return (self.points[ia].ms as f64 == x).then_some(ia);
                }
                let da = (x - self.points[ia].ms as f64).abs();
                let db = (self.points[ib].ms as f64 - x).abs();
                if da <= db {
                    return Some(ia);
                }
                ib
            }
            (Some(ia), None) => return Some(ia),
            (None, Some(ib)) => ib,
            (None, None) => return None,
        };
        let ts = self.points[pick].ms;
        let mut last = pick;
        for j in pick + 1..self.points.len() {
            if self.points[j].ms != ts {
                break;
            }
            if self.points[j].gap {
                return None;
            }
            last = j;
        }
        Some(last)
    }
    pub fn adjust(&mut self, start: f64, width: f64) {
        let (lo, hi, _) = self.extent();
        let width = width.clamp(1., hi - lo);
        let left = start.max(lo).min(hi - width);
        self.view.range = Some((left, left + width));
    }
    pub fn highlight(&mut self, records: std::ops::Range<usize>) {
        let found = self.tracks().find_map(|t| {
            let i = t.points.partition_point(|p| p.row < records.start);
            t.points
                .get(i)
                .filter(|p| records.contains(&p.row))
                .map(|p| (t.id, p.row, p.element, i, p.ms))
        });
        if let Some((id, row, el, i, ms)) = found {
            self.cursor = Some((row, el));
            self.notice.clear();
            if self.view.edit.is_empty()
                && let Some(j) = self
                    .view
                    .channels
                    .iter()
                    .position(|c| c.id == id && c.visible)
            {
                self.view.selected = j;
            }
            let (a, b, index) = self.window();
            let x = if index { i as f64 } else { ms as f64 };
            if x < a || x > b {
                self.adjust(x - (b - a) / 2., b - a)
            }
        }
    }
}

impl Scope {
    pub fn remove(&mut self, id: u16) {
        if self.id == id && !self.extra.is_empty() {
            let mut next = self.extra.remove(0);
            next.extra = std::mem::take(&mut self.extra);
            next.view = std::mem::take(&mut self.view);
            *self = next;
        } else {
            self.extra.retain(|t| t.id != id)
        }
        self.view.channels.retain(|c| c.id != id);
        self.view.selected = 0;
        self.view.edit.clear();
        if !self.view.channels.iter().any(|c| c.visible)
            && let Some(c) = self.view.channels.first_mut()
        {
            c.visible = true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p1_1_equal_ms_nearest_matches_waveform_and_revision_advances() {
        let dict = trice_protocol::Dictionary::parse(
            String::new(),
            br#"{"1":{"Type":"TRICE32_1","Strg":"v=%d"}}"#,
            b"{}",
        )
        .unwrap();
        let mut s = Scope::new(&dict, 1, 0).unwrap();
        let rev0 = s.revision;
        s.accept(0, 99, &[10.0], true);
        s.accept(1, 100, &[20.0], true);
        s.accept(2, 100, &[30.0], true);
        s.accept(3, 100, &[40.0], true);
        s.interrupt();
        s.accept(4, 200, &[50.0], true);
        assert!(s.revision > rev0 + 4);
        s.setup();
        let ch = &s.view.channels[0];
        let raw = s.raw_samples(ch, false);
        // Approaching duplicate timestamp 100ms from the left (99.9ms) or exact (100ms)
        // must both pick the last observation (40.0), matching Argus 0eb0c69d.
        for at in [99.9, 100.0] {
            let idx = s.nearest(at, false).unwrap();
            assert_eq!(ch.value(&s.points[idx]), 40.0, "at={at}");
            assert_eq!(
                crate::desktop::waveform::nearest(&raw, at),
                Some((100.0, 40.0)),
                "waveform at={at}"
            );
        }
        // Equidistant tie 99.5ms prefers earlier timestamp (99ms -> 10.0).
        let idx = s.nearest(99.5, false).unwrap();
        assert_eq!(ch.value(&s.points[idx]), 10.0);
        // Any cursor strictly inside the post-interrupt discontinuity (100ms, 200ms) returns None,
        // while exact endpoints (100ms and 200ms) remain readable without crossing the gap.
        assert_eq!(s.nearest(120.0, false), None);
        assert_eq!(s.nearest(180.0, false), None);
        assert_eq!(s.nearest(f64::NAN, false), None);
        assert_eq!(ch.value(&s.points[s.nearest(200.0, false).unwrap()]), 50.0);
        // Zero-allocation Scope::measure matches waveform::measure over raw_samples.
        let m = crate::desktop::waveform::measure(&raw, 99.0, 200.0).unwrap();
        let m_direct = s.measure(ch, 99.0, 200.0, false).unwrap();
        assert_eq!(m.valid, 5);
        assert_eq!(m.missing, 0);
        assert_eq!(m_direct, m);
        assert_eq!(s.measure(ch, 200.0, 99.0, false), Some(m));
    }

    #[test]
    fn paged_points_cow_shares_full_pages_and_preserves_ring_order() {
        let mut pages = PointPages::default();
        let make = |i: usize| Point {
            row: i,
            element: 0,
            ms: i as i64,
            data: [i as f64; 8],
            gap: false,
        };
        for i in 0..(POINT_PAGE + 32) {
            pages.push_back(make(i));
        }
        let snap = pages.clone();
        assert_eq!(snap.identity(), pages.identity());
        // Appending while snapshot is alive must copy only the tail page, keeping page 0 shared.
        pages.push_back(make(POINT_PAGE + 32));
        assert_eq!(snap.identity(), pages.identity());
        assert_eq!(snap.len(), POINT_PAGE + 32);
        assert_eq!(pages.len(), POINT_PAGE + 33);
        assert_eq!(pages.partition_point(|p| p.ms < 1024), 1024);
        // Popping across a page boundary advances head cleanly without breaking indexing.
        for _ in 0..(POINT_PAGE + 5) {
            pages.pop_front();
        }
        assert_eq!(pages.len(), 28);
        assert_eq!(pages.front().unwrap().row, POINT_PAGE + 5);
        assert_eq!(pages.back().unwrap().row, POINT_PAGE + 32);
        assert_eq!(pages[0].row, POINT_PAGE + 5);
        assert_eq!(pages[27].row, POINT_PAGE + 32);
    }
}

//! Desktop projections keep source row numbers and source byte ranges, never formatted logs.
use super::*;
use regex::bytes::{Regex, RegexBuilder};
use std::ops::Range;

#[derive(Clone, Default, PartialEq)]
pub(super) struct Criteria {
    pub direction: usize,
    pub patterns: Vec<String>,
    pub sensitive: bool,
    pub regex: bool,
    pub any: bool,
    pub invert: bool,
    pub recent: usize,
    pub future: bool,
}
impl Criteria {
    pub fn validate(&self, len: usize) -> Result<(), String> {
        Filter::new(self.clone(), len).map(|_| ())
    }
    pub fn all() -> Self {
        Self {
            sensitive: true,
            future: true,
            ..Default::default()
        }
    }
}
#[derive(Clone)]
struct Filter {
    codec: u8,
    criteria: Criteria,
    expressions: Vec<Regex>,
    range: Range<usize>,
}
fn expression(text: &str, regex: bool, sensitive: bool) -> Result<Regex, String> {
    if text.len() > 1024 {
        return Err("最多 1024 字节".into());
    }
    let pattern = if regex {
        text.to_owned()
    } else {
        regex::escape(text)
    };
    RegexBuilder::new(&pattern)
        .size_limit(1 << 20)
        .case_insensitive(!sensitive)
        .build()
        .map_err(|_| "正则无效或过于复杂".into())
}
impl Filter {
    fn new(c: Criteria, len: usize) -> Result<Self, String> {
        let expressions = c
            .patterns
            .iter()
            .filter(|x| !x.is_empty())
            .map(|q| expression(q, c.regex, c.sensitive))
            .collect::<Result<Vec<_>, _>>()?;
        let first = match c.recent {
            1 => len.saturating_sub(100),
            2 => len.saturating_sub(1000),
            3 => len,
            _ => 0,
        };
        let end = if c.future { usize::MAX } else { len };
        if first == len && !c.future {
            return Err("请选择历史或后续数据".into());
        }
        Ok(Self {
            codec: 0,
            criteria: c,
            expressions,
            range: first..end,
        })
    }
    fn accepts_at(&self, doc: &Document, i: usize, tx: bool, original: usize,
                  index: Option<&ansi::Index>) -> bool {
        let c = &self.criteria;
        if !self.range.contains(&original)
            || (c.direction != 0 && c.direction != if tx { 2 } else { 1 })
        {
            return false;
        }
        if self.expressions.is_empty() {
            return true;
        }
        let raw = doc.row(i);
        let text = codec::strip(&raw, index, doc.start(i));
        let data = if self.codec == 0 {
            text
        } else {
            std::borrow::Cow::Owned(super::codec::decode(&text, self.codec).into_bytes())
        };
        let yes = if c.any {
            self.expressions.iter().any(|re| re.is_match(&data))
        } else {
            self.expressions.iter().all(|re| re.is_match(&data))
        };
        yes != c.invert
    }
}
#[derive(Clone)]
pub(super) struct View {
    pub title: String,
    pub criteria: Criteria,
    pub draft: Criteria,
    pub mode: Mode,
    pub anchor: usize,
    pub selection: selection::Anchor,
}
impl View {
    pub fn new(title: &str, criteria: Criteria, mode: Mode) -> Self {
        Self {
            title: title.to_string(),
            draft: criteria.clone(),
            criteria,
            mode,
            anchor: 0,
            selection: Default::default(),
        }
    }
}
pub(super) struct Sample {
    pub row: usize,
    pub fields: [String; 4],
}
impl Sample {
    pub fn parse(row: usize, raw: &[u8]) -> Option<Self> {
        let line = std::str::from_utf8(raw).ok()?.strip_prefix("[ADC]")?;
        let mut fields = std::array::from_fn(|_| String::new());
        for (i, key) in ["VBUS=", "IBUS=", "TEMP=", "seq="].iter().enumerate() {
            let v = line.split_once(key)?.1.split_ascii_whitespace().next()?;
            if !v.parse::<f64>().ok()?.is_finite() {
                return None;
            }
            fields[i] = v.into()
        }
        Some(Self { row, fields })
    }
}
pub(super) struct Analysis {
    pub grids: [super::ui::Widths; 2],
    pub delta: bool,
    pub columns: [bool; 4],
    pub pan: scroll::Pan,
    pub colors: bool,
    pub tx_latency: bool,
    pub tx_timeout_ms: u64,
    pub bookmarks: std::collections::BTreeSet<usize>,
    pub hits: Vec<Range<usize>>,
    pub watch_marks: Vec<Range<usize>>,
    pub progress: Option<Arc<std::sync::atomic::AtomicUsize>>,
    pub current: usize,
    pub case: bool,
    pub regex: bool,
    pub big: bool,
    pub criteria: Criteria,
    pub interval: Option<monitor::Bucket>,
    filter: Option<Filter>,
    pub index: Arc<Vec<usize>>,
    pub longest: Option<usize>,
    pub views: Vec<View>,
    pub active: usize,
    pub split: bool,
    pub linked: bool,
    pub selected: Option<usize>,
    pub table_selected: Option<usize>,
    pub samples: Vec<Sample>,
    pub table: UniformListScrollHandle,
    pub fields: [bool; 4],
    pub filter_token: Arc<AtomicBool>,
    pub applying: bool,
    pub refresh_query: bool,
    pub custom: Vec<(String, usize)>,
    pub byte_origin: usize,
    pub width: f32,
    pub hex_columns: usize,
    pub message: String,
}
impl Default for Analysis {
    fn default() -> Self {
        let start = Criteria::all();
        let mut rx = start.clone();
        rx.direction = 1;
        let mut err = start.clone();
        err.regex = true;
        err.patterns.push("ERR|WARN|FAIL|timeout".into());
        Self {
            grids: Default::default(),
            delta: true,
            columns: [true, true, true, false],
            pan: scroll::Pan::default(),
            colors: true,
            tx_latency: false,
            tx_timeout_ms: 500,
            bookmarks: Default::default(),
            hits: vec![],
            watch_marks: vec![],
            progress: None,
            current: 0,
            case: false,
            regex: false,
            big: false,
            criteria: start.clone(),
            interval: None,
            filter: None,
            index: Default::default(),
            longest: None,
            views: vec![
                View::new("全部日志", start.clone(), Mode::B),
                View::new("HEX", start, Mode::Hex),
                View::new("仅接收", rx, Mode::B),
                View::new("异常日志", err, Mode::B),
            ],
            active: 0,
            split: false,
            linked: true,
            selected: None,
            table_selected: None,
            samples: vec![],
            table: UniformListScrollHandle::new(),
            fields: [true; 4],
            filter_token: Arc::default(),
            applying: false,
            refresh_query: false,
            custom: vec![],
            byte_origin: 0,
            width: 1392.,
            hex_columns: 16,
            message: String::new(),
        }
    }
}
impl Drop for Analysis {
    fn drop(&mut self) {
        self.filter_token.store(true, Ordering::Release)
    }
}
impl Analysis {
    pub(super) fn roll(&mut self, removed: usize, doc: &Document) {
        self.filter_token.store(true, Ordering::Release);
        self.applying = false;
        if let Some(f) = &mut self.filter {
            f.range.start = f.range.start.saturating_sub(removed);
            if f.range.end != usize::MAX {
                f.range.end = f.range.end.saturating_sub(removed);
            }
        }
        self.bookmarks = self
            .bookmarks
            .iter()
            .filter_map(|i| i.checked_sub(removed))
            .collect();
        let ids = Arc::make_mut(&mut self.index);
        ids.retain_mut(|i| {
            if *i < removed {
                return false;
            }
            *i -= removed;
            true
        });
        self.longest = ids
            .iter()
            .enumerate()
            .max_by_key(|(_, i)| doc.row_range(**i).len())
            .map(|(n, _)| n);
        self.samples.retain_mut(|s| {
            if s.row < removed {
                return false;
            }
            s.row -= removed;
            true
        });
        self.selected = None;
        self.table_selected = None;
        self.byte_origin = 0;
        for v in &mut self.views {
            v.anchor = 0;
            v.selection = Default::default();
        }
    }
    pub(super) fn reset_rows(&mut self) {
        self.interval = None;
        self.filter_token.store(true, Ordering::Release);
        self.applying = false;
        self.bookmarks.clear();
        self.samples.clear();
        self.selected = None;
        self.table_selected = None;
        self.message.clear();
        self.byte_origin = 0;
        self.pan.set(0.);
        self.index = Arc::default();
        self.longest = None;
        self.table = UniformListScrollHandle::new();
        for v in &mut self.views {
            v.anchor = 0;
            v.selection = Default::default();
        }
        if let Some(f) = &mut self.filter {
            f.range = 0..if f.criteria.future { usize::MAX } else { 0 };
        }
    }
    pub(super) fn accepts_pending(
        &self,
        doc: &Document,
        i: usize,
        tx: bool,
        removed: usize,
        index: Option<&ansi::Index>,
    ) -> bool {
        let Some(f) = &self.filter else { return true };
        f.accepts_at(doc, i, tx, i + removed, index)
    }
    pub fn mapped(&self) -> bool {
        self.filter.is_some()
    }
    pub fn source(&self, i: usize) -> usize {
        if self.mapped() {
            self.index.get(i).copied().unwrap_or(usize::MAX)
        } else {
            i
        }
    }
    pub fn visible(&self, i: usize) -> Option<usize> {
        if self.mapped() {
            self.index.binary_search(&i).ok()
        } else {
            Some(i)
        }
    }
    pub fn extend(&mut self, doc: &Document, i: usize, tx: bool, index: Option<&ansi::Index>) {
        if let Some(f) = &self.filter
            && f.accepts_at(doc, i, tx, i, index)
        {
            let ids = Arc::make_mut(&mut self.index);
            if self
                .longest
                .is_none_or(|n| doc.row_range(ids[n]).len() < doc.row_range(i).len())
            {
                self.longest = Some(ids.len())
            }
            ids.push(i)
        }
    }
    pub fn hit(&self) -> Option<Range<usize>> {
        self.hits.get(self.current).cloned()
    }
    pub fn matching(&self, start: usize, end: usize) -> impl Iterator<Item = &Range<usize>> {
        let n = self.hits.partition_point(|r| r.end <= start);
        self.hits[n..]
            .iter()
            .take_while(move |r| r.start < end)
            .filter(|r| {
                !self
                    .watch_marks
                    .iter()
                    .any(|w| w.start < r.end && w.end > r.start)
            })
            .chain(
                self.watch_marks
                    .iter()
                    .filter(move |r| r.start < end && r.end > start),
            )
    }
}
impl Lab {
    pub(super) fn analysis(&self) -> &Analysis {
        &self.sim().analysis
    }
    pub(super) fn analysis_mut(&mut self) -> &mut Analysis {
        &mut self.sim_mut().analysis
    }
    pub(crate) fn displayed(&self) -> usize {
        if self.filtered() {
            self.analysis().index.len()
        } else {
            self.doc.lines()
        }
    }
    pub(crate) fn filtered(&self) -> bool {
        self.mode != Mode::Hex && self.simulation.is_some() && self.analysis().mapped()
    }
    pub(crate) fn source(&self, i: usize) -> usize {
        if self.filtered() {
            self.analysis().source(i)
        } else {
            i
        }
    }
    pub(crate) fn visible(&self, i: usize) -> Option<usize> {
        if self.filtered() {
            self.analysis().visible(i)
        } else {
            Some(i)
        }
    }
    pub(crate) fn projected(&self) -> Option<Arc<Vec<usize>>> {
        self.filtered().then(|| self.analysis().index.clone())
    }
    pub(crate) fn longest_visible(&self) -> Option<usize> {
        if self.filtered() {
            self.analysis().longest
        } else {
            self.doc.longest_row()
        }
    }
    pub(super) fn clear_results(&mut self) {
        self.analysis_mut().refresh_query = false;
        self.cancel_search();
        self.analysis_mut().hits.clear();
        self.analysis_mut().watch_marks.clear();
        self.analysis_mut().progress = None;
        self.query_text.clear();
        self.status.clear();
        self.found = None
    }
    pub(super) fn leave_interval(&mut self, cx: &mut Context<Self>) {
        if self.analysis_mut().interval.take().is_some() {
            let a = self.analysis();
            let c = a.views[a.active].criteria.clone();
            self.project(c, cx);
        }
    }
    pub(super) fn show_interval(&mut self, b: monitor::Bucket, cx: &mut Context<Self>) {
        if self.mode == Mode::Hex || self.analysis().applying {
            return;
        }
        if let Err(reason) = self.sim().monitor.rows_in(b, self.sim().row_count()) {
            self.sim_mut().monitor.hint = reason.into();
            cx.notify();
            return;
        }
        self.absorb_pending();
        self.freeze();
        self.analysis_mut().interval = Some(b);
        let c = self.analysis().criteria.clone();
        self.project(c, cx);
    }
    pub(super) fn project(&mut self, c: Criteria, cx: &mut Context<Self>) {
        let Ok(mut filter) = Filter::new(c.clone(), self.doc.lines()) else {
            self.status = "规则无效，请检查正则或范围".into();
            cx.notify();
            return;
        };
        filter.codec = self.sim().codec;
        if let Some(b) = self.analysis().interval {
            let rows = self
                .sim()
                .monitor
                .rows_in(b, self.doc.lines())
                .unwrap_or(0..0);
            filter.range = filter.range.start.max(rows.start)..filter.range.end.min(rows.end);
        }
        let refresh = !self.query_text.is_empty() || self.analysis().refresh_query;
        self.clear_results();
        self.analysis_mut().refresh_query = refresh;
        self.analysis().filter_token.store(true, Ordering::Release);
        let token = Arc::new(AtomicBool::new(false));
        self.analysis_mut().filter_token = token.clone();
        if c == Criteria::all() && self.analysis().interval.is_none() {
            self.install(None, vec![], 0, None, cx);
            return;
        }
        self.analysis_mut().applying = true;
        let doc = self.doc.clone();
        let end = filter.range.end.min(doc.lines());
        let start = filter.range.start.min(end);
        let tx = self.sim().directions(start..end);
        let index = self.sim().text_index().cloned();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut ids = vec![];
                    let mut longest = None;
                    let mut max = 0;
                    for (i, dir) in (start..end).zip(tx) {
                        if token.load(Ordering::Acquire) {
                            return None;
                        }
                        if filter.accepts_at(&doc, i, dir, i, index.as_deref()) {
                            let n = doc.row_range(i).len();
                            if n > max || longest.is_none() {
                                max = n;
                                longest = Some(ids.len())
                            }
                            ids.push(i)
                        }
                    }
                    Some((ids, doc.lines(), longest, filter, token))
                })
                .await;
            if let Some((ids, n, longest, f, token)) = result {
                let _ = weak.update(cx, |l, cx| {
                    if !token.load(Ordering::Acquire) {
                        l.install(Some(f), ids, n, longest, cx)
                    }
                });
            }
        })
        .detach()
    }
    fn install(
        &mut self,
        f: Option<Filter>,
        ids: Vec<usize>,
        n: usize,
        longest: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let a = self.analysis_mut();
        a.applying = false;
        a.criteria = f
            .as_ref()
            .map_or_else(Criteria::all, |f| f.criteria.clone());
        a.filter = f;
        a.longest = longest;
        a.index = Arc::new(ids);
        if self.analysis().mapped() {
            let doc = self.doc.clone();
            let index = self.sim().text_index().cloned();
            for i in n..doc.lines() {
                let tx = self.sim().tx_at(i);
                self.analysis_mut().extend(&doc, i, tx, index.as_deref())
            }
        }
        self.selection = if self.analysis().interval.is_some() {
            Default::default()
        } else {
            self.analysis().views[self.analysis().active]
                .selection
                .clone()
        };
        let refresh = self.analysis().refresh_query || !self.query_text.is_empty();
        self.cancel_log_glides();
        self.clear_results();
        if self.mode == Mode::Flow {
            self.flow.reset(self.displayed());
        }
        self.wrap = Default::default();
        self.uniform = scroll::new_isolated_uniform();
        if self.sim().live() {
            self.publish()
        } else if self.displayed() > 0 {
            let anchor = if self.analysis().interval.is_some() {
                0
            } else {
                self.analysis().views[self.analysis().active].anchor
            };
            let row = self.doc.row_at(anchor).unwrap_or(0);
            let pos = if self.filtered() {
                self.analysis()
                    .index
                    .partition_point(|&i| i < row)
                    .min(self.displayed() - 1)
            } else if self.mode == Mode::Hex {
                anchor / self.hex_stride()
            } else {
                row
            };
            self.jump(pos, cx)
        }
        if refresh {
            self.lookup(false, true, cx)
        }
        cx.notify()
    }
    pub(crate) fn link(&mut self, row: usize, from_table: bool, cx: &mut Context<Self>) {
        if from_table {
            self.freeze();
        }
        let ix = if !self.sim().sample_mode {
            Ok(row)
        } else {
            self.analysis()
                .samples
                .binary_search_by_key(&row, |a| a.row)
        };
        let a = self.analysis_mut();
        if !from_table || a.linked {
            a.selected = Some(row);
        }
        if from_table || a.linked {
            a.table_selected = Some(row);
        }
        a.message.clear();
        if a.linked {
            if from_table {
                if self.visible(row).is_some() {
                    let byte = self.doc.start(row);
                    if self.mode == Mode::Hex {
                        self.selection.origin = byte;
                        self.selection.end = self.doc.row_range(row).end;
                        self.analysis_mut().byte_origin = byte;
                    }
                    self.seek(byte, cx)
                } else {
                    self.analysis_mut().message = "当前过滤条件已隐藏该行".into()
                }
            } else if let Ok(ix) = ix {
                a.table.scroll_to_item(ix, ScrollStrategy::Center)
            } else {
                a.message = "该行没有对应采样".into()
            }
        }
        cx.notify();
    }
    fn locate_hit(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.analysis().hit() else {
            return;
        };
        self.selection = Default::default();
        if self.mode == Mode::Hex {
            self.analysis_mut().byte_origin = hit.start;
            self.selection.start(hit.start, false);
            self.selection.end = hit.end;
            self.selection.dragging = false;
        }
        let i = self.doc.row_at(hit.start).unwrap_or(0);
        self.found = Some(i);
        if self.analysis().split && self.analysis().linked {
            self.link(i, false, cx);
        }
        if self.mode == Mode::Hex {
            self.scroll_to_row(hit.start / self.hex_stride(), ScrollStrategy::Center, true, cx)
        } else if self.mode == Mode::B && self.doc.row_range(i).len() < 80 {
            self.scroll_to_row(self.visible(i).unwrap_or(0), ScrollStrategy::Center, true, cx)
        } else {
            self.seek(hit.start, cx)
        }
        cx.notify()
    }
    pub(super) fn lookup(&mut self, back: bool, restart: bool, cx: &mut Context<Self>) {
        self.freeze();
        let query = self.query.read(cx).value().to_string();
        if !restart && query == self.query_text && !self.analysis().hits.is_empty() {
            let a = self.analysis_mut();
            let n = a.hits.len();
            a.current = (a.current + if back { n - 1 } else { 1 }) % n;
            self.locate_hit(cx);
            return;
        }
        self.clear_results();
        cx.notify();
        if query.is_empty() {
            return;
        }
        let hex = self.mode == Mode::Hex;
        let hex_len = if hex {
            match super::payload(&query, true, 3) {
                Ok(b) => b.len(),
                Err(e) => {
                    self.status = e;
                    return;
                }
            }
        } else {
            0
        };
        let re = if hex {
            match super::payload(&query, true, 3) {
                Ok(b) => {
                    RegexBuilder::new(&b.iter().map(|x| format!("\\x{x:02X}")).collect::<String>())
                        .unicode(false)
                        .build()
                        .map_err(|_| "字节序列过长".to_owned())
                }
                Err(e) => Err(e),
            }
        } else {
            expression(&query, self.analysis().regex, self.analysis().case)
        };
        let re = match re {
            Ok(re) => re,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let codec = self.sim().codec;
        let index = self.sim().text_index().cloned();
        self.query_text = query;
        let doc = self.doc.clone();
        let ids = self.projected();
        let n = self.displayed();
        let token = self.generation;
        self.cancelled = Arc::default();
        let cancel = self.cancelled.clone();
        let progress = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        self.analysis_mut().progress = Some(progress.clone());
        self.status.clear();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut hits = vec![];
                    if hex {
                        // Stream 256 KiB sliding windows so 16 MiB documents never copy
                        // into one contiguous Vec and cancellation stays responsive on 0 hits.
                        const CHUNK: usize = 256 * 1024;
                        let total = doc.byte_len();
                        let overlap = hex_len.saturating_sub(1);
                        let mut offset = 0usize;
                        let mut next_allowed = 0usize;
                        while offset < total {
                            if cancel.load(Ordering::Acquire) {
                                return None;
                            }
                            progress.store(offset * 100 / total.max(1), Ordering::Relaxed);
                            let limit = (offset + CHUNK).min(total);
                            let win_end = (limit + overlap).min(total);
                            let bytes = doc.slice(offset..win_end);
                            for m in re.find_iter(bytes.as_ref()) {
                                if cancel.load(Ordering::Acquire) {
                                    return None;
                                }
                                let abs_start = offset + m.start();
                                let abs_end = offset + m.end();
                                if abs_start < next_allowed {
                                    continue;
                                }
                                if abs_start >= limit {
                                    break;
                                }
                                if !m.is_empty() {
                                    hits.push(abs_start..abs_end);
                                    next_allowed = abs_end;
                                    if hits.len() == 100_000 {
                                        return Some(hits);
                                    }
                                }
                            }
                            offset = next_allowed.max(limit);
                        }
                        return Some(hits);
                    }
                    for j in 0..n {
                        if cancel.load(Ordering::Acquire) {
                            return None;
                        }
                        if j % 256 == 0 {
                            progress.store(j * 100 / n.max(1), Ordering::Relaxed);
                        }
                        let range = doc.row_range(ids.as_ref().map_or(j, |a| a[j]));
                        let bytes = doc.slice(range.clone());
                        let decoded;
                        let (bytes, map) = if codec != 0 || index.is_some() {
                            let (s, m) = super::codec::Map::log(&bytes, codec, false, index.as_deref(), range.start, false);
                            decoded = s;
                            (decoded.as_bytes(), m)
                        } else {
                            (bytes.as_ref(), super::codec::Map::default())
                        };
                        for m in re.find_iter(bytes) {
                            if cancel.load(Ordering::Acquire) {
                                return None;
                            }
                            if !m.is_empty() {
                                hits.push(
                                    range.start + map.raw(m.start())
                                        ..range.start + map.raw_end(m.end()),
                                )
                            }
                            if hits.len() == 100_000 {
                                return Some(hits);
                            }
                        }
                    }
                    Some(hits)
                })
                .await;
            if let Some(hits) = result {
                let _ = weak.update(cx, |l, cx| {
                    if token != l.generation {
                        return;
                    }
                    if l.query.read(cx).value().as_ref() != l.query_text {
                        l.clear_results();
                        cx.notify();
                        return;
                    }
                    l.analysis_mut().progress = None;
                    l.status = if hits.is_empty() {
                        "无匹配"
                    } else if hits.len() == 100_000 {
                        "仅前 10 万处"
                    } else {
                        ""
                    }
                    .into();
                    let a = l.analysis_mut();
                    a.current = if back {
                        hits.len().saturating_sub(1)
                    } else {
                        0
                    };
                    a.hits = hits;
                    l.locate_hit(cx);
                    cx.notify()
                });
            }
        })
        .detach()
    }
}

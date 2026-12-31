use super::*;
use serial_core::numeric::History;
use serial_core::numeric::{self, Mapping, Sample, Series};

pub struct Field {
    pub group: String,
    pub enabled: bool,
    pub name: Entity<InputState>,
    pub unit: Entity<InputState>,
    pub scale: Entity<InputState>,
    pub offset: Entity<InputState>,
}
impl Field {
    fn new(group: &str, w: &mut Window, cx: &mut Context<Console>) -> Self {
        let (label, unit) = match group {
            "temp" => ("温度", "°C"),
            "volt" => ("电压", "V"),
            "amp" => ("电流", "A"),
            _ => (group, ""),
        };
        Self {
            group: group.into(),
            enabled: true,
            name: practical::field(label, w, cx),
            unit: practical::field(unit, w, cx),
            scale: practical::field("1", w, cx),
            offset: practical::field("0", w, cx),
        }
    }
    pub fn mapping(&self, cx: &App) -> Result<Mapping, String> {
        let name = self.name.read(cx).value().trim().to_string();
        let unit = self.unit.read(cx).value().trim().to_string();
        if name.is_empty() || name.chars().count() > 16 || unit.chars().count() > 8 {
            return Err("名称须为 1–16 字，单位最多 8 字".into());
        }
        let scale = self
            .scale
            .read(cx)
            .value()
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or("倍率须为有限数值")?;
        let raw_off = self.offset.read(cx).value().trim().to_string();
        let offset = if raw_off.is_empty() {
            0.0
        } else {
            raw_off
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or("零偏须为有限数值")?
        };
        Ok(Mapping {
            id: 0,
            group: self.group.clone(),
            name,
            unit,
            scale,
            offset,
        })
    }
}
pub struct Editor {
    pub alternate: String,
    pub pattern: Entity<TextareaState>,
    pub fields: Vec<Field>,
    pub simple: bool,
    pub tx: bool,
    pub result: Option<Result<regex::Regex, String>>,
    pub lines: Vec<String>,
    pub tested: usize,
    pub index: usize,
    revision: u64,
}
impl Editor {
    pub fn mappings(&self, cx: &App) -> Result<Vec<Mapping>, String> {
        let out = self
            .fields
            .iter()
            .filter(|f| f.enabled)
            .map(|f| f.mapping(cx))
            .collect::<Result<Vec<_>, _>>()?;
        if out.is_empty() {
            return Err("至少选择一个捕获组".into());
        }
        Ok(out)
    }
}
impl Console {
    pub(super) fn number_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let pattern = cx.new(|cx| TextareaState::new(w, cx));
        pattern.update(cx, |v, cx| v.set_value(numeric::TEMPLATE, w, cx));
        cx.subscribe_in(&pattern, w, |s, field, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::Change)
                && let Some(i) = s.tabs.iter().position(|t| {
                    t.watch_form
                        .numeric
                        .as_ref()
                        .is_some_and(|d| d.pattern == *field)
                })
            {
                s.preview_numeric(i, w, cx)
            }
        })
        .detach();
        self.tabs[self.active].watch_form.numeric = Some(Editor {
            alternate: "V=".into(),
            pattern,
            simple: false,
            tx: false,
            fields: vec![],
            result: None,
            lines: vec![],
            tested: 0,
            index: 0,
            revision: 0,
        });
        self.preview_numeric(self.active, w, cx)
    }
    pub(super) fn preview_numeric(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[i];
        let Some(d) = tab.watch_form.numeric.as_mut() else {
            return;
        };
        d.revision += 1;
        let rev = d.revision;
        let field = d.pattern.clone();
        d.result = None;
        d.lines.clear();
        d.index = 0;
        let simple = d.simple;
        let text = field.read(cx).value().to_string();
        let log = tab.log.read(cx);
        let codec = log.sim().codec;
        let n = log.doc.lines();
        let rows = (n.saturating_sub(500)..n)
            .rev()
            .filter(|&i| log.sim().tx_at(i) == d.tx)
            .take(100)
            .filter_map(|i| {
                let r = log.doc.row_range(i);
                if r.len() > 8192 {
                    return None;
                }
                numeric::decode(&log.doc.slice(r), codec)
                    .map(|l| l.trim_end_matches(['\r', '\n']).to_owned())
            })
            .collect::<Vec<_>>();
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let (result, lines, tested) = cx
                .background_spawn(async move {
                    let re = numeric::compile(&text, simple);
                    let lines = rows
                        .iter()
                        .filter(|l| re.as_ref().is_ok_and(|r| r.is_match(l)))
                        .cloned()
                        .collect();
                    (re, lines, rows.len())
                })
                .await;
            let _ = weak.update_in(cx, |s, w, cx| {
                let Some(d) = s
                    .tabs
                    .iter_mut()
                    .filter_map(|t| t.watch_form.numeric.as_mut())
                    .find(|d| d.pattern == field && d.revision == rev)
                else {
                    return;
                };
                if let Ok(re) = &result {
                    let mut old = std::mem::take(&mut d.fields);
                    d.fields = re
                        .capture_names()
                        .flatten()
                        .map(|g| {
                            if let Some(j) = old.iter().position(|v| v.group == g) {
                                old.remove(j)
                            } else {
                                Field::new(g, w, cx)
                            }
                        })
                        .collect()
                }
                d.tested = tested;
                d.lines = lines;
                d.result = Some(result);
                cx.notify()
            });
        })
        .detach()
    }
}
pub struct Channel {
    pub source: Arc<str>,
    pub codec:u8,
    pub map: Mapping,
    pub tx: bool,
    pub visible: bool,
}
#[derive(Default, Clone, Copy)]
pub struct Pair {
    pub points: [Option<Sample>; 2],
    pub active: usize,
}
impl Pair {
    pub fn span(self) -> Option<(Instant, Instant)> {
        let [a, b] = self.points;
        let (a, b) = (a?.hit.time, b?.hit.time);
        Some((a.min(b), a.max(b)))
    }
    pub fn hit(self, at: Instant, tolerance: Duration) -> usize {
        if self.points[0].is_none() {
            return 0;
        }
        if self.points[1].is_none() {
            return 1;
        }
        [self.active, 1 - self.active]
            .into_iter()
            .filter_map(|i| Some((i, distance(self.points[i]?.hit.time, at))))
            .filter(|(_, d)| *d <= tolerance)
            .min_by_key(|(_, d)| *d)
            .map_or(self.active, |v| v.0)
    }
}
#[derive(Clone,Copy,Default)]
pub struct ChannelStyle {
    pub format: usize,
    pub shape: usize,
    pub no_fill: bool,
}
// Each request has a distinct allocation, even after deleting the last
// channel and resetting the trend. Weak history identity also distinguishes
// equal-length filtered projections without keeping their samples alive.
pub(super) struct FftRequest {
    channel: u64,
    scope: (Instant, Instant),
    window: serial_core::dsp::WindowKind,
    points: std::sync::Weak<History>,
}

pub struct Trend {
    pub styles: std::collections::HashMap<u64,ChannelStyle>,
    pub independent: bool,
    pub(super) lanes: super::ui::lanes::Layout,
    pub navigator: Option<(Instant, Instant, u8)>,
    pub edit_scale: Option<(u64, [Entity<InputState>; 2])>,
    pub view: Option<(Instant, Instant)>,
    pub capacity: usize,
    pub custom_limit: usize,
    pub edit_limit: Option<Entity<InputState>>,
    pub scales: std::collections::HashMap<u64, (f64, f64)>,
    pub pan: Option<(Instant, (Instant, Instant))>,
    pub channels: Vec<Channel>,
    pub open: bool,
    pub focus: bool,
    pub single: bool,
    pub selected: Option<u64>,
    pub span: usize,
    pub cursor: Option<Sample>,
    pub locked: bool,
    pub pair: Option<Pair>,
    pub range_mode: bool,
    pub range: Option<(Instant, Instant)>,
    pub drag: Option<Instant>,
    pub frozen: Option<Vec<(u64, Series)>>,
    pub delete: Option<u64>,
    pub height: f32,
    pub trigger_open: bool,
    pub trigger_kind: usize,
    pub trigger_channel: Option<u64>,
    pub trigger_inputs: Option<[Entity<InputState>; 3]>,
    pub trigger_note: String,
    pub derived_open: bool,
    pub derived_op: usize,
    pub derived_a: Option<u64>,
    pub derived_b: Option<u64>,
    pub derived_inputs: Option<[Entity<InputState>; 2]>,
    pub derived_note: String,
    pub fft_open: bool,
    pub fft_window: serial_core::dsp::WindowKind,
    pub fft_db: bool,
    fft_request: Option<Arc<FftRequest>>,
    pub fft_busy: bool,
    fft_result: Option<Arc<serial_core::dsp::Spectrum>>,
    pub fft_hover: Option<usize>,
    pub copy_flash: Option<(&'static str, Instant)>,
}
impl Default for Trend {
    fn default() -> Self {
        Self {
            styles:Default::default(),independent:false,
            lanes: Default::default(),
            navigator: None,
            edit_scale: None,
            view: None,
            capacity: 1, // 64 K in ascending ["4 K", "64 K", "128 K", "256 K", "自定义"]
            custom_limit: 0,
            edit_limit: None,
            scales: std::collections::HashMap::new(),
            pan: None,
            channels: Vec::new(),
            open: false,
            focus: false,
            single: false,
            selected: None,
            span: 0,
            cursor: None,
            locked: false,
            pair: None,
            range_mode: false,
            range: None,
            drag: None,
            frozen: None,
            delete: None,
            height: 0.,
            trigger_open: false,
            trigger_kind: 0,
            trigger_channel: None,
            trigger_inputs: None,
            trigger_note: String::new(),
            derived_open: false,
            derived_op: 2, // default A × B
            derived_a: None,
            derived_b: None,
            derived_inputs: None,
            derived_note: String::new(),
            fft_open: false,
            fft_window: serial_core::dsp::WindowKind::Hann,
            fft_db: false,
            fft_request: None,
            fft_busy: false,
            fft_result: None,
            fft_hover: None,
            copy_flash: None,
        }
    }
}
pub const CAPACITY_PRESETS: [usize; 4] = [4096, 65536, 131072, 262144];
pub const CAPACITY_LABELS: [&str; 4] = ["4 K", "64 K", "128 K", "256 K"];

pub fn capacity_limit(index: usize, custom: usize) -> usize {
    if index == 4 {
        custom.clamp(1024, 1_000_000)
    } else {
        CAPACITY_PRESETS.get(index).copied().unwrap_or(65536)
    }
}

pub fn capacity_label(index: usize, custom: usize) -> String {
    if index == 4 {
        format!("{custom} 点")
    } else {
        CAPACITY_LABELS.get(index).copied().unwrap_or("64 K").into()
    }
}

/// Maps normalized horizontal position `[0.0, 1.0]` over the non-DC FFT spectrum
/// (`amplitudes[1..]`) to the original spectrum bin index (`1..=non_dc_len`).
pub fn fft_bin_at_x(x_norm: f32, non_dc_len: usize) -> Option<usize> {
    if non_dc_len == 0 || !x_norm.is_finite() {
        return None;
    }
    let idx = (x_norm.clamp(0.0, 0.999_999) * non_dc_len as f32).floor() as usize;
    Some(1 + idx.min(non_dc_len - 1))
}

impl Trend {
    /// Dismisses any open inline editor/config bar in priority order.
    /// Returns `true` if a bar was dismissed (so `Esc` won't immediately exit focus).
    pub fn dismiss_inline_bars(&mut self) -> bool {
        if self.edit_scale.is_some() {
            self.edit_scale = None;
            return true;
        }
        if self.edit_limit.is_some() {
            self.edit_limit = None;
            return true;
        }
        if self.trigger_open {
            self.trigger_open = false;
            self.trigger_note.clear();
            return true;
        }
        if self.derived_open {
            self.derived_open = false;
            self.derived_note.clear();
            return true;
        }
        false
    }

    pub fn copied_recently(&self, tag: &'static str) -> bool {
        self.copy_flash
            .is_some_and(|(t, at)| t == tag && at.elapsed() < Duration::from_millis(1600))
    }

    pub fn remove(&mut self, id: u64) {
        self.channels.retain(|c| c.map.id != id);
        if self.lanes.solo==Some(id){self.lanes.solo=None}
        if self.lanes.hover==Some(id){self.lanes.hover=None}
        if self.trigger_channel == Some(id) {
            self.trigger_channel = None;
        }
        if self.derived_a == Some(id) {
            self.derived_a = None;
        }
        if self.derived_b == Some(id) {
            self.derived_b = None;
        }
        self.lanes.heights.remove(&id);
        self.delete = None;
        if self.channels.is_empty() {
            *self = Self::default()
        } else if self.selected == Some(id) {
            self.selected = None;
            self.reset()
        }
        if !self.channels.iter().any(|c| c.visible)
            && let Some(c) = self.channels.first_mut()
        {
            c.visible = true;
        }
    }
    pub fn select_marker(&mut self, i: usize) {
        if let Some(pair) = &mut self.pair
            && let Some(pt) = pair.points[i]
        {
            pair.active = i;
            self.cursor = Some(pt);
            self.drag = None
        }
    }
    pub fn clear_markers(&mut self) {
        if self.view.is_none() {
            self.reset();
            return;
        }
        self.range = None;
        self.cursor = None;
        self.drag = None;
        self.pair = self.pair.map(|_| Pair::default());
    }
    pub fn reset(&mut self) {
        self.pair = self.pair.map(|_| Pair::default());
        self.navigator = None;
        self.view = None;
        self.pan = None;
        self.frozen = None;
        self.cursor = None;
        self.range = None;
        self.drag = None;
        self.locked = false;
        self.invalidate_fft();
    }

    pub(super) fn invalidate_fft(&mut self) {
        self.fft_request = None;
        self.fft_busy = false;
        self.fft_result = None;
        self.fft_hover = None;
    }

    pub(super) fn start_fft(
        &mut self,
        channel: u64,
        scope: (Instant, Instant),
        points: &Arc<History>,
    ) -> Arc<FftRequest> {
        self.invalidate_fft();
        let request = Arc::new(FftRequest {
            channel,
            scope,
            window: self.fft_window,
            points: Arc::downgrade(points),
        });
        self.fft_request = Some(request.clone());
        self.fft_busy = true;
        request
    }

    pub(super) fn finish_fft(
        &mut self,
        request: &Arc<FftRequest>,
        result: Option<Arc<serial_core::dsp::Spectrum>>,
    ) -> bool {
        if !self.fft_busy || !self.fft_request.as_ref().is_some_and(|r| Arc::ptr_eq(r, request)) {
            return false;
        }
        self.fft_busy = false;
        self.fft_result = result;
        true
    }
    pub fn active(&self) -> Option<u64> {
        self.selected
            .or_else(|| self.channels.first().map(|c| c.map.id))
    }
    pub fn show(&self, c: &Channel) -> bool {
        if let Some(id)=self.lanes.solo && self.channels.iter().any(|ch|ch.map.id==id) {return c.map.id==id}
        if self.single {
            Some(c.map.id) == self.active()
        } else {
            c.visible
        }
    }
}
pub const SPANS: [u64; 5] = [30, 8, 60, 120, 300];
impl Console {
    pub(super) fn start_trend_demo(&mut self, cx: &mut Context<Self>) {
        let rx = self.tabs[0].log.clone();
        let tx = self.tabs[1].log.clone();
        self.pane = Some(Pane::Stats);
        rx.update(cx, |l, cx| {
            let sim = l.sim_mut();
            sim.monitor.page = 2;
            if let Ok(re) = numeric::compile(numeric::TEMPLATE, false) {
                let fields = [
                    ("volt", "电压", "V"),
                    ("amp", "电流", "A"),
                    ("temp", "温度", "°C"),
                ]
                .into_iter()
                .map(|(g, name, u)| Mapping {
                    id: 0,
                    name: name.into(),
                    group: g.into(),
                    scale: 1.,
                    offset: 0.,
                    unit: u.into(),
                })
                .collect();
                sim.watch.observe(re, false, 0, fields);
                sim.watch.trend.open = true;
            }
            cx.notify()
        });
        cx.spawn(async move |weak, cx| {
            for i in 0..301 {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if !weak
                    .update(cx, |s, cx| {
                        if !s.tabs.iter().any(|t| {
                            t.log == rx && t.serial.kind == ports::Kind::Pair && t.ready(cx)
                        }) {
                            return false;
                        }
                        let Some(t) = s.tabs.iter_mut().find(|t| {
                            t.log == tx
                                && t.serial.kind == ports::Kind::Pair
                                && t.ready(cx)
                                && t.timer.is_none()
                        }) else {
                            return false;
                        };
                        let x = i as f64;
                        let pulse = |center: f64, d: f64| (-(x - center).powi(2) / d).exp();
                        let v = if i == 216 {
                            18.50
                        } else {
                            12. + 0.24 * (x / 11.).sin()
                                + 0.17 * (x / 5.).cos()
                                + 0.045 * (x * 1.7).sin()
                                + 0.39 * pulse(58., 30.)
                                + 6.37 * pulse(216., 1.1)
                                - 0.71 * pulse(220., 6.)
                        };
                        let a = 1.17
                            + 0.28 * (x / 17.).sin()
                            + 0.13 * (x / 4.).cos()
                            + 0.07 * (x / 2.).sin()
                            + 0.032 * (x * 1.5).sin()
                            + 0.41 * pulse(216., 9.);
                        let temp = 35.71
                            + 0.0048 * x
                            + 0.22 * (x / 23.).sin()
                            + 0.064 * (x / 5.).sin()
                            + 0.022 * (x * 0.77).cos();
                        t.queue_sample(
                            format!("T={temp:.2}  V={v:.2}  I={a:.2}  seq={:04}", i + 1),
                            cx,
                        );
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach()
    }
}
pub struct Replay {
    pub channels: Vec<(u64, Series)>,
    pub record: std::rc::Rc<std::cell::Cell<usize>>,
    pub playhead: std::rc::Rc<std::cell::Cell<Instant>>,
    pub bounds: (Instant, Instant),
}

impl watch::Session {
    pub(super) fn measurement_scope(&self) -> Option<(Instant, Instant)> {
        self.trend.pair.and_then(Pair::span).or(self.trend.range).or_else(|| self.window())
    }

    pub(super) fn fft_matches(&self) -> bool {
        let t = &self.trend;
        t.fft_request.as_ref().is_some_and(|r| {
            Some(r.channel) == t.active()
                && r.window == t.fft_window
                && Some(r.scope) == self.measurement_scope()
                && self.series(r.channel).is_some_and(|s| r.points.ptr_eq(&Arc::downgrade(&s.points)))
        })
    }

    pub(super) fn current_fft(&self) -> Option<&Arc<serial_core::dsp::Spectrum>> {
        self.trend.fft_result.as_ref().filter(|_| self.fft_matches())
    }

    pub fn reports(&self) -> &[(u64, Series)] {
        self.trend
            .frozen
            .as_deref()
            .or_else(|| self.replay.as_ref().map(|r| r.channels.as_slice()))
            .or_else(|| self.worker.as_ref().map(|w| w.numeric.as_slice()))
            .unwrap_or_default()
    }
    pub fn series(&self, id: u64) -> Option<&Series> {
        self.reports().iter().find(|v| v.0 == id).map(|v| &v.1)
    }
    pub fn hold(&mut self) {
        if self.replay.is_none() && self.trend.frozen.is_none() {
            self.trend.frozen = Some(self.reports().to_vec())
        }
        self.trend.locked = true
    }
    pub fn end_point(&self) -> Option<Sample> {
        self.trend
            .channels
            .iter()
            .filter(|c| self.trend.show(c))
            .filter_map(|c| self.series(c.map.id)?.points.back().copied())
            .max_by_key(|p| p.hit.time)
    }
    pub fn browse(&mut self, start: Instant, len: Duration) {
        let Some(end) = self.end_point().map(|s| s.hit.time) else {
            return;
        };
        let first = self
            .reports()
            .iter()
            .filter_map(|(_, s)| s.points.front().map(|p| p.hit.time))
            .min()
            .unwrap_or(end);
        let (first, end) = self.replay.as_ref().map_or((first, end), |r| r.bounds);
        let max_span = end
            .saturating_duration_since(first)
            .max(Duration::from_millis(10));
        let len = len.clamp(Duration::from_millis(10), max_span);
        let max_start = end.checked_sub(len).unwrap_or(first).max(first);
        let start = start.max(first).min(max_start);
        if self.trend.range_mode {
            self.trend.range = None;
            self.trend.drag = None;
            self.trend.cursor = None;
        }
        self.hold();
        let view_end = (start + len).min(end.max(start));
        self.trend.view = Some((start, view_end))
    }
    pub fn window(&self) -> Option<(Instant, Instant)> {
        if let Some(v) = self.trend.view {
            return Some(v);
        }
        let span = Duration::from_secs(SPANS[self.trend.span]);
        if let Some(file) = &self.replay {
            let (start, end) = file.bounds;
            let span = span.min(end - start);
            let right = (file.playhead.get() + span / 2).clamp(start + span, end);
            return Some((right - span, right));
        }
        let end = self.end_point()?.hit.time;
        let end = if let Some(c) = self.trend.cursor.filter(|_| {
            self.trend.locked
                && self.trend.pair.is_none()
                && self.trend.range.is_none()
                && self.trend.drag.is_none()
                && self.trend.span == 1
        }) {
            (c.hit.time + span / 2).min(end)
        } else {
            end
        };
        Some((
            end.checked_sub(span).unwrap_or_else(|| {
                self.reports()
                    .iter()
                    .filter_map(|(_, s)| s.points.front().map(|p| p.hit.time))
                    .min()
                    .unwrap_or(end)
            }),
            end,
        ))
    }
    pub fn step_sample(&mut self, forward: bool, step: usize) {
        let Some(id) = self.trend.active() else {
            return;
        };
        let Some(s) = self.series(id) else { return };
        let index = self.trend.cursor.and_then(|c| {
            if self.replay.is_some() {
                let i = s.points.partition_point(|p| p.record < c.record);
                return (i < s.points.len()).then_some(i);
            }
            s.points
                .iter()
                .position(|p| p.hit.end == c.hit.end && p.hit.tx == c.hit.tx)
        });
        let i = match index {
            Some(i) if forward => (i + step).min(s.points.len() - 1),
            Some(i) => i.saturating_sub(step),
            None => s.points.len().saturating_sub(1),
        };
        if let Some(a) = s.points.get(i).copied()
            && self
                .trend
                .range
                .is_none_or(|(lo, hi)| (lo..=hi).contains(&a.hit.time))
        {
            self.hold();
            self.trend.cursor = Some(a);
            if let Some(pair) = &mut self.trend.pair {
                pair.points[pair.active] = Some(a)
            }
        }
    }
}
pub fn nearest(points: &History, t: Instant) -> Option<Sample> {
    let i = points.partition_point(|p| p.hit.time < t);
    [i, i.saturating_sub(1)]
        .into_iter()
        .filter_map(|j| points.get(j))
        .min_by_key(|p| distance(p.hit.time, t))
        .copied()
}
// A single transport read can contain many lines with identical timestamps.
pub fn reasons(mask: u8, csv: bool) -> String {
    [
        (numeric::CONNECT, "重连", "reconnect"),
        (numeric::DISCONNECT, "断开", "disconnect"),
        (numeric::OVERFLOW, "观察溢出", "queue_overflow"),
        (numeric::RX_ERROR, "接收异常", "rx_boundary"),
        (numeric::CLEAR, "清空", "clear"),
        (numeric::INVALID, "数值无效", "invalid_value"),
        (numeric::DECODE, "解码失败", "decode_error"),
        (numeric::UNMATCHED, "未匹配", "no_match"),
    ]
    .into_iter()
    .filter(|(bit, _, _)| mask & bit != 0)
    .map(|(_, label, key)| if csv { key } else { label })
    .collect::<Vec<_>>()
    .join("|")
}
pub fn aligned(points: &History, c: Sample) -> Result<Sample, &'static str> {
    let i = points.partition_point(|p| p.record < c.record);
    if let Some(p) = points
        .get(i)
        .filter(|p| p.record == c.record && p.segment == c.segment)
    {
        return Ok(*p);
    }
    let first = points.front().ok_or("无样本")?;
    let last = points.back().unwrap();
    let time = c.hit.time;
    if time < first.hit.time || time > last.hit.time {
        return Err("范围外");
    }
    let p = nearest(points, time).unwrap();
    // A break before the next record does not invalidate a unique earlier match in this batch.
    if points.get(i).is_some_and(|q| q.gap) && !(p.record < c.record && p.hit.time == time) {
        return Err("数据中断");
    }
    if p.segment != c.segment {
        return Err("连接段不同");
    }
    let j = points.partition_point(|q| q.hit.time < p.hit.time);
    if points.get(j + 1).is_some_and(|q| q.hit.time == p.hit.time) {
        return Err("无法确定");
    }
    if i > 0
        && i < points.len()
        && distance(points[i - 1].hit.time, time) == distance(points[i].hit.time, time)
    {
        return Err("无法确定");
    }
    Ok(p)
}
pub fn offset(c: Sample, p: Sample) -> String {
    if c.record == p.record {
        return String::new();
    }
    if c.hit.time == p.hit.time {
        return " · 同批次".into();
    }
    format!(" · {:+.3} ms", delta_ms(c, p))
}
pub fn delta_ms(a: Sample, b: Sample) -> f64 {
    distance(b.hit.time, a.hit.time).as_secs_f64()
        * if b.hit.time < a.hit.time {
            -1000.
        } else {
            1000.
        }
}
pub fn source(doc: &Document, total: u64, s: Sample) -> Option<(usize, std::ops::Range<usize>)> {
    if s.split_source { return None; }
    let end = doc
        .byte_len()
        .checked_sub(usize::try_from(total.checked_sub(s.document_end)?).ok()?)?;
    let start = end.checked_sub(s.len)?;
    Some((doc.row_at(start)?, start..end))
}

/// Inverse lookup: find the first sample extracted from log row `row` in O(log N).
pub fn sample_for_row(doc: &Document, total: u64, row: usize, series: &Series) -> Option<Sample> {
    if row >= doc.lines() || series.points.is_empty() {
        return None;
    }
    let doc_base = total.checked_sub(doc.byte_len() as u64)?;
    let lo = doc_base + doc.start(row) as u64;
    let hi = doc_base + doc.start(row + 1) as u64;
    if lo >= hi {
        return None;
    }
    let idx = series.points.partition_point(|p| p.document_end <= lo);
    let sample = series.points.get(idx).copied()?;
    (sample.record < hi && sample.document_end > lo).then_some(sample)
}

pub const MIN_LOG_HEIGHT: f32 = 160.0;

/// Compute bounded trend height while guaranteeing at least `MIN_LOG_HEIGHT` for the log list.
pub fn safe_trend_height(requested: f32, viewport_h: f32, reserved_h: f32) -> f32 {
    let available = (viewport_h - reserved_h - MIN_LOG_HEIGHT).max(120.0);
    let base = if requested == 0.0 {
        viewport_h * 0.42
    } else {
        requested
    };
    base.clamp(120.0, available.max(120.0))
}
pub fn distance(a: Instant, b: Instant) -> Duration {
    a.max(b) - a.min(b)
}
#[derive(Clone, Copy)]
pub struct Stats {
    pub rms: f64,
    pub stddev: f64,
    pub change: f64,
    pub intervals: usize,
    pub reasons: [usize; 8],
    pub min: Sample,
    pub max: Sample,
    pub avg: f64,
    pub count: usize,
    pub breaks: usize,
    pub flags: u8,
    pub covered: Duration,
    pub last: Sample,
    pub first: Sample,
}
const SUMMARY:usize=1024;
type Summaries=std::collections::HashMap<usize,(std::sync::Weak<History>,Vec<Stats>)>;
thread_local!{static BLOCK_STATS:std::cell::RefCell<Summaries>=Default::default();}

// Compute once on the replay worker. Only edge fragments are rescanned during brushing.
pub fn summarize(s:&Series)->Vec<Stats>{
    (0..s.points.len()/SUMMARY).filter_map(|i|summarize_slice(s,i*SUMMARY,(i+1)*SUMMARY)).collect()
}
pub fn attach_summaries(s:&Series,blocks:Vec<Stats>){
    BLOCK_STATS.with_borrow_mut(|all|{
        all.retain(|_,(owner,_)|owner.strong_count()!=0);
        if !blocks.is_empty(){
            all.insert(std::sync::Arc::as_ptr(&s.points) as usize,(std::sync::Arc::downgrade(&s.points),blocks));
        }
    })
}

impl Stats {
    fn join(&mut self, other:&Stats){
        let total=self.count+other.count;
        let a=self.count as f64/total as f64;
        let b=other.count as f64/total as f64;
        self.rms=(self.rms*a.sqrt()).hypot(other.rms*b.sqrt());
        self.stddev=(self.stddev*a.sqrt()).hypot(other.stddev*b.sqrt())
           .hypot(self.avg*(a*b).sqrt()-other.avg*(a*b).sqrt());
        self.avg=self.avg*a+other.avg*b;
        self.count=total;
        self.flags|=other.flags;
        self.breaks+=other.breaks;
        self.intervals+=other.intervals;
        self.covered+=other.covered;
        self.change=self.change.max(other.change);
        for (n,extra) in self.reasons.iter_mut().zip(other.reasons){*n+=extra;}
        if other.first.gap || self.last.segment!=other.first.segment{
            self.breaks+=1;
            self.flags|=other.first.reasons;
            for (i,n) in self.reasons.iter_mut().enumerate(){*n+=usize::from(other.first.reasons&(1<<i)!=0);}
        }else{
            self.intervals+=usize::from(other.first.hit.time>self.last.hit.time);
            self.covered+=other.first.hit.time.saturating_duration_since(self.last.hit.time);
            self.change=self.change.max((self.last.value-other.first.value).abs());
        }
        self.last=other.last;
        if other.min.value<self.min.value{self.min=other.min}
        if other.max.value>self.max.value{self.max=other.max}
    }
}
pub fn stats(series: &Series, range: (Instant, Instant)) -> Option<Stats> {
    type Entry = (std::sync::Weak<History>, (Instant, Instant), Option<Stats>);
    thread_local! {static RECENT: std::cell::RefCell<std::collections::VecDeque<Entry>>=const{std::cell::RefCell::new(std::collections::VecDeque::new())};}
    let weak = std::sync::Arc::downgrade(&series.points);
    if let Some(hit) = RECENT.with_borrow(|cache| {
        cache
            .iter()
            .find(|(k, r, _)| k.ptr_eq(&weak) && *r == range)
            .map(|x| x.2)
    }) {
        return hit;
    }
    let lo = series.points.partition_point(|p| p.hit.time < range.0);
    let hi = series.points.partition_point(|p| p.hit.time <= range.1);
    let result=BLOCK_STATS.with_borrow(|all|{
        let Some((_,blocks))=all.get(&(std::sync::Arc::as_ptr(&series.points) as usize)) else{
            return summarize_slice(series,lo,hi);
        };
        let start=lo.div_ceil(SUMMARY);
        let end=hi/SUMMARY;
        if start>=end{return summarize_slice(series,lo,hi)}
        let mut out=summarize_slice(series,lo,start*SUMMARY);
        for v in &blocks[start..end]{
            if let Some(ref mut acc)=out{acc.join(v)}else{out=Some(*v)}
        }
        if let (Some(acc),Some(tail))=(&mut out,summarize_slice(series,end*SUMMARY,hi)){acc.join(&tail)}
        out
    });
    RECENT.with_borrow_mut(|cache| {
        if cache.len() >= 96 {
            cache.pop_front();
        }
        cache.push_back((weak, range, result))
    });
    result
}

fn summarize_slice(series:&Series,lo:usize,hi:usize)->Option<Stats>{
    let mut result: Option<Stats> = None;
    let mut scale = 0f64;
    let mut sum = 0.;
    let mut mean = 0.;
    let mut m2 = 0.;
    for idx in lo..hi {
        let p = series.points[idx];
        let s = result.get_or_insert(Stats {
            rms: 0.,
            stddev: 0.,
            change: 0.,
            intervals: 0,
            reasons: [0; 8],
            min: p,
            max: p,
            avg: 0.,
            count: 0,
            breaks: 0,
            flags: 0,
            covered: Duration::ZERO,
            first: p,
            last: p,
        });
        if s.count > 0 {
            if p.gap || p.segment != s.last.segment {
                s.breaks += 1;
                s.flags |= p.reasons;
                for (i, count) in s.reasons.iter_mut().enumerate() {
                    if p.reasons & (1 << i) != 0 {
                        *count += 1
                    }
                }
            } else {
                s.change = s.change.max((p.value - s.last.value).abs());
                if p.hit.time > s.last.hit.time {
                    s.intervals += 1
                }
                s.covered += p.hit.time.saturating_duration_since(s.last.hit.time)
            }
        }
        s.last = p;
        if p.value < s.min.value {
            s.min = p
        }
        if p.value > s.max.value {
            s.max = p
        }
        s.count += 1;
        if p.value.abs() > scale {
            let ratio = scale / p.value.abs();
            scale = p.value.abs();
            sum *= ratio * ratio;
            m2 *= ratio * ratio;
            mean *= ratio
        }
        let x = if scale == 0. { 0. } else { p.value / scale };
        sum += x * x;
        let delta = x - mean;
        mean += delta / s.count as f64;
        m2 += delta * (x - mean);

        s.avg = s.avg * ((s.count - 1) as f64 / s.count as f64) + p.value / s.count as f64;
    }
    if let Some(s) = &mut result {
        s.rms = scale * (sum / s.count as f64).sqrt().min(1.);
        s.stddev = scale * (m2 / s.count as f64).max(0.).sqrt().min(1.)
    }
    result
}
pub fn interval_metrics(
    series: &Series,
    range: (Instant, Instant),
) -> Option<serial_core::dsp::IntervalMetrics> {
    type Entry = (
        std::sync::Weak<History>,
        (Instant, Instant),
        Option<serial_core::dsp::IntervalMetrics>,
    );
    thread_local! {
        static METRICS_CACHE: std::cell::RefCell<std::collections::VecDeque<Entry>> =
            const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }
    let weak = std::sync::Arc::downgrade(&series.points);
    if let Some(hit) = METRICS_CACHE.with_borrow(|cache| {
        cache
            .iter()
            .find(|(k, r, _)| k.ptr_eq(&weak) && *r == range)
            .map(|x| x.2)
    }) {
        return hit;
    }
    let result = serial_core::dsp::analyze_interval(series, range);
    METRICS_CACHE.with_borrow_mut(|cache| {
        if cache.len() >= 64 {
            cache.pop_front();
        }
        cache.push_back((weak, range, result));
    });
    result
}

#[cfg(test)]
mod p0_2_browse_tests {
    use super::{Channel, stats};
    use crate::desktop::watch;
    use serial_core::numeric::{Extractor, Mapping, compile};
    use serial_core::watch::Batch;
    use std::time::{Duration, Instant};

    #[test]
    fn fft_rejects_old_channel_history_and_superseded_completions() {
        use serial_core::dsp::{WindowKind, compute_fft};
        use std::sync::Arc;

        let map = Mapping {
            id: 1, group: "value".into(), name: "V".into(), unit: "V".into(),
            scale: 1., offset: 0.,
        };
        let mut ext = Extractor::new(compile("V=", true).unwrap(), false, 0, vec![map]);
        let base = Instant::now();
        for i in 0..64 {
            ext.feed(Batch {
                at: base + Duration::from_millis(i),
                ms: i, start: i * 4, tx: false, frame: true,
            }, if i % 8 < 4 { b"V=0\n" } else { b"V=1\n" }, i * 4);
        }
        let series = ext.channels.pop().unwrap().1;
        let scope = (base, base + Duration::from_millis(63));
        let spectrum = Arc::new(compute_fft(&series, scope, WindowKind::Hann).unwrap());
        assert!(!spectrum.peaks.is_empty());
        let mut a = watch::Session::default();
        a.trend.frozen = Some(vec![(1, series.clone()), (2, series.clone())]);
        a.trend.selected = Some(1);
        a.trend.range = Some(scope);
        let first = a.trend.start_fft(1, scope, &series.points);
        assert!(a.trend.finish_fft(&first, Some(spectrum.clone())));
        assert!(Arc::ptr_eq(a.current_fft().unwrap(), &spectrum));
        a.trend.selected = Some(2);
        assert!(a.current_fft().is_none());
        a.trend.selected = Some(1);
        a.trend.fft_window = WindowKind::FlatTop;
        assert!(a.current_fft().is_none());
        a.trend.fft_window = WindowKind::Hann;
        a.trend.range = Some((base, base));
        assert!(a.current_fft().is_none());
        a.trend.range = Some(scope);
        let mut replacement = series.clone();
        replacement.points = Arc::new((*series.points).clone());
        a.trend.frozen = Some(vec![(1, replacement.clone())]);
        assert!(a.current_fft().is_none());
        let second = a.trend.start_fft(1, scope, &replacement.points);
        assert!(a.current_fft().is_none());
        a.trend.invalidate_fft();
        assert!(!a.trend.fft_busy);
        let third = a.trend.start_fft(1, scope, &replacement.points);
        assert!(!a.trend.finish_fft(&second, Some(spectrum.clone())));
        assert!(a.trend.fft_busy && a.current_fft().is_none());
        assert!(a.trend.finish_fft(&third, Some(spectrum)));
        assert!(a.current_fft().is_some());
    }

    #[test]
    fn browse_24h_zoom_never_exceeds_end_or_underflows() {
        let mut session = watch::Session::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        let map = Mapping {
            id: 1,
            group: "value".into(),
            name: "V".into(),
            unit: "V".into(),
            scale: 1.0,
            offset: 0.0,
        };
        let mut ext = Extractor::new(compile("V=", true).unwrap(), false, 0, vec![map.clone()]);
        ext.feed(
            Batch {
                at: t0,
                ms: 0,
                start: 0,
                tx: false,
                frame: true,
            },
            b"V=1.0\n",
            0,
        );
        ext.feed(
            Batch {
                at: t1,
                ms: 1000,
                start: 6,
                tx: false,
                frame: true,
            },
            b"V=2.0\n",
            6,
        );
        let series = ext.channels.pop().unwrap().1;
        session.trend.channels.push(Channel {
            source: "".into(), codec:0,
            map,
            tx: false,
            visible: true,
        });
        session.trend.frozen = Some(vec![(1, series)]);

        // Request 24h zoom on a 1s trace (previously panicked via Instant underflow).
        session.browse(t0, Duration::from_secs(86_400));
        let (v0, v1) = session.trend.view.unwrap();
        assert!(v0 >= t0);
        assert!(
            v1 <= t1,
            "view end {v1:?} must not exceed last sample {t1:?}"
        );
        assert!(v1 >= v0);
        // Binary-search stats() works accurately over clamped window.
        let st = stats(session.series(1).unwrap(), (v0, v1)).unwrap();
        assert_eq!(st.count, 2);

        // Log row -> waveform sample reverse lookup maps row 1 to sample 2.0.
        let mut doc = serial_core::Document::default();
        doc.append(b"V=1.0\nV=2.0\n");
        let s1 = super::sample_for_row(&doc, 12, 1, session.series(1).unwrap()).unwrap();
        assert!((s1.value - 2.0).abs() < 1e-9);
        assert!(super::sample_for_row(&doc, 12, 5, session.series(1).unwrap()).is_none());

        // Safe trend height always preserves >= MIN_LOG_HEIGHT (160 px) for the log list.
        let h = super::safe_trend_height(450.0, 760.0, 380.0);
        assert!(760.0 - 380.0 - h >= super::MIN_LOG_HEIGHT - 0.5, "trend height {h} squeezed log below 160px");

        // Cached interval_metrics returns AC RMS & percentiles matching raw series.
        let m = super::interval_metrics(session.series(1).unwrap(), (v0, v1)).unwrap();
        assert_eq!(m.count, 2);
        assert!((m.ac_rms - 0.5).abs() < 1e-6);

        // Derived channel registration, smart unit inference, frozen immediate backfill & cascade remove.
        let mut ext_i = Extractor::new(
            compile("I=", true).unwrap(),
            false,
            0,
            vec![Mapping {
                id: 2,
                group: "value".into(),
                name: "I".into(),
                unit: "A".into(),
                scale: 1.0,
                offset: 0.0,
            }],
        );
        ext_i.feed(
            Batch { at: t0, ms: 0, start: 0, tx: false, frame: true },
            b"I=2.0\n",
            0,
        );
        ext_i.feed(
            Batch { at: t1, ms: 1000, start: 6, tx: false, frame: true },
            b"I=3.0\n",
            6,
        );
        let amp_map = ext_i.channels[0].0.clone();
        let amp_series = ext_i.channels[0].1.clone();
        session.trend.channels.push(Channel {
            source: "I=".into(),
            codec: 0,
            map: amp_map,
            tx: false,
            visible: true,
        });
        session.trend.frozen.as_mut().unwrap().push((2, amp_series));
        let did = session
            .add_derived(serial_core::dsp::DerivedOp::Mul, 1, Some(2), String::new())
            .expect("derived power channel added");
        let dch = session.trend.channels.iter().find(|c| c.map.id == did).unwrap();
        assert_eq!(dch.map.unit, "W");
        assert!(!dch.map.group.starts_with("derived_"));
        // Frozen snapshot immediately includes the backfilled derived series (1*2=2, 2*3=6).
        let frozen_pow = session.series(did).expect("frozen derived series");
        assert_eq!(frozen_pow.points.len(), 2);
        assert!((frozen_pow.points[0].value - 2.0).abs() < 1e-9);
        assert!((frozen_pow.points[1].value - 6.0).abs() < 1e-9);

        // Capacity presets single source of truth matches ascending ["4 K", "64 K", "128 K", "256 K"].
        assert_eq!(super::capacity_limit(0, 0), 4096);
        assert_eq!(super::capacity_limit(1, 0), 65536);
        assert_eq!(super::capacity_label(1, 0), "64 K");
        assert_eq!(super::capacity_limit(4, 20000), 20000);

        session.trend.trigger_channel = Some(1);
        session.trend.derived_a = Some(1);
        session.trend.derived_b = Some(2);
        session.remove(1);
        assert!(!session.trend.channels.iter().any(|c| c.map.id == did));
        assert!(session.derived.is_empty());
        assert_eq!(session.trend.trigger_channel, None);
        assert_eq!(session.trend.derived_a, None);
        assert_eq!(session.trend.derived_b, Some(2));

        // FFT hover bin mapping & Escape inline-bar layered dismissal.
        assert_eq!(super::fft_bin_at_x(0.0, 128), Some(1));
        assert_eq!(super::fft_bin_at_x(1.0, 128), Some(128));
        assert_eq!(super::fft_bin_at_x(0.5, 128), Some(65));
        assert_eq!(super::fft_bin_at_x(0.5, 0), None);
        session.trend.trigger_open = true;
        session.trend.trigger_note = "err".into();
        assert!(session.trend.dismiss_inline_bars());
        assert!(!session.trend.trigger_open && session.trend.trigger_note.is_empty());
        assert!(!session.trend.dismiss_inline_bars());
    }
}

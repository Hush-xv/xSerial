use super::super::trend_panel::{head, rule};
use super::*;

const SPEEDS: [f64; 12] = [0.1, 0.25, 0.5, 1., 2., 4., 5., 10., 20., 25., 50., 100.];
const FRAME: Duration = Duration::from_millis(33);

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Rebuild {
    filtered: bool,
    projection: Option<FilterProjection>,
}

pub(super) struct Player {
    timeline: Timeline,
    // Position is in ns. A separate source cursor disambiguates rows in one batch.
    position: f64,
    pub(super) visible: Arc<Vec<usize>>,
    pub(super) record: Rc<std::cell::Cell<usize>>,
    job: Arc<AtomicUsize>,
    rebuilding: bool,
    pub(super) filtered: bool,
    pub(super) last: Option<Instant>,
    speed: usize,
    repeat: bool,
    skip: bool,
    pub(super) drag: bool,
    base: Instant,
    playhead: Rc<std::cell::Cell<Instant>>,
    loading: bool,
    wanted: Vec<String>,
    checked: std::collections::BTreeSet<usize>,
    pub(super) detail: bool,
    pub(super) pending_seek: Option<f64>,
    loop_range: Option<(f64, f64)>,
}

const ADD_IN_PROGRESS: &str = "正在添加曲线，请等待完成或先取消";

impl Player {
    pub(super) fn new(timeline: Timeline, visible: Arc<Vec<usize>>) -> Self {
        let base = Instant::now();
        Self {
            record: Rc::new(std::cell::Cell::new(timeline.origin)),
            visible,
            filtered: false,
            job: Default::default(),
            rebuilding: false,
            timeline,
            position: 0.,
            last: None,
            speed: 3,
            repeat: false,
            skip: false,
            base,
            playhead: Rc::new(std::cell::Cell::new(base)),
            drag: false,
            loading: false,
            wanted: Vec::new(),
            checked: Default::default(),
            detail: true,
            pending_seek: None,
            loop_range: None,
        }
    }
    pub(super) fn replace(&mut self, timeline: Timeline, visible: Arc<Vec<usize>>) {
        self.retire_job();
        self.visible = visible;
        self.checked.clear();
        self.loop_range = None;
        self.pending_seek = None;
        self.timeline = timeline;
        self.pause_at(self.first());
    }
    fn retire_job(&mut self) {
        self.job.store(usize::MAX, Relaxed);
        self.loading = false;
        self.rebuilding = false;
    }

    pub(super) fn check_projection_change(&self) -> Result<(), &'static str> {
        if self.loading && !self.rebuilding {
            return Err(ADD_IN_PROGRESS);
        }
        Ok(())
    }

    pub(super) fn filter_rows(&mut self, visible: Arc<Vec<usize>>) -> usize {
        let source = self.record.get();
        self.visible = visible;
        if self.visible.is_empty() {
            // Keep the previous source anchor until rows become visible again.
            self.last = None;
            self.drag = false;
            self.pending_seek = None;
            return 0;
        }
        let row = self.visible.partition_point(|&i| i < source).min(self.visible.len() - 1);
        self.pause_at(row);
        row
    }

    pub(super) fn supersede_rebuild(&mut self) {
        if self.rebuilding {
            self.retire_job();
        }
    }

    fn start_job(&mut self, rebuilding: bool) -> Arc<AtomicUsize> {
        self.retire_job();
        self.loading = true;
        self.rebuilding = rebuilding;
        self.job = Arc::default();
        self.job.clone()
    }

    // A cancellation can arrive after the worker has produced its last block.
    // Consume a matching completion just once and never publish stale work.
    fn finish_job<T>(
        &mut self,
        token: &std::sync::Weak<AtomicUsize>,
        result: Result<T, &'static str>,
        filtered: bool,
    ) -> Option<Result<T, &'static str>> {
        if !self.loading || !token.ptr_eq(&Arc::downgrade(&self.job)) {
            return None;
        }
        self.loading = false;
        self.rebuilding = false;
        if self.job.load(Relaxed) == usize::MAX {
            return Some(Err("已取消载入曲线"));
        }
        if result.is_ok() {
            self.filtered = filtered;
        }
        Some(result)
    }

    pub(super) fn pause_at(&mut self, row: usize) {
        self.last = None;
        self.drag = false;
        self.pending_seek = None;
        let source = self.visible.get(row).copied().unwrap_or(0);
        self.position = self.timeline.times.get(source).copied().unwrap_or(0) as f64;
        self.record.set(source);
        self.sync_time();
    }
    fn sync_time(&self) {
        if let Some(at) = self
            .base
            .checked_add(Duration::from_nanos(self.position as u64))
        {
            self.playhead.set(at);
        }
    }
    fn duration(&self) -> f64 {
        self.timeline.times.last().copied().unwrap_or(0) as f64
    }
    pub(super) fn first(&self) -> usize {
        self.visible
            .partition_point(|&r| r < self.timeline.origin)
            .min(self.visible.len().saturating_sub(1))
    }
    fn row(&self) -> usize {
        let source = if self.position <= 0. {
            self.timeline.origin
        } else {
            self.timeline
                .times
                .partition_point(|&t| t as f64 <= self.position)
                .saturating_sub(1)
        };
        self.record.set(source);
        self.visible
            .partition_point(|&i| i <= source)
            .saturating_sub(1)
    }
    // Piecewise linear mapping keeps the seek bar in source time even when
    // playing with silent intervals compressed. Duplicate timestamps are atomic.
    fn map(t: f64, src: &[u64], dst: &[u64]) -> f64 {
        let end = src.partition_point(|&v| v as f64 <= t);
        if end == 0 {
            return 0.;
        }
        let i = end - 1;
        if end == src.len() {
            return dst[i] as f64;
        }
        dst[i] as f64
            + (t - src[i] as f64) * (dst[end] - dst[i]) as f64 / (src[end] - src[i]) as f64
    }
    fn advance(&mut self, now: Instant) -> Option<usize> {
        let last = self.last?;
        if now < last + FRAME {
            return None;
        }
        self.last = Some(now);
        if self.duration() == 0. {
            self.last = None;
            self.record.set(self.timeline.times.len().saturating_sub(1));
            return Some(self.visible.len().saturating_sub(1));
        }
        let t = &self.timeline.times;
        let compressed = &self.timeline.compact;
        let mut position = if self.skip {
            Self::map(self.position, t, compressed)
        } else {
            self.position
        };
        let end = if self.skip {
            compressed.last().copied().unwrap_or(0) as f64
        } else {
            self.duration()
        };
        position += now.duration_since(last).as_secs_f64() * 1e9 * SPEEDS[self.speed];
        if let Some((lo, hi)) = self.loop_range {
            let adjust = |x| {
                if self.skip {
                    Self::map(x, t, compressed)
                } else {
                    x
                }
            };
            let (start, stop) = (adjust(lo), adjust(hi));
            if stop > start && (position >= stop || position < start) {
                position = start + (position - start).max(0.) % (stop - start);
            }
        }
        if position >= end {
            if self.repeat && end > 0. {
                position %= end
            } else {
                position = end;
                self.last = None;
            }
        }
        self.position = if self.skip {
            Self::map(position, compressed, t)
        } else {
            position
        };
        self.sync_time();
        Some(self.row())
    }
}

impl TraceView {
    // Explicit playback navigation supersedes pointer inspection but
    // must not erase an A/B measurement, a range or the zoom level.
    pub(super) fn follow_head(&self, cx: &mut Context<Console>) {
        let t = &self.trend_log.read(cx).sim().watch.trend;
        if t.cursor.is_some() && t.pair.is_none() && !t.range_mode {
            self.trend_log.update(cx, |l, _| {
                let a = &mut l.sim_mut().watch;
                let t = &mut a.trend;
                t.cursor = None;
                t.locked = t
                    .view
                    .is_some_and(|view| a.replay.as_ref().is_some_and(|r| view != r.bounds));
            });
        }
    }

    pub(super) fn rebuild_curves(&mut self, cx: &mut Context<Console>) {
        let names = self.trend_log.update(cx, |l, _| {
            let a = &mut l.sim_mut().watch;
            let names = a
                .trend
                .channels
                .iter()
                .map(|c| c.map.name.clone())
                .collect::<Vec<_>>();
            a.replay = None;
            let rev = a.trend.fft_rev.wrapping_add(1);
            a.trend = Default::default();
            a.trend.fft_rev = rev;
            names
        });
        if !names.is_empty() {
            self.player.wanted = names;
        }
        let ids = self
            .player
            .wanted
            .iter()
            .filter_map(|name| {
                self.player
                    .timeline
                    .series
                    .iter()
                    .position(|f| f.name == *name)
            })
            .collect();
        self.add_fields(ids, cx);
    }

    pub(super) fn reload_visible(
        &mut self,
        filtered: bool,
        projection: Option<FilterProjection>,
        cx: &mut Context<Console>,
    ) {
        let ids = self
            .trend_log
            .read(cx)
            .sim()
            .watch
            .trend
            .channels
            .iter()
            .map(|c| c.map.id as usize - 1)
            .collect();
        self.player.retire_job();
        self.build_fields(
            ids,
            Some(Rebuild {
                filtered,
                projection,
            }),
            cx,
        );
    }
    fn add_fields(&mut self, ids: Vec<usize>, cx: &mut Context<Console>) {
        self.build_fields(ids, None, cx)
    }
    fn build_fields(
        &mut self,
        ids: Vec<usize>,
        rebuild: Option<Rebuild>,
        cx: &mut Context<Console>,
    ) {
        if self.player.loading {
            return;
        }
        let replace = rebuild.is_some();
        let session = &self.trend_log.read(cx).sim().watch;
        let fields: Vec<_> = ids
            .into_iter()
            .filter_map(|i| {
                let id = i as u64 + 1;
                if !replace && session.series(id).is_some() {
                    return None;
                }
                Some((id, self.player.timeline.series.get(i)?.clone()))
            })
            .collect();
        if fields.is_empty() {
            if let Some(request) = rebuild {
                self.player.filtered = request.filtered;
                if let Some(next) = request.projection {
                    self.apply_filter(next);
                }
            }
            return;
        }
        let data = self.data.clone();
        let shown = rebuild
            .as_ref()
            .and_then(|b| b.projection.as_ref())
            .map_or_else(|| self.shown.clone(), |p| p.shown.clone());
        let times = self.player.timeline.times.clone();
        let base = self.player.base;
        let cuts = self.player.timeline.cuts.clone();
        let filtered = rebuild
            .as_ref()
            .map_or(self.player.filtered, |b| b.filtered);
        let progress = self.player.start_job(replace);
        let monitor = Arc::downgrade(&progress);
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if !weak
                    .update(cx, |s, cx| {
                        if !s.offline.view.as_ref().is_some_and(|v| {
                            v.player.loading && monitor.ptr_eq(&Arc::downgrade(&v.player.job))
                        }) {
                            return false;
                        }
                        s.regions.refresh(&[Part::Rail, Part::Playback], cx);
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            let projection = Arc::downgrade(&progress);
            let result = cx
                .background_spawn(async move {
                    use serial_core::{
                        numeric::{Mapping, Sample, Series},
                        watch::Hit,
                    };
                    let end = base
                        .checked_add(Duration::from_nanos(
                            times.last().copied().unwrap_or_default().max(10_000_000),
                        ))
                        .ok_or("文件时间跨度超出可绘制范围")?;
                    // Only re-scan fields with incomplete indexes. Dispatch all requested keys in one pass.
                    let mut fields = fields;
                    let mut missing = std::collections::HashMap::new();
                    for (idx, (_, field)) in fields.iter_mut().enumerate() {
                        if !field.complete {
                            missing.insert(field.name.clone(), idx);
                            field.values = Arc::default();
                        }
                    }
                    let cancelled = || {
                        progress.load(Relaxed) == usize::MAX || Arc::strong_count(&progress) == 1
                    };
                    if !missing.is_empty() {
                        let mut key = String::new();
                        for row in 0..data.rows.len() {
                            if row % 2048 == 0 {
                                if cancelled() {
                                    return Err("已取消载入曲线");
                                }
                                progress.fetch_max(90 * row / data.rows.len(), Relaxed);
                                if !Series::replay_fits(
                                    fields
                                        .iter()
                                        .filter(|(_, f)| !filtered || !f.complete)
                                        .map(|(_, f)| f.values.len()),
                                ) {
                                    return Err("离线波形内存不足，请减少通道或筛选日志");
                                }
                            }
                            trp::timeline::visit(&data, row, |name, value, _| {
                                trp::timeline::field_name(&data, row, name, &mut key);
                                if let Some(&idx) = missing.get(&key)
                                    && (!filtered || shown.binary_search(&row).is_ok())
                                {
                                    Arc::make_mut(&mut fields[idx].1.values)
                                        .push((row as u32, value));
                                }
                            });
                        }
                    }
                    if !Series::replay_fits(fields.iter().map(|(_, f)| {
                        if filtered && f.complete {
                            f.values.len().min(shown.len())
                        } else {
                            f.values.len()
                        }
                    })) {
                        return Err("离线波形内存不足，请减少通道或筛选日志");
                    }
                    let mut curves = Vec::new();
                    let count = fields.len();
                    for (k, (id, field)) in fields.into_iter().enumerate() {
                        if cancelled() {
                            return Err("已取消载入曲线");
                        }
                        progress.fetch_max(
                            if missing.is_empty() {
                                100 * k / count
                            } else {
                                90 + 10 * k / count
                            },
                            Relaxed,
                        );
                        let mut cut = 0;
                        let mut shown_idx = 0;
                        let mut previous_segment = None;
                        let sample = |(_, &(j, value)): (usize, &(u32, f64))| {
                            let row = j as usize;
                            if filtered && field.complete {
                                while shown_idx < shown.len() && shown[shown_idx] < row {
                                    shown_idx += 1;
                                }
                                if shown.get(shown_idx) != Some(&row) {
                                    return None;
                                }
                            }
                            let mut reasons = 0;
                            while cut < cuts.len() && cuts[cut].0 <= j {
                                reasons |= cuts[cut].1;
                                cut += 1;
                            }
                            let r = &data.rows[row];
                            let segment = r.wave.as_ref().map_or(cut, |w| {
                                reasons |= w.reasons;
                                w.segment
                            });
                            if previous_segment
                                .replace(segment)
                                .is_some_and(|old| old != segment)
                                && reasons == 0
                            {
                                reasons = serial_core::numeric::DISCONNECT;
                            }
                            let tx = (data.serial_csv || data.text_encoding.is_some()) && r.id == 1;
                            let ns = times[row];
                            Some(Sample {
                                record: row as u64,
                                document_end: row as u64 + 1,
                                split_source: false,
                                hit: Hit {
                                    time: base + Duration::from_nanos(ns),
                                    ms: ns / 1_000_000,
                                    end: row as u64 + 1,
                                    tx,
                                    delta: None,
                                    same: false,
                                },
                                value,
                                len: 1,
                                gap: reasons != 0,
                                segment,
                                reasons,
                                device_us: None,
                            })
                        };
                        let series = Series::from_replay(
                            field
                                .values
                                .iter()
                                .enumerate()
                                .take_while(|(i, _)| i % 2048 != 0 || !cancelled())
                                .filter_map(sample),
                        )?;
                        if cancelled() {
                            return Err("已取消载入曲线");
                        }
                        let map = Mapping {
                            id,
                            group: field.name.clone(),
                            name: field.name,
                            unit: field.unit,
                            scale: 1.,
                            offset: 0.,
                        };
                        curves.push((
                            trend::Channel {
                                source: Arc::from(""),
                                codec: 0,
                                map,
                                tx: false,
                                visible: true,
                            },
                            trend::summarize(&series),
                            series,
                        ));
                    }
                    Ok((end, curves))
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                let Some(v) = &mut s.offline.view else { return };
                let Some(result) = v.player.finish_job(&projection, result, filtered) else {
                    return;
                };
                match result {
                    Ok((end, curves)) => {
                        if s.offline.notice == ADD_IN_PROGRESS {
                            s.offline.notice.clear();
                        }
                        if let Some(next) = rebuild.and_then(|request| request.projection) {
                            v.apply_filter(next);
                        }
                        v.trend_log.update(cx, |l, cx| {
                            let a = &mut l.sim_mut().watch;
                            let file = a.replay.get_or_insert_with(|| trend::Replay {
                                channels: Vec::new(),
                                bounds: (base, end),
                                playhead: v.player.playhead.clone(),
                                record: v.player.record.clone(),
                            });
                            let t = &mut a.trend;
                            if t.channels.is_empty() {
                                t.view = Some(file.bounds);
                            }
                            if !replace {
                                t.single = false;
                                t.lanes.solo = None;
                            }
                            for (channel, blocks, series) in curves {
                                trend::attach_summaries(&series, blocks);
                                let meta = &v.player.timeline.series[channel.map.id as usize - 1];
                                t.styles
                                    .entry(channel.map.id)
                                    .or_insert(trend::ChannelStyle {
                                        format: usize::from(meta.hex),
                                        ..Default::default()
                                    });
                                v.player.checked.remove(&(channel.map.id as usize - 1));
                                if replace {
                                    if let Some((_, old)) =
                                        file.channels.iter_mut().find(|(i, _)| *i == channel.map.id)
                                    {
                                        *old = series
                                    }
                                    continue;
                                }
                                t.selected = Some(channel.map.id);
                                file.channels.push((channel.map.id, series));
                                t.channels.push(channel);
                            }
                            if !replace {
                                t.open = true;
                            } else {
                                t.fft_rev = t.fft_rev.wrapping_add(1);
                                t.fft_key = None;
                            }
                            cx.notify();
                        });
                        v.player.wanted.clear();
                    }
                    Err(msg) => {
                        s.offline.notice = if replace {
                            format!("{msg} · 筛选和波形保持不变")
                        } else {
                            msg.into()
                        };
                    }
                }
                s.regions
                    .refresh(&[Part::Rail, Part::Playback, Part::Offline], cx);
                s.regions.waveforms(cx);
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn curve_menu(
        &self,
        mut menu: menus::List,
        owner: WeakEntity<Console>,
        busy: bool,
        cx: &App,
    ) -> menus::List {
        if self.scope.is_some() {
            return menu;
        }
        let Some(&i) = self.shown.get(self.selected) else {
            return menu;
        };
        let record = &self.data.rows[i];
        if record.is_extension() || (self.data.text_encoding.is_some() && record.id == 2) {
            return menu;
        }
        let text = &record.message;
        let span = self.selection.span();
        let range = match span {
            Some((a, b)) if a.0 == b.0 => selection::selected((a, b), self.selected, 5, text),
            _ => Some(0..text.len()),
        };
        let Some(range) = range else { return menu };
        let mut ids = Vec::new();
        let mut key = String::new();
        if record.wave.is_some() {
            if let Some(id) = self.player.timeline.wave_channel(i) {
                ids.push(id);
            }
        } else {
            for (name, token, _) in trp::timeline::message_fields(text) {
                trp::timeline::field_name(&self.data, i, name, &mut key);
                if token.start < range.end
                    && range.start < token.end
                    && let Some(id) = self
                        .player
                        .timeline
                        .series
                        .iter()
                        .position(|s| s.name == key)
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
            }
        }
        if ids.is_empty() {
            return menu;
        }
        let add = |label: String, fields: Vec<usize>| {
            let owner = owner.clone();
            let source = Arc::downgrade(&self.shown);
            let row = self.selected;
            let added = fields.iter().all(|id| {
                self.trend_log
                    .read(cx)
                    .sim()
                    .watch
                    .series(*id as u64 + 1)
                    .is_some()
            });
            PopupMenuItem::new(label)
                .checked(added)
                .disabled(busy || self.player.loading || added)
                .on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if !s.offline.visible || s.offline.busy {
                            return;
                        }
                        let Some(v) = &mut s.offline.view else { return };
                        if !source.ptr_eq(&Arc::downgrade(&v.shown))
                            || v.selected != row
                            || v.selection.span() != span
                        {
                            return;
                        }
                        v.add_fields(fields.clone(), cx);
                        v.player.pause_at(row);
                        v.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                        s.offline.focus.focus(w, cx);
                        cx.notify();
                    });
                })
        };
        if ids.len() > 1 {
            menu = menu.item(add(format!("添加全部 {} 条曲线", ids.len()), ids.clone()));
        }
        for &id in &ids {
            let name = &self.player.timeline.series[id].name;
            menu = menu.item(add(format!("添加到曲线 · {name}"), vec![id]));
        }
        if ids.len() > 4 {
            menu = menu.group(0, "添加到曲线");
        }
        menu.separator()
    }

    fn follow_playback(&mut self, row: usize) {
        if let Some(&source) = self.shown.get(row) {
            self.selected = row;
            self.selection = Selection::default();
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            if let Some(q) = &mut self.scope {
                q.highlight(source..source + 1);
            }
        }
    }
    fn jump(&mut self, row: usize) {
        self.player.pause_at(row);
        self.follow_playback(row);
    }
    pub(super) fn step_playback(&mut self, forward: bool) {
        self.jump(if forward {
            (self.selected + 1).min(self.shown.len() - 1)
        } else {
            self.selected.saturating_sub(1)
        });
    }
    pub(super) fn toggle_playback(&mut self) {
        if self.player.last.take().is_some() || self.shown.len() < 2 {
            return;
        }
        if self.player.position >= self.player.duration() {
            self.jump(self.player.first())
        }
        self.selection = Selection::default();
        self.player.last = Some(Instant::now());
    }
    fn seek(&mut self, ratio: f64) -> bool {
        self.player.last = None;
        self.player.position = ratio.clamp(0., 1.) * self.player.duration();
        let row = if self.player.duration() == 0. {
            let row =
                (ratio.clamp(0., 1.) * self.shown.len().saturating_sub(1) as f64).round() as usize;
            self.player
                .record
                .set(self.shown.get(row).copied().unwrap_or(0));
            row
        } else {
            self.player.row()
        };
        self.player.sync_time();
        if row == self.selected {
            return false;
        }
        self.follow_playback(row);
        true
    }
}
impl Offline {
    pub(in crate::desktop) fn playback_deadline(&self) -> Option<Instant> {
        self.view.as_ref()?.player.last.map(|t| t + FRAME)
    }
}

pub(in crate::desktop::ui) fn precise_duration(ns: u64) -> String {
    let mut s = duration((ns / 1_000_000) as f64);
    if !ns.is_multiple_of(1_000_000) {
        s.push_str(&format!("{:06}", ns % 1_000_000));
    }
    s
}
pub(in crate::desktop::ui) fn duration(ms: f64) -> String {
    let t = ms as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        t / 3600000,
        t / 60000 % 60,
        t / 1000 % 60,
        t % 1000
    )
}

impl Console {
    pub(in crate::desktop) fn advance_playback(&mut self, now: Instant, cx: &mut Context<Self>) {
        let offline = &mut self.offline;
        let Some(v) = &mut offline.view else { return };
        if v.player.last.is_none() {
            return;
        }
        let mut moved = false;
        if !offline.visible || offline.busy || self.exiting {
            v.player.last = None;
        } else if let Some(row) = v.player.advance(now) {
            if v.selected != row {
                moved = true;
                v.follow_playback(row);
            }
        } else {
            return;
        }
        self.refresh_replay(moved, cx);
    }
    pub(super) fn refresh_replay(&self, moved: bool, cx: &mut Context<Self>) {
        if moved {
            self.regions.refresh(&[Part::Offline, Part::Scope], cx);
        }
        self.regions.refresh(&[Part::Playback, Part::Trend], cx);
    }

    fn seek_track(&self, v: &TraceView, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let player = &v.player;
        let end = player.duration().max(1.);
        let ratio = if player.duration() == 0. {
            v.selected as f32 / v.shown.len().saturating_sub(1).max(1) as f32
        } else {
            (player.position / end) as f32
        };
        let cuts = player.timeline.cuts.clone();
        let times = player.timeline.times.clone();
        let bounds = Rc::new(std::cell::Cell::new((0., 0.)));
        let measure = bounds.clone();
        let source = Arc::downgrade(&v.shown);
        let seek = move |s: &mut Console,
                         x: Pixels,
                         start: bool,
                         w: &mut Window,
                         cx: &mut Context<Console>| {
            let (left, width) = bounds.get();
            if width <= 0. || s.offline.busy || !s.offline.visible {
                return;
            }
            let Some(v) = &mut s.offline.view else { return };
            if !source.ptr_eq(&Arc::downgrade(&v.shown)) {
                return;
            }
            if start {
                v.follow_head(cx);
                v.player.pending_seek = None;
                v.player.drag = true
            }
            if v.player.drag {
                let ratio = ((f32::from(x) - left) / width) as f64;
                if !start {
                    if v.player.pending_seek.replace(ratio).is_none() {
                        let owner = cx.weak_entity();
                        w.on_next_frame(move |_, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if let Some(v) = &mut s.offline.view
                                    && v.player.drag
                                    && let Some(r) = v.player.pending_seek.take()
                                {
                                    let moved = v.seek(r);
                                    s.refresh_replay(moved, cx)
                                }
                            });
                        });
                    }
                    return;
                }
                let moved = v.seek(ratio);
                s.refresh_replay(moved, cx);
            }
        };
        let start = seek.clone();
        let release =
            |s: &mut Console, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Console>| {
                if let Some(v) = &mut s.offline.view {
                    v.player.drag = false;
                    if let Some(r) = v.player.pending_seek.take() {
                        let moved = v.seek(r);
                        s.refresh_replay(moved, cx);
                    }
                }
            };
        div()
            .id("replay-time")
            .flex_1()
            .min_w_0()
            .h_full()
            .cursor_pointer()
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, _| {
                        let width = f32::from(b.size.width);
                        let height = f32::from(b.size.height);
                        if width < 12. || height < 10. {
                            return;
                        }
                        let x0 = b.origin.x + px(6.);
                        let dx = width - 12.;
                        let x = x0 + px(dx * ratio);
                        let mid = b.center().y;
                        measure.set((f32::from(x0), dx));
                        for (len, color) in [(dx, p.sub.opacity(0.32)), (dx * ratio, p.accent)] {
                            w.paint_quad(
                                fill(
                                    Bounds::new(point(x0, mid - px(2.)), size(px(len), px(4.))),
                                    color,
                                )
                                .corner_radii(px(2.)),
                            );
                        }
                        // Bound marker work to the track resolution, even on corrupt streams.
                        let mut i = 0;
                        while let Some(&(j, _)) = cuts.get(i) {
                            let pos = (times[j as usize] as f64 / end * f64::from(dx)).floor();
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(x0 + px(pos as f32), mid - px(4.)),
                                    size(px(1.), px(8.)),
                                ),
                                p.bad,
                            ));
                            i += 1;
                            let edge = (pos + 1.) * end / f64::from(dx);
                            if cuts
                                .get(i)
                                .is_some_and(|&(k, _)| (times[k as usize] as f64) < edge)
                            {
                                i += cuts[i..]
                                    .partition_point(|&(k, _)| (times[k as usize] as f64) < edge);
                            }
                        }
                        w.paint_quad(
                            fill(
                                Bounds::new(
                                    point(x - px(5.), mid - px(5.)),
                                    size(px(10.), px(10.)),
                                ),
                                p.accent,
                            )
                            .corner_radii(px(5.)),
                        );
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.offline.focus.focus(w, cx);
                    start(s, e.position.x, true, w, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, w, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    seek(s, e.position.x, false, w, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
    }

    pub(in crate::desktop::ui) fn playback_bar(
        &self,
        v: &TraceView,
        p: Palette,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let player = &v.player;
        let busy = self.offline.busy;
        let play = player.last.is_some();
        let short = width < 1030. * settings::with_current(|a| a.scale());
        let series = &player.timeline.series;
        // The transport strip redraws during playback. Large lists belong in the searchable rail.
        let use_rail = series.len() > 32;
        let trend = &v.trend_log.read(cx).sim().watch.trend;
        let btn_action = |id: &'static str,
                          name: &'static str,
                          tip: &'static str,
                          active: bool,
                          disabled: bool,
                          action: fn(&mut TraceView)| {
            mark(btn(id, name).tooltip(tip), active, p)
                .disabled(busy || disabled)
                .on_click(cx.listener(move |s, _, w, cx| {
                    if !s.offline.busy
                        && let Some(v) = &mut s.offline.view
                        && !v.shown.is_empty()
                    {
                        action(v);
                        if id != "replay-loop" && id != "replay-skip" {
                            v.follow_head(cx);
                        }
                        s.offline.focus.focus(w, cx);
                        s.refresh_replay(true, cx);
                        if id == "replay-loop" {
                            s.regions.refresh(&[Part::Rail], cx);
                        }
                        cx.notify();
                    }
                }))
        };
        let source = Arc::downgrade(&v.shown);
        let current = move |s: &Console| {
            s.offline.visible
                && !s.offline.busy
                && s.offline
                    .view
                    .as_ref()
                    .is_some_and(|v| source.ptr_eq(&Arc::downgrade(&v.shown)))
        };
        let speed_current = current.clone();
        let speeds = SPEEDS.iter().map(|v| format!("{v}×")).collect::<Vec<_>>();
        let bar = band(p, 40.)
            .px_2()
            .gap_1()
            .when(player.timeline.synthetic, |d| {
                d.child(div().text_color(p.sub).child("模拟 100 ms/行"))
            })
            .child(btn_action(
                "replay-prev",
                "上条",
                "上一条 · ←",
                false,
                v.selected == 0,
                |v| v.step_playback(false),
            ))
            .child(btn_action(
                "replay-play",
                if play { "暂停" } else { "播放" },
                "播放或暂停 · 空格",
                play,
                v.shown.len() < 2,
                TraceView::toggle_playback,
            ))
            .child(btn_action(
                "replay-next",
                "下条",
                "下一条 · →",
                false,
                v.selected + 1 >= v.shown.len(),
                |v| v.step_playback(true),
            ))
            .child(btn_action(
                "replay-stop",
                "停止",
                "停止并返回起点",
                false,
                false,
                |v| v.jump(v.player.first()),
            ))
            .child(choices(
                self.log(),
                btn("replay-speed", speeds[player.speed].clone())
                    .disabled(busy)
                    .tooltip("回放速度"),
                speeds,
                player.speed,
                cx,
                move |s, i, w, cx| {
                    if speed_current(s)
                        && i < SPEEDS.len()
                        && let Some(v) = &mut s.offline.view
                    {
                        v.player.speed = i;
                        s.offline.focus.focus(w, cx);
                        cx.notify();
                    }
                },
            ))
            .when(!short, |d| d.child(self.seek_track(v, p, cx)))
            .when(short, |d| d.child(spacer()))
            .child(
                mono(format!(
                    "{} / {}",
                    if play
                        || player
                            .timeline
                            .times
                            .get(player.record.get())
                            .is_none_or(|&t| t as f64 != player.position)
                    {
                        duration(player.position / 1e6)
                    } else {
                        precise_duration(player.position as u64)
                    },
                    precise_duration(player.duration() as u64)
                ))
                .text_color(p.sub),
            )
            .child(btn_action(
                "replay-loop",
                "循环",
                "到达末尾后从头播放",
                player.repeat,
                v.shown.len() < 2,
                |v| {
                    v.player.loop_range = None;
                    v.player.repeat = !v.player.repeat
                },
            ))
            .child(btn_action(
                "replay-skip",
                "跳空闲",
                "把超过 2 秒的空闲压缩至 2 秒，再应用倍速",
                player.skip,
                player.timeline.synthetic,
                |v| v.player.skip = !v.player.skip,
            ))
            .child(choices(
                self.trend_log(),
                btn(
                    "replay-chart",
                    if player.loading {
                        "载入曲线…"
                    } else {
                        "曲线"
                    },
                )
                .tooltip(if v.scope.is_some() {
                    "请先关闭 Trice 结构化波形"
                } else if series.is_empty() {
                    "未找到可绘制的数值字段"
                } else {
                    "添加数值通道或显示已有趋势"
                })
                .disabled(busy || player.loading || series.is_empty() || v.scope.is_some()),
                std::iter::once(
                    if trend.channels.is_empty() {
                        "选择数值通道…"
                    } else if trend.open {
                        "收起数值趋势"
                    } else {
                        "显示数值趋势"
                    }
                    .to_owned(),
                )
                .chain(
                    series
                        .iter()
                        .take(if use_rail { 0 } else { series.len() })
                        .enumerate()
                        .map(|(j, f)| {
                            if trend.channels.iter().any(|c| c.map.id == j as u64 + 1) {
                                format!("移除 · {}", f.name)
                            } else {
                                format!("添加 · {}", f.name)
                            }
                        }),
                )
                .chain((use_rail && !trend.channels.is_empty()).then(|| "选择数值通道…".to_owned()))
                .collect(),
                usize::MAX,
                cx,
                move |s, i, _, cx| {
                    if !current(s) {
                        return;
                    }
                    let Some(v) = &mut s.offline.view else { return };
                    let a = &v.trend_log.read(cx).sim().watch;
                    if (i == 0 && a.trend.channels.is_empty()) || (use_rail && i == 1) {
                        s.collapsed = false;
                        s.zen = false;
                        s.regions.refresh(&[Part::Rail], cx);
                        cx.notify();
                    } else if i == 0 {
                        s.trend_change(cx, |a| {
                            a.trend.open ^= true;
                            a.trend.focus = false;
                        });
                    } else if i > 0 && a.series(i as u64).is_some() {
                        s.trend_change(cx, |a| a.remove(i as u64));
                    } else {
                        v.add_fields(vec![i.saturating_sub(1)], cx);
                    }
                },
            ));
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .child(bar)
            .when(short, |d| {
                d.child(band(p, 24.).child(self.seek_track(v, p, cx)))
            })
    }
}

impl Console {
    pub(super) fn jump_input(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.offline.busy {
            return;
        }
        let input = self.offline.jump_query.read(cx).value();
        let text = input.trim();
        let Some(v) = &mut self.offline.view else {
            return;
        };
        let time = || {
            let mut parts = text.split(':');
            let h = parts.next()?.parse::<u32>().ok()?;
            let m = parts.next()?.parse::<u32>().ok()?;
            let s = parts.next()?.parse::<f64>().ok()?;
            if parts.next().is_some() || m >= 60 || !(0.0..60.).contains(&s) {
                return None;
            }
            Some(((h as f64 * 3600. + m as f64 * 60. + s) * 1e9).round() as u64)
        };
        let active = v.trend_log.read(cx).sim().watch.trend.active();
        let index = if let Ok(n) = text.parse::<usize>() {
            v.player
                .timeline
                .source_record(&v.data, n, &v.shown, active)
        } else {
            time()
                .ok_or("请输入有效源行或相对时间 HH:MM:SS.fff")
                .and_then(|ns| v.player.timeline.time_record(ns, &v.shown, active))
        };
        self.offline.notice = match index {
            Ok(i) if v.locate(i) => {
                v.follow_head(cx);
                self.offline.focus.focus(w, cx);
                String::new()
            }
            Ok(_) => "源行已隐藏，请重置筛选".into(),
            Err(msg) => msg.into(),
        };
        self.refresh_replay(true, cx);
        cx.notify()
    }

    pub(in crate::desktop::ui) fn file_rail(&self, p: Palette, cx: &Context<Self>) -> Div {
        let Some(v) = &self.offline.view else {
            return div();
        };
        let o = &self.offline;
        let pl = &v.player;
        let t = &v.trend_log.read(cx).sim().watch.trend;
        let query = o.field_query.read(cx).value().trim().to_lowercase();
        let busy = o.busy || pl.loading || v.scope.is_some();
        let mut list = div()
            .id("file-fields")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut fields = pl
            .timeline
            .series
            .iter()
            .enumerate()
            .filter(|(_, f)| query.is_empty() || f.name.to_lowercase().contains(&query))
            .collect::<Vec<_>>();
        fields.sort_by_key(|(_, f)| &f.name);
        if fields.is_empty() {
            list = list.child("无匹配字段");
        }
        let mut group = "";
        for (i, f) in fields {
            let (src, short) = f.name.rsplit_once(' ').unwrap_or(("其他", &f.name));
            if group != src {
                group = src;
                list = list.child(div().py_1().text_color(p.sub).child(group.to_owned()));
            }
            let id = i as u64 + 1;
            let added = t.channels.iter().any(|c| c.map.id == id);
            let selected = pl.checked.contains(&i);
            let target = v.trend_log.clone();
            let entry = mark(btn(("field", i), short.to_owned()), added || selected, p)
                .disabled(busy)
                .tooltip(if added {
                    "设为活动通道"
                } else {
                    "勾选后批量添加"
                })
                .on_click(cx.listener(move |s, _, _, cx| {
                    let Some(v) = &mut s.offline.view else { return };
                    if v.trend_log != target {
                        return;
                    }
                    if added {
                        s.trend_change(cx, |a| {
                            a.trend.selected = Some(id);
                            a.trend.open = true;
                            a.trend.set_channel_visible(id, true);
                        })
                    } else {
                        if !v.player.checked.remove(&i) {
                            v.player.checked.insert(i);
                        }
                        s.regions.refresh(&[Part::Rail], cx);
                    }
                }));
            let info = if added {
                "已添加".to_owned()
            } else if selected {
                "已选".into()
            } else if f.complete {
                f.values.len().to_string()
            } else {
                "按需".into()
            };
            list = list.child(
                row()
                    .h(px(30.))
                    .child(entry)
                    .child(spacer())
                    .child(mono(info).text_color(p.sub)),
            );
        }
        let active = t.active();
        let style = active
            .and_then(|id| t.styles.get(&id).copied())
            .unwrap_or_default();
        let range = t
            .pair
            .and_then(trend::Pair::span)
            .or(t.range)
            .filter(|(a, b)| a < b);
        let log = v.trend_log.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.panel)
            .px_3()
            .py_2()
            .gap_2()
            .child(
                row().child(head("文件分析")).child(spacer()).child(
                    tool("file-hide", I::ChevronLeft, "折叠 · Ctrl+B")
                        .on_click(cx.listener(|s, _, w, cx| s.toggle_rail(w, cx))),
                ),
            )
            .child(div().truncate().text_color(p.sub).child(format!(
                "{} 行 · {}",
                v.data.rows.len(),
                duration(pl.duration() / 1e6)
            )))
            .child(
                row()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(widgets::input(&o.jump_query).small()),
                    )
                    .child(
                        btn("file-jump", "定位")
                            .disabled(o.busy)
                            .on_click(cx.listener(|s, _, w, cx| s.jump_input(w, cx))),
                    ),
            )
            .child(
                row()
                    .child(
                        mark(btn("file-range", "区间循环"), pl.loop_range.is_some(), p)
                            .disabled(range.is_none() && pl.loop_range.is_none())
                            .tooltip("循环播放 A/B 或拖选区间")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(v) = &mut s.offline.view {
                                    let pl = &mut v.player;
                                    if pl.loop_range.take().is_none()
                                        && let Some((a, b)) = range
                                    {
                                        let lo =
                                            a.saturating_duration_since(pl.base).as_nanos() as f64;
                                        let hi =
                                            b.saturating_duration_since(pl.base).as_nanos() as f64;
                                        pl.repeat = false;
                                        pl.loop_range = Some((lo, hi));
                                        pl.position = lo;
                                        pl.sync_time();
                                        let row = pl.row();
                                        v.follow_playback(row);
                                    }
                                    s.refresh_replay(true, cx);
                                    s.regions.refresh(&[Part::Rail], cx);
                                    cx.notify()
                                }
                            })),
                    )
                    .child(spacer())
                    .child(
                        mark(btn("file-detail", "详情"), pl.detail, p).on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(v) = &mut s.offline.view {
                                    v.player.detail ^= true;
                                    s.regions.refresh(&[Part::Rail, Part::Offline], cx);
                                    cx.notify()
                                }
                            },
                        )),
                    ),
            )
            .child(rule(p))
            .child(row().child(head("数值通道")).child(spacer()).child(choices(
                log.clone(),
                btn(
                    "file-filter",
                    if pl.filtered {
                        "跟随筛选"
                    } else {
                        "完整日志"
                    },
                ),
                vec!["完整日志".into(), "跟随筛选".into()],
                usize::from(pl.filtered),
                cx,
                |s, i, _, cx| {
                    if let Some(v) = &mut s.offline.view
                        && !v.player.loading
                        && !s.offline.busy
                        && v.player.filtered != (i == 1)
                    {
                        s.offline.notice.clear();
                        v.reload_visible(i == 1, None, cx);
                        s.regions.refresh(&[Part::Rail, Part::Playback], cx);
                        cx.notify()
                    }
                },
            )))
            .child(widgets::input(&o.field_query).small())
            .when(pl.timeline.limited, |d| d.child("已达到 1024 个字段上限"))
            .child(list)
            .child(if pl.loading {
                btn(
                    "cancel-curves",
                    format!(
                        "取消载入 · {}%",
                        pl.job.load(std::sync::atomic::Ordering::Relaxed).min(100)
                    ),
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    if let Some(v) = &s.offline.view {
                        v.player.job.store(usize::MAX, Relaxed);
                        cx.notify()
                    }
                }))
            } else {
                btn("file-add", format!("添加到波形 · {}", pl.checked.len()))
                    .outline()
                    .disabled(busy || pl.checked.is_empty())
                    .on_click(cx.listener(|s, _, _, cx| {
                        if !s.offline.busy && let Some(v) = &mut s.offline.view {
                            v.add_fields(v.player.checked.iter().copied().collect(), cx);
                            cx.notify()
                        }
                    }))
            })
            .when_some(active, |d, id| {
                let label = t
                    .channels
                    .iter()
                    .find(|c| c.map.id == id)
                    .map(|c| c.map.name.clone())
                    .unwrap_or_default();
                let formats = ["自动", "HEX", "BIN", "定点", "科学", "十进制"];
                let shapes = ["折线", "阶梯", "散点"];
                d.child(rule(p)).child(div().truncate().child(label)).child(
                    row()
                        .child(choices(
                            log.clone(),
                            btn("file-format", formats[style.format]),
                            formats.map(String::from).to_vec(),
                            style.format,
                            cx,
                            move |s, i, _, cx| {
                                s.trend_change(cx, |a| {
                                    a.trend.styles.entry(id).or_default().format = i
                                })
                            },
                        ))
                        .child(choices(
                            log,
                            btn("file-shape", shapes[style.shape]),
                            shapes.map(String::from).to_vec(),
                            style.shape,
                            cx,
                            move |s, i, _, cx| {
                                s.trend_change(cx, |a| {
                                    a.trend.styles.entry(id).or_default().shape = i
                                })
                            },
                        ))
                        .child(
                            mark(btn("file-fill", "填充"), !style.no_fill, p)
                                .disabled(style.shape == 2)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.trend_change(cx, |a| {
                                        a.trend.styles.entry(id).or_default().no_fill ^= true
                                    })
                                })),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod reliability_tests {
    use super::{Arc, Player, Relaxed, Timeline};

    fn player() -> Player {
        let timeline = Timeline::from_test_csv(
            b"time_ms,direction,source_row,channel,value,unit\n0,RX,1,V,5,V\n1,RX,2,V,6,V\n",
        );
        Player::new(timeline, Arc::new(vec![0, 1]))
    }

    #[test]
    fn filter_moves_playhead_and_keeps_anchor_through_empty_results() {
        let mut p = player();
        assert_eq!(p.filter_rows(Arc::new(vec![1])), 0);
        assert_eq!((p.record.get(), p.position), (1, 1_000_000.));
        assert_eq!(p.playhead.get(), p.base + std::time::Duration::from_millis(1));
        p.filter_rows(Arc::new(vec![]));
        assert_eq!(p.filter_rows(Arc::new(vec![0, 1])), 1);
        p.filter_rows(Arc::new(vec![0]));
        assert_eq!((p.record.get(), p.position), (0, 0.));
    }

    #[test]
    fn filter_cannot_retire_an_add_job() {
        let mut p = player();
        let job = p.start_job(false);
        assert!(p.check_projection_change().is_err());
        p.supersede_rebuild();
        assert_eq!(p.finish_job(&Arc::downgrade(&job), Ok(()), true), Some(Ok(())));
        assert!(p.check_projection_change().is_ok());
    }

    #[test]
    fn cancelled_after_worker_completion_preserves_projection_and_position() {
        let mut p = player();
        p.pause_at(1);
        let visible = p.visible.clone();
        p.checked.insert(0);
        let job = p.start_job(true);
        job.store(usize::MAX, Relaxed);
        let token = Arc::downgrade(&job);
        assert_eq!(
            p.finish_job(&token, Ok(()), true),
            Some(Err("已取消载入曲线"))
        );
        assert!(!p.filtered && !p.loading && !p.rebuilding);
        assert!(Arc::ptr_eq(&p.visible, &visible));
        assert_eq!((p.record.get(), p.position), (1, 1_000_000.));
        assert!(p.checked.contains(&0));
        assert_eq!(p.finish_job(&token, Ok(()), true), None);
    }

    #[test]
    fn failed_rebuild_keeps_scope_and_retry_commits_only_on_success() {
        let mut p = player();
        p.filtered = true;
        let token = Arc::downgrade(&p.start_job(true));
        assert_eq!(
            p.finish_job::<()>(&token, Err("内存不足"), false),
            Some(Err("内存不足"))
        );
        assert!(p.filtered);
        let retry = Arc::downgrade(&p.start_job(true));
        assert!(p.filtered);
        assert_eq!(p.finish_job(&retry, Ok(3), false), Some(Ok(3)));
        assert!(!p.filtered);
    }

    #[test]
    fn superseded_job_cannot_finish_new_projection_or_replaced_file() {
        let mut p = player();
        let old = p.start_job(true);
        p.supersede_rebuild();
        assert_eq!(old.load(Relaxed), usize::MAX);
        let current = Arc::downgrade(&p.start_job(true));
        assert_eq!(p.finish_job(&Arc::downgrade(&old), Ok(()), true), None);
        assert!(p.loading && !p.filtered);
        assert_eq!(p.finish_job(&current, Ok(()), true), Some(Ok(())));
        let old = Arc::downgrade(&p.start_job(true));
        p.replace(player().timeline, Arc::new(vec![0, 1]));
        assert_eq!(p.finish_job(&old, Ok(()), false), None);
        assert!(p.filtered);
    }
}

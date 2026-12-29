//! Per-session, monotonic sampling. Row identities never depend on wall-clock changes.
use super::*;
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) mod rates;
pub(super) const SPANS: [u64; 4] = [60, 300, 900, 3600];
#[derive(Clone, Copy, Default)]
pub(super) struct Peak {
    pub time: u64,
    pub first: usize,
    pub end: usize,
}
#[derive(Clone, Copy, Default)]
pub(super) struct Bucket {
    pub window: Option<(Instant, Instant)>,
    pub peak: [usize; 2],
    pub bytes: [usize; 2],
    pub seconds: f64,
    pub first: usize,
    pub end: usize,
    pub time: u64,
    pub start: u64,
    pub origin: [Peak; 2],
    pub alerts: usize,
    pub last_alert: usize,
    pub gap: bool,
    pub boundary: bool,
    segment: usize,
}
impl Bucket {
    // Merge in chronological order. Each direction retains its own source sample.
    pub fn merge(&mut self, b: &Self) {
        if b.seconds == 0. {
            return;
        }
        if self.seconds == 0. {
            *self = *b;
            return;
        }
        self.seconds += b.seconds;
        if let (Some(a), Some(z)) = (&mut self.window, b.window) {
            a.1 = z.1;
        }
        self.end = b.end;
        self.time = b.time;
        self.alerts += b.alerts;
        self.last_alert = self.last_alert.max(b.last_alert);
        self.gap |= b.gap;
        self.boundary |= b.boundary;
        for i in 0..2 {
            self.bytes[i] += b.bytes[i];
            if b.peak[i] > self.peak[i]
                || (self.origin[i].end == self.origin[i].first && b.bytes[i] > 0)
            {
                self.peak[i] = b.peak[i];
                self.origin[i] = b.origin[i];
            }
        }
    }
}
pub(super) struct Alert {
    pub time: String,
    pub segment: usize,
    pub repeats: usize,
    pub info: bool,
    at: Instant,
    last: Instant,
    pub message: String,
    pub kind: &'static str,
    pub anchor: Option<(usize, bool)>,
    pub number: usize,
}
#[derive(Default)]
struct Run {
    since: Option<Instant>,
    id: Option<usize>,
    peak: usize,
}
pub(super) struct Monitor {
    pub live_rates: rates::Rates,
    latest: Option<(usize, bool)>,
    last: (Instant, [usize; 2]),
    epoch: Instant,
    sampled_alerts: usize,
    next_id: usize,
    last_fault: usize,
    segment: usize,
    online: bool,
    boundary: bool,
    trimmed: Option<(Instant, usize)>,
    pub category: usize,
    pub page: usize,
    pub radius: usize,
    pub quiet: usize,
    pub burst: usize,
    runs: [Run; 2],
    pub until: Option<Instant>,
    pub brush: Option<(usize, usize)>,
    pub dragging: bool,
    pub pan_origin: Option<((Instant, Instant), Pixels)>,
    base: usize,
    cursor: usize,
    history: VecDeque<(Instant, Bucket)>,
    overview_bins: std::cell::Cell<Option<[f32; 60]>>,
    pub span: usize,
    pub alerts: VecDeque<Alert>,
    pub count: usize,
    pub unread: bool,
    pub trice_failed: bool,
    pub hint: String,
    pub failure: Option<(String, String)>,
    pub diagnostics: bool,
    pub expanded: bool,
    pub common_scale: bool,
    pub hover: Option<usize>,
    pub locked: Option<(Box<[Bucket; 60]>, usize, bool)>,
}
impl Default for Monitor {
    fn default() -> Self {
        Self {
            live_rates: Default::default(),
            last: (Instant::now(), [0; 2]),
            epoch: Instant::now(),
            sampled_alerts: 0,
            next_id: 0,
            last_fault: 0,
            segment: 0,
            online: false,
            boundary: false,
            trimmed: None,
            page: 1,
            category: 0,
            radius: 0,
            quiet: 0,
            burst: 0,
            runs: Default::default(),
            until: None,
            brush: None,
            dragging: false,
            pan_origin: None,
            base: 0,
            cursor: 0,
            history: VecDeque::new(),
            overview_bins: Default::default(),
            span: 0,
            latest: None,
            alerts: VecDeque::new(),
            count: 0,
            unread: false,
            trice_failed: false,
            hint: String::new(),
            failure: None,
            diagnostics: false,
            expanded: false,
            common_scale: false,
            hover: None,
            locked: None,
        }
    }
}
fn utc() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
impl Monitor {
    pub fn rows_in(&self, b: Bucket, rows: usize) -> Result<std::ops::Range<usize>, &'static str> {
        if b.first >= b.end {
            return Err("该区间没有收发日志");
        }
        if b.first < self.base || b.end - self.base > rows {
            return Err("区间日志已清空或部分淘汰，请缩小范围或查看记录文件");
        }
        Ok(b.first - self.base..b.end - self.base)
    }
    pub fn interrupt(&mut self) {
        self.boundary = true;
    }
    pub fn archive_error(&mut self, msg: String) {
        self.failure = Some((simulation::clock_text(utc()), msg.clone()));
        self.alert("自动记录", msg);
    }
    pub fn alert(&mut self, kind: &'static str, reason: String) {
        self.push(kind, reason, false, Instant::now(), true);
    }
    fn push(
        &mut self,
        kind: &'static str,
        reason: String,
        info: bool,
        at: Instant,
        merge: bool,
    ) -> usize {
        let now = Instant::now();
        let segment = if self.online { self.segment } else { 0 };
        if !info {
            self.unread = true;
            self.count += 1;
            if merge
                && let Some(a) = self.alerts.front_mut()
                && a.segment == segment
                && !a.info
                && a.kind == kind
                && a.message == reason
                && now.duration_since(a.last) < Duration::from_secs(2)
            {
                a.repeats += 1;
                a.last = now;
                a.anchor = self.latest;
                self.last_fault = a.number;
                return a.number;
            }
        }
        self.next_id += 1;
        if !info {
            self.last_fault = self.next_id;
        }
        self.alerts.push_front(Alert {
            number: self.next_id,
            segment,
            info,
            at,
            last: now,
            repeats: 1,
            time: simulation::clock_text(
                utc().saturating_sub(now.duration_since(at).as_millis() as u64),
            ),
            message: reason,
            kind,
            anchor: self.latest,
        });
        self.alerts.truncate(128);
        self.next_id
    }
    pub fn connected(&mut self, counts: [usize; 2], rows: usize) {
        let now = Instant::now();
        self.live_rates.connect(now, counts);
        self.segment += 1;
        self.online = true;
        // A failed open must not appear on the next successful connection's curve.
        self.sampled_alerts = self.count;
        self.cursor = self.base + rows;
        self.last = (now, counts);
        self.latest = None;
        self.boundary = !self.history.is_empty();
        self.push("连接", "连接已建立".into(), true, now, false);
    }
    pub fn disconnected(&mut self, counts: [usize; 2], rows: usize, error: Option<String>) {
        self.live_rates.disconnect(counts);
        self.stop_runs("已断开");
        if let Some(msg) = error {
            let kind = if msg.contains("溢出") {
                "溢出"
            } else if msg.contains("写入") {
                "发送"
            } else {
                "连接"
            };
            self.alert(kind, msg);
        } else {
            self.push("连接", "正常断开".into(), true, Instant::now(), false);
        }
        self.sample_inner(counts, rows, false);
        self.online = false;
        self.latest = None;
    }
    pub fn context(&self, a: &Alert) -> Result<Bucket, &'static str> {
        if a.segment == 0 {
            return Err("无关联连接段");
        }
        let padding = Duration::from_secs([5, 10, 30][self.radius]);
        let start = a.at.checked_sub(padding).unwrap_or(self.epoch);
        let end = a.last + padding;
        if self
            .trimmed
            .is_some_and(|(t, segment)| segment >= a.segment && t >= start)
        {
            return Err("历史采样已淘汰");
        }
        let mut b = Bucket::default();
        let i = self.history.partition_point(|(t, _)| *t < start);
        for (t, part) in self.history.range(i..) {
            if *t > end {
                break;
            }
            if part.segment == a.segment {
                b.merge(part);
            }
        }
        if b.seconds == 0. {
            return Err("暂无完整采样");
        }
        Ok(b)
    }
    pub fn change_rule(&mut self, i: usize, j: usize) {
        let setting = if i == 0 {
            &mut self.quiet
        } else {
            &mut self.burst
        };
        if *setting != j {
            *setting = j;
            self.end_run(i, "规则已修改");
        }
    }
    fn stop_runs(&mut self, state: &str) {
        for i in 0..2 {
            self.end_run(i, state);
        }
    }
    fn end_run(&mut self, i: usize, state: &str) {
        if let Some(id) = std::mem::take(&mut self.runs[i]).id
            && let Some(a) = self.alerts.iter_mut().find(|a| a.number == id)
        {
            a.message = a.message.replace("进行中", state);
        }
    }
    fn observe(&mut self, at: Instant, now: Instant, rx: usize, rate: usize) {
        let silence = [0, 3, 5, 10, 30][self.quiet];
        let limit = [0, 1024, 10240, 102400, 512000][self.burst];
        for (i, (active, delay, kind)) in [
            (silence > 0 && rx == 0, silence, "接收停顿"),
            (limit > 0 && rate >= limit, 2, "接收突发"),
        ]
        .into_iter()
        .enumerate()
        {
            if !active {
                self.end_run(i, "已恢复");
                continue;
            }
            let start = *self.runs[i].since.get_or_insert(at);
            let elapsed = now.duration_since(start).as_secs_f64();
            self.runs[i].peak = self.runs[i].peak.max(rate);
            if elapsed < delay as f64 {
                continue;
            }
            let msg = if i == 0 {
                format!("进行中 · {:.1} s 无接收", elapsed)
            } else {
                format!("进行中 · {:.1} s · 峰值 {} B/s", elapsed, self.runs[i].peak)
            };
            if let Some(id) = self.runs[i].id {
                if let Some(a) = self.alerts.iter_mut().find(|a| a.number == id) {
                    a.last = now;
                    a.message = msg;
                }
            } else {
                self.runs[i].id = Some(self.push(kind, msg, false, start, false));
            }
        }
    }
    pub fn restart(&mut self, counts: [usize; 2], rows: usize) {
        self.cursor = self.base + rows;
        self.last = (Instant::now(), counts);
        self.live_rates = Default::default();
        self.live_rates.connect(self.last.0, counts);
        self.stop_runs("已重置");
        self.trimmed = self
            .history
            .back()
            .map(|e| (e.0, e.1.segment))
            .or(self.trimmed);
        self.history.clear();
        self.overview_bins.set(None);
        self.epoch = self.last.0;
        self.sampled_alerts = self.count;
        self.latest = None;
        self.unlock();
        self.hint.clear();
    }
    pub fn discard(&mut self, n: usize) {
        self.base += n;
    }
    pub fn appended(&mut self, rows: usize, tx: bool) {
        self.latest = rows.checked_sub(1).map(|i| (self.base + i, tx));
    }
    pub fn clear_rows(&mut self, n: usize) {
        self.latest = None;
        self.discard(n);
        self.hint.clear();
        self.unlock();
        self.cursor = self.base;
    }
    pub fn sample(&mut self, counts: [usize; 2], rows: usize) -> [usize; 2] {
        self.sample_inner(counts, rows, true)
    }
    fn sample_inner(&mut self, counts: [usize; 2], rows: usize, detect: bool) -> [usize; 2] {
        let now = Instant::now();
        let (at, old) = std::mem::replace(&mut self.last, (now, counts));
        let seconds = now.duration_since(at).as_secs_f64().max(0.001);
        let bytes = std::array::from_fn(|i| counts[i].saturating_sub(old[i]));
        let peak = bytes.map(|n| (n as f64 / seconds).round() as usize);
        let end = self.base + rows;
        let time = utc();
        if detect {
            if seconds > 2.5 {
                self.stop_runs("采样中断");
            } else {
                self.observe(at, now, bytes[0], peak[0]);
            }
        }
        let alerts = self.count - self.sampled_alerts;
        self.sampled_alerts = self.count;
        self.overview_bins.set(None);
        self.history.push_back((
            now,
            Bucket {
                window: Some((at, now)),
                peak,
                bytes,
                seconds,
                first: self.cursor,
                end,
                time,
                start: time.saturating_sub(now.duration_since(at).as_millis() as u64),
                origin: [Peak {
                    time,
                    first: self.cursor,
                    end,
                }; 2],
                alerts,
                last_alert: if alerts > 0 { self.last_fault } else { 0 },
                gap: seconds > 2.5,
                segment: self.segment,
                boundary: std::mem::take(&mut self.boundary),
            },
        ));
        self.cursor = end;
        while self.history.len() > 3601
            || self
                .history
                .front()
                .is_some_and(|(t, _)| now.duration_since(*t).as_secs() >= 3600)
        {
            self.trimmed = self.history.pop_front().map(|v| (v.0, v.1.segment));
        }
        peak
    }
    pub fn unlock(&mut self) {
        self.locked = None;
        self.until = None;
        self.brush = None;
        self.dragging = false;
        self.hover = None;
        self.hint.clear();
    }
    pub fn interval(&self) -> Option<Bucket> {
        let (bins, j, _) = self.locked.as_ref()?;
        let (a, b) = self.brush.unwrap_or((*j, *j));
        let mut total = Bucket::default();
        for bin in &bins[a.min(b)..=a.max(b)] {
            total.merge(bin)
        }
        (total.seconds > 0.).then_some(total)
    }
    pub fn begin_drag(&mut self, j: usize, tx: bool) {
        let bins = self.chart();
        self.until = self.end_time();
        self.dragging = true;
        self.brush = Some((j, j));
        self.hover = None;
        self.hint.clear();
        self.locked = Some((Box::new(bins), j, tx));
    }
    pub fn drag_to(&mut self, j: usize) -> bool {
        if self.dragging
            && let Some((_, b)) = &mut self.brush
            && *b != j
        {
            *b = j;
            if let Some((_, cursor, _)) = &mut self.locked {
                *cursor = j;
            }
            return true;
        }
        false
    }
    fn end_time(&self) -> Option<Instant> {
        self.until.or_else(|| self.history.back().map(|v| v.0))
    }
    pub fn zoom(&mut self, span: usize) {
        let at = self.until;
        self.unlock();
        self.span = span;
        self.until = at;
    }
    // Track coordinates are fixed for the duration of a navigator gesture.
    pub fn extent(&self) -> Option<(Instant, Instant)> {
        Some((self.history.front()?.0, self.history.back()?.0))
    }
    pub fn navigate(&mut self, bounds: (Instant, Instant), fraction: f32) {
        let (lo, hi) = bounds;
        let span = Duration::from_secs(SPANS[self.span]);
        let duration = hi.duration_since(lo);
        if duration <= span {
            return;
        }
        let offset = (duration.mul_f32(fraction.clamp(0., 1.)) + span / 2).clamp(span, duration);
        self.unlock();
        self.until = Some(lo + offset);
    }
    pub fn step(&mut self, forward: bool) {
        let Some((lo, hi)) = self.extent() else {
            return;
        };
        let span = Duration::from_secs(SPANS[self.span]);
        let end = self.until.unwrap_or(hi);
        let next = if forward {
            end + span / 2
        } else {
            end.checked_sub(span / 2).unwrap_or(lo)
        };
        self.unlock();
        self.until = Some(next.max(lo + span).min(hi));
    }
    pub fn overview(&self) -> ([f32; 60], f32, f32) {
        let mut bins = [0f32; 60];
        let Some((lo, hi)) = self.extent() else {
            return (bins, 0., 1.);
        };
        let duration = hi.duration_since(lo).as_secs_f32().max(1.);
        let bins = if let Some(saved) = self.overview_bins.get() {
            saved
        } else {
            let mut max = 1f32;
            for (at, b) in &self.history {
                let j = ((at.duration_since(lo).as_secs_f32() / duration * 60.) as usize).min(59);
                bins[j] = bins[j].max(b.peak[0].max(b.peak[1]) as f32);
                max = max.max(bins[j]);
            }
            let scaled = bins.map(|v| v / max);
            self.overview_bins.set(Some(scaled));
            scaled
        };
        let right = self
            .until
            .unwrap_or(hi)
            .saturating_duration_since(lo)
            .as_secs_f32()
            / duration;
        let right = if self.until.is_none() { 1. } else { right };
        (
            bins,
            (right - SPANS[self.span] as f32 / duration).max(0.),
            right,
        )
    }
    pub fn chart(&self) -> [Bucket; 60] {
        self.locked
            .as_ref()
            .map_or_else(|| self.buckets(), |c| *c.0)
    }
    pub fn buckets(&self) -> [Bucket; 60] {
        self.window_buckets(self.end_time(), SPANS[self.span] / 60)
    }

    fn window_buckets(&self, end: Option<Instant>, step: u64) -> [Bucket; 60] {
        let mut out = [Bucket::default(); 60];
        let Some(now) = end else {
            return out;
        };
        // Keep old samples in the same time slots as the window advances.
        let slot = |t: Instant| t.saturating_duration_since(self.epoch).as_secs() / step;
        let newest = slot(now);
        let first = self
            .history
            .partition_point(|(t, _)| slot(*t).saturating_add(60) <= newest);
        for (t, b) in self.history.range(first..) {
            if *t > now {
                break;
            }
            let age = newest - slot(*t);
            if age < 60 {
                out[59 - age as usize].merge(b);
            }
        }
        out
    }
}
impl Lab {
    pub(super) fn finish_rate(&mut self, j: usize, cx: &mut Context<Self>) {
        let m = &mut self.sim_mut().monitor;
        if !m.dragging {
            return;
        }
        m.drag_to(j);
        m.dragging = false;
        if let Some((a, b)) = m.brush
            && a == b
        {
            m.brush = None;
            if let Some((bins, _, tx)) = &m.locked {
                let (bucket, tx) = (bins[j], *tx);
                if bucket.seconds == 0. {
                    m.unlock()
                } else {
                    self.locate_bucket(bucket, tx, cx)
                }
            }
        }
        cx.notify();
    }
    pub(super) fn rate_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let m = &mut self.sim_mut().monitor;
        let Some((bins, j, tx)) = &mut m.locked else {
            return;
        };
        match key {
            "escape" => m.unlock(),
            "end" => self.resume(cx),
            "enter" => {
                let target = (bins[*j], *tx);
                self.locate_bucket(target.0, target.1, cx)
            }
            _ => {
                let next = if key == "left" {
                    (0..*j).rev().find(|&k| bins[k].seconds > 0.)
                } else {
                    (*j + 1..60).find(|&k| bins[k].seconds > 0.)
                };
                if let Some(k) = next {
                    *j = k;
                    m.brush = None;
                    m.dragging = false;
                    m.hint = format!("Enter 定位 {} · Esc 解锁", if *tx { "TX" } else { "RX" });
                }
            }
        }
        cx.notify()
    }
    pub(super) fn locate_alert(&mut self, absolute: usize, tx: bool, cx: &mut Context<Self>) {
        self.sim_mut().monitor.unlock();
        self.locate_range(absolute, absolute + 1, tx, true, cx)
    }
    pub(super) fn locate_bucket(&mut self, b: Bucket, tx: bool, cx: &mut Context<Self>) {
        let peak = b.origin[usize::from(tx)];
        self.locate_range(peak.first, peak.end, tx, b.bytes[usize::from(tx)] != 0, cx)
    }
    fn locate_range(
        &mut self,
        start: usize,
        stop: usize,
        tx: bool,
        has_data: bool,
        cx: &mut Context<Self>,
    ) {
        let base = self.sim().monitor.base;
        let hint = if stop <= start || !has_data {
            "该时段此方向无新增日志"
        } else if stop <= base {
            "该时段日志已清空或淘汰"
        } else if self.analysis().applying {
            "过滤中，请稍后定位"
        } else {
            let doc = self.sim().incoming.as_ref().unwrap_or(&self.doc);
            let first = start.saturating_sub(base);
            let end = (stop - base).min(doc.lines());
            // Probe the pending snapshot without publishing it on a miss.
            if let Some(row) = (first..end).find(|&i| self.sim().matches_bucket(doc, i, tx)) {
                self.absorb_pending();
                let Some(pos) = self.visible(row) else { return };
                self.freeze();
                self.analysis_mut().selected = Some(row);
                self.analysis_mut().table_selected = Some(row);
                if self.mode == Mode::Hex {
                    self.jump(self.doc.start(row) / self.hex_stride(), cx)
                } else {
                    self.jump(pos, cx)
                }
                if start < base {
                    "部分已淘汰 · 定位到保留行"
                } else {
                    "已定位 · 按 End 恢复跟随"
                }
            } else {
                "当前过滤条件下无可见行"
            }
        };
        self.sim_mut().monitor.hint = hint.into();
        cx.notify();
    }
}

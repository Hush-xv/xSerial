//! Lifetime directional offsets are independent of UI projections and cache rotation.
use super::*;
use serial_app::watch::{Action, Report, Worker};
use serial_core::watch::{Batch, Hit, Rule, Run};
use std::collections::VecDeque;
#[derive(Default)]
pub(super) struct Session {
    pub trigger: Option<workbench::Trigger>,
    pub trigger_note: String,
    pub saving_trigger: bool,
    pub num_trigger: Option<serial_core::numeric::TriggerConfig>,
    pub num_trigger_hit: Option<serial_core::numeric::TriggerHit>,
    pub boundaries: VecDeque<u64>,
    pub visible_start: u64,
    pub cache:Option<session_cache::Cache>,
    pub cache_open:bool,
    pub storage:session_cache::Config,
    pub storage_form:Option<[Entity<InputState>;4]>,
    pub trend: trend::Trend,
    pub replay: Option<trend::Replay>,
    pub binary_ids: Vec<u64>,
    pub derived: Vec<serial_core::dsp::DerivedSpec>,
    pub worker: Option<Worker>,
    pub rules: Vec<Rule>,
    pub report: Report,
    pub clock: Option<Instant>,
    last_rx: Option<(Instant, u64)>,
    received: u64,
    pub committed: [u64; 2],
    segment: usize,
    online: bool,
    next: u64,
    poll_at: Option<Instant>,
    pub message: String,
    pub detail: Option<u64>,
    pub historical: Option<usize>,
    pub seconds: usize,
    pub intervals: bool,
    pub confirm: Option<(u64, bool)>,
    pub page: usize,
}
impl Session {
    pub fn connection(&mut self, on: bool) {
        if self.online == on {
            return;
        }
        self.online = on;
        if on {
            self.segment += 1;
        }
        self.received = self.committed[0];
        self.last_rx = None;
        self.historical = None;
        self.page = 0;
        self.event(if on{2}else{3});
        self.send(Action::Connect(on.then_some(self.segment)));
    }
    fn event(&mut self,kind:u8){
        let offset = self.committed.iter().sum();
        if self.boundaries.back() != Some(&offset) {
            self.boundaries.push_back(offset);
            if self.boundaries.len() > 1024 { self.boundaries.pop_front(); }
        }
        if self.trigger.take().is_some() {
            self.trigger_note = "连接、线路或日志已变化 · 触发已停止".into();
        }
        if let Some(c)=&mut self.cache{c.push(kind,0,offset,self.segment,&[])}
    }
    pub fn interrupt(&mut self) {
        self.event(4);
        self.last_rx = None;
        self.clock = None;
        self.send(Action::RxBoundary);
    }
    pub fn clear(&mut self) {
        self.visible_start = self.committed.iter().sum();
        self.event(5);self.send(Action::Clear);
        self.message.clear();
    }
    fn send(&mut self, a: Action) {
        if let Some(w) = &mut self.worker {
            w.send(a)
        }
    }
    pub fn raw(&mut self, ms: u64, at: Instant, data: &[u8]) {
        let start = self.received;
        self.received += data.len() as u64;
        self.last_rx = Some((at, ms));
        if let Some(w) = &mut self.worker
            && self
                .rules
                .iter()
                .any(|r| !r.paused && !r.frame && r.direction != 1)
        {
            w.feed(
                Batch {
                    at,
                    ms,
                    start,
                    tx: false,
                    frame: false,
                },
                data,
            );
        }
    }
    pub fn commit(&mut self, ms: u64, tx: bool, bytes: &[u8], complete: bool) {
        if let Some(trigger) = &mut self.trigger {
            trigger.record(self.committed.iter().sum(), tx, bytes);
        }
        let d = tx as usize;
        let start = self.committed[d];
        self.committed[d] += bytes.len() as u64;
        let (at, ms) = if tx {
            (self.clock.take().unwrap_or_else(Instant::now), ms)
        } else {
            self.received = self.received.max(self.committed[0]);
            self.last_rx.unwrap_or_else(|| (Instant::now(), ms))
        };
        if let Some(c)=&mut self.cache{c.push(tx as u8,ms,self.committed.iter().sum::<u64>()-bytes.len() as u64,self.segment,bytes)}
        if let Some(w) = &mut self.worker
            && (self.trend.channels.iter().any(|c| c.tx == tx)
                || self.rules.iter().any(|r| {
                    !r.paused
                        && if tx {
                            r.direction != 0
                        } else {
                            r.frame && r.direction != 1
                        }
                }))
        {
            w.feed_part(
                Batch {
                    at,
                    ms,
                    start,
                    tx,
                    frame: true,
                },
                bytes,
                self.committed.iter().sum::<u64>() - bytes.len() as u64,
                complete,
            );
        }
    }
    #[cfg(feature = "motion-bench")]
    pub fn poll(&mut self, now: Instant) -> bool {
        self.poll_display(now, false)
    }
    pub fn poll_display(&mut self, now: Instant, new_frame: bool) -> bool {
        if let Some(w) = &mut self.worker
            && w.detail != self.detail
        {
            w.detail = self.detail;
            self.poll_at = None;
        }
        // Request at most one numeric snapshot per data frame. Worker::poll
        // keeps a single request in flight, including during a receive burst.
        let due = new_frame || self.poll_at.is_none_or(|t| now >= t);
        if due {
            self.poll_at = Some(now + Duration::from_millis(250));
        }
        if let Some(w) = &mut self.worker
            && let Some(v) = w.poll(due)
        {
            self.report = v;
            if let Some(hit) = w.trigger_hit
                && hit.frozen
                && self.num_trigger_hit.is_none_or(|prev| !prev.frozen)
            {
                let frozen_series = w.numeric.clone();
                let ch_name = self
                    .trend
                    .channels
                    .iter()
                    .find(|c| c.map.id == hit.channel_id)
                    .map(|c| c.map.name.as_str())
                    .unwrap_or("通道");
                self.trend.frozen = Some(frozen_series);
                self.trend.locked = true;
                self.trend.cursor = Some(hit.sample);
                self.trend.selected = Some(hit.channel_id);
                self.num_trigger_hit = Some(hit);
                self.message = format!(
                    "数值触发命中 · {} = {:.4}（后采 {} 点已自动冻结）",
                    ch_name, hit.value, hit.captured_post
                );
            }
            return true;
        }
        false
    }
    pub fn set_numeric_trigger(&mut self, cfg: Option<serial_core::numeric::TriggerConfig>) {
        self.num_trigger = cfg;
        self.num_trigger_hit = None;
        self.send(Action::SetTrigger(cfg));
        self.poll_at = None;
    }
    pub fn runs(&self, id: u64) -> Option<&VecDeque<Run>> {
        self.report.iter().find(|e| e.0 == id).map(|e| &e.1)
    }
    pub fn save(&mut self, mut r: Rule, reset: bool) {
        if self.worker.is_none() {
            match Worker::start(self.online.then_some(self.segment)) {
                Ok(w) => self.worker = Some(w),
                Err(e) => {
                    self.message = e.to_string();
                    return;
                }
            }
        }
        self.message.clear();
        self.confirm = None;
        let index = self.rules.iter().position(|v| v.id == r.id);
        if index.is_none() && self.rules.len() + self.trend.channels.len() >= 16 {
            self.message = "最多 16 项".into();
            return;
        }
        if reset || index.is_none() {
            if index.is_some() {
                self.send(Action::Remove(r.id));
            }
            self.next += 1;
            r.id = self.next;
            self.historical = None;
            self.page = 0;
            if self.detail.is_some() {
                self.detail = Some(r.id);
            }
        }
        if let Some(i) = index {
            self.rules[i] = r.clone()
        } else {
            self.rules.push(r.clone())
        }
        self.send(Action::Set(Box::new(r)));
        self.poll_at = None;
    }
    pub fn remove(&mut self, id: u64) {
        if let Some(file) = &mut self.replay {
            file.channels.retain(|(key, _)| *key != id);
        }
        self.binary_ids.retain(|v| *v != id);
        let mut dropped = vec![id];
        let mut changed = true;
        while changed {
            changed = false;
            self.derived.retain(|d| {
                let drop_it =
                    dropped.contains(&d.id) || dropped.iter().any(|&x| d.depends_on(x));
                if drop_it {
                    if !dropped.contains(&d.id) {
                        dropped.push(d.id);
                    }
                    changed = true;
                    false
                } else {
                    true
                }
            });
        }
        if self
            .num_trigger
            .is_some_and(|c| dropped.contains(&c.channel_id))
        {
            self.num_trigger = None;
            self.num_trigger_hit = None;
        }
        for &cid in &dropped {
            self.trend.remove(cid);
        }
        self.rules.retain(|r| r.id != id);
        self.send(Action::Remove(id));
        if self.rules.is_empty() && self.trend.channels.is_empty() {
            self.worker = None;
            self.report.clear();
        }
        self.detail = None;
        self.confirm = None;
        self.message.clear();
    }
    pub fn add_derived(
        &mut self,
        op: serial_core::dsp::DerivedOp,
        src_a: u64,
        src_b: Option<u64>,
        unit_override: String,
    ) -> Result<u64, String> {
        if self.rules.len() + self.trend.channels.len() >= 16 {
            return Err("观察项合计最多 16 个".into());
        }
        let (a_name, a_unit, a_tx) = self
            .trend
            .channels
            .iter()
            .find(|c| c.map.id == src_a)
            .map(|c| (c.map.name.clone(), c.map.unit.clone(), c.tx))
            .ok_or("源通道 A 不存在")?;
        let ch_b = if op.is_binary() {
            let bid = src_b.ok_or("双通道运算需选择通道 B")?;
            Some(
                self.trend
                    .channels
                    .iter()
                    .find(|c| c.map.id == bid)
                    .map(|c| (c.map.id, c.map.name.clone(), c.map.unit.clone()))
                    .ok_or("源通道 B 不存在")?,
            )
        } else {
            None
        };
        if self.worker.is_none() {
            self.worker = Some(
                Worker::start(self.online.then_some(self.segment))
                    .map_err(|e| e.to_string())?,
            );
        }
        let max_id = self
            .trend
            .channels
            .iter()
            .map(|c| c.map.id)
            .chain(self.rules.iter().map(|r| r.id))
            .max()
            .unwrap_or(0);
        self.next = self.next.max(max_id) + 1;
        let id = self.next;
        let tag = op.short_tag();
        let (name, group_label) = if let Some((_, b_name, _)) = &ch_b {
            (
                format!("{a_name}{tag}{b_name}"),
                format!("衍生 · {a_name}{tag}{b_name}"),
            )
        } else {
            (
                format!("{a_name} · {tag}"),
                format!("衍生 · {tag}({a_name})"),
            )
        };
        let trimmed_unit = unit_override.trim();
        let unit = if !trimmed_unit.is_empty() {
            trimmed_unit.chars().take(12).collect()
        } else {
            infer_derived_unit(
                op,
                &a_unit,
                ch_b.as_ref().map(|(_, _, u)| u.as_str()),
            )
        };
        let spec = serial_core::dsp::DerivedSpec {
            id,
            op,
            src_a,
            src_b: ch_b.as_ref().map(|(bid, _, _)| *bid),
            name: name.clone(),
            unit: unit.clone(),
        };
        self.trend.channels.push(trend::Channel {
            source: Arc::from("衍生计算（无损）"),
            codec: 0,
            map: serial_core::numeric::Mapping {
                id,
                group: group_label,
                name,
                unit,
                scale: 1.0,
                offset: 0.0,
            },
            tx: a_tx,
            visible: true,
        });
        // If the viewport is currently frozen, backfill the frozen snapshot immediately
        // so the newly added derived curve renders without requiring resume.
        if let Some(frozen) = &mut self.trend.frozen {
            let limit = trend::capacity_limit(self.trend.capacity, self.trend.custom_limit);
            let mut tmp = serial_core::dsp::DerivedChannel::new(spec.clone(), limit);
            if let Some(sa) = frozen.iter().find(|(cid, _)| *cid == src_a).map(|(_, s)| s) {
                let sb = spec
                    .src_b
                    .and_then(|bid| frozen.iter().find(|(cid, _)| *cid == bid).map(|(_, s)| s));
                tmp.backfill(sa, sb);
            }
            frozen.retain(|(cid, _)| *cid != id);
            frozen.push((id, tmp.series));
        }
        self.derived.push(spec.clone());
        self.send(Action::AddDerived(spec));
        self.poll_at = None;
        self.message = "已添加无损衍生通道（原始通道数值不受影响）".into();
        Ok(id)
    }
}

fn infer_derived_unit(
    op: serial_core::dsp::DerivedOp,
    a_unit: &str,
    b_unit: Option<&str>,
) -> String {
    let a = a_unit.trim();
    let b = b_unit.map(str::trim).unwrap_or("");
    match op {
        serial_core::dsp::DerivedOp::Mul => match (a, b) {
            ("V", "A") | ("A", "V") => "W".into(),
            ("V", "mA") | ("mA", "V") | ("mV", "A") | ("A", "mV") => "mW".into(),
            ("mV", "mA") | ("mA", "mV") => "uW".into(),
            _ => String::new(),
        },
        serial_core::dsp::DerivedOp::Div => match (a, b) {
            ("V", "A") | ("mV", "mA") => "Ω".into(),
            ("V", "mA") => "kΩ".into(),
            _ => String::new(),
        },
        _ => a.to_owned(),
    }
}

impl Session {
    pub fn observe(
        &mut self,
        re: regex::Regex,
        tx: bool,
        codec: u8,
        fields: Vec<serial_core::numeric::Mapping>,
    ) {
        let source = Arc::from(re.as_str());
        self.install_channels(source, tx, codec, fields, |fields| {
            serial_core::numeric::Extractor::new(re, tx, codec, fields)
        });
    }
    pub fn observe_binary(&mut self, decoder: serial_core::numeric::binary::Decoder,
        fields: Vec<serial_core::numeric::Mapping>) {
        if !self.binary_ids.is_empty() { return; }
        let first = self.trend.channels.len();
        self.install_channels("二进制协议".into(), false, 0, fields, |fields| {
            serial_core::numeric::Extractor::binary(decoder, fields)
        });
        self.binary_ids = self.trend.channels[first..].iter().map(|c| c.map.id).collect();
    }
    fn install_channels(&mut self, source: Arc<str>, tx: bool, codec: u8,
        mut fields: Vec<serial_core::numeric::Mapping>,
        make: impl FnOnce(Vec<serial_core::numeric::Mapping>) -> serial_core::numeric::Extractor,
    ) {
        if fields.is_empty() || fields.len() + self.rules.len() + self.trend.channels.len() > 16 {
            self.message = "请勾选通道，观察项合计最多 16 个".into();
            return;
        }
        if self.worker.is_none() {
            match Worker::start(self.online.then_some(self.segment)) {
                Ok(w) => self.worker = Some(w),
                Err(e) => {
                    self.message = e.to_string();
                    return;
                }
            }
        }
        for field in &mut fields {
            self.next += 1;
            field.id = self.next;
            self.trend.channels.push(trend::Channel {
                source:source.clone(), codec,
                map: field.clone(),
                tx,
                visible: true,
            });
        }
        self.send(Action::Capacity(trend::capacity_limit(
            self.trend.capacity,
            self.trend.custom_limit,
        )));
        self.send(Action::Observe(Box::new(make(fields))));
        self.message.clear();
        self.poll_at = None;
    }
}
pub(super) struct Form {
    pub numeric: Option<trend::Editor>,
    pub name: Entity<InputState>,
    pub value: Entity<InputState>,
    pub draft: Option<Rule>,
}
impl Form {
    pub fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        Self {
            numeric: None,
            name: practical::field("", w, cx),
            value: practical::field("", w, cx),
            draft: None,
        }
    }
    pub fn edit(&mut self, r: Rule, w: &mut Window, cx: &mut Context<Console>) {
        self.numeric = None;
        self.name
            .update(cx, |v, cx| v.set_value(r.name.clone(), w, cx));
        self.value
            .update(cx, |v, cx| v.set_value(r.text.clone(), w, cx));
        self.draft = Some(r);
    }
    pub fn read(&self, cx: &App) -> Rule {
        let mut r = self.draft.clone().unwrap();
        r.text = self.value.read(cx).value().to_string();
        r.name = self.name.read(cx).value().trim().to_string();
        if r.name.is_empty() {
            r.name = r.text.chars().take(24).collect();
        }
        r
    }
}
impl Lab {
    pub(super) fn watch_locate(&mut self, h: Hit, len: usize, cx: &mut Context<Self>) {
        let result = self.watch_ranges(h, len);
        match result {
            Err(reason) => self.sim_mut().watch.message = reason.into(),
            Ok((i, marks)) => {
                self.absorb_pending();
                self.freeze();
                let start = marks[0].start;
                self.selection = Default::default();
                if marks.len() == 1 {
                    self.selection.start(start, false);
                    self.selection.end = marks[0].end;
                    self.selection.dragging = false;
                }
                self.found = Some(i);
                let a = self.analysis_mut();
                a.byte_origin = start;
                a.selected = Some(i);
                a.table_selected = Some(i);
                a.watch_marks = marks;
                if self.mode == Mode::Hex {
                    self.jump(start / self.hex_stride(), cx)
                } else {
                    self.seek(start, cx)
                }
                self.sim_mut().watch.message = format!("已定位第 {} 行 · End 恢复跟随", i + 1);
            }
        }
        cx.notify()
    }
    fn watch_ranges(
        &self,
        h: Hit,
        len: usize,
    ) -> Result<(usize, Vec<std::ops::Range<usize>>), &'static str> {
        if self.analysis().applying {
            return Err("过滤完成后再定位");
        }
        let s = self.sim();
        let doc = s.incoming.as_ref().unwrap_or(&self.doc);
        let mut end = s.watch.committed[h.tx as usize];
        if h.end > end {
            return Err("等待日志入库");
        }
        let start = h.end - len as u64;
        let mut marks: Vec<std::ops::Range<usize>> = vec![];
        for i in (0..doc.lines()).rev() {
            if s.latest_tx(i) != h.tx {
                continue;
            }
            let left = doc.start(i);
            let lo = end - (doc.start(i + 1) - left) as u64;
            if lo < h.end && end > start {
                if self.mode != Mode::Hex && !s.matches_bucket(doc, i, h.tx) {
                    return Err("命中被过滤隐藏，请先调整过滤条件");
                }
                let range =
                    left + (start.max(lo) - lo) as usize..left + (h.end.min(end) - lo) as usize;
                if let Some(prev) = marks.last_mut()
                    && range.end == prev.start
                {
                    prev.start = range.start
                } else {
                    marks.push(range)
                }
            }
            if lo <= start {
                marks.reverse();
                return Ok((i, marks));
            }
            end = lo;
        }
        Err("原文已清空或淘汰")
    }
}

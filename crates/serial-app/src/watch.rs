//! One worker per observing tab. Keep edits and lifecycle ordered with batches.
use serial_core::numeric::{Extractor, NumericTrigger, Series, TriggerConfig, TriggerHit};
use serial_core::watch::{Batch, Matcher, Rule, Run};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Instant,
};

pub enum Action {
    Capacity(usize),
    Observe(Box<Extractor>),
    Set(Box<Rule>),
    SetTrigger(Option<TriggerConfig>),
    Remove(u64),
    Connect(Option<usize>),
    RxBoundary,
    Clear,
    Poll(Option<u64>),
    Data(Batch, Vec<u8>, u64, bool),
}
pub type Report = Vec<(u64, VecDeque<Run>)>;
type BinaryReport = Option<(u64, serial_core::numeric::binary::Stats)>;
type WorkerOutput = (Report, Vec<(u64, Series)>, BinaryReport, Option<TriggerHit>);
pub struct Worker {
    pub binary: BinaryReport,
    pub trigger_hit: Option<TriggerHit>,
    tx: mpsc::Sender<(Instant, [u64; 3], Action)>,
    rx: mpsc::Receiver<WorkerOutput>,
    pub numeric: Vec<(u64, Series)>,
    pending: Arc<AtomicUsize>,
    skipped: [u64; 3],
    waiting: bool,
    pub failed: bool,
    pub detail: Option<u64>,
}
impl Worker {
    pub fn start(segment: Option<usize>) -> std::io::Result<Self> {
        let (tx, input) = mpsc::channel::<(Instant, [u64; 3], Action)>();
        let (output, rx) = mpsc::sync_channel(1);
        let pending = Arc::new(AtomicUsize::new(0));
        let busy = pending.clone();
        std::thread::Builder::new()
            .name("log-watch".into())
            .spawn(move || {
                let mut items: Vec<Matcher> = vec![];
                let mut capacity = 65536;
                let mut numeric: Vec<Extractor> = vec![];
                let mut num_trigger: Option<NumericTrigger> = None;
                let mut connected = segment;
                while let Ok((t, miss, a)) = input.recv() {
                    if miss != [0; 3] {
                        for m in &mut numeric {
                            m.interrupt(miss);
                        }
                        for m in &mut items {
                            let rx = if m.rule.direction == 1 {
                                0
                            } else {
                                miss[m.rule.frame as usize]
                            };
                            let tx = if m.rule.direction == 0 { 0 } else { miss[2] };
                            if !m.rule.paused && rx + tx > 0 {
                                m.break_stream(t, rx + tx);
                            }
                        }
                    }
                    match a {
                        Action::Capacity(v) => {
                            capacity = v;
                            for m in &mut numeric {
                                for (_, s) in &mut m.channels {
                                    s.limit = v
                                }
                            }
                        }
                        Action::Observe(mut m) => {
                            for (_, s) in &mut m.channels {
                                s.limit = capacity
                            }
                            m.connect(connected);
                            numeric.push(*m)
                        }
                        Action::Data(batch, bytes, origin, complete) => {
                            let target_ch = num_trigger
                                .as_ref()
                                .filter(|tr| !tr.frozen())
                                .map(|tr| tr.config.channel_id);
                            for m in &mut numeric {
                                let before = target_ch.and_then(|cid| {
                                    m.channels
                                        .iter()
                                        .position(|(c, _)| c.id == cid)
                                        .map(|idx| {
                                            let s = &m.channels[idx].1;
                                            (idx, s.points.len() as u64 + s.evicted)
                                        })
                                });
                                m.feed_part(batch, &bytes, origin, complete);
                                if let (Some((idx, prev_total)), Some(tr)) =
                                    (before, num_trigger.as_mut())
                                {
                                    let (c, s) = &m.channels[idx];
                                    let now_total = s.points.len() as u64 + s.evicted;
                                    let added = now_total
                                        .saturating_sub(prev_total)
                                        .min(s.points.len() as u64)
                                        as usize;
                                    let start_i = s.points.len() - added;
                                    for sample in s.points.range(start_i..s.points.len()) {
                                        tr.inspect(c.id, *sample);
                                        if tr.frozen() {
                                            break;
                                        }
                                    }
                                }
                            }
                            for m in &mut items {
                                m.feed(batch, &bytes);
                            }
                            busy.fetch_sub(bytes.len() + 1024, Ordering::Release);
                        }
                        Action::SetTrigger(cfg) => {
                            num_trigger = cfg.map(NumericTrigger::new);
                        }
                        Action::Set(rule) => {
                            let rule = *rule;
                            if let Some(m) = items.iter_mut().find(|m| m.rule.id == rule.id) {
                                if m.rule.paused != rule.paused {
                                    m.enable(!rule.paused, t);
                                }
                                m.rule.name = rule.name;
                            } else if let Ok(mut m) = Matcher::new(rule) {
                                m.connect(connected, t);
                                items.push(m);
                            }
                        }
                        Action::Remove(id) => {
                            items.retain(|m| m.rule.id != id);
                            for m in &mut numeric {
                                m.remove(id);
                            }
                            numeric.retain(|m| !m.channels.is_empty());
                            if num_trigger
                                .as_ref()
                                .is_some_and(|tr| tr.config.channel_id == id)
                            {
                                num_trigger = None;
                            }
                        }
                        Action::Connect(id) => {
                            for m in &mut numeric {
                                m.connect(id);
                            }
                            if let Some(tr) = &mut num_trigger {
                                tr.on_boundary();
                            }
                            connected = id;
                            for m in &mut items {
                                m.connect(id, t);
                            }
                        }
                        Action::RxBoundary => {
                            for m in &mut numeric {
                                m.rx_boundary();
                            }
                            if let Some(tr) = &mut num_trigger {
                                tr.on_boundary();
                            }
                            for m in &mut items {
                                if m.rule.direction != 1 {
                                    m.break_stream(t, 0);
                                }
                            }
                        }
                        Action::Clear => {
                            for m in &mut numeric {
                                m.boundary(serial_core::numeric::CLEAR);
                            }
                            if let Some(tr) = &mut num_trigger {
                                tr.on_boundary();
                            }
                            for m in &mut items {
                                m.break_stream(t, 0);
                            }
                        }
                        Action::Poll(detail) => {
                            if output
                                .send((
                                    items
                                        .iter()
                                        .map(|m| {
                                            (
                                                m.rule.id,
                                                if Some(m.rule.id) == detail {
                                                    m.runs.clone()
                                                } else {
                                                    m.runs
                                                        .front()
                                                        .map(Run::preview)
                                                        .into_iter()
                                                        .collect()
                                                },
                                            )
                                        })
                                        .collect(),
                                    numeric
                                        .iter()
                                        .flat_map(|m| {
                                            m.channels.iter().map(|(c, s)| (c.id, s.clone()))
                                        })
                                        .collect(),
                                    numeric.iter().find_map(|m| {
                                        Some((m.channels.first()?.0.id, m.binary.as_ref()?.stats.clone()))
                                    }),
                                    num_trigger.as_ref().and_then(NumericTrigger::hit),
                                ))
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            tx,
            rx,
            pending,
            skipped: [0; 3],
            waiting: false,
            failed: false,
            numeric: vec![],
            binary: None,
            trigger_hit: None,
            detail: None,
        })
    }
    pub fn send(&mut self, a: Action) {
        if self
            .tx
            .send((Instant::now(), std::mem::take(&mut self.skipped), a))
            .is_err()
        {
            self.failed = true
        }
    }
    pub fn feed(&mut self, b: Batch, data: &[u8]) {
        self.feed_record(b, data, 0)
    }
    pub fn feed_record(&mut self, b: Batch, data: &[u8], origin: u64) {
        self.feed_part(b, data, origin, false)
    }
    pub fn feed_part(&mut self, b: Batch, data: &[u8], origin: u64, complete: bool) {
        if self.failed {
            return;
        }
        let weight = data.len() + 1024;
        if self.pending.load(Ordering::Acquire) + weight > 2 * 1024 * 1024 {
            self.skipped[if b.tx { 2 } else { b.frame as usize }] += data.len() as u64;
            return;
        }
        self.pending.fetch_add(weight, Ordering::Relaxed);
        self.send(Action::Data(b, data.to_vec(), origin, complete));
    }
    pub fn poll(&mut self, request: bool) -> Option<Report> {
        let next = match self.rx.try_recv() {
            Ok((v, numeric, binary, trigger_hit)) => {
                self.binary = binary;
                self.numeric = numeric;
                self.trigger_hit = trigger_hit;
                self.waiting = false;
                Some(v)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.failed = true;
                None
            }
            _ => None,
        };
        if request && !self.waiting {
            self.waiting = true;
            self.send(Action::Poll(self.detail));
        }
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_core::numeric::{Mapping, TriggerKind, compile};
    use std::time::Duration;

    #[test]
    fn worker_numeric_trigger_captures_post_samples_and_reports_freeze() {
        let mut w = Worker::start(Some(1)).unwrap();
        let ext = Extractor::new(
            compile("V=", true).unwrap(),
            false,
            0,
            vec![Mapping {
                id: 9,
                group: "value".into(),
                name: "VBUS".into(),
                unit: "V".into(),
                scale: 1.0,
                offset: 0.0,
            }],
        );
        w.send(Action::Observe(Box::new(ext)));
        w.send(Action::SetTrigger(Some(TriggerConfig {
            channel_id: 9,
            kind: TriggerKind::Below {
                threshold: 4.5,
                hysteresis: 0.2,
            },
            hold_ms: 0,
            post_samples: 2,
        })));
        let now = Instant::now();
        w.feed_record(
            Batch { at: now, ms: 10, start: 0, tx: false, frame: true },
            b"V=5.0\nV=4.2\nV=4.3\nV=4.4\n",
            0,
        );
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if w.poll(true).is_some() && w.trigger_hit.is_some_and(|h| h.frozen) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let hit = w.trigger_hit.expect("expected frozen trigger hit");
        assert!(hit.frozen);
        assert_eq!(hit.channel_id, 9);
        assert_eq!(hit.captured_post, 2);
        assert!((hit.value - 4.2).abs() < 1e-9);
    }
}

//! One worker per observing tab. Keep edits and lifecycle ordered with batches.
use serial_core::numeric::{Extractor, Series};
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
    Remove(u64),
    Connect(Option<usize>),
    RxBoundary,
    Clear,
    Poll(Option<u64>),
    Data(Batch, Vec<u8>, u64, bool),
}
pub type Report = Vec<(u64, VecDeque<Run>)>;
type BinaryReport = Option<(u64, serial_core::numeric::binary::Stats)>;
type WorkerOutput = (Report, Vec<(u64, Series)>, BinaryReport);
pub struct Worker {
    pub binary: BinaryReport,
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
                            for m in &mut numeric {
                                m.feed_part(batch, &bytes, origin, complete);
                            }
                            for m in &mut items {
                                m.feed(batch, &bytes);
                            }
                            busy.fetch_sub(bytes.len() + 1024, Ordering::Release);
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
                        }
                        Action::Connect(id) => {
                            for m in &mut numeric {
                                m.connect(id);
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
            Ok((v, numeric, binary)) => {
                self.binary = binary;
                self.numeric = numeric;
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

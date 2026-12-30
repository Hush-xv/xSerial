//! Nonblocking observation of four independent bounded RX histories.
use super::*;
use serial_app::{Config, Metrics, Monitor, run};
use serial_core::history::History;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

struct Source {
    monitor: Monitor,
    job: Option<thread::JoinHandle<std::io::Result<Metrics>>>,
}
pub(super) struct Live {
    sources: Vec<Source>,
    stop: Arc<AtomicBool>,
    current: usize,
    published: u64,
    totals: [u64; 4],
    paused: bool,
    done: bool,
    failed: bool,
    pub(super) history: Arc<History>,
}
impl Live {
    pub(super) fn start(seconds: u64, mixed: bool, burst: bool) -> Self {
        Self::launch(seconds, mixed, burst, None)
    }
    pub(super) fn launch(
        seconds: u64,
        mixed: bool,
        burst: bool,
        capture: Option<&std::path::Path>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mut sources = Vec::new();
        for port in 0..4 {
            let monitor = Monitor::default();
            let source = monitor.clone();
            let quit = stop.clone();
            let rate = if mixed {
                serial_app::RATES[port as usize]
            } else {
                600_000
            };
            let mut cfg = Config::new(port, rate, seconds);
            cfg.burst = burst;
            cfg.folder = capture.map(std::path::Path::to_owned);
            if capture.is_some() {
                cfg.record_from = seconds / 2 * rate;
            }
            let job = thread::spawn(move || {
                let folder = cfg.folder.clone();
                let first = cfg.record_from;
                let m = run(cfg, source, quit.clone())?;
                if let Some(dir) = folder {
                    if quit.load(Ordering::Acquire)
                        || m.generated != seconds * rate
                        || m.recorded != seconds * rate - first
                    {
                        return Err(std::io::Error::other("incomplete trial capture"));
                    }
                    serial_app::replay_from(&dir, port, first, m.recorded)?;
                    println!("replay port={port} first={first} bytes={} OK", m.recorded);
                }
                Ok(m)
            });
            sources.push(Source {
                monitor,
                job: Some(job),
            });
        }
        Self {
            sources,
            stop,
            current: 0,
            published: 0,
            totals: [0; 4],
            paused: false,
            done: false,
            failed: false,
            history: Arc::new(History::new(0)),
        }
    }
    pub(super) fn stats(&self) -> (u64, u64, bool) {
        (self.published, self.totals[self.current], self.failed)
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Workers check cancellation on the next source tick, without blocking the UI.
    }
}
impl Lab {
    pub(super) fn exercise_live(&mut self, step: u64, cx: &mut Context<Self>) {
        if step == 2 {
            self.freeze();
            self.selection.all(self.byte_count().min(64));
        } else if step == 33 {
            let l = self.live.as_ref().unwrap();
            println!(
                "paused={} published={} received={} expired={}",
                l.paused,
                l.published,
                l.totals[l.current],
                self.status == "选区已过期"
            );
            self.select_port(0, cx);
        } else if step >= 35 && step.is_multiple_of(2) {
            let l = self.live.as_ref().unwrap();
            let port = (l.current + 1) % 4;
            self.select_port(port, cx);
            let l = self.live.as_ref().unwrap();
            println!(
                "step={step} port={port} base={} published={} received={}",
                self.base, l.published, l.totals[port]
            );
        }
        cx.notify();
    }
    pub(super) fn live_running(&self) -> bool {
        self.live.as_ref().is_some_and(|l| !l.done)
    }
    pub(super) fn byte_count(&self) -> usize {
        self.live.as_ref().map_or_else(
            || self.doc.byte_len(),
            |l| l.published.saturating_sub(self.base) as usize,
        )
    }
    pub(super) fn refresh_live(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if live.done {
            return;
        }
        let old = live.totals;
        let mut complete = true;
        for (port, source) in live.sources.iter_mut().enumerate() {
            if source.job.as_ref().is_some_and(|job| job.is_finished())
                && let Some(job) = source.job.take()
            {
                match job.join() {
                    Ok(Ok(m)) => {
                        live.failed |= m.dropped != 0 || m.generated != m.verified;
                        println!("live port={port} {m:?}");
                    }
                    Ok(Err(e)) => {
                        live.failed = true;
                        eprintln!("offline source {port} failed: {e}");
                    }
                    Err(_) => {
                        live.failed = true;
                        eprintln!("offline source {port} failed");
                    }
                }
            }
            complete &= source.job.is_none();
            let snapshot = match source.monitor.try_lock() {
                Ok(s) => s,
                Err(std::sync::TryLockError::WouldBlock) => {
                    complete = false;
                    continue;
                }
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    live.failed = true;
                    continue;
                }
            };
            let span = snapshot.history.span();
            live.totals[port] = span.end;
            live.failed |= snapshot.metrics.dropped != 0;
            if port != live.current {
                continue;
            }
            if live.paused {
                if !self.selection.range().is_empty()
                    && self.base + (self.selection.range().start as u64) < span.start
                {
                    self.status = "选区已过期".into();
                    self.selection = selection::Anchor::default();
                    self.generation += 1;
                }
                continue;
            }
            if live.published != span.end {
                // Clone references only. A paused view holds at most one additional 16 MiB snapshot.
                live.history = Arc::new(snapshot.history.clone());
                self.base = span.start;
                live.published = span.end;
                self.uniform.scroll_to_bottom();
            }
        }
        live.done = complete;
        if complete || old != live.totals {
            cx.notify();
        }
    }
    pub(super) fn live_bar(&self, cx: &mut Context<Self>) -> Div {
        let live = self.live.as_ref().expect("live");
        let mut bar = div()
            .flex()
            .items_center()
            .p_2()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child("xSerial   /   模拟 RX");
        for i in 0..4 {
            let button = Button::new(("port", i))
                .label(format!("通道 {}", i + 1))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_port(i, cx);
                }));
            bar = bar.child(if i == live.current {
                button.primary()
            } else {
                button
            });
        }
        bar.child(
            Button::new("pause")
                .label(if live.paused {
                    "恢复跟随"
                } else {
                    "暂停显示"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(live) = &mut this.live {
                        live.paused = !live.paused;
                        if !live.paused {
                            let active = live.current;
                            this.select_port(active, cx);
                        }
                    }
                    cx.notify();
                })),
        )
        .child(if live.failed {
            "数据异常"
        } else if live.done {
            "模拟结束"
        } else if live.paused {
            "仍在接收"
        } else {
            "正在接收"
        })
    }
    pub(super) fn select_port(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(live) = self.live.as_mut() {
            live.current = i;
            live.paused = false;
            live.published = 0;
            live.done = false;
            self.selection = selection::Anchor::default();
            self.cancel_search();
            self.status.clear();
            self.doc = Arc::new(Document::default());
            self.base = 0;
            self.refresh_live(cx);
            cx.notify();
        }
    }
    pub(super) fn freeze(&mut self) {
        self.cancel_log_glides();
        if let Some(sim) = &mut self.simulation {
            sim.hold = true;
        }
        if let Some(l) = &mut self.live {
            l.paused = true
        }
    }
    pub(super) fn live_summary(&self) -> String {
        self.live
            .as_ref()
            .map(|l| {
                format!(
                    "累计 RX   {} / {} / {} / {} B",
                    l.totals[0], l.totals[1], l.totals[2], l.totals[3]
                )
            })
            .unwrap_or_default()
    }
}

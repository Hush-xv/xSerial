//! C03, opt-in and simulation-only. The archive is S2. While reading it
//! the four independent receivers continue and only the live viewport pauses.
use super::*;
use std::{
    io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) struct Trial {
    archive: Arc<Document>,
    parked: Option<live::Live>,
    dir: PathBuf,
    duration: u64,
    start: Instant,
    previous: Instant,
    sampled: Instant,
    step: Option<u64>,
    frozen: u64,
    failures: usize,
    cycles: usize,
    follow: Vec<f64>,
    browsing: Vec<f64>,
    max_follow: f64,
    max_browsing: f64,
}
impl Trial {
    pub(super) fn prepare(duration: u64) -> io::Result<Self> {
        if !matches!(duration, 60 | 1800) {
            return Err(io::Error::other("trial expects 60 (smoke) or 1800 (C03)"));
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../evidence");
        std::fs::create_dir_all(&root)?;
        serial_app::check_space(&root, 4 * 600000 * (duration / 2))?;
        let dir = root.join(format!(
            "trial-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_millis()
        ));
        std::fs::create_dir(&dir)?;
        println!(
            "archive_rows=1000000 seconds={duration} recording_from_s={} folder={}",
            duration / 2,
            dir.display()
        );
        let archive = Arc::new(corpus(1_000_000, true));
        let start = Instant::now();
        Ok(Self {
            archive,
            parked: None,
            dir,
            duration,
            start,
            previous: start,
            sampled: start,
            step: None,
            frozen: 0,
            failures: 0,
            cycles: 0,
            follow: vec![],
            browsing: vec![],
            max_follow: 0.,
            max_browsing: 0.,
        })
    }
    pub(super) fn begin(mut self, v: &mut Lab, view: Entity<Lab>, w: &mut Window) {
        self.start = Instant::now();
        self.previous = self.start;
        self.sampled = self.start;
        v.live = Some(live::Live::launch(
            self.duration,
            false,
            false,
            Some(&self.dir),
        ));
        self.frame(view, w);
    }
    fn check(&mut self, ok: bool, label: &str) {
        if !ok {
            self.failures += 1;
            eprintln!("trial failure step={:?} check={label}", self.step);
        }
    }
    fn frame(mut self, view: Entity<Lab>, w: &mut Window) {
        w.on_next_frame(move |w,cx|{
            let now=Instant::now();
            let elapsed=now.duration_since(self.start).as_secs_f64();
            let step=elapsed as u64;
            let phase=step%60;
            let gap=now.duration_since(self.previous).as_secs_f64()*1000.;
            self.previous=now;
            if step<self.duration {
                if (10..35).contains(&phase){self.browsing.push(gap);}
                else if !(5..36).contains(&phase){self.follow.push(gap);}
                if gap>100.{println!("event=gap elapsed={elapsed:.3} gap_ms={gap:.3} active={}",w.is_window_active());}
            }
            let changed=self.step!=Some(step);
            if changed && step<self.duration {
                if self.step.is_some_and(|prev|prev+1!=step){self.check(false,"skipped action interval");}
                self.step=Some(step);
                match phase {
                    14=>probe::pointer(w,cx,0,55.,103.),
                    15=>probe::pointer(w,cx,1,140.,168.),
                    16=>probe::pointer(w,cx,2,140.,168.),
                    _=>{}
                }
            }
            let active=view.update(cx,|v,cx|{
                if now.duration_since(self.sampled).as_millis()>=16 || changed {
                    self.sampled=now;
                    v.refresh_live(cx);
                }
                if changed && step<self.duration {
                    self.action(v,w,cx,step);
                }
                if (11..14).contains(&phase) && step<self.duration && v.live.is_none(){
                    let row=500000+((elapsed%60.-11.)*96.) as usize;
                    v.jump(row,cx);
                }
                self.parked.is_some()||v.live_running()
            });
            if active{self.frame(view,w)}else{
                let failed=view.read(cx).live.as_ref().is_none_or(|l|l.stats().2);
                self.check(!failed,"workers or replay");
                self.check(self.cycles as u64==self.duration/60,"cycles");
                println!("trial_end seconds={elapsed:.2} cycles={} failures={} max_follow_ms={:.3} max_history_ms={:.3}",self.cycles,self.failures,self.max_follow,self.max_browsing);
                cx.quit();
            }
        });
    }
    fn action(&mut self, v: &mut Lab, w: &mut Window, cx: &mut Context<Lab>, step: u64) {
        let port = (step / 60 % 4) as usize;
        match step % 60 {
            0 => v.select_port(port, cx),
            5 => {
                v.freeze();
                self.frozen = v.live.as_ref().map_or(0, |l| l.stats().0);
                self.check(self.frozen > 0, "pause");
            }
            10 => {
                self.parked = v.live.take();
                v.base = 0;
                v.doc = self.archive.clone();
                v.selection = selection::Anchor::default();
                v.switch_mode(Mode::B, w, cx);
                v.marks = true;
            }
            17 => {
                let selected = v.selection.range();
                self.check(
                    !selected.is_empty() && self.archive.copy(selected, 1 << 20).is_some(),
                    "drag",
                );
            }
            18 => {
                v.query.update(cx, |q, cx| q.set_value("MARK", w, cx));
                v.find(cx);
            }
            21 => {
                self.check(v.found == Some(0), "search");
                let cached = v.flow_doc.ptr_eq(&Arc::downgrade(&v.doc));
                let start = Instant::now();
                v.switch_mode(Mode::Flow, w, cx);
                println!(
                    "event=flow step={step} cached={cached} switch_ms={:.3}",
                    start.elapsed().as_secs_f64() * 1000.
                );
            }
            22 => v.jump(500099, cx),
            27 => {
                self.check(
                    v.mode == Mode::Flow && v.flow.logical_scroll_top().item_ix == 500099,
                    "wrap",
                );
                v.switch_mode(Mode::Hex, w, cx);
            }
            31 => {
                self.check(v.mode == Mode::Hex && v.doc.byte_len() == 107200000, "hex");
            }
            35 => {
                v.stop_drag();
                v.selection = selection::Anchor::default();
                v.doc = Arc::new(Document::default());
                v.live = self.parked.take();
                v.marks = false;
                v.mode = Mode::Hex;
                v.query_text.clear();
                v.prepare(w, cx);
                v.refresh_live(cx);
                if let Some(l) = &v.live {
                    let (published, received, failed) = l.stats();
                    self.check(
                        !failed && published == self.frozen && received > published,
                        "receive while paused",
                    );
                } else {
                    self.check(false, "missing live source");
                }
                v.select_port(port, cx);
            }
            37 => {
                let ok = v.live.as_ref().is_some_and(|l| l.stats().0 > self.frozen);
                self.check(ok, "resume");
            }
            59 => {
                self.cycles += 1;
                let mut out = Vec::new();
                for (name, samples, peak) in [
                    ("follow", &mut self.follow, &mut self.max_follow),
                    ("archive", &mut self.browsing, &mut self.max_browsing),
                ] {
                    let max = quantile(samples, 1.);
                    *peak = peak.max(max);
                    out.push(format!("{name}_n={} {name}_p95_ms={:.3} {name}_p99_ms={:.3} {name}_max_ms={max:.3}",samples.len(),quantile(samples,0.95),quantile(samples,0.99)));
                    samples.clear();
                }
                println!(
                    "cycle={} port={port} failures={} {}",
                    self.cycles,
                    self.failures,
                    out.join(" ")
                );
            }
            _ => {}
        }
        cx.notify();
    }
}

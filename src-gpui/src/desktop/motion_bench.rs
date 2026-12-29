//! Opt-in foreground probe. No polling frames are injected into the measurement.
use super::*;
use std::cell::{Cell, RefCell};
use std::io::Write;

thread_local! {
    static LARGE: Cell<bool> = const {Cell::new(false)};
    static METRICS: RefCell<Option<Run>> = const {RefCell::new(None)};
}
#[derive(serde::Serialize)]
struct Sample {
    action: usize,
    since_us: u64,
    work_us: u64,
    log_renders: usize,
}
struct Run {
    settings: bool,
    action: usize,
    at: Instant,
    logs: usize,
    frames: Vec<Sample>,
}
pub(super) fn row_limit(default: usize) -> usize {
    if LARGE.get() { 1_100_000 } else { default }
}
pub(crate) fn log_render() {
    METRICS.with_borrow_mut(|m| {
        if let Some(m) = m {
            m.logs += 1
        }
    });
}
pub(super) fn paint(begin: Instant, settings: bool) {
    METRICS.with_borrow_mut(|m| {
        if let Some(m) = m {
            if m.settings != settings {
                return;
            }
            m.frames.push(Sample {
                action: m.action,
                since_us: m.at.elapsed().as_micros() as u64,
                work_us: begin.elapsed().as_micros() as u64,
                log_renders: std::mem::take(&mut m.logs),
            });
        }
    });
}

const PACKET: usize = 7500;
const PACKETS: usize = 400;
fn packet(i: usize) -> Vec<u8> {
    let mut bytes = vec![b'A' + (i % 26) as u8; PACKET];
    for (j, line) in bytes.chunks_exact_mut(75).enumerate() {
        line[..8].copy_from_slice(format!("{:08}", i * 100 + j).as_bytes());
        line[74] = b'\n';
    }
    bytes
}

pub(super) fn start(app: &mut Console, cx: &mut Context<Console>) {
    assert!(app.tabs.len() == 2 && app.tabs.iter().all(|t| t.serial.kind == ports::Kind::Pair));
    let large = std::env::args_os().any(|s| s == "--million");
    let settings = std::env::args_os().any(|s| s == "--settings-pages");
    let rows = if large { 1_000_000 } else { 50_000 };
    let watches=std::env::args().find_map(|x|x.strip_prefix("--watches=")?.parse::<usize>().ok()).unwrap_or(0).min(16);
    app.pane = None;
    app.collapsed = false;
    // One end belongs to the generator, the other runs the unmodified UI polling path.
    let tx = app.tabs[1].serial.link.take().expect("virtual sender");
    cx.spawn(async move |weak,cx| {
        cx.background_executor().timer(Duration::from_millis(400)).await;
        weak.update(cx, |s,cx| {
            LARGE.set(large);
            if settings { s.open_settings(cx); }
            s.tabs[0].log.update(cx, |l,cx| {
                assert!(l.record(0,false,b"sample0\n".repeat(rows)));
                l.publish();
                assert_eq!(l.doc.lines(),rows);
                for j in 0..watches {
                    let text=if j==0{"0A".to_string()}else{char::from(b'A'+j as u8).to_string().repeat(6)};
                    l.sim_mut().watch.save(serial_core::watch::Rule{text,hex:j==0,..Default::default()},false);
                }
                cx.notify();
            });
            cx.notify();
        }).unwrap();
        cx.background_executor().timer(Duration::from_millis(450)).await;
        let simulated = std::env::args_os().any(|s| s=="--simulated-rate");
        let input=weak.clone();
        let sender=cx.spawn(async move |cx| {
            if simulated {
                // Catch up to wall clock at each delivery without driving the frame loop.
                let start=Instant::now();
                let mut sent=0;
                while sent<PACKETS {
                    cx.background_executor().timer(Duration::from_millis(10)).await;
                    let due=(start.elapsed().as_micros()/12500).min(PACKETS as u128) as usize;
                    if due<=sent {continue}
                    input.update(cx,|s,cx|{
                        let tab=&mut s.tabs[0];
                        tab.log.clone().update(cx, |l,_|{
                            for i in sent..due { tab.receive(l,(i*125/10) as u64,packet(i)); }
                            l.publish();
                        });
                        tab.refresh.pending+=(due-sent)*PACKET;
                    }).unwrap();
                    sent=due;
                }
                return (tx,sent*PACKET,start.elapsed().as_millis() as u64);
            }
            cx.background_spawn(async move {
            let start=Instant::now();
            let mut sent=0;
            for i in 0..PACKETS {
                std::thread::sleep((start+Duration::from_micros(12500*i as u64)).saturating_duration_since(Instant::now()));
                let data=packet(i);
                while !tx.send(data.clone()) {
                    assert!(start.elapsed().as_secs()<8);
                    std::thread::sleep(Duration::from_millis(1));
                }
                while let Ok(event)=tx.try_event() {
                    if let transport::Event::Written(_,n)=event {sent+=n}
                }
            }
            while sent < PACKETS*PACKET && start.elapsed().as_secs()<8 {
                if let Ok(transport::Event::Written(_,n))=tx.try_event(){sent+=n}
                else {std::thread::sleep(Duration::from_millis(1));}
            }
            (tx,sent,start.elapsed().as_millis() as u64)
            }).await
        });
        for action in 0..18 {
            weak.update(cx,|s,cx| {
                METRICS.with_borrow_mut(|state| {
                    let m=state.get_or_insert_with(||Run{settings,action,at:Instant::now(),logs:0,frames:Vec::with_capacity(1024)});
                    m.action=action;
                    m.at=Instant::now();
                });
                if settings {
                    ui::settings::bench_change((action+1)%4,cx);
                    return;
                }
                match action%6 {
                    0=>s.activate_tab(1),
                    1=>s.activate_tab(0),
                    2|3=>s.pane(Pane::Stats,cx),
                    _=>s.collapsed=!s.collapsed,
                }
                cx.notify();
            }).unwrap();
            cx.background_executor().timer(Duration::from_millis(255)).await;
        }
        let metrics=METRICS.take().unwrap();
        let (_link,sent,ms)=sender.await;
        cx.background_executor().timer(Duration::from_millis(300)).await;
        if watches>0 {
            for _ in 0..4 {
                weak.update(cx, |s,cx| s.tabs[0].log.update(cx, |l,_|{
                    l.sim_mut().watch.poll(Instant::now());
                })).unwrap();
                cx.background_executor().timer(Duration::from_millis(110)).await;
            }
        }
        weak.update(cx, |s,cx| {
            let l=s.tabs[0].log.read(cx);
            let start=rows*8;
            let rx=l.doc.byte_len().saturating_sub(start);
            let ok=rx==PACKETS*PACKET && sent==rx && (0..PACKETS).all(|i| {
                let from=start+i*PACKET;
                l.doc.slice(from..from+PACKET).as_ref()==packet(i).as_slice()
            });
            let observed:Vec<_>=l.sim().watch.report.iter().filter_map(|(_,runs)|runs.front().map(|r|(r.stats.count,r.missed))).collect();
            let ok=ok && observed.len()==watches && observed.iter().enumerate().all(|(i,&(count,missed))|{
                let expected=if i==0 {40000}else{(0..PACKETS).filter(|n|n%26==i).count()*1100};
                count==expected as u64 && missed==0
            });
            let report=serde_json::json!({"observed":observed,"settings":settings,"simulated":simulated,"rows":rows,"end_rows":l.doc.lines(),"sent":sent,"rx":rx,
                "send_ms":ms,"ok":ok,"frames":metrics.frames});
            let path=std::env::current_exe().unwrap().with_file_name(format!("motion-{}.json",std::process::id()));
            std::fs::File::create_new(path).unwrap().write_all(report.to_string().as_bytes()).unwrap();
            cx.quit();
        }).unwrap();
    }).detach();
}

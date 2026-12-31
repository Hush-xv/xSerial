//! Offline only. Never opens a serial device. Output is always create-new.
use serial_app::{Config, Monitor, RATES, replay, run};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const STALL_SECS: u64 = 10;

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let flag = |key: &str| args.iter().any(|s| s == key);
    let secs = args
        .first()
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or_else(|| {
            io::Error::other("simulate <seconds> [mixed] [burst] [record] [stall] [single=N]")
        })?;
    if !(1..=28800).contains(&secs) {
        return Err(io::Error::other("duration must be 1..28800 seconds"));
    }
    let single = args
        .iter()
        .find_map(|s| s.strip_prefix("single="))
        .map(|v| v.parse::<usize>())
        .transpose()
        .map_err(|_| io::Error::other("rate index must be 0..3"))?;
    if single.is_some_and(|v| v > 3) {
        return Err(io::Error::other("rate index must be 0..3"));
    }
    let count = if single.is_some() { 1 } else { 4 };
    let dir = if flag("record") {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../evidence");
        std::fs::create_dir_all(&root)?;
        serial_app::check_space(&root, secs * 600000 * count as u64)?;
        let dir = root.join(format!(
            "capture-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_millis()
        ));
        std::fs::create_dir(&dir)?;
        println!("path={}", dir.display());
        Some(dir)
    } else {
        None
    };
    let mut jobs = vec![];
    let stop = Arc::new(AtomicBool::new(false));
    let start = Instant::now();
    for port in 0..count {
        let rate = RATES[single.unwrap_or(if flag("mixed") { port } else { 3 })];
        let mut config = Config::new(port as u8, rate, secs);
        config.folder = dir.clone();
        config.burst = flag("burst");
        if flag("stall") && port == 0 {
            config.stall = Duration::from_secs(STALL_SECS);
        }
        let monitor = Monitor::default();
        let m = monitor.clone();
        let quit = stop.clone();
        jobs.push((monitor, rate, thread::spawn(move || run(config, m, quit))));
    }
    let mut last_check = Instant::now();
    while jobs.iter().any(|(_, _, j)| !j.is_finished()) {
        thread::sleep(Duration::from_secs(1));
        if let Some(dir) = &dir
            && last_check.elapsed() >= Duration::from_secs(60)
        {
            if let Err(e) = serial_app::check_space(dir, 60 * 600000 * 4) {
                eprintln!("{e}");
                stop.store(true, Ordering::Release);
            }
            last_check = Instant::now();
        }
        for (port, (mon, _, _)) in jobs.iter().enumerate() {
            let m = &mon.lock().expect("monitor").metrics;
            println!(
                "t_ms={} port={} generated={} verified={} dropped={} hot={} peak={} lateness_us={}",
                start.elapsed().as_millis(),
                port,
                m.generated,
                m.verified,
                m.dropped,
                m.resident,
                m.queue_peak,
                m.max_late_us
            );
        }
        if jobs.iter().any(|(_, _, j)| j.is_finished()) && start.elapsed().as_secs() + 1 < secs {
            stop.store(true, Ordering::Release);
        }
    }
    let mut failed = false;
    for (port, (_, rate, j)) in jobs.into_iter().enumerate() {
        match j.join().map_err(|_| io::Error::other("worker panic"))? {
            Ok(m) => {
                println!("result port={port} {m:?}");
                failed |= m.generated != rate * secs || m.verified + m.dropped != m.generated;
                if flag("stall") && port == 0 {
                    let overflow = rate * secs.min(STALL_SECS) > serial_app::QUEUE as u64;
                    failed |= (m.dropped != 0) != overflow || (m.gap_count != 0) != overflow;
                } else {
                    failed |= m.dropped != 0;
                }
                if let Some(folder) = &dir {
                    replay(folder, port as u8, rate * secs)?;
                    println!("replay port={port} OK");
                }
            }
            Err(e) => {
                failed = true;
                eprintln!("port={port} {e}");
            }
        }
    }
    if failed {
        return Err(io::Error::other("simulation failed"));
    }
    Ok(())
}

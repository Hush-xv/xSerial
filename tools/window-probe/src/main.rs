//! Window-only diagnostics. Does not launch, inject into or control the target.
#[cfg(windows)]
mod frames;
#[cfg(windows)]
mod latency;
#[cfg(windows)]
mod pixels;
#[cfg(windows)]
mod record;

#[cfg(windows)]
fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use std::{path::Path, time::Duration};
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetWindowThreadProcessId};
    let args: Vec<_> = std::env::args().skip(1).collect();
    let usage = "frames PID HWND MS | record PID HWND MS NEW_DIR X Y WIDTH HEIGHT | latency NEW_JSON SECONDS | compare LEFT RIGHT | crop IN OUT X Y WIDTH HEIGHT [SCALE] | sheet OUT X Y WIDTH HEIGHT COLUMNS SCALE IN... | frame-contrast DIRECTORY | track-chart DIRECTORY";
    match args.first().map(String::as_str) {
        Some("compare") => {
            ensure!(args.len() == 3, usage);
            return pixels::compare(&args[1], &args[2]);
        }
        Some("crop") => return pixels::crop(&args[1..]),
        Some("sheet") => return pixels::sheet(&args[1..]),
        Some("frame-contrast") => {
            return pixels::frame_contrast(args.get(1).context("recording directory required")?);
        }
        Some("track-chart") => {
            return pixels::track_chart(args.get(1).context("recording directory required")?);
        }
        _ => {}
    }
    if args.len() == 3 && args[0] == "latency" {
        let secs = args[2].parse()?;
        ensure!(
            (1..=60).contains(&secs) && !Path::new(&args[1]).try_exists()?,
            "invalid duration or existing output"
        );
        return latency::run(&args[1], secs);
    }
    ensure!(
        matches!(
            (args.first().map(String::as_str), args.len()),
            (Some("frames"), 4) | (Some("record"), 9)
        ),
        usage
    );
    let pid: u32 = args[1].parse()?;
    let hwnd = HWND(args[2].parse::<usize>()? as *mut _);
    let ms = args[3].parse()?;
    ensure!(
        (100..=10000).contains(&ms),
        "duration outside 100..10000 ms"
    );
    let span = Duration::from_millis(ms);
    let verify = || {
        let mut id = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut id));
        }
        pid != 0 && pid == id
    };
    ensure!(verify(), "PID / HWND mismatch");
    let report = if args[0] == "frames" {
        let observer = frames::Observer::start(hwnd);
        let start = std::time::Instant::now();
        loop {
            let state = observer.status();
            if let Some(err) = state.1 {
                anyhow::bail!(err)
            }
            if state.0 {
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(5),
                "WGC startup failed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        eprintln!("READY");
        std::thread::sleep(span);
        observer.sample()
    } else {
        let crop = record::Crop {
            x: args[5].parse()?,
            y: args[6].parse()?,
            width: args[7].parse()?,
            height: args[8].parse()?,
        };
        ensure!(
            crop.width != 0
                && crop.height != 0
                && u64::from(crop.width) * u64::from(crop.height) <= 512 * 512,
            "crop must contain 1..262144 pixels"
        );
        std::fs::create_dir(&args[4]).context("expected new recording directory")?;
        let recording =
            record::Recorder::start(hwnd, args[4].clone().into(), span, Some(crop), true);
        recording.finish()
    };
    println!("{report}");
    ensure!(verify(), "target closed or changed");
    ensure!(
        report["error"].is_null()
            && report["times100ns"]
                .as_array()
                .is_some_and(|times| !times.is_empty()),
        "invalid or empty capture"
    );
    Ok(())
}
#[cfg(not(windows))]
fn main() {
    eprintln!("Window probes require Windows");
    std::process::exit(1)
}

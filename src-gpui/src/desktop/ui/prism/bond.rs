//! Local companion progress. Never store serial input or gallery paths here.
use gpui_kit::App;
pub(in crate::desktop::ui) use prism_core::companion::Event;
use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
#[derive(Default)]
struct Progress {
    xp: [u32; 4],
    seen: [u32; 4],
    counts: [u32; 18],
    last: [[Option<Instant>; 18]; 4],
    path: Option<PathBuf>,
    revision: u64,
    failed: bool,
}
thread_local! { static CHROMA:std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
thread_local! {
    static PULSES: std::cell::Cell<[Option<(Instant, bool)>; 4]> = const {std::cell::Cell::new([None;4])};
}
pub(super) fn pulses() -> [Option<(Instant, bool)>; 4] {
    PULSES.get()
}
pub(super) fn chroma() -> bool {
    CHROMA.get()
}
static STATE: Mutex<Option<Progress>> = Mutex::new(None);
static WRITE: Mutex<()> = Mutex::new(());
pub(in crate::desktop::ui) fn load() {
    CHROMA.set(false);
    let mut progress = Progress::default();
    if let Ok(file) = super::super::preference_file() {
        let path = file.with_file_name("xserial.prism-pets.json");
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() <= 1024 => {
                match std::fs::read(&path)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                {
                    Some(raw) => {
                        #[derive(serde::Deserialize)]
                        #[serde(untagged)]
                        enum Saved {
                            Legacy([u32; 4]),
                            Catalog(([u32; 4], [u32; 4])),
                            Counts(([u32; 4], [u32; 4], [u32; 18])),
                            Coat(([u32; 4], [u32; 4], [u32; 18], bool)),
                        }
                        (progress.xp, progress.seen) = match raw {
                            Saved::Legacy(xp) => (xp, [0; 4]),
                            Saved::Catalog((xp, seen)) => {
                                progress.counts = std::array::from_fn(|i| {
                                    u32::from(seen.iter().any(|v| v & (1 << i) != 0))
                                });
                                (xp, seen)
                            }
                            Saved::Coat((xp, seen, counts, coat)) => {
                                progress.counts = counts;
                                CHROMA.set(coat);
                                (xp, seen)
                            }
                            Saved::Counts((xp, seen, counts)) => {
                                progress.counts = counts;
                                (xp, seen)
                            }
                        };
                        progress.path = Some(path);
                    }
                    None => progress.failed = true,
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => progress.path = Some(path),
            _ => progress.failed = true,
        }
    } else {
        progress.failed = true
    }
    *STATE.lock().unwrap() = Some(progress);
}
pub(in crate::desktop::ui) fn label(id: usize) -> String {
    let state = STATE.lock().unwrap();
    let Some(p) = state.as_ref() else {
        return String::new();
    };
    let xp = p.xp[id - 1];
    let levels = [0, 30, 90, 200, 360];
    let lv = levels.partition_point(|v| *v <= xp);
    let next = levels.get(lv).map_or(String::new(), |v| format!(" / {v}"));
    format!(
        "Lv. {lv}   {xp}{next} XP{}",
        if p.failed {
            if super::super::settings::english() {
                " · Unsaved"
            } else {
                " · 未保存"
            }
        } else {
            ""
        }
    )
}
pub(in crate::desktop::ui) fn progress(id: usize) -> f32 {
    let xp = STATE.lock().unwrap().as_ref().map_or(0, |p| p.xp[id - 1]);
    for span in [0, 30, 90, 200, 360].windows(2) {
        if xp < span[1] {
            return (xp - span[0]) as f32 / (span[1] - span[0]) as f32;
        }
    }
    1.
}
pub(super) fn rainbow_ready() -> bool {
    let mask = STATE.lock().unwrap().as_ref().map_or(0, |p| p.seen[0]);
    let has = |events: &[Event]| events.iter().any(|e| mask & (1 << (*e as usize)) != 0);
    chroma()
        || has(&[Event::Wallpaper, Event::Done, Event::Copy])
            && has(&[Event::Pet, Event::Handoff, Event::Tap])
}
thread_local! {static WORKER: std::cell::Cell<usize> = const {std::cell::Cell::new(0)};}
pub(super) fn handoff(id: usize) {
    WORKER.set(id);
}
pub(in crate::desktop::ui) fn worker(team: [usize; 4]) -> usize {
    let id = WORKER.get();
    if id != 0 && team.contains(&id) {
        id
    } else {
        team[0]
    }
}
pub(in crate::desktop::ui) fn catalog(p: super::Palette) -> gpui_kit::Div {
    use gpui_kit::*;
    let state = STATE.lock().unwrap();
    let mask = state
        .as_ref()
        .map_or(0, |p| p.seen.iter().fold(0, |m, v| m | v));
    let counts = state.as_ref().map_or([0; 18], |p| p.counts);
    drop(state);
    let mut cells = div().flex().flex_wrap().gap_1();
    let names = Event::ALL.iter().enumerate().map(|(i, e)| {
        let unlocked = mask & (1 << i) != 0;
        let name = if super::super::settings::english() {
            if !unlocked && *e == Event::Rainbow {
                "Secret"
            } else {
                [
                    "Tap",
                    "Pet",
                    "Donut",
                    "Coffee",
                    "Wake",
                    "Stack",
                    "Toss",
                    "Rainbow",
                    "Punctuation",
                    "Salute",
                    "Play",
                    "Switch",
                    "Copy",
                    "Wave",
                    "Finish",
                    "Wallpaper",
                    "Meet",
                    "Mini",
                ][i]
            }
        } else if !unlocked && *e == Event::Rainbow {
            "隐藏互动"
        } else {
            e.info().0
        };
        (i, name, unlocked)
    });
    for (i, name, unlocked) in names {
        let label = if unlocked {
            format!("✓ {name}")
        } else {
            format!("· {name}")
        };
        cells = cells.child(
            super::super::widgets::plain(("pet-discovery", i), p)
                .label(label)
                .text_color(if unlocked { p.accent } else { p.sub })
                .tooltip(format!("{name} × {}", counts[i])),
        );
    }
    div()
        .child(format!(
            "{}  {}/18",
            if super::super::settings::english() {
                "Collection"
            } else {
                "互动图鉴"
            },
            (mask & 0x3ffff).count_ones()
        ))
        .child(cells)
}
pub(in crate::desktop::ui) fn reward(team: [usize; 4], event: Event, cx: &App) {
    if team.iter().all(|&id| id == 0) || matches!(event, Event::Nap | Event::Plan) {
        return;
    }
    let (_, points, cooldown) = event.info();
    let mut state = STATE.lock().unwrap();
    let Some(p) = state.as_mut() else { return };
    // Count interactions independently of the per-species XP cooldown.
    let discovery = event != Event::Rainbow || {
        CHROMA.set(!chroma());
        chroma()
    };
    let mut pulses = PULSES.get();
    if discovery {
        p.counts[event as usize] = p.counts[event as usize].saturating_add(1);
    }
    for i in team.into_iter().filter(|v| *v > 0) {
        if !discovery || event == Event::Rainbow && i != 1 {
            continue;
        }
        let first = p.seen[i - 1] & (1 << event as usize) == 0;
        let last = &mut p.last[i - 1][event as usize];
        if first || last.is_none_or(|t| t.elapsed() >= Duration::from_millis(cooldown)) {
            *last = Some(Instant::now());
            p.seen[i - 1] |= 1 << (event as usize);
            let xp = p.xp[i - 1];
            p.xp[i - 1] = xp.saturating_add(points);
            let level = [30, 90, 200, 360]
                .into_iter()
                .any(|n| xp < n && p.xp[i - 1] >= n);
            if first || level {
                pulses[i - 1] = Some((Instant::now(), level));
            }
        }
    }
    PULSES.set(pulses);

    let Some(path) = p.path.clone() else { return };
    p.revision += 1;
    let (revision, xp) = (p.revision, (p.xp, p.seen, p.counts, chroma()));
    drop(state);
    cx.background_executor()
        .spawn(async move {
            let _guard = WRITE.lock().unwrap();
            if !STATE
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|p| p.revision == revision)
            {
                return;
            }
            let ok = serde_json::to_vec(&xp)
                .is_ok_and(|b| crate::desktop::atomic_save(&path, &b).is_ok());
            if let Some(p) = STATE.lock().unwrap().as_mut() {
                p.failed = !ok
            }
        })
        .detach();
}

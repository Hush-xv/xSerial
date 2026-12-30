//! Background raster worker & GPU sprite texture cache, adapted from
//! Reasonix-Desktop `frontend/charts/raster.rs`.
//!
//! Two-phase lifecycle matching GPUI:
//! - `prepare_cached` runs during `canvas` prepaint, performs an O(1) revision
//!   lookup, and starts background rasterization lazily only on cache miss.
//! - `paint_prepared` runs during `canvas` paint, emitting a single GPU sprite
//!   via `window.paint_image(...)` (~20 us on cache hit) with zero UI-thread path
//!   tessellation.
use super::raster::{RasterInput, RasterTexture, draw_raster, thread_count};
use gpui_kit::{App, Bounds, Corners, Entity, Pixels, Window};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Short bounded wait on first paint so a newly opened chart renders on frame 1.
const FIRST_PAINT_WAIT: Duration = Duration::from_millis(80);
/// Maximum concurrent cached chart textures per window before LRU eviction.
const MAX_CACHED_CHARTS: usize = 64;

static BUILDS: AtomicU64 = AtomicU64::new(0);
static HITS: AtomicU64 = AtomicU64::new(0);
static BUILD_MICROS: AtomicU64 = AtomicU64::new(0);

#[allow(dead_code)]
pub(crate) fn metrics() -> (u64, u64, u64) {
    (
        BUILDS.load(Ordering::Relaxed),
        HITS.load(Ordering::Relaxed),
        BUILD_MICROS.load(Ordering::Relaxed),
    )
}

struct Slot {
    result: Mutex<Option<Option<RasterTexture>>>,
    ready: Condvar,
    cancelled: AtomicBool,
}

#[derive(Clone)]
struct Pending {
    revision: u64,
    started: Instant,
    slot: Arc<Slot>,
}

#[derive(Default)]
struct Entry {
    key: Option<u64>,
    empty: bool,
    last_used: u64,
    pending: Option<Pending>,
    texture: Option<RasterTexture>,
    last_build: Option<Instant>,
}

impl Entry {
    fn cancel_pending(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.slot.cancelled.store(true, Ordering::Relaxed);
        }
    }

    fn settle(&mut self, slot: &Arc<Slot>, window: &mut Window) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        if !Arc::ptr_eq(&pending.slot, slot) {
            return false;
        }
        let Some(texture) = slot.result.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return false;
        };
        let revision = pending.revision;
        self.pending = None;
        if let Some(old) = self.texture.take() {
            let _ = window.drop_image(old.image);
        }
        self.empty = texture.is_none();
        self.texture = texture;
        self.key = Some(revision);
        true
    }
}

#[derive(Default)]
pub(crate) struct Store {
    release: Option<gpui_kit::gpui::Task<()>>,
    tick: u64,
    entries: HashMap<u64, Entry>,
}

impl Store {
    fn evict_if_needed(&mut self, keep: u64, window: &mut Window) {
        if self.entries.len() <= MAX_CACHED_CHARTS {
            return;
        }
        if let Some((&oldest_id, _)) = self
            .entries
            .iter()
            .filter(|&(&id, _)| id != keep)
            .min_by_key(|(_, e)| e.last_used)
            && let Some(mut removed) = self.entries.remove(&oldest_id)
        {
            removed.cancel_pending();
            if let Some(tex) = removed.texture.take() {
                let _ = window.drop_image(tex.image);
            }
        }
    }
}

/// Handle passed from `canvas` prepaint to paint.
pub(crate) struct PreparedChart {
    store: Option<Entity<Store>>,
    chart_id: u64,
}

/// Prepaint phase: O(1) cache lookup, settling completed rasters, and launching
/// background multi-threaded rasterization lazily only on cache miss.
pub(crate) fn prepare_cached(
    chart_id: u64,
    revision: u64,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    build_input: impl FnOnce() -> RasterInput + Send + 'static,
) -> PreparedChart {
    if bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO {
        return PreparedChart {
            store: None,
            chart_id,
        };
    }
    let store = window.use_keyed_state("xserial-chart-texture-store", cx, |window, cx| {
        cx.observe_window_visibility(window, |s:&mut Store,state,w,cx| {
            s.release=None;
            let minutes=[0,1,5,15][crate::desktop::ui::settings::performance().release as usize];
            if state.is_visible() || minutes==0 {return}
            s.release=Some(cx.spawn_in(w,async move |weak,cx| {
                cx.background_executor().timer(Duration::from_secs(minutes*60)).await;
                let _=weak.update_in(cx, |s,w,_|{
                    if w.is_visible() {return}
                    for (_,mut entry) in s.entries.drain(){
                        entry.cancel_pending();
                        if let Some(tex)=entry.texture.take(){let _=w.drop_image(tex.image);}
                    }
                    crate::desktop::ui::release_cell_pools();
                });
            }));
        }).detach();
        let handle = window.window_handle();
        cx.on_release(move |store: &mut Store, cx| {
            let images: Vec<_> = store
                .entries
                .values_mut()
                .filter_map(|e| {
                    e.cancel_pending();
                    e.texture.take().map(|t| t.image)
                })
                .collect();
            if !images.is_empty() {
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| {
                        for img in images {
                            let _ = window.drop_image(img);
                        }
                    });
                });
            }
        })
        .detach();
        Store::default()
    });

    store.update(cx, |store, cx| {
        store.tick = store.tick.wrapping_add(1);
        let tick = store.tick;
        store.evict_if_needed(chart_id, window);
        let entry = store.entries.entry(chart_id).or_default();
        entry.last_used = tick;
        // A quick pan back to the displayed revision must not publish the
        // abandoned viewport's result over the matching texture.
        if entry.key == Some(revision) {
            entry.cancel_pending();
            HITS.fetch_add(1, Ordering::Relaxed);
            return;
        }
        if let Some(pending) = &entry.pending {
            let same = pending.revision == revision;
            let slot = pending.slot.clone();
            if entry.settle(&slot, window) {
                if same {
                    HITS.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            } else if same {
                return;
            } else {
                entry.cancel_pending();
            }
        }

        {
            let slot = Arc::new(Slot {
                result: Mutex::new(None),
                ready: Condvar::new(),
                cancelled: AtomicBool::new(false),
            });
            // A live chart gets a new revision on each data frame. Its next
            // prepaint can consume this result directly instead of laying out
            // the whole panel again for each completed texture. Keep the first
            // frame and isolated edits immediate, and wake for the last result
            // even when the stream stops.
            let started = Instant::now();
            let frame = Duration::from_secs_f64(1. / 60.);
            let streaming = entry.last_build.replace(started)
                .is_some_and(|previous| started.duration_since(previous) <= frame * 2)
                && entry.texture.is_some();
            entry.pending = Some(Pending {
                revision,
                started,
                slot: slot.clone(),
            });
            let worker_slot = slot.clone();
            let task = cx.background_executor().spawn(async move {
                if worker_slot.cancelled.load(Ordering::Relaxed) {
                    *worker_slot.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(None);
                    worker_slot.ready.notify_all();
                    return;
                }
                let input = build_input();
                let pw = (input.width * input.density).ceil().max(1.) as u32;
                let ph = (input.height * input.density).ceil().max(1.) as u32;
                let threads = thread_count(pw, ph);
                let tex = draw_raster(&input, threads, &worker_slot.cancelled);
                if let Some(ref t) = tex {
                    BUILDS.fetch_add(1, Ordering::Relaxed);
                    BUILD_MICROS.fetch_add(t.raster_us, Ordering::Relaxed);
                }
                *worker_slot.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(tex);
                worker_slot.ready.notify_all();
            });
            let view = window.current_view();
            cx.spawn_in(window, async move |store, cx| {
                task.await;
                if streaming && !slot.cancelled.load(Ordering::Relaxed)
                    && let Some(remaining) = frame.checked_sub(started.elapsed())
                {
                    cx.background_executor().timer(remaining).await;
                }
                if slot.cancelled.load(Ordering::Relaxed) {
                    return;
                }
                let _ = store.update_in(cx, |store, window, _| {
                    if let Some(entry) = store.entries.get_mut(&chart_id)
                        && entry.settle(&slot, window)
                    {
                        window.request_isolated_view_redraw(view);
                    }
                });
            })
            .detach();
        }
    });

    PreparedChart {
        store: Some(store),
        chart_id,
    }
}

/// Paint phase: draws the cached GPU sprite (waiting briefly only on first paint
/// when no texture exists yet for this chart slot).
pub(crate) fn paint_prepared(
    prepared: PreparedChart,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(store) = prepared.store else {
        return;
    };
    let chart_id = prepared.chart_id;
    let texture = store.update(cx, |store, _| {
        let entry = store.entries.get_mut(&chart_id)?;
        if entry.texture.is_none()
            && !entry.empty
            && let Some(Pending { started, slot, .. }) = entry.pending.clone()
        {
            let deadline = started + FIRST_PAINT_WAIT;
            let mut guard = slot.result.lock().unwrap_or_else(|e| e.into_inner());
            while guard.is_none() {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                guard = slot
                    .ready
                    .wait_timeout(guard, left)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
            let landed = guard.is_some();
            drop(guard);
            if landed {
                entry.settle(&slot, window);
            }
        }
        entry.texture.clone()
    });
    if let Some(tex) = texture {
        let _ = window.paint_image(bounds, bounds, Corners::default(), tex.image, 0, false);
    }
}

use super::*;
use gpui_kit::base::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use std::cell::Cell;

pub(super) const GUTTER: f32 = 12.;

/// Matches GPUI's critically-damped 3-stage spring (`smooth_scroll::SPRING_OMEGA`).
const SPRING_OMEGA: f32 = 55.0;
/// Snappier settling rate for low-rate live tail arrivals (~95 ms, zero overshoot).
const TAIL_OMEGA: f32 = 68.0;
const SPRING_SETTLE_PX: f32 = 0.4;
const SPRING_MAX_SECS: f32 = 0.36;
/// Chromium/Windows default pixels per wheel line (100 px per 3-line notch).
const WHEEL_PX_PER_LINE: f32 = 100.0 / 3.0;
/// Nearby row jumps glide smoothly; far jumps teleport instantaneously to avoid motion sickness.
pub(crate) const MAX_GLIDE_ROWS: usize = 120;
/// Minimum interval between consecutive `publish()` batches to qualify as low-rate smooth tailing.
const TAIL_MIN_INTERVAL: Duration = Duration::from_millis(40);

pub(crate) fn motion_allowed(cx: &App) -> bool {
    ui::settings::motion_enabled() && !cx.reduce_motion()
}

pub(crate) fn new_isolated_uniform() -> UniformListScrollHandle {
    let handle = UniformListScrollHandle::new();
    handle.0.borrow().base_handle.isolate_glides();
    handle
}

pub(crate) fn should_glide_distance(from: usize, to: usize) -> bool {
    from.abs_diff(to) <= MAX_GLIDE_ROWS
}

/// Computes the next vertical scroll offset (positive px from top) for a
/// `PageUp` / `PageDown` step in `Mode::B` / `Mode::Hex`, advancing by ~85%
/// of the real viewport height (at least 20 rows) and clamping to `[0, max_y]`.
pub(crate) fn uniform_page_target_y(
    current_y: f32,
    viewport_h: f32,
    line_px: f32,
    max_y: f32,
    down: bool,
) -> f32 {
    let step = (viewport_h * 0.85).max(20.0 * line_px.max(1.0));
    let delta = if down { step } else { -step };
    (current_y + delta).clamp(0.0, max_y.max(0.0))
}

pub(crate) fn glide_uniform_row(
    list: &UniformListScrollHandle,
    index: usize,
    rows: usize,
    strategy: ScrollStrategy,
) -> bool {
    ui::paging::glide_to_row(list, index, rows, strategy)
}

/// Three identical first-order lags from 0 toward 1 with initial normalized
/// velocity `rate` and acceleration `accel`. Never overshoots from rest.
fn spring_step(omega: f32, rate: f32, accel: f32, t: f32) -> (f32, f32, f32) {
    let a = 1.0f32;
    let b = omega * a - rate;
    let c = (omega * omega * a - 2.0 * omega * rate - accel) / 2.0;
    let decay = (-omega * t).exp();
    let p = a + (b + c * t) * t;
    let dp = b + 2.0 * c * t;
    let left = p * decay;
    let left_rate = (dp - omega * p) * decay;
    let left_accel = (2.0 * c - 2.0 * omega * dp + omega * omega * p) * decay;
    (left, -left_rate, -left_accel)
}

fn spring_duration(omega: f32, distance: f32, rate: f32, accel: f32) -> f32 {
    let dist = distance.abs();
    let close = |t: f32| spring_step(omega, rate, accel, t).0.abs() * dist <= SPRING_SETTLE_PX;
    if close(0.0) {
        return 0.0;
    }
    if !close(SPRING_MAX_SECS) {
        return SPRING_MAX_SECS;
    }
    let (mut lo, mut hi) = (0.0f32, SPRING_MAX_SECS);
    for _ in 0..20 {
        let mid = 0.5 * (lo + hi);
        if close(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// Critically-damped spring scroll driver for `Mode::Flow` (`ListState`), which
/// bypasses GPUI's `div::smooth_scroll`. Supports both discrete wheel/page glides
/// and low-rate live tail catch-up with sub-pixel carry conservation.
#[derive(Default)]
pub(crate) struct FlowSmoothScroll {
    active: bool,
    omega: f32,
    start: Option<Instant>,
    duration: f32,
    /// Total pixel travel for the current segment (positive = scroll down).
    total: f32,
    /// Pixels already emitted to `ListState::scroll_by` in this segment.
    emitted: f32,
    /// Initial normalized motion (velocity/total, accel/total).
    rate: f32,
    accel: f32,
    /// Last `ListOffset` observed right after our own `scroll_by` step;
    /// mismatch on the next frame indicates external scroll (e.g. scrollbar drag).
    expected_top: Option<ListOffset>,
    /// Whether completing this glide should call `flow.scroll_to_end()` to land flush.
    tail: bool,
}

impl FlowSmoothScroll {
    pub(crate) fn active(&self) -> bool {
        self.active
    }

    pub(crate) fn cancel(&mut self) {
        self.active = false;
        self.total = 0.0;
        self.emitted = 0.0;
        self.rate = 0.0;
        self.accel = 0.0;
        self.expected_top = None;
        self.tail = false;
        self.start = None;
        self.duration = 0.0;
    }

    pub(crate) fn add_delta(&mut self, delta_px: f32, now: Instant) {
        self.retarget(delta_px, SPRING_OMEGA, false, now);
    }

    pub(crate) fn add_tail_delta(&mut self, delta_px: f32, now: Instant) {
        self.retarget(delta_px, TAIL_OMEGA, true, now);
    }

    fn retarget(&mut self, delta_px: f32, omega: f32, is_tail: bool, now: Instant) {
        if !delta_px.is_finite() || delta_px.abs() < 0.05 {
            return;
        }
        let (remaining, vel_px, acc_px) = if self.active
            && let Some(start) = self.start
            && self.duration > 0.0
        {
            // Always base remaining travel on actual un-emitted pixels so rapid
            // inter-frame notches never lose distance before paint.
            let rem = self.total - self.emitted;
            let t = now.saturating_duration_since(start).as_secs_f32();
            if t < self.duration {
                let (_, nr, na) = spring_step(self.omega, self.rate, self.accel, t);
                (rem, nr * self.total, na * self.total)
            } else {
                (rem, 0.0, 0.0)
            }
        } else {
            (0.0, 0.0, 0.0)
        };

        // Same direction extends the active target and preserves velocity/accel;
        // direction reversal discards old momentum immediately.
        let same_dir = remaining * delta_px > 0.0;
        let new_total = if same_dir {
            remaining + delta_px
        } else {
            delta_px
        };
        if new_total.abs() < 0.25 {
            self.cancel();
            return;
        }
        let (rate, accel) = if same_dir && vel_px * new_total > 0.0 {
            (vel_px / new_total, acc_px / new_total)
        } else {
            (0.0, 0.0)
        };
        self.active = true;
        self.omega = omega;
        self.start = Some(now);
        self.total = new_total;
        self.emitted = 0.0;
        self.rate = rate;
        self.accel = accel;
        self.expected_top = None;
        self.tail = is_tail;
        self.duration = spring_duration(omega, new_total, rate, accel);
    }

    /// Advances the spring to `now`. Returns `(step_px, still_running, finished_tail)`.
    pub(crate) fn advance(&mut self, now: Instant) -> (f32, bool, bool) {
        if !self.active {
            return (0.0, false, false);
        }
        let Some(start) = self.start else {
            self.cancel();
            return (0.0, false, false);
        };
        let t = now.saturating_duration_since(start).as_secs_f32();
        if t >= self.duration || self.duration <= 0.0 {
            let final_step = self.total - self.emitted;
            let was_tail = self.tail;
            self.cancel();
            return (final_step, false, was_tail);
        }
        let (left, _, _) = spring_step(self.omega, self.rate, self.accel, t);
        let progress = (1.0 - left).clamp(0.0, 1.0);
        let target = self.total * progress;
        let whole = (target - self.emitted).trunc();
        self.emitted += whole;
        (whole, true, false)
    }
}

/// Rate & batch gate for low-rate live tail smoothing. High-rate bursts, bulk
/// resumes, or ring evictions immediately bypass smoothing with zero lag.
#[derive(Default)]
pub(crate) struct TailPace {
    last_publish: Option<Instant>,
    pub(crate) uniform_pending: bool,
}

impl TailPace {
    pub(crate) fn should_smooth(&mut self, added: usize, removed: usize, now: Instant) -> bool {
        if added == 0 && removed == 0 {
            // Split-packet continuation on the same row: never clobber row arrival interval.
            return false;
        }
        let prev = self.last_publish.replace(now);
        if removed != 0 || !(1..=3).contains(&added) {
            return false;
        }
        prev.is_some_and(|p| now.saturating_duration_since(p) >= TAIL_MIN_INTERVAL)
    }

    pub(crate) fn reset(&mut self) {
        self.last_publish = None;
        self.uniform_pending = false;
    }
}

fn push_overview_ticks(
    ticks: &mut Vec<(f32, Hsla)>,
    iter: impl Iterator<Item = usize>,
    total: usize,
    col: Hsla,
) {
    let mut last_bucket = usize::MAX;
    for row in iter {
        let frac = (row as f32 + 0.5) / total as f32;
        let bucket = (frac * 240.0) as usize;
        if bucket != last_bucket {
            last_bucket = bucket;
            ticks.push((frac.clamp(0.0, 1.0), col));
        }
    }
}

/// Snaps a clicked visible index to the nearest marked visible row within a
/// generous magnetic tolerance (`>= 2` rows or `2%` of visible rows).
/// Returns `(snapped_vis_idx, snapped_to_mark)`.
fn snap_overview_vis_idx(
    vis_idx: usize,
    vis_len: usize,
    marks: impl Iterator<Item = usize>,
) -> (usize, bool) {
    if vis_len == 0 {
        return (0, false);
    }
    let tol = (vis_len / 50).max(2);
    let mut best: Option<(usize, usize)> = None;
    for m in marks {
        if m >= vis_len {
            continue;
        }
        let d = m.abs_diff(vis_idx);
        if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, m));
        }
    }
    best.map_or((vis_idx.min(vis_len - 1), false), |(_, m)| (m, true))
}

fn styled(bar: Scrollbar, p: Palette) -> Scrollbar {
    bar.mode(ScrollbarMode::Always)
        .viewport_from_layout()
        .styles(|style| {
            style
                .track(|s| s.width(px(GUTTER)).bg(p.bg))
                .track_hover(|s| s.bg(p.chrome))
                .track_active(|s| s.bg(p.chrome))
                .thumb(|s| {
                    s.width(px(8.))
                        .inset(px(2.))
                        .radius(px(4.))
                        .bg(p.sub.opacity(0.52))
                })
                .thumb_hover(|s| {
                    s.width(px(8.))
                        .inset(px(2.))
                        .radius(px(4.))
                        .bg(p.sub.opacity(0.85))
                })
                .thumb_active(|s| s.width(px(8.)).inset(px(2.)).radius(px(4.)).bg(p.sub))
        })
}

pub(super) fn vertical(handle: &(impl ScrollbarHandle + Clone), p: Palette) -> Div {
    div()
        .relative()
        .w(px(GUTTER))
        .h_full()
        .flex_shrink_0()
        .child(styled(Scrollbar::vertical(handle), p))
}

// The body pans independently of the pinned metadata. Share its offset with
// the native scrollbar, the wheel handler and the existing page buttons.
#[derive(Clone, Default)]
pub(super) struct Pan(Rc<Cell<f32>>);

impl Pan {
    pub(super) fn get(&self) -> f32 {
        self.0.get()
    }
    pub(super) fn set(&self, x: f32) {
        self.0.set(x.max(0.))
    }
    pub(super) fn bar(&self, left: f32, width: f32, limit: f32, p: Palette) -> Div {
        div()
            .ml(px(left))
            .w(px(width))
            .h(px(GUTTER))
            .relative()
            .flex_shrink_0()
            .child(styled(
                Scrollbar::horizontal(self).scroll_size(size(px(width + limit), px(GUTTER))),
                p,
            ))
    }
}
impl ScrollbarHandle for Pan {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        Bounds::default()
    }
    fn content_size(&self) -> Size<Pixels> {
        Size::default()
    }
    fn offset(&self) -> Point<Pixels> {
        point(px(-self.get()), px(0.))
    }
    fn set_offset(&self, pos: Point<Pixels>) {
        self.set(f32::from(-pos.x))
    }
}

impl Lab {
    pub(crate) fn desktop_list(
        &self,
        body: AnyElement,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = Palette::get(cx);
        // Step Mode::Flow spring glide (wheel / page / low-rate tail) inside the
        // cached Lab view using isolated animation frames so the rest of the window
        // never re-layouts.
        if self.mode == Mode::Flow {
            if !motion_allowed(cx) {
                let was_active = self.flow_glide.borrow().active();
                self.flow_glide.borrow_mut().cancel();
                if was_active && self.sim().live() {
                    self.flow.scroll_to_end();
                }
            } else {
                // Cancel automatically if user dragged scrollbar or scrolled externally.
                let external_scroll = {
                    let g = self.flow_glide.borrow();
                    g.active()
                        && g.expected_top
                            .is_some_and(|exp| self.flow.logical_scroll_top() != exp)
                };
                if external_scroll {
                    self.flow_glide.borrow_mut().cancel();
                }
                let (step_px, still_running, finished_tail) =
                    self.flow_glide.borrow_mut().advance(Instant::now());
                if step_px.abs() >= 0.5 {
                    self.flow.scroll_by(px(step_px));
                }
                if finished_tail && self.sim().live() {
                    self.flow.scroll_to_end();
                }
                if still_running {
                    self.flow_glide.borrow_mut().expected_top =
                        Some(self.flow.logical_scroll_top());
                    window.request_isolated_animation_frame();
                }
            }
        }
        let rail = if self.mode == Mode::Flow {
            vertical(&self.flow, p)
        } else {
            vertical(&self.uniform, p)
        };
        let a = self.analysis();
        let filtered = self.filtered();
        let visible_total = if filtered {
            a.index.len()
        } else {
            self.doc.lines()
        }
        .max(1);
        let has_marks = self.mode != Mode::Hex
            && (!a.bookmarks.is_empty() || !a.hits.is_empty() || !a.watch_marks.is_empty());
        let overview = has_marks.then(|| {
            // Collect compact normalized Y fractions [0..1] in visible coordinates.
            // Cap scans of huge hit lists to <= ~512 evenly spaced samples (the ruler
            // quantizes into 240 vertical buckets anyway).
            let mut ticks: Vec<(f32, Hsla)> = Vec::new();
            let to_vis = |row: usize| if filtered { a.visible(row) } else { Some(row) };
            let hits_step = (a.hits.len() / 512).max(1);
            push_overview_ticks(
                &mut ticks,
                a.hits
                    .iter()
                    .step_by(hits_step)
                    .filter_map(|r| self.doc.row_at(r.start).and_then(to_vis)),
                visible_total,
                p.tx.opacity(0.85),
            );
            let marks_step = (a.watch_marks.len() / 512).max(1);
            push_overview_ticks(
                &mut ticks,
                a.watch_marks
                    .iter()
                    .step_by(marks_step)
                    .filter_map(|r| self.doc.row_at(r.start).and_then(to_vis)),
                visible_total,
                p.bad.opacity(0.9),
            );
            push_overview_ticks(
                &mut ticks,
                a.bookmarks.iter().copied().filter_map(to_vis),
                visible_total,
                p.blue,
            );
            let rect_cell = Rc::new(Cell::new(None::<Bounds<Pixels>>));
            let rect_down = rect_cell.clone();
            div()
                .id("overview-ruler")
                .relative()
                .w(px(10.))
                .h_full()
                .flex_shrink_0()
                .bg(p.bg)
                .cursor_pointer()
                .tooltip(|w, cx| {
                    ui::widgets::tooltip(
                        "概览标记轨 · 蓝:书签 / 橙:查找 / 红:观察命中 · 单击磁吸定位",
                        w,
                        cx,
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |l, e: &MouseDownEvent, _, cx| {
                        let Some(r) = rect_down.get() else {
                            return;
                        };
                        let filtered = l.filtered();
                        let vis_len = if filtered {
                            l.analysis().index.len()
                        } else {
                            l.doc.lines()
                        };
                        if vis_len == 0 {
                            return;
                        }
                        let h = f32::from(r.size.height).max(1.);
                        let frac = ((f32::from(e.position.y - r.origin.y)) / h).clamp(0., 1.);
                        let raw_vis = ((frac * vis_len as f32) as usize).min(vis_len - 1);
                        let (vis_idx, snapped_kind) = {
                            let a = l.analysis();
                            let to_vis = |row: usize| if filtered { a.visible(row) } else { Some(row) };
                            let (bm_vis, bm_hit) = snap_overview_vis_idx(
                                raw_vis,
                                vis_len,
                                a.bookmarks.iter().copied().filter_map(to_vis),
                            );
                            if bm_hit {
                                (bm_vis, Some("书签"))
                            } else {
                                let marks_step = (a.watch_marks.len() / 512).max(1);
                                let (wm_vis, wm_hit) = snap_overview_vis_idx(
                                    raw_vis,
                                    vis_len,
                                    a.watch_marks
                                        .iter()
                                        .step_by(marks_step)
                                        .filter_map(|rg| l.doc.row_at(rg.start).and_then(to_vis)),
                                );
                                if wm_hit {
                                    (wm_vis, Some("观察命中"))
                                } else {
                                    let hits_step = (a.hits.len() / 512).max(1);
                                    let (h_vis, h_hit) = snap_overview_vis_idx(
                                        raw_vis,
                                        vis_len,
                                        a.hits
                                            .iter()
                                            .step_by(hits_step)
                                            .filter_map(|rg| l.doc.row_at(rg.start).and_then(to_vis)),
                                    );
                                    (h_vis, h_hit.then_some("查找命中"))
                                }
                            }
                        };
                        let row = l.source(vis_idx);
                        if row >= l.doc.lines() {
                            return;
                        }
                        l.freeze();
                        l.analysis_mut().selected = Some(row);
                        if l.mode == Mode::B {
                            l.set_desktop_pan(0.);
                            l.scroll_to_row(vis_idx, ScrollStrategy::Center, true, cx);
                        } else {
                            let pos = l.doc.start(row);
                            l.seek(pos, cx);
                        }
                        if let Some(kind) = snapped_kind {
                            l.status = format!("概览定位 · {kind} 第 {} 行", row + 1);
                        }
                        cx.notify();
                    }),
                )
                .child(
                    canvas(
                        move |bounds, _, _| {
                            rect_cell.set(Some(bounds));
                        },
                        move |bounds, _, w, _| {
                            let h = f32::from(bounds.size.height);
                            for &(frac, col) in &ticks {
                                let y = bounds.origin.y + px((frac * h).min((h - 2.5).max(0.)));
                                w.paint_quad(fill(
                                    Bounds::new(point(bounds.origin.x + px(3.), y), size(px(4.), px(2.5))),
                                    col,
                                ));
                            }
                        },
                    )
                    .size_full(),
                )
        });
        let limit = self.pan_limit();
        let flow_wheel = (self.mode == Mode::Flow).then(|| {
            let glide = self.flow_glide.clone();
            let flow = self.flow.clone();
            let view = cx.entity_id();
            canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |_, hitbox, window, _| {
                    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture
                            || event.touch_phase != TouchPhase::Moved
                            || !hitbox.should_handle_scroll(window)
                            || !motion_allowed(cx)
                        {
                            return;
                        }
                        // Leave horizontal pan and precision trackpad pixel scrolling untouched.
                        if event.modifiers.shift {
                            return;
                        }
                        let ScrollDelta::Lines(lines) = event.delta else {
                            return;
                        };
                        if lines.y == 0.0 {
                            return;
                        }
                        let delta_y = if let Some(pages) = event.page_delta() {
                            let vh = f32::from(flow.viewport_bounds().size.height).max(200.0);
                            pages.y * vh * 0.85
                        } else {
                            lines.y * WHEEL_PX_PER_LINE
                        };
                        glide.borrow_mut().add_delta(-delta_y, Instant::now());
                        cx.notify(view);
                        cx.stop_propagation();
                    });
                },
            )
            .absolute()
            .inset_0()
        });
        let uniform_tail_kick = (self.mode == Mode::B).then(|| {
            let pace = self.tail_pace.clone();
            let uniform = self.uniform.clone();
            let live = self.sim().live();
            canvas(
                move |_, window, cx| {
                    if pace.borrow().uniform_pending {
                        pace.borrow_mut().uniform_pending = false;
                        if !live {
                            return;
                        }
                        if motion_allowed(cx) {
                            let base = uniform.0.borrow().base_handle.clone();
                            let max_y = base.max_offset().y;
                            let target = point(base.offset().x, -max_y);
                            if base.glide_to(target) {
                                window.request_isolated_animation_frame();
                            }
                        } else {
                            uniform.scroll_to_bottom();
                        }
                    }
                },
                |_, _, _, _| (),
            )
            .size_0()
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .when_some(flow_wheel, |d, w| d.child(w))
                            .child(body)
                            .when_some(uniform_tail_kick, |d, k| d.child(k)),
                    )
                    .when_some(overview, |d, o| d.child(o))
                    .child(rail),
            )
            .when(limit > 0., |d| {
                let left = self.sim().meta_width();
                let width = (self.analysis().width - left).max(1.);
                d.child(self.analysis().pan.bar(left, width, limit, p))
            })
    }
}

#[cfg(test)]
mod overview_tests {
    use super::{
        FlowSmoothScroll, TailPace, should_glide_distance, snap_overview_vis_idx,
        uniform_page_target_y,
    };
    use std::time::{Duration, Instant};

    #[test]
    fn overview_ruler_snaps_to_nearest_marked_row() {
        let marks = [10usize, 50, 240];
        // Click at row 48 out of 500 -> tolerance is 10 rows -> snaps to 50.
        assert_eq!(snap_overview_vis_idx(48, 500, marks.into_iter()), (50, true));
        // Click far away (row 150) -> stays at 150, not snapped.
        assert_eq!(
            snap_overview_vis_idx(150, 500, marks.into_iter()),
            (150, false)
        );
        // Empty document is safe.
        assert_eq!(snap_overview_vis_idx(0, 0, std::iter::empty()), (0, false));
    }

    #[test]
    fn flow_spring_is_monotonic_without_overshoot_and_conserves_distance() {
        let t0 = Instant::now();
        let mut s = FlowSmoothScroll::default();
        s.add_delta(100.0, t0);
        assert!(s.active());
        let mut total = 0.0f32;
        let mut elapsed = 0u64;
        loop {
            elapsed += 16;
            let (step, running, tail_done) = s.advance(t0 + Duration::from_millis(elapsed));
            assert!(step >= 0.0, "spring must not reverse/overshoot: step={step}");
            assert!(!tail_done);
            total += step;
            if !running {
                break;
            }
            assert!(elapsed <= 500, "spring must settle promptly");
        }
        assert!(
            (total - 100.0).abs() < 0.05,
            "conserved total distance: {total}"
        );
    }

    #[test]
    fn flow_spring_reverses_cleanly_and_tail_finishes_with_end_flag() {
        let t0 = Instant::now();
        let mut s = FlowSmoothScroll::default();
        s.add_delta(120.0, t0);
        let (s1, r1, _) = s.advance(t0 + Duration::from_millis(32));
        assert!(s1 > 0.0 && r1);
        // Reverse direction immediately discards positive momentum.
        s.add_delta(-80.0, t0 + Duration::from_millis(32));
        let (s2, _, _) = s.advance(t0 + Duration::from_millis(48));
        assert!(s2 <= 0.0, "reversal must move negatively immediately: {s2}");

        // Tail glide reports finished_tail=true on settle.
        s.cancel();
        s.add_tail_delta(22.0, t0);
        let (step, running, tail_done) = s.advance(t0 + Duration::from_millis(300));
        assert!(!running && tail_done);
        assert!((step - 22.0).abs() < 0.05);
    }

    #[test]
    fn tail_pace_allows_low_rate_and_cuts_off_high_rate_bursts() {
        let t0 = Instant::now();
        let mut pace = TailPace::default();
        // First batch has no prior rate -> immediate snap.
        assert!(!pace.should_smooth(1, 0, t0));
        // 100 ms later (10 Hz), 1 row -> smooth!
        assert!(pace.should_smooth(1, 0, t0 + Duration::from_millis(100)));
        // 50 ms later (20 Hz), 2 rows -> smooth!
        assert!(pace.should_smooth(2, 0, t0 + Duration::from_millis(150)));
        // 16 ms later (> 60 Hz burst) -> bypass!
        assert!(!pace.should_smooth(1, 0, t0 + Duration::from_millis(166)));
        // Large batch (> 3 rows) even after long idle -> bypass!
        assert!(!pace.should_smooth(8, 0, t0 + Duration::from_millis(500)));
        // Ring eviction (removed > 0) -> bypass!
        assert!(!pace.should_smooth(1, 10, t0 + Duration::from_millis(700)));
        // Nearby vs far jump distance gate.
        assert!(should_glide_distance(100, 180));
        assert!(!should_glide_distance(100, 500));
    }

    #[test]
    fn rapid_inter_frame_notches_conserve_exact_total_distance() {
        let t0 = Instant::now();
        let mut s = FlowSmoothScroll::default();
        // 3 rapid wheel notches arrive before any frame paints (`emitted == 0`).
        s.add_delta(100.0, t0);
        s.add_delta(100.0, t0 + Duration::from_millis(12));
        s.add_delta(100.0, t0 + Duration::from_millis(24));
        let mut total = 0.0f32;
        let mut elapsed = 24u64;
        loop {
            elapsed += 16;
            let (step, running, _) = s.advance(t0 + Duration::from_millis(elapsed));
            total += step;
            if !running {
                break;
            }
            assert!(elapsed <= 600);
        }
        assert!(
            (total - 300.0).abs() < 0.05,
            "3 inter-frame notches must conserve full 300 px, got {total}"
        );
    }

    #[test]
    fn tail_pace_split_packet_zero_added_does_not_reset_interval() {
        let t0 = Instant::now();
        let mut pace = TailPace::default();
        assert!(!pace.should_smooth(1, 0, t0));
        assert!(pace.should_smooth(1, 0, t0 + Duration::from_millis(100)));
        // Second USB packet finishing the same line (added == 0) must not clobber last_publish.
        assert!(!pace.should_smooth(0, 0, t0 + Duration::from_millis(112)));
        // Next line arrives at t=145ms (45ms after t=100ms >= 40ms) -> still qualifies as smooth!
        assert!(pace.should_smooth(1, 0, t0 + Duration::from_millis(145)));
    }

    #[test]
    fn uniform_page_target_advances_in_tall_viewports_and_clamps_bounds() {
        // Tall viewport (800 px = ~36 rows at 22 px/row) must still advance on PageDown
        // by 85% of viewport (680 px), not stall at 20 rows.
        let y1 = uniform_page_target_y(0.0, 800.0, 22.0, 5000.0, true);
        assert!((y1 - 680.0).abs() < 1e-3, "got {y1}");
        let y2 = uniform_page_target_y(y1, 800.0, 22.0, 5000.0, true);
        assert!((y2 - 1360.0).abs() < 1e-3, "got {y2}");
        // PageUp retreats by the same page step and clamps at 0.
        assert!((uniform_page_target_y(y1, 800.0, 22.0, 5000.0, false) - 0.0).abs() < 1e-3);
        assert_eq!(uniform_page_target_y(100.0, 800.0, 22.0, 5000.0, false), 0.0);
        // Short viewport still moves by at least 20 rows (440 px), clamped at max_y.
        assert!((uniform_page_target_y(0.0, 300.0, 22.0, 5000.0, true) - 440.0).abs() < 1e-3);
        assert_eq!(uniform_page_target_y(4900.0, 800.0, 22.0, 5000.0, true), 5000.0);
    }
}

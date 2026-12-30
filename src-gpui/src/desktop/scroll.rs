use super::*;
use gpui_kit::base::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use std::cell::Cell;

pub(super) const GUTTER: f32 = 12.;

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
    pub(crate) fn desktop_list(&self, body: AnyElement, cx: &Context<Self>) -> Div {
        let p = Palette::get(cx);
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
                        let pos = l.doc.start(row);
                        l.seek(pos, cx);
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
                    .child(div().flex_1().min_w_0().h_full().child(body))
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
    use super::snap_overview_vis_idx;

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
}

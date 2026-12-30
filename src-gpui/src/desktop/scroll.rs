use super::*;
use gpui_kit::base::{Scrollbar, ScrollbarHandle, ScrollbarMode};
use std::cell::Cell;

pub(super) const GUTTER: f32 = 12.;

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
        let total = self.doc.lines().max(1);
        let has_marks = self.mode != Mode::Hex
            && (!a.bookmarks.is_empty() || !a.hits.is_empty() || !a.watch_marks.is_empty());
        let overview = has_marks.then(|| {
            // Collect compact normalized Y fractions [0..1] for bookmarks, search hits & watch marks.
            let mut ticks: Vec<(f32, Hsla)> = Vec::new();
            let push_capped = |ticks: &mut Vec<(f32, Hsla)>, iter: Box<dyn Iterator<Item = usize> + '_>, col: Hsla| {
                let mut last_bucket = usize::MAX;
                for row in iter {
                    let frac = (row as f32 + 0.5) / total as f32;
                    let bucket = (frac * 240.0) as usize;
                    if bucket != last_bucket {
                        last_bucket = bucket;
                        ticks.push((frac.clamp(0.0, 1.0), col));
                    }
                }
            };
            push_capped(
                &mut ticks,
                Box::new(a.hits.iter().filter_map(|r| self.doc.row_at(r.start))),
                p.tx.opacity(0.85),
            );
            push_capped(
                &mut ticks,
                Box::new(a.watch_marks.iter().filter_map(|r| self.doc.row_at(r.start))),
                p.bad.opacity(0.9),
            );
            push_capped(
                &mut ticks,
                Box::new(a.bookmarks.iter().copied()),
                p.blue,
            );
            let rect_cell = Rc::new(Cell::new(None::<Bounds<Pixels>>));
            let rect_down = rect_cell.clone();
            let total_rows = self.doc.lines();
            div()
                .id("overview-ruler")
                .relative()
                .w(px(6.))
                .h_full()
                .flex_shrink_0()
                .bg(p.bg)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |l, e: &MouseDownEvent, _, cx| {
                        if let Some(r) = rect_down.get()
                            && total_rows > 0
                        {
                            let h = f32::from(r.size.height).max(1.);
                            let frac = ((f32::from(e.position.y - r.origin.y)) / h).clamp(0., 1.);
                            let row = ((frac * total_rows as f32) as usize).min(total_rows - 1);
                            l.freeze();
                            l.analysis_mut().selected = Some(row);
                            let pos = l.doc.start(row);
                            l.seek(pos, cx);
                            cx.notify();
                        }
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
                                    Bounds::new(point(bounds.origin.x + px(1.), y), size(px(4.), px(2.5))),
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

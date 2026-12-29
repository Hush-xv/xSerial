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
                    .child(rail),
            )
            .when(limit > 0., |d| {
                let left = self.sim().meta_width();
                let width = (self.analysis().width - left).max(1.);
                d.child(self.analysis().pan.bar(left, width, limit, p))
            })
    }
}

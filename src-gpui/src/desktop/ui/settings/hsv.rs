//! Reasonix frontend/pages/components/color_picker.rs, embedded in the settings draft.
use super::transfer::{format_hex, hsv_to_rgb, rgb_to_hsv, rgba_from_rgb};
use super::*;
use gpui_kit::gpui::{linear_color_stop, linear_gradient, rgba};
// Reasonix frontend/regions.rs: the view owns no copy of the draft.
pub(super) struct Preview(WeakEntity<Settings>);
impl Preview {
    pub(super) fn new(cx: &mut Context<Settings>) -> Entity<Self> {
        let owner = cx.weak_entity();
        cx.new(|_| Self(owner))
    }
}
impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0
            .update(cx, |s, cx| s.color_preview(Palette::settings(cx), cx))
            .unwrap_or_else(|_| div())
    }
}
pub(super) fn preview_style(w: &Window) -> StyleRefinement {
    // Swatch row and the two half-rem gaps between the three controls.
    let bar = px(24.).max(px((current().size() * 1.45).round()));
    StyleRefinement::default()
        .w_full()
        .h(bar + px(SV_HEIGHT + HUE_HEIGHT) + w.rem_size())
        .flex_shrink_0()
}
const SV_WIDTH: f32 = 200.;
const SV_HEIGHT: f32 = 136.;
const HUE_HEIGHT: f32 = 14.;
const HUE_STOPS: [(u32, u32); 6] = [
    (0xFF0000, 0xFFFF00),
    (0xFFFF00, 0x00FF00),
    (0x00FF00, 0x00FFFF),
    (0x00FFFF, 0x0000FF),
    (0x0000FF, 0xFF00FF),
    (0xFF00FF, 0xFF0000),
];

#[derive(Clone, Copy)]
enum ColorDrag {
    Sv,
    Hue,
}
#[derive(Default)]
pub(super) struct Picker {
    drag: Option<ColorDrag>,
    hue: f32,
    sat: f32,
    val: f32,
    color: Option<[u8; 3]>,
    bounds: [Rc<std::cell::Cell<Option<Bounds<Pixels>>>>; 2],
}
impl Picker {
    fn anchor(&self, drag: ColorDrag) -> impl IntoElement {
        let bounds = self.bounds[drag as usize].clone();
        canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| ())
            .absolute()
            .inset_0()
    }

    pub(super) fn select(&mut self, color: [u8; 3]) {
        (self.hue, self.sat, self.val) = rgb_to_hsv(color);
        self.color = Some(color);
    }
}
impl Settings {
    pub(super) fn finish_color_drag(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.hsv.drag.take().is_none() {
            return;
        }
        if let Some(color) = self.hsv.color {
            self.hex
                .update(cx, |v, cx| v.set_value(format_hex(color), w, cx));
        }
        cx.notify();
    }
    pub(super) fn track_picker(&self, root: Div, cx: &Context<Self>) -> Div {
        root.on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
            if let Some(drag) = s.hsv.drag {
                if e.pressed_button == Some(MouseButton::Left) && !s.closing && !s.picker.open {
                    s.update_from_pointer(drag, e.position, w, cx);
                    cx.stop_propagation();
                } else {
                    s.finish_color_drag(w, cx)
                }
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|s, _, w, cx| s.finish_color_drag(w, cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|s, _, w, cx| s.finish_color_drag(w, cx)),
        )
    }
    fn update_from_pointer(
        &mut self,
        drag: ColorDrag,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = self.hsv.bounds[drag as usize].get() else {
            return;
        };
        let width = f32::from(bounds.size.width).max(1.);
        let height = f32::from(bounds.size.height).max(1.);
        let rx = ((f32::from(position.x) - f32::from(bounds.left())) / width).clamp(0., 1.);
        let ry = ((f32::from(position.y) - f32::from(bounds.top())) / height).clamp(0., 1.);
        let open = &mut self.hsv;
        match drag {
            ColorDrag::Sv => {
                open.sat = rx;
                open.val = 1. - ry;
            }
            ColorDrag::Hue => {
                open.hue = (rx * 360.).min(359.99);
            }
        }

        let color = hsv_to_rgb(open.hue, open.sat, open.val);
        open.color = Some(color);
        // Show HEX in the live swatch label; the editable field commits once
        // on release. Only footer changes need to invalidate the whole page.
        let was_dirty = self.draft != self.applied;
        self.draft.colors[self.swatch] = Some(color);
        if !self.note.is_empty() || was_dirty != (self.draft != self.applied) {
            self.note = "";
            cx.notify();
        } else {
            window.request_isolated_view_redraw(self.preview.entity_id());
        }
    }
    pub(super) fn hsv_fields(&self, p: Palette, selected: [u8; 3], cx: &Context<Self>) -> Div {
        let mut initial = Picker::default();
        let picker = if self.hsv.color == Some(selected) {
            &self.hsv
        } else {
            initial.select(selected);
            &initial
        };
        let pure_hue = rgba_from_rgb(hsv_to_rgb(picker.hue, 1., 1.));
        let sv_cursor_x = (picker.sat * SV_WIDTH - 6.).clamp(0., SV_WIDTH - 12.);
        let sv_cursor_y = ((1. - picker.val) * SV_HEIGHT - 6.).clamp(0., SV_HEIGHT - 12.);
        let hue_cursor_x = ((picker.hue / 360.) * SV_WIDTH - 7.).clamp(0., SV_WIDTH - 14.);

        let sv_box = div()
            .id("color-picker-sv-box")
            .relative()
            .w(px(SV_WIDTH))
            .h(px(SV_HEIGHT))
            .rounded(px(6.))
            .overflow_hidden()
            .border_1()
            .border_color(p.stroke_strong)
            .bg(pure_hue)
            .cursor_crosshair()
            .child(self.hsv.anchor(ColorDrag::Sv))
            .child(div().absolute().inset_0().bg(linear_gradient(
                90.,
                linear_color_stop(rgb(0xFFFFFF), 0.),
                linear_color_stop(rgba(0xFFFFFF00), 1.),
            )))
            .child(div().absolute().inset_0().bg(linear_gradient(
                180.,
                linear_color_stop(rgba(0x00000000), 0.),
                linear_color_stop(rgb(0x000000), 1.),
            )))
            .child(
                div()
                    .absolute()
                    .left(px(sv_cursor_x))
                    .top(px(sv_cursor_y))
                    .size(px(12.))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(0xFFFFFF))
                    .bg(rgba(0x00000040)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if this.hsv.color != Some(selected) {
                        this.hsv.select(selected)
                    }
                    this.hsv.drag = Some(ColorDrag::Sv);
                    this.update_from_pointer(ColorDrag::Sv, event.position, window, cx);
                    cx.stop_propagation();
                }),
            );

        let mut hue_bar = div()
            .id("color-picker-hue-bar")
            .relative()
            .w(px(SV_WIDTH))
            .h(px(HUE_HEIGHT))
            .rounded_full()
            .overflow_hidden()
            .border_1()
            .border_color(p.stroke)
            .flex()
            .cursor_pointer()
            .child(self.hsv.anchor(ColorDrag::Hue));
        for (start, end) in HUE_STOPS {
            hue_bar = hue_bar.child(div().flex_1().h_full().bg(linear_gradient(
                90.,
                linear_color_stop(rgb(start), 0.),
                linear_color_stop(rgb(end), 1.),
            )));
        }
        let hue_bar = hue_bar
            .child(
                div()
                    .absolute()
                    .left(px(hue_cursor_x))
                    .top(px(0.))
                    .size(px(HUE_HEIGHT))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(0xFFFFFF))
                    .bg(pure_hue),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if this.hsv.color != Some(selected) {
                        this.hsv.select(selected)
                    }
                    this.hsv.drag = Some(ColorDrag::Hue);
                    this.update_from_pointer(ColorDrag::Hue, event.position, window, cx);
                    cx.stop_propagation();
                }),
            );

        div().flex().flex_col().gap_2().child(sv_box).child(hue_bar)
    }
}

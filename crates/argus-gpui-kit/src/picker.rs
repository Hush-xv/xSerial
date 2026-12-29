//! HSV popover with host supplied input, positioning and event bindings.
use crate::placement::{PlacedAt, physical};
use crate::{
    controls::{format_hex, hsv_to_rgb, rgb_to_hsv, rgba_from_rgb},
    foundation::Colors,
    visual::solid,
};
use gpui_kit::gpui::{linear_color_stop, linear_gradient, point, rgb};
use gpui_kit::{prelude::FluentBuilder as _, *};

const POPOVER_WIDTH: f32 = 224.;
const POPOVER_HEIGHT: f32 = 226.;
const MARGIN: f32 = 8.;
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
/// Active mouse drag inside the colour picker popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorDrag {
    Sv,
    Hue,
}

/// Open state and HSV working coordinates of the colour picker popover.
#[derive(Debug, Clone, Copy)]
pub struct ColorPickerState<T> {
    pub target: T,
    pub hue: f32,
    pub sat: f32,
    pub val: f32,
    pub drag: Option<ColorDrag>,
    /// Whether the hex field has a user edit not yet submitted.
    pub hex_dirty: bool,
}
use gpui_kit::component::input::{InputEvent, InputState};
pub trait HexEditor: Sized + 'static {
    type Target: Copy;
    fn picker_mut(&mut self) -> &mut Option<ColorPickerState<Self::Target>>;
    fn saved_hex(&self, target: Self::Target) -> &str;
    fn parse_hex(value: &str) -> Option<[u8; 3]>;
    fn save_hex(
        &mut self,
        target: Self::Target,
        hex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    fn new_hex_input(
        current: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, [Subscription; 2]) {
        let initial = current.to_owned();
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(initial, window, cx);
            state
        });
        let edits = cx.subscribe_in(
            &input,
            window,
            |this, state, event, window, cx| match event {
                InputEvent::Change => {
                    if let Some(picker) = this.picker_mut().as_mut() {
                        picker.hex_dirty = true;
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.apply_hex_input(state, false, true, window, cx);
                }
                InputEvent::Blur => {
                    this.apply_hex_input(state, true, false, window, cx);
                }
                _ => {}
            },
        );
        let picker_window = window.window_handle();
        let host = cx.weak_entity();
        let hex_input = input.downgrade();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if window.window_handle() == picker_window
                && key.key == "tab"
                && !key.modifiers.control
                && !key.modifiers.alt
                && !key.modifiers.platform
                && let Some(input) = hex_input.upgrade()
                && input.read(cx).focus_handle(cx).is_focused(window)
            {
                let _ = host.update(cx, |this, cx| {
                    this.apply_hex_input(&input, true, true, window, cx);
                });
            }
        });
        (input, [edits, keys])
    }
    fn apply_hex_input(
        &mut self,
        input: &Entity<InputState>,
        restore_invalid: bool,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut picker) = *self.picker_mut() else {
            return;
        };
        // Blur and dismissal only submit a new edit. Enter and Tab may
        // explicitly retry a previously submitted color after a save fails.
        if !explicit && !picker.hex_dirty {
            return;
        }
        let raw = input.read(cx).value().to_string();
        let Some(normalized) = picker.submit_hex(
            &raw,
            self.saved_hex(picker.target),
            restore_invalid,
            Self::parse_hex,
        ) else {
            return;
        };
        *self.picker_mut() = Some(picker);
        if raw != normalized {
            input.update(cx, |state, cx| {
                state.set_value(normalized.clone(), window, cx)
            });
        }
        if normalized != self.saved_hex(picker.target) {
            self.save_hex(picker.target, normalized, window, cx);
        }
        cx.notify();
    }
}
impl<T> ColorPickerState<T> {
    pub fn finish_drag(&mut self) -> Option<String> {
        self.drag.take()?;
        self.hex_dirty = false;
        Some(format_hex(hsv_to_rgb(self.hue, self.sat, self.val)))
    }
    pub fn submit_hex(
        &mut self,
        raw: &str,
        saved: &str,
        restore_invalid: bool,
        parse_hex_color: fn(&str) -> Option<[u8; 3]>,
    ) -> Option<String> {
        let rgb = match parse_hex_color(raw) {
            Some(rgb) => rgb,
            None if restore_invalid => parse_hex_color(saved)?,
            None => return None,
        };
        (self.hue, self.sat, self.val) = rgb_to_hsv(rgb);
        self.hex_dirty = false;
        Some(format_hex(rgb))
    }
    pub fn move_pointer(
        &mut self,
        drag: ColorDrag,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> String {
        let width = f32::from(bounds.size.width).max(1.);
        let height = f32::from(bounds.size.height).max(1.);
        let rx = ((f32::from(position.x) - f32::from(bounds.left())) / width).clamp(0., 1.);
        let ry = ((f32::from(position.y) - f32::from(bounds.top())) / height).clamp(0., 1.);
        match drag {
            ColorDrag::Sv => {
                self.sat = rx;
                self.val = 1. - ry;
            }
            ColorDrag::Hue => {
                self.hue = (rx * 360.).min(359.99);
            }
        }
        format_hex(hsv_to_rgb(self.hue, self.sat, self.val))
    }
}
pub fn swatch(
    p: Colors,
    id: &'static str,
    aria: String,
    focus: &FocusHandle,
    swatch_bg: Hsla,
    active: bool,
) -> gpui_kit::base::Button {
    gpui_kit::base::Button::new(id)
        .track_focus(focus)
        .relative()
        .size(px(24.))
        .flex_none()
        .rounded_full()
        .border_2()
        .border_color(if active { p.accent } else { p.stroke_strong })
        .bg(swatch_bg)
        .cursor_pointer()
        .accessibility_label(aria)
        .hover(move |style| style.border_color(p.accent))
}
pub trait PickerHost: Sized + 'static {
    fn begin_drag(
        &mut self,
        drag: ColorDrag,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    fn dismiss_picker(&mut self, submit: bool, window: &mut Window, cx: &mut Context<Self>);
    fn probe(&self, key: &'static str) -> AnyElement;
}
pub struct PickerLayer<T> {
    pub picker: ColorPickerState<T>,
    pub colors: Colors,
    pub current: Option<[u8; 3]>,
    pub at: Bounds<Pixels>,
    pub field: AnyElement,
}
impl<T> PickerLayer<T> {
    pub fn render<H: PickerHost>(self, host: &H, window: &Window, cx: &Context<H>) -> AnyElement {
        let Self {
            picker,
            colors: p,
            current,
            at,
            field,
        } = self;
        let viewport = window.viewport_size();
        let width = px(POPOVER_WIDTH).min(viewport.width - px(2. * MARGIN));
        let left = (at.right() - width)
            .min(viewport.width - width - px(MARGIN))
            .max(px(MARGIN));
        let (top, bottom) = if at.bottom() + px(6. + POPOVER_HEIGHT + MARGIN) <= viewport.height {
            (Some(at.bottom() + px(6.)), None)
        } else if at.top() >= px(6. + POPOVER_HEIGHT + MARGIN) {
            (None, Some(viewport.height - at.top() + px(6.)))
        } else {
            (Some(px(MARGIN)), None)
        };

        let pure_hue = rgba_from_rgb(hsv_to_rgb(picker.hue, 1., 1.));
        let current_bg = current.map(rgba_from_rgb).unwrap_or(pure_hue);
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
            .child(host.probe("color-picker-sv"))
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
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.begin_drag(ColorDrag::Sv, event.position, window, cx);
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
            .child(host.probe("color-picker-hue"));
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
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.begin_drag(ColorDrag::Hue, event.position, window, cx);
                    cx.stop_propagation();
                }),
            );
        let hex_row = div()
            .w(px(SV_WIDTH))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .size(px(24.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(p.stroke_strong)
                    .bg(current_bg),
            )
            .child(div().flex_1().child(field));
        let panel = div()
            .id("color-picker-popover")
            .absolute()
            .left_at(left)
            .when_some(top, |d, top| d.top(top))
            .when_some(bottom, |d, bottom| d.bottom(bottom))
            .w(width)
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .border_1()
            .border_color(p.stroke_strong)
            .rounded(px(8.))
            .bg(solid(p.flyout))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.dismiss_picker(false, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(physical(sv_box))
            .child(physical(hue_bar))
            .child(hex_row);
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("color-picker-layer")
                    .w(viewport.width)
                    .h(viewport.height)
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.dismiss_picker(true, window, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, window, cx| {
                            this.dismiss_picker(true, window, cx);
                        }),
                    )
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(panel),
            ),
        )
        .with_priority(gpui_kit::base::POPUP_PRIORITY - 1)
        .into_any_element()
    }
}

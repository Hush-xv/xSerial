//! Styled GPUI Kit controls. Callers own labels, focus, validation and events.
use crate::foundation::{self, Colors};
use gpui_kit::{
    base::Button,
    component::input::{Input, InputState},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Instant;

/// Shared button faces: plain, accent, danger and ghost.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Accent,
    Danger,
    Ghost,
}
/// A drop-down list that is open, and where its button is.
#[derive(Clone)]
pub struct OpenSelect<P> {
    pub id: SharedString,
    pub options: Vec<String>,
    pub selected: Option<usize>,
    pub active: usize,
    pub anchor: Bounds<Pixels>,
    pub pick: P,
    pub opened: Instant,
    pub scroll: ScrollHandle,
    /// An option that acts even while it is the selected one (one opening a
    /// dialog).
    pub again: Option<usize>,
    /// The options are being listed again (`select_relisted`): none is
    /// picked until they come and take the place of those shown (`relist`).
    pub listing: bool,
}

impl<P> OpenSelect<P> {
    pub fn activate(&mut self, index: usize) {
        self.active = index;
        self.scroll.scroll_to_item(index);
    }

    /// Takes the options listed again, with what picking each does, in
    /// place of those shown; `listing` while more are still to come. The
    /// active option stays where the options read the same.
    pub fn relist(
        &mut self,
        options: Vec<String>,
        selected: Option<usize>,
        pick: P,
        listing: bool,
    ) {
        let same = options == self.options;
        self.options = options;
        self.selected = selected;
        self.pick = pick;
        self.listing = listing;
        if !same {
            self.activate(selected.unwrap_or(0));
        }
    }
}
/// The stronger bottom edge of a Fluent control, over its 1 px stroke; the
/// control must be `relative`.
pub fn control_edge(p: &Colors) -> Div {
    div()
        .absolute()
        .left(px(3.))
        .right(px(3.))
        .bottom(px(-1.))
        .h(px(1.))
        .bg(p.control_edge)
}

/// The accent bottom bar of a Fluent text box (`width` high in `color`,
/// 2 px in `Palette::accent` while focused): drawn over the box's 1 px stroke
/// and inside its bottom edge. A box paints its border over its children, so
/// this goes on a `relative` wrapper without a border, laid over the box.
pub fn accent_edge(color: Hsla, width: Pixels) -> Div {
    div()
        .absolute()
        .left(px(3.))
        .right(px(3.))
        .bottom_0()
        .h(width)
        .bg(color)
}

/// Focus ring around a keyboard-focused box: a 2 px outline 1 px outside
/// its edge, around its 4 px corners. `border` is the box's own border
/// width, which absolutely placed children start inside of. The box must be
/// `relative`.
pub fn focus_ring(color: Hsla, border: Pixels) -> Div {
    let out = -(border + px(3.));
    div()
        .absolute()
        .top(out)
        .bottom(out)
        .left(out)
        .right(out)
        .border_2()
        .border_color(color)
        .rounded(px(7.))
}

/// The mark at the start of a selected row, option or current item: a 3 by
/// 16 px bar in `color` (the accent), centred on the row, as Fluent's list
/// selection indicator. The mark is what sets the selection apart, at over
/// 3:1 against the row and the surface in either theme; a tint or a raised
/// face alone stays near 1:1 on the light theme's near-white surfaces. The row
/// must be `relative`; callers may move the mark (`left`).
pub fn selection_mark(color: Hsla) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(div().w(px(3.)).h(px(16.)).rounded(px(2.)).bg(color))
}
pub fn brighter(color: Hsla) -> Hsla {
    Hsla {
        l: (color.l * 1.08).min(1.),
        ..color
    }
}

pub trait ButtonExt {
    /// Disables the button while keeping its resting appearance unchanged.
    fn inert(self, disabled: bool) -> Self;
    /// Disables the button and dims it to half opacity (matching disabled
    /// drop-downs and hotkey controls while recording a key).
    fn inert_dimmed(self, disabled: bool) -> Self;
}
impl ButtonExt for gpui_kit::base::Button {
    fn inert(self, disabled: bool) -> Self {
        self.disabled(disabled)
    }
    fn inert_dimmed(self, disabled: bool) -> Self {
        self.disabled(disabled).when(disabled, |b| b.opacity(0.5))
    }
}
pub const SUPERSEDED_OPACITY: f32 = 0.5;
/// Content and presentation of the trigger. Popup behavior belongs to its owner.
pub struct SelectFace<'a> {
    pub id: SharedString,
    pub name: SharedString,
    pub focus: &'a FocusHandle,
    pub options: &'a [String],
    pub selected: Option<usize>,
    pub open: bool,
    pub compact: bool,
    pub superseded: bool,
    pub line_height: DefiniteLength,
}
#[derive(Clone, Copy)]
pub struct Controls {
    pub colors: Colors,
    pub font: fn(f32) -> Pixels,
}
impl Controls {
    pub fn button(
        self,
        id: SharedString,
        text: SharedString,
        tone: Tone,
        small: bool,
        icon_only: bool,
        decorate: impl FnOnce(Button, &SharedString, Hsla) -> Button,
    ) -> Button {
        let p = self.colors;
        let clear = p.background.opacity(0.);
        let (bg, fg, border) = match tone {
            Tone::Plain => (p.control_face, p.ink, p.stroke),
            Tone::Accent => (p.accent, p.on_accent, clear),
            Tone::Danger => (p.danger, p.on_danger, clear),
            Tone::Ghost => (clear, p.ink, clear),
        };
        let height = if small { px(24.) } else { px(32.) };
        gpui_kit::base::Button::new(id.clone())
            .relative()
            .h(height)
            .when(icon_only, |b| b.w(height))
            .when(!icon_only, |b| b.px(if small { px(8.) } else { px(12.) }))
            .flex_shrink_0()
            .gap(px(6.))
            .rounded(px(4.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .text_size((self.font)(13.))
            .whitespace_nowrap()
            .hover(move |s| match tone {
                Tone::Plain => s.bg(p.control_hover),
                Tone::Ghost => s.bg(p.hover),
                Tone::Accent => s.bg(brighter(p.accent)),
                Tone::Danger => s.bg(brighter(p.danger)),
            })
            .active(move |s| match tone {
                Tone::Plain | Tone::Ghost => s.bg(p.press).text_color(p.muted),
                Tone::Accent => s.bg(p.accent.opacity(0.9)),
                Tone::Danger => s.bg(p.danger.opacity(0.9)),
            })
            .when(tone == Tone::Plain, |b| b.child(control_edge(&p)))
            .accessibility_label(text.clone())
            .map(|b| decorate(b, &id, fg))
            .when(!text.is_empty(), |b| b.child(text))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
    pub fn switch(
        self,
        id: SharedString,
        name: SharedString,
        value: bool,
        disabled: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Button {
        let p = self.colors;
        let offset = gpui_kit::base::motion::transition(
            (ElementId::Name(id.clone()), "thumb"),
            if value { 20f32 } else { 0. },
            foundation::fluent(167, foundation::ease_move),
            window,
            cx,
        );
        let group: SharedString = format!("switch-{id}").into();
        let thumb = if value { p.on_accent } else { p.muted };
        gpui_kit::base::Button::new(ElementId::Name(id.clone()))
            .group(group.clone())
            .role(Role::Switch)
            .accessibility_label(name)
            .relative()
            .w(px(40.))
            .h(px(20.))
            .flex_shrink_0()
            .rounded(px(10.))
            .border_1()
            .border_color(if value { p.accent } else { p.muted })
            .bg(if value {
                p.accent
            } else {
                p.background.opacity(0.)
            })
            .when(value, |b| b.hover(move |s| s.bg(brighter(p.accent))))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(offset))
                    .w(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id("switch-thumb")
                            .size(px(12.))
                            .rounded_full()
                            .bg(thumb)
                            .group_hover(group.clone(), |s| s.size(px(14.)))
                            .group_active(group, |s| s.w(px(17.)).h(px(14.))),
                    ),
            )
            .inert(disabled)
    }
    pub fn labeled_switch(self, caption: SharedString, button: Button) -> Div {
        let p = self.colors;
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .flex_shrink_0()
            .child(
                div()
                    .min_w(px(26.))
                    .flex()
                    .justify_end()
                    .text_color(p.muted)
                    .child(caption),
            )
            .child(button)
    }
    pub fn keycaps(self, keys: &[String], off: bool, flash: f32) -> Div {
        let p = self.colors;
        let tint = move |rest: Hsla| {
            if flash > 0. {
                rest.blend(p.accent.opacity(flash))
            } else {
                rest
            }
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .children(keys.iter().map(|key| {
                div()
                    .px(px(8.))
                    .py(px(2.))
                    .border_1()
                    .border_b_2()
                    .when(off, |d| d.border_dashed())
                    .border_color(tint(p.stroke_strong))
                    .rounded(px(4.))
                    .bg(p.control_face)
                    .text_size((self.font)(12.))
                    .text_color(tint(if off { p.muted } else { p.ink }))
                    .whitespace_nowrap()
                    .child(key.clone())
            }))
    }
    pub fn placeholder(self, text: SharedString, left: Pixels, right: Pixels) -> Div {
        let p = self.colors;
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(left)
            .right(right)
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size((self.font)(13.))
            .line_height(rems(1.25))
            .text_color(p.faint)
            // The input under it is named by the same text: assistive technology
            // would read it twice.
            .child(Text::new_inaccessible(text))
    }
    pub fn text_field(
        self,
        state: &Entity<InputState>,
        input: Input,
        placeholder_text: SharedString,
        enabled: bool,
        window: &Window,
        cx: &App,
    ) -> Div {
        let p = self.colors;
        let state = state.read(cx);
        let focused = enabled && state.focus_handle(cx).is_focused(window);
        let empty = state.value().is_empty();
        let (height, pad) = (px(32.), px(10.));
        let face = div()
            .relative()
            .size_full()
            .px(pad)
            .flex()
            .items_center()
            .border_1()
            .border_color(p.stroke)
            .rounded(px(4.))
            .bg(p.control_face)
            .when(!focused, |d| d.child(control_edge(&p)))
            .when(empty, |d| {
                d.child(self.placeholder(placeholder_text.clone(), pad, pad))
            })
            .child(
                input
                    .appearance(false)
                    .px_0()
                    .py_0()
                    .text_size((self.font)(13.))
                    .aria_label(placeholder_text),
            );
        div()
            .relative()
            .h(height)
            .child(face)
            .when(focused, |d| d.child(accent_edge(p.accent, px(2.))))
    }
    pub fn select_face(self, face: SelectFace<'_>) -> Button {
        let SelectFace {
            id,
            name,
            focus,
            options,
            selected,
            open,
            compact,
            superseded,
            line_height,
        } = face;
        let p = self.colors;
        gpui_kit::base::Button::new(ElementId::Name(id.clone()))
            .track_focus(focus)
            .role(Role::ComboBox)
            .line_height(line_height)
            .accessibility_label(name)
            .key_context("Combobox")
            .relative()
            .flex_shrink_0()
            .justify_start()
            .rounded(px(4.))
            .border_1()
            .hover(move |s| {
                let s = s.bg(p.control_hover);
                if superseded { s.opacity(1.) } else { s }
            })
            .when(superseded && !open, |b| b.opacity(SUPERSEDED_OPACITY))
            .map(|button| {
                if compact {
                    button
                        .min_w_0()
                        .h(px(18.))
                        .ml(px(-4.))
                        .pl(px(4.))
                        .pr(px(2.))
                        .gap(px(2.))
                        .border_color(gpui_kit::gpui::transparent_black())
                        .when(open, |b| b.bg(p.control_hover))
                        .child(
                            div().min_w_0().truncate().child(
                                selected
                                    .and_then(|i| options.get(i))
                                    .cloned()
                                    .unwrap_or_default(),
                            ),
                        )
                } else {
                    button
                        .h(px(32.))
                        .pl(px(11.))
                        .pr(px(10.))
                        .gap(px(10.))
                        .border_color(p.stroke)
                        .bg(if open {
                            p.control_hover
                        } else {
                            p.control_face
                        })
                        .text_color(p.ink)
                        .text_size((self.font)(13.))
                        .active(move |s| s.text_color(p.muted))
                        .child(control_edge(&p))
                        .child(
                            // Every label in one column, the others without
                            // height: the button is as wide as the longest.
                            div().flex_1().flex().flex_col().children(
                                options.iter().enumerate().map(|(index, option)| {
                                    div()
                                        .whitespace_nowrap()
                                        .when(Some(index) != selected, |d| {
                                            d.h_0().overflow_hidden().invisible()
                                        })
                                        .child(option.clone())
                                }),
                            ),
                        )
                }
            })
    }
}
impl Controls {
    pub fn checkbox<E: IntoElement>(
        self,
        checked: bool,
        fixed: bool,
        mark: impl FnOnce(Hsla) -> E,
    ) -> Div {
        let p = self.colors;
        let base = div()
            .size(px(18.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.));
        if checked {
            base.bg(if fixed {
                p.accent.opacity(0.45)
            } else {
                p.accent
            })
            .child(mark(p.on_accent))
        } else {
            base.border_1()
                .border_color(p.stroke_strong)
                .bg(p.control_face)
        }
    }
}
pub fn rgba_from_rgb([r, g, b]: [u8; 3]) -> Hsla {
    gpui_kit::gpui::rgba((u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | 0xFF)
        .into()
}

pub fn format_hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn rgb_to_hsv([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let rf = f32::from(r) / 255.;
    let gf = f32::from(g) / 255.;
    let bf = f32::from(b) / 255.;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let hue = if delta <= 1e-6 {
        0.
    } else if (max - rf).abs() <= 1e-6 {
        60. * (((gf - bf) / delta).rem_euclid(6.))
    } else if (max - gf).abs() <= 1e-6 {
        60. * ((bf - rf) / delta + 2.)
    } else {
        60. * ((rf - gf) / delta + 4.)
    };
    let sat = if max <= 1e-6 { 0. } else { delta / max };
    (hue, sat, max)
}

pub fn hsv_to_rgb(hue: f32, sat: f32, val: f32) -> [u8; 3] {
    let h = hue.rem_euclid(360.);
    let s = sat.clamp(0., 1.);
    let v = val.clamp(0., 1.);
    let c = v * s;
    let x = c * (1. - ((h / 60.) % 2. - 1.).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60. {
        (c, x, 0.)
    } else if h < 120. {
        (x, c, 0.)
    } else if h < 180. {
        (0., c, x)
    } else if h < 240. {
        (0., x, c)
    } else if h < 300. {
        (x, 0., c)
    } else {
        (c, 0., x)
    };
    [
        ((r1 + m) * 255.).round().clamp(0., 255.) as u8,
        ((g1 + m) * 255.).round().clamp(0., 255.) as u8,
        ((b1 + m) * 255.).round().clamp(0., 255.) as u8,
    ]
}

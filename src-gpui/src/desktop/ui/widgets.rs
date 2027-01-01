//! Shared controls adapted from Reasonix-Desktop frontend/widgets.rs.
use super::*;
pub(super) fn control_edge(p: &Palette) -> Div {
    div()
        .absolute()
        .left(px(3.))
        .right(px(3.))
        .bottom(px(-1.))
        .h(px(1.))
        .bg(p.stroke.opacity(0.75))
}

/// The accent bottom bar of a Fluent text box (`width` high in `color`,
/// 2 px in `Palette::accent` while focused): drawn over the box's 1 px stroke
/// and inside its bottom edge. A box paints its border over its children, so
/// this goes on a `relative` wrapper without a border, laid over the box.
pub(super) fn accent_edge(color: Hsla, width: Pixels) -> Div {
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
pub(super) fn focus_ring(color: Hsla, border: Pixels) -> Div {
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

// Reasonix theme::font, using the effective app scale and font size.
pub(super) fn font_size(size: f32) -> Pixels {
    px(size * settings::with_current(|a| a.size()) / 13.)
}

// Keep Kit button semantics (e.g. disabled and keyboard activation) with the
// mother application's button_face geometry and interaction colours.
pub(super) fn plain(id: impl Into<ElementId>, p: Palette) -> Button {
    motion::button(Button::new(id))
        .outline()
        .h(font_size(32.).max(px(30.)))
        .rounded(px(4.))
        .gap(px(6.))
        .px(px(12.))
        .text_size(font_size(13.))
        .border_color(p.edge)
        .text_color(p.ink)
        .bg(p.flyout)
        .hover(move |s| s.bg(p.hover))
        .active(move |s| s.bg(p.pressed))
}

pub(super) fn ghost(id: impl Into<ElementId>) -> Button {
    Button::new(id).small().ghost().rounded(px(4.))
}

pub(super) fn text_box(
    field: &Entity<InputState>,
    content: Input,
    p: Palette,
    filled: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let focused = field.read(cx).focus_handle(cx).is_focused(window);
    let edge = if focused {
        Some(px(2.))
    } else {
        filled.then_some(px(1.))
    };
    let face = div()
        .relative()
        .size_full()
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(if filled {
            p.accent.opacity(0.55)
        } else {
            p.edge
        })
        .bg(if focused { p.bg } else { p.flyout })
        .when(!filled && !focused, |d| d.hover(move |s| s.bg(p.hover)))
        .when(edge.is_none(), |d| d.child(control_edge(&p)))
        .child(content.appearance(false).size_full());
    div()
        .relative()
        .w_full()
        .h(font_size(32.).max(px(30.)))
        .flex_shrink_0()
        .child(face)
        .when_some(edge, |d, width| d.child(accent_edge(p.accent, width)))
}

pub(super) fn selection_mark(color: Hsla) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(div().w(px(3.)).h(px(16.)).rounded(px(2.)).bg(color))
}
pub(super) fn flyout_shadow(dark: bool) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., if dark { 0.42 } else { 0.14 }),
            offset: point(px(0.), px(if dark { 12. } else { 8. })),
            blur_radius: px(if dark { 32. } else { 28. }),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., if dark { 0.25 } else { 0.06 }),
            offset: point(px(0.), px(2.)),
            blur_radius: px(if dark { 8. } else { 6. }),
            spread_radius: px(0.),
            inset: false,
        },
    ]
}
pub(super) fn keycaps(key: &str, p: Palette) -> Div {
    row().gap(px(3.)).children(key.split('+').map(|label| {
        div()
            .px(unit(4.))
            .border_1()
            .border_b_2()
            .border_color(p.stroke)
            .rounded(px(4.))
            .bg(p.panel)
            .text_size(unit(12.))
            .text_color(p.ink)
            .whitespace_nowrap()
            .child(label.to_owned())
    }))
}

// Reasonix frontend/theme.rs text_width. Measure with the same fallback chain as the control.
pub(super) fn text_width(text: &str, size: Pixels, window: &Window) -> Pixels {
    let font = settings::with_current(|a| a.face(false));
    let run = TextRun {
        len: text.len(),
        font,
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .layout_line(text, size, &[run], None)
        .width
}

// Reasonix frontend/widgets.rs. An interrupted opening retracts from its current extent.
pub(super) fn rolled(opened: Instant, leaving: Option<Instant>, cx: &App) -> Option<f32> {
    rolled_from(0., opened, leaving, cx)
}

pub(super) fn rolled_from(from: f32, opened: Instant, leaving: Option<Instant>, cx: &App) -> Option<f32> {
    if !motion::enabled(cx) {
        return leaving.is_none().then_some(1.);
    }
    let elapsed = leaving
        .unwrap_or_else(Instant::now)
        .saturating_duration_since(opened)
        .as_secs_f32();
    let shown = if motion::prism_motion() {
        prism_core::motion::Spring::Snappy
            .response(elapsed.min(0.19))
            .clamp(0., 1.)
    } else {
        theme::ease_out((elapsed / 0.167).min(1.))
    };
    let left = leaving.map_or(1., |at| 1. - at.elapsed().as_secs_f32() / 0.083);
    (left > 0.).then_some((from + (1. - from) * shown) * left)
}
struct SuppressedTip;
impl Render for SuppressedTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_0()
    }
}

pub(in crate::desktop) fn tooltip(text: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> AnyView {
    if menus::active(window, cx) || select::active(window, cx) {
        return cx.new(|_| SuppressedTip).into();
    }
    gpui_kit::component::tooltip::Tooltip::new(text.into()).build(window, cx)
}

pub(in crate::desktop::ui) fn input(state: &Entity<InputState>) -> Input {
    use gpui_kit::component::input::{Copy, Cut, Paste, SelectAll};
    let source = state.downgrade();
    Input::new(state).context_menu(move |menu, _, cx| {
        let Some(source) = source.upgrade() else {
            return menu;
        };
        let capabilities = source.read(cx).context_menu_capabilities();
        let editable = !capabilities.is_disabled() && !capabilities.is_readonly();
        let copyable = capabilities.is_copyable();
        menu.menu_with_disabled("剪切", !(editable && copyable), Box::new(Cut))
            .menu_with_disabled("复制", !copyable, Box::new(Copy))
            .menu_with_disabled("粘贴", !editable, Box::new(Paste))
            .separator()
            .menu("全选", Box::new(SelectAll))
    })
}

// Tint an opaque frost layer to protect potentially sensitive text
// behind a menu. Keep foreground, focus and danger colors independent.
pub(in crate::desktop::ui) fn flyout_fill(p: Palette) -> gpui_kit::gpui::Background {
    use gpui_kit::gpui::{linear_color_stop, linear_gradient};
    if !theme::prism_enabled() {
        return p.bg.into();
    }
    let o = prism::effective(settings::optics());
    if o.mode == 0 || o.material == 2 {
        return p.bg.into();
    }
    let upper = p
        .panel
        .blend(p.accent.opacity(if p.dark { 0.105 } else { 0.065 }));
    let lower = p.panel.blend(p.bg.opacity(0.48));
    linear_gradient(
        157.,
        linear_color_stop(upper, 0.),
        linear_color_stop(lower, 1.),
    )
}
pub(in crate::desktop::ui) fn action(id: impl Into<ElementId>) -> Button {
    motion::button(Button::new(id))
}

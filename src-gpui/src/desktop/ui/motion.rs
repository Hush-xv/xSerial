//! Presentation only. Selection, focus and transport changes take effect immediately.
use super::*;
use gpui_kit::base::{
    animation::cubic_bezier,
    motion::{Transition, transition},
};
use std::cell::Cell;

pub(super) fn enabled(cx: &App) -> bool {
    settings::motion_enabled() && !cx.reduce_motion()
}

pub(super) fn prism_motion() -> bool {
    if !theme::prism_enabled() {
        return false;
    }
    let o = settings::optics();
    o.mode == 2 && o.moving() && settings::motion_enabled()
}

// Use the button's own hover event so disabled and occluded controls stay idle.
// The absolute highlight neither changes the hit box nor moves the label.
pub(super) fn button(button: Button) -> Button {
    if !prism_motion() {
        return button;
    }
    let target = Rc::new(std::cell::OnceCell::<Entity<bool>>::new());
    let listener = target.clone();
    button
        .on_hover(move |hover, _, cx| {
            if let Some(state) = listener.get() {
                state.update(cx, |value, cx| {
                    if *value != *hover {
                        *value = *hover;
                        cx.notify();
                    }
                });
            }
        })
        .child(
            canvas(
                move |bounds, w, cx| {
                    if cx.reduce_motion() {
                        return 0.;
                    }
                    let state = w.use_keyed_state("prism-button-hover", cx, |_, _| false);
                    let hover = *state.read(cx) && bounds.contains(&w.mouse_position());
                    let _ = target.set(state);
                    let policy = Transition::new(Duration::from_millis(235))
                        .ease(|t| prism_core::motion::Spring::Micro.response(t * 0.235));
                    transition(
                        "prism-button-gleam",
                        if hover { 1f32 } else { 0. },
                        policy,
                        w,
                        cx,
                    )
                },
                |b, amount, w, _| {
                    if amount > 0.01 {
                        let width = b.size.width * (amount * 0.84).min(1.);
                        let pos = b.origin + point((b.size.width - width) * 0.5, px(0.));
                        w.paint_quad(fill(
                            Bounds::new(pos, size(width, px(1.))),
                            hsla(0., 0., 1., 0.42 * amount),
                        ));
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

pub(super) fn moving(ms: u64) -> Transition {
    if theme::prism_enabled() && settings::optics().pace==3 {
        return Transition::new(Duration::from_millis(90));
    }
    if prism_motion() {
        return Transition::new(Duration::from_millis(260))
            .ease(|t| prism_core::motion::Spring::Indicator.response(t * 0.26));
    }
    Transition::new(Duration::from_millis(ms)).ease(cubic_bezier(0.33, 0., 0.1, 1.))
}

/// Sample even while closed, so a reversal continues at the current position.
/// Skipping the channel drops its keyed state (drag, zen, reduced motion).
pub(super) fn reveal(
    id: &'static str,
    open: bool,
    immediate: bool,
    enter: u64,
    exit: u64,
    w: &mut Window,
    cx: &mut App,
) -> f32 {
    let target = if open { 1_f32 } else { 0. };
    if immediate || !enabled(cx) {
        return target;
    }
    let policy = if open && prism_motion() {
        Transition::new(Duration::from_millis(enter)).ease(|t| {
            prism_core::motion::Spring::Gentle
                .response(t * 0.34)
                .clamp(0., 1.)
        })
    } else if open {
        Transition::new(Duration::from_millis(enter)).ease(cubic_bezier(0.33, 1., 0.68, 1.))
    } else {
        Transition::new(Duration::from_millis(exit)).ease(cubic_bezier(0.7, 0., 0.5, 1.))
    };
    transition(id, target, policy, w, cx).clamp(0., 1.)
}

pub(super) fn shield() -> Div {
    div().absolute().top_0().left_0().size_full().occlude()
}

/// Reveal from the trigger edge. Option rows stay at their final screen
/// coordinates, even when the pointer is already over the opening list.
pub(super) fn flyout(
    body: impl IntoElement,
    at: Point<Pixels>,
    extent: Size<Pixels>,
    up: bool,
    shown: f32,
) -> Div {
    let hidden = extent.height * (1. - shown);
    let shift = if up { hidden } else { px(0.) };
    div()
        .absolute()
        .left(at.x)
        .top(at.y + shift)
        .w(extent.width)
        .h(extent.height - hidden)
        .when(shown < 1., |d| d.overflow_hidden().opacity(0.68 + 0.32 * shown))
        .child(
            div()
                .absolute()
                .top(-shift)
                .left_0()
                .w(extent.width)
                .h(extent.height)
                .child(body),
        )
}

/// Only the mask moves. The workspace reserves the final width exactly once.
pub(super) fn drawer(
    content: impl IntoElement,
    width: f32,
    progress: f32,
    left: bool,
    open: bool,
    p: Palette,
) -> Div {
    let span = (progress * width).round();
    let slide = (1. - progress) * 14.;
    let alpha = (0.38 + 0.62 * progress).clamp(0., 1.);
    div()
        .absolute()
        .top_0()
        .h_full()
        .w(px(span))
        .overflow_hidden()
        // While closing, the rail overlaps the resized log. Hide the text underneath.
        .when(
            !left || !open || !theme::prism_enabled() || settings::optics().mode == 0,
            |d| d.bg(p.panel),
        )
        .when(left, |d| d.left_0())
        .when(!left, |d| d.right_0())
        .child(
            div()
                .absolute()
                .top_0()
                .w(px(width))
                .h_full()
                .when(left, |d| d.left_0())
                .when(!left, |d| d.right_0())
                .when(progress < 1., |d| d.paint_transform(LiveTransformValue {
                    offset: point(px(if left { -slide } else { slide }), px(0.)),
                    opacity: alpha,
                    ..Default::default()
                }))
                .child(content),
        )
        .when(!open, |d| d.child(shield()))
}

pub(super) fn notice(body: Div, cx: &App) -> AnyElement {
    if !enabled(cx) {
        return body.into_any_element();
    }
    super::shift::shifted(body, Point::default(), 1.)
        .with_animation(
            "log-notice-in",
            Animation::new(Duration::from_millis(120)),
            |d, t| d.at(point(px(0.), px(-3. * (1. - t))), 0.6 + 0.4 * t),
        )
        .into_any_element()
}

pub(super) fn pane_content(
    side: Div,
    dest: Pane,
    highlight: bool,
    w: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let filter = dest == Pane::Filter;
    super::live_motion::enter(
        side,
        "pane-in",
        dest as usize * 2 + usize::from(filter && highlight),
        point(px(8.), px(0.)),
        if filter { 120 } else { 160 },
        w,
        cx,
    )
}

#[derive(Clone, Copy)]
pub(super) enum Mark {
    Tab,
    Segment,
}

/// Measure actual children, including font scaling, badges and variable tab widths.
/// The absolute canvas is child zero and never participates in layout or hit testing.
pub(super) fn track(group: Div, id: &'static str, index: usize, kind: Mark, p: Palette) -> Div {
    let position = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let paint = position.clone();
    let (ms, color, radius) = match kind {
        Mark::Tab => (
            160,
            if theme::prism_enabled() && settings::optics().mode != 0 {
                p.accent
            } else {
                p.blue
            },
            1.,
        ),
        Mark::Segment => (167, p.selected, 6.),
    };
    group
        .relative()
        .child(
            canvas(
                |_, _, _| (),
                move |_, _, w, _| {
                    if let Some(b) = paint.get() {
                        w.paint_quad(fill(b, color).corner_radii(px(radius)));
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .on_children_prepainted(move |bounds, w, cx| {
            let (Some(base), Some(item)) = (bounds.first(), bounds.get(index + 1)) else {
                return;
            };
            let mut target = *item;
            target.origin -= base.origin;
            match kind {
                Mark::Tab => {
                    target.origin.x += px(6.);
                    target.origin.y += item.size.height;
                    target.size = size((item.size.width - px(12.)).max(px(0.)), px(2.));
                }
                Mark::Segment => {}
            }
            let mut b = if enabled(cx) {
                transition(id, target, moving(ms), w, cx)
            } else {
                target
            };
            b.origin = w.pixel_snap_point(b.origin + base.origin);
            position.set(Some(b));
        })
}

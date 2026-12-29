//! Adaptive dialogs, a shared backdrop and feature settings cards.
use crate::{controls::Controls, foundation as theme, visual::solid};
use gpui_kit::base::ElementExt as _;
use gpui_kit::{
    component::dialog::{Dialog, DialogEntrance},
    gpui::OverlayFade,
    prelude::FluentBuilder as _,
    *,
};
use std::{cell::RefCell, collections::HashMap};
/// The room the component's dialog keeps for focus rings around its body
/// (`FOCUS_RING_WIDTH` in `gpui-component`, not exported): a negative margin
/// on the body's box, taken back by the same padding on its scroll content.
const FOCUS_RING_ROOM: f32 = 3.;
pub type Heights = Rc<RefCell<HashMap<(u64, u8), Pixels>>>;
pub type PartTrace = fn((u64, u8), Pixels, Pixels);
/// Measurement state for a render. Keep the same height map across frames.
pub struct DialogParts {
    pub heights: Heights,
    pub changed: fn(Pixels, Pixels, f32) -> bool,
    pub trace: Option<PartTrace>,
}
impl DialogParts {
    fn note(&self, key: (u64, u8), top: Pixels, height: Pixels, window: &mut Window, cx: &mut App) {
        if let Some(trace) = self.trace {
            trace(key, top, height);
        }
        let parts = &self.heights;
        let previous = parts.borrow().get(&key).copied();
        if previous.is_none_or(|previous| (self.changed)(previous, height, window.scale_factor())) {
            // Keep the previous scene on screen while the transparent panel is
            // measured. The next layout paints its first positioned frame.
            if previous.is_none() {
                window.defer_presentation_until_layout();
            }
            parts.borrow_mut().insert(key, height);
            window.defer(cx, |window, _| window.refresh());
        }
    }
    pub fn measure(self, id: u64, slot: u8) -> Div {
        div()
            .flex()
            .flex_col()
            .on_prepaint(move |bounds, window, cx| {
                self.note((id, slot), bounds.top(), bounds.size.height, window, cx)
            })
    }
    /// A dialog's body (slot 0). Its content is laid out at its own height
    /// (block flow, so nothing in it shrinks) and measured, while the body is
    /// held to the room the dialog's drawn height leaves it
    /// (`DialogFrame::clip`): content that fits, or that the dialog is still
    /// easing toward, never makes it scroll.
    pub fn body(
        self,
        id: u64,
        frame: Option<&DialogFrame>,
        scrollbar: impl FnOnce(&ScrollHandle) -> AnyElement,
    ) -> Stateful<Div> {
        let (clip, scrollable, scroll) = frame
            .map(|frame| (frame.clip, frame.clip.is_none(), frame.scroll.clone()))
            .unwrap_or_else(|| (None, false, ScrollHandle::new()));
        let measured_scroll = scroll.clone();
        div()
            .on_children_prepainted(move |_, window, cx| {
                // Tracked scrollers store child bounds on the handle instead
                // of passing them to this listener. Skip the scrollbar overlay.
                let children = (1..measured_scroll.children_count())
                    .filter_map(|index| measured_scroll.bounds_for_item(index))
                    .collect::<Vec<_>>();
                let top = children.iter().map(|c| c.top()).reduce(|a, b| a.min(b));
                let bottom = children.iter().map(|c| c.bottom()).reduce(|a, b| a.max(b));
                if let Some((top, bottom)) = top.zip(bottom) {
                    self.note((id, 0), top, bottom - top, window, cx);
                }
            })
            .id(("dialog-body", id))
            .relative()
            .track_scroll(&scroll)
            .when_some(clip, |d, height| d.h(height))
            // Fill the actual space between the snapped border and footer.
            // An independently rounded height can overflow the component's
            // outer scroller by one device pixel, which captures the wheel.
            // Placed absolutely, the body is not moved by that content's
            // padding, so it gives up the focus-ring room itself; it would
            // otherwise reach that far past the border and the footer.
            .when(scrollable, |d| {
                d.absolute()
                    .left_0()
                    .right_0()
                    .top(px(FOCUS_RING_ROOM))
                    .bottom(px(FOCUS_RING_ROOM))
                    .overflow_y_scroll()
            })
            .when(!scrollable, |d| d.overflow_hidden())
            // The measurement above skips the first child in both cases.
            .child(if scrollable {
                scrollbar(&scroll)
            } else {
                div().absolute().size_0().into_any_element()
            })
    }
}
use std::rc::Rc;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
/// Where a shown dialog sits and how tall it is drawn.
/// Reader dialogs stay centred as content arrives. Forms keep their initial
/// top edge while easing to the new height. Their bodies scroll at the limit.
#[derive(Clone)]
pub struct DialogFrame {
    /// The top edge in the window.
    pub top: Pixels,
    /// The viewport height `top` was centred in: a resized window centres it again.
    pub viewport: Pixels,
    /// The drawn height eases from `from` to `to`, starting at `since`.
    pub from: Pixels,
    pub to: Pixels,
    pub since: Instant,
    /// How long the height eased as last drawn: none under reduced motion,
    /// or when tracking an external animation.
    pub length: Duration,
    /// What the body is held to so that it cannot scroll: the room the drawn
    /// height leaves it. `None` once its content is taller than the dialog
    /// can grow and the height has settled; then the body scrolls.
    pub clip: Option<Pixels>,
    pub scroll: ScrollHandle,
}

#[derive(Clone, Copy)]
pub struct DialogLayout {
    pub viewport: Pixels,
    pub edge: Pixels,
    pub limit: Pixels,
    pub centered: bool,
}

impl DialogFrame {
    /// The drawn height at `now`, easing over `length` on the Fluent move curve.
    pub fn height(&self, now: Instant, length: Duration) -> Pixels {
        let t = now.saturating_duration_since(self.since).as_secs_f32() / length.as_secs_f32();
        if t >= 1. || length.is_zero() {
            self.to
        } else {
            self.from + (self.to - self.from) * theme::ease_move(t)
        }
    }

    /// Whether the height has come to `to`, easing as it was last drawn: at
    /// once under reduced motion (test only, `dialog.settled`).
    pub fn settled(&self, now: Instant) -> bool {
        self.height(now, self.length) == self.to
    }

    pub fn place(
        &mut self,
        natural: Pixels,
        layout: DialogLayout,
        now: Instant,
        length: Duration,
    ) -> (Pixels, Pixels) {
        let DialogLayout {
            viewport,
            edge,
            limit,
            centered,
        } = layout;
        if self.viewport != viewport {
            let fits = natural.min((viewport - edge * 2.).max(px(0.))).min(limit);
            self.top = ((viewport - fits) / 2.).max(edge);
            self.viewport = viewport;
            self.from = fits;
            self.to = fits;
        }
        let cap = if centered {
            viewport - edge * 2.
        } else {
            viewport - self.top - edge
        }
        .min(limit)
        .max(px(0.));
        let target = natural.min(cap);
        if target != self.to {
            self.from = self.height(now, length);
            self.to = target;
            self.since = now;
        }
        self.length = length;
        let height = self.height(now, length);
        if centered {
            self.top = ((viewport - height) / 2.).max(edge);
        }
        (height, cap)
    }
}
pub fn surface(dialog: Dialog, width: f32, style: Controls, shadow: Vec<BoxShadow>) -> Dialog {
    let p = style.colors;
    dialog
        .w(px(width))
        .p_0()
        .gap_0()
        // The interface's 13 px body text; the component's default is larger.
        .text_size((style.font)(13.))
        .bg(solid(p.flyout))
        .border_color(p.stroke_strong)
        .rounded(px(8.))
        .shadow(shadow)
        .close_button(false)
        // The entrance, the exit and the scrim (`Scrim`, drawn over the chart
        // layer too) are drawn separately; the backdrop only takes the clicks.
        .entrance(DialogEntrance::None)
}
const SCRIM_FADE: Duration = Duration::from_millis(167);

/// Fade clocks for the dim shared by all dialogs. Reversing a fade shifts the
/// new clock so the first frame has the current opacity and the same speed.
#[derive(Default)]
pub struct ScrimState {
    /// Single-surface fixed dims last until the panel is removed.
    panel: Cell<bool>,
    ramp: Cell<Option<OverlayFade>>,
}

impl ScrimState {
    pub fn show(&self, now: Instant) -> bool {
        self.panel.set(true);
        self.target(now, true)
    }

    pub fn start_exit(&self, now: Instant) {
        self.target(now, false);
    }

    pub fn remove_panel(&self, now: Instant, immediate: bool) {
        self.panel.set(false);
        if immediate {
            self.ramp.set(None);
        } else {
            self.start_exit(now);
        }
    }

    fn target(&self, now: Instant, showing: bool) -> bool {
        if self.ramp.get().is_some_and(|ramp| ramp.showing) == showing {
            return false;
        }
        let (level, _) = self.sample(now, true);
        self.ramp.set(Some(OverlayFade::from_level(
            now, SCRIM_FADE, showing, level,
        )));
        true
    }

    /// Returns the fraction of the theme's dim and whether it needs another frame.
    fn sample(&self, now: Instant, fade: bool) -> (f32, bool) {
        if !fade {
            return (f32::from(self.panel.get()), false);
        }
        self.ramp.get().map_or((0., false), |fade| fade.sample(now))
    }
}
impl ScrimState {
    pub fn render(&self, window: &mut Window, mica: bool, reduce: bool, color: Hsla) -> AnyElement {
        let separate = mica && window.supports_composition_overlay();
        let fade = !reduce && (!mica || separate);
        let (level, moving) = self.sample(Instant::now(), fade);
        let ramp = self.ramp.get();
        let native_exit = separate
            && fade
            && ramp.is_some_and(|r| !r.showing)
            && window.composition_overlay_visible();
        if moving || native_exit {
            window.request_animation_frame();
        }
        if mica
            && (moving || level > 0. || native_exit)
            && let Some(mut ramp) = ramp
        {
            // A fixed dim also records what is visible if motion or the
            // compositor becomes available while the same panel is open.
            if !fade {
                ramp.showing = true;
                ramp.duration = Duration::ZERO;
            }
            return canvas(
                |_, _, _| {},
                move |bounds, _, window, _| window.paint_fading_overlay(bounds, color, ramp),
            )
            .absolute()
            .inset_0()
            .size_full()
            .into_any_element();
        }
        div()
            .absolute()
            .inset_0()
            .when(level > 0., |d| d.bg(color.opacity(level)))
            .into_any_element()
    }
}
pub struct FeatureCard {
    pub glyph: AnyElement,
    pub title: String,
    pub desc: String,
    pub status: AnyElement,
    pub note: AnyElement,
    pub error: Option<AnyElement>,
    pub controls: Vec<AnyElement>,
    pub footer: Option<String>,
}
impl FeatureCard {
    pub fn render(
        self,
        id: &str,
        style: Controls,
        border: Hsla,
        fill: Hsla,
        ring: Option<AnyElement>,
    ) -> AnyElement {
        let p = style.colors;
        let Self {
            glyph,
            title,
            desc,
            status,
            note,
            error,
            controls,
            footer,
        } = self;
        div()
            .id(SharedString::from(format!("setting-{id}")))
            .flex()
            .flex_col()
            .border_1()
            .border_color(border)
            .rounded(px(6.))
            .bg(fill)
            .children(ring)
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_x(px(16.))
                    .gap_y(px(8.))
                    .px(px(16.))
                    .py(px(14.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_grow(1.)
                            .flex_basis(px(176.))
                            .flex()
                            .items_center()
                            .gap(px(16.))
                            .child(div().w(px(20.)).flex_shrink_0().child(glyph))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(title)
                                    .child(
                                        div()
                                            .mt(px(2.))
                                            .text_size((style.font)(12.))
                                            .text_color(p.muted)
                                            .child(desc),
                                    ),
                            ),
                    )
                    .child(status),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .min_h(px(52.))
                    .pl(px(52.))
                    .pr(px(16.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(p.stroke)
                    .flex_wrap()
                    .child(
                        div()
                            .flex_grow(1.)
                            .min_w_0()
                            .flex_basis(px(140.))
                            .text_size((style.font)(12.))
                            .text_color(p.muted)
                            .child(note)
                            .when_some(error, |d, error| {
                                d.child(div().mt(px(4.)).text_color(p.danger).child(error))
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("feature-{id}-controls")))
                            .max_w_full()
                            .overflow_x_scroll()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.))
                            .children(controls),
                    ),
            )
            .when_some(footer, |d, footer| {
                d.child(
                    div()
                        .pl(px(52.))
                        .pr(px(16.))
                        .pb(px(12.))
                        .text_size((style.font)(12.))
                        .text_color(p.faint)
                        .child(footer),
                )
            })
            .into_any_element()
    }
}
const FOLD_OPEN_MS: u64 = 300;
const FOLD_CLOSE_MS: u64 = 200;
/// How far a card's content slides as it unfolds or folds away.
const FOLD_SLIDE: f32 = 8.;
/// Folds `content` away while `open` is false and unfolds it, `delay` ms
/// later, when it turns true: its height eases between none and its own,
/// the content fading in as there is room for it and sliding into place.
/// `gap` is the room its parent keeps above it, folded away with it. None
/// once folded; `content` is needed while it folds away, too. Under reduced
/// motion it shows and goes at once.
pub fn folding(
    id: SharedString,
    open: bool,
    delay: u64,
    gap: f32,
    content: AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let policy = if open {
        theme::fluent(FOLD_OPEN_MS, theme::ease_move).delay(std::time::Duration::from_millis(delay))
    } else {
        theme::fluent(FOLD_CLOSE_MS, theme::ease_move)
    };
    let unfolded = gpui_kit::base::motion::transition(
        id.clone(),
        if open { 1f32 } else { 0. },
        policy,
        window,
        cx,
    );
    // The content's height as last laid out, its gap included: what an
    // unfolding eases to. Unknown before it is first laid out, which is in
    // the first frame of its first unfolding, all but closed anyway.
    let height = window
        .use_keyed_state(SharedString::from(format!("{id}-height")), cx, |_, _| {
            Rc::new(Cell::new(0f32))
        })
        .read(cx)
        .clone();
    if !open && unfolded <= 0. {
        return None;
    }
    let measured = height.clone();
    let content = div()
        .relative()
        .flex_shrink_0()
        .pt(px(gap))
        .child(content)
        .child(
            canvas(
                move |bounds, _, _| measured.set(f32::from(bounds.size.height)),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
    // Over the gap above it, which its content keeps instead.
    let frame = div().id(id).mt(px(-gap)).flex().flex_col();
    if open && unfolded >= 1. {
        return Some(frame.child(content).into_any_element());
    }
    // The content shows once there is room for some of it, and leaves
    // before the room does.
    let shown = ((unfolded - 0.2) / 0.8).clamp(0., 1.);
    Some(
        frame
            .h(px(height.get() * unfolded))
            .overflow_hidden()
            .child(content.opacity(shown).top(px((unfolded - 1.) * FOLD_SLIDE)))
            .into_any_element(),
    )
}
#[cfg(test)]
mod scrim_tests {
    use super::ScrimState;
    use std::time::{Duration, Instant};

    #[test]
    fn fixed_dim_lasts_until_the_last_panel_is_removed() {
        let state = ScrimState::default();
        let shown = Instant::now();
        let end = shown + Duration::from_secs(1);
        assert_eq!(state.sample(shown, false), (0., false));
        assert!(state.show(shown));
        assert_eq!(state.sample(shown, false), (1., false));
        state.start_exit(end);
        for ms in [0, 50, 99] {
            assert_eq!(
                state.sample(end + Duration::from_millis(ms), false),
                (1., false)
            );
        }
        state.remove_panel(end + Duration::from_millis(100), false);
        assert_eq!(
            state.sample(end + Duration::from_millis(100), false),
            (0., false)
        );
    }

    #[test]
    fn animated_scrim_finishes_its_fade_after_the_panel_is_gone() {
        let state = ScrimState::default();
        let shown = Instant::now();
        assert!(state.show(shown));
        let halfway = Duration::from_micros(83_500);
        assert_eq!(state.sample(shown + halfway, true), (0.5, true));
        let closing = shown + Duration::from_secs(1);
        assert_eq!(state.sample(closing, true), (1., false));
        state.start_exit(closing);
        assert_eq!(state.sample(closing + halfway, true), (0.5, true));
        state.remove_panel(closing + Duration::from_millis(100), false);
        let (tail, moving) = state.sample(closing + Duration::from_millis(100), true);
        assert!(moving && tail > 0. && tail < 0.5);
        assert_eq!(
            state.sample(closing + Duration::from_millis(167), true),
            (0., false)
        );
    }

    #[test]
    fn replacing_a_closing_panel_preserves_the_dim_in_both_directions() {
        let state = ScrimState::default();
        let opened = Instant::now();
        state.show(opened);
        let close = opened + Duration::from_secs(1);
        state.start_exit(close);
        let replace = close + Duration::from_micros(41_750);
        assert!(state.show(replace));
        assert_eq!(state.sample(replace, true), (0.75, true));
        assert!(!state.show(replace));
        state.remove_panel(replace, true);
        assert_eq!(state.sample(replace, true), (0., false));
    }

    #[test]
    fn a_reversed_scrim_fade_resumes_from_the_visible_level() {
        let state = ScrimState::default();
        let start = Instant::now();
        let quarter = Duration::from_micros(41_750);
        state.show(start);
        let closing = start + quarter * 2;
        assert_eq!(state.sample(closing, true), (0.5, true));
        state.start_exit(closing);
        assert_eq!(state.sample(closing, true), (0.5, true));
        let reopening = closing + quarter;
        state.remove_panel(reopening, false);
        assert!(state.show(reopening));
        assert_eq!(state.sample(reopening, true), (0.25, true));
        assert!(!state.show(reopening + quarter));
        assert_eq!(state.sample(reopening + quarter, true), (0.5, true));
        assert_eq!(state.sample(reopening + quarter * 3, true), (1., false));
    }
}

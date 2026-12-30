//! Adapted from Reasonix frontend/tips.rs. A window owns one delay and one
//! overlay. The painted row owns the lifetime of the lazy hint, never its data.
use super::*;
use std::hash::Hash;

/// GPUI's `DEFAULT_TOOLTIP_SHOW_DELAY`, the delay of every other tooltip.
const SHOW_DELAY: Duration = Duration::from_millis(500);
pub(in crate::desktop) fn id(parts: impl Hash) -> u64 {
    argus_gpui_kit::table_tips::id(parts)
}

#[derive(Clone, Default)]
pub(super) struct Tips(Rc<RefCell<State>>);

use gpui_kit::gpui::{AnyTooltip, DispatchPhase};
use std::cell::RefCell;
thread_local! {static HOSTS:RefCell<std::collections::HashMap<WindowId,std::rc::Weak<RefCell<State>>>>=RefCell::new(Default::default());}
#[derive(Default)]
struct State {
    layer: Option<EntityId>,
    hovered: Option<u64>,
    pending: Option<Task<()>>,
    point: Option<Point<Pixels>>,
    shown: Option<Shown>,
    live: std::rc::Weak<()>,
}
fn blocked(w: &Window, cx: &App) -> bool {
    !w.is_window_active() || menus::active(w, cx) || select::active(w, cx)
}
pub(super) fn layer(w: &mut Window, cx: &mut App) -> Entity<TipLayer> {
    let id = w.window_handle().window_id();
    w.use_keyed_state("table-tip-layer", cx, move |_, cx| {
        let tips = Tips::default();
        HOSTS.with_borrow_mut(|hosts| {
            hosts.retain(|_, h| h.strong_count() > 0);
            hosts.insert(id, Rc::downgrade(&tips.0));
        });
        TipLayer::new(tips, cx)
    })
}
pub(in crate::desktop) fn keep_alive(w: &Window, key: u64, token: std::rc::Weak<()>) {
    if let Some(state) = HOSTS.with_borrow(|h| h.get(&w.window_handle().window_id())?.upgrade()) {
        let mut s = state.borrow_mut();
        if s.hovered == Some(key) {
            s.live = token;
        }
    }
}

pub(in crate::desktop) fn hover_row(
    w: &mut Window,
    cx: &mut App,
    key: u64,
    pos: Point<Pixels>,
    live: &Rc<()>,
    build: impl Fn(&App) -> Option<String> + 'static,
) {
    if blocked(w, cx) {
        return;
    }
    let Some(state) = HOSTS.with_borrow(|h| h.get(&w.window_handle().window_id())?.upgrade())
    else {
        return;
    };
    let mut s = state.borrow_mut();
    if s.hovered == Some(key) && s.live.ptr_eq(&Rc::downgrade(live)) {
        return;
    }
    s.hovered = Some(key);
    s.point = Some(pos);
    s.live = Rc::downgrade(live);
    let weak = Rc::downgrade(&state);
    s.pending = Some(w.spawn(cx, async move |cx| {
        cx.background_executor().timer(SHOW_DELAY).await;
        let Some(state) = weak.upgrade() else { return };
        let _ = cx.update(|w, cx| {
            if blocked(w, cx) || w.last_input_was_keyboard() {
                return;
            }
            let mut s = state.borrow_mut();
            if s.hovered != Some(key) || s.live.strong_count() == 0 {
                return;
            }
            let Some(text) = build(cx) else { return };
            let view = widgets::tooltip(text, w, cx);
            s.shown = Some(Shown {
                id: key,
                view,
                at: w.mouse_position(),
            });
            if let Some(layer) = s.layer {
                cx.notify(layer)
            }
        });
    }));
}

pub(in crate::desktop) fn target(
    row: Div,
    key: u64,
    build: impl Fn(&App) -> Option<String> + 'static,
) -> Div {
    let live = Rc::new(());
    let builder = Rc::new(build);
    // As in Reasonix Tips::target, report the part during prepaint. A virtual
    // row can be rebuilt while the pointer is stationary. Keep the dwell
    // timer only when the same logical part is still under the pointer.
    let token = Rc::downgrade(&live);
    row.child(
        canvas(
            move |bounds, w, _| {
                if !bounds.contains(&w.mouse_position()) {
                    return;
                }
                if let Some(state) =
                    HOSTS.with_borrow(|h| h.get(&w.window_handle().window_id())?.upgrade())
                {
                    let mut s = state.borrow_mut();
                    if s.hovered == Some(key) {
                        s.live = token;
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0(),
    )
    .on_mouse_move(move |e, w, cx| {
        if e.pressed_button.is_some() || blocked(w, cx) {
            return;
        }
        let Some(state) = HOSTS.with_borrow(|h| h.get(&w.window_handle().window_id())?.upgrade())
        else {
            return;
        };
        let mut s = state.borrow_mut();
        if s.hovered == Some(key) && s.live.ptr_eq(&Rc::downgrade(&live)) {
            return;
        }
        s.hovered = Some(key);
        s.point = Some(e.position);
        s.live = Rc::downgrade(&live);
        let weak = Rc::downgrade(&state);
        let build = builder.clone();
        s.pending = Some(w.spawn(cx, async move |cx| {
            cx.background_executor().timer(SHOW_DELAY).await;
            let Some(state) = weak.upgrade() else { return };
            let _ = cx.update(|w, cx| {
                if blocked(w, cx) || w.last_input_was_keyboard() {
                    return;
                }
                let mut s = state.borrow_mut();
                if s.hovered != Some(key) || s.live.strong_count() == 0 {
                    return;
                }
                let Some(text) = build(cx) else { return };
                let view = widgets::tooltip(text, w, cx);
                s.shown = Some(Shown {
                    id: key,
                    view,
                    at: w.mouse_position(),
                });
                if let Some(layer) = s.layer {
                    cx.notify(layer)
                }
            });
        }));
    })
}
struct Shown {
    id: u64,
    view: AnyView,
    at: Point<Pixels>,
}
impl Tips {
    fn dismiss(&self, _: &mut Window, cx: &mut App) {
        let mut s = self.0.borrow_mut();
        s.pending = None;
        s.point = None;
        s.hovered = None;
        if s.shown.take().is_some()
            && let Some(layer) = s.layer
        {
            cx.notify(layer)
        }
    }
    /// Puts the hint in the window for the frame being drawn.
    fn request(&self, window: &mut Window) {
        let state = self.0.borrow();
        let Some(shown) = &state.shown else {
            return;
        };
        let id = shown.id;
        let weak = Rc::downgrade(&self.0);
        window.set_tooltip(AnyTooltip {
            view: shown.view.clone(),
            mouse_position: shown.at,
            // Checked on each frame drawn (also when this layer is replayed),
            // after the tables reported their parts.
            check_visible_and_update: Rc::new(move |_, window, cx| {
                let Some(state) = weak.upgrade() else {
                    return false;
                };
                let mut state = state.borrow_mut();
                let visible = state.shown.as_ref().is_some_and(|shown| shown.id == id)
                    && !blocked(window, cx)
                    && !window.last_input_was_keyboard()
                    && state.hovered == Some(id)
                    && state.live.strong_count() > 0;
                if !visible && state.shown.as_ref().is_some_and(|shown| shown.id == id) {
                    // Hidden by a key or a part that moved away: the next
                    // pointer move starts over, as with `.tooltip()`.
                    state.shown = None;
                    state.hovered = None;
                    state.pending = None;
                }
                visible
            }),
        });
    }
}

/// Draws the shown hint. A view of its own at the root, so that showing or
/// hiding a hint redraws only it: the desktop above replays its regions.
pub(super) struct TipLayer {
    tips: Tips,
}

impl TipLayer {
    pub(super) fn new(tips: Tips, cx: &mut Context<Self>) -> Self {
        tips.0.borrow_mut().layer = Some(cx.entity_id());
        Self { tips }
    }
}

impl Render for TipLayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let request = self.tips.clone();
        let tips = self.tips.clone();
        canvas(
            move |_, window, _| request.request(window),
            move |_, _, window, _| {
                // Painted before the page, so these run before a list's own
                // wheel handling stops the event.
                let moved = tips.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && (e.pressed_button.is_some()
                            || moved.0.borrow().point.is_some_and(|p| {
                                (p.x - e.position.x).abs() > px(5.)
                                    || (p.y - e.position.y).abs() > px(5.)
                            }))
                    {
                        moved.dismiss(window, cx);
                    }
                });
                let pressed = tips.clone();
                window.on_mouse_event(move |_: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        pressed.dismiss(window, cx);
                    }
                });
                window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        tips.dismiss(window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

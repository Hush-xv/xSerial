//! Capture a long press on the original target, before inner controls claim it.
use gpui_kit::*;
use std::{cell::RefCell, rc::Rc};

/// The host supplies hit testing, validity checks and the deferred action.
pub fn long_press<V: 'static, T: Clone + 'static>(
    owner: WeakEntity<V>,
    target: Rc<RefCell<Option<T>>>,
    pick: impl Fn(&V, &TouchDragEvent, &mut Window, &App) -> Option<T> + 'static,
    valid: impl Fn(&V, &T) -> bool + 'static,
    open: fn(&mut V, T, &mut Window, &mut Context<V>),
) -> AnyElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event({
                let owner = owner.clone();
                let hitbox = hitbox.clone();
                let target = target.clone();
                move |event: &TouchDragEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || event.phase != TouchPhase::Started {
                        return;
                    }
                    *target.borrow_mut() = None;
                    if !hitbox.is_hovered(window) {
                        return;
                    }
                    let Some(app) = owner.upgrade() else { return };
                    let app = app.read(cx);
                    *target.borrow_mut() = pick(app, event, window, cx);
                }
            });
            window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture
                    || event.phase != TouchPhase::Started
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                let Some(app) = owner.upgrade() else { return };
                let app = app.read(cx);
                let Some(target) = target.borrow().clone().filter(|target| valid(app, target))
                else {
                    return;
                };
                window.prevent_default();
                cx.stop_propagation();
                let owner = owner.clone();
                window.defer(cx, move |window, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        open(this, target, window, cx);
                    });
                });
            });
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Hit area of the first click, in logical window coordinates.
pub struct ClickArea {
    pub origin: Point<Pixels>,
    pub distance: Size<Pixels>,
}

impl ClickArea {
    pub fn contains(&self, position: Point<Pixels>) -> bool {
        let delta = position - self.origin;
        delta.x.abs() <= self.distance.width && delta.y.abs() <= self.distance.height
    }

    pub fn second_press(&self, event: &MouseDownEvent) -> bool {
        event.button == MouseButton::Left
            && event.click_count.is_multiple_of(2)
            && !event.modifiers.control
            && !event.modifiers.shift
            && self.contains(event.position)
    }
}

//! Popup hosting for a normal GPUI control. Coordinates are logical screen pixels.
use crate::{ClosePolicy, ConfigFlyout, ConfigFlyoutModel, ConfigHost, Event, visual::Palette};
use gpui_kit::*;

pub fn popup_options(bounds: WindowBounds, visible: bool) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(bounds),
        titlebar: None,
        focus: visible,
        show: visible,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Opaque,
        inactive_frame_interval: None,
        ..Default::default()
    }
}

pub fn anchored(
    trigger: Bounds<Pixels>,
    work: Bounds<Pixels>,
    desired: Size<Pixels>,
) -> Bounds<Pixels> {
    let width = desired.width.min(work.size.width);
    let height = desired.height.min(work.size.height);
    let x = trigger.left().min(work.right() - width).max(work.left());
    let below = trigger.bottom() + px(12.);
    let above = trigger.top() - height - px(12.);
    let y = if below + height <= work.bottom() {
        below
    } else {
        above
    };
    Bounds::new(
        point(x, y.min(work.bottom() - height).max(work.top())),
        size(width, height),
    )
}

type Handler = Box<dyn FnMut(&mut ConfigFlyoutModel, Event, &mut Window, &mut App)>;

pub struct FloatingWindow {
    panel: ConfigFlyout,
    palette: Palette,
    focus: FocusHandle,
    _activation: Subscription,
    closed: bool,
    handle: Handler,
}
impl FloatingWindow {
    pub fn open(
        model: ConfigFlyoutModel,
        palette: Palette,
        bounds: Bounds<Pixels>,
        cx: &mut App,
        handle: impl FnMut(&mut ConfigFlyoutModel, Event, &mut Window, &mut App) + 'static,
    ) -> Task<Result<(AnyWindowHandle, Entity<Self>)>> {
        Self::open_with_visibility(model, palette, bounds, true, cx, handle)
    }
    pub fn open_with_visibility(
        model: ConfigFlyoutModel,
        palette: Palette,
        bounds: Bounds<Pixels>,
        visible: bool,
        cx: &mut App,
        handle: impl FnMut(&mut ConfigFlyoutModel, Event, &mut Window, &mut App) + 'static,
    ) -> Task<Result<(AnyWindowHandle, Entity<Self>)>> {
        gpui_kit::open_window(
            popup_options(WindowBounds::Windowed(bounds), visible),
            cx,
            move |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(window, cx);
                    let activation =
                        cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                            if !window.is_window_active() {
                                this.dismiss(window, cx);
                            }
                        });
                    Self {
                        panel: ConfigFlyout {
                            model,
                            ..Default::default()
                        },
                        palette,
                        focus,
                        _activation: activation,
                        closed: false,
                        handle: Box::new(handle),
                    }
                })
            },
        )
    }
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.panel.order.drop_lift();
        (self.handle)(&mut self.panel.model, Event::Dismissed, window, cx);
        window.remove_window();
    }
}
impl ConfigHost for FloatingWindow {
    fn config(&self) -> &ConfigFlyout {
        &self.panel
    }
    fn config_mut(&mut self) -> &mut ConfigFlyout {
        &mut self.panel
    }
    fn dispatch(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        let close = matches!(event, Event::Action(_, ClosePolicy::Close));
        (self.handle)(&mut self.panel.model, event, window, cx);
        if close {
            self.dismiss(window, cx)
        } else {
            cx.notify();
        }
    }
}
impl Render for FloatingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        div()
            .id("config-flyout")
            .size_full()
            .overflow_hidden()
            .role(Role::Dialog)
            .aria_label(self.panel.model.title.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.dismiss(window, cx);
                }
            }))
            .bg(crate::visual::solid(p.flyout))
            .text_color(p.ink)
            .text_size((p.font)(13.))
            .flex()
            .flex_col()
            .child(self.config_panel(p, window.viewport_size().height.into(), window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, anchored, point, px, size};
    #[test]
    fn popup_stays_inside_a_short_left_hand_display() {
        let work = Bounds::new(point(px(-900.), px(20.)), size(px(900.), px(480.)));
        let trigger = Bounds::new(point(px(-40.), px(420.)), size(px(32.), px(32.)));
        let popup = anchored(trigger, work, size(px(380.), px(560.)));
        assert_eq!(popup.top(), work.top());
        assert_eq!(popup.bottom(), work.bottom());
        assert_eq!(popup.right(), work.right());
        let short = anchored(trigger, work, size(px(380.), px(250.)));
        assert_eq!(short.bottom(), trigger.top() - px(12.));
    }
}

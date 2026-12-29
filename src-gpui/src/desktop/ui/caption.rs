//! Reasonix-Desktop frontend/caption.rs adapted for xSerial.
//!
//! Native Windows caption buttons (46 x 32 px, flush with the top-right corner)
//! using `WindowControlArea` so Snap Layouts and platform hit-testing work
//! natively, paired with an integrated Always-On-Top button and drag selection
//! suppression.
use super::*;
use gpui_kit::component::{ActiveTheme, GlobalState, Icon, IconName, Sizable};
use gpui_kit::gpui::{DispatchPhase, MouseExitEvent};

/// Standard Windows caption button width in logical pixels.
const BUTTON_WIDTH: f32 = 46.;

// Draw a soft glyph shadow in the title only. The real text remains the only
// accessible label and owns all measurement, clipping and hit testing.
pub(super) fn title_text(text: String, p: Palette) -> Div {
    let o = prism::effective(settings::optics());
    let shadow = theme::prism_enabled()
        && o.mode != 0
        && o.title != 0
        && o.material != 2
        && !text.contains(['\n', '\r']);
    div()
        .relative()
        .when(shadow, |d| {
            let copy: SharedString = text.clone().into();
            d.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, cx| {
                        let style = w.text_style();
                        let size = style.font_size.to_pixels(w.rem_size());
                        let mut run = style.to_run(copy.len());
                        run.color = p.bg.opacity(0.12);
                        let line = w.text_system().shape_line(copy.clone(), size, &[run], None);
                        for (dx, dy) in [(0., 1.), (-1., 1.), (1., 1.), (0., 2.), (0., 0.)] {
                            let _ = line.paint(
                                b.origin + point(px(dx), px(dy)),
                                b.size.height,
                                gpui_kit::gpui::TextAlign::Left,
                                None,
                                w,
                                cx,
                            );
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
        .child(text)
}

impl Console {
    /// Custom title row: `content` drags the window; caption buttons align on
    /// the same horizontal center line as the tabs and toolbar controls.
    pub(super) fn title_row(
        &self,
        content: impl IntoElement,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let optics = prism::effective(settings::optics());
        let prism = theme::prism_enabled() && optics.mode != 0;
        let immersive = prism && optics.title == 3 && optics.material != 2;
        let tint = if prism && optics.title!=0 && optics.material!=2 {
            p.chrome.opacity(if optics.title==1 {0.46} else {0.})
        } else {
            p.chrome
        };
        let mut opacity=1.;
        div()
            .id("title-bar")
            .when(prism && optics.title == 1 && optics.material != 2, |bar| {
                bar.relative().child(div().absolute().bottom_0().left_0().w_full().h(px(1.)).bg(p.edge))
            })
            .h_10()
            .w_full()
            .bg(tint)
            .when(immersive, |bar| {
                let view = window.current_view();
                let state = window.use_keyed_state("prism-caption-focus", cx, |w, cx| {
                    let focus = cx.focus_handle();
                    let enter = w.on_focus_in(&focus, cx, move |w, _| w.request_isolated_view_redraw(view));
                    let leave = w.on_focus_out(&focus, cx, move |_, w, _| w.request_isolated_view_redraw(view));
                    (focus, std::rc::Rc::new(std::cell::Cell::new(false)), enter, leave)
                });
                let (focus, inside, _, _) = state.read(cx);
                let inside = inside.clone();
                let focus=focus.clone();
                let hot=inside.get()||focus.contains_focused(window,cx)||menus::active(window,cx);
                let amount=motion::reveal("prism-caption-glow",hot,!optics.moving(),140,140,window,cx);
                opacity=0.84+0.16*amount;
                // Tabs and system buttons occlude the parent's hover hitbox. Observe
                // the whole caption without intercepting native drag or button input.
                bar.track_focus(&focus)
                    .child(canvas(|_, _, _| (), move |bounds, _, w, _| {
                        let hover = inside.clone();
                        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, _| {
                            let over = bounds.contains(&e.position);
                            if phase == DispatchPhase::Capture && hover.replace(over) != over {
                                w.request_isolated_view_redraw(view);
                            }
                        });
                        w.on_mouse_event(move |_: &MouseExitEvent, phase, w, _| {
                            if phase == DispatchPhase::Capture && inside.replace(false) {
                                w.request_isolated_view_redraw(view);
                            }
                        });
                    }).absolute().inset_0())
            })
            .flex_shrink_0()
            .flex()
            .flex_row()
            // Prevent a caption drag from initiating a text selection whose
            // release event gets swallowed by the OS move loop.
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                GlobalState::suppress_text_selection(cx)
            })
            .child(
                div()
                    .h_full()
                    .opacity(opacity)
                    .w_0()
                    .flex_grow(1.)
                    .min_w_0()
                    .pl_3()
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(content),
            )
            .child(
                div()
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    // Keep caption buttons crisp above modal scrims.
                    .child(deferred(self.caption_buttons(p, window, cx))),
            )
    }

    /// Always-on-top, minimize, maximize/restore, and close buttons.
    fn caption_buttons(&self, p: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let ink = theme.foreground;
        let plain = (
            theme.secondary_hover,
            theme.secondary_active,
            theme.secondary_foreground,
        );
        let close = (theme.danger, theme.danger_active, theme.danger_foreground);
        let button = move |id: &'static str, (hover, press, hover_ink): (Hsla, Hsla, Hsla)| {
            div()
                .id(id)
                .relative()
                .flex_shrink_0()
                .w(px(BUTTON_WIDTH))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(ink)
                .hover(move |s| s.bg(hover).text_color(hover_ink))
                .active(move |s| s.bg(press).text_color(hover_ink))
        };
        let native = |id, area, glyph: IconName, colors| {
            button(id, colors)
                .window_control_area(area)
                .child(Icon::new(glyph).small())
        };

        let on_top = self.topmost;
        let key = settings::current().keys[1];
        let base_tip = if on_top { "取消窗口置顶" } else { "窗口置顶" };
        let tip: SharedString = if key != 0 {
            format!("{base_tip} · {}", settings::key_name(key)).into()
        } else {
            base_tip.into()
        };
        let keep = button("always-on-top", plain)
            .occlude()
            .role(Role::Button)
            .aria_label("窗口置顶")
            .aria_toggled(if on_top {
                Toggled::True
            } else {
                Toggled::False
            })
            .tooltip(move |window, cx| widgets::tooltip(tip.clone(), window, cx))
            .child(icon_motion::moving_icon(
                "caption-on-top",
                if on_top { "PinFilledIcon" } else { "PinIcon" },
                Icon::new(if on_top { I::PinOff } else { I::Pin }).size(px(14.)),
                if on_top { p.accent } else { ink },
                cx,
            ))
            .child(icon_motion::probe("caption-on-top"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|s, _, w, cx| s.toggle_top(w, cx)));

        div()
            .flex()
            .h_full()
            .child(keep)
            .child(native(
                "minimize",
                WindowControlArea::Min,
                IconName::WindowMinimize,
                plain,
            ))
            .child(if window.is_maximized() {
                native(
                    "restore",
                    WindowControlArea::Max,
                    IconName::WindowRestore,
                    plain,
                )
            } else {
                native(
                    "maximize",
                    WindowControlArea::Max,
                    IconName::WindowMaximize,
                    plain,
                )
            })
            .child(native(
                "close",
                WindowControlArea::Close,
                IconName::WindowClose,
                close,
            ))
    }
}

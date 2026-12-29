//! Shared surfaces adapted from frontend/dialogs/frame.rs and scrim.rs.
use super::*;
pub(super) fn scrim() -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
}
pub(super) fn card(p: Palette, width: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .w(px(width))
        .p_5()
        .gap_3()
        .bg(widgets::flyout_fill(p))
            .child(super::prism::frost(Some(10.)))
        .border_1()
        .border_color(p.edge)
        .rounded(super::prism::popup_radius(10.))
        .shadow(widgets::flyout_shadow(p.bg.l < 0.5))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

// One backdrop even when Exit temporarily covers another modal. Keep the
// backdrop visual on dismissal; never leave an invisible mouse trap.
pub(super) fn backdrop(show: bool, p: Palette, w: &mut Window, cx: &mut App) -> Option<Div> {
    let opacity = motion::reveal("dialog-scrim", show, false, 167, 140, w, cx);
    (opacity > 0.).then(|| div().absolute().inset_0().bg(p.ink.opacity(0.16 * opacity)))
}
// Reasonix dialogs/frame.rs: present bottom to top, with one scrim per window.
// Keep each layer's identity during leave; do not restore a lower editor until
// the modal above has released input. Domain owners keep their draft and focus.
pub(super) struct Host {
    stack: Vec<AnyElement>,
    visible: bool,
}
impl Host {
    pub(super) fn new() -> Self {
        Self {
            stack: vec![],
            visible: false,
        }
    }
    pub(super) fn present<C: 'static, T: Clone + 'static>(
        &mut self,
        key: &'static str,
        state: Option<&T>,
        w: &mut Window,
        cx: &mut Context<C>,
        draw: impl FnOnce(&T, &Context<C>) -> Div,
    ) {
        self.visible |= state.is_some();
        if let Some(layer) = presence::layer(key, state, w, cx, draw) {
            self.stack.push(layer);
        }
    }
    pub(super) fn finish(self, root: Div, p: Palette, w: &mut Window, cx: &mut App) -> Div {
        root.relative()
            .children(backdrop(self.visible, p, w, cx))
            .children(self.stack)
    }
}
impl Console {
    pub(super) fn overlays(
        &self,
        root: Div,
        p: Palette,
        toast_bottom: f32,
        toast_right: f32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let top = self.exit_dialog || self.exiting;
        let visible = top
            || self.browser.is_some()
            || self.columns_dialog.is_some()
            || self.project_modal.is_some();
        let vp = w.viewport_size();
        let width = f32::from(vp.width);
        let h = f32::from(vp.height);
        let mut host = Host::new();
        host.present("devices-pose", self.browser.as_ref(), w, cx, |b, cx| {
            self.device_browser(b, p, width, h, cx)
        });
        let browser_search = self
            .browser
            .as_ref()
            .filter(|_| !top && self.columns_dialog.is_none() && self.project_modal.is_none())
            .and_then(|b| b.search_composer(w, cx));
        host.present(
            "columns-pose",
            self.columns_dialog.as_ref(),
            w,
            cx,
            |d, cx| self.columns_popup(d, p, cx),
        );
        host.present(
            "trice-projects-pose",
            self.project_modal.as_ref(),
            w,
            cx,
            |m, cx| self.project_modal_overlay(m, p, cx),
        );
        host.present("exit-pose", top.then_some(&()), w, cx, |_, cx| {
            self.exit_overlay(p, cx)
        });
        let root = root
            .when(!visible, |d| {
                d.children(
                    self.offline
                        .toasts
                        .layer(p, toast_bottom, toast_right, w, cx),
                )
            })
            .children(browser_search);
        host.finish(root, p, w, cx)
    }
}

// Adapted from frontend/dialogs/toasts.rs. Only transient successes enter
// this queue. Failures and recording/transport alerts remain persistent.
#[derive(Default)]
pub(super) struct Toasts {
    next: usize,
    entries: Vec<Toast>,
}
struct Toast {
    id: usize,
    text: String,
    repeats: usize,
    expires: Option<Instant>,
    born: Instant,
    leaving: Option<Instant>,
}
impl Toasts {
    pub(super) fn push(&mut self, text: String) {
        let expires = Some(Instant::now() + Duration::from_secs(4));
        if let Some(item) = self
            .entries
            .iter_mut()
            .find(|v| v.text == text && v.leaving.is_none())
        {
            item.repeats += 1;
            if item.expires.is_some() {
                item.expires = expires
            }
            return;
        }
        self.next = self.next.wrapping_add(1);
        if self.entries.len() == 3 {
            self.entries.remove(0);
        }
        self.entries.push(Toast {
            id: self.next,
            text,
            repeats: 1,
            born: Instant::now(),
            leaving: None,
            expires,
        });
    }
    pub(super) fn expire(&mut self, now: Instant) -> bool {
        let before = self.entries.len();
        let mut changed = false;
        for item in &mut self.entries {
            if item.leaving.is_none() && item.expires.is_some_and(|at| at <= now) {
                item.leaving = Some(now);
                changed = true;
            }
        }
        self.entries.retain(|v| {
            v.leaving
                .is_none_or(|at| now.saturating_duration_since(at) < Duration::from_millis(83))
        });
        changed || self.entries.len() != before
    }
    fn layer(
        &self,
        p: Palette,
        bottom: f32,
        right: f32,
        w: &mut Window,
        cx: &Context<Console>,
    ) -> Option<Div> {
        if self.entries.is_empty() {
            return None;
        }
        let mut stack = div()
            .absolute()
            .bottom(px(bottom))
            .right(px(right))
            .w(px(390.))
            .flex()
            .flex_col()
            .gap_2();
        for item in &self.entries {
            let Some(alpha) = widgets::rolled(item.born, item.leaving, cx) else {
                continue;
            };
            if alpha < 1. {
                w.request_animation_frame();
            }
            let id = item.id;
            let text = item.text.clone();
            stack = stack.child(
                row()
                    .id(("toast", id))
                    .opacity(alpha)
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .occlude()
                    .px_3()
                    .py_2()
                    .gap_2()
        .rounded(super::prism::popup_radius(8.))
                    .border_1()
                    .border_color(p.edge)
                    .bg(widgets::flyout_fill(p))
            .child(super::prism::frost(Some(8.)))
                    .shadow(widgets::flyout_shadow(p.bg.l < 0.5))
                    .child(icon(I::CircleCheck).text_color(p.good))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .child(text.clone()),
                    )
                    .when(item.repeats > 1, |d| d.child(format!("×{}", item.repeats)))
                    .on_hover(cx.listener(move |s, hover: &bool, _, _| {
                        if let Some(t) = s.offline.toasts.entries.iter_mut().find(|t| t.id == id) {
                            t.expires = (!*hover).then(|| Instant::now() + Duration::from_secs(4))
                        }
                    }))
                    .child(
                        Button::new(("toast-copy", id))
                            .small()
                            .ghost()
                            .icon(icon(I::Copy))
                            .tooltip("复制详情")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                            }),
                    )
                    .child(
                        Button::new(("toast-close", id))
                            .small()
                            .ghost()
                            .icon(icon(I::X))
                            .tooltip("关闭提示")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(t) =
                                    s.offline.toasts.entries.iter_mut().find(|t| t.id == id)
                                {
                                    t.leaving = Some(Instant::now());
                                }
                                cx.notify()
                            })),
                    ),
            );
        }
        Some(stack)
    }
}

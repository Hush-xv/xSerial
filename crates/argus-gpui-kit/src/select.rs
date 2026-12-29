//! Single-choice popup shared by hosts with their own focus registry.
use crate::{
    controls::{Controls, OpenSelect, selection_mark},
    foundation,
    placement::PlacedAt,
    visual::solid,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{rc::Rc, time::Instant};
pub type Pick<H> = Rc<dyn Fn(&mut H, usize, &mut Window, &mut Context<H>)>;
pub type Popup<H> = OpenSelect<Pick<H>>;
pub type Leaving<H> = Option<(Popup<H>, Instant)>;
use crate::anchors::{AnchorRegistry, probe_with_border};
use crate::controls::{ButtonExt as _, SelectFace};
pub type Opening<H> = Rc<dyn Fn(&mut H, &mut Window, &mut Context<H>)>;
pub struct Trigger<H> {
    pub id: SharedString,
    pub name: SharedString,
    pub options: Vec<String>,
    pub selected: Option<usize>,
    pub disabled: bool,
    pub compact: bool,
    pub superseded: bool,
    pub opening: Option<Opening<H>>,
    pub pick: Pick<H>,
    pub focus: FocusHandle,
    pub anchors: AnchorRegistry,
    pub line_height: DefiniteLength,
}
pub trait SelectHost: Sized + 'static {
    fn render_trigger(
        &self,
        trigger: Trigger<Self>,
        style: Controls,
        chevron: impl IntoElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Trigger {
            id,
            name,
            options,
            selected,
            disabled,
            compact,
            superseded,
            opening,
            pick,
            focus,
            anchors,
            line_height,
        } = trigger;
        let open = self.current().as_ref().is_some_and(|s| s.id == id);
        let anchor_id = id.clone();
        let toggle: Opening<Self> = {
            let id = id.clone();
            let options = options.clone();
            let anchors = anchors.clone();
            Rc::new(move |this, window, cx| {
                if this.current().as_ref().is_some_and(|s| s.id == id) {
                    this.dismiss_select();
                } else {
                    let anchor = anchors.borrow().get(&id).copied().unwrap_or_default();
                    this.show_options(
                        id.clone(),
                        options.clone(),
                        selected,
                        None,
                        pick.clone(),
                        anchor,
                    );
                    if let Some(opening) = &opening {
                        opening(this, window, cx);
                    }
                }
                window.refresh();
                cx.notify();
            })
        };
        let is_open = {
            let id = id.clone();
            move |this: &Self| this.current().as_ref().is_some_and(|s| s.id == id)
        };
        let step = |this: &mut Self, delta: isize, window: &mut Window, cx: &mut Context<Self>| {
            if let Some(open) = this.current_mut() {
                let last = open.options.len().saturating_sub(1) as isize;
                open.activate((open.active as isize + delta).clamp(0, last) as usize);
                window.refresh();
                cx.notify();
            }
        };
        style
            .select_face(SelectFace {
                id: id.clone(),
                name,
                focus: &focus,
                options: &options,
                selected,
                open,
                compact,
                superseded,
                line_height,
            })
            .child(chevron)
            // The button's border box, which the list lines up with: an absolute
            // child fills the padding box (`on_prepaint` would measure from where
            // its probe sits after the padding), plus the 1 px border.
            .child(probe_with_border(anchor_id, anchors, px(1.)))
            .inert_dimmed(disabled)
            .on_click({
                let toggle = toggle.clone();
                cx.listener(move |this, _, window, cx| toggle(this, window, cx))
            })
            .on_action({
                let toggle = toggle.clone();
                let is_open = is_open.clone();
                cx.listener(
                    move |this, _: &gpui_kit::base::actions::SelectUp, window, cx| {
                        if is_open(this) {
                            step(this, -1, window, cx);
                        } else {
                            toggle(this, window, cx);
                        }
                    },
                )
            })
            .on_action({
                let toggle = toggle.clone();
                let is_open = is_open.clone();
                cx.listener(
                    move |this, _: &gpui_kit::base::actions::SelectDown, window, cx| {
                        if is_open(this) {
                            step(this, 1, window, cx);
                        } else {
                            toggle(this, window, cx);
                        }
                    },
                )
            })
            .on_action({
                let toggle = toggle.clone();
                let is_open = is_open.clone();
                cx.listener(
                    move |this, _: &gpui_kit::base::actions::Confirm, window, cx| {
                        if is_open(this) {
                            this.choose(None, window, cx);
                        } else {
                            toggle(this, window, cx);
                        }
                    },
                )
            })
            .on_action({
                let is_open = is_open.clone();
                cx.listener(
                    move |this, _: &gpui_kit::base::actions::Cancel, window, cx| {
                        if is_open(this) {
                            // Only the list closes, not a dialog around it.
                            this.dismiss_select();
                            window.refresh();
                            cx.notify();
                        } else {
                            cx.propagate();
                        }
                    },
                )
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !is_open(this) {
                    return;
                }
                let Some(open) = this.current_mut() else {
                    return;
                };
                match event.keystroke.key.as_str() {
                    "home" => open.activate(0),
                    "end" => open.activate(open.options.len().saturating_sub(1)),
                    "tab" => this.dismiss_select(),
                    _ => return,
                }
                window.refresh();
                cx.notify();
                cx.stop_propagation();
            }))
            .into_any_element()
    }
    fn current(&self) -> &Option<Popup<Self>>;
    fn leaving(&self) -> &Leaving<Self>;
    fn current_mut(&mut self) -> &mut Option<Popup<Self>>;
    fn leaving_mut(&mut self) -> &mut Leaving<Self>;
    fn trigger_focus(&self, id: &SharedString) -> Option<FocusHandle>;
    fn list_scrollbar(&self, scroll: &ScrollHandle) -> AnyElement;
    fn gutter(&self) -> f32;
    fn show_options(
        &mut self,
        id: SharedString,
        options: Vec<String>,
        selected: Option<usize>,
        again: Option<usize>,
        pick: Pick<Self>,
        anchor: Bounds<Pixels>,
    ) {
        let mut open = OpenSelect {
            id,
            options,
            selected,
            active: 0,
            anchor,
            pick,
            opened: Instant::now(),
            scroll: ScrollHandle::new(),
            again,
            listing: false,
        };
        open.activate(selected.unwrap_or(0));
        *self.current_mut() = Some(open);
    }
    fn handle_select_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = self.current_mut() else {
            return false;
        };
        let last = open.options.len().saturating_sub(1);
        match key {
            "up" => open.activate(open.active.saturating_sub(1)),
            "down" => open.activate((open.active + 1).min(last)),
            "home" => open.activate(0),
            "end" => open.activate(last),
            "enter" | "space" => {
                self.choose(None, window, cx);
                return true;
            }
            "escape" | "tab" => self.dismiss_select(),
            _ => return false,
        }
        window.refresh();
        cx.notify();
        true
    }

    /// Closes the open drop-down; its list fades out.
    fn dismiss_select(&mut self) {
        if let Some(open) = self.current_mut().take() {
            *self.leaving_mut() = Some((open, Instant::now()));
        }
    }
    fn choose(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.current().clone() else {
            return;
        };
        // An option listed before the list opened may name what is gone
        // since: the list stays open until those listed again take its place.
        if open.listing {
            return;
        }
        self.dismiss_select();
        let index = index.unwrap_or(open.active);
        let focus = self.trigger_focus(&open.id);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if (Some(index) != open.selected || Some(index) == open.again) && index < open.options.len()
        {
            (open.pick)(self, index, window, cx);
        }
        window.refresh();
        cx.notify();
    }
    fn render_select(
        &self,
        style: Controls,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        const ITEM: f32 = 32.;
        const GAP: f32 = 4.;
        const MARGIN: f32 = 8.;
        let reduce = cx.reduce_motion();
        // The list unrolls from its control over 167 ms, decelerating, and a
        // closed one rolls back up toward it over 83 ms, from as far as it had
        // come, without taking input. Neither fades: see `menus::rolled`.
        let unrolled = |open: &Popup<Self>, at: Instant| {
            if reduce {
                1.
            } else {
                let elapsed = at.saturating_duration_since(open.opened).as_secs_f32();
                foundation::ease_out((elapsed / 0.167).min(1.))
            }
        };
        let leaving = self.leaving().as_ref().and_then(|(open, at)| {
            let left = 1. - at.elapsed().as_secs_f32() / 0.083;
            (!reduce && left > 0.).then(|| (open, left * unrolled(open, *at)))
        });
        let interactive = self.current().is_some();
        let (open, shown) = match (self.current(), leaving) {
            (Some(open), _) => (open, unrolled(open, Instant::now())),
            (None, Some((open, shown))) => (open, shown),
            (None, None) => return None,
        };
        let p = style.colors;
        let viewport = window.viewport_size();
        let anchor = open.anchor;
        let below = f32::from(viewport.height - anchor.bottom()) - GAP - MARGIN;
        let above = f32::from(anchor.top()) - GAP - MARGIN;
        let wanted = open.options.len() as f32 * ITEM + 10.;
        let up = below < wanted && above > below;
        let max_height = (if up { above } else { below }).max(ITEM * 3.);
        let height = wanted.min(max_height);
        let scrolls = wanted > max_height;
        let top = if up {
            anchor.top() - px(GAP + height)
        } else {
            anchor.bottom() + px(GAP)
        };
        let left = anchor
            .left()
            .min(viewport.width - px(MARGIN) - anchor.size.width)
            .max(px(MARGIN));
        if shown < 1. {
            window.request_animation_frame();
        }
        let list = div()
            .id("select-list")
            .track_scroll(&open.scroll)
            .when(interactive, |d| d.occlude())
            .min_w(anchor.size.width)
            .max_h(px(max_height))
            .overflow_y_scroll()
            .p(px(4.))
            // Reserve the scrollbar gutter only when the list overflows; a
            // list that fits needs no extra room on the right.
            .pr(px(4. + if scrolls { self.gutter() } else { 0. }))
            .border_1()
            .border_color(p.stroke_strong)
            .rounded(px(8.))
            // No shadow, as the interface's menus and lists (window.md); opaque,
            // to keep the flyout readable over other content.
            .bg(solid(p.flyout))
            .text_size((style.font)(13.))
            .text_color(p.ink)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .children(open.options.iter().enumerate().map(|(index, option)| {
                let selected = Some(index) == open.selected;
                div()
                    .id(("select-option", index))
                    .relative()
                    .h(px(ITEM))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .whitespace_nowrap()
                    .when(index == open.active, |d| d.bg(p.hover))
                    .active(move |s| s.bg(p.press))
                    // A drop-down's fill follows the pointer and the keys; the
                    // option chosen keeps the mark alone.
                    .when(selected, |d| d.child(selection_mark(p.accent)))
                    .child(option.clone())
                    .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, window, cx| {
                        if let Some(open) = this.current_mut()
                            && open.active != index
                        {
                            open.active = index;
                            window.refresh();
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose(Some(index), window, cx);
                    }))
            }))
            .child(self.list_scrollbar(&open.scroll));
        let list = if shown < 1. {
            // As much of the list as has unrolled, or is left, from the edge
            // at its control (the bottom of a list above it), the list drawn
            // where it stands open.
            let clip = px(height * shown);
            let hidden = if up { px(height) - clip } else { px(0.) };
            div()
                .absolute()
                .left_at(left)
                .top(top + hidden)
                .h(clip)
                .overflow_hidden()
                .child(list.mt(px(-f32::from(hidden))))
                .into_any_element()
        } else {
            list.absolute().left_at(left).top(top).into_any_element()
        };
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("select-scrim")
                        .w(viewport.width)
                        .h(viewport.height)
                        .when(interactive, |d| d.occlude())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.dismiss_select();
                                window.refresh();
                                cx.notify();
                            }),
                        )
                        .on_scroll(cx.listener(|this, _, window, cx| {
                            this.dismiss_select();
                            window.refresh();
                            cx.notify();
                        }))
                        .child(list),
                ),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY + 2)
            .into_any_element(),
        )
    }
}

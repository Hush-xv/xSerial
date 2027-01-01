//! Parameter list adapted from Reasonix-Desktop frontend/widgets.rs OpenSelect.
//! The window owns the flyout so its trigger may redraw while the list is open.
use super::*;
use std::{cell::RefCell, collections::HashMap};

type Pick = Rc<dyn Fn(usize, &mut Window, &mut App)>;
struct OpenSelect {
    active: usize,
    scroll: ScrollHandle,
    focus: FocusHandle,
    prefix: String,
    typed: Instant,
    open: Option<Opened>,
    prev: Option<FocusHandle>,
}
impl OpenSelect {
    fn activate(&mut self, index: usize) {
        self.active = index;
        self.scroll.scroll_to_item(index);
    }

    fn step(&mut self, key: &str, options: &[SharedString]) {
        let last = options.len().saturating_sub(1);
        match key {
            "up" => self.activate(self.active.saturating_sub(1)),
            "down" => self.activate((self.active + 1).min(last)),
            "home" => self.activate(0),
            "end" => self.activate(last),
            _ if key.chars().count() == 1 => {
                if self.typed.elapsed() > Duration::from_millis(750) {
                    self.prefix.clear()
                }
                self.typed = Instant::now();
                self.prefix
                    .push_str(&argus_gpui_logic::search_fold::fold(key));
                if let Some(i) = options
                    .iter()
                    .position(|v| argus_gpui_logic::search_fold::fold(v).starts_with(&self.prefix))
                {
                    self.activate(i)
                }
            }
            _ => {}
        }
    }
}

#[derive(IntoElement)]
pub(super) struct Picker {
    trigger: Button,
    palette: Option<Palette>,
    options: Vec<String>,
    selected: usize,
    width: f32,
    again: Option<usize>,
    pick: Pick,
}
pub(super) fn picker(
    trigger: Button,
    options: Vec<String>,
    selected: usize,
    width: f32,
    pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Picker {
    Picker {
        trigger: trigger.dropdown_caret(true),
        palette: None,
        options,
        selected,
        again: None,
        width,
        pick: Rc::new(pick),
    }
}
impl Picker {
    // Reasonix OpenSelect.again: action items can reopen even when checked.
    pub(super) fn repeatable(mut self, index: usize) -> Self {
        self.again = Some(index);
        self
    }
    pub(super) fn palette(mut self, palette: Palette) -> Self {
        self.palette = Some(palette);
        self
    }
}
impl RenderOnce for Picker {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self {
            trigger,
            palette,
            options,
            selected,
            width,
            again,
            pick,
        } = self;
        let bounds = Rc::new(std::cell::Cell::new(None::<Bounds<Pixels>>));
        let capture = bounds.clone();
        div()
            .relative()
            .flex_shrink_0()
            .child(
                canvas(move |b, _, _| capture.set(Some(b)), |_, _, _, _| ())
                    .absolute()
                    .inset_0(),
            )
            .child(trigger.on_click(move |_, w, cx| {
                let (Some(anchor), Some(host)) = (bounds.get(), get(w)) else {
                    return;
                };
                if options.is_empty() {
                    return;
                }
                host.update(cx, |s, cx| {
                    let reveal_from = s.open.as_ref()
                        .filter(|o| o.leaving.is_some() && o.anchor == anchor
                            && o.options.iter().map(|s| &**s).eq(options.iter().map(String::as_str)))
                        .and_then(|o| widgets::rolled_from(o.reveal_from, o.opened, o.leaving, cx))
                        .unwrap_or(0.);
                    s.open = Some(Opened {
                        anchor,
                        // Rows and tooltips share the same text throughout the reveal and fade.
                        options: options.iter().cloned().map(SharedString::from).collect(),
                        selected,
                        again,
                        width: options.iter().map(|label| {
                            f32::from(widgets::text_width(label, px(settings::with_current(|a| a.size())), w).ceil() + unit(64.))
                        }).fold(width, f32::max),
                        palette,
                        pick: pick.clone(),
                        opened: Instant::now(),
                        reveal_from,
                        leaving: None,
                    });
                    s.scroll = Default::default();
                    s.prefix.clear();
                    s.activate(if selected < options.len() {
                        selected
                    } else {
                        0
                    });
                    s.prev = w.focused(cx);
                    s.focus.focus(w, cx);
                    cx.notify();
                });
                cx.stop_propagation()
            }))
    }
}
struct Opened {
    anchor: Bounds<Pixels>,
    options: Vec<SharedString>,
    selected: usize,
    again: Option<usize>,
    width: f32,
    palette: Option<Palette>,
    pick: Pick,
    opened: Instant,
    reveal_from: f32,
    leaving: Option<Instant>,
}
thread_local! {static HOSTS:RefCell<HashMap<WindowId,WeakEntity<OpenSelect>>>=RefCell::new(HashMap::new());}
fn get(w: &Window) -> Option<Entity<OpenSelect>> {
    HOSTS.with_borrow(|m| m.get(&w.window_handle().window_id())?.upgrade())
}
pub(in crate::desktop) fn active(w: &Window, cx: &App) -> bool {
    get(w).is_some_and(|h| h.read(cx).focus.is_focused(w))
}
pub(super) fn host(w: &mut Window, cx: &mut App) -> Div {
    let id = w.window_handle().window_id();
    let state = w.use_keyed_state("xserial-select", cx, |w, cx| {
        let focus = cx.focus_handle();
        cx.on_blur(&focus, w, |s: &mut OpenSelect, w, cx| s.close(false, w, cx))
            .detach();
        cx.observe_window_activation(w, |s: &mut OpenSelect, w, cx| {
            if !w.is_window_active() {
                s.close(true, w, cx)
            }
        })
        .detach();
        cx.on_release(move |_: &mut OpenSelect, _| {
            HOSTS.with_borrow_mut(|m| {
                m.remove(&id);
            });
        })
        .detach();
        HOSTS.with_borrow_mut(|m| {
            m.insert(id, cx.weak_entity());
        });
        OpenSelect {
            focus,
            open: None,
            prev: None,
            active: 0,
            scroll: Default::default(),
            prefix: String::new(),
            typed: Instant::now(),
        }
    });
    div().absolute().top_0().left_0().size_0().child(state)
}
impl OpenSelect {
    fn close(&mut self, restore: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_mut().filter(|o| o.leaving.is_none()) else {
            return;
        };
        open.leaving = Some(Instant::now());
        if let Some(prev) = self.prev.take()
            && restore
            && self.focus.is_focused(w)
        {
            prev.focus(w, cx)
        }
        cx.notify()
    }
    fn commit(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self
            .open
            .as_ref()
            .filter(|o| o.leaving.is_none() && i < o.options.len())
        else {
            return;
        };
        let action = (i != o.selected || Some(i) == o.again).then(|| o.pick.clone());
        self.close(true, w, cx);
        if let Some(f) = action {
            f(i, w, cx)
        }
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        w.prevent_default();
        match e.keystroke.key.as_str() {
            "enter" | "space" if !e.is_held => self.commit(self.active, w, cx),
            "tab" | "escape" => self.close(true, w, cx),
            key => {
                if let Some(open) = self.open.take() {
                    self.step(key, &open.options);
                    self.open = Some(open);
                    cx.notify()
                }
            }
        }
    }
}
impl Render for OpenSelect {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(open) = &self.open else {
            return div().size_0().into_any_element();
        };
        let interactive = open.leaving.is_none();
        let Some(shown) = widgets::rolled_from(open.reveal_from, open.opened, open.leaving, cx) else {
            self.open = None;
            return div().size_0().into_any_element();
        };
        let p = open.palette.unwrap_or_else(|| Palette::get(cx));
        let item = f32::from(unit(32.));
        const GAP: f32 = 4.;
        const MARGIN: f32 = 8.;
        let viewport = window.viewport_size();
        let anchor = open.anchor;
        let width = px(open.width)
            .max(anchor.size.width)
            .min((viewport.width - px(2. * MARGIN)).max(px(1.)));
        let below = f32::from(viewport.height - anchor.bottom()) - GAP - MARGIN;
        let above = f32::from(anchor.top()) - GAP - MARGIN;
        let wanted = open.options.len() as f32 * item + 10.;
        let up = below < wanted && above > below;
        let max_height = (if up { above } else { below })
            .max(item)
            .min((f32::from(viewport.height) - 2. * MARGIN).max(item));
        let height = wanted.min(max_height);
        let scrolls = wanted > max_height;
        let top = if up {
            anchor.top() - px(GAP + height)
        } else {
            anchor.bottom() + px(GAP)
        };
        let left = anchor
            .left()
            .min(viewport.width - px(MARGIN) - width)
            .max(px(MARGIN));
        if shown < 1. {
            window.request_animation_frame();
        }
        let mut list = div()
            .id("select-list")
            .track_scroll(&self.scroll)
            .w(width)
            .h(px(height))
            .overflow_y_scroll()
            .p(px(4.))
            .pr(px(if scrolls { 14. } else { 4. }))
            .border_1()
            .border_color(p.edge)
            .rounded(super::prism::popup_radius(8.))
            .bg(widgets::flyout_fill(p))
            .child(super::prism::frost(Some(8.)))
            .text_color(p.ink)
            .when(interactive, |d| {
                d.occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
            });
        for (i, text) in open.options.iter().enumerate() {
            list = list.child(
                row()
                    .id(("option", i))
                    .when(width < px(open.width), |row| {
                        let label = text.clone();
                        row.tooltip(move |w,cx| gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(w,cx))
                    })
                    .h(px(item))
                    .gap_2()
                    .px_2()
                    .rounded_sm()
                    .when(i == self.active, |r| r.bg(p.selected))
                    .child(
                        div()
                            .w(px(14.))
                            .text_color(p.accent)
                            .child(if i == open.selected { "✓" } else { "" }),
                    )
                    .child(div().flex_1().truncate().child(text.clone()))
                    .when(interactive, |r| {
                        r.cursor_pointer()
                            .hover(|r| r.bg(p.hover))
                            .on_click(cx.listener(move |s, _, w, cx| s.commit(i, w, cx)))
                    }),
            );
        }
        let panel = motion::flyout(list, point(left, top), size(width, px(height)), up, shown)
            .when(interactive && scrolls && shown >= 1., |d| {
                d.child(scrollbar::scrollbar(
                    "select-scroll",
                    &self.scroll,
                    p.bg.l < 0.5,
                ))
            });
        let body = div()
            .absolute()
            .top_0()
            .left_0()
            .w(viewport.width)
            .h(viewport.height)
            .when(interactive, |d| {
                d.occlude()
                    .track_focus(&self.focus)
                    .key_context("ParameterSelect")
                    .capture_key_down(cx.listener(Self::key))
                    .on_scroll(cx.listener(|s, _, w, cx| {
                        cx.stop_propagation();
                        s.close(true, w, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            s.close(true, w, cx)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            s.close(true, w, cx)
                        }),
                    )
            })
            .child(panel);
        deferred(body).with_priority(8).into_any_element()
    }
}

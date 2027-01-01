//! Window-local adaptation of Reasonix-Desktop frontend/menus.rs.
//! The host owns focus and lifetime. Items carry xSerial's checked session actions.
use super::*;
use argus_gpui_kit::popup::{INSET, MARGIN};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
const ROW: f32 = 30.;
type Invoke = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
#[derive(Default)]
pub(super) struct MenuItem {
    label: SharedString,
    target: Option<(EntityId, usize)>,
    handler: Option<std::any::TypeId>,
    shortcut: Option<String>,
    danger: bool,
    disabled: bool,
    separator: bool,
    checked: bool,
    stay: bool,
    action: Option<Invoke>,
    children: Vec<MenuItem>,
}
impl MenuItem {
    pub(super) fn new(label: impl ToString) -> Self {
        Self {
            label: label.to_string().into(),
            ..Default::default()
        }
    }
    pub(super) fn target(mut self, id: EntityId, index: usize) -> Self {
        self.target = Some((id,index));
        self
    }
    pub(super) fn shortcut(mut self, v: impl Into<Option<String>>) -> Self {
        self.shortcut = v.into().filter(|s| !s.is_empty());
        self
    }
    pub(super) fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub(super) fn disabled(mut self, v: bool) -> Self {
        self.disabled = v;
        self
    }
    pub(super) fn checked(mut self, v: bool) -> Self {
        self.checked = v;
        self
    }
    pub(super) fn stay(mut self, v: bool) -> Self {
        self.stay = v;
        self
    }
    pub(super) fn on_click<F: Fn(&ClickEvent, &mut Window, &mut App) + 'static>(
        mut self,
        f: F,
    ) -> Self {
        self.handler = Some(std::any::TypeId::of::<F>());
        self.action = Some(Rc::new(f));
        self
    }
}
#[derive(Default)]
pub(super) struct List(Vec<MenuItem>);
impl List {
    pub(super) fn item(mut self, v: MenuItem) -> Self {
        self.0.push(v);
        self
    }
    pub(super) fn separator(self) -> Self {
        self.item(MenuItem {
            separator: true,
            ..Default::default()
        })
    }
    pub(super) fn group(mut self, start: usize, name: &str) -> Self {
        if start < self.0.len() {
            let children = self.0.split_off(start);
            self.0.push(MenuItem {
                children,
                ..MenuItem::new(name)
            })
        }
        self
    }
}
type Builder = dyn Fn(List, &mut Window, &mut Context<Host>) -> List;
#[derive(IntoElement)]
pub(super) struct MenuTrigger {
    trigger: Button,
    anchor: Anchor,
    build: Rc<Builder>,
    fixed_options: bool,
}
impl MenuTrigger {
    // Only for builders whose labels, checks and callbacks are captured by value.
    pub(super) fn fixed_options(mut self) -> Self {
        self.fixed_options = true;
        self
    }
}
impl RenderOnce for MenuTrigger {
    fn render(mut self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = format!("{:?}", self.trigger.interactivity().element_id);
        let is_open = is_trigger_open(&key, w, cx);
        let bounds = Rc::new(std::cell::Cell::new(None::<Bounds<Pixels>>));
        let bounds_prepaint = bounds.clone();
        let anchor = self.anchor;
        let build = self.build;
        let fixed_options = self.fixed_options;
        let key_click = key;
        let button = self.trigger.selected(is_open).on_click(move |e, w, cx| {
            let origin = if let Some(b) = bounds.get() {
                match anchor {
                    Anchor::TopRight => point(b.right(), b.bottom() + px(4.)),
                    _ => point(b.left(), b.bottom() + px(4.)),
                }
            } else {
                e.position()
            };
            open_for(origin, anchor, Some(key_click.clone()), &*build, w, cx);
            if !fixed_options && let Some(h) = get(w) {
                h.update(cx, |s, _| {
                    if !s.items.is_empty() && !s.items.iter().any(|i| i.stay) {
                        s.source = Some(build.clone())
                    }
                });
            }
            cx.stop_propagation()
        });
        div()
            .relative()
            .flex_shrink_0()
            .child(
                canvas(move |b, _, _| bounds_prepaint.set(Some(b)), |_, _, _, _| ())
                    .absolute()
                    .inset_0(),
            )
            .child(button)
    }
}
pub(super) trait DropdownMenu {
    fn dropdown_menu_with_anchor(
        self,
        a: Anchor,
        f: impl Fn(List, &mut Window, &mut Context<Host>) -> List + 'static,
    ) -> MenuTrigger;
}
impl DropdownMenu for Button {
    fn dropdown_menu_with_anchor(
        self,
        a: Anchor,
        f: impl Fn(List, &mut Window, &mut Context<Host>) -> List + 'static,
    ) -> MenuTrigger {
        MenuTrigger {
            trigger: self,
            anchor: a,
            build: Rc::new(f),
            fixed_options: false,
        }
    }
}
pub(super) trait ReasonContext: InteractiveElement + Sized {
    fn reason_context(
        self,
        f: impl Fn(List, &mut Window, &mut Context<Host>) -> List + 'static,
    ) -> Self {
        let f = Rc::new(f);
        let k = f.clone();
        self.on_mouse_down(MouseButton::Right, move |e, w, cx| {
            cx.stop_propagation();
            open_for(e.position, Anchor::TopLeft, None, &*f, w, cx)
        })
        .on_action(
            move |_: &gpui_kit::component::menu::ShowContextMenu, w, cx| {
                cx.stop_propagation();
                let vp = w.viewport_size();
                let pos = w.mouse_position();
                let safe =
                    if pos.x > px(0.) && pos.y > px(0.) && pos.x < vp.width && pos.y < vp.height {
                        pos
                    } else {
                        point(vp.width * 0.35, vp.height * 0.25)
                    };
                open_for(safe, Anchor::TopLeft, None, &*k, w, cx)
            },
        )
    }
}
impl<T: InteractiveElement> ReasonContext for T {}
thread_local! {static HOSTS:RefCell<HashMap<WindowId,WeakEntity<Host>>>=RefCell::new(HashMap::new());}
fn get(w: &Window) -> Option<Entity<Host>> {
    HOSTS.with_borrow(|m| m.get(&w.window_handle().window_id())?.upgrade())
}
pub(in crate::desktop) fn active(w: &Window, cx: &App) -> bool {
    get(w).is_some_and(|h| h.read(cx).focus.is_focused(w))
}
fn is_trigger_open(key: &str, w: &Window, cx: &App) -> bool {
    get(w).is_some_and(|h| {
        let state = h.read(cx);
        !state.items.is_empty() && state.trigger.as_deref() == Some(key)
    })
}
pub(super) fn host(w: &mut Window, cx: &mut App) -> Div {
    let id = w.window_handle().window_id();
    let state = w.use_keyed_state("xserial-popup", cx, |w, cx| {
        let focus = cx.focus_handle();
        cx.on_blur(&focus, w, |s: &mut Host, w, cx| s.close(false, w, cx))
            .detach();
        cx.observe_window_activation(w, |s: &mut Host, w, cx| {
            if !w.is_window_active() {
                s.close(true, w, cx)
            }
        })
        .detach();
        cx.on_release(move |s: &mut Host, cx| {
            s.release(cx);
            HOSTS.with_borrow_mut(|m| {
                m.remove(&id);
            });
        })
        .detach();
        HOSTS.with_borrow_mut(|m| {
            m.insert(id, cx.weak_entity());
        });
        Host {
            focus,
            opened: Instant::now(),
            reveal_from: 0.,
            measured: None,
            sub_opened: Instant::now(),
            leaving: None,
            prev: None,
            source: None,
            trigger: None,
            items: vec![],
            at: Default::default(),
            selected: 0,
            child: None,
            scroll: Default::default(),
            subscroll: Default::default(),
            cleanup: None,
            hover: None,
            typed: String::new(),
            last: Instant::now(),
        }
    });
    div().absolute().top_0().left_0().size_0().child(state)
}
type CleanupFn = Box<dyn FnOnce(&mut App)>;
pub(super) struct Host {
    focus: FocusHandle,
    opened: Instant,
    reveal_from: f32,
    measured: Option<PanelMeasure>,
    sub_opened: Instant,
    leaving: Option<(Instant, Vec<MenuItem>)>,
    prev: Option<FocusHandle>,
    source: Option<Rc<Builder>>,
    trigger: Option<String>,
    items: Vec<MenuItem>,
    at: Point<Pixels>,
    selected: usize,
    child: Option<usize>,
    scroll: ScrollHandle,
    subscroll: ScrollHandle,
    cleanup: Option<CleanupFn>,
    hover: Option<Task<()>>,
    typed: String,
    last: Instant,
}
pub(super) fn cleanup(cx: &mut Context<Host>, f: impl FnOnce(&mut App) + 'static) {
    let host = cx.entity();
    cx.defer(move |cx| {
        host.update(cx, |s, cx| {
            if s.items.is_empty() {
                f(cx)
            } else {
                s.cleanup = Some(Box::new(f));
            }
        })
    })
}
pub(super) fn open_context(
    at: Point<Pixels>,
    f: impl Fn(List, &mut Window, &mut Context<Host>) -> List + 'static,
    w: &mut Window,
    cx: &mut App,
) {
    open_for(at, Anchor::TopLeft, None, &f, w, cx);
}
fn open_for(
    at: Point<Pixels>,
    a: Anchor,
    trigger: Option<String>,
    f: &Builder,
    w: &mut Window,
    cx: &mut App,
) {
    if let Some(h) = get(w) {
        h.update(cx, |s, cx| {
            s.close(true, w, cx);
            let items = tidy(f(List::default(), w, cx).0);
            if items.is_empty() {
                return;
            }
            s.reveal_from = s.leaving.as_ref()
                .filter(|_| trigger.is_some() && s.trigger == trigger)
                .and_then(|(at, _)| widgets::rolled_from(s.reveal_from, s.opened, Some(*at), cx))
                .unwrap_or(0.);
            s.leaving = None;
            s.opened = Instant::now();
            s.selected = enabled(&items)
                .find(|&i| items[i].checked)
                .or_else(|| enabled(&items).next())
                .unwrap_or(0);
            s.scroll = Default::default();
            s.scroll.scroll_to_item(s.selected);
            s.at = at;
            s.measured = None;
            s.trigger = trigger;
            s.items = items;
            if a == Anchor::TopRight {
                s.at.x = (at.x - s.panel_size(w).width).max(px(MARGIN))
            }
            s.prev = w.focused(cx);
            s.focus.focus(w, cx);
            cx.notify()
        })
    }
}
struct PanelMeasure {
    viewport: Size<Pixels>,
    dpi: f32,
    font: Font,
    size: f32,
    bounds: Size<Pixels>,
}

fn measure(items: &[MenuItem], w: &Window) -> Size<Pixels> {
    let label_size = px(settings::with_current(|a| a.size()));
    let char_w = |s: &str, size: Pixels| f32::from(widgets::text_width(s, size, w).ceil());
    let width = items
        .iter()
        .map(|i| {
            let label = char_w(&i.label, label_size);
            let sc = i
                .shortcut
                .as_deref()
                .map_or(0., |s| char_w(s, widgets::font_size(12.)) + 24.);
            label + sc + 64.
        })
        .fold(196., f32::max);
    size(
        px(width.min(440.)).min(w.viewport_size().width - px(16.)),
        px(10. + items.iter().map(height).sum::<f32>()).min(w.viewport_size().height - px(16.)),
    )
}
fn height(i: &MenuItem) -> f32 {
    if i.separator {
        9.
    } else {
        ROW.max(settings::with_current(|a| a.size()) + 10.)
    }
}
impl Host {
    // Rebuild actions and checked state on each render, but shape labels
    // only once per opening. The retiring panel retains the same rows.
    fn panel_size(&mut self, w: &Window) -> Size<Pixels> {
        let viewport = w.viewport_size();
        let dpi = w.scale_factor();
        let (font, size) = settings::with_current(|a| (a.face(false), a.size()));
        if let Some(m) = &self.measured
            && m.viewport == viewport && m.dpi == dpi && m.font == font && m.size == size
        {
            return m.bounds;
        }
        let rows = self.leaving.as_ref().map_or(&self.items, |(_, rows)| rows);
        let bounds = measure(rows, w);
        self.measured = Some(PanelMeasure { viewport, dpi, font, size, bounds });
        bounds
    }

    fn release(&mut self, cx: &mut App) {
        if let Some(f) = self.cleanup.take() {
            f(cx)
        }
    }
    fn close(&mut self, restore: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.items.is_empty() {
            return;
        }
        self.source = None;
        // Detach all handlers immediately. Only inert row labels survive retraction.
        if motion::enabled(cx) {
            for item in &mut self.items {
                item.action = None;
                item.children.clear()
            }
            self.leaving = Some((Instant::now(), std::mem::take(&mut self.items)));
        } else {
            self.trigger = None;
            self.items.clear()
        }
        self.child = None;
        self.hover = None;
        self.typed.clear();
        self.release(cx);
        if let Some(prev) = self.prev.take()
            && restore
            && self.focus.is_focused(w)
        {
            prev.focus(w, cx)
        }
        cx.notify()
    }
    fn expand(&mut self) {
        let items = &self.items[self.selected].children;
        self.child = enabled(items).next();
        self.sub_opened = Instant::now();
        self.subscroll = Default::default();
        self.typed.clear()
    }
    fn choose(&mut self, i: usize, sub: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.hover = None;
        let Some(item) = self.items.get_mut(if sub { self.selected } else { i }) else {
            return;
        };
        let Some(item) = (if sub {
            item.children.get_mut(i)
        } else {
            Some(item)
        }) else {
            return;
        };
        if item.disabled || item.separator {
            return;
        }
        if !item.children.is_empty() {
            self.selected = i;
            self.expand();
            cx.notify();
            return;
        }
        let action = item.action.clone();
        if item.stay {
            item.checked = !item.checked;
            cx.notify()
        } else {
            self.close(true, w, cx)
        }
        if let Some(f) = action {
            f(&ClickEvent::default(), w, cx)
        }
    }
    fn key(&mut self, e: &KeyDownEvent, left: bool, w: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        w.prevent_default();
        self.hover = None;
        let sub = self.child.is_some();
        let i = self.child.unwrap_or(self.selected);
        let items = if sub {
            &self.items[self.selected].children
        } else {
            &self.items
        };
        let valid = enabled(items).collect::<Vec<_>>();
        if valid.is_empty() {
            self.close(true, w, cx);
            return;
        }
        let key = submenu_key(&e.keystroke.key, left);
        let next = match key {
            "escape" | "left" if sub => {
                self.child = None;
                cx.notify();
                return;
            }
            "escape" | "tab" => {
                self.close(true, w, cx);
                return;
            }
            "right" if !sub => {
                self.expand();
                cx.notify();
                return;
            }
            "enter" | "space" if !e.is_held => {
                self.choose(i, sub, w, cx);
                return;
            }
            "home" => valid[0],
            "end" => *valid.last().unwrap(),
            "up" => valid
                .iter()
                .rev()
                .copied()
                .find(|k| *k < i)
                .unwrap_or(*valid.last().unwrap()),
            "down" => valid.iter().copied().find(|k| *k > i).unwrap_or(valid[0]),
            _ if key.chars().count() == 1 => {
                if self.last.elapsed() > Duration::from_millis(750) {
                    self.typed.clear()
                }
                self.last = Instant::now();
                self.typed.push_str(&key.to_lowercase());
                valid
                    .iter()
                    .copied()
                    .find(|k| items[*k].label.to_lowercase().starts_with(&self.typed))
                    .unwrap_or(i)
            }
            _ => return,
        };
        if sub {
            self.child = Some(next);
            self.subscroll.scroll_to_item(next)
        } else {
            self.selected = next;
            self.scroll.scroll_to_item(next)
        }
        cx.notify()
    }

    fn panel(
        &self,
        sub: bool,
        at: Point<Pixels>,
        bounds: Size<Pixels>,
        shown: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = Palette::get(cx);
        let items = if sub {
            &self.items[self.selected].children
        } else {
            self.leaving.as_ref().map_or(&self.items, |(_, rows)| rows)
        };
        let mut body = div()
            .id(("flyout", sub as usize))
            .absolute()
            .left_0()
            .top_0()
            .w(bounds.width)
            .h(bounds.height)
            .rounded(super::prism::popup_radius(8.))
            .shadow(widgets::flyout_shadow(p.bg.l < 0.5))
            .bg(widgets::flyout_fill(p))
            .child(super::prism::frost(Some(8.)))
            .border_1()
            .border_color(p.edge)
            .p(px(4.))
            .overflow_y_scroll()
            .track_scroll(if sub { &self.subscroll } else { &self.scroll })
            .when(self.leaving.is_none(), |d| {
                d.occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            });
        for (i, item) in items.iter().enumerate() {
            if item.separator {
                body = body.child(div().h(px(9.)).pt(px(4.)).child(div().h(px(1.)).bg(p.edge)));
                continue;
            }
            let selected = if sub {
                self.child == Some(i)
            } else {
                self.selected == i
            };
            let line = row()
                .id(("entry", i))
                .role(Role::MenuItem)
                .aria_label(item.label.clone())
                .w_full()
                .h(px(height(item)))
                .px_2()
                .gap_1()
                .rounded_sm()
                .text_color(if item.disabled { p.sub } else if item.danger { p.bad } else { p.ink })
                .when(item.disabled, |r| r.opacity(0.62))
                .when(selected && !item.disabled, |r| r.bg(p.selected))
                .child(div().w(px(17.)).child(if item.checked { "✓" } else { "" }))
                .child(div().flex_1().truncate().child(item.label.clone()))
                .when_some(item.shortcut.as_ref(), |r, sc| {
                    r.child(
                        div()
                            .ml_4()
                            .flex_shrink_0()
                            .text_size(widgets::font_size(12.))
                            .text_color(p.sub)
                            .child(sc.clone()),
                    )
                })
                .when(!item.children.is_empty(), |r| r.child("›"))
                .when(self.leaving.is_none() && !item.disabled, |r| {
                    r.hover(|r| r.bg(p.hover))
                        .on_mouse_move(cx.listener(move |s, _: &MouseMoveEvent, _, cx| {
                            if sub {
                                s.hover = None;
                                if s.child != Some(i) {
                                    s.child = Some(i);
                                    cx.notify()
                                }
                                return;
                            }
                            if s.selected == i
                                && (s.child.is_some()
                                    || s.items[i].children.is_empty()
                                    || s.hover.is_some())
                            {
                                return;
                            }
                            s.selected = i;
                            s.child = None;
                            s.hover = None;
                            if !s.items[i].children.is_empty() {
                                s.hover = Some(cx.spawn(async move |weak, cx| {
                                    cx.background_executor()
                                        .timer(Duration::from_millis(250))
                                        .await;
                                    let _ = weak.update(cx, |s, cx| {
                                        if s.selected == i && s.items.get(i).is_some() {
                                            s.expand();
                                            cx.notify()
                                        }
                                    });
                                }))
                            }
                            cx.notify()
                        }))
                        .on_click(cx.listener(move |s, _, w, cx| s.choose(i, sub, w, cx)))
                });
            body = body.child(line);
        }
        let up = at.y < self.at.y - px(1.) && !sub;
        motion::flyout(body, at, bounds, up, shown).into_any_element()
    }
}
impl Render for Host {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.items.is_empty() && self.leaving.is_none() {
            return div().size_0().into_any_element();
        }
        let Some(shown) = widgets::rolled_from(self.reveal_from, self.opened, self.leaving.as_ref().map(|l| l.0), cx)
        else {
            self.leaving = None;
            self.trigger = None;
            return div().size_0().into_any_element();
        };
        if shown < 1. {
            w.request_animation_frame()
        }
        if self.leaving.is_some() {
            let sz = self.panel_size(w);
            let at = menu_origin_in(self.at, sz, w.viewport_size(), false);
            return deferred(self.panel(false, at, sz, shown, cx))
                .with_priority(8)
                .into_any_element();
        }
        if let Some(f) = self.source.clone() {
            let fresh = tidy(f(List::default(), w, cx).0);
            if !same_item_sequence(&self.items, &fresh) {
                // Do not let the action underneath a stationary pointer change.
                self.close(true, w, cx);
                return div().size_0().into_any_element();
            }
            if self.items.iter().zip(&fresh).any(|(a, b)| a.shortcut != b.shortcut) {
                self.measured = None;
            }
            self.items = fresh;
        }
        let vp = w.viewport_size();
        let sz = self.panel_size(w);
        let at = menu_origin_in(self.at, sz, vp, false);
        let children = &self.items[self.selected].children;
        let submenu = (!children.is_empty()).then(|| {
            let sub = measure(children, w);
            let top = self.items[..self.selected].iter().map(height).sum::<f32>()
                + f32::from(self.scroll.offset().y)
                + 5.;
            (submenu_origin_in(at, sz, top, sub, vp, false), sub)
        });
        let left = submenu.is_some_and(|(pos, _)| pos.x < at.x);
        let body = div()
            .absolute()
            .top_0()
            .left_0()
            .w(vp.width)
            .h(vp.height)
            .occlude()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(move |s, e, w, cx| s.key(e, left, w, cx)))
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
            .child(self.panel(false, at, sz, shown, cx))
            .when_some(submenu.filter(|_| self.child.is_some()), |d, (pos, sub)| {
                let opacity = widgets::rolled(self.sub_opened, None, cx).unwrap_or(1.);
                if opacity < 1. { w.request_animation_frame(); }
                d.child(self.panel(true, pos, sub, opacity, cx))
            });
        deferred(body).with_priority(8).into_any_element()
    }
}
/// Items that take the keyboard and clicks.
fn enabled(items: &[MenuItem]) -> impl Iterator<Item = usize> + '_ {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.separator && !item.disabled)
        .map(|(index, _)| index)
}

/// Separators only between items, one at a time.
fn tidy(items: Vec<MenuItem>) -> Vec<MenuItem> {
    let mut out: Vec<MenuItem> = Vec::with_capacity(items.len());
    for mut item in items {
        if item.separator && out.last().is_none_or(|last| last.separator) {
            continue;
        }
        item.children = tidy(std::mem::take(&mut item.children));
        out.push(item);
    }
    if out.last().is_some_and(|last| last.separator) {
        out.pop();
    }
    out
}
fn menu_origin_in(
    at: Point<Pixels>,
    menu: Size<Pixels>,
    viewport: Size<Pixels>,
    right_to_left: bool,
) -> Point<Pixels> {
    let margin = px(MARGIN);
    let fits_right = at.x + menu.width <= viewport.width - margin;
    let fits_left = at.x - menu.width >= margin;
    let x = if !fits_right || (right_to_left && fits_left) {
        (at.x - menu.width).max(margin)
    } else {
        at.x
    };
    let y = if at.y + menu.height > viewport.height - margin {
        (at.y - menu.height).max(margin)
    } else {
        at.y
    };
    point(x.max(px(0.)), y.max(px(0.)))
}

fn submenu_key(key: &str, on_left: bool) -> &str {
    match key {
        "left" if on_left => "right",
        "right" if on_left => "left",
        other => other,
    }
}

/// `submenu_origin` in an interface read right to left or not.
fn submenu_origin_in(
    menu: Point<Pixels>,
    menu_size: Size<Pixels>,
    owner_top: f32,
    sub: Size<Pixels>,
    viewport: Size<Pixels>,
    right_to_left: bool,
) -> Point<Pixels> {
    let margin = px(MARGIN);
    let left = menu.x + px(1. + INSET);
    let right = menu.x + menu_size.width - px(1. + INSET);
    let top = menu.y + px(owner_top);
    let fits_right = right + sub.width <= viewport.width - margin;
    let fits_left = left - sub.width + px(4.) >= margin;
    // When neither side fits, cover as little of the parent as possible.
    let on_left = match (fits_left, fits_right) {
        (false, false) => left > viewport.width - right,
        (true, true) => right_to_left,
        (left_only, _) => left_only,
    };
    let x = if on_left {
        (left - sub.width + px(4.)).max(margin)
    } else {
        right - px(4.)
    };
    let y = (top - px(5.))
        .min(viewport.height - margin - sub.height)
        .max(margin);
    point(x, y)
}

fn same_item_identity(a: &MenuItem, b: &MenuItem) -> bool {
    a.target == b.target && a.handler == b.handler && a.separator == b.separator && a.label == b.label && same_item_sequence(&a.children, &b.children)
}
fn same_item_sequence(old_items: &[MenuItem], new_items: &[MenuItem]) -> bool {
    old_items.len() == new_items.len()
        && old_items
            .iter()
            .zip(new_items)
            .all(|(old, new)| same_item_identity(old, new))
}

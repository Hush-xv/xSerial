//! Popup geometry, keyboard navigation, transient messages and wrapping hints.
use crate::{foundation as theme, scrolling as scrollbar};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::time::{Duration, Instant};
pub const INSET: f32 = 4.;
pub const MARGIN: f32 = 8.;
use std::cell::Cell;
/// Hover time before a submenu opens or another item closes it (Windows uses about 400 ms).
pub const SUBMENU_DELAY: Duration = Duration::from_millis(250);
/// Where the keyboard focus sits in an open menu. The first item takes it
/// when the menu opens, and the focus highlight shows once a key moves it.
#[derive(Clone, Copy, PartialEq)]
pub enum MenuFocus {
    None,
    Top(usize),
    Tab,
    Sub(usize),
}

/// An entry of the menu itself or of its open submenu.
#[derive(Clone, Copy, PartialEq)]
pub enum Entry {
    Top(usize),
    Sub(usize),
}
pub enum MenuCommand {
    CloseSubmenu,
    Close,
    Activate(Entry),
    Move(MenuFocus, usize),
}
impl MenuFocus {
    pub fn in_sub(self, sub: Option<&Submenu>) -> bool {
        matches!(self, Self::Tab | Self::Sub(_)) && sub.is_some()
    }
    /// Resolve navigation using the actual side of the submenu when known.
    pub fn command(
        self,
        key: &str,
        sub: Option<&Submenu>,
        owner: impl FnOnce(Entry) -> bool,
        enabled: impl FnOnce() -> Vec<usize>,
    ) -> Option<MenuCommand> {
        let in_sub = self.in_sub(sub);
        let placed = sub.and_then(|sub| {
            (in_sub || self == MenuFocus::Top(sub.owner))
                .then(|| sub.on_left.get())
                .flatten()
        });
        let key = match placed {
            Some(on_left) => submenu_key(key, on_left),
            None => crate::placement::logical_key(key),
        };
        match key {
            "escape" | "left" if in_sub => Some(MenuCommand::CloseSubmenu),
            "escape" => Some(MenuCommand::Close),
            "right" | "enter" | "space" => {
                let entry = match self {
                    Self::Top(i) => Entry::Top(i),
                    Self::Sub(i) if in_sub => Entry::Sub(i),
                    _ => return None,
                };
                (key != "right" || owner(entry)).then_some(MenuCommand::Activate(entry))
            }
            "up" | "down" => {
                let current = match self {
                    Self::Sub(i) if in_sub => Some(i),
                    Self::Top(i) if !in_sub => Some(i),
                    _ => None,
                };
                let list = enabled();
                let index = list[next_enabled(&list, current, key)?];
                Some(MenuCommand::Move(
                    if in_sub {
                        Self::Sub(index)
                    } else {
                        Self::Top(index)
                    },
                    index,
                ))
            }
            _ => None,
        }
    }
}
pub fn schedule_submenu<H: 'static>(
    window: &mut Window,
    cx: &mut Context<H>,
    timer: fn(&mut H) -> Option<Task<()>>,
    apply: impl FnOnce(&mut H) + 'static,
) -> Task<()> {
    cx.spawn_in(window, async move |this, cx| {
        cx.background_executor().timer(SUBMENU_DELAY).await;
        let _ = this.update_in(cx, |this, window, cx| {
            if let Some(task) = timer(this) {
                task.detach();
            }
            apply(this);
            window.refresh();
            cx.notify();
        });
    })
}
pub type ToastAction<H> = std::rc::Rc<dyn Fn(&mut H, &mut Window, &mut Context<H>)>;
pub trait ToastHost: Sized + 'static {
    fn notices(&self) -> &[Toast<ToastAction<Self>>];
    fn notices_mut(&mut self) -> &mut [Toast<ToastAction<Self>>];
    fn notice_icon(&self, kind: ToastKind) -> AnyElement;
    fn notice_button(&self, id: u64, index: usize, name: String) -> gpui_kit::base::Button;
    fn notice_close(&self, id: u64) -> gpui_kit::base::Button;
    fn notice_layer(
        &self,
        style: crate::controls::Controls,
        corner: Option<(AnyElement, bool)>,
        avoid: Option<Pixels>,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (footer, footer_moving) = corner.unzip();
        if self.notices().is_empty() && footer.is_none() {
            return None;
        }
        let reduce = cx.reduce_motion();
        let viewport = window.viewport_size();
        let width = px(380.).min(viewport.width - px(40.));
        let pane = avoid.filter(|&right| viewport.width - right >= width + px(20.));
        let mut animating = footer_moving.unwrap_or(false);
        let stack =
            div()
                .absolute()
                .right(pane.unwrap_or(px(20.)))
                .bottom(px(40.))
                .w(width)
                .flex()
                .flex_col()
                .gap(px(8.))
                .children(self.notices().iter().map(|toast| {
                    let id = toast.id;
                    let (entered, left, moving) = toast.motion(reduce);
                    animating |= moving;
                    crate::overlays::toast(style, id, entered, left)
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if let Some(toast) = this.notices_mut().iter_mut().find(|t| t.id == id)
                            {
                                toast.hover(*hovered);
                            }
                            cx.notify();
                        }))
                        .child(div().mt(px(2.)).child(self.notice_icon(toast.kind)))
                        .child(
                            crate::overlays::toast_body(
                                style.colors,
                                toast.title.clone(),
                                toast.text.clone(),
                            )
                            .when(!toast.actions.is_empty(), |d| {
                                d.child(
                                    div().flex().flex_wrap().gap(px(6.)).mt(px(8.)).children(
                                        toast.actions.iter().enumerate().map(
                                            |(index, (name, run))| {
                                                let run = run.clone();
                                                self.notice_button(id, index, name.clone())
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if this.notices().iter().any(|t| {
                                                                t.id == id && t.leaving.is_some()
                                                            }) {
                                                                return;
                                                            }
                                                            Toast::dismiss(this.notices_mut(), id);
                                                            run(this, window, cx);
                                                            cx.notify();
                                                        },
                                                    ))
                                            },
                                        ),
                                    ),
                                )
                            }),
                        )
                        .child(self.notice_close(id).on_click(cx.listener(
                            move |this, _, _, cx| {
                                Toast::dismiss(this.notices_mut(), id);
                                cx.notify();
                            },
                        )))
                }))
                .children(footer);
        if animating {
            window.request_animation_frame();
        }
        Some(
            deferred(
                anchored()
                    .position(point(px(0.), px(0.)))
                    .child(div().w(viewport.width).h(viewport.height).child(stack)),
            )
            .with_priority(50)
            .into_any_element(),
        )
    }
}
pub struct Submenu {
    /// The item of the menu that owns it.
    pub owner: usize,
    pub tab: usize,
    pub opened: Instant,
    pub viewport_origin: Cell<Option<Point<Pixels>>>,
    retained_origin: Option<Point<Pixels>>,
    parent_scroll_at_refresh: Cell<Option<Pixels>>,
    /// Whether it was placed left of its owner, once drawn.
    pub on_left: Cell<Option<bool>>,
}

impl Submenu {
    pub fn new(owner: usize) -> Self {
        Self {
            owner,
            tab: 0,
            opened: Instant::now(),
            viewport_origin: Cell::new(None),
            retained_origin: None,
            parent_scroll_at_refresh: Cell::new(None),
            on_left: Cell::new(None),
        }
    }

    pub fn retain_for_owner(&mut self, owner: usize) {
        self.owner = owner;
        self.retained_origin = self.viewport_origin.get();
        self.parent_scroll_at_refresh.set(None);
    }

    pub fn place(
        &self,
        beside_owner: Point<Pixels>,
        parent_scroll: Pixels,
        submenu_size: Size<Pixels>,
        viewport: Size<Pixels>,
    ) -> Point<Pixels> {
        let origin = if let Some(retained) = self.retained_origin {
            let initial_scroll = self.parent_scroll_at_refresh.get().unwrap_or(parent_scroll);
            self.parent_scroll_at_refresh.set(Some(initial_scroll));
            point(retained.x, retained.y + (parent_scroll - initial_scroll))
        } else {
            beside_owner
        };
        let margin = px(MARGIN);
        let origin = point(
            origin
                .x
                .min(viewport.width - submenu_size.width - margin)
                .max(margin),
            origin
                .y
                .min(viewport.height - submenu_size.height - margin)
                .max(margin),
        );
        self.viewport_origin.set(Some(origin));
        origin
    }
}
/// Hide the hint while a competing surface owns pointer feedback.
struct Hint(AnyView, fn(&App) -> bool);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if (self.1)(cx) {
            div().into_any_element()
        } else {
            self.0.clone().into_any_element()
        }
    }
}
pub fn hint(view: AnyView, blocked: fn(&App) -> bool, cx: &mut App) -> AnyView {
    cx.new(|_| Hint(view, blocked)).into()
}
const ENTER_SECONDS: f32 = 0.167;
/// How much shows of a surface that opened at `since` (`flyout-in`).
pub fn entered(since: Instant, reduce: bool) -> f32 {
    if reduce {
        1.
    } else {
        theme::ease_out((since.elapsed().as_secs_f32() / ENTER_SECONDS).min(1.))
    }
}

/// A menu's border box and where each entry starts in it.
pub struct MenuLayout {
    pub size: Size<Pixels>,
    pub tops: Vec<f32>,
    pub needs_scrollbar: bool,
    pub limited_width: bool,
}

impl MenuLayout {
    pub fn opening_size(&self, scale: f32) -> Size<Pixels> {
        let width = if self.limited_width {
            self.size.width
        } else {
            self.size.width * scale
        };
        size(width, self.size.height * scale)
    }
}

pub fn constrain_menu_layout(layout: &mut MenuLayout, viewport: Size<Pixels>, scrollable: bool) {
    let max_height = (viewport.height - px(2. * MARGIN)).max(px(0.));
    if scrollable && layout.size.height > max_height {
        layout.size.height = max_height;
        layout.size.width += px(scrollbar::SIZE);
        layout.needs_scrollbar = true;
    }
    let max_width = (viewport.width - px(2. * MARGIN)).max(px(0.));
    if layout.size.width > max_width {
        layout.size.width = max_width;
        layout.limited_width = true;
    }
}
pub fn menu_needs_scroll(layout: &MenuLayout, viewport: Size<Pixels>) -> bool {
    layout.size.height + px(2. * MARGIN) > viewport.height
}
pub fn menu_origin(at: Point<Pixels>, menu: Size<Pixels>, viewport: Size<Pixels>) -> Point<Pixels> {
    menu_origin_in(
        at,
        menu,
        viewport,
        gpui_kit::gpui::is_right_to_left_interface(),
    )
}

/// `menu_origin` in an interface read right to left or not.
pub fn menu_origin_in(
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

/// A submenu beside its owner, toward the free side, its first item level
/// with the owner. `sub` is its width as placed (`ENTER_SCALE`) and its
/// height once grown, so that a long one moved up from the bottom stays
/// inside the window.
pub fn submenu_origin(
    menu: Point<Pixels>,
    menu_size: Size<Pixels>,
    owner_top: f32,
    sub: Size<Pixels>,
    viewport: Size<Pixels>,
) -> Point<Pixels> {
    submenu_origin_in(
        menu,
        menu_size,
        owner_top,
        sub,
        viewport,
        gpui_kit::gpui::is_right_to_left_interface(),
    )
}

/// `key` inside a submenu placed `on_left` of its owner or not, named the
/// way a submenu on the right reads them: "right" goes in, "left" goes back.
pub fn submenu_key(key: &str, on_left: bool) -> &str {
    match key {
        "left" if on_left => "right",
        "right" if on_left => "left",
        other => other,
    }
}

/// `submenu_origin` in an interface read right to left or not.
pub fn submenu_origin_in(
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
pub fn next_enabled(list: &[usize], current: Option<usize>, key: &str) -> Option<usize> {
    if list.is_empty() {
        return None;
    }
    let len = list.len() as isize;
    let at = current
        .and_then(|current| list.iter().position(|index| *index == current))
        .map_or(-1, |at| at as isize);
    let next = if key == "down" {
        (at + 1).rem_euclid(len)
    } else {
        (at - 1 + len).rem_euclid(len)
    } as usize;
    Some(next)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Error,
    Success,
    Info,
}

/// One notice in the lower-right stack.
pub struct Toast<Handler> {
    pub id: u64,
    pub kind: ToastKind,
    /// A heading over the text, for a notice that says more than a line.
    pub title: Option<String>,
    pub text: String,
    pub actions: Vec<(String, Handler)>,
    pub born: Instant,
    /// When it leaves; `None` while the pointer holds it.
    pub expires: Option<Instant>,
    pub hovered: bool,
    pub leaving: Option<Instant>,
}
impl<H> Toast<H> {
    pub fn push(toasts: &mut Vec<Self>, toast: Self) {
        let now = toast.born;
        let live = toasts.iter().filter(|t| t.leaving.is_none()).count();
        if live >= 4 {
            let mut excess = live - 3;
            for toast in toasts.iter_mut().filter(|t| t.leaving.is_none()) {
                if excess == 0 {
                    break;
                }
                toast.leaving = Some(now);
                excess -= 1;
            }
        }
        toasts.push(toast);
    }
    pub fn dismiss(toasts: &mut [Self], id: u64) {
        if let Some(toast) = toasts
            .iter_mut()
            .find(|t| t.id == id && t.leaving.is_none())
        {
            toast.leaving = Some(Instant::now());
        }
    }
    pub fn tick(toasts: &mut Vec<Self>, now: Instant) -> bool {
        let mut changed = false;
        for toast in toasts.iter_mut() {
            if toast.leaving.is_none() && toast.expires.is_some_and(|at| at <= now) {
                toast.leaving = Some(now);
                changed = true;
            }
        }
        let before = toasts.len();
        toasts.retain(|t| {
            t.leaving
                .is_none_or(|at| now.duration_since(at) < Duration::from_millis(170))
        });
        changed |= before != toasts.len();
        changed
    }
    pub fn motion(&self, reduce: bool) -> (f32, f32, bool) {
        let enter = if reduce {
            1.
        } else {
            (self.born.elapsed().as_secs_f32() / 0.25).min(1.)
        };
        let leave = self.leaving.map(|at| {
            if reduce {
                1.
            } else {
                (at.elapsed().as_secs_f32() / 0.167).min(1.)
            }
        });
        let animating = enter < 1. || leave.is_some_and(|l| l < 1.);
        let entered = theme::ease_out(enter);
        let left = leave.map(theme::ease_in).unwrap_or(0.);
        (entered, left, animating)
    }
    pub fn hover(&mut self, hovered: bool) {
        self.hovered = hovered;
        // Held while the pointer is on it; it lingers 2.5 s after.
        self.expires = if hovered {
            None
        } else {
            Some(Instant::now() + Duration::from_millis(2500))
        };
    }
}
pub fn wrapping_hint(
    text: SharedString,
    max: Pixels,
    window: &Window,
    family: SharedString,
    fallbacks: FontFallbacks,
    size: Pixels,
) -> gpui_kit::component::tooltip::Tooltip {
    let mut tooltip_font = font(family);
    tooltip_font.fallbacks = Some(fallbacks);
    tooltip_font.features = theme::tabular();
    let natural = text
        .split('\n')
        .map(|line| {
            let run = TextRun {
                len: line.len(),
                font: tooltip_font.clone(),
                color: Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(SharedString::from(line.to_owned()), size, &[run], None)
                .width
        })
        .fold(px(0.), Pixels::max);
    gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
        div().when(natural > max, |d| d.w(max)).child(text.clone())
    })
}

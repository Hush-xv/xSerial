//! Section navigation over a measured GPUI scroll container.
use crate::{
    anchors::{AnchorRegistry, anchor_probe},
    controls::Controls,
    foundation as theme,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{cell::Cell, rc::Rc, time::Instant};
pub const NAV_LEFT: f32 = 14.;
pub const NAV_RIGHT: f32 = 12.;
pub const NAV_GAP: f32 = 10.;
pub const DOT: f32 = 6.;
/// A page's sections, the scroll they follow and the one marked in the list.
pub struct SectionRail {
    pub scroll: ScrollHandle,
    /// The section marked in the list (index into the currently visible sections).
    pub current: usize,
    /// Key of the currently marked section, as last rendered.
    current_key: Option<&'static str>,
    /// Whether a non-empty search query was applied on the last render.
    filtering: bool,
    /// Keys of the currently visible sections, for test inspection.
    pub visible_sections: Vec<&'static str>,
    /// Number of visible cards across visible sections, for test inspection.
    pub visible_cards: usize,
    /// Last applied search query, used to reset scroll when the query changes.
    last_query: String,
    /// A section to show once the page is laid out (opening it there).
    target: Option<usize>,
    /// The page's width, as last laid out.
    pub width: Rc<Cell<Pixels>>,
    /// A section was picked in the list or opened: it stays marked until the
    /// page is scrolled by hand.
    picked: bool,
    /// The target was set before the last layout and waits for the next.
    jump_wait: bool,
    /// The smooth scroll to a picked section: from, to and its start.
    glide: Option<(Pixels, Pixels, Instant)>,
    /// The section at the top of the view and its top as last laid out,
    /// from the first section's: kept in place while what is above it
    /// changes height (`hold_anchor`).
    anchor: Option<(usize, Pixels)>,
    /// The sections shown differ from those last laid out (a search began,
    /// changed or ended): their bounds are not yet those of this frame's.
    relaid: bool,
    /// Keys of the cards folded away, for test inspection.
    pub folded: Vec<SharedString>,
}

impl Default for SectionRail {
    fn default() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            current: 0,
            current_key: None,
            filtering: false,
            visible_sections: Vec::new(),
            visible_cards: 0,
            last_query: String::new(),
            target: None,
            width: Rc::new(Cell::new(px(0.))),
            picked: false,
            jump_wait: false,
            glide: None,
            anchor: None,
            relaid: false,
            folded: Vec::new(),
        }
    }
}

/// An entry of the list.
pub struct RailEntry {
    /// The section's key: the entry's id and test anchor `<page>-nav-<key>`.
    pub key: &'static str,
    pub name: String,
    pub icon: &'static str,
    /// An accent dot after the name: none for an entry that never shows one,
    /// or whether it shows (room is kept for it either way).
    pub dot: Option<bool>,
}
impl SectionRail {
    pub fn clear_query(&mut self) {
        if !self.last_query.is_empty() || self.filtering {
            self.last_query.clear();
            self.filtering = false;
            self.reset_scroll();
        }
    }
    pub fn active(&self, all: &[&'static str]) -> Option<&'static str> {
        if self.filtering {
            self.current_key
        } else {
            self.current_key.or_else(|| all.get(self.current).copied())
        }
    }
    pub fn release_pick(&mut self) {
        self.picked = false;
    }
    pub fn update(&mut self, visibility: Visibility, window: &mut Window, cx: &App) {
        let Visibility {
            query,
            filtering,
            visible_sections,
            visible_cards,
            folded,
        } = visibility;
        let count = visible_sections.len();
        if self.last_query != query {
            self.last_query = query;
            self.reset_scroll();
        }
        self.filtering = filtering;
        self.relaid = self.visible_sections != visible_sections;
        self.visible_sections = visible_sections;
        self.visible_cards = visible_cards;
        self.folded = folded;
        if self.current >= count {
            self.current = 0;
        }
        self.follow(count, window, cx);
        self.current_key = self.visible_sections.get(self.current).copied();
    }
}
pub struct Visibility {
    pub query: String,
    pub filtering: bool,
    pub visible_sections: Vec<&'static str>,
    pub visible_cards: usize,
    pub folded: Vec<SharedString>,
}
impl SectionRail {
    /// Shows `index` when the page is next laid out, marking it.
    pub fn open_at(&mut self, index: usize) {
        self.current = index;
        self.current_key = None;
        self.filtering = false;
        self.target = Some(index);
    }

    fn reset_scroll(&mut self) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.current = 0;
        self.current_key = None;
        self.target = None;
        self.picked = false;
        self.jump_wait = false;
        self.glide = None;
        self.anchor = None;
    }

    /// Keeps the section at the top of the view where it is while what is
    /// above it changes height, as a browser anchors its scrolling: a note
    /// unfolding in an earlier section, when a switch further down turns a
    /// feature on, moves the offset with it instead of the page under the
    /// pointer. It reads the last layout, so it follows a frame late: a step
    /// of an unfolding, not a sudden jump. Not while a picked section is
    /// scrolled to, nor in the frame the sections shown change.
    fn hold_anchor(&mut self, count: usize) {
        let handle = self.scroll.clone();
        let busy = self.target.is_some() || self.glide.is_some() || self.relaid;
        let Some(first) = handle.bounds_for_item(0).filter(|_| !busy && count > 0) else {
            self.anchor = None;
            return;
        };
        // From the first section's top: what the offset does not move.
        let top_of = |index: usize| {
            handle
                .bounds_for_item(index)
                .map(|bounds| bounds.top() - first.top())
        };
        let mut offset = handle.offset();
        if let Some((index, was)) = self.anchor
            && index < count
            && let Some(now) = top_of(index)
            && (now - was).abs() > px(0.01)
        {
            offset.y = (offset.y - (now - was)).min(px(0.));
            handle.set_offset(offset);
        }
        // The last section that starts at or above the top of the view.
        let view = -offset.y + px(0.5);
        self.anchor = (0..count)
            .map_while(|index| top_of(index).map(|top| (index, top)))
            .take_while(|&(_, top)| top <= view)
            .last();
    }

    pub fn at_top(&self) -> Option<(&'static str, f32)> {
        let handle = &self.scroll;
        let view = handle.bounds().top();
        // The items' bounds are where they are laid out, before the scroll.
        let scrolled = handle.offset().y;
        let tops: Vec<_> = (0..self.visible_sections.len())
            .map_while(|index| {
                handle
                    .bounds_for_item(index)
                    .map(|b| (index, b.top() + scrolled))
            })
            .collect();
        let (index, top) = tops
            .iter()
            .rev()
            .find(|&&(_, top)| top <= view + px(0.5))
            .or(tops.first())
            .copied()?;
        let above = (f32::from(view - top) * 10.).round() / 10.;
        Some((self.visible_sections[index], above))
    }
    /// Moves the mark with the scroll, unless a section was just picked;
    /// shows a section opened, and plays a picked section's smooth scroll.
    fn follow(&mut self, count: usize, window: &mut Window, cx: &App) {
        if count == 0 {
            self.current = 0;
            self.target = None;
            self.glide = None;
            return;
        }
        let handle = self.scroll.clone();
        let container = handle.bounds();
        if let Some(index) = self.target.take() {
            // Wait for one layout after the request: the page may be arriving,
            // or its text may have reflowed (a language change) since the last.
            let fresh = std::mem::replace(&mut self.jump_wait, false);
            self.current = index;
            self.picked = true;
            match handle.bounds_for_item(index) {
                Some(child) if fresh && container.size.height > px(0.) => {
                    let target = (container.top() - child.top())
                        .max(-handle.max_offset().y)
                        .min(px(0.));
                    handle.set_offset(point(px(0.), target));
                    self.glide = None;
                }
                _ => {
                    self.target = Some(index);
                    self.jump_wait = true;
                    window.request_animation_frame();
                }
            }
        }
        if let Some((from, to, start)) = self.glide {
            let t = (start.elapsed().as_secs_f32() / 0.3).min(1.);
            let y = from
                + (to - from)
                    * if cx.reduce_motion() {
                        1.
                    } else {
                        theme::ease_out(t)
                    };
            handle.set_offset(point(px(0.), y));
            if t >= 1. || cx.reduce_motion() {
                self.glide = None;
            } else {
                window.request_animation_frame();
            }
        }
        self.hold_anchor(count);
        if self.picked || container.size.height <= px(0.) {
            return;
        }
        // The sections shown changed in this frame (a search began, changed
        // or ended): their bounds and the scroll range are still the last
        // layout's, so the mark is placed in the next frame. Folding cards
        // draw more frames anyway; under reduced motion nothing else would.
        if self.relaid {
            window.request_animation_frame();
            return;
        }
        let h = f32::from(container.size.height);
        let y = -f32::from(handle.offset().y);
        let max = f32::from(handle.max_offset().y);
        let start = (y / (h / 2.)).min(1.);
        let end = (1. - (max - y) / (h / 2.)).max(0.);
        let line = h * (0.1 + 0.25 * start + 0.6 * end);
        let mut current = 0;
        for index in 0..count {
            if let Some(child) = handle.bounds_for_item(index)
                && f32::from(child.top() - container.top()) - y <= line
            {
                current = index;
            }
        }
        if y >= max - 4. && max > 0. {
            current = count - 1;
        }
        self.current = current;
    }

    /// Scrolls at once so that `bounds`, where an element was last drawn, is
    /// in the middle of the page as far as it scrolls (test only): what a
    /// click on its section leaves out of view. The mark follows the scroll.
    pub fn reveal(&mut self, bounds: Bounds<Pixels>) {
        let handle = &self.scroll;
        let target = (handle.offset().y - (bounds.center().y - handle.bounds().center().y))
            .max(-handle.max_offset().y)
            .min(px(0.));
        handle.set_offset(point(px(0.), target));
        self.target = None;
        self.glide = None;
        self.picked = false;
    }

    /// Scrolls smoothly to a section picked in the list; it stays marked
    /// until the page is scrolled by hand.
    pub fn jump(&mut self, index: usize, cx: &App) {
        self.current = index;
        self.picked = true;
        let handle = &self.scroll;
        let Some(child) = handle.bounds_for_item(index) else {
            return;
        };
        let container = handle.bounds();
        let target = (container.top() - child.top())
            .max(-handle.max_offset().y)
            .min(px(0.));
        if cx.reduce_motion() {
            handle.set_offset(point(px(0.), target));
        } else {
            self.glide = Some((handle.offset().y, target, Instant::now()));
        }
    }
}
pub struct Navigation {
    pub page: &'static str,
    pub style: Controls,
    pub selected: usize,
    pub filtering: bool,
    pub highlight: Hsla,
    pub line_height: DefiniteLength,
    pub anchors: Option<AnchorRegistry>,
}
impl Navigation {
    pub fn render<H: 'static>(
        self,
        rail_entries: Vec<(RailEntry, usize)>,
        rail: fn(&mut H) -> &mut SectionRail,
        icon: impl Fn(&SharedString, &str) -> AnyElement,
        probe: impl Fn(&SharedString) -> Stateful<Div>,
        window: &mut Window,
        cx: &mut Context<H>,
    ) -> Option<Div> {
        let Self {
            page,
            style,
            selected,
            filtering,
            highlight,
            line_height,
            anchors,
        } = self;
        let p = style.colors;
        let mark = gpui_kit::base::motion::transition(
            format!("{page}-nav-mark"),
            selected as f32 * 38.,
            theme::fluent(250, theme::ease_move),
            window,
            cx,
        );
        (!rail_entries.is_empty()).then(|| {
            div()
                .relative()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(mark))
                        .h(px(36.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(p.stroke)
                        .bg(highlight)
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(8.))
                                .w(px(3.))
                                .h(px(18.))
                                .rounded(px(2.))
                                .bg(p.accent),
                        ),
                )
                .children(rail_entries.into_iter().enumerate().map(
                    |(index, (entry, match_count))| {
                        let current = index == selected;
                        let control = SharedString::from(format!("{page}-nav-{}", entry.key));
                        gpui_kit::base::Button::new(control.clone())
                            .relative()
                            .h(px(36.))
                            .pl(px(NAV_LEFT))
                            .pr(px(NAV_RIGHT))
                            .gap(px(NAV_GAP))
                            .line_height(line_height)
                            .justify_start()
                            .rounded(px(6.))
                            .text_color(if current { p.ink } else { p.muted })
                            .when(!current, |b| {
                                b.hover(move |s| s.bg(p.hover).text_color(p.ink))
                            })
                            .role(Role::Tab)
                            .accessibility_label(entry.name.clone())
                            .child(icon(&control, entry.icon))
                            // Only an entry that changes under the pointer draws again for it.
                            .when(!current, |b| b.child(probe(&control)))
                            .child(
                                div()
                                    .when(filtering, |d| d.min_w_0().truncate())
                                    .when(!filtering, |d| d.whitespace_nowrap())
                                    .child(entry.name),
                            )
                            .when(filtering, |b| {
                                b.child(
                                    div()
                                        .ml_auto()
                                        .flex_shrink_0()
                                        .text_size((style.font)(11.))
                                        .text_color(if current { p.muted } else { p.faint })
                                        .child(match_count.to_string()),
                                )
                            })
                            .when(!filtering && entry.dot == Some(true), |b| {
                                b.child(div().ml_auto().size(px(DOT)).rounded_full().bg(p.accent))
                            })
                            .when_some(anchors.clone(), |b, anchors| {
                                b.child(anchor_probe(control.clone(), anchors))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                rail(this).jump(index, cx);
                                cx.notify();
                            }))
                            // The list lies over the cards: a press here is not one in
                            // them, which would hand the mark back to the scroll before
                            // the click and send it down to the last section first.
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    },
                ))
        })
    }
}

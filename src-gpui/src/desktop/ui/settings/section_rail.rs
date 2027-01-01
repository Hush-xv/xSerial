//! Source port of Reasonix-Desktop frontend/pages/section_rail.rs (Argus).
//! One scroll surface for the settings window. Indices here address visible sections.
use super::*;
use std::cell::Cell;
fn folding(
    id: SharedString,
    open: bool,
    delay: u64,
    gap: f32,
    content: impl FnOnce(&mut Window, &mut App) -> AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    if !motion::enabled(cx) {
        return open.then(|| content(window, cx));
    }
    let policy = if open {
        fluent(FOLD_OPEN_MS, theme::ease_move).delay(std::time::Duration::from_millis(delay))
    } else {
        fluent(FOLD_CLOSE_MS, theme::ease_move)
    };
    let unfolded = gpui_kit::base::motion::transition(
        id.clone(),
        if open { 1f32 } else { 0. },
        policy,
        window,
        cx,
    );
    // The content's height as last laid out, its gap included: what an
    // unfolding eases to. Unknown before it is first laid out, which is in
    // the first frame of its first unfolding, all but closed anyway.
    let height = window
        .use_keyed_state(SharedString::from(format!("{id}-height")), cx, |_, _| {
            Rc::new(Cell::new(0f32))
        })
        .read(cx)
        .clone();
    if !open && unfolded <= 0. {
        return None;
    }
    let measured = height.clone();
    let content = div()
        .relative()
        .flex_shrink_0()
        .pt(px(gap))
        .child(content(window, cx))
        .child(
            canvas(
                move |bounds, _, _| measured.set(f32::from(bounds.size.height)),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
    // Over the gap above it, which its content keeps instead.
    let frame = div().id(id).mt(px(-gap)).flex().flex_col();
    if open && unfolded >= 1. {
        return Some(frame.child(content).into_any_element());
    }
    // The content shows once there is room for some of it, and leaves
    // before the room does.
    let shown = ((unfolded - 0.2) / 0.8).clamp(0., 1.);
    Some(
        frame
            .h(px(height.get() * unfolded))
            .overflow_hidden()
            .child(content.opacity(shown).top(px((unfolded - 1.) * FOLD_SLIDE)))
            .into_any_element(),
    )
}

use argus_gpui_kit::sections::{NAV_GAP, NAV_LEFT, NAV_RIGHT};
const MIN_RAIL: f32 = 180.;
const GAP: f32 = 32.;
/// The column of cards beside the list: this wide while the page has the
/// room, then wider by half of the room beyond, up to `WIDEST`.
const CONTENT: f32 = 780.;
const WIDEST: f32 = 960.;
/// The page's width at most that leaves no room for a list of the shortest
/// names.
const NARROW: f32 = 900.;

/// The room the cards of a section keep between them.
const CARD_GAP: f32 = 4.;
/// A card's unfolding: its height on the Fluent move curve, the cards after
/// the first a little later each, up to `FOLD_STAGGER_MOST`; folding away is
/// quicker and all at once.
const FOLD_OPEN_MS: u64 = 300;
const FOLD_CLOSE_MS: u64 = 200;
/// How far a card's content slides as it unfolds or folds away.
const FOLD_SLIDE: f32 = 8.;
#[derive(Default)]
pub(super) struct SectionRail {
    pub scroll: ScrollHandle,
    current: usize,
    last_query: String,
    target: Option<usize>,
    pub(super) reveal: Option<usize>,
    pub(super) saved_offset: Option<Pixels>,
    restore: Option<Pixels>,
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
}
impl SectionRail {
    fn reset_scroll(&mut self) {
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.current = 0;

        self.target = None;
        self.picked = false;
        self.jump_wait = false;
        self.glide = None;
        self.anchor = None;
    }

    /// Keeps the section at the top of the view where it is while what is
    /// above it changes height, as a browser anchors its scrolling: a note
    /// unfolding in an earlier section, when a switch further down turns a
    /// monitor on, moves the offset with it instead of the page under the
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
                    * if !motion::enabled(cx) {
                        1.
                    } else {
                        theme::ease_out(t)
                    };
            handle.set_offset(point(px(0.), y));
            if t >= 1. || !motion::enabled(cx) {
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
        if handle.offset().y >= px(0.) {
            self.current = 0;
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
    /// Scrolls smoothly to a section picked in the list; it stays marked
    /// until the page is scrolled by hand.
    fn jump(&mut self, index: usize, cx: &App) {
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
        if !motion::enabled(cx) {
            self.glide = None;
            handle.set_offset(point(px(0.), target));
        } else {
            self.glide = Some((handle.offset().y, target, Instant::now()));
        }
    }
}
fn fluent(ms: u64, curve: fn(f32) -> f32) -> gpui_kit::base::motion::Transition {
    gpui_kit::base::motion::Transition::new(Duration::from_millis(ms)).ease(curve)
}
impl Settings {
    pub(super) fn section_page(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let page = "settings";
        let filter = self.query.read(cx).value().trim().to_lowercase();
        let filtering = !filter.is_empty();
        let matches = self.matches.clone();
        let visible: Vec<_> = PAGE_ORDER
            .into_iter()
            .filter(|i| matches.iter().any(|&id| rail::ITEMS[id].1 == *i))
            .collect();
        let rail_width = PAGES
            .iter()
            .map(|title| {
                f32::from(widgets::text_width(tr(title), px(current().size()), window).ceil())
                    + NAV_LEFT
                    + NAV_RIGHT
                    + NAV_GAP * 2.
                    + 20.
                    + 30.
            })
            .fold(MIN_RAIL, f32::max);
        let width = f32::from(window.viewport_size().width) - 24. - scrollbar::SIZE;
        let threshold = NARROW + (rail_width - MIN_RAIL);
        let narrow = width <= threshold;
        let least = rail_width + GAP + CONTENT;
        let lead = if narrow { 0. } else { rail_width + GAP };
        let most = if narrow { least } else { lead + WIDEST };
        // A row 4 px in from the page's sides holding one column: the page's
        // width up to `least`, then half of the room beyond, up to `most`;
        // the margins either side share the rest, so that it stays centred.
        // The sections, and the list over them.
        let margin = || div().flex_grow(0.5).flex_basis(px(0.));
        let framed = |column: Div| {
            div()
                .w_full()
                .flex()
                .child(margin())
                .child(
                    column
                        .flex_grow(1.)
                        .flex_basis(px(least))
                        .min_w_0()
                        .max_w(px(most)),
                )
                .child(margin())
        };
        let rail = &mut self.rail;
        rail.relaid = rail.last_query != filter;
        if rail.relaid {
            if rail.last_query.is_empty() && filtering {
                rail.saved_offset = Some(rail.scroll.offset().y);
            }
            rail.restore = if filtering {
                None
            } else {
                rail.saved_offset.take()
            };
            rail.reveal = None;
            rail.reset_scroll();
            rail.last_query = filter;
        }
        if !rail.relaid
            && let Some(y) = rail.restore.take()
        {
            rail.scroll
                .set_offset(point(px(0.), y.max(-rail.scroll.max_offset().y)));
        }
        rail.follow(visible.len(), window, cx);
        let reveal = rail.reveal.take();
        let selected = rail.current.min(visible.len().saturating_sub(1));
        let scroll = rail.scroll.clone();
        let mut rendered_sections: Vec<AnyElement> = Vec::new();
        for (index, &key) in visible.iter().enumerate() {
            let heading = tr(PAGES[key]);
            let mut cards = Vec::new();
            for &id in matches.iter().filter(|&&id| rail::ITEMS[id].1 == key) {
                let card = self.setting_card(id, p, window, cx);
                if reveal == Some(id) {
                    // Measure the card after reflow, including wrapped controls and any expanded details.
                    let handle = scroll.clone();
                    let owner = cx.weak_entity();
                    let locating = !filtering;
                    cards.push(
                        div()
                            .w_full()
                            .child(card)
                            .on_children_prepainted(move |bounds, _, cx| {
                                let Some(b) = bounds.first().copied() else {
                                    return;
                                };
                                let owner = owner.clone();
                                let handle = handle.clone();
                                cx.defer(move |cx| {
                                    let _ = owner.update(cx, |s, cx| {
                                        let view = handle.bounds();
                                        let dy = if locating || b.top() < view.top() {
                                            view.top() + px(10.) - b.top()
                                        } else if b.bottom() > view.bottom() {
                                            view.bottom() - px(10.) - b.bottom()
                                        } else {
                                            px(0.)
                                        };
                                        handle.set_offset(point(
                                            px(0.),
                                            (handle.offset().y + dy)
                                                .max(-handle.max_offset().y)
                                                .min(px(0.)),
                                        ));
                                        s.rail.glide = None;
                                        s.rail.target = None;
                                        s.rail.anchor = None;
                                        s.rail.picked = locating;
                                        if locating {
                                            s.rail.current = key
                                        }
                                        cx.notify()
                                    });
                                });
                            })
                            .into_any_element(),
                    );
                } else {
                    cards.push(card)
                }
                if id == 9 {
                    let settings = cx.weak_entity();
                    let owner = self.owner.clone();
                    let viewport = scroll.clone();
                    cards.extend(folding(
                        "graphics-diagnostics".into(),
                        self.details || filtering,
                        0,
                        CARD_GAP,
                        move |w, cx| performance::graphics_body(settings, owner, viewport, w, cx),
                        window,
                        cx,
                    ));
                }
            }
            let block = div()
                .id(SharedString::from(format!("{page}-{key}")))
                .w_full()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(CARD_GAP))
                .child(
                    div()
                        .mt(px(if index == 0 { 6. } else { 28. }))
                        .mb(px(6.))
                        .text_size(widgets::font_size(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.ink)
                        .child(heading),
                )
                .children(cards);
            rendered_sections.push(
                framed(div().pl(px(lead)).child(block))
                    .flex_shrink_0()
                    .into_any_element(),
            );
        }
        if rendered_sections.is_empty() {
            let clear_button = btn("clear-settings-search", if english(){"Clear"}else{"清除搜索"})
                .outline()
                .on_click(cx.listener(|s, _, w, cx| s.clear_query(w, cx)));
            let empty_card = div()
                .mt(px(6.))
                .w_full()
                .px(px(24.))
                .py(px(36.))
                .border_1()
                .border_color(p.edge)
                .rounded(px(6.))
                .bg(p.bg)
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.))
                .child(icon(I::Search).text_color(p.sub))
                .child(
                    div()
                        .text_size(widgets::font_size(13.))
                        .text_color(p.sub)
                        .child(if english(){"No matching settings"}else{"没有匹配的设置"}),
                )
                .child(clear_button);
            rendered_sections.push(
                framed(div().pl(px(lead)).child(empty_card))
                    .flex_shrink_0()
                    .into_any_element(),
            );
        }
        let search = widgets::text_box(
            &self.query,
            widgets::input(&self.query)
                .cleanable(true)
                .prefix(icon(I::Search).text_color(p.sub)),
            p,
            filtering,
            window,
            cx,
        );
        let stretch = bounce::Stretch::inside();
        let body = div()
            .id(SharedString::from(format!("{page}-content")))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .flex()
            .flex_col()
            .items_center()
            .pl(px(4.))
            .pr(px(4. + scrollbar::SIZE))
            .pt(px(4.))
            .pb(px(32.))
            .children(rendered_sections)
            .on_scroll(cx.listener(|s, _, _, cx| {
                s.rail.picked = false;
                s.rail.glide = None;
                cx.notify()
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, _| {
                    // A card can unfold near the end of the page. Keep its
                    // section picked until the user scrolls or drags the thumb.
                    if e.position.x >= s.rail.scroll.bounds().right() - px(scrollbar::SIZE) {
                        s.rail.picked = false;
                    }
                    s.rail.glide = None;
                }),
            )
            .child(
                scrollbar::scrollbar("settings-scrollbar", &scroll, p.dark)
                    .stretch(stretch.clone()),
            );
        let body = bounce::bouncing(
            "settings-bounce",
            &scroll,
            body,
            &stretch,
            motion::enabled(cx),
        );
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(body);
        let frame = div().size_full().min_h_0().flex().flex_col().px(px(12.));
        if narrow {
            return frame
                .child(div().flex_shrink_0().px(px(4.)).pb_2().child(search))
                .child(body);
        }
        let mark = if motion::enabled(cx) {
            gpui_kit::base::motion::transition(
                format!("{page}-nav-mark"),
                selected as f32 * 38.,
                motion::moving(250),
                window,
                cx,
            )
        } else {
            selected as f32 * 38.
        };
        let nav_items = (!visible.is_empty()).then(|| {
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
                        .border_color(p.edge)
                        .bg(p.bg)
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
                .children(visible.iter().enumerate().map(|(index, &key)| {
                    let current = index == selected;
                    let count = matches.iter().filter(|&&i| rail::ITEMS[i].1 == key).count();
                    let control = SharedString::from(format!("settings-nav-{key}"));
                    gpui_kit::base::Button::new(control.clone())
                        .relative()
                        .h(px(36.))
                        .pl(px(NAV_LEFT))
                        .pr(px(NAV_RIGHT))
                        .gap(px(NAV_GAP))
                        .line_height(px(20.))
                        .justify_start()
                        .rounded(px(6.))
                        .text_color(if current { p.ink } else { p.sub })
                        .when(!current, |b| {
                            b.hover(move |s| s.bg(p.selected).text_color(p.ink))
                        })
                        .accessibility_label(tr(PAGES[key]))
                        .child(icon(rail::ICONS[key]))
                        .child(div().min_w_0().truncate().child(tr(PAGES[key])))
                        .when(filtering, |b| {
                            b.child(
                                div()
                                    .ml_auto()
                                    .text_size(widgets::font_size(11.))
                                    .child(count.to_string()),
                            )
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.capture = None;
                            s.focus.focus(w, cx);
                            s.rail.jump(index, cx);
                            cx.notify();
                        }))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                }))
        });
        let rail_column = div()
            .absolute()
            .top(px(4.))
            .left_0()
            .w(px(rail_width))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(search)
            .children(nav_items);
        // Over the scrolled column, in the same place as its sections.
        let list = div()
            .absolute()
            .inset_0()
            .pl(px(4.))
            .pr(px(4. + scrollbar::SIZE))
            .child(framed(div().relative().child(rail_column)));
        frame.child(
            div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .child(body)
                .child(list),
        )
    }
    pub(super) fn change_page(&mut self, index: usize, cx: &mut Context<Self>) {
        self.rail.last_query.clear();
        self.rail.restore = None;
        self.rail.anchor = None;
        self.rail.target = Some(page_slot(index));
        self.rail.jump_wait = false;
        self.rail.glide = None;
        self.capture = None;
        cx.notify();
    }
}

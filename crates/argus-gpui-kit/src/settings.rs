//! Settings and threshold layouts. The caller supplies stateful controls and callbacks.
use crate::controls::Controls;
use gpui_kit::{prelude::FluentBuilder as _, *};

pub struct SettingsCard {
    pub glyph: AnyElement,
    pub title: AnyElement,
    pub description: Option<AnyElement>,
    pub error: Option<AnyElement>,
    pub controls: Vec<AnyElement>,
    pub below: Option<AnyElement>,
}

impl SettingsCard {
    pub fn render(
        self,
        id: &str,
        style: Controls,
        border: Hsla,
        fill: Hsla,
        decorate: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    ) -> AnyElement {
        let Self {
            glyph,
            title,
            description: desc,
            error,
            controls,
            below,
        } = self;
        let p = style.colors;
        let description = div()
            .min_w_0()
            .flex_grow(1.)
            .flex_basis(px(176.))
            .flex()
            .items_center()
            .gap(px(16.))
            // A card is at least 68 high: this less its padding and border.
            .min_h(px(42.))
            .child(
                div()
                    .w(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().child(title))
                    .when_some(desc, |d, desc| {
                        d.child(
                            div()
                                .mt(px(2.))
                                .text_size((style.font)(12.))
                                .text_color(p.muted)
                                .child(desc),
                        )
                    })
                    .when_some(error, |d, error| {
                        d.child(
                            div()
                                .mt(px(4.))
                                .text_size((style.font)(12.))
                                .text_color(p.danger)
                                .child(error),
                        )
                    }),
            );
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(16.))
            .gap_y(px(8.))
            .child(description)
            .when(!controls.is_empty(), |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("setting-{id}-controls")))
                        .max_w_full()
                        .overflow_x_scroll()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .children(controls),
                )
            });
        div()
            .id(SharedString::from(format!("setting-{id}")))
            .flex()
            .flex_col()
            .px(px(16.))
            .py(px(12.))
            .border_1()
            .border_color(border)
            .rounded(px(6.))
            .bg(fill)
            .map(decorate)
            .child(header)
            .children(below)
            .into_any_element()
    }
}
pub fn note(glyph: impl IntoElement, ink: Hsla, text: String) -> AnyElement {
    div()
        .mt(px(6.))
        .flex()
        .gap(px(6.))
        .text_color(ink)
        .child(div().flex_shrink_0().mt(px(1.)).child(glyph))
        .child(div().flex_1().min_w_0().child(text))
        .into_any_element()
}

use gpui_kit::component::input::{InputEvent, InputState};
/// Keep the subscription alive for as long as the field is in use.
pub fn commit_input<V: 'static>(
    text: String,
    window: &mut Window,
    cx: &mut Context<V>,
    commit: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> (Entity<InputState>, Subscription) {
    let input = cx.new(|cx| {
        let mut state = InputState::new(window, cx);
        state.set_value(text, window, cx);
        state
    });
    let subscription = cx.subscribe_in(&input, window, move |this, _, event, window, cx| {
        if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            commit(this, window, cx);
            cx.notify();
        }
    });
    (input, subscription)
}
pub mod thresholds {
    pub use super::commit_input;
    use super::*;
    /// The columns' widths beside the reading's name, a limit's box and what
    /// comes before it (a check box, a "≤").
    pub const NOW: f32 = 80.;
    pub const LIMIT: f32 = 142.;
    pub const HOLD: f32 = 96.;
    pub const RESET: f32 = 28.;
    pub const BOX: f32 = 60.;
    pub const LEAD: f32 = 30.;
    /// The least width of a reading's name, beside its limits on one line: the
    /// whole row then fits the page at the window's default width.
    pub const NAME: f32 = 110.;
    /// Between a row's columns, and between its lines once it wraps.
    pub const GAP: f32 = 8.;
    /// Inside a row (and the header) at either end.
    pub const SIDE: f32 = 8.;
    /// Before a row's limits: on a line of their own, they start under the
    /// name past its dot.
    pub const INDENT: f32 = 16.;
    /// The dot of a reading's colour before its name.
    pub const DOT: f32 = 8.;

    /// A row's reading and its value now, with `name_width` for the name (the same for all rows). Its limits ([`limits_part`]) go
    /// on a line of their own where the row has no room for both. Alone on a
    /// line narrower than that (a long name in the smallest window), the name is
    /// cut short rather than the value now being pushed past the table's edge,
    /// where it would be cut off.
    pub fn reading_part(name: impl IntoElement, now: impl IntoElement, name_width: f32) -> Div {
        div()
            .flex_1()
            .flex_basis(px(name_width + GAP + NOW))
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(GAP))
            .child(name)
            .child(now)
    }
    /// A row's limits, its hold and its reset, kept together on a line where
    /// it has room, as in the window's default width; in a narrower window
    /// they go on as many lines as they need rather than past its edge, from
    /// the row's start in a compact table.
    pub fn limits_part(cells: impl IntoIterator<Item = AnyElement>, compact: bool) -> Div {
        div()
            .flex_initial()
            .min_w_0()
            .when(!compact, |part| part.ml(px(INDENT)))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(GAP))
            .children(cells)
    }

    /// Whether the thresholds' table, `width` logical pixels wide under its
    /// card's title, is laid out compactly: where a limit's cell would not fit
    /// on a line of its own past a row's indent (zoomed in, in the smallest
    /// window). The table then takes the card's indent back, its rows' limits
    /// lose theirs, and the columns' cells shrink to their line (`cell`).
    pub fn compact_at(width: f32) -> bool {
        width > 0. && width - 2. * SIDE - INDENT < LIMIT
    }

    /// A column's cell `width` wide, as its heading is: narrower where a
    /// compact table's line is (`compact_at`).
    pub fn cell(width: f32, compact: bool) -> Div {
        let cell = div().w(px(width));
        if compact {
            cell.flex_initial().min_w_0()
        } else {
            cell.flex_none()
        }
    }

    /// A row's reading and its value now ([`reading_part`]); in a compact
    /// table (`compact_at`) the value goes on a line of its own where the name
    /// leaves it no room, at the end as beside the name.
    pub fn row_reading(
        name: impl IntoElement,
        now: impl IntoElement,
        name_width: f32,
        compact: bool,
    ) -> Div {
        if compact {
            reading_part(name, div().ml_auto().flex_none().child(now), name_width).flex_wrap()
        } else {
            reading_part(name, now, name_width)
        }
    }

    /// A row's height.
    pub const ROW: f32 = 44.;
    pub struct ThresholdRow {
        pub name: AnyElement,
        pub now: AnyElement,
        pub high: AnyElement,
        pub critical: AnyElement,
        pub hold: AnyElement,
        pub reset: Option<AnyElement>,
    }
    impl ThresholdRow {
        pub fn render(
            self,
            id: SharedString,
            name_width: f32,
            compact: bool,
            stroke: Hsla,
        ) -> AnyElement {
            let Self {
                name,
                now,
                high,
                critical,
                hold,
                reset,
            } = self;
            div()
                .id(id)
                .flex()
                .flex_wrap()
                .items_center()
                .min_h(px(ROW))
                .py(px(6.))
                .px(px(SIDE))
                .gap(px(GAP))
                .border_b_1()
                .border_color(stroke.opacity(0.7))
                .child(row_reading(name, now, name_width, compact))
                .child(limits_part(
                    [
                        high,
                        critical,
                        cell(HOLD, compact).child(hold).into_any_element(),
                        cell(RESET, compact)
                            .flex()
                            .justify_center()
                            .children(reset)
                            .into_any_element(),
                    ],
                    compact,
                ))
                .into_any_element()
        }
    }
    pub fn unit_field(
        check: Option<AnyElement>,
        field: impl IntoElement,
        unit: &str,
        enabled: bool,
        below: bool,
        compact: bool,
        muted: Hsla,
    ) -> AnyElement {
        let sign = below.then(|| {
            div()
                .flex_none()
                .text_color(muted)
                .when(!enabled, |sign| sign.opacity(0.45))
                .child("≤")
        });
        cell(LIMIT, compact)
            .flex()
            .items_center()
            .gap(px(6.))
            // Before the box in every row, so that the boxes line up: the
            // check box at the start, the "≤" against the box.
            .child(
                div()
                    .w(px(LEAD))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().flex_none().children(check))
                    .children(sign),
            )
            .child(div().w(px(BOX)).flex_none().child(field))
            .child(
                div()
                    .when(compact, |text| text.min_w_0())
                    .when(!compact, |text| text.flex_none())
                    .truncate()
                    .text_color(muted)
                    .when(!enabled, |text| text.opacity(0.45))
                    .child(unit.to_owned()),
            )
            .into_any_element()
    }
}

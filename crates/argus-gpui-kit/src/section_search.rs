//! Search field and filtered section model. Matching and localization belong to the host.
use crate::{
    anchors::{AnchorRegistry, anchor_probe},
    controls::{Controls, accent_edge, control_edge},
    foundation as theme,
    sections::{RailEntry, Visibility},
};
use gpui_kit::{
    component::{
        Icon,
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder as _,
    *,
};
/// One card inside a section, paired with the localized text searched by the
/// section rail's search box.
pub struct SectionCard {
    pub terms: Vec<String>,
    pub element: AnyElement,
    /// A setting of a feature that may be off: shown only while it is on.
    pub fold: Option<Fold>,
}

/// Whether a card of a feature's settings shows (`SectionCard::folded`).
pub struct Fold {
    /// Names the card among the page's: what its unfolding is kept under.
    pub key: SharedString,
    pub open: bool,
}

impl SectionCard {
    pub fn new(element: AnyElement, terms: impl IntoIterator<Item = String>) -> Self {
        Self {
            terms: terms.into_iter().filter(|t| !t.is_empty()).collect(),
            element,
            fold: None,
        }
    }

    /// A setting that matters only while its feature is on: the card folds
    /// away while `open` is false and unfolds when it turns true, its height
    /// easing as its content fades and slides. A search shows it either
    /// way. A card folded already stays under its first key, shown only
    /// while both say so.
    pub fn folded(mut self, key: impl Into<SharedString>, open: bool) -> Self {
        self.fold = Some(match self.fold.take() {
            Some(fold) => Fold {
                key: fold.key,
                open: fold.open && open,
            },
            None => Fold {
                key: key.into(),
                open,
            },
        });
        self
    }

    pub fn with_terms(mut self, extra: impl IntoIterator<Item = String>) -> Self {
        self.terms
            .extend(extra.into_iter().filter(|t| !t.is_empty()));
        self
    }
}
/// A section with its rail entry, searchable cards, and any floating overlays
/// that stay attached whenever the section has visible cards.
pub struct RailSection {
    pub entry: RailEntry,
    pub cards: Vec<SectionCard>,
    pub overlays: Vec<AnyElement>,
}
/// Filter complete sections and keep their overlays. Empty queries retain folded state.
pub fn filter_sections(
    query: String,
    filtering: bool,
    sections: Vec<RailSection>,
    matches: impl Fn(&str, &[String]) -> bool,
) -> (Vec<RailSection>, Visibility) {
    let visible: Vec<RailSection> = if filtering {
        sections
            .into_iter()
            .filter_map(|mut section| {
                let section_name = &section.entry.name;
                section
                    .cards
                    .retain(|card| matches(section_name, &card.terms));
                (!section.cards.is_empty()).then_some(section)
            })
            .collect()
    } else {
        sections
    };

    let visible_sections: Vec<&'static str> = visible.iter().map(|s| s.entry.key).collect();
    // A search shows the cards of a feature that is off too.
    let folded: Vec<SharedString> = visible
        .iter()
        .flat_map(|section| &section.cards)
        .filter_map(|card| card.fold.as_ref())
        .filter(|fold| !fold.open && !filtering)
        .map(|fold| fold.key.clone())
        .collect();
    let visible_cards: usize = visible.iter().map(|s| s.cards.len()).sum::<usize>() - folded.len();
    (
        visible,
        Visibility {
            query,
            filtering,
            visible_sections,
            visible_cards,
            folded,
        },
    )
}
pub struct SearchBox {
    pub id: SharedString,
    pub style: Controls,
    pub focused_face: Hsla,
    pub placeholder: SharedString,
    pub anchors: Option<AnchorRegistry>,
}
impl SearchBox {
    /// Keep the subscription alongside the input for the lifetime of its host.
    pub fn create<H: 'static>(
        window: &mut Window,
        cx: &mut Context<H>,
    ) -> (Entity<InputState>, Subscription) {
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe_in(&input, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        (input, subscription)
    }
    pub fn render(
        self,
        input: &Entity<InputState>,
        field: Input,
        icon: impl FnOnce(Hsla) -> Icon,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let Self {
            id: anchor,
            style,
            focused_face,
            placeholder,
            anchors,
        } = self;
        let p = style.colors;
        let state = input.read(cx);
        let value = state.value();
        let empty = value.is_empty();
        let filled = !value.trim().is_empty();
        let focused = state.focus_handle(cx).is_focused(window);
        let hover = p.control_hover;
        let (border, background) = if filled {
            (
                p.accent.opacity(0.55),
                theme::mix(p.control_face, p.accent, 0.09),
            )
        } else if focused {
            (p.stroke, focused_face)
        } else {
            (p.stroke, p.control_face)
        };
        let edge = if focused {
            Some(px(2.))
        } else {
            filled.then_some(px(1.))
        };
        let face = div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .rounded(px(4.))
            .border_1()
            .border_color(border)
            .bg(background)
            .when(!filled && !focused, |d| d.hover(move |s| s.bg(hover)))
            .when(edge.is_none(), |d| d.child(control_edge(&p)))
            .when(empty, |d| {
                d.child(style.placeholder(placeholder.clone(), px(34.), px(10.)))
            })
            .child(
                field
                    .appearance(false)
                    .cleanable(true)
                    .h_full()
                    .pl(px(9.))
                    .gap(px(9.))
                    .text_size((style.font)(13.))
                    .aria_label(placeholder)
                    .prefix(icon(if filled { p.accent } else { p.muted })),
            );
        div()
            .id(anchor.clone())
            .relative()
            .w_full()
            .h(px(32.))
            .child(face)
            .when_some(edge, |d, width| d.child(accent_edge(p.accent, width)))
            .when_some(anchors, |d, anchors| d.child(anchor_probe(anchor, anchors)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .into_any_element()
    }
}

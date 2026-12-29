//! IME composition routing for non-input lists, backed by `argus_gpui_kit::type_search`.
//!
//! Keeps an IME input context alive while a non-input list holds keyboard
//! focus so that the first key of a CJK/IME composition routes straight into
//! the associated search box and restores focus if cancelled.
use gpui_kit::component::input::InputState;
use gpui_kit::*;
use std::ops::Range;

pub(super) use argus_gpui_kit::type_search::{Route, end_of, route_commit, route_marked};
#[cfg(test)]
use argus_gpui_kit::type_search::{Settled, settled};

/// Tracks a composition that started while a non-input list had focus.
#[allow(dead_code)]
pub(super) struct ComposedSearch {
    pub before: String,
    pub back: Option<FocusHandle>,
}

type StartCallback = Box<dyn FnOnce(&mut Window, &mut App)>;

/// Generic `InputHandler` proxy that forwards IME compositions into `search`.
pub(super) struct SearchComposer {
    search: Entity<InputState>,
    on_start: Option<StartCallback>,
}

impl SearchComposer {
    pub(super) fn new(
        search: Entity<InputState>,
        on_start: impl FnOnce(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            search,
            on_start: Some(Box::new(on_start)),
        }
    }

    fn target(&self, cx: &App) -> ElementInputHandler<InputState> {
        let bounds = self.search.read(cx).text_bounds().unwrap_or_default();
        ElementInputHandler::new(bounds, self.search.clone())
    }

    fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.search
            .update(cx, |state, cx| state.marked_text_range(window, cx))
            .is_some()
    }
}

impl InputHandler for SearchComposer {
    fn selected_text_range(
        &mut self,
        ignore_disabled_input: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        if self.composing(window, cx) {
            return self
                .target(cx)
                .selected_text_range(ignore_disabled_input, window, cx);
        }
        Some(UTF16Selection {
            range: end_of(&self.search.read(cx).value()),
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.target(cx).marked_text_range(window, cx)
    }

    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        self.target(cx)
            .text_for_range(range_utf16, adjusted_range, window, cx)
    }

    fn replace_text_in_range(
        &mut self,
        replacement_range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        if route_commit(self.composing(window, cx)) == Route::Forward {
            self.target(cx)
                .replace_text_in_range(replacement_range, text, window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let route = route_marked(self.composing(window, cx), new_text);
        if route == Route::Ignore {
            return;
        }
        if route == Route::Start
            && let Some(start) = self.on_start.take()
        {
            start(window, cx);
        }
        self.target(cx).replace_and_mark_text_in_range(
            range_utf16,
            new_text,
            new_selected_range,
            window,
            cx,
        );
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut App) {
        self.target(cx).unmark_text(window, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Bounds<Pixels>> {
        self.target(cx).bounds_for_range(range_utf16, window, cx)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<usize> {
        self.target(cx).character_index_for_point(point, window, cx)
    }
}

/// Registers a zero-size IME proxy element so that the first key of a
/// composition on the focused list routes to `search`.
pub(super) fn composer_element(
    search: Entity<InputState>,
    armed: bool,
    on_start: impl FnOnce(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    if !armed {
        return None;
    }
    let mut composer = Some(SearchComposer::new(search, on_start));
    Some(
        canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                if let Some(holder) = window.focused(cx)
                    && let Some(handler) = composer.take()
                {
                    window.handle_input(&holder, handler, cx);
                }
            },
        )
        .absolute()
        .size_0()
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{Route, Settled, end_of, route_commit, route_marked, settled};

    #[test]
    fn a_composition_starts_the_search() {
        assert_eq!(route_marked(false, "n"), Route::Start);
        assert_eq!(route_marked(false, "ni"), Route::Start);
        assert_eq!(route_marked(false, ""), Route::Ignore);
        assert_eq!(route_marked(true, "nih"), Route::Forward);
        assert_eq!(route_marked(true, ""), Route::Forward);
    }

    #[test]
    fn only_a_composition_commits_into_the_search() {
        assert_eq!(route_commit(true), Route::Forward);
        assert_eq!(route_commit(false), Route::Ignore);
    }

    #[test]
    fn a_composition_follows_the_query() {
        assert_eq!(end_of(""), 0..0);
        assert_eq!(end_of("serial"), 6..6);
        assert_eq!(end_of("串口"), 2..2);
        assert_eq!(end_of("a😀"), 3..3);
    }

    #[test]
    fn a_composition_ends_committed_or_cancelled() {
        assert_eq!(settled("ab", "abni", true), Settled::Composing);
        assert_eq!(settled("ab", "ab你", false), Settled::Committed);
        assert_eq!(settled("", "你", false), Settled::Committed);
        assert_eq!(settled("ab", "ab", false), Settled::Cancelled);
        assert_eq!(settled("", "", false), Settled::Cancelled);
    }
}

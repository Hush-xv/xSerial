//! Text input proxy for lists. Register before any focused editor is painted.
use gpui_kit::{component::input::InputState, *};
use std::ops::Range;

/// What the list does with text an input method sends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Nothing: text outside a composition, or an empty one that never started.
    Ignore,
    /// A composition begins: the search box takes focus and the text.
    Start,
    /// The search box holds a composition the method is still working on.
    Forward,
}

/// Marked text: the composition, as the method has it so far.
pub fn route_marked(composing: bool, text: &str) -> Route {
    if composing {
        Route::Forward
    } else if text.is_empty() {
        Route::Ignore
    } else {
        Route::Start
    }
}

/// Committed text: only a composition's commit goes to the search box.
pub fn route_commit(composing: bool) -> Route {
    if composing {
        Route::Forward
    } else {
        Route::Ignore
    }
}

/// Where a composition starts, in UTF-16 units: after the query, where a typed
/// letter goes too.
pub fn end_of(value: &str) -> Range<usize> {
    let end = value.encode_utf16().count();
    end..end
}

/// A composition the list started, after a change to the search box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    Composing,
    /// Text was committed: typing carries on in the box.
    Committed,
    /// Nothing was committed: the keyboard goes back where it was.
    Cancelled,
}

pub fn settled(before: &str, value: &str, marked: bool) -> Settled {
    if marked {
        Settled::Composing
    } else if value == before {
        Settled::Cancelled
    } else {
        Settled::Committed
    }
}

/// The host owns focus restoration, query state and cancellation.
pub trait CompositionHost: Sized + 'static {
    type Session;
    fn begin_composed_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self::Session;
    fn remember_composition(&mut self, session: Self::Session);
}

struct SearchComposer<H: CompositionHost> {
    host: WeakEntity<H>,
    search: Entity<InputState>,
}

impl<H: CompositionHost> SearchComposer<H> {
    /// The search box's own input handler, where it was last painted.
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

impl<H: CompositionHost> InputHandler for SearchComposer<H> {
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
        // Asked as a composition starts (to place the method's window): the
        // composition will follow the query, whatever the box has selected.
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
        let started = (route == Route::Start)
            .then(|| {
                self.host
                    .update(cx, |host, cx| host.begin_composed_search(window, cx))
                    .ok()
            })
            .flatten();
        self.target(cx).replace_and_mark_text_in_range(
            range_utf16,
            new_text,
            new_selected_range,
            window,
            cx,
        );
        // Recorded after the text is marked: a change seen before that is not
        // this composition's end.
        if let Some(started) = started {
            let _ = self
                .host
                .update(cx, |host, _| host.remember_composition(started));
        }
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

pub fn composer<H: CompositionHost>(host: WeakEntity<H>, search: Entity<InputState>) -> AnyElement {
    let composer = SearchComposer { host, search };
    canvas(
        |_, _, _| {},
        move |_, _, window, cx| {
            if let Some(holder) = window.focused(cx) {
                window.handle_input(&holder, composer, cx);
            }
        },
    )
    .absolute()
    .size_0()
    .into_any_element()
}

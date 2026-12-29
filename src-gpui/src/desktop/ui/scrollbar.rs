//! Shared scrollbars backed by `argus_gpui_kit::scrolling`:
//! a 10 px transparent track and a 4 px rounded thumb that widens to 6 px on
//! hover or drag, plus library scrollbar styling.
use super::*;
use argus_gpui_kit::scrolling::{self, ThumbColors};

pub(super) use argus_gpui_kit::scrolling::{SIZE, Scrollbar};

fn thumb_colors(dark: bool) -> ThumbColors {
    if dark {
        ThumbColors {
            normal: hsla(0., 0., 1., 0.28),
            active: hsla(0., 0., 1., 0.48),
        }
    } else {
        ThumbColors {
            normal: hsla(0., 0., 0., 0.24),
            active: hsla(0., 0., 0., 0.44),
        }
    }
}

/// A vertical scrollbar for the scroller tracked by `handle`.
pub(super) fn scrollbar(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    dark: bool,
) -> Scrollbar {
    scrolling::scrollbar(id, handle, thumb_colors(dark))
}

/// Gives GPUI Kit's built-in scrollbars (dialogs, popups, lists) the same
/// 10 px transparent track and 4 -> 6 px thumb treatment.
pub(super) fn style_library(dark: bool, cx: &mut App) {
    scrolling::style_library(thumb_colors(dark), cx);
}

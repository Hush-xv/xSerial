//! Smooth scroll-target calculation and gliding row navigation for
//! `UniformListScrollHandle` views, backed by `argus_gpui_kit::row_navigation`.
#[cfg(test)]
use gpui_kit::Pixels;
use gpui_kit::{ScrollStrategy, UniformListScrollHandle};

#[cfg(test)]
pub(super) fn scroll_top_for(
    top: Pixels,
    height: Pixels,
    scrolled: Pixels,
    viewport: Pixels,
    max: Pixels,
    strategy: ScrollStrategy,
) -> Option<Pixels> {
    argus_gpui_kit::row_navigation::scroll_top_for(top, height, scrolled, viewport, max, strategy)
}

/// Glides `list`, of `rows` rows, so that the row at `index` shows, measured
/// from where a running glide is heading. Returns `false` when the list is not
/// laid out yet or `rows` is zero.
pub(in crate::desktop) fn glide_to_row(
    list: &UniformListScrollHandle,
    index: usize,
    rows: usize,
    strategy: ScrollStrategy,
) -> bool {
    argus_gpui_kit::row_navigation::glide_to_row(list, index, rows, rows, strategy)
}

#[cfg(test)]
mod tests {
    use super::scroll_top_for;
    use gpui_kit::{Pixels, ScrollStrategy, px};

    fn place(top: f32, scrolled: f32, strategy: ScrollStrategy) -> Option<Pixels> {
        scroll_top_for(
            px(top),
            px(30.),
            px(scrolled),
            px(300.),
            px(2700.),
            strategy,
        )
    }

    #[test]
    fn a_row_in_view_stays_where_it_is() {
        assert_eq!(place(300., 300., ScrollStrategy::Nearest), None);
        assert_eq!(place(570., 300., ScrollStrategy::Bottom), None);
        assert_eq!(place(420., 300., ScrollStrategy::Center), None);
    }

    #[test]
    fn nearest_takes_the_edge_the_row_is_beyond() {
        assert_eq!(place(240., 300., ScrollStrategy::Nearest), Some(px(240.)));
        assert_eq!(place(900., 300., ScrollStrategy::Nearest), Some(px(630.)));
    }

    #[test]
    fn the_strategies_place_a_row_out_of_view() {
        assert_eq!(place(900., 0., ScrollStrategy::Top), Some(px(900.)));
        assert_eq!(place(900., 0., ScrollStrategy::Bottom), Some(px(630.)));
        assert_eq!(place(900., 0., ScrollStrategy::Center), Some(px(765.)));
    }

    #[test]
    fn the_ends_clamp_to_the_scrollable_range() {
        assert_eq!(place(0., 600., ScrollStrategy::Center), Some(px(0.)));
        assert_eq!(place(2970., 0., ScrollStrategy::Top), Some(px(2700.)));
        assert_eq!(
            scroll_top_for(
                px(0.),
                px(30.),
                px(10.),
                px(300.),
                px(-5.),
                ScrollStrategy::Top
            ),
            Some(px(0.))
        );
    }
}

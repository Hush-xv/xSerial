//! Scrollers that stretch past their ends under a touchpad or touch gesture
//! (`ScrollBounce`), backed by `argus_gpui_kit::scrolling::bounce`. Disabled
//! under reduced motion.
use super::*;
pub(super) use argus_gpui_kit::scrolling::bounce::Stretch;

/// Wraps `scroller` (tracked by `handle`) in a `ScrollBounce` when `enabled`.
pub(super) fn bouncing(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    scroller: impl IntoElement,
    stretch: &Stretch,
    enabled: bool,
) -> AnyElement {
    if enabled {
        argus_gpui_kit::scrolling::bounce::bouncing(id, handle, scroller, stretch)
            .into_any_element()
    } else {
        scroller.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::Stretch;
    use gpui_kit::{Bounds, Pixels, point, px, size};
    use std::cell::Cell;
    use std::rc::Rc;

    fn stretched() -> Bounds<Pixels> {
        Bounds::new(point(px(10.), px(130.)), size(px(200.), px(400.)))
    }

    #[test]
    fn a_stretch_by_a_distance_moves_the_top_back_by_it() {
        let stretch = Stretch::By(Rc::new(Cell::new(px(30.))));
        let bounds = stretch.unstretched(stretched());
        assert_eq!(bounds.origin, point(px(10.), px(100.)));
        assert_eq!(bounds.size, stretched().size);
    }

    #[test]
    fn a_noted_top_replaces_the_stretched_one() {
        let stretch = Stretch::Top(Rc::new(Cell::new(Some(px(100.)))));
        assert_eq!(stretch.unstretched(stretched()).top(), px(100.));
    }

    #[test]
    fn without_a_noted_top_the_bounds_stay() {
        let stretch = Stretch::Top(Rc::new(Cell::new(None)));
        assert_eq!(stretch.unstretched(stretched()), stretched());
    }
}

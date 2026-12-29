use gpui_kit::*;
use std::{cell::Cell, rc::Rc};
/// `child` drawn `offset` away from where it is laid out, at `opacity`.
pub fn shifted(child: impl IntoElement, offset: Point<Pixels>, opacity: f32) -> Shifted {
    Shifted {
        child: child.into_any_element(),
        offset,
        opacity,
        viewport: None,
        motion: None,
    }
}

pub struct Shifted {
    child: AnyElement,
    offset: Point<Pixels>,
    opacity: f32,
    viewport: Option<Rc<Cell<Bounds<Pixels>>>>,
    motion: Option<usize>,
}

impl Shifted {
    /// Reports the move to the renderer under `id`, to be copied from frame
    /// to frame where it only moved (`Window::report_moving_region`).
    pub fn reports_motion(mut self, id: usize) -> Self {
        self.motion = Some(id);
        self
    }

    /// Share the stationary parent clip with a layer painted outside this subtree.
    pub fn within_viewport(mut self, viewport: Option<Rc<Cell<Bounds<Pixels>>>>) -> Self {
        self.viewport = viewport;
        self
    }
}

impl Element for Shifted {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(viewport) = &self.viewport {
            viewport.set(window.content_mask().bounds);
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(id) = self.motion
            && self.opacity >= 1.
        {
            let clip = self
                .viewport
                .as_ref()
                .map_or(bounds, |viewport| viewport.get());
            window.report_moving_region(id, clip, self.offset);
        }
        if self.offset == Point::default() && self.opacity >= 1. {
            self.child.paint(window, cx);
        } else {
            let mut paint = |window: &mut Window| {
                window.with_visual_transform(self.offset, self.opacity, |window| {
                    self.child.paint(window, cx)
                })
            };
            if let Some(viewport) = &self.viewport {
                window.with_visual_clip(viewport.get(), paint);
            } else {
                paint(window);
            }
        }
    }
}

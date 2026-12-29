//! Adapted from Reasonix-Desktop frontend/shift.rs (static subtree transform).
use gpui_kit::*;
pub(super) fn shifted(child: impl IntoElement, offset: Point<Pixels>, opacity: f32) -> Shifted {
    Shifted {
        child: child.into_any_element(),
        live: None,
        reorder: None,
        offset,
        opacity,
    }
}

pub(super) struct Shifted {
    child: AnyElement,
    reorder: Option<(ElementId, usize, bool)>,
    live: Option<LiveTransform>,
    offset: Point<Pixels>,
    opacity: f32,
}

impl Element for Shifted {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        self.reorder.as_ref().map(|t| t.0.clone())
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
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let (Some(id), Some((_, slot, vertical))) = (id, &self.reorder) {
            let pos = if *vertical {
                bounds.origin.y
            } else {
                bounds.origin.x
            };
            let enabled = super::motion::enabled(cx);
            let (delta, active) =
                window.with_element_state(id, |state: Option<super::flip::Placement>, _| {
                    let mut state = state.unwrap_or_default();
                    (state.offset(*slot, pos.into(), enabled), state)
                });
            if active {
                window.request_animation_frame();
            }
            if *vertical {
                self.offset.y = px(delta)
            } else {
                self.offset.x = px(delta)
            }
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(t) = self.live.as_ref() {
            window.with_live_transform(t, _bounds.center(), |window| self.child.paint(window, cx));
        } else if self.offset == Point::default() && self.opacity >= 1. {
            self.child.paint(window, cx);
        } else {
            window.with_visual_transform(self.offset, self.opacity, |window| {
                self.child.paint(window, cx)
            });
        }
    }
}

impl Shifted {
    pub(super) fn live(mut self, t: LiveTransform) -> Self {
        self.live = Some(t);
        self
    }
    pub(super) fn at(mut self, offset: Point<Pixels>, opacity: f32) -> Self {
        self.offset = offset;
        self.opacity = opacity;
        self
    }
}

pub(super) fn reorder(
    id: impl Into<ElementId>,
    slot: usize,
    vertical: bool,
    child: impl IntoElement,
) -> Shifted {
    let mut result = shifted(child, Point::default(), 1.);
    result.reorder = Some((id.into(), slot, vertical));
    result
}

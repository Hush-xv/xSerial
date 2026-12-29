//! Move the native blinking quad only after the textarea has published this frame's geometry.
use super::super::TextareaState;
use gpui_kit::{component::ActiveTheme, *};
use std::time::Instant;
pub(in crate::desktop::ui) struct Caret {
    pub child: AnyElement,
    pub editor: Entity<TextareaState>,
    pub fast: bool,
    pub scene: Option<super::Scene>,
}
struct Glide {
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
    scroll: Point<Pixels>,
    start: Instant,
    blink_at: Instant,
    bytes: usize,
    last_edit: Option<Instant>,
}
impl Glide {
    fn at(&self, now: Instant, fast: bool) -> (Bounds<Pixels>, bool) {
        let ms = now.duration_since(self.start).as_secs_f32() * 1000.;
        let mut b = self.to;
        let duration = if fast { 138. } else { 98. };
        let t = prism_core::motion::bezier(
            ms / duration,
            if fast {
                [0.22, 0.79, 0.2, 1.035]
            } else {
                [0.21, 0.73, 0.22, 1.]
            },
        );
        b.origin.x = self.from.origin.x + (self.to.origin.x - self.from.origin.x) * t;
        b.origin.y = self.from.origin.y + (self.to.origin.y - self.from.origin.y) * t;
        let h = prism_core::motion::bezier(ms / if fast { 100. } else { 90. }, [0., 0., 0.58, 1.]);
        b.size.height = self.from.size.height + (self.to.size.height - self.from.size.height) * h;
        (b, ms < duration && self.from != self.to)
    }
}
impl Element for Caret {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        Some(("prism-caret", self.editor.entity_id()).into())
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(w, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(w, cx);
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        let editor = self.editor.read(cx);
        let Some(g) = editor.prepaint_caret_geometry().filter(|_| {
            !cx.reduce_motion()
                && w.is_window_active()
                && editor.focus_handle(cx).is_focused(w)
                && (editor.selected_range().is_empty() || editor.is_composing())
        }) else {
            return self.child.paint(w, cx);
        };
        let now = Instant::now();
        let scale = w.scale_factor();
        let mut target = g.cursor_bounds();
        target.origin.x = (target.origin.x * scale).round() / scale;
        target.size.width = (target.size.width * scale).round().max(px(1.)) / scale;
        // GPUI matches the original quad exactly, before applying device rounding.
        let native = target;
        target.origin.y = (target.origin.y * scale).round() / scale;
        target.size.height = (target.size.height * scale).round() / scale;
        let scroll = g.scroll_offset();
        let bytes = editor.text().len();
        let edit = self.scene.as_ref().and_then(|scene| scene.last_edit(cx));
        let clip = editor.input_bounds();
        let composing = editor.is_composing();
        let (mut current, active, since, steady) =
            w.with_element_state(id.unwrap(), |old: Option<Glide>, _| {
                let mut glide = old.unwrap_or(Glide {
                    from: target,
                    to: target,
                    blink_at: now,
                    start: now,
                    bytes,
                    last_edit: None,
                    scroll,
                });
                if edit > glide.last_edit {
                    glide.last_edit = edit;
                }
                if glide.bytes != bytes || composing {
                    glide.bytes = bytes;
                    glide.last_edit = Some(now);
                }
                if let Some(at) = glide.last_edit {
                    glide.blink_at = glide.blink_at.max(at);
                }
                if glide.to != target || glide.scroll != scroll {
                    let snap = glide.scroll != scroll
                        || bytes == 0
                        || (target.origin.x - glide.to.origin.x).abs() > px(72.)
                        || (target.origin.y - glide.to.origin.y).abs() > target.size.height * 0.6;
                    // Retarget every move, but coalesce blink resets during key repeat.
                    let blink_at = if now.duration_since(glide.blink_at).as_millis() >= 60 {
                        now
                    } else {
                        glide.blink_at
                    };
                    glide = Glide {
                        blink_at,
                        from: if snap {
                            target
                        } else {
                            glide.at(now, self.fast).0
                        },
                        to: target,
                        start: now,
                        bytes,
                        last_edit: glide.last_edit,
                        scroll,
                    };
                }
                let (bounds, active) = glide.at(now, self.fast);
                // Resume the blink at phase zero after the solid typing interval.
                let steady_until = glide
                    .last_edit
                    .map(|at| at + std::time::Duration::from_millis(420))
                    .unwrap_or(glide.blink_at)
                    .max(glide.blink_at + std::time::Duration::from_millis(220));
                let since = now.saturating_duration_since(steady_until).as_secs_f32();
                let steady = steady_until.saturating_duration_since(now).as_secs_f32();
                ((bounds, active, since, steady), glide)
            });
        let typing = steady > 0.;
        if active {
            w.request_animation_frame();
        } else {
            let view = w.current_view();
            let period = w.refresh_interval(cx).map_or(1. / 60., |v| v.as_secs_f32());
            // Do not animate the flat sections of the blink curve.
            let phase = (since / 1.16).fract();
            let wait = if typing {
                steady
            } else if phase < 0.32 {
                (0.32 - phase) * 1.16
            } else if (0.58..0.74).contains(&phase) {
                (0.74 - phase) * 1.16
            } else {
                1. / 24.
            };
            let n = (wait / period).round().clamp(1., 90.) as u8;
            w.on_next_frame_after_vblanks(n, move |w, _| w.request_isolated_view_redraw(view));
        }
        current.origin.x = (current.origin.x * scale).round() / scale;
        current.origin.y = (current.origin.y * scale).round() / scale;
        // Native selection and IME geometry remain intact. Suppress only the
        // matching blinking quad, then draw the continuous opacity envelope.
        current.size.width = (px(1.5) * scale).round().max(px(1.)) / scale;

        let hidden = Bounds::new(current.origin, size(px(0.), px(0.)));
        w.with_caret_paint(native, hidden, cx.theme().caret.into(), |w| {
            self.child.paint(w, cx)
        });
        let t = (since / 1.16).fract();
        let dim = if typing {
            0.
        } else if t < 0.58 {
            ((t - 0.32) / 0.26).clamp(0., 1.)
        } else {
            ((1. - t) / 0.26).clamp(0., 1.)
        };
        let opacity = 1. - 0.88 * prism_core::motion::bezier(dim, [0.42, 0., 0.58, 1.]);
        let mut color = cx.theme().primary;
        if typing {
            color = color.blend(cx.theme().foreground.opacity(0.12));
        }
        w.with_content_mask(Some(ContentMask { bounds: clip }), |w| {
            w.paint_quad(fill(current, color.opacity(opacity)))
        });
    }
}

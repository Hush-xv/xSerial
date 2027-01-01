//! How a dialog comes and goes. It grows from 96 % to its size while fading in
//! (the scale over 250 ms, the fade over the first 83 ms, as a Windows 11
//! dialog opens), and leaves by receding to 96 % while fading out over 100 ms.
//! The surface carries the pose as a live transform about its centre
//! (`Styled::live_transform`), so its shadow, background and content scale
//! and fade as one; at rest it carries none and draws on whole pixels.
use super::theme;
use gpui_kit::LiveTransformValue;
use std::time::Duration;

/// The size the dialog grows from and recedes to.
const SMALL: f32 = 0.96;
const ENTER_SCALE: Duration = Duration::from_millis(250);
const ENTER_FADE: Duration = Duration::from_millis(83);
const EXIT_SCALE: Duration = Duration::from_millis(167);
const EXIT_FADE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug)]
pub(super) struct Pose {
    pub value: LiveTransformValue,
    /// Fully in and not leaving: the surface needs no transform.
    pub settled: bool,
    /// Faded out: the dialog can close.
    pub gone: bool,
}

/// WinUI's `ControlFastOutSlowInKeySpline` (0, 0, 0, 1): most of the change
/// at the start, settling exactly on 1.
fn settle(t: f32) -> f32 {
    if t >= 1. {
        1.
    } else {
        theme::bezier(0., 0., 0., 1., t)
    }
}

fn fraction(elapsed: Duration, length: Duration) -> f32 {
    (elapsed.as_secs_f32() / length.as_secs_f32()).clamp(0., 1.)
}

fn pose(from: LiveTransformValue, elapsed: Duration, leaving: bool) -> Pose {
    let (zoom, alpha, scale_time, fade_time) = if leaving {
        (SMALL, 0., EXIT_SCALE, EXIT_FADE)
    } else {
        (1., 1., ENTER_SCALE, ENTER_FADE)
    };
    let scale = from.scale_x + (zoom - from.scale_x) * settle(fraction(elapsed, scale_time));
    let opacity = from.opacity + (alpha - from.opacity) * fraction(elapsed, fade_time);
    Pose {
        value: LiveTransformValue::zoom(scale, opacity),
        settled: !leaving && elapsed >= scale_time,
        gone: leaving && elapsed >= fade_time,
    }
}

use super::*;
struct State<T> {
    last: Option<T>,
    start: Instant,
    from: LiveTransformValue,
    leaving: bool,
}
/// Retain only the dialog draft for its final frames. Release business state
/// immediately, and shield the retiring surface from further clicks.
pub(super) fn layer<C: 'static, T: Clone + 'static>(
    key: &'static str,
    current: Option<&T>,
    w: &mut Window,
    cx: &mut Context<C>,
    draw: impl FnOnce(&T, &Context<C>) -> Div,
) -> Option<AnyElement> {
    let now = Instant::now();
    let state = w.use_keyed_state(key, cx, |_, _| State::<T> {
        last: None,
        start: now,
        from: LiveTransformValue::zoom(SMALL, 0.),
        leaving: false,
    });
    if current.is_none() && state.read(cx).last.is_none() {
        return None;
    }
    let enabled = motion::enabled(cx);
    let (draft, frame) = state.update(cx, |s, _| {
        let leaving = current.is_none();
        if s.last.is_none() || s.leaving != leaving {
            // Sample both channels on every reversal, including reopen during dismissal.
            s.from = if s.last.is_none() {
                LiveTransformValue::zoom(SMALL, 0.)
            } else {
                pose(s.from, now.duration_since(s.start), s.leaving).value
            };
            s.leaving = leaving;
            s.start = now;
        }
        if let Some(value) = current {
            s.last = Some(value.clone());
        }
        if !enabled {
            s.from = LiveTransformValue::default();
        }
        let frame = pose(s.from, now.duration_since(s.start), leaving);
        if frame.gone || (!enabled && current.is_none()) {
            s.last = None;
        }
        (s.last.clone(), frame)
    });
    let body = draw(&draft?, cx);
    if !enabled || frame.settled {
        return Some(body.into_any_element());
    }
    w.request_animation_frame();
    let child = shift::shifted(body, Point::default(), 1.).live(LiveTransform::new(frame.value));
    Some(
        div()
            .absolute()
            .inset_0()
            .child(child)
            .when(current.is_none(), |d| {
                d.child(div().absolute().inset_0().occlude())
            })
            .into_any_element(),
    )
}

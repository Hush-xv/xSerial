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

/// The surface `entered` after its first visible frame and, while it leaves,
/// `left` after it began to. A dialog closed while still coming in recedes
/// from where its entrance had got to.
pub(super) fn pose(entered: Duration, left: Option<Duration>) -> Pose {
    let entered = entered.saturating_sub(left.unwrap_or_default());
    let mut scale = 1. - (1. - SMALL) * (1. - settle(fraction(entered, ENTER_SCALE)));
    let mut opacity = fraction(entered, ENTER_FADE);
    let mut settled = entered >= ENTER_SCALE;
    let mut gone = false;
    if let Some(left) = left {
        scale -= (scale - SMALL) * settle(fraction(left, EXIT_SCALE));
        opacity *= 1. - fraction(left, EXIT_FADE);
        settled = false;
        gone = left >= EXIT_FADE;
    }
    Pose {
        value: LiveTransformValue::zoom(scale, opacity),
        settled,
        gone,
    }
}

use super::*;
struct State<T> {
    last: Option<T>,
    start: Instant,
    leaving: Option<Instant>,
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
        leaving: None,
    });
    if current.is_none() && state.read(cx).last.is_none() {
        return None;
    }
    let enabled = motion::enabled(cx);
    let (draft, frame) = state.update(cx, |s, _| {
        if let Some(value) = current {
            if s.last.is_none() || s.leaving.take().is_some() {
                s.start = now
            }
            s.leaving = None;
            s.last = Some(value.clone());
        } else if s.last.is_some() {
            s.leaving.get_or_insert(now);
        }
        let frame = pose(
            now.duration_since(s.start),
            s.leaving.map(|t| now.duration_since(t)),
        );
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

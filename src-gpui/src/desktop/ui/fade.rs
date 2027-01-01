//! Reasonix-Desktop `frontend/fade.rs` cross-fade primitive adapted for xSerial.
//!
//! Drives complementary opacity transforms (`transform` + `under`) over
//! `LiveTransform` without re-laying-out the faded surfaces.
use super::live_motion::LiveMotions;
use super::{motion, shift, theme};
use gpui_kit::*;
use std::time::{Duration, Instant};

pub(super) fn faded(opacity: f32) -> LiveTransformValue {
    LiveTransformValue {
        opacity: opacity.clamp(0., 1.),
        ..LiveTransformValue::default()
    }
}

/// Opacity pair for an overlaying pane and the content revealed behind it.
pub(super) struct Fade {
    key: &'static str,
    transform: LiveTransform,
    under: LiveTransform,
}

impl Fade {
    pub(super) fn new(key: &'static str) -> Self {
        Self {
            key,
            transform: LiveTransform::default(),
            under: LiveTransform::new(faded(0.)),
        }
    }

    pub(super) fn opacity(&self) -> f32 {
        self.transform.get().opacity
    }

    pub(super) fn transform(&self) -> LiveTransform {
        self.transform.clone()
    }

    pub(super) fn under(&self) -> LiveTransform {
        self.under.clone()
    }

    #[cfg(test)]
    pub(super) fn set(&self, opacity: f32) {
        let opacity = opacity.clamp(0., 1.);
        self.transform.set(faded(opacity));
        self.under.set(faded(1. - opacity));
    }

    pub(super) fn start(
        &self,
        (from, to): (f32, f32),
        duration: Duration,
        curve: fn(f32) -> f32,
        motions: &LiveMotions,
        done: impl FnOnce(&mut gpui_kit::App) + 'static,
    ) {
        let (transform, under) = (self.transform.clone(), self.under.clone());
        motions.start(
            self.key,
            duration,
            move |elapsed| {
                let opacity = if elapsed >= duration || duration.is_zero() {
                    to
                } else {
                    from + (to - from) * curve(elapsed.as_secs_f32() / duration.as_secs_f32())
                };
                let opacity = opacity.clamp(0., 1.);
                transform.set(faded(opacity));
                under.set(faded(1. - opacity));
            },
            done,
        );
    }
}

struct Driver {
    fade: Fade,
    motions: LiveMotions,
    revision: Option<usize>,
    previous: Option<usize>,
}

impl Render for Driver {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.motions.tick(Instant::now(), cx);
        if self.motions.active() {
            w.request_isolated_animation_frame();
        }
        div().size_0()
    }
}

/// Smoothly fades a single low-frequency surface in when `revision` changes.
/// Disabled immediately under reduced motion.
pub(super) fn cross_fade(
    body: Div,
    key: &'static str,
    revision: usize,
    ms: u64,
    w: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if !motion::enabled(cx) {
        return body.into_any_element();
    }
    let driver = w.use_keyed_state(key, cx, |_, _| Driver {
        fade: Fade::new(key),
        motions: LiveMotions::default(),
        revision: None,
        previous: None,
    });
    let transform = driver.update(cx, |d, cx| {
        if d.revision != Some(revision) {
            let start_from = if d.revision.is_none() {
                0.72
            } else if d.motions.active() {
                d.fade.opacity()
            } else {
                0.65
            };
            d.revision = Some(revision);
            d.fade.start(
                (start_from, 1.0),
                Duration::from_millis(ms),
                theme::ease_enter,
                &d.motions,
                |_| {},
            );
            cx.notify();
        }
        d.fade.transform()
    });
    let tick = driver.cached(StyleRefinement::default().size(px(1.)));
    let body = body
        .relative()
        .child(div().absolute().top_0().left_0().size(px(1.)).child(tick));
    shift::shifted(body, Point::default(), 1.)
        .live(transform)
        .into_any_element()
}

/// State for an in-flight two-layer complementary cross-fade.
pub(super) struct PageTransition {
    transform: LiveTransform,
    under: LiveTransform,
    pub(super) previous: Option<usize>,
    tick: AnyElement,
}

/// Begins or advances a two-layer complementary cross-fade for `page` without
/// requiring callers to re-borrow their view entity inside a closure.
pub(super) fn begin_page_fade(
    key: &'static str,
    page: usize,
    ms: u64,
    w: &mut Window,
    cx: &mut App,
) -> Option<PageTransition> {
    if !motion::enabled(cx) {
        return None;
    }
    let driver = w.use_keyed_state(key, cx, |_, _| Driver {
        fade: Fade::new(key),
        motions: LiveMotions::default(),
        revision: None,
        previous: None,
    });
    let weak = driver.downgrade();
    let (transform, under, previous) = driver.update(cx, |d, cx| {
        if d.revision != Some(page) {
            let old = d.revision;
            let start_from = if old.is_none() {
                0.78
            } else if d.motions.active() && d.previous == Some(page) {
                // Reversing A → B → A swaps the two existing layers in place.
                1. - d.fade.opacity()
            } else {
                0.
            };
            d.previous = old;
            d.revision = Some(page);
            let done_driver = weak.clone();
            d.fade.start(
                (start_from, 1.0),
                Duration::from_millis(ms),
                theme::ease_enter,
                &d.motions,
                move |cx| {
                    let _ = done_driver.update(cx, |d, cx| {
                        if d.revision == Some(page) && !d.motions.active() {
                            d.previous = None;
                            cx.notify();
                        }
                    });
                },
            );
            cx.notify();
        }
        let active_prev = d.previous.filter(|_| d.motions.active());
        (d.fade.transform(), d.fade.under(), active_prev)
    });
    let tick = driver
        .cached(StyleRefinement::default().size(px(1.)))
        .into_any_element();
    Some(PageTransition {
        transform,
        under,
        previous,
        tick,
    })
}

/// Composes the outgoing (`under`, `1 -> 0`) and incoming (`transform`, `0 -> 1`)
/// layers for a two-layer complementary cross-fade. When `outgoing` is `None`,
/// only the active page is mounted.
pub(super) fn compose_page_fade(
    current: Div,
    outgoing: Option<Div>,
    transition: PageTransition,
) -> AnyElement {
    let current_layer =
        shift::shifted(current.size_full(), Point::default(), 1.).live(transition.transform);
    let mut host = div()
        .relative()
        .size_full()
        .flex()
        .flex_1()
        .min_h_0()
        .child(div().absolute().top_0().left_0().size(px(1.)).child(transition.tick));
    let has_outgoing = outgoing.is_some();
    if let Some(prev) = outgoing {
        let under_layer =
            shift::shifted(prev.size_full(), Point::default(), 1.).live(transition.under);
        host = host.child(div().absolute().inset_0().flex().child(under_layer));
    }
    let mut incoming = div().relative().size_full().flex();
    if has_outgoing {
        incoming = incoming.occlude();
    }
    host.child(incoming.child(current_layer))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Fade, theme};

    #[test]
    fn ease_enter_is_monotonic_between_zero_and_one() {
        assert!(theme::ease_enter(0.).abs() < 1e-4);
        assert!((theme::ease_enter(1.) - 1.).abs() < 1e-4);
        let mut prev = 0f32;
        for step in 1..=20 {
            let v = theme::ease_enter(step as f32 / 20.);
            assert!(v >= prev - 1e-4);
            prev = v;
        }
    }

    #[test]
    fn fade_keeps_complementary_opacities_clamped() {
        let fade = Fade::new("details");
        fade.set(0.35);
        assert!((fade.opacity() - 0.35).abs() < 1e-5);
        assert!((fade.under().get().opacity - 0.65).abs() < 1e-5);
        fade.set(2.0);
        assert_eq!(fade.opacity(), 1.0);
        assert_eq!(fade.under().get().opacity, 0.0);
    }
}

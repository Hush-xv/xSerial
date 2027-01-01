//! Window-local frame driver backed by `argus_gpui_kit::motion::LiveMotions`.
use super::*;
pub(super) use argus_gpui_kit::motion::LiveMotions;

struct Driver {
    transform: LiveTransform,
    motions: LiveMotions,
    target: Option<usize>,
}
impl Render for Driver {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.motions.tick(Instant::now(), cx);
        if self.motions.active() {
            w.request_isolated_animation_frame()
        }
        div().size_0()
    }
}

pub(super) fn enter(
    body: Div,
    key: &'static str,
    index: usize,
    offset: Point<Pixels>,
    ms: u64,
    w: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if !motion::enabled(cx) {
        return body.into_any_element();
    }
    let driver = w.use_keyed_state(key, cx, |_, _| Driver {
        transform: LiveTransform::new(Default::default()),
        motions: Default::default(),
        target: None,
    });
    let transform = driver.update(cx, |d, cx| {
        // The drawer already owns the first entrance. Only animate a change
        // of content inside a mounted drawer.
        if d.target.replace(index).is_some_and(|old| old != index) {
            let from = d.transform.get();
            let offset = if d.motions.active() {
                from.offset
            } else {
                offset
            };
            let opacity = if d.motions.active() {
                from.opacity
            } else {
                0.78
            };
            let t = d.transform.clone();
            let duration = Duration::from_millis(ms);
            d.motions.start(
                key,
                duration,
                move |at| {
                    let left = (1. - at.as_secs_f32() / duration.as_secs_f32()).powi(3);
                    t.set(LiveTransformValue {
                        offset: point(offset.x * left, offset.y * left),
                        opacity: 1. - (1. - opacity) * left,
                        ..Default::default()
                    });
                },
                |_| {},
            );
            // A settled tick view can be replayed from cache. Wake it once
            // on retarget, then let the isolated animation drive itself.
            cx.notify();
        }
        d.transform.clone()
    });
    let tick = driver.cached(StyleRefinement::default().size(px(1.)));
    let body = body
        .relative()
        .child(div().absolute().top_0().left_0().size(px(1.)).child(tick));
    shift::shifted(body, Point::default(), 1.)
        .live(transform)
        .into_any_element()
}

/// A paint-only recoil. The original button still owns its hit box and click.
pub(super) fn press(
    key: &'static str,
    button: Button,
    enabled: bool,
    w: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if !enabled || !motion::prism_motion() || settings::optics().pace != 2 || cx.reduce_motion() {
        return button.into_any_element();
    }
    let driver = w.use_keyed_state(key, cx, |_, _| Driver {
        transform: LiveTransform::default(),
        motions: Default::default(),
        target: None,
    });
    let transform = driver.read(cx).transform.clone();
    let weak = driver.downgrade();
    let input = canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let weak = weak.clone();
            w.on_mouse_event(move |e: &gpui_kit::gpui::MouseDownEvent, phase, w, cx| {
                if phase != gpui_kit::gpui::DispatchPhase::Capture
                    || e.button != gpui_kit::gpui::MouseButton::Left
                    || !b.contains(&e.position)
                    || menus::active(w, cx)
                    || !w.is_window_active()
                {
                    return;
                }
                let _ = weak.update(cx, |d, cx| {
                    let live = d.transform.clone();
                    let start = live.get().scale_x;
                    d.motions.start(
                        key,
                        Duration::from_millis(280),
                        move |dt| {
                            let u = prism_core::motion::bezier(
                                dt.as_secs_f32() / 0.28,
                                [0., 0., 0.58, 1.],
                            );
                            let scale = if u < 0.5 {
                                start + (0.93 - start) * (2. * u)
                            } else {
                                0.93 + 0.07 * (2. * u - 1.)
                            };
                            live.set(LiveTransformValue::zoom(scale, 1.));
                        },
                        |_| {},
                    );
                    cx.notify();
                });
            });
        },
    )
    .absolute()
    .inset_0();
    let tick = driver.cached(StyleRefinement::default().size(px(1.)));
    let body = button
        .child(input)
        .child(div().absolute().size(px(1.)).child(tick));
    shift::shifted(body, Point::default(), 1.)
        .live(transform)
        .into_any_element()
}

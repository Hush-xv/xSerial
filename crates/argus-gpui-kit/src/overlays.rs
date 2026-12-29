//! Visual building blocks for host-managed overlays.
use crate::{controls::Controls, foundation as theme, visual};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::time::Duration;
pub mod presence {
    //! How a dialog comes and goes. It grows from 96 % to its size while fading in
    //! (the scale over 250 ms, the fade over the first 83 ms, as a Windows 11
    //! dialog opens), and leaves by receding to 96 % while fading out over 100 ms.
    //! The surface carries the pose as a live transform about its centre
    //! (`Styled::live_transform`), so its shadow, background and content scale
    //! and fade as one; at rest it carries none and draws on whole pixels.
    use crate::foundation as theme;
    use gpui_kit::LiveTransformValue;
    use std::time::Duration;

    /// The size the dialog grows from and recedes to.
    const SMALL: f32 = 0.96;
    const ENTER_SCALE: Duration = Duration::from_millis(250);
    const ENTER_FADE: Duration = Duration::from_millis(83);
    const EXIT_SCALE: Duration = Duration::from_millis(167);
    const EXIT_FADE: Duration = Duration::from_millis(100);

    #[derive(Clone, Copy, Debug)]
    pub struct Pose {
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
    pub fn pose(entered: Duration, left: Option<Duration>) -> Pose {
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

    #[cfg(test)]
    mod tests {
        use super::{EXIT_FADE, pose};
        use std::time::Duration;

        fn ms(value: u64) -> Duration {
            Duration::from_millis(value)
        }

        #[test]
        fn entrance_grows_in_and_settles_untransformed() {
            let first = pose(ms(0), None).value;
            assert!((first.scale_x - 0.96).abs() < 1e-6 && first.opacity == 0.);
            let faded_in = pose(ms(83), None);
            assert_eq!(faded_in.value.opacity, 1.);
            assert!(
                faded_in.value.scale_x > 0.98 && faded_in.value.scale_x < 1. && !faded_in.settled
            );
            let rest = pose(ms(250), None);
            assert!(rest.settled && rest.value.is_identity());
        }

        #[test]
        fn exit_recedes_and_fades_out() {
            let start = pose(ms(1000), Some(ms(0)));
            assert!(start.value.is_identity() && !start.settled && !start.gone);
            let half = pose(ms(1050), Some(ms(50)));
            assert!((half.value.opacity - 0.5).abs() < 1e-6);
            assert!(half.value.scale_x < 0.98 && half.value.scale_x > 0.96);
            let end = pose(ms(1100), Some(EXIT_FADE));
            assert!(end.gone && end.value.opacity == 0.);
        }

        #[test]
        fn never_grows_past_its_size() {
            for entered in (0..400).step_by(7) {
                for left in [None, Some(0), Some(40), Some(90), Some(200)] {
                    let value = pose(ms(entered), left.map(ms)).value;
                    assert!(value.scale_x <= 1. && value.scale_x >= 0.96 - 1e-6);
                    assert!((0. ..=1.).contains(&value.opacity));
                }
            }
        }

        #[test]
        fn closing_during_the_entrance_starts_from_where_it_was() {
            for close in [8, 40, 120] {
                let mut previous = pose(ms(close), None).value;
                assert_eq!(pose(ms(close), Some(ms(0))).value, previous);
                for left in 1..=100 {
                    let next = pose(ms(close + left), Some(ms(left))).value;
                    assert!(next.opacity <= previous.opacity && next.scale_x <= previous.scale_x);
                    previous = next;
                }
            }
        }
    }
}
pub fn dialog_title(style: Controls, family: SharedString, title: impl Into<SharedString>) -> Div {
    div()
        .font_family(family)
        .text_size((style.font)(20.))
        .font_weight(theme::LABEL_WEIGHT)
        .text_color(style.colors.ink)
        .child(title.into())
}
pub fn dialog_footer(p: theme::Colors) -> Div {
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .px(px(24.))
        .py(px(16.))
        .border_t_1()
        .border_color(p.stroke)
        .bg(p.layer)
        .rounded_b(px(8.))
}
pub fn progress_bar(p: theme::Colors, value: Option<f32>) -> AnyElement {
    let track = div()
        .relative()
        .w_full()
        .h(px(3.))
        .rounded(px(2.))
        .overflow_hidden()
        .bg(p.accent.opacity(0.16));
    match value {
        Some(value) => track
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(value.clamp(0., 1.)))
                    .rounded(px(2.))
                    .bg(p.accent),
            )
            .into_any_element(),
        None => track
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(relative(0.4))
                    .rounded(px(2.))
                    .bg(p.accent)
                    .with_animation(
                        "progress-sweep",
                        Animation::new(Duration::from_millis(1400))
                            .repeat()
                            .with_easing(theme::ease_move),
                        |bar, delta| bar.left(relative(-0.4 + 1.4 * delta)),
                    ),
            )
            .into_any_element(),
    }
}
pub fn toast(style: Controls, id: u64, entered: f32, left: f32) -> Stateful<Div> {
    let p = style.colors;
    div()
        .id(("toast", id))
        .occlude()
        .relative()
        .top(px((1. - entered) * 16.))
        .left(px(left * 24.))
        .opacity(entered * (1. - left))
        .flex()
        .items_start()
        .gap(px(10.))
        .pl(px(12.))
        .pr(px(8.))
        .py(px(10.))
        .border_1()
        .border_color(p.stroke_strong)
        .rounded(px(8.))
        // Toasts omit drop shadows and separate via border + opaque surface.
        .bg(visual::solid(p.flyout))
        .text_color(p.ink)
        .text_size((style.font)(13.))
}
pub fn toast_body(p: theme::Colors, title: Option<String>, text: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .map(|d| match title {
            Some(title) => d
                .child(div().font_weight(theme::LABEL_WEIGHT).child(title))
                .child(
                    div()
                        .mt(px(3.))
                        .line_height(relative(1.5))
                        .text_color(p.muted)
                        .child(text),
                ),
            None => d.child(text),
        })
}
pub fn menu_surface(
    surface: Stateful<Div>,
    style: Controls,
    width: Pixels,
    opacity: f32,
) -> Stateful<Div> {
    let p = style.colors;
    surface
        .w(width)
        .flex()
        .flex_col()
        .border_1()
        .border_color(p.stroke_strong)
        .rounded(px(8.))
        // Opaque menu faces stay readable over the page without a shadow.
        .bg(visual::solid(p.flyout))
        .opacity(opacity)
        .text_size((style.font)(13.))
        .line_height(relative(1.4))
        .whitespace_nowrap()
}
pub fn menu_separator(index: usize, inset: f32, stroke: Hsla) -> Stateful<Div> {
    div()
        .id(("menu-separator", index))
        .flex_shrink_0()
        .h(px(1.))
        .mx(px(-inset))
        .my(px(inset))
        .bg(stroke)
}
pub fn tooltip_text(
    tooltip: gpui_kit::component::tooltip::Tooltip,
    family: SharedString,
    fallbacks: FontFallbacks,
    size: Pixels,
) -> gpui_kit::component::tooltip::Tooltip {
    let mut tooltip = tooltip
        // Keep hover surfaces shadow-free: 904bc43 / 77251a2 avoid the
        // screen-only halo reported on NVIDIA composition over Mica.
        .shadow_none()
        .font_family(family)
        .font_features(theme::tabular())
        .text_size(size)
        .line_height(relative(4. / 3.));
    tooltip.text_style().font_fallbacks = Some(fallbacks);
    tooltip
}

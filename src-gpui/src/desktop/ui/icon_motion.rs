//! Short micro-motions on control icons (hover, icon swap, or programmatic
//! send trigger), backed by `argus_gpui_kit::icon_motion` pose math while
//! retaining xSerial's 280 ms Nudge pacing and Prism spring feel.
use super::*;
pub(super) use argus_gpui_kit::icon_motion::{Motion, Pose};
use std::cell::RefCell;
use std::collections::HashMap;

const REST: Pose = Pose {
    scale: (1., 1.),
    turn: 0.,
    shift: (0., 0.),
    alpha: 1.,
};

fn motion_of(name: &str) -> Motion {
    match name {
        "SettingsIcon" => Motion::Spin(-60.),
        "CrosshairIcon" => Motion::Spin(90.),
        "RefreshIcon" | "RestartIcon" => Motion::Spin(-360.),
        "ResetIcon" => Motion::Spin(360.),
        "HistoryIcon" | "DataIcon" => Motion::Swing(-40.),
        "ThemeIcon" => Motion::Swing(180.),
        "PinIcon" | "PinFilledIcon" | "UnpinIcon" => Motion::Swing(-18.),
        "TimerIcon" | "SparkleIcon" | "MotionIcon" => Motion::Swing(18.),
        "ServicesIcon" => Motion::Swing(12.),
        "TrashIcon" => Motion::Swing(-10.),
        "UpdateIcon" | "DownloadIcon" | "TrayIcon" | "SortDescendingIcon" | "ChevronDown" => {
            Motion::Nudge(0., 2.)
        }
        "UploadIcon" | "SortAscendingIcon" | "ChevronUp" | "TransferIcon" => Motion::Nudge(0., -2.),
        "ExternalIcon" | "ExternalLinkIcon" => Motion::Nudge(1.5, -1.5),
        "ChevronRight" | "GoToIcon" | "ArrowRightIcon"
            if gpui_kit::gpui::is_right_to_left_interface() =>
        {
            Motion::Nudge(-2., 0.)
        }
        "GoToIcon" | "ArrowRightIcon" | "LatestIcon" | "ChevronRight" | "RunTaskIcon" => {
            Motion::Nudge(2., 0.)
        }
        "SendIcon" => Motion::Nudge(3., -1.5),
        "KeyboardIcon" => Motion::Nudge(0., 1.),
        "EyeIcon" | "EyeOffIcon" => Motion::Blink,
        _ => Motion::Pop,
    }
}

fn duration(kind: Motion) -> Duration {
    match kind {
        Motion::Nudge(..) => Duration::from_millis(280),
        other => other.duration(),
    }
}

fn played(kind: Motion, since: Option<Instant>, now: Instant) -> Option<f32> {
    let t = now.saturating_duration_since(since?).as_secs_f32() / duration(kind).as_secs_f32();
    (t < 1.).then_some(t)
}

struct Play {
    plays: u64,
    since: Option<Instant>,
    name: &'static str,
    entered: bool,
}

thread_local! {
    static PLAYS: RefCell<HashMap<&'static str, Play>> = RefCell::new(HashMap::new());
}

/// Draws `glyph` with its micro-motion when animated, falling back to a plain
/// static icon at rest or when motion is disabled.
pub(super) fn moving_icon(
    control: &'static str,
    motion_name: &'static str,
    glyph: Icon,
    color: Hsla,
    cx: &App,
) -> AnyElement {
    let spring = motion::prism_motion();
    let still = !motion::enabled(cx);
    let (plays, entered, since) = PLAYS.with_borrow_mut(|all| {
        if all.len() > 256 && !all.contains_key(control) {
            all.clear();
        }
        let play = all.entry(control).or_insert_with(|| Play {
            plays: 0,
            since: None,
            name: motion_name,
            entered: false,
        });
        if play.name != motion_name {
            play.name = motion_name;
            if !still {
                play.plays += 1;
                play.since = Some(Instant::now());
                play.entered = true;
            }
        }
        (play.plays, play.entered, play.since)
    });
    let kind = if entered {
        Motion::Enter
    } else {
        motion_of(motion_name)
    };
    let now = Instant::now();
    let Some(since) = since.filter(|&at| !still && played(kind, Some(at), now).is_some()) else {
        return glyph.text_color(color).into_any_element();
    };
    glyph
        .text_color(color)
        .with_animation(
            ElementId::NamedInteger("icon-motion".into(), plays),
            Animation::new(duration(kind)),
            move |glyph, _| {
                let t = played(kind, Some(since), Instant::now()).unwrap_or(1.);
                let mut pose = kind.pose(t);
                if spring && t < 1. {
                    let k = prism_core::motion::Spring::Micro.response(t * 0.42);
                    let scale = 1. + 0.08 * (k - 1.) * (1. - t);
                    pose.scale.0 *= scale;
                    pose.scale.1 *= scale;
                }
                if pose == REST {
                    return glyph;
                }
                let glyph = glyph.transform(
                    Transformation::scale(size(pose.scale.0, pose.scale.1))
                        .with_rotation(radians(pose.turn))
                        .with_translation(point(px(pose.shift.0), px(pose.shift.1))),
                );
                if pose.alpha < 1. {
                    glyph.text_color(color.opacity(pose.alpha))
                } else {
                    glyph
                }
            },
        )
        .into_any_element()
}

/// Programmatically triggers an icon's micro-motion (e.g. on send click or Enter).
pub(in crate::desktop) fn trigger(control: &'static str, motion_name: &'static str, cx: &App) {
    if !motion::enabled(cx) {
        return;
    }
    PLAYS.with_borrow_mut(|all| {
        let play = all.entry(control).or_insert_with(|| Play {
            plays: 0,
            since: None,
            name: motion_name,
            entered: false,
        });
        play.name = motion_name;
        play.plays += 1;
        play.since = Some(Instant::now());
        play.entered = false;
    });
}

/// Hover trigger overlay for a `relative()` control using [`moving_icon`].
pub(super) fn probe(control: &'static str) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("icon-probe-{control}")))
        .absolute()
        .inset_0()
        .hover(|style| style)
        .on_hover(move |hovered, _, cx| {
            if *hovered && motion::enabled(cx) {
                PLAYS.with_borrow_mut(|all| {
                    if let Some(play) = all.get_mut(control) {
                        play.plays += 1;
                        play.since = Some(Instant::now());
                        play.entered = false;
                    }
                });
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{Motion, Pose, REST, duration, motion_of, played};
    use std::time::{Duration, Instant};

    #[test]
    fn a_play_runs_once_whenever_its_icon_is_drawn_again() {
        let since = Instant::now();
        let at = |ms: u64| since + Duration::from_millis(ms);
        let motion = Motion::Spin(-60.);
        assert_eq!(played(motion, None, at(0)), None);
        let t = played(motion, Some(since), at(210)).unwrap();
        assert!((t - 0.5).abs() < 1e-3, "{t}");
        assert_eq!(played(motion, Some(since), since + duration(motion)), None);
        assert_eq!(played(motion, Some(since), at(60_000)), None);
        assert_eq!(played(motion, Some(at(5)), since), Some(0.));
    }

    fn at_rest(pose: Pose) -> bool {
        (pose.scale.0 - 1.).abs() < 1e-4
            && (pose.scale.1 - 1.).abs() < 1e-4
            && pose.turn.abs() < 1e-4
            && pose.shift.0.abs() < 1e-4
            && pose.shift.1.abs() < 1e-4
            && pose.alpha > 0.9999
    }

    const ALL: [Motion; 8] = [
        Motion::Spin(-60.),
        Motion::Spin(360.),
        Motion::Swing(-18.),
        Motion::Nudge(2., 0.),
        Motion::Nudge(1.5, -1.5),
        Motion::Pop,
        Motion::Blink,
        Motion::Enter,
    ];

    #[test]
    fn every_motion_ends_on_the_icon_at_rest() {
        for motion in ALL {
            assert_eq!(motion.pose(1.), REST, "{motion:?}");
            assert_eq!(motion.pose(1.5), REST, "{motion:?}");
            assert!(duration(motion).as_millis() <= 700, "{motion:?}");
            let last = motion.pose(0.995);
            assert!((last.scale.0 - 1.).abs() < 0.02, "{motion:?}");
            assert!((last.scale.1 - 1.).abs() < 0.02, "{motion:?}");
            assert!(last.turn.abs() < 0.03, "{motion:?}");
            assert!(
                last.shift.0.abs() < 0.1 && last.shift.1.abs() < 0.1,
                "{motion:?}"
            );
            assert!(last.alpha > 0.99, "{motion:?}");
        }
    }

    #[test]
    fn motions_that_go_and_return_start_at_rest_too() {
        for motion in [
            Motion::Swing(-18.),
            Motion::Nudge(2., 0.),
            Motion::Pop,
            Motion::Blink,
        ] {
            assert!(at_rest(motion.pose(0.)), "{motion:?}");
        }
        let far = (0..=100)
            .map(|step| Motion::Nudge(2., -1.).pose(step as f32 / 100.).shift)
            .fold((0f32, 0f32), |far, at| (far.0.max(at.0), far.1.min(at.1)));
        assert!(far.0 > 1.9 && far.0 <= 2.);
        assert!(far.1 < -0.95 && far.1 >= -1.);
    }

    #[test]
    fn a_spin_starts_on_a_symmetry_of_the_icon_and_turns_one_way() {
        let start = Motion::Spin(-60.).pose(0.).turn;
        assert!((start + std::f32::consts::FRAC_PI_3).abs() < 1e-4);
        let mut last = start;
        for step in 1..=100 {
            let turn = Motion::Spin(-60.).pose(step as f32 / 100.).turn;
            assert!(turn >= last - 1e-4);
            last = turn;
        }
        assert!(Motion::Spin(360.).pose(0.).turn > 6.2);
    }

    #[test]
    fn icons_get_the_motion_their_shape_asks_for() {
        assert_eq!(motion_of("SettingsIcon"), Motion::Spin(-60.));
        assert_eq!(motion_of("CrosshairIcon"), Motion::Spin(90.));
        assert_eq!(motion_of("RestartIcon"), motion_of("RefreshIcon"));
        assert_eq!(motion_of("EyeOffIcon"), Motion::Blink);
        assert_eq!(motion_of("UpdateIcon"), Motion::Nudge(0., 2.));
        assert_eq!(motion_of("SendIcon"), Motion::Nudge(3., -1.5));
        assert_eq!(motion_of("NoSuchIcon"), Motion::Pop);
        let coming = Motion::Enter.pose(0.);
        assert!(coming.scale.0 < 0.7 && coming.alpha < 0.1);
    }
}

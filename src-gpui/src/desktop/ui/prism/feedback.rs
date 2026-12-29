//! One title bar indicator. Its clock never subscribes to log updates.
use super::{Palette, Task};
use gpui_kit::gpui::{BoxShadow, hsla, linear_color_stop, linear_gradient, point};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::{Duration, Instant};
pub(in crate::desktop::ui) fn badge(
    kind: usize,
    winter: bool,
    p: Palette,
) -> std::sync::Arc<gpui_kit::gpui::RenderImage> {
    use gpui_kit::gpui::RenderImage;
    use std::sync::Arc;
    thread_local! {
        static BADGES:[std::cell::OnceCell<Arc<RenderImage>>;16]=[const {std::cell::OnceCell::new()};16];
    }
    let idx = kind - 1 + 4 * (winter as usize) + 8 * (p.dark as usize);
    let image = BADGES.with(|badges| {
        badges[idx]
            .get_or_init(|| {
                let data = super::companion::Pet::badge(kind, winter, p.dark);
                Arc::new(RenderImage::new(vec![image::Frame::new(data)]))
            })
            .clone()
    });
    image
}
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum End {
    Stopped,
    Success,
    Failed,
}
impl Task {
    // A replaced operation has no confirmed result. Resolve simultaneous endings
    // once so the chip, light sweep and actors observe the same transition.
    pub(super) fn ending(self, prev: Self) -> Option<(usize, End)> {
        self.0
            .into_iter()
            .enumerate()
            .filter_map(|(i, (epoch, running, ok))| {
                let (old, was_running, _) = prev.0[i];
                if !was_running || running || epoch != old {
                    return None;
                }
                Some((
                    i,
                    // Trice can finish successfully with its non-error flag still set.
                    if ok {
                        End::Success
                    } else if self.1[i] {
                        End::Stopped
                    } else {
                        End::Failed
                    },
                ))
            })
            .max_by_key(|&(_, end)| end)
    }
}
pub(in crate::desktop::ui) struct Chip {
    avatar: Option<(usize, bool)>,
    shift: f32,
    preview: bool,
    width: f32,
    motion: bool,
    task: Task,
    // Published by the toolbar on its existing recording tick, independent of animation fps.
    recording: std::cell::Cell<u64>,
    since: [Option<Instant>; 5],
    outcome: Option<(usize, End, Instant, Duration)>,
    scheduled: bool,
}
impl Chip {
    pub(in crate::desktop::ui) fn recording_tick(&self, seconds: u64) -> bool {
        self.recording.set(seconds);
        self.shows_recording()
    }
    fn shows_recording(&self) -> bool {
        self.width >= 154. && self.since.iter().position(Option::is_some) == Some(3)
    }
}
pub(in crate::desktop::ui) fn indicator(
    owner: EntityId,
    task: Task,

    o: super::Optics,
    preview: bool,
    recording_seconds: u64,
    w: &mut Window,
    cx: &mut App,
) -> (Entity<Chip>, bool) {
    let motion = o.mode == 2 && o.moving();
    let worker = super::bond::worker(o.team());
    let avatar = (worker != 0 && o.pet_workbench).then(|| (worker, o.wears(worker)));
    let view = w.use_keyed_state(("prism-task-indicator", owner), cx, |_, _| Chip {
        avatar,
        shift: 0.,
        preview,
        width: 0.,
        motion,
        task: Task::default(),
        recording: std::cell::Cell::new(recording_seconds),
        since: [None; 5],
        outcome: None,
        scheduled: false,
    });
    let prev = view.read(cx);
    let changed = prev.task != task;
    if prev.avatar != avatar || prev.motion != motion || changed {
        view.update(cx, |s, cx| {
            let now = Instant::now();
            s.avatar = avatar;
            let real = !preview;
            s.motion = motion;
            let ending = task.ending(s.task);
            if task.0.iter().any(|slot| slot.1) {
                s.outcome = None;
            }
            for (i, (epoch, active, _)) in task.0.iter().copied().enumerate() {
                if active {
                    if s.since[i].is_none() || s.task.0[i].0 != epoch {
                        if i == 3 {
                            s.recording.set(recording_seconds);
                        }
                        s.since[i] = Some(if i == 3 {
                            now.checked_sub(Duration::from_secs(recording_seconds))
                                .unwrap_or(now)
                        } else {
                            now
                        });
                        if real
                            && o.pet_react
                            && !s.task.0.iter().any(|slot| slot.1)
                            && task.0.iter().position(|slot| slot.1) == Some(i)
                        {
                            super::bond::reward([worker, 0, 0, 0], super::bond::Event::Start, cx);
                        }
                    }
                } else if let Some(at) = s.since[i].take()
                    && let Some((ended, result)) = ending
                    && i == ended
                {
                    if real
                        && result == End::Success
                        && o.pet_react
                        && !task.0.iter().any(|slot| slot.1)
                    {
                        super::bond::reward(o.team(), super::bond::Event::Done, cx);
                    }
                    s.outcome = Some((i, result, now, now.duration_since(at)));
                }
            }
            s.task = task;
            cx.notify();
        });
    }
    (view, changed)
}
// Measure the gap left by actual tab labels and caption controls. Never displace them.
pub(in crate::desktop::ui) fn slot(view: Entity<Chip>) -> Div {
    let weak = view.downgrade();
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| (),
                move |b, _, w, cx| {
                    let width = f32::from(b.size.width);
                    let _ = weak.update(cx, |s, cx| {
                        let room = ((width - 264.) * 0.5).max(0.);
                        let center = f32::from(w.viewport_size().width) * 0.5
                            - f32::from(b.origin.x)
                            - width * 0.5;
                        let shift = if s.preview {
                            0.
                        } else {
                            center.clamp(-room, room)
                        };
                        if (s.width - width).abs() > 0.5 || (s.shift - shift).abs() > 0.5 {
                            s.shift = shift;
                            let was_visible = s.shows_recording();
                            s.width = width;
                            if was_visible != s.shows_recording() {
                                w.refresh();
                            }
                            cx.notify();
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(view)
}
impl Render for Chip {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let entered;
        let english = super::super::settings::english();
        let mut fade_after = None;
        let (index, elapsed, signal, label, active) = if let Some((i, at)) = self
            .since
            .iter()
            .enumerate()
            .find_map(|(i, t)| t.map(|at| (i, at)))
        {
            entered = at.elapsed();
            (
                i,
                entered,
                p.accent,
                if english { "Running" } else { "进行中" },
                true,
            )
        } else if let Some((i, result, at, elapsed)) = self.outcome {
            let (label, signal, ms) = match result {
                End::Success => (if english { "✓ Done" } else { "✓ 已完成" }, p.rx, 2200),
                End::Failed => (if english { "! Failed" } else { "! 失败" }, p.bad, 2200),
                End::Stopped => (
                    if english {
                        "■ Stopped"
                    } else {
                        "■ 已停止"
                    },
                    p.sub,
                    810,
                ),
            };
            entered = at.elapsed();
            fade_after = Some(ms as f32);
            if entered.as_millis() >= ms + if self.motion { 180 } else { 0 } {
                self.outcome = None;
                return div().into_any_element();
            }
            (i, elapsed, signal, label, false)
        } else {
            return div().into_any_element();
        };
        let ms = entered.as_secs_f32() * 1000.;
        let moving = self.motion
            && !cx.reduce_motion()
            && super::super::settings::optics_motion()
            && w.is_window_active();
        let duration = if active { 330. } else { 180. };
        let appear = if moving {
            prism_core::motion::bezier((ms / duration).min(1.), [0.2, 0.85, 0.23, 1.1])
        } else {
            1.
        };
        let fade = if moving {
            fade_after.map_or(0., |end| ((ms - end) / 180.).clamp(0., 1.))
        } else {
            0.
        };
        let visible = w.is_visible();
        if !self.scheduled && visible {
            self.scheduled = true;
            let weak = cx.weak_entity();
            let frames =
                if moving && (ms < duration || fade_after.is_some_and(|end| ms >= end - 50.)) {
                    1
                } else if moving && active {
                    4
                } else if active {
                    30
                } else {
                    6
                };
            w.on_next_frame_after_vblanks(frames, move |w, cx| {
                let _ = weak.update(cx, |s, cx| {
                    s.scheduled = false;
                    if w.is_visible() {
                        cx.notify();
                    }
                });
            });
        }
        if self.width < 78. {
            return div().size_2().rounded_full().bg(signal).into_any_element();
        }
        let zoom = 1. - (if active { 0.14 } else { 0.025 }) * (1. - appear) - 0.04 * fade;
        let mut chip = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(if self.width >= 220. { 9. } else { 4. }))
            .px_2()
            .opacity((1. - fade) * if active { appear.clamp(0., 1.) } else { 1. })
            .relative()
            .left(px(self.shift))
            .top(px(-3. * fade - if active { 6. * (1. - appear) } else { 0. }))
            .h(px(32.))
            .paint_transform(LiveTransformValue::zoom(zoom, 1.))
            .rounded_full()
            .bg(linear_gradient(
                112.,
                linear_color_stop(p.panel.blend(signal.opacity(0.12)), 0.),
                linear_color_stop(p.panel, 0.7),
            ))
            .shadow(vec![
                BoxShadow {
                    inset: true,
                    color: hsla(0., 0., 1., 0.082),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(0.),
                    spread_radius: px(0.),
                },
                BoxShadow {
                    inset: false,
                    color: hsla(0., 0., 0., 0.33),
                    offset: point(px(0.), px(4.)),
                    blur_radius: px(13.),
                    spread_radius: px(-5.),
                },
            ])
            .border_1()
            .border_color(p.edge.blend(signal.opacity(0.34)))
            .text_size(px(12.))
            .text_color(p.ink);
        if let Some((kind, winter)) = self.avatar
            && self.width >= 288.
        {
            use gpui_kit::gpui::img;
            let image = badge(kind, winter, p);
            let hop = if moving && active {
                (ms * 0.005).sin().max(0.) * 2.
            } else {
                0.
            };
            chip = chip.child(img(image).relative().top(px(-hop)).size(px(16.)));
        }
        if active && self.width >= 128. {
            let mut bars = div().flex().items_center().gap(px(2.));
            for (i, h) in [7., 12., 14., 11., 6.].into_iter().enumerate() {
                let gain = if moving {
                    let t = ((elapsed.as_secs_f32() + [0.33, 0.78, 0., 0.48, 0.18][i]) / 0.94)
                        .rem_euclid(2.);
                    let t = t.min(2. - t);
                    let (a, b, u) = if t < 0.45 {
                        (0.4, 1., t / 0.45)
                    } else {
                        (1., 0.56, (t - 0.45) / 0.55)
                    };
                    a + (b - a) * prism_core::motion::bezier(u, [0.42, 0., 0.58, 1.])
                } else {
                    1.
                };
                bars = bars.child(div().w(px(2.)).h(px(h * gain)).rounded_full().bg(signal));
            }
            chip = chip.child(bars);
        }
        let t = if index == 3 && active && !self.preview {
            self.recording.get()
        } else {
            elapsed.as_secs()
        };
        chip.when(self.preview && self.width >= 156., |d| {
            d.child(if english { "Preview" } else { "预览" })
        })
        .when(
            self.width
                >= if self.preview {
                    310.
                } else if english {
                    255.
                } else {
                    226.
                },
            |d| {
                d.child(if english {
                    [
                        "File send",
                        "Export log",
                        "Trice parse",
                        "Recording",
                        "Auto send",
                    ][index]
                } else {
                    [
                        "文件发送",
                        "日志导出",
                        "Trice 重解析",
                        "日志录制",
                        "定时发送",
                    ][index]
                })
            },
        )
        .child(div().text_color(signal).child(label))
        .when(self.width >= if self.preview { 210. } else { 154. }, |d| {
            d.child(
                div()
                    .font(super::super::settings::current().face(true))
                    .border_l_1()
                    .border_color(p.edge)
                    .pl(px(9.))
                    .text_color(signal)
                    .child(format!("{}:{:02}", t / 60, t % 60)),
            )
        })
        .into_any_element()
    }
}

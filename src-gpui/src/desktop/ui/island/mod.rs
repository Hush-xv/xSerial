//! One window, one visible animation clock. Task ownership stays with Tab.
use super::*;
use gpui_kit::gpui::{FocusHandle, ScrollEvent, anchored, deferred, point};
use std::time::{Duration, Instant};
mod model;
#[cfg(test)]
mod tests;
use model::{Item, Kind, Model, Phase, Sample};

fn observe(model: &mut Model, t: &Tab, now: Instant, cx: &App) -> bool {
    let id = t.log.entity_id();
    let task = Console::tab_task(t, cx);
    let file = &t.opts.file;
    let sim = t.log.read(cx).sim();
    let mut dirty = false;
    let mut push = |kind, generation, phase, progress, count, seconds| {
        dirty |= model.observe(
            id,
            || t.target(),
            kind,
            Sample {
                generation,
                phase,
                progress,
                count,
                seconds,
            },
            now,
        );
    };
    let phase = |i: usize| {
        if task.0[i].1 {
            Phase::Running
        } else if task.0[i].2 {
            Phase::Done
        } else if task.1[i] {
            Phase::Stopped
        } else {
            Phase::Failed
        }
    };
    push(
        Kind::File,
        file.send_epoch,
        if file.running && file.stopping {
            Phase::Stopping
        } else {
            phase(0)
        },
        Some((1000. * file.progress().clamp(0., 1.)) as u16),
        file.len(),
        0,
    );
    push(Kind::Export, task.0[1].0, phase(1), None, 0, 0);
    let tr = &t.trice;
    let progress = (tr.replay_bytes > 0).then(|| {
        (1000. * tr.processed.min(tr.replay_bytes) as f64 / tr.replay_bytes as f64) as u16
    });
    push(
        Kind::Replay,
        tr.generation,
        if tr.replacing()
            && tr.enabled
            && !tr.frozen
            && !tr.needs_choice
            && !tr.failed
            && !tr.lost
            && tr.processed < tr.replay_bytes
        {
            Phase::Running
        } else {
            phase(2)
        },
        progress,
        tr.replay_bytes,
        0,
    );
    let rec = sim.recorder.as_ref();
    push(
        Kind::Record,
        0,
        match rec {
            Some(r) if r.stopping() => Phase::Stopping,
            Some(_) => Phase::Running,
            None if !task.1[3] => Phase::Failed,
            _ => Phase::Stopped,
        },
        None,
        rec.map_or(0, |r| r.written()),
        rec.map_or(0, |r| r.elapsed()),
    );
    push(
        Kind::Trace,
        0,
        if tr.recording() {
            Phase::Running
        } else {
            Phase::Stopped
        },
        None,
        tr.recorded(),
        tr.elapsed(),
    );
    push(
        Kind::Timer,
        0,
        phase(4),
        None,
        t.timer.as_ref().map_or(0, |v| v.sent),
        0,
    );
    push(
        Kind::Reconnect,
        0,
        if sim.connected {
            Phase::Done
        } else if t.serial.reconnect.is_some() && t.serial.auto_reconnect {
            Phase::Running
        } else {
            Phase::Stopped
        },
        None,
        0,
        0,
    );
    dirty
}

pub(in crate::desktop) struct Center {
    owner: WeakEntity<Console>,
    active: EntityId,
    model: Model,
    optics: prism::Optics,
    room: f32,
    center: f32,
    offset: f32,
    open: Option<Instant>,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    order: Vec<u64>,
    scroll: ScrollHandle,
    leaving: Option<Instant>,
    reveal_from: f32,
    clock_value: Option<(u64, u64, Instant, bool)>,
    selected: usize,
    last: Option<(u64, Phase)>,
    changed: Instant,
    wheel: Option<Instant>,
    width: Spring,
    meter: Spring,
    scheduled: Option<Instant>,
    ticket: u64,
}
impl Console {
    pub(in crate::desktop) fn sync_island(&self, cx: &mut Context<Self>) {
        if let Some(v) = self.regions.island.as_ref().and_then(|v| v.upgrade()) {
            v.update(cx, |s, cx| s.sync(self, cx));
        }
    }
    pub(in crate::desktop) fn island_key(
        &self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(v) = self.regions.island.as_ref().and_then(|v| v.upgrade()) else {
            return false;
        };
        if v.read(cx).open.is_none() {
            return false;
        }
        v.update(cx, |s, cx| match e.keystroke.key.as_str() {
            "escape" => s.close(w, cx),
            "up" | "down" | "tab" if !s.order.is_empty() => {
                let n = s.order.len();
                s.selected = (s.selected
                    + if e.keystroke.key == "up" || e.keystroke.modifiers.shift {
                        n - 1
                    } else {
                        1
                    })
                    % n;
                s.scroll.scroll_to_item(s.selected);
                cx.notify()
            }
            "enter" if !e.is_held => {
                if let Some(&id) = s.order.get(s.selected) {
                    s.choose(id, true, w, cx)
                }
            }
            _ => {}
        });
        cx.stop_propagation();
        true
    }
}
pub(super) fn create(
    s: &Console,
    opts: prism::Optics,
    w: &mut Window,
    cx: &mut Context<Console>,
) -> Entity<Center> {
    let owner = cx.weak_entity();
    let active = s.tab().log.entity_id();
    let v = w.use_keyed_state(("task-center", cx.entity_id()), cx, |_, cx| Center {
        owner,
        active,
        model: Model::default(),
        optics: opts,
        room: 0.,
        center: 0.,
        offset: 0.,
        open: None,
        focus: cx.focus_handle(),
        previous: None,
        order: vec![],
        scroll: ScrollHandle::new(),
        leaving: None,
        reveal_from: 0.,
        clock_value: None,
        selected: 0,
        last: None,
        changed: Instant::now(),
        wheel: None,
        width: Spring::default(),
        meter: Spring::default(),
        scheduled: None,
        ticket: 0,
    });
    v.update(cx, |c, cx| {
        if c.optics != opts {
            c.optics = opts;
            cx.notify()
        }
        if c.open.is_some() && (s.exit_dialog || s.exiting || !c.focus.is_focused(w)) {
            c.close(w, cx)
        }
        c.sync(s, cx);
    });
    v
}
pub(super) fn slot(view: Entity<Center>) -> Div {
    let weak = view.downgrade();
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            canvas(
                |_, _, _| (),
                move |b, _, w, cx| {
                    let room = f32::from(b.size.width);
                    let mid = f32::from(b.origin.x) + room * 0.5;
                    let spare = ((room - 302.) * 0.5).max(0.);
                    let offset =
                        (f32::from(w.viewport_size().width) * 0.5 - mid).clamp(-spare, spare);
                    let _ = weak.update(cx, |s, cx| {
                        if (s.room - room).abs() > 0.5 || (s.center - mid - offset).abs() > 0.5 {
                            s.room = room;
                            s.offset = offset;
                            s.center = mid + offset;
                            cx.notify()
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(view)
}

impl Center {
    fn sync(&mut self, app: &Console, cx: &mut Context<Self>) {
        let now = Instant::now();
        let active = app.tab().log.entity_id();
        let mut dirty = self.active != active;
        if dirty {
            self.active = active;
            self.model.pinned = None;
        }
        for tab in &app.tabs {
            dirty |= observe(&mut self.model, tab, now, cx)
        }
        let n = self.model.items.len();
        self.model
            .trim(|id| app.tabs.iter().any(|t| t.log.entity_id() == id));
        if self.open.is_some() {
            self.order
                .retain(|id| self.model.items.iter().any(|a| a.id == *id));
            self.selected = self.selected.min(self.order.len().saturating_sub(1));
            // Keep old rows anchored under the pointer. New tasks append below them.
            for a in &self.model.items {
                if (a.data.phase.live() || a.unread) && !self.order.contains(&a.id) {
                    self.order.push(a.id);
                }
            }
        }
        if dirty || n != self.model.items.len() {
            cx.notify()
        }
    }
    pub(super) fn shows_recording(&self) -> bool {
        self.room >= 142.
            && self
                .model
                .current(self.active, Instant::now())
                .is_some_and(|a| {
                    a.owner == self.active
                        && a.data.phase.live()
                        && matches!(a.kind, Kind::Record | Kind::Trace)
                })
    }
    fn reveal(&self, now: Instant) -> f32 {
        if let Some(start) = self.open {
            let t = (now.saturating_duration_since(start).as_secs_f32() / 0.21).min(1.);
            1. - (1. - self.reveal_from) * (1. - t).powi(3)
        } else if let Some(start) = self.leaving {
            let t = (now.saturating_duration_since(start).as_secs_f32() / 0.16).min(1.);
            self.reveal_from * (1. - t).powi(2) * (1. + 2. * t)
        } else {
            0.
        }
    }
    fn expand(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_some() {
            return;
        }
        self.previous = w.focused(cx);
        self.focus.focus(w, cx);
        let now = Instant::now();
        self.reveal_from = self.reveal(now);
        self.open = Some(now);
        self.leaving = None;
        self.scroll = ScrollHandle::new();
        self.selected = 0;
        self.order = self
            .model
            .items
            .iter()
            .rev()
            .filter(|a| a.data.phase.live() || a.unread)
            .map(|a| a.id)
            .collect();
        self.order.extend(
            self.model
                .items
                .iter()
                .rev()
                .filter(|a| !a.data.phase.live() && !a.unread)
                .take(6)
                .map(|a| a.id),
        );
        if let Some((id, _)) = self.last {
            self.selected = self.order.iter().position(|v| *v == id).unwrap_or(0);
            self.scroll.scroll_to_item(self.selected);
        }
        cx.notify()
    }
    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        self.reveal_from = self.reveal(now);
        self.open = None;
        self.leaving = Some(now);
        if let Some(prev) = self.previous.take()
            && self.focus.is_focused(w)
        {
            prev.focus(w, cx)
        }
        cx.notify()
    }
    fn choose(&mut self, id: u64, navigate: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.open.is_none() {
            return;
        }
        let Some(item) = self.model.items.iter_mut().find(|a| a.id == id) else {
            return;
        };
        let owner = item.owner;
        let kind = item.kind;
        item.unread = false;
        if item.data.phase.live() {
            self.model.pinned = Some(id)
        }
        self.close(w, cx);
        if navigate {
            let console = self.owner.clone();
            w.defer(cx, move |w, cx| {
                let _ = console.update(cx, |s, cx| {
                    if s.exiting || s.exit_dialog || s.offline.visible {
                        return;
                    }
                    let Some(i) = s.tabs.iter().position(|t| t.log.entity_id() == owner) else {
                        return;
                    };
                    if s.active != i {
                        s.activate_tab(i);
                        s.focus_workspace(w, cx);
                        s.search = false;
                        s.table_only = false;
                    }
                    s.zen = false;
                    match kind {
                        Kind::File => {
                            s.tabs[i].opts.section = 1;
                            s.pane = Some(Pane::Tools)
                        }
                        Kind::Export | Kind::Record => s.pane = Some(Pane::Export),
                        Kind::Replay | Kind::Trace => s.pane = Some(Pane::Trice),
                        Kind::Timer => {
                            s.tabs[i].opts.section = 0;
                            s.pane = Some(Pane::Tools)
                        }
                        Kind::Reconnect => s.collapsed = false,
                    }
                    cx.notify()
                });
            });
        }
    }
}

// Closed-form underdamped spring. Retarget from the sampled velocity without replaying missed frames.
#[derive(Default)]
struct Spring {
    x: f32,
    v: f32,
    last: Option<Instant>,
}
impl Spring {
    fn advance(&mut self, target: f32, now: Instant, moving: bool) -> f32 {
        let dt = self
            .last
            .replace(now)
            .map_or(1., |v| now.saturating_duration_since(v).as_secs_f32());
        let d = self.x - target;
        if !moving || dt > 0.3 || (d.abs() < 0.05 && self.v.abs() < 1.) {
            self.x = target;
            self.v = 0.;
        } else {
            let (sin, cos) = (17. * dt).sin_cos();
            let decay = (-23. * dt).exp();
            self.x = target + decay * (d * cos + (self.v + 23. * d) * sin / 17.);
            self.v = decay * (self.v * cos - (818. * d + 23. * self.v) * sin / 17.);
        }
        self.x
    }
}
fn clock(sec: u64) -> String {
    format!("{}:{:02}", sec / 60, sec % 60)
}
fn signal(phase: Phase, p: Palette) -> Hsla {
    match phase {
        Phase::Done => p.good,
        Phase::Failed => p.bad,
        Phase::Stopped => p.sub,
        _ => p.accent,
    }
}
pub(super) fn preview_glyph(index: usize, t: f32, color: Hsla) -> Div {
    let kind = [
        Kind::File,
        Kind::Export,
        Kind::Replay,
        Kind::Record,
        Kind::Timer,
    ][index];
    draw_glyph(kind, Phase::Running, t, color)
}
fn glyph(a: &Item, t: f32, color: Hsla) -> Div {
    draw_glyph(a.kind, a.data.phase, t, color)
}
fn draw_glyph(kind: Kind, phase: Phase, t: f32, color: Hsla) -> Div {
    let mut d = row()
        .justify_center()
        .w(px(18.))
        .h(px(18.))
        .text_color(color);
    let wave = (t * 5.).sin();
    if phase != Phase::Running {
        return match phase {
            Phase::Done => d.child(icon(I::CircleCheck)),
            Phase::Failed => d.child("!"),
            _ => d.child("■"),
        };
    }
    let image = match kind {
        Kind::File => I::Send,
        Kind::Export => I::Download,
        Kind::Timer => I::Timer,
        Kind::Reconnect => I::RotateCcw,
        _ => {
            for i in 0..5 {
                let height =
                    4. + (0.5 + 0.5 * (t * 5. + i as f32 * 1.4).sin()) * [5., 9., 11., 9., 5.][i];
                d = d.child(div().rounded_full().bg(color).w(px(2.)).h(px(height)));
            }
            return d.gap(px(2.));
        }
    };
    let dy = match kind {
        Kind::File => -1.8 * wave,
        Kind::Export => 1.8 * wave,
        _ => 0.,
    };
    d.relative()
        .top(px(dy))
        .opacity(if t == 0. { 1. } else { 0.86 + 0.14 * wave })
        .child(
            icon(image).transform(Transformation::scale(size(1., 1.)).with_rotation(radians(
                match kind {
                    Kind::Timer => wave * 0.16,
                    Kind::Reconnect => t * 3.,
                    _ => 0.,
                },
            ))),
        )
}

impl Center {
    fn panel(
        &self,
        p: Palette,
        en: bool,
        amount: f32,
        w: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let vp = w.viewport_size();
        let width = 334f32.min(f32::from(vp.width) - 16.);
        let left = (self.center - width / 2.).clamp(8., (f32::from(vp.width) - width - 8.).max(8.));
        let mut list = div()
            .id("island-list")
            .track_scroll(&self.scroll)
            .max_h(px(4. * 54.))
            .overflow_y_scroll();

        for (n, &id) in self.order.iter().enumerate() {
            let Some(a) = self.model.items.iter().find(|a| a.id == id) else {
                continue;
            };
            let color = signal(a.data.phase, p);
            let detail = if !a.data.phase.live() {
                clock(a.elapsed(Instant::now()))
            } else {
                match a.kind {
                    Kind::File | Kind::Replay => format!(
                        "{:.1}%  /  {} B",
                        a.data.progress.unwrap_or(0) as f32 / 10.,
                        a.data.count
                    ),
                    Kind::Record | Kind::Trace => {
                        format!("{}   ·   {} B", clock(a.data.seconds), a.data.count)
                    }
                    Kind::Timer => format!(
                        "{}   ·   ×{}",
                        clock(a.elapsed(Instant::now())),
                        a.data.count
                    ),
                    _ => clock(a.elapsed(Instant::now())),
                }
            };
            let title = row()
                .gap_2()
                .child(glyph(a, 0., color))
                .child(a.kind.label(en))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(p.sub)
                        .child(a.port.clone()),
                )
                .child(div().text_color(color).child(a.data.phase.text(en)));
            let text = div().flex_1().min_w_0().child(title).child(
                row()
                    .pl(px(26.))
                    .gap_2()
                    .text_color(p.sub)
                    .text_size(px(11.))
                    .child(detail)
                    .when_some(a.data.progress, |d, v| {
                        d.child(
                            div()
                                .flex_1()
                                .h(px(3.))
                                .rounded_full()
                                .bg(p.edge)
                                .child(div().h_full().bg(color).w(relative(v as f32 / 1000.))),
                        )
                    }),
            );
            list = list.child(
                row()
                    .id(("activity", id as usize))
                    .h(px(54.))
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(n == self.selected, |d| d.bg(p.selected))
                    .hover(|d| d.bg(p.hover))
                    .child(text)
                    .child(
                        Button::new(("locate-activity", id as usize))
                            .ghost()
                            .small()
                            .child(if en { "Open" } else { "查看" })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                s.choose(id, true, w, cx)
                            })),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        s.choose(id, false, w, cx)
                    })),
            );
        }

        let panel = div()
            .absolute()
            .left(px(left))
            .top(px(43.))
            .paint_transform(LiveTransformValue {
                offset: point(px(0.), px(-5. * (1. - amount))),
                ..LiveTransformValue::zoom(0.975 + 0.025 * amount, amount)
            })
            .w(px(width))
            .p_1()
            .rounded_lg()
            .bg(p.flyout)
            .border_1()
            .border_color(p.edge)
            .shadow(widgets::flyout_shadow(p.bg.l < 0.5))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .h(px(28.))
                    .px_2()
                    .justify_between()
                    .child(if en { "Tasks" } else { "任务中心" })
                    .child(div().text_color(p.sub).text_size(px(11.)).child(if en {
                        "Select to pin  ·  Esc"
                    } else {
                        "单击固定展示  ·  Esc 收起"
                    })),
            )
            .child(list);
        if self.leaving.is_some() {
            // No actionable rows during retraction.
            return deferred(
                anchored()
                    .position(point(px(0.), px(0.)))
                    .child(div().w(vp.width).h(vp.height).child(panel)),
            )
            .with_priority(7);
        }
        let body = div()
            .w(vp.width)
            .h(vp.height)
            .occlude()
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    s.close(w, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, w, cx| {
                    cx.stop_propagation();
                    s.close(w, cx)
                }),
            )
            .child(panel);
        deferred(anchored().position(point(px(0.), px(0.))).child(body)).with_priority(7)
    }
    fn schedule(&mut self, due: Instant, period: Duration, w: &Window, cx: &Context<Self>) {
        if self.scheduled.is_some_and(|v| v <= due) {
            return;
        }
        self.ticket = self.ticket.wrapping_add(1);
        let ticket = self.ticket;
        self.scheduled = Some(due);
        let frames = (due.saturating_duration_since(Instant::now()).as_secs_f32()
            / period.as_secs_f32())
        .round()
        .clamp(1., 120.) as u8;
        let weak = cx.weak_entity();
        w.on_next_frame_after_vblanks(frames, move |w, cx| {
            let _ = weak.update(cx, |s, cx| {
                if ticket == s.ticket {
                    s.scheduled = None;
                    if !w.is_visible() {
                        return;
                    }
                    // Prism and the log can wake shared GPUI callbacks before this tick.
                    if due.saturating_duration_since(Instant::now()) > period / 2 {
                        s.schedule(due, period, w, cx);
                    } else {
                        w.request_isolated_view_redraw(cx.entity_id());
                    }
                }
            });
        });
    }
}
impl Render for Center {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let p = Palette::get(cx);
        let en = settings::english();
        let moving = self.optics.mode == 2
            && self.optics.moving()
            && !cx.reduce_motion()
            && settings::optics_motion()
            && w.is_window_active();
        if self
            .leaving
            .is_some_and(|t| !moving || t.elapsed() >= Duration::from_millis(160))
        {
            self.leaving = None;
            self.order.clear();
        }
        if self.open.is_some() && self.model.items.is_empty() {
            self.close(w, cx)
        }
        let Some(a) = self.model.current(self.active, now).or_else(|| {
            self.open
                .or(self.leaving)
                .and_then(|_| self.model.items.last())
        }) else {
            self.last = None;
            return div().into_any_element();
        };
        let key = (a.id, a.data.phase);
        let active = a.data.phase.live();
        let switched = self.last != Some(key);
        if switched {
            self.changed = now;
            self.meter = Spring::default();
            self.last = Some(key);
        }
        let age = now.duration_since(self.changed).as_secs_f32();
        let amount = if moving {
            1. - (1. - (age / 0.20).min(1.)).powi(3)
        } else {
            1.
        };
        let color = signal(a.data.phase, p);
        let others = self
            .model
            .items
            .iter()
            .filter(|x| x.id != a.id && (x.data.phase.live() || x.unread))
            .count();
        let external = a.owner != self.active;
        let label = if external {
            format!("{} · {}", a.port, a.kind.label(en))
        } else {
            a.kind.label(en).to_owned()
        };
        let value = if a.data.phase != Phase::Running {
            a.data.phase.text(en).to_string()
        } else if let Some(v) = a.data.progress {
            format!(
                "{:.1}%",
                self.meter.advance(v as f32, now, moving).min(v as f32) / 10.
            )
        } else if a.kind == Kind::Reconnect {
            if en {
                "Waiting".to_string()
            } else {
                "等待设备".to_string()
            }
        } else {
            clock(a.elapsed(now))
        };
        let seconds = a.elapsed(now);
        let ticking = a.data.phase == Phase::Running
            && a.data.progress.is_none()
            && a.kind != Kind::Reconnect;
        let prev = self.clock_value;
        if prev.is_none_or(|(id, n, ..)| id != a.id || n != seconds) {
            let consecutive =
                prev.is_some_and(|(id, n, ..)| id == a.id && n.checked_add(1) == Some(seconds));
            self.clock_value = Some((a.id, seconds, now, moving && ticking && consecutive))
        }
        let roll = self.clock_value.map_or(1., |(_, _, t, consecutive)| {
            if !consecutive {
                return 1.;
            }
            let u = (now.duration_since(t).as_secs_f32() / 0.14).min(1.);
            u * u * (3. - 2. * u)
        });
        let rolling = moving && ticking && age > 0.2 && roll < 1.;
        // Keep the common clock prefix stationary. Never invent intermediate digits on resume.
        let previous = if rolling {
            clock(seconds - 1)
        } else {
            String::new()
        };
        let prefix = previous
            .bytes()
            .zip(value.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let avatar = prism::bond::worker(self.optics.team());
        let pet = self.room >= 215. && self.optics.pet_workbench && avatar != 0;
        let target = (if en { 172. } else { 148. })
            + if pet { 24. } else { 0. }
            + if others > 0 { 36. } else { 0. }
            + if external { 54. } else { 0. }
            + if a.data.progress.is_some() { 22. } else { 0. };
        let width = self
            .width
            .advance(target, now, moving)
            .min(self.room.max(0.));
        let t = if moving {
            now.duration_since(a.started).as_secs_f32()
        } else {
            0.
        };
        let id = a.id;
        let fade = if moving && !a.unread && self.open.is_none() {
            a.finished.map_or(1., |at| {
                let end = if a.data.phase == Phase::Stopped {
                    0.81
                } else {
                    2.2
                };
                ((end - at.elapsed().as_secs_f32()) / 0.16).clamp(0., 1.)
            })
        } else {
            1.
        };
        let mut content = row()
            .w_full()
            .justify_center()
            .items_center()
            .gap(px(7.))
            .opacity(0.62 + 0.38 * amount)
            .relative()
            .top(px(3. * (1. - amount)));
        if pet {
            content = content.child(
                gpui_kit::gpui::img(prism::feedback::badge(avatar, self.optics.wears(avatar), p))
                    .relative()
                    .top(px(-2. * (t * 5.).sin().max(0.)))
                    .size(px(16.)),
            );
        }
        content = content
            .child(glyph(a, t, color))
            .when(width >= 142., |d| {
                d.child(div().min_w_0().truncate().child(label))
            })
            .when(width >= 92., |d| {
                d.child(
                    row()
                        .relative()
                        .flex_shrink_0()
                        .h(px(18.))
                        .line_height(px(18.))
                        .overflow_hidden()
                        .font(settings::with_current(|a| a.face(true)))
                        .text_color(color)
                        .when(prefix > 0, |d| d.child(value[..prefix].to_owned()))
                        .child(
                            div()
                                .relative()
                                .h_full()
                                .child(
                                    div()
                                        .relative()
                                        .top(px(if rolling { 18. * (1. - roll) } else { 0. }))
                                        .child(if prefix == 0 {
                                            value
                                        } else {
                                            value[prefix..].to_owned()
                                        }),
                                )
                                .when(rolling, |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .left_0()
                                            .top(px(-18. * roll))
                                            .child(previous[prefix..].to_owned()),
                                    )
                                }),
                        ),
                )
            })
            .when(others != 0 && width >= 125., |d| {
                d.child(
                    div()
                        .border_l_1()
                        .border_color(p.edge)
                        .pl(px(6.))
                        .text_color(p.sub)
                        .child(format!("+{others}")),
                )
            });
        let zoom = 1. - (1. - amount) * 0.055;
        let mut chip = prism::feedback::shell(row(), p, color)
            .paint_transform(LiveTransformValue::zoom(zoom, 1.))
            .w(px(width))
            .opacity(fade)
            .overflow_hidden()
            .justify_center()
            .relative()
            .left(px(self.offset))
            .top(px(1.))
            .h(px(29.))
            .id("island-action")
            .occlude()
            .cursor_pointer()
            .hover(|s| s.border_color(color))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|s, _, w, cx| {
                cx.stop_propagation();
                s.expand(w, cx)
            }))
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                if dy.abs() > 0.1
                    && s.wheel
                        .is_none_or(|at| at.elapsed() > Duration::from_millis(140))
                {
                    s.wheel = Some(Instant::now());
                    s.model.cycle(id, dy < 0.);
                    cx.notify()
                }
            }))
            .child(content);
        if self.open.is_some() || self.leaving.is_some() {
            let reveal = if moving { self.reveal(now) } else { 1. };
            chip = chip.child(self.panel(p, en, reveal, w, cx))
        }
        let animating = fade < 1.
            || self.leaving.is_some()
            || rolling
            || age < 0.29
            || self
                .open
                .is_some_and(|at| at.elapsed() < Duration::from_millis(230))
            || (self.width.x - target).abs() > 0.1;
        let settling = a.finished.is_some() && !a.unread;
        if w.is_visible() && (active || moving && animating || settling || self.open.is_some()) {
            let period = w
                .refresh_interval(cx)
                .filter(|i| !i.is_zero())
                .unwrap_or(Duration::from_secs_f32(1. / 60.));
            let fast = self.optics.high_refresh && self.optics.pace == 2;
            let fps = if moving && animating {
                if fast { 120. } else { 60. }
            } else if moving && active {
                if fast { 60. } else { 30. }
            } else if settling {
                10.
            } else {
                2.
            };
            let interval = Duration::from_secs_f32(1. / fps).max(period);
            self.schedule(now + interval, period, w, cx);
        }
        chip.into_any_element()
    }
}

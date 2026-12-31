use super::*;

const SPEEDS: [f64; 12] = [0.1, 0.25, 0.5, 1., 2., 4., 5., 10., 20., 25., 50., 100.];
const FRAME: Duration = Duration::from_millis(33);

pub(super) struct Player {
    timeline: Timeline,
    position: f64,
    pub(super) last: Option<Instant>,
    speed: usize,
    repeat: bool,
    skip: bool,
    drag: bool,
    base: Instant,
    playhead: Rc<std::cell::Cell<Instant>>,
    loading: bool,
    wanted: Vec<String>,
}

impl Player {
    pub(super) fn new(timeline: Timeline) -> Self {
        let base = Instant::now();
        Self {
            timeline,
            position: 0.,
            last: None,
            speed: 3,
            repeat: false,
            skip: false,
            base,
            playhead: Rc::new(std::cell::Cell::new(base)),
            drag: false,
            loading: false,
            wanted: Vec::new(),
        }
    }
    pub(super) fn replace(&mut self, timeline: Timeline) {
        self.loading = false;
        self.timeline = timeline;
        self.pause_at(self.timeline.origin);
    }
    pub(super) fn pause_at(&mut self, row: usize) {
        self.last = None;
        self.drag = false;
        self.position = self.timeline.times.get(row).copied().unwrap_or(0) as f64;
        self.sync_time();
    }
    fn sync_time(&self) {
        if let Some(at) = self
            .base
            .checked_add(Duration::from_millis(self.position as u64))
        {
            self.playhead.set(at);
        }
    }
    fn duration(&self) -> f64 {
        self.timeline.times.last().copied().unwrap_or(0) as f64
    }
    fn row(&self) -> usize {
        if self.position <= 0. {
            return self.timeline.origin;
        }
        self.timeline
            .times
            .partition_point(|&t| t as f64 <= self.position)
            .saturating_sub(1)
    }
    // Piecewise linear mapping keeps the seek bar in source time even when
    // playing with silent intervals compressed. Duplicate timestamps are atomic.
    fn map(t: f64, src: &[u64], dst: &[u64]) -> f64 {
        let end = src.partition_point(|&v| v as f64 <= t);
        if end == 0 {
            return 0.;
        }
        let i = end - 1;
        if end == src.len() {
            return dst[i] as f64;
        }
        dst[i] as f64
            + (t - src[i] as f64) * (dst[end] - dst[i]) as f64 / (src[end] - src[i]) as f64
    }
    fn advance(&mut self, now: Instant) -> Option<usize> {
        let last = self.last?;
        if now < last + FRAME {
            return None;
        }
        self.last = Some(now);
        let t = &self.timeline.times;
        let compressed = &self.timeline.compact;
        let mut position = if self.skip {
            Self::map(self.position, t, compressed)
        } else {
            self.position
        };
        let end = if self.skip {
            compressed.last().copied().unwrap_or(0) as f64
        } else {
            self.duration()
        };
        position += now.duration_since(last).as_secs_f64() * 1000. * SPEEDS[self.speed];
        if position >= end {
            if self.repeat && end > 0. {
                position %= end
            } else {
                position = end;
                self.last = None;
            }
        }
        self.position = if self.skip {
            Self::map(position, compressed, t)
        } else {
            position
        };
        self.sync_time();
        Some(self.row())
    }
}

impl TraceView {
    // Explicit playback navigation supersedes pointer inspection but
    // must not erase an A/B measurement, a range or the zoom level.
    pub(super) fn follow_head(&self, cx: &mut Context<Console>) {
        let t = &self.trend_log.read(cx).sim().watch.trend;
        if t.cursor.is_some() && t.pair.is_none() && !t.range_mode {
            self.trend_log.update(cx, |l, _| {
                let a = &mut l.sim_mut().watch;
                let t = &mut a.trend;
                t.cursor = None;
                t.locked = t
                    .view
                    .is_some_and(|view| a.replay.as_ref().is_some_and(|r| view != r.bounds));
            });
        }
    }

    pub(super) fn rebuild_curves(&mut self, cx: &mut Context<Console>) {
        let names = self.trend_log.update(cx, |l, _| {
            let a = &mut l.sim_mut().watch;
            let names = a
                .trend
                .channels
                .iter()
                .map(|c| c.map.name.clone())
                .collect::<Vec<_>>();
            a.replay = None;
            let rev = a.trend.fft_rev.wrapping_add(1);
            a.trend = Default::default();
            a.trend.fft_rev = rev;
            names
        });
        if !names.is_empty() {
            self.player.wanted = names;
        }
        let ids = self
            .player
            .wanted
            .iter()
            .filter_map(|name| {
                self.player
                    .timeline
                    .series
                    .iter()
                    .position(|f| f.name == *name)
            })
            .collect();
        self.add_fields(ids, cx);
    }

    fn add_fields(&mut self, ids: Vec<usize>, cx: &mut Context<Console>) {
        if self.player.loading {
            return;
        }
        let session = &self.trend_log.read(cx).sim().watch;
        let fields: Vec<_> = ids
            .into_iter()
            .filter_map(|i| {
                let id = i as u64 + 1;
                if session.series(id).is_some() {
                    return None;
                }
                Some((id, self.player.timeline.series.get(i)?.clone()))
            })
            .collect();
        if fields.is_empty() {
            return;
        }
        self.player.loading = true;
        let data = self.data.clone();
        let shown = self.shown.clone();
        let times = self.player.timeline.times.clone();
        let base = self.player.base;
        let limited = self.player.timeline.limited;
        cx.spawn(async move |weak, cx| {
            let projection = Arc::downgrade(&shown);
            let result = cx
                .background_spawn(async move {
                    use serial_core::{
                        numeric::{Mapping, Sample, Series},
                        watch::Hit,
                    };
                    let end = base
                        .checked_add(Duration::from_millis(
                            times.last().copied().unwrap_or_default().max(10),
                        ))
                        .ok_or("文件时间跨度超出可绘制范围")?;
                    let mut curves = Vec::new();
                    for (id, field) in fields {
                        if Arc::strong_count(&shown) == 1 {
                            return Err("日志已更换");
                        }
                        let sample = |(j, value): (u32, f64)| {
                            let row = shown[j as usize];
                            let ms = times[j as usize];
                            let tx = (data.serial_csv || data.text_encoding.is_some())
                                && data.rows[row].id == 1;
                            Sample {
                                record: row as u64,
                                document_end: row as u64 + 1,
                                split_source: false,
                                hit: Hit {
                                    time: base + Duration::from_millis(ms),
                                    ms,
                                    end: row as u64 + 1,
                                    tx,
                                    delta: None,
                                    same: false,
                                },
                                value,
                                len: 1,
                                gap: false,
                                segment: 0,
                                reasons: 0,
                                device_us: None,
                            }
                        };
                        // The file-wide index has a fixed budget. If it overflowed,
                        // scan the selected field to EOF rather than plotting a prefix.
                        let series = if limited {
                            Series::from_replay(
                                shown
                                    .iter()
                                    .enumerate()
                                    .flat_map(|(j, &i)| {
                                        trp::timeline::values(&data, i)
                                            .filter(|(name, _)| *name == field.name)
                                            .map(move |(_, value)| (j as u32, value))
                                    })
                                    .map(sample),
                            )
                        } else {
                            Series::from_replay(field.values.iter().copied().map(sample))
                        }?;
                        let map = Mapping {
                            id,
                            group: field.name.clone(),
                            name: field.name,
                            unit: String::new(),
                            scale: 1.,
                            offset: 0.,
                        };
                        curves.push((
                            trend::Channel {
                                source: Arc::from(""),
                                codec: 0,
                                map,
                                tx: false,
                                visible: true,
                            },
                            series,
                        ));
                    }
                    Ok((end, curves))
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                let Some(v) = &mut s.offline.view else { return };
                if !projection.ptr_eq(&Arc::downgrade(&v.shown)) {
                    return;
                }
                v.player.loading = false;
                match result {
                    Ok((end, curves)) => {
                        v.trend_log.update(cx, |l, cx| {
                            let a = &mut l.sim_mut().watch;
                            let file = a.replay.get_or_insert_with(|| trend::Replay {
                                channels: Vec::new(),
                                bounds: (base, end),
                                playhead: v.player.playhead.clone(),
                            });
                            let t = &mut a.trend;
                            if t.channels.is_empty() {
                                t.view = Some(file.bounds);
                            }
                            t.single = false;
                            t.lanes.solo = None;
                            for (channel, series) in curves {
                                t.selected = Some(channel.map.id);
                                file.channels.push((channel.map.id, series));
                                t.channels.push(channel);
                            }
                            t.open = true;
                            cx.notify();
                        });
                        v.player.wanted.clear();
                    }
                    Err(msg) => s.offline.notice = msg.into(),
                }
                s.regions.waveforms(cx);
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn curve_menu(
        &self,
        mut menu: menus::List,
        owner: WeakEntity<Console>,
        busy: bool,
        cx: &App,
    ) -> menus::List {
        if self.scope.is_some() {
            return menu;
        }
        let Some(&i) = self.shown.get(self.selected) else {
            return menu;
        };
        let record = &self.data.rows[i];
        if record.is_extension() || (self.data.text_encoding.is_some() && record.id == 2) {
            return menu;
        }
        let text = &record.message;
        let span = self.selection.span();
        let range = match span {
            Some((a, b)) if a.0 == b.0 => selection::selected((a, b), self.selected, 5, text),
            _ => Some(0..text.len()),
        };
        let Some(range) = range else { return menu };
        let mut ids = Vec::new();
        for (name, token, _) in trp::timeline::message_fields(text) {
            if token.start < range.end
                && range.start < token.end
                && let Some(id) = self
                    .player
                    .timeline
                    .series
                    .iter()
                    .position(|s| s.name == name)
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return menu;
        }
        let add = |label: String, fields: Vec<usize>| {
            let owner = owner.clone();
            let source = Arc::downgrade(&self.shown);
            let row = self.selected;
            let added = fields.iter().all(|id| {
                self.trend_log
                    .read(cx)
                    .sim()
                    .watch
                    .series(*id as u64 + 1)
                    .is_some()
            });
            PopupMenuItem::new(label)
                .checked(added)
                .disabled(busy || self.player.loading || added)
                .on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if !s.offline.visible || s.offline.busy {
                            return;
                        }
                        let Some(v) = &mut s.offline.view else { return };
                        if !source.ptr_eq(&Arc::downgrade(&v.shown))
                            || v.selected != row
                            || v.selection.span() != span
                        {
                            return;
                        }
                        v.add_fields(fields.clone(), cx);
                        v.player.pause_at(row);
                        v.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                        s.offline.focus.focus(w, cx);
                        cx.notify();
                    });
                })
        };
        if ids.len() > 1 {
            menu = menu.item(add(format!("添加全部 {} 条曲线", ids.len()), ids.clone()));
        }
        for &id in &ids {
            let name = &self.player.timeline.series[id].name;
            menu = menu.item(add(format!("添加到曲线 · {name}"), vec![id]));
        }
        if ids.len() > 4 {
            menu = menu.group(0, "添加到曲线");
        }
        menu.separator()
    }

    fn follow_playback(&mut self, row: usize) {
        if let Some(&source) = self.shown.get(row) {
            self.selected = row;
            self.selection = Selection::default();
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            if let Some(q) = &mut self.scope {
                q.highlight(source..source + 1);
            }
        }
    }
    fn jump(&mut self, row: usize) {
        self.player.pause_at(row);
        self.follow_playback(row);
    }
    pub(super) fn step_playback(&mut self, forward: bool) {
        self.jump(if forward {
            (self.selected + 1).min(self.shown.len() - 1)
        } else {
            self.selected.saturating_sub(1)
        });
    }
    pub(super) fn toggle_playback(&mut self) {
        if self.player.last.take().is_some() || self.shown.len() < 2 {
            return;
        }
        if self.player.position >= self.player.duration() {
            self.jump(self.player.timeline.origin)
        }
        self.selection = Selection::default();
        self.player.last = Some(Instant::now());
    }
    fn seek(&mut self, ratio: f64) {
        self.player.last = None;
        self.player.position = ratio.clamp(0., 1.) * self.player.duration();
        let row = self.player.row();
        self.player.sync_time();
        self.follow_playback(row)
    }
}
impl Offline {
    pub(in crate::desktop) fn playback_deadline(&self) -> Option<Instant> {
        self.view.as_ref()?.player.last.map(|t| t + FRAME)
    }
}

pub(in crate::desktop::ui) fn duration(ms: f64) -> String {
    let t = ms as u64;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        t / 3600000,
        t / 60000 % 60,
        t / 1000 % 60,
        t % 1000
    )
}

impl Console {
    pub(in crate::desktop) fn advance_playback(&mut self, now: Instant, cx: &mut Context<Self>) {
        let offline = &mut self.offline;
        let Some(v) = &mut offline.view else { return };
        if v.player.last.is_none() {
            return;
        }
        if !offline.visible || offline.busy || self.exiting {
            v.player.last = None;
        } else if let Some(row) = v.player.advance(now) {
            if v.selected != row {
                v.follow_playback(row);
            }
        } else {
            return;
        }
        self.regions
            .refresh(&[Part::Offline, Part::Scope, Part::Trend], cx);
    }

    fn seek_track(&self, v: &TraceView, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let player = &v.player;
        let end = player.duration().max(1.);
        let ratio = (player.position / end) as f32;
        let bounds = Rc::new(std::cell::Cell::new((0., 0.)));
        let measure = bounds.clone();
        let source = Arc::downgrade(&v.shown);
        let seek = move |s: &mut Console, x: Pixels, start: bool, cx: &mut Context<Console>| {
            let (left, width) = bounds.get();
            if width <= 0. || s.offline.busy || !s.offline.visible {
                return;
            }
            let Some(v) = &mut s.offline.view else { return };
            if !source.ptr_eq(&Arc::downgrade(&v.shown)) {
                return;
            }
            if start {
                v.follow_head(cx);
                v.player.drag = true
            }
            if v.player.drag {
                v.seek(((f32::from(x) - left) / width) as f64);
                cx.notify();
            }
        };
        let start = seek.clone();
        let release =
            |s: &mut Console, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Console>| {
                if let Some(v) = &mut s.offline.view {
                    v.player.drag = false;
                }
            };
        div()
            .id("replay-time")
            .flex_1()
            .min_w_0()
            .h_full()
            .cursor_pointer()
            .child(
                canvas(
                    |_, _, _| (),
                    move |b, _, w, _| {
                        let width = f32::from(b.size.width);
                        let height = f32::from(b.size.height);
                        if width < 12. || height < 10. {
                            return;
                        }
                        let x0 = b.origin.x + px(6.);
                        let dx = width - 12.;
                        let x = x0 + px(dx * ratio);
                        let mid = b.center().y;
                        measure.set((f32::from(x0), dx));
                        for (len, color) in [(dx, p.sub.opacity(0.32)), (dx * ratio, p.accent)] {
                            w.paint_quad(
                                fill(
                                    Bounds::new(point(x0, mid - px(2.)), size(px(len), px(4.))),
                                    color,
                                )
                                .corner_radii(px(2.)),
                            );
                        }
                        w.paint_quad(
                            fill(
                                Bounds::new(
                                    point(x - px(5.), mid - px(5.)),
                                    size(px(10.), px(10.)),
                                ),
                                p.accent,
                            )
                            .corner_radii(px(5.)),
                        );
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.offline.focus.focus(w, cx);
                    start(s, e.position.x, true, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    seek(s, e.position.x, false, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
    }

    pub(in crate::desktop::ui) fn playback_bar(
        &self,
        v: &TraceView,
        p: Palette,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let player = &v.player;
        let busy = self.offline.busy;
        let play = player.last.is_some();
        let short = width < 1030. * settings::with_current(|a| a.scale());
        let series = &player.timeline.series;
        let trend = &v.trend_log.read(cx).sim().watch.trend;
        let btn_action = |id: &'static str,
                          name: &'static str,
                          tip: &'static str,
                          active: bool,
                          disabled: bool,
                          action: fn(&mut TraceView)| {
            mark(btn(id, name).tooltip(tip), active, p)
                .disabled(busy || disabled)
                .on_click(cx.listener(move |s, _, w, cx| {
                    if !s.offline.busy
                        && let Some(v) = &mut s.offline.view
                        && !v.shown.is_empty()
                    {
                        action(v);
                        if id != "replay-loop" && id != "replay-skip" {
                            v.follow_head(cx);
                        }
                        s.offline.focus.focus(w, cx);
                        cx.notify();
                    }
                }))
        };
        let source = Arc::downgrade(&v.shown);
        let current = move |s: &Console| {
            s.offline.visible
                && !s.offline.busy
                && s.offline
                    .view
                    .as_ref()
                    .is_some_and(|v| source.ptr_eq(&Arc::downgrade(&v.shown)))
        };
        let speed_current = current.clone();
        let speeds = SPEEDS.iter().map(|v| format!("{v}×")).collect::<Vec<_>>();
        let bar = band(p, 40.)
            .px_2()
            .gap_1()
            .when(player.timeline.synthetic, |d| {
                d.child(div().text_color(p.sub).child("模拟 100 ms/行"))
            })
            .child(btn_action(
                "replay-prev",
                "上条",
                "上一条 · ←",
                false,
                v.selected == 0,
                |v| v.step_playback(false),
            ))
            .child(btn_action(
                "replay-play",
                if play { "暂停" } else { "播放" },
                "播放或暂停 · 空格",
                play,
                v.shown.len() < 2,
                TraceView::toggle_playback,
            ))
            .child(btn_action(
                "replay-next",
                "下条",
                "下一条 · →",
                false,
                v.selected + 1 >= v.shown.len(),
                |v| v.step_playback(true),
            ))
            .child(btn_action(
                "replay-stop",
                "停止",
                "停止并返回起点",
                false,
                false,
                |v| v.jump(v.player.timeline.origin),
            ))
            .child(choices(
                self.log(),
                btn("replay-speed", speeds[player.speed].clone())
                    .disabled(busy)
                    .tooltip("回放速度"),
                speeds,
                player.speed,
                cx,
                move |s, i, w, cx| {
                    if speed_current(s)
                        && i < SPEEDS.len()
                        && let Some(v) = &mut s.offline.view
                    {
                        v.player.speed = i;
                        s.offline.focus.focus(w, cx);
                        cx.notify();
                    }
                },
            ))
            .when(!short, |d| d.child(self.seek_track(v, p, cx)))
            .when(short, |d| d.child(spacer()))
            .child(
                mono(format!(
                    "{} / {}",
                    duration(player.position),
                    duration(player.duration())
                ))
                .text_color(p.sub),
            )
            .child(btn_action(
                "replay-loop",
                "循环",
                "到达末尾后从头播放",
                player.repeat,
                v.shown.len() < 2,
                |v| v.player.repeat = !v.player.repeat,
            ))
            .child(btn_action(
                "replay-skip",
                "跳空闲",
                "把超过 2 秒的空闲压缩至 2 秒，再应用倍速",
                player.skip,
                player.timeline.synthetic,
                |v| v.player.skip = !v.player.skip,
            ))
            .child(choices(
                self.log(),
                btn(
                    "replay-chart",
                    if player.loading {
                        "载入曲线…"
                    } else {
                        "曲线"
                    },
                )
                .tooltip(if v.scope.is_some() {
                    "请先关闭 Trice 结构化波形"
                } else if series.is_empty() {
                    "未找到可绘制的数值字段"
                } else {
                    "添加数值通道或显示已有趋势"
                })
                .disabled(busy || player.loading || series.is_empty() || v.scope.is_some()),
                std::iter::once(
                    if trend.open {
                        "收起数值趋势"
                    } else {
                        "显示数值趋势"
                    }
                    .to_owned(),
                )
                .chain(series.iter().enumerate().map(|(j, f)| {
                    if trend.channels.iter().any(|c| c.map.id == j as u64 + 1) {
                        format!("移除 · {}", f.name)
                    } else {
                        format!("添加 · {}", f.name)
                    }
                }))
                .collect(),
                usize::MAX,
                cx,
                move |s, i, _, cx| {
                    if !current(s) {
                        return;
                    }
                    let Some(v) = &mut s.offline.view else { return };
                    let a = &v.trend_log.read(cx).sim().watch;
                    if i == 0 && !a.trend.channels.is_empty() {
                        s.trend_change(cx, |a| {
                            a.trend.open ^= true;
                            a.trend.focus = false;
                        });
                    } else if i > 0 && a.series(i as u64).is_some() {
                        s.trend_change(cx, |a| a.remove(i as u64));
                    } else {
                        v.add_fields(vec![i.saturating_sub(1)], cx);
                    }
                },
            ));
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .child(bar)
            .when(short, |d| {
                d.child(band(p, 24.).child(self.seek_track(v, p, cx)))
            })
    }
}

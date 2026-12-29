use super::*;

impl Console {
    fn history_nav(&self, m: &monitor::Monitor, p: Palette, cx: &Context<Self>) -> Div {
        let (heights, left, right) = m.overview();
        let extent = m.extent();
        let can_pan =
            extent.is_some_and(|(a, b)| b.duration_since(a).as_secs() > monitor::SPANS[m.span]);
        let mut track = row()
            .relative()
            .gap_0()
            .flex_1()
            .min_w_0()
            .h(px(23.))
            .bg(p.chrome)
            .items_end();
        for (j, height) in heights.into_iter().enumerate() {
            let active = (j + 1) as f32 > left * 60. && (j as f32) < right * 60.;
            track = track.child(
                div()
                    .id(("history-nav", j))
                    .h_full()
                    .flex_1()
                    .flex()
                    .items_end()
                    .when(active, |d| {
                        d.bg(p.blue.opacity(0.11)).border_b_1().border_color(p.blue)
                    })
                    .child(
                        div()
                            .w_full()
                            .h(px(1. + height * 19.))
                            .bg(p.rx.opacity(0.55)),
                    )
                    .when(can_pan, |d| {
                        d.cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                    if let Some(extent) = extent {
                                        s.log().update(cx, |l, cx| {
                                            let m = &mut l.sim_mut().monitor;
                                            m.pan_origin = Some((extent, e.position.x));
                                            m.navigate(extent, (j as f32 + 0.5) / 60.);
                                            cx.notify()
                                        });
                                    }
                                }),
                            )
                            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                                if e.pressed_button == Some(MouseButton::Left) {
                                    s.log().update(cx, |l, cx| {
                                        let m = &mut l.sim_mut().monitor;
                                        if let Some((extent, x)) = m.pan_origin
                                            && x != e.position.x
                                        {
                                            m.pan_origin = Some((extent, e.position.x));
                                            m.navigate(extent, (j as f32 + 0.5) / 60.);
                                            cx.notify();
                                        }
                                    });
                                }
                            }))
                    }),
            );
        }
        row()
            .gap_1()
            .child(
                tool("history-back", I::ChevronLeft, "向前回看半个窗口")
                    .disabled(!can_pan || left <= 0.)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            l.sim_mut().monitor.step(false);
                            cx.notify()
                        })
                    })),
            )
            .child(
                track
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| {
                            s.log()
                                .update(cx, |l, _| l.sim_mut().monitor.pan_origin = None)
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|s, _, _, cx| {
                            s.log()
                                .update(cx, |l, _| l.sim_mut().monitor.pan_origin = None)
                        }),
                    ),
            )
            .child(
                tool("history-forward", I::ChevronRight, "向后移动半个窗口")
                    .disabled(!can_pan || right >= 1.)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            l.sim_mut().monitor.step(true);
                            cx.notify()
                        })
                    })),
            )
            .child(
                btn(
                    "history-latest",
                    if m.until.is_some() {
                        "回到最新"
                    } else {
                        "最新"
                    },
                )
                .disabled(m.until.is_none())
                .tooltip("只恢复曲线跟随，不改变日志暂停状态")
                .on_click(cx.listener(|s, _, _, cx| {
                    s.log().update(cx, |l, cx| {
                        l.sim_mut().monitor.unlock();
                        cx.notify()
                    })
                })),
            )
    }
    fn events(&self, mut panel: Div, p: Palette, cx: &Context<Self>) -> Div {
        let lab = self.tab().log.read(cx);
        let sim = lab.sim();
        let m = &sim.monitor;
        let mut filter = row().gap_1();
        for (i, name) in ["全部", "异常", "连接", "速率", "记录"]
            .into_iter()
            .enumerate()
        {
            filter = filter.child(
                mark(btn(("event-filter", i), name), m.category == i, p).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            l.sim_mut().monitor.category = i;
                            cx.notify()
                        });
                        cx.notify()
                    },
                )),
            );
        }
        panel = panel.child(filter);
        let mut rules = row().gap_1().child("停顿");
        for (i, values, index) in [
            (0, ["关闭", "3 秒", "5 秒", "10 秒", "30 秒"], m.quiet),
            (
                1,
                ["关闭", "1 KiB/s", "10 KiB/s", "100 KiB/s", "500 KiB/s"],
                m.burst,
            ),
        ] {
            if i == 1 {
                rules = rules.child(spacer()).child("突发");
            }
            rules = rules.child(choices(
                self.log(),
                btn(("event-rule", i), values[index]),
                values.map(String::from).to_vec(),
                index,
                cx,
                move |s, j, _, cx| {
                    s.log().update(cx, |l, cx| {
                        let m = &mut l.sim_mut().monitor;
                        m.change_rule(i, j);
                        cx.notify()
                    });
                    cx.notify()
                },
            ));
        }
        let mut radius = row().gap_1().child("前后");
        for (i, label) in ["5 秒", "10 秒", "30 秒"].into_iter().enumerate() {
            radius = radius.child(mark(btn(("radius", i), label), i == m.radius, p).on_click(
                cx.listener(move |s, _, _, cx| {
                    s.log().update(cx, |l, cx| {
                        l.sim_mut().monitor.radius = i;
                        cx.notify()
                    });
                    cx.notify()
                }),
            ));
        }
        panel = panel
            .child(rules)
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.sub)
                    .whitespace_normal()
                    .child("仅监测 RX · 突发需持续 2 秒 · 仅本会话有效"),
            )
            .child(
                radius.child(spacer()).child(
                    btn("read-events", "标为已读")
                        .disabled(!m.unread)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.log().update(cx, |l, cx| {
                                l.sim_mut().monitor.unread = false;
                                cx.notify()
                            });
                            cx.notify()
                        })),
                ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(p.sub)
                    .whitespace_normal()
                    .child("UTC · 仅回看同段已有采样 · 导出含全部收发"),
            );
        let mut n = 0;
        for a in &m.alerts {
            if !match m.category {
                1 => !a.info,
                2 => matches!(a.kind, "连接" | "打开失败"),
                3 => matches!(a.kind, "接收停顿" | "接收突发"),
                4 => a.kind == "自动记录",
                _ => true,
            } {
                continue;
            }
            n += 1;
            let id = a.number;
            let context = m
                .context(a)
                .and_then(|b| m.rows_in(b, sim.row_count()).map(|_| b));
            let label = if a.repeats > 1 {
                format!("{} ×{}", a.kind, a.repeats)
            } else {
                a.kind.to_string()
            };
            panel = panel
                .child(
                    row()
                        .border_t_1()
                        .border_color(p.edge)
                        .pt_2()
                        .child(mono(a.time.clone()).text_color(p.sub))
                        .child(
                            div()
                                .ml_2()
                                .text_color(if a.info { p.rx } else { p.bad })
                                .child(label),
                        )
                        .child(spacer())
                        .child(div().text_color(p.sub).child(if a.segment == 0 {
                            "离线".into()
                        } else {
                            format!("连接 #{}", a.segment)
                        })),
                )
                .child(div().whitespace_normal().child(a.message.clone()));
            match context {
                Ok(b) => {
                    panel = panel.child(
                        row()
                            .gap_1()
                            .child(
                                mono(format!(
                                    "{} 行 · {:.1} s",
                                    count(b.end - b.first),
                                    b.seconds
                                ))
                                .text_color(p.sub)
                                .text_size(px(12.)),
                            )
                            .child(spacer())
                            .child(
                                btn(("review", id), "回看")
                                    .disabled(lab.mode == Mode::Hex || lab.analysis().applying)
                                    .tooltip(if lab.mode == Mode::Hex {
                                        "切换到文本视图回看"
                                    } else {
                                        "叠加当前过滤，查看事件前后日志"
                                    })
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.log().update(cx, |l, cx| l.show_interval(b, cx));
                                        cx.notify()
                                    })),
                            )
                            .child(
                                btn(("event-export", id), "导出…")
                                    .disabled(self.tab().opts.export.busy)
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        let e = &mut s.tabs[s.active].opts.export;
                                        e.event = Some(b);
                                        e.scope = 4;
                                        e.note.clear();
                                        s.pane = Some(Pane::Export);
                                        cx.notify()
                                    })),
                            ),
                    );
                }
                Err(reason) => {
                    panel = panel.child(
                        div()
                            .text_color(p.sub)
                            .text_size(px(12.))
                            .whitespace_normal()
                            .child(reason),
                    )
                }
            }
        }
        if n == 0 {
            panel = panel.child(div().py_3().text_color(p.sub).child("该分类暂无事件"));
        }
        panel.child(
            div()
                .text_color(p.sub)
                .text_size(px(12.))
                .child(format!("当前 {} 条 · 保留最近 128 条 · UTC", n)),
        )
    }
    pub(super) fn monitor_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let sim = self.tab().log.read(cx).sim();
        let m = &sim.monitor;
        let mut panel = div()
            .track_focus(&self.rate_focus)
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.log().update(cx, |l, _| {
                        let m = &mut l.sim_mut().monitor;
                        m.dragging = false;
                        m.pan_origin = None;
                    })
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.log()
                        .update(cx, |l, _| l.sim_mut().monitor.dragging = false)
                }),
            )
            .flex()
            .flex_col()
            .gap_2()
            .px_2();
        if m.page == 0 {
            panel = panel.child(
                row().child(
                    btn("back-to-events", "返回通信事件")
                        .icon(icon(I::ChevronLeft))
                        .on_click(cx.listener(|s, _, _, cx| s.open_events(cx))),
                ),
            );
            return self.rate_analysis(panel, p, cx);
        }
        let mut tabs = motion::track(
            row().self_start().rounded_md().bg(p.bg).p(px(2.)).gap_1(),
            "monitor-page-mark",
            m.page.saturating_sub(1),
            motion::Mark::Segment,
            p,
        );
        for (i, label) in [
            (1usize, format!("通信事件 · {}", m.alerts.len())),
            (2usize, "日志观察".to_owned()),
        ] {
            tabs = tabs.child(
                segment(btn(("monitor-tab", i), label), m.page == i, p).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            l.sim_mut().monitor.page = i;
                            cx.notify()
                        });
                        cx.notify()
                    },
                )),
            );
        }
        panel = panel.child(tabs);
        if m.page == 2 {
            return self.watch_panel(panel, p, cx);
        }
        let serial = &self.tab().serial;
        if serial.kind != ports::Kind::Demo {
            let w = serial.water();
            let load = w.percent();
            let color = if load >= 90 {
                p.bad
            } else if load >= 70 {
                p.tx
            } else {
                p.sub
            };
            panel = panel.child(
                row()
                    .child(
                        btn(
                            "show-health",
                            if serial.show_health {
                                "收起链路健康"
                            } else {
                                "链路健康"
                            },
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            let v = &mut s.tabs[s.active].serial.show_health;
                            *v = !*v;
                            cx.notify()
                        })),
                    )
                    .child(spacer())
                    .child(mono(format!("缓冲 {load}%")).text_color(color))
                    .child(
                        div()
                            .text_color(if serial.boundaries > 0 { p.bad } else { p.sub })
                            .child(format!("  流中断 {}", serial.boundaries)),
                    ),
            );
            if serial.show_health {
                let mut details = div().flex().flex_col().gap_1().px_2().text_size(px(12.));
                for (label, value) in [
                    (
                        "接收 / 1 MiB",
                        format!("{} B · 峰值 {} B", count(w.bytes), count(w.peak_bytes)),
                    ),
                    (
                        "事件 / 4096",
                        format!("{} · 峰值 {}", w.events, w.peak_events),
                    ),
                    ("接收排队峰值", format!("{:.2} ms", w.peak_wait_us as f64 / 1000.)),
                    ("单次写入峰值", format!("{:.2} ms", w.peak_write_us as f64 / 1000.)),
                ] {
                    details = details.child(row().child(label).child(spacer()).child(mono(value)));
                }
                for (label, n) in transport::LineFault::LABELS.into_iter().zip(serial.faults) {
                    details =
                        details.child(row().child(label).child(spacer()).child(
                            mono(n.to_string()).text_color(if n > 0 { p.bad } else { p.sub }),
                        ));
                }
                panel = panel.child(
                    details.child(
                        div()
                            .text_color(p.sub)
                            .child("本次连接 · 按驱动标志计次，丢失字节数未知"),
                    ),
                );
            }
        }
        let panel = self.event_status(panel, p, cx);
        self.events(panel, p, cx)
    }

    fn rate_analysis(&self, mut panel: Div, p: Palette, cx: &Context<Self>) -> Div {
        let sim = self.tab().log.read(cx).sim();
        let m = &sim.monitor;
        let buckets = m.chart();
        let cursor = m
            .locked
            .as_ref()
            .map(|c| c.1)
            .or(m.hover)
            .filter(|&j| buckets[j].seconds > 0.);
        let peaks: [usize; 2] =
            std::array::from_fn(|i| buckets.iter().map(|b| b.peak[i]).max().unwrap_or(0));
        let mut spans = motion::track(
            row().rounded_md().bg(p.bg).p(px(2.)).gap_1(),
            "rate-span-mark",
            m.span,
            motion::Mark::Segment,
            p,
        );
        for (i, name) in ["1 分钟", "5 分钟", "15 分钟", "1 小时"]
            .into_iter()
            .enumerate()
        {
            spans = spans.child(segment(btn(("span", i), name), m.span == i, p).on_click(
                cx.listener(move |s, _, _, cx| {
                    s.log().update(cx, |l, _| {
                        let m = &mut l.sim_mut().monitor;
                        m.zoom(i);
                    });
                    cx.notify()
                }),
            ));
        }
        panel = panel.child(
            row().gap_2().child(spans).child(spacer()).child(
                btn(
                    "scale",
                    if m.common_scale {
                        "统一量程"
                    } else {
                        "独立量程"
                    },
                )
                .tooltip("切换 RX / TX 纵轴范围")
                .on_click(cx.listener(|s, _, _, cx| {
                    s.log().update(cx, |l, cx| {
                        let m = &mut l.sim_mut().monitor;
                        m.common_scale = !m.common_scale;
                        cx.notify()
                    })
                })),
            ),
        );

        for (i, _label, color) in [(0, "↓ RX", p.rx), (1, "↑ TX", p.tx)] {
            let peak = peaks[i];
            let ceiling = if m.common_scale {
                peaks[0].max(peaks[1])
            } else {
                peak
            };
            let pref=settings::desktop_prefs();
            let (unit,rate_unit)=if pref.bits {(0.125,"bit/s")}
             else if pref.decimal && ceiling>=1000000 {(1000000.,"MB/s")}
             else if pref.decimal && ceiling>=1000 {(1000.,"KB/s")}
             else if ceiling>=1048576 {(1048576.,"MiB/s")}
             else if ceiling>=1024 {(1024.,"KiB/s")}else{(1.,"B/s")};
            let max = (ceiling as f64 / unit * 1.08).ceil().max(1.);
            let scale = (max * unit) as f32;
            let measured = m.interval().map_or_else(
                || {
                    cursor.map_or_else(
                        || {
                            if m.until.is_some() {
                                buckets[59].peak[i]
                            } else {
                                sim.rate[i]
                            }
                        },
                        |j| buckets[j].peak[i],
                    )
                },
                |interval| interval.peak[i],
            );
            let seconds_empty = buckets.iter().all(|b| b.seconds == 0.);
            let value = |n: usize| {
                if seconds_empty {
                    "—".to_owned()
                } else if unit == 1. {
                    n.to_string()
                } else {
                    format!("{:.2}", n as f64 / unit)
                }
            };
            let seconds = buckets.iter().map(|b| b.seconds).sum::<f64>();
            let bytes = buckets.iter().map(|b| b.bytes[i]).sum::<usize>();
            let mean = bytes as f64 / seconds.max(0.001) / unit;
            let mean = if seconds_empty {
                "—".to_owned()
            } else if mean > 0. && mean < 0.01 {
                "<0.01".to_owned()
            } else {
                format!("{mean:.2}")
            };
            let boundaries = buckets.map(|b| b.boundary);
            let heights = buckets.map(|b| {
                if b.seconds == 0. {
                    None
                } else {
                    Some(76. * b.peak[i] as f32 / scale)
                }
            });
            let live_smooth = m.span == 0
                && m.until.is_none()
                && m.locked.is_none()
                && m.brush.is_none()
                && cursor.is_none()
                && sim.connected
                && !m.live_rates.data.is_empty();
            let log_entity = self.tab().log.clone();
            let live_now = if sim.connected && settings::motion_enabled() {
                Instant::now()
            } else {
                m.live_rates.data.back().map_or_else(Instant::now, |s| s.end)
            };
            let mut graph = row()
                .relative()
                .bg(p.chrome)
                .h(px(80.))
                .flex_1()
                .min_w_0()
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            if live_smooth {
                                let rates = &log_entity.read(cx).sim().monitor.live_rates;
                                rail_rates::paint_rates(
                                    bounds, rates, i, live_now, None, color, p.edge, window,
                                );
                                return;
                            }
                            let dx = bounds.size.width / 60.;
                            let mut grid = PathBuilder::stroke(px(1.));
                            for k in 0..=4 {
                                let x = bounds.origin.x + dx * (15 * k) as f32;
                                grid.move_to(point(x, bounds.origin.y));
                                grid.line_to(point(x, bounds.bottom()));
                            }
                            for k in [2., 40., 78.] {
                                let y = bounds.origin.y + px(k);
                                grid.move_to(point(bounds.origin.x, y));
                                grid.line_to(point(bounds.right(), y));
                            }
                            if let Ok(lines) = grid.build() {
                                window.paint_path(lines, p.edge);
                            }
                            let mut path = PathBuilder::stroke(px(1.5));
                            let mut area = PathBuilder::fill();
                            let base = bounds.bottom() - px(2.);
                            let mut connected = false;
                            let mut last_x = bounds.origin.x;
                            for (j, h) in heights.into_iter().enumerate() {
                                let Some(h) = h else {
                                    if connected {
                                        area.line_to(point(last_x, base));
                                        area.close();
                                    }
                                    connected = false;
                                    continue;
                                };
                                let x = bounds.origin.x + dx * j as f32;
                                let y = base - px(h);
                                if connected && !boundaries[j] {
                                    path.line_to(point(x, y));
                                    area.line_to(point(x, y));
                                } else {
                                    if connected {
                                        area.line_to(point(last_x, base));
                                        area.close();
                                    }
                                    path.move_to(point(x, y));
                                    area.move_to(point(x, base));
                                    area.line_to(point(x, y));
                                }
                                path.line_to(point(x + dx, y));
                                area.line_to(point(x + dx, y));
                                last_x = x + dx;
                                connected = true;
                            }
                            if connected {
                                area.line_to(point(last_x, base));
                                area.close();
                            }
                            if heights.iter().any(Option::is_some) {
                                if let Ok(fill_path) = area.build() {
                                    window.paint_path(fill_path, color.opacity(0.12));
                                }
                                if let Ok(stroke_path) = path.build() {
                                    window.paint_path(stroke_path, color);
                                }
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                );
            for (j, b) in buckets.into_iter().enumerate() {
                let h = if b.peak[i] == 0 {
                    0.
                } else {
                    (76. * b.peak[i] as f32 / scale).max(2.)
                };
                graph = graph.child(
                    div()
                        .id(("rate", i * 60 + j))
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_end()
                        .when(b.alerts > 0 || b.gap || b.boundary, |d| {
                            d.relative().child(
                                div().absolute().top_0().left_0().w_full().h(px(5.)).bg(
                                    if b.alerts > 0 {
                                        p.bad
                                    } else if b.boundary {
                                        p.blue
                                    } else {
                                        p.tx
                                    },
                                ),
                            )
                        })
                        .when(
                            m.brush
                                .is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&j)),
                            |d| d.bg(p.blue.opacity(0.14)),
                        )
                        .when(cursor == Some(j), |d| {
                            d.bg(p.blue.opacity(0.12)).border_l_1().border_color(p.blue)
                        })
                        .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                            if e.pressed_button == Some(MouseButton::Left)
                                && s.log().read(cx).sim().monitor.dragging
                            {
                                s.log().update(cx, |l, cx| {
                                    if l.sim_mut().monitor.drag_to(j) {
                                        cx.notify()
                                    }
                                });
                            }
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |s, _, _, cx| {
                                s.log().update(cx, |l, cx| l.finish_rate(j, cx))
                            }),
                        )
                        .when(b.seconds > 0., |d| {
                            d.cursor_pointer()
                                .on_hover(cx.listener(move |s, over: &bool, _, cx| {
                                    s.log().update(cx, |l, cx| {
                                        let m = &mut l.sim_mut().monitor;
                                        if m.locked.is_none() && (*over || m.hover == Some(j)) {
                                            m.hover = over.then_some(j);
                                            cx.notify()
                                        }
                                    })
                                }))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |s, _, w, cx| {
                                        s.rate_focus.focus(w, cx);
                                        s.log().update(cx, |l, cx| {
                                            l.sim_mut().monitor.begin_drag(j, i == 1);
                                            cx.notify()
                                        })
                                    }),
                                )
                        })
                        .child(div().h(px(h)).w_full().bg(color.opacity(0.12)))
                        .when(cursor == Some(j), |d| {
                            d.relative().child(
                                div()
                                    .absolute()
                                    .w(px(5.))
                                    .h(px(5.))
                                    .rounded_full()
                                    .bottom(px(h.max(1.) - 1.))
                                    .bg(color),
                            )
                        }),
                );
            }
            let tick = |v: String| mono(v).text_color(p.sub).text_size(px(11.));
            panel = panel
                .child(
                    row()
                        .gap_1()
                        .child(
                            div()
                                .text_color(color)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(if i == 0 {
                                    "↓ 接收 RX"
                                } else {
                                    "↑ 发送 TX"
                                }),
                        )
                        .child(
                            mono(format!("均 {}  峰 {}", mean, value(peak)))
                                .text_color(p.sub)
                                .text_size(px(11.)),
                        )
                        .child(spacer())
                        .child(
                            mono(value(measured))
                                .text_size(px(19.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color),
                        )
                        .child(tick(
                            rate_unit.into(),
                        )),
                )
                .child(
                    row()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .justify_between()
                                .w_8()
                                .h(px(86.))
                                .child(tick(max.to_string()))
                                .child(tick((max / 2.).to_string()))
                                .child(tick("0".into())),
                        )
                        .child(graph),
                );
        }
        let span = monitor::SPANS[m.span];
        let mut axis = row()
            .ml_8()
            .justify_between()
            .text_color(p.sub)
            .text_size(px(11.));
        for k in (1..=4).rev() {
            let sec = span * k / 4;
            axis = axis.child(mono(if sec >= 60 && sec.is_multiple_of(60) {
                format!("-{}m", sec / 60)
            } else if sec >= 60 {
                format!("-{}:{:02}", sec / 60, sec % 60)
            } else {
                format!("-{sec}s")
            }));
        }
        panel = panel.child(axis.child(if m.until.is_some() || !sim.connected {
            buckets.iter().rev().find(|b| b.seconds > 0.).map_or_else(
                || "无采样".into(),
                |b| simulation::clock_text(b.time)[..8].to_owned(),
            )
        } else {
            "现在".to_owned()
        }));
        panel = panel.child(self.history_nav(m, p, cx));
        if let Some(b) = m.interval().or_else(|| cursor.map(|j| buckets[j])) {
            panel = panel
                .child(
                    row()
                        .gap_1()
                        .text_size(px(12.))
                        .child(if m.brush.is_some() {
                            "区间"
                        } else {
                            "采样"
                        })
                        .child(mono(format!(
                            "{} – {} UTC",
                            simulation::clock_text(b.start),
                            simulation::clock_text(b.time)
                        )))
                        .child(spacer())
                        .when(m.locked.is_some(), |d| {
                            d.child(btn("unlock", "解锁").on_click(cx.listener(|s, _, _, cx| {
                                s.log().update(cx, |l, cx| {
                                    l.sim_mut().monitor.unlock();
                                    cx.notify()
                                })
                            })))
                        }),
                )
                .child(
                    mono(format!(
                        "RX {} B   TX {} B · {:.1} s",
                        count(b.bytes[0]),
                        count(b.bytes[1]),
                        b.seconds
                    ))
                    .text_size(px(12.))
                    .text_color(p.sub),
                );
            if b.boundary {
                panel = panel.child(div().text_color(p.blue).child("含重连边界 · 不计离线时长"));
            }
            if b.gap {
                panel = panel.child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.tx)
                        .child("采样延迟 · 速率按实际经过时间计算"),
                );
            }
            if b.alerts > 0 {
                let last = m.alerts.iter().find(|a| a.number == b.last_alert);
                let anchor = last.and_then(|a| a.anchor);
                let label = last.map_or("明细已过期".to_owned(), |a| {
                    format!("{} · {}", a.kind, a.message)
                });
                panel = panel.child(
                    row()
                        .gap_1()
                        .text_color(p.bad)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(format!("异常 {} · {}", b.alerts, label)),
                        )
                        .child(
                            btn("jump-alert", "定位最近异常")
                                .disabled(anchor.is_none())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some((row, tx)) = anchor {
                                        s.log().update(cx, |l, cx| l.locate_alert(row, tx, cx))
                                    }
                                })),
                        ),
                );
            }
            if m.locked.is_some() {
                for (i, name, color) in [(0, "RX", p.rx), (1, "TX", p.tx)] {
                    let v = b.bytes[i];
                    let avg = (v as f64 / b.seconds).round() as usize;
                    panel = panel.child(
                        row()
                            .gap_1()
                            .text_size(px(12.))
                            .child(mono(name).text_color(color))
                            .child(div().flex_1().min_w_0().truncate().child(format!(
                                "均 {} · 峰 {}",
                                rate_label(avg),
                                rate_label(b.peak[i])
                            )))
                            .child(
                                btn(
                                    ("jump-peak", i),
                                    if v > 0 {
                                        simulation::clock_text(b.origin[i].time)
                                    } else {
                                        "—".into()
                                    },
                                )
                                .disabled(v == 0)
                                .tooltip("定位该方向峰值采样内的第一条可见日志")
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        s.log().update(cx, |l, cx| l.locate_bucket(b, i == 1, cx))
                                    },
                                )),
                            ),
                    );
                }
                let lab = self.tab().log.read(cx);
                let invalid = m.rows_in(b, sim.row_count()).err();
                if let Some(reason) = invalid {
                    panel = panel.child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.sub)
                            .whitespace_normal()
                            .child(reason),
                    );
                }
                panel = panel.child(
                    row()
                        .gap_1()
                        .child(
                            btn("interval-filter", "仅看区间")
                                .disabled(
                                    invalid.is_some()
                                        || lab.analysis().applying
                                        || lab.mode == Mode::Hex,
                                )
                                .tooltip(if lab.mode == Mode::Hex {
                                    "请切换到文本视图筛选"
                                } else {
                                    "在已应用的过滤条件上叠加时间范围"
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.log().update(cx, |l, cx| l.show_interval(b, cx));
                                    cx.notify()
                                })),
                        )
                        .child(
                            btn("interval-export", "导出区间…")
                                .disabled(invalid.is_some() || self.tab().opts.export.busy)
                                .tooltip("选择格式，导出区间内全部收发数据")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    let e = &mut s.tabs[s.active].opts.export;
                                    e.scope = 3;
                                    e.note.clear();
                                    s.pane = Some(Pane::Export);
                                    cx.notify();
                                })),
                        )
                        .child(spacer())
                        .child(
                            mono(format!("{} 行", count(b.end.saturating_sub(b.first))))
                                .text_color(p.sub),
                        ),
                );
            }
        }
        panel = panel.child(
            row()
                .child(
                    div()
                        .flex_1()
                        .whitespace_normal()
                        .text_size(px(12.))
                        .text_color(p.sub)
                        .child(if !m.hint.is_empty() {
                            m.hint.clone()
                        } else if m.locked.is_some() {
                            "← → 移动 · Enter 定位 · Esc 解锁".into()
                        } else if buckets[59].seconds == 0. {
                            "等待采样".into()
                        } else {
                            "单击定位峰值 · 拖选区间 · 红标异常 / 橙标延迟".into()
                        }),
                )
                .when(!sim.live(), |d| {
                    d.child(btn("monitor-resume", "恢复跟随").on_click(
                        cx.listener(|s, _, _, cx| s.log().update(cx, |l, cx| l.resume(cx))),
                    ))
                }),
        );
        panel
    }

    fn event_status(&self, mut panel: Div, p: Palette, cx: &Context<Self>) -> Div {
        let sim = self.tab().log.read(cx).sim();
        let m = &sim.monitor;
        if let Some((time, reason)) = &m.failure {
            let e = &self.tab().opts.export;
            panel = panel
                .child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(p.bad.opacity(0.10))
                        .child(
                            row()
                                .text_color(p.bad)
                                .child("自动记录已停止")
                                .child(spacer())
                                .child(mono(format!("{time} UTC"))),
                        )
                        .child(div().whitespace_normal().child(reason.clone()))
                        .child(if sim.connected {
                            "串口仍在接收，停止期间的数据不会补写。"
                        } else {
                            "停止期间的数据不会补写。"
                        }),
                )
                .child(div().text_color(p.sub).child(format!(
                    "{} · {}",
                    if e.csv { "CSV" } else { "BIN" },
                    ["全部收发", "仅 RX", "仅 TX"][e.direction]
                )))
                .child(
                    row()
                        .gap_1()
                        .child("新目录")
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(widgets::input(&e.dir).small().disabled(sim.recorder.is_some())),
                        )
                        .child(
                            btn("change-dir", "更换…")
                                .disabled(sim.recorder.is_some())
                                .on_click(cx.listener(|s, _, w, cx| s.pick_record_folder(w, cx))),
                        ),
                )
                .child(
                    row()
                        .child(
                            btn("review-record", "分卷设置")
                                .on_click(cx.listener(|s, _, _, cx| s.pane(Pane::Export, cx))),
                        )
                )
                .when(e.note.starts_with("需要"), |v| {
                    v.child(div().text_color(p.bad).child(e.note.clone()))
                });
        } else {
            let stat = |name: &'static str, value: String| {
                row()
                    .h_6()
                    .child(div().text_color(p.sub).child(name))
                    .child(spacer())
                    .child(mono(value))
            };
            panel = panel
                .child(stat("日志缓存", format!("{} / 16 MiB", brief(sim.stored))))
                .child(
                    div().h(px(4.)).rounded_sm().bg(p.edge).child(
                        div()
                            .rounded_sm()
                            .h_full()
                            .bg(p.blue)
                            .w(relative(sim.stored as f32 / simulation::LIMIT as f32)),
                    ),
                )
                .child(
                    row().child("自动记录").child(spacer()).child(
                        btn(
                            "archive-link",
                            sim.recorder
                                .as_ref()
                                .map_or("未开启", archive::Recorder::state),
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.pane(Pane::Export, cx))),
                    ),
                );
        }
        panel =
            panel.child(
                row()
                    .border_t_1()
                    .border_color(p.edge)
                    .pt_1()
                    .child(
                        btn("alert-details", format!("异常记录 · {}", m.count))
                            .icon(icon(if m.expanded {
                                I::ChevronDown
                            } else {
                                I::ChevronRight
                            }))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.log().update(cx, |l, cx| {
                                    let m = &mut l.sim_mut().monitor;
                                    m.expanded = !m.expanded;
                                    cx.notify()
                                })
                            })),
                    )
                    .child(spacer())
                    .when(m.unread, |r| {
                        r.child(btn("acknowledge", "标为已读").text_color(p.bad).on_click(
                            cx.listener(|s, _, _, cx| {
                                s.log().update(cx, |l, cx| {
                                    l.sim_mut().monitor.unread = false;
                                    cx.notify()
                                })
                            }),
                        ))
                    }),
            );
        for alert in m.alerts.iter().filter(|a| !a.info).take(if m.expanded {
            32
        } else {
            usize::from(m.unread && m.failure.is_none())
        }) {
            panel = panel
                .child(
                    row()
                        .gap_2()
                        .child(mono(alert.time.clone()).text_color(p.sub))
                        .child(div().text_color(p.bad).child(alert.kind))
                        .child(spacer())
                        .child(
                            btn(
                                ("alert-log", alert.number),
                                if alert.anchor.is_some() {
                                    "定位日志"
                                } else {
                                    "暂无日志"
                                },
                            )
                            .disabled(alert.anchor.is_none())
                            .tooltip("定位异常发生时最近一条已入日志的记录")
                            .on_click(cx.listener({
                                let anchor = alert.anchor;
                                move |s, _, w, cx| {
                                    if let Some((row, tx)) = anchor {
                                        s.log().update(cx, |l, cx| {
                                            l.locate_alert(row, tx, cx);
                                            l.focus.focus(w, cx)
                                        });
                                        cx.notify()
                                    }
                                }
                            })),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .whitespace_normal()
                        .child(alert.message.clone()),
                );
        }
        panel.border_b_1().border_color(p.edge).pb_2()
    }
}

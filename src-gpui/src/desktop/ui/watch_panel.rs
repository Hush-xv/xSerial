use super::*;
use serial_core::watch::{Rule, Run};
fn dir(r: &Rule) -> &'static str {
    ["RX", "TX", "双向"][r.direction]
}
fn format_name(r: &Rule) -> &'static str {
    if r.hex {
        "HEX"
    } else {
        ["UTF-8", "ASCII", "GBK"][r.codec as usize]
    }
}
fn chart(run: &Run, span: u64, interval: bool, p: Palette, color: Hsla, small: bool) -> Div {
    let mut values = [0.; 60];
    let mut n = [0u64; 60];
    let mut gap = [false; 60];
    let end = run.until.unwrap_or_else(Instant::now);
    for b in run.bins.iter().rev() {
        let slot = end.saturating_duration_since(b.at).as_secs() / (span / 60);
        if slot >= 60 {
            break;
        }
        let j = 59 - slot as usize;
        gap[j] |= b.gap;
        if interval {
            values[j] += b.sum;
            n[j] += b.intervals as u64;
        } else {
            values[j] += b.count as f64;
            n[j] = span / 60;
        }
    }
    for (v, d) in values.iter_mut().zip(n) {
        *v /= d.max(1) as f64;
    }
    let peak = values.iter().copied().fold(0., f64::max).max(0.001);
    let h = if small { 18. } else { 68. };
    let mut plot = row().items_end().flex_1().min_w_0().h(px(h)).bg(p.chrome);
    for (i, v) in values.into_iter().enumerate() {
        plot = plot.child(
            div()
                .flex_1()
                .h(px(if gap[i] {
                    h
                } else if v > 0. {
                    ((v / peak) as f32 * h).max(2.)
                } else {
                    1.
                }))
                .bg(if gap[i] {
                    p.tx.opacity(0.4)
                } else if v > 0. {
                    color.opacity(0.8)
                } else {
                    p.edge
                }),
        );
    }
    if small {
        return plot;
    }
    row()
        .gap_2()
        .child(
            mono(format!("{:.2}", if peak == 0.001 { 0. } else { peak }))
                .text_color(p.sub)
                .text_size(px(11.)),
        )
        .child(plot)
}
impl Console {
    pub(super) fn watch_change(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut watch::Session)) {
        self.log().update(cx, |l, cx| {
            f(&mut l.sim_mut().watch);
            cx.notify()
        });
        self.regions.waveforms(cx);
        cx.notify()
    }
    fn edit_watch(&mut self, r: Rule, w: &mut Window, cx: &mut Context<Self>) {
        self.zen = false;
        self.pane = Some(Pane::Stats);
        self.log().update(cx, |l, cx| {
            let s = l.sim_mut();
            s.monitor.page = 2;
            s.watch.confirm = None;
            s.watch.message.clear();
            cx.notify()
        });
        self.tabs[self.active].watch_form.edit(r, w, cx);
        cx.notify()
    }
    pub(super) fn watch_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let l = self.tab().log.read(cx);
        let range = l.selection.range();
        let endpoints = l
            .doc
            .row_at(range.start)
            .zip(l.doc.row_at(range.end.saturating_sub(1)));
        let Some((first, last)) = endpoints
            .filter(|_| !range.is_empty() && range.len() <= 256 && range.end <= l.doc.byte_len())
        else {
            self.pane = Some(Pane::Stats);
            self.zen = false;
            self.log().update(cx, |l, cx| {
                l.sim_mut().monitor.page = 2;
                l.sim_mut().watch.message = "请选择 1–256 B".into();
                cx.notify()
            });
            return;
        };
        let codec = l.sim().codec.min(2);
        let bytes = l.doc.slice(range);
        let tx = l.sim().tx_at(first);
        if (first..=last).any(|i| l.sim().tx_at(i) != tx) {
            self.pane = Some(Pane::Stats);
            self.zen = false;
            self.log().update(cx, |l, cx| {
                l.sim_mut().monitor.page = 2;
                l.sim_mut().watch.message = "请选择同一方向的连续字节".into();
                cx.notify()
            });
            return;
        }
        let mut r = Rule {
            direction: tx as usize,
            codec,
            text: codec::decode(&bytes, codec),
            ..Default::default()
        };
        if l.mode == Mode::Hex
            || r.text.chars().any(char::is_control)
            || r.pattern().ok().as_deref() != Some(bytes.as_ref())
        {
            r.hex = true;
            r.text = bytes
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
        }
        self.edit_watch(r, w, cx)
    }
    fn watch_editor(&self, mut panel: Div, p: Palette, cx: &Context<Self>) -> Div {
        let f = &self.tab().watch_form;
        let r = f.read(cx);
        let mut kinds = row().gap_1().child("格式");
        for (i, label) in ["文本", "HEX"].into_iter().enumerate() {
            kinds = kinds.child(
                mark(btn(("watch-type", i), label), r.hex == (i == 1), p).on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(d) = &mut s.tabs[s.active].watch_form.draft {
                            d.hex = i == 1;
                            d.fold = false;
                        }
                        cx.notify()
                    },
                )),
            );
        }
        if !r.hex {
            kinds = kinds.child(spacer()).child(choices(
                self.log(),
                btn("watch-codec", format_name(&r)),
                ["UTF-8", "ASCII", "GBK"].map(String::from).to_vec(),
                r.codec as usize,
                cx,
                |s, i, _, cx| {
                    if let Some(d) = &mut s.tabs[s.active].watch_form.draft {
                        d.codec = i as u8;
                    }
                    cx.notify()
                },
            ));
        }
        let mut directions = row().gap_1().child("方向");
        for (i, label) in ["RX", "TX", "双向"].into_iter().enumerate() {
            directions = directions.child(
                mark(btn(("watch-dir", i), label), r.direction == i, p).on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(d) = &mut s.tabs[s.active].watch_form.draft {
                            d.direction = i;
                        }
                        cx.notify()
                    },
                )),
            );
        }
        panel = panel
            .child(if r.id == 0 {
                "新增观察项"
            } else {
                "编辑观察项"
            })
            .child(tools::input("名称", &f.name))
            .child(kinds)
            .child(tools::input("内容", &f.value))
            .child(directions);
        for (i, (label, on)) in [("忽略英文大小写", r.fold), ("仅单帧匹配", r.frame)]
            .into_iter()
            .enumerate()
        {
            if i == 0 && r.hex {
                continue;
            }
            panel = panel.child(
                row().child(
                    mark(btn(("watch-flag", i), label), on, p).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(d) = &mut s.tabs[s.active].watch_form.draft {
                                if i == 0 {
                                    d.fold = !d.fold
                                } else {
                                    d.frame = !d.frame
                                }
                            }
                            cx.notify()
                        },
                    )),
                ),
            );
        }
        let check = r.pattern().and_then(|v| {
            if r.name.chars().count() > 32 {
                Err("名称最多 32 字")
            } else {
                Ok(v.len())
            }
        });
        let reset = self
            .tab()
            .log
            .read(cx)
            .sim()
            .watch
            .rules
            .iter()
            .find(|v| v.id == r.id)
            .is_some_and(|old| {
                let mut a = old.clone();
                a.name = r.name.clone();
                a != r
            });
        let tip = match check {
            Ok(n) => format!(
                "{n} B · {}",
                if reset {
                    "规则已改变，保存将重置统计"
                } else if r.frame {
                    "按接收分帧或单次写入匹配"
                } else {
                    "留空名称时使用内容 · 不重叠匹配"
                }
            ),
            Err(e) => e.to_string(),
        };
        panel
            .child(
                div()
                    .text_color(if check.is_err() { p.bad } else { p.sub })
                    .whitespace_normal()
                    .child(tip),
            )
            .child(
                row()
                    .gap_2()
                    .child(spacer())
                    .child(
                        btn("watch-cancel", "取消").on_click(cx.listener(|s, _, _, cx| {
                            s.tabs[s.active].watch_form.draft = None;
                            cx.notify()
                        })),
                    )
                    .child(
                        Button::new("watch-save")
                            .small()
                            .primary()
                            .disabled(check.is_err())
                            .label(if r.id == 0 {
                                "开始观察"
                            } else if reset {
                                "重置并保存"
                            } else {
                                "保存"
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let rule = s.tab().watch_form.read(cx);
                                if rule.pattern().is_err() || rule.name.chars().count() > 32 {
                                    return;
                                }
                                s.watch_change(cx, |a| a.save(rule, reset));
                                if s.log().read(cx).sim().watch.message.is_empty() {
                                    s.tabs[s.active].watch_form.draft = None;
                                    s.log().update(cx, |l, cx| l.release_hold(false, cx));
                                }
                            })),
                    ),
            )
    }
    pub(super) fn watch_panel(&self, mut panel: Div, p: Palette, cx: &Context<Self>) -> Div {
        let sim = self.tab().log.read(cx).sim();
        let a = &sim.watch;
        if let Some(w) = &a.worker
            && w.failed
        {
            panel = panel.child(
                div()
                    .text_color(p.bad)
                    .child("观察线程已停止 · 请重新创建观察项"),
            )
        }
        if !a.message.is_empty() && (a.cache_open || a.detail.is_none() || self.tab().watch_form.draft.is_some()) {
            panel = panel.child(
                div()
                    .text_color(p.sub)
                    .whitespace_normal()
                    .child(a.message.clone()),
            );
        }
        if a.cache_open{return self.cache_panel(panel,p,cx)}
        if self.tab().watch_form.draft.is_some() {
            return self.watch_editor(panel, p, cx);
        }
        if self.tab().watch_form.numeric.is_some(){return self.number_editor(panel,p,cx)}
        let codec = sim.codec.min(2);
        if let Some(r) = a.rules.iter().find(|r| Some(r.id) == a.detail) {
            return self.watch_detail(panel, r, p, cx);
        }
        panel = panel.child(
            row()
                .child(format!("观察项  {} / 16", a.rules.len()+a.trend.channels.len()))
                .child(spacer())
                .child(btn("cache-panel","缓存").on_click(cx.listener(|s,_,_,cx|s.watch_change(cx,|a|a.cache_open = !a.cache_open))))
                .child(btn("new-value","＋ 数值").disabled(a.rules.len()+a.trend.channels.len()>=16).on_click(cx.listener(|s,_,w,cx|s.number_edit(w,cx))))
                .child(
                    btn("new-watch", "＋ 文本 / HEX")
                        .disabled(a.rules.len()+a.trend.channels.len() >= 16)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.edit_watch(
                                Rule {
                                    codec,
                                    ..Default::default()
                                },
                                w,
                                cx,
                            )
                        })),
                ),
        );

        if !a.trend.channels.is_empty(){panel=self.number_list(panel,p,cx);if a.rules.is_empty(){return panel;}}
        if a.rules.is_empty() {
            return panel.child(div().py_3().text_color(p.sub).whitespace_normal().child("选中日志文字或 HEX 字节，右键「添加到观察…」，也可以直接新增。仅统计开始后的数据。"));
        }
        for r in &a.rules {
            let id = r.id;
            let color = [p.rx, p.tx, p.blue][r.direction];
            let run = a.runs(id).and_then(|runs| runs.front());
            let status = if r.paused {
                "已暂停"
            } else if !sim.connected {
                "等待连接"
            } else if run.is_some_and(|v| v.missed > 0) {
                "有缺口"
            } else {
                "观察中"
            };
            let title = r.name.clone();
            panel = panel.child(
                row()
                    .border_t_1()
                    .border_color(p.edge)
                    .pt_1()
                    .child(
                        btn(
                            ("watch-open", id as usize),
                            format!("{}  ›", title.chars().take(15).collect::<String>()),
                        )
                        .tooltip(title)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.watch_change(cx, |a| {
                                a.detail = Some(id);
                                a.historical = None;
                                a.page = 0;
                                a.confirm = None;
                                a.message.clear()
                            })
                        })),
                    )
                    .child(spacer())
                    .child(div().text_color(color).child(format!(
                        "{} · {}",
                        dir(r),
                        format_name(r)
                    )))
                    .child(div().ml_2().text_color(p.sub).child(status)),
            );
            if let Some(v) = run {
                panel = panel.child(
                    row()
                        .gap_2()
                        .child(mono(format!("{} 次", v.stats.count)))
                        .child(chart(v, 60, false, p, color, true))
                        .child(mono(format!("{:.0} Hz", v.freq(Instant::now(), 1)))),
                );
                if let Some(h) = v.hits.front() {
                    panel = panel.child(
                        row()
                            .text_color(p.sub)
                            .child(simulation::clock_text(h.ms))
                            .child(spacer())
                            .child(interval(h)),
                    );
                }
            }
        }
        panel.child(
            div()
                .text_color(p.sub)
                .whitespace_normal()
                .child("点击名称查看详情 · 仅本会话有效"),
        )
    }
    fn watch_detail(&self, mut panel: Div, r: &Rule, p: Palette, cx: &Context<Self>) -> Div {
        let sim = self.tab().log.read(cx).sim();
        let a = &sim.watch;
        let id = r.id;
        let edit = r.clone();
        let toggle = r.clone();
        let reset = r.clone();
        panel =
            panel.child(
                row()
                    .gap_1()
                    .child(
                        btn("back-watch", "‹ 列表").on_click(cx.listener(|s, _, _, cx| {
                            s.watch_change(cx, |a| {
                                a.detail = None;
                                a.confirm = None;
                                a.message.clear()
                            })
                        })),
                    )
                    .child(spacer())
                    .child(btn("edit-watch", "编辑").on_click(
                        cx.listener(move |s, _, w, cx| s.edit_watch(edit.clone(), w, cx)),
                    ))
                    .child(
                        btn("pause-watch", if r.paused { "继续" } else { "暂停" }).on_click(
                            cx.listener(move |s, _, _, cx| {
                                s.watch_change(cx, |a| {
                                    let mut r = toggle.clone();
                                    r.paused = !r.paused;
                                    a.save(r, false)
                                })
                            }),
                        ),
                    )
                    .child(
                        btn("reset-watch", "重置").on_click(cx.listener(move |s, _, _, cx| {
                            s.watch_change(cx, |a| a.confirm = Some((id, false)))
                        })),
                    )
                    .child(btn("delete-watch", "删除").on_click(cx.listener(
                        move |s, _, _, cx| s.watch_change(cx, |a| a.confirm = Some((id, true))),
                    ))),
            );
        if let Some((_, delete)) = a.confirm {
            panel = panel.child(
                row()
                    .child("将清除该项统计")
                    .child(spacer())
                    .child(btn("cancel-delete", "取消").on_click(
                        cx.listener(|s, _, _, cx| s.watch_change(cx, |a| a.confirm = None)),
                    ))
                    .child(
                        btn(
                            "yes-delete",
                            if delete {
                                "确认删除"
                            } else {
                                "确认重置"
                            },
                        )
                        .text_color(p.bad)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.watch_change(cx, |a| {
                                if delete {
                                    a.remove(id)
                                } else {
                                    a.save(reset.clone(), true)
                                }
                            })
                        })),
                    ),
            );
        }
        panel = panel.child(
            div()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{} · {} · {}", r.name, dir(r), format_name(r))),
        );
        let Some(runs) = a.runs(id).filter(|v| !v.is_empty()) else {
            return panel.child("等待连接或采样");
        };
        let index = runs
            .iter()
            .position(|v| Some(v.segment) == a.historical)
            .unwrap_or(0);
        let run = &runs[index];
        let now = Instant::now();
        let stats = run.stats;
        let names: Vec<_> = runs
            .iter()
            .map(|v| {
                format!(
                    "连接 #{} · {}",
                    v.segment,
                    if v.until.is_some() {
                        "已结束"
                    } else if r.paused {
                        "暂停"
                    } else {
                        "当前"
                    }
                )
            })
            .collect();
        panel = panel.child(
            row()
                .child(choices(
                    self.log(),
                    btn("watch-run", names[index].clone()),
                    names,
                    index,
                    cx,
                    move |s, i, _, cx| {
                        s.watch_change(cx, |a| {
                            a.historical = a.runs(id).and_then(|rs| rs.get(i)).map(|v| v.segment);
                            a.page = 0
                        })
                    },
                ))
                .child(spacer())
                .child(mono(format!("{} 次", stats.count))),
        );
        if run.missed > 0 {
            panel = panel.child(
                div()
                    .text_color(p.bad)
                    .child(format!("统计不完整 · 未分析 {} B", run.missed)),
            );
        }
        let hz = |t| run.freq(now, t);
        panel = panel
            .child(mono(format!(
                "1 s  {:.0} Hz    10 s  {:.1} Hz    60 s  {:.2} Hz",
                hz(1),
                hz(10),
                hz(60)
            )))
            .child(
                row()
                    .child(mono(format!(
                        "平均 {:.2} Hz",
                        stats.count as f64 / run.seconds(now).max(0.001)
                    )))
                    .child(spacer())
                    .child(mono(if let Some(h) = run.hits.front() {
                        format!(
                            "{:.1} 秒前",
                            now.saturating_duration_since(h.time).as_secs_f64()
                        )
                    } else {
                        "暂无匹配".into()
                    })),
            );
        let mut line = row().gap_1();
        for (i, name) in ["频率 Hz", "间隔 ms"].into_iter().enumerate() {
            line = line.child(
                mark(btn(("watch-plot", i), name), a.intervals == (i == 1), p).on_click(
                    cx.listener(move |s, _, _, cx| s.watch_change(cx, |a| a.intervals = i == 1)),
                ),
            );
        }
        let spans = ["1 分钟", "5 分钟", "15 分钟", "1 小时"];
        line = line.child(spacer()).child(choices(
            self.log(),
            btn("watch-span", spans[a.seconds]),
            spans.map(String::from).to_vec(),
            a.seconds,
            cx,
            |s, i, _, cx| s.watch_change(cx, |a| a.seconds = i),
        ));
        panel = panel.child(line).child(chart(
            run,
            monitor::SPANS[a.seconds],
            a.intervals,
            p,
            [p.rx, p.tx, p.blue][r.direction],
            false,
        ));
        if stats.intervals > 0 {
            panel = panel
                .child(mono(format!(
                    "平均 {:.2} ms    极差 {:.2} ms",
                    stats.sum / stats.intervals as f64,
                    stats.max - stats.min
                )))
                .child(mono(format!(
                    "最小 {:.2} ms    最大 {:.2} ms",
                    stats.min, stats.max
                )));
        } else {
            panel = panel.child(div().text_color(p.sub).child("间隔需同方向不同批次命中"))
        }
        let window = sim.monitor.interval().and_then(|b| b.window);
        if let Some((lo, hi)) = window {
            let n = run
                .bins
                .iter()
                .filter(|b| b.at >= lo && b.at < hi)
                .map(|b| b.count)
                .sum::<u64>();
            panel = panel.child(
                div()
                    .text_color(p.sub)
                    .child(format!("监视器选区 · 已保留秒桶 {n} 次")),
            );
        }
        panel = panel.child(div().text_size(px(12.)).text_color(p.sub).truncate().child(
            if a.message.is_empty() {
                "点击定位查看原文 · End 恢复跟随".to_string()
            } else {
                a.message.clone()
            },
        ));
        let page = a.page.min(run.hits.len().saturating_sub(1) / 10);
        panel = panel.child(
            row()
                .border_t_1()
                .border_color(p.edge)
                .child(format!("最近命中 · UTC  {}", page + 1))
                .child(spacer())
                .child(
                    btn("watch-prev", "较新")
                        .disabled(page == 0)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.watch_change(cx, |a| a.page = page.saturating_sub(1))
                        })),
                )
                .child(
                    btn("watch-next", "较早")
                        .disabled(run.hits.len() <= (page + 1) * 10)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.watch_change(cx, |a| a.page = page + 1)
                        })),
                ),
        );
        let len = r.pattern().map_or(0, |v| v.len());
        for &hit in run.hits.iter().skip(page * 10).take(10) {
            panel = panel.child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .text_color(if hit.tx { p.tx } else { p.rx })
                            .child(if hit.tx { "TX" } else { "RX" }),
                    )
                    .child(mono(simulation::clock_text(hit.ms)))
                    .child(spacer())
                    .child(mono(interval(&hit)).text_color(p.sub))
                    .child(
                        btn(
                            (
                                if hit.tx { "watch-tx" } else { "watch-rx" },
                                hit.end as usize,
                            ),
                            "定位",
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.log().update(cx, |l, cx| l.watch_locate(hit, len, cx));
                            cx.notify()
                        })),
                    ),
            );
        }
        panel
    }
}
fn interval(hit: &serial_core::watch::Hit) -> String {
    if hit.same {
        "同批次".into()
    } else {
        hit.delta.map_or_else(
            || "—".into(),
            |d| format!("{:.2} ms", d.as_secs_f64() * 1000.),
        )
    }
}

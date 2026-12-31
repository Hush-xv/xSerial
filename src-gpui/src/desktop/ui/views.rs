use super::*;
impl Console {
    pub(in crate::desktop) fn filter_panel(&mut self, highlight: bool, cx: &mut Context<Self>) {
        let was_zen = self.zen;
        self.zen = false;
        let close = !was_zen && self.pane == Some(Pane::Filter) && self.highlights == highlight;
        self.highlights = highlight;
        self.pane = (!close).then_some(Pane::Filter);
        self.note.clear();
        cx.notify()
    }
    pub(in crate::desktop) fn change_view(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search = false;
        self.note.clear();
        self.tabs[self.active].naming = None;
        let draft = self.tab().draft_rules(cx);
        let log = self.log();
        if index >= log.read(cx).analysis().views.len() {
            return;
        }
        let Some(v) = log.update(cx, |l, cx| {
            let top = if l.mode == Mode::Flow {
                l.flow_top()
            } else {
                let n = probe::first_row(l, cx).unwrap_or_default();
                if l.mode == Mode::Hex {
                    n * l.hex_stride()
                } else {
                    l.doc.start(l.source(n))
                }
            };
            let mode = l.mode;
            let selection = l.selection.clone();
            let a = l.analysis_mut();
            if index >= a.views.len() {
                return None;
            }
            let cur = a.active.min(a.views.len().saturating_sub(1));
            let prev = &mut a.views[cur];
            prev.anchor = top;
            if mode != Mode::Hex && cur != 1 {
                prev.mode = mode;
            }
            prev.draft = draft;
            prev.selection = selection;
            a.interval=None;
            a.active = index;
            let v = a.views[index].clone();
            l.freeze();
            l.mode = v.mode;
            l.prepare(w, cx);
            l.project(v.criteria.clone(), cx);
            Some(v)
        }) else {
            return;
        };
        self.table_only = false;
        let tab = &mut self.tabs[self.active];
        tab.wrap = v.mode == Mode::Flow;
        tab.rules = v.draft;
        self.sync_terms(w, cx);
        cx.notify()
    }
    pub(in crate::desktop) fn term(
        value: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("输入关键词或正则"));
        input.update(cx, |s, cx| s.set_value(value.to_string(), w, cx));
        cx.subscribe(&input, |s, _, _: &InputEvent, cx| {
            s.note.clear();
            cx.notify()
        })
        .detach();
        input
    }
    pub(super) fn sync_terms(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        let mut patterns = tab.rules.patterns.clone();
        if patterns.is_empty() {
            patterns.push(String::new())
        }
        tab.terms = patterns
            .into_iter()
            .map(|v| Self::term(&v, w, cx))
            .collect()
    }
    pub(super) fn name_view(
        &mut self,
        old: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.zen = false;
        self.pane = Some(Pane::Filter);
        self.highlights = false;
        self.note.clear();
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("视图名称 · 最多 20 字"));
        input.update(cx, |e, cx| {
            if let Some(name) = &old {
                e.set_value(name.clone(), w, cx)
            }
            e.focus(w, cx);
        });
        self.tabs[self.active].naming = Some((input, old));
        cx.notify()
    }
    pub(super) fn save_view(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        let Some((input, old)) = &tab.naming else {
            return;
        };
        let title = input.read(cx).value().trim().to_string();
        let a = tab.log.read(cx).analysis();
        if title.is_empty() || title.chars().count() > 20 || title.contains(char::is_control) {
            self.note = "请输入 1–20 字的视图名称".into();
        } else if a
            .views
            .iter()
            .any(|v| v.title == title && old.as_ref() != Some(&v.title))
        {
            self.note = "视图名称已存在".into()
        } else if let Some(old) = old {
            tab.log.update(cx, |l, cx| {
                if let Some(v) = l
                    .analysis_mut()
                    .views
                    .iter_mut()
                    .skip(4)
                    .find(|v| v.title == *old)
                {
                    v.title = title
                }
                cx.notify()
            });
            self.tabs[self.active].naming = None;
            self.note.clear()
        } else {
            self.apply_rules(true, w, cx)
        }
        cx.notify();
    }
    pub(super) fn reset_filter(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.log().update(cx,|l,_|l.analysis_mut().interval=None);
        self.tabs[self.active].rules = Criteria::all();
        self.sync_terms(w, cx);
        self.apply_rules(false, w, cx)
    }
    pub(super) fn apply_rules(&mut self, save: bool, w: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        let c = tab.draft_rules(cx);
        if let Err(err) = c.validate(tab.log.read(cx).doc.lines()) {
            self.note = err;
            cx.notify();
            return;
        }
        self.note.clear();
        if save {
            let i = tab.log.update(cx, |l, cx| {
                let mode = if l.mode == Mode::Flow {
                    Mode::Flow
                } else {
                    Mode::B
                };
                let a = l.analysis_mut();
                if a.views.len() >= 10 {
                    return None;
                }
                a.split = true;
                let i = a.views.len();
                let name = tab.naming.as_ref()?.0.read(cx).value().trim().to_string();
                a.views.push(View::new(&name, c, mode));
                cx.notify();
                Some(i)
            });
            if let Some(i) = i {
                self.pane = None;
                self.change_view(i, w, cx)
            } else {
                self.note = "视图已达到上限".into()
            }
        } else {
            self.commit_filter(c, w, cx)
        }
        cx.notify()
    }
    fn commit_filter(&mut self, c: Criteria, w: &mut Window, cx: &mut Context<Self>) {
        let wrap = self.tab().wrap;
        self.log().update(cx, |l, cx| {
            if l.mode == Mode::Hex {
                l.mode = if wrap { Mode::Flow } else { Mode::B };
                l.analysis_mut().active = 0;
                l.prepare(w, cx)
            }
            let a = l.analysis_mut();
            a.views[a.active].criteria = c.clone();
            l.project(c, cx)
        });
    }
    fn choose_direction(&mut self, i: usize, panel: bool, w: &mut Window, cx: &mut Context<Self>) {
        let t = &mut self.tabs[self.active];
        let a = t.log.read(cx).analysis();
        let mut applied = a.views[a.active].criteria.clone();
        if panel || t.rules.direction == applied.direction {
            t.rules.direction = i;
        }
        if !panel {
            // Keep unsaved sidebar terms out of a quick direction change.
            applied.direction = i;
            self.commit_filter(applied, w, cx);
        }
        cx.notify()
    }
    pub(super) fn directions(&self, p: Palette, wide: bool, cx: &Context<Self>) -> Div {
        let mut d = row().p(px(2.)).rounded_md().bg(p.bg);
        let a = self.tab().log.read(cx).analysis();
        let direction = if wide {
            self.tab().rules.direction
        } else {
            a.views[a.active].criteria.direction
        };
        d = motion::track(d, if wide { "filter-direction" } else { "log-direction" },
            direction, motion::Mark::Segment, p);
        for (i, label) in ["全部", "↓ RX", "↑ TX"].iter().enumerate() {
            d = d.child(
                segment(
                    btn(("dir", i), *label).w(px(if wide {
                        96.
                    } else {
                        51. * settings::current().scale().max(1.)
                    })),
                    direction == i,
                    p,
                )
                .when(direction == i && i != 0, |b| {
                    let tone=if i==1 {p.rx}else{p.tx};
                    let tint = p.tint(tone);
                    b.text_color(tint.ink).bg(tint.selected).border_1().border_color(tint.edge)
                })
                .on_click(cx.listener(move |s, _, w, cx| s.choose_direction(i, wide, w, cx))),
            )
        }
        d
    }
    pub(super) fn header(&self, p: Palette, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let log = self.tab().log.read(cx);
        let a = log.analysis();
        let sim = log.sim();
        let h = band(p, 36.)
            .px(px(16.))
            .bg(prism::panel(p.chrome, 0.80))
            .gap_0()
            .text_color(p.sub)
            .text_size(px(12.));
        if log.mode == Mode::Hex {
            let (_, w, ascii) = log.hex_geometry();
            let mut h = self.headings(h, Grid::Hex, log.hex_widths(), p, cx);
            for n in 0..log.hex_stride() {
                if n != 0 && n % 8 == 0 {
                    h = h.child(div().w(px(12.)))
                }
                h = h.child(mono(format!("{n:02X}")).text_center().w(px(w)).when(
                    !log.selection.range().is_empty() && n == a.byte_origin % log.hex_stride(),
                    |d| d.font_weight(FontWeight::BOLD).text_color(p.blue),
                ))
            }
            return self.column_menu(
                h.when(ascii, |d| d.child(mono("ASCII").pl_3())),
                Grid::Hex,
                cx,
            );
        }
        let label = if !sim.connected {
            "已断开".into()
        } else if a.applying {
            "过滤中…".into()
        } else if log.filtered() {
            format!("{} / {} 行", log.displayed(), log.doc.lines())
        } else {
            format!("{} 行", log.doc.lines())
        };
        let limit = log.pan_limit();
        let page = (width - sim.meta_width() - 64.).max(60.);
        let space = (width - sim.meta_width() - if limit > 0. { 54. } else { 0. })
            / settings::current().scale().max(1.);
        let h = self
            .headings(h, Grid::Text, sim.text_widths(), p, cx)
            .child(div().pl_1().child("内容"))
            .when(limit > 0., |d| {
                d.child(
                    tool("pan-left", I::ArrowLeft, "向左翻页 · Shift+滚轮")
                        .disabled(a.pan.get() <= 0.)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.log().update(cx, |l, cx| l.pan_by(-page, cx))
                        })),
                )
                .child(
                    tool("pan-right", I::ArrowRight, "还有内容 · 向右翻页")
                        .disabled(a.pan.get() >= limit)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.log().update(cx, |l, cx| l.pan_by(page, cx))
                        })),
                )
            })
            .child(spacer())
            .when(space >= 410., |d| d.child(self.directions(p, false, cx)))
            .when((275. ..410.).contains(&space), |d| {
                let dir = a.views[a.active].criteria.direction;
                d.child(choices(
                    self.log(),
                    crate::desktop::ui::widgets::action("compact-direction")
                        .small()
                        .label(["全部", "↓ RX", "↑ TX"][dir]),
                    vec!["全部".into(), "↓ RX".into(), "↑ TX".into()],
                    dir,
                    cx,
                    |s, i, w, cx| s.choose_direction(i, false, w, cx),
                ))
            })
            .when(space >= 255., |d| {
                d.child(
                    mark(
                        btn(
                            "filter-btn",
                            if log.filtered() {
                                let c = &a.criteria;
                                format!(
                                    "过滤 {}",
                                    (c.patterns.iter().filter(|s| !s.is_empty()).count()
                                        + usize::from(c.direction != 0)
                                        + usize::from(c.recent != 0 || !c.future))
                                    .max(1)
                                )
                            } else {
                                "过滤".to_owned()
                            },
                        )
                        .icon(icon(I::ListFilter))
                        .tooltip("过滤与高亮 · Ctrl+Shift+F"),
                        log.filtered() || self.pane == Some(Pane::Filter) && !self.highlights,
                        p,
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.filter_panel(false, cx))),
                )
            })
            .when(space > 490., |d| {
                d.child(
                    btn("highlight", "高亮")
                        .icon(icon(I::Highlighter))
                        .on_click(cx.listener(|s, _, _, cx| s.filter_panel(true, cx))),
                )
            })
            .when(space > 560., |d| {
                const TIMEOUTS: [u64; 5] = [200, 500, 1000, 2000, 5000];
                let timeout_ms = a.tx_timeout_ms;
                let timeout_label = if timeout_ms >= 1000 && timeout_ms.is_multiple_of(1000) {
                    format!("{}s", timeout_ms / 1000)
                } else {
                    format!("{timeout_ms}ms")
                };
                let cur_idx = TIMEOUTS
                    .iter()
                    .position(|&v| v == timeout_ms)
                    .unwrap_or(1);
                d.child(
                    mark(
                        btn("tx-latency", "耗时").tooltip(format!(
                            "显示 TX → RX 事务响应耗时与无响应标记（当前超时 {timeout_label}）"
                        )),
                        a.tx_latency,
                        p,
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            let a = l.analysis_mut();
                            a.tx_latency = !a.tx_latency;
                            cx.notify();
                        });
                        cx.notify();
                    })),
                )
                .when(a.tx_latency, |r| {
                    r.child(choices(
                        self.log(),
                        btn("tx-timeout", timeout_label)
                            .tooltip("切换事务无响应超时阈值（适配快速 MCU 与慢速 AT/Modbus）"),
                        ["200 ms", "500 ms", "1 s", "2 s", "5 s"]
                            .map(String::from)
                            .to_vec(),
                        cur_idx,
                        cx,
                        |s, i, _, cx| {
                            if let Some(&ms) = TIMEOUTS.get(i) {
                                s.log().update(cx, |l, cx| {
                                    l.analysis_mut().tx_timeout_ms = ms;
                                    l.status = format!(
                                        "事务耗时超时阈值已设为 {}",
                                        if ms >= 1000 {
                                            format!("{} s", ms / 1000)
                                        } else {
                                            format!("{ms} ms")
                                        }
                                    );
                                    cx.notify();
                                });
                                cx.notify();
                            }
                        },
                    ))
                })
            })
            .when(space > 655., |d| d.child(sep(p)).child(mono(label).mx_2()))
            .when(space > 260., |d| {
                let bm_count = a.bookmarks.len();
                d.when(bm_count > 0, |r| {
                    r.child(
                        btn("next-bookmark", format!("书签 {bm_count}"))
                            .text_color(p.blue)
                            .tooltip("跳转到下一条书签 · F2（Shift+F2 上一条）")
                            .on_click(cx.listener(|s, _, _, cx| s.jump_bookmark(false, cx))),
                    )
                })
                .child(
                    tool("star-row", I::Bookmark, "切换当前行书签")
                        .on_click(cx.listener(|s, _, _, cx| s.bookmark(cx))),
                )
            });
        self.column_menu(h, Grid::Text, cx)
    }
    pub(super) fn bookmark(&self, cx: &mut Context<Self>) {
        self.log().update(cx, |l, cx| {
            let i = if l.mode == Mode::Hex {
                l.doc.row_at(l.selection.range().start)
            } else {
                l.found.or(l.analysis().selected)
            };
            if let Some(i) = i {
                let b = &mut l.analysis_mut().bookmarks;
                l.status = if b.insert(i) {
                    "已添加书签".into()
                } else {
                    b.remove(&i);
                    "已移除书签".into()
                }
            } else {
                l.status = "请点选日志行".into()
            }
            cx.notify()
        })
    }
    pub(in crate::desktop) fn jump_bookmark(&self, prev: bool, cx: &mut Context<Self>) {
        self.log().update(cx, |l, cx| {
            let lines = l.doc.lines();
            let (has_any, target) = {
                let a = l.analysis();
                let is_vis = |&row: &usize| row < lines && l.visible(row).is_some();
                if a.bookmarks.is_empty() {
                    (false, None)
                } else {
                    let cur = a.selected.or(l.found);
                    let picked = if prev {
                        cur.and_then(|c| a.bookmarks.range(..c).rev().copied().find(is_vis))
                            .or_else(|| a.bookmarks.iter().rev().copied().find(is_vis))
                    } else {
                        cur.and_then(|c| {
                            a.bookmarks
                                .range((std::ops::Bound::Excluded(c), std::ops::Bound::Unbounded))
                                .copied()
                                .find(is_vis)
                        })
                        .or_else(|| a.bookmarks.iter().copied().find(is_vis))
                    };
                    (true, picked)
                }
            };
            if let Some(row) = target {
                l.freeze();
                l.analysis_mut().selected = Some(row);
                l.found = Some(row);
                if l.mode == Mode::B
                    && let Some(vis) = l.visible(row)
                {
                    l.set_desktop_pan(0.);
                    l.scroll_to_row(vis, ScrollStrategy::Center, true, cx);
                } else {
                    let pos = l.doc.start(row);
                    l.seek(pos, cx);
                }
                l.status = format!("已跳转至书签 · 第 {} 行", row + 1);
            } else if has_any {
                l.status = "所有书签已被当前过滤隐藏".into();
            } else {
                l.status = "暂无书签 · 点击书签图标添加".into();
            }
            cx.notify();
        });
    }
    pub(super) fn split(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let log = self.tab().log.read(cx);
        if !log.analysis().split && log.mode == Mode::Hex && log.analysis().active != 1 {
            self.change_view(1, w, cx)
        }
        self.table_only = false;
        self.log().update(cx, |l, cx| {
            l.analysis_mut().split = !l.analysis().split;
            if l.analysis().split {
                l.freeze();
                if l.mode != Mode::Hex
                    && let Some(i) = l.analysis().selected.or_else(|| {
                        if !l.sim().sample_mode {
                            return l.doc.lines().checked_sub(1);
                        }
                        l.analysis()
                            .samples
                            .iter()
                            .find(|sample| l.analysis().bookmarks.contains(&sample.row))
                            .or(l.analysis().samples.last())
                            .map(|s| s.row)
                    })
                {
                    l.link(i, true, cx);
                    l.link(i, false, cx)
                }
            }
            cx.notify()
        })
    }
    pub(super) fn search_bar(&self, p: Palette, width: f32, cx: &mut Context<Self>) -> Div {
        let l = self.tab().log.read(cx);
        let a = l.analysis();
        let hex = l.mode == Mode::Hex;
        let label = if let Some(progress) = &a.progress {
            if hex {
                "查找中…".into()
            } else {
                format!("{}%", progress.load(Ordering::Relaxed))
            }
        } else if !l.status.is_empty() && a.hits.is_empty() && !l.query.read(cx).value().is_empty()
        {
            l.status.clone()
        } else if a.hits.is_empty() {
            "0 / 0".into()
        } else {
            format!("{} / {}", a.current + 1, a.hits.len())
        };
        let tier = self.fit_level(2, width, [680., 800., 930.], cx);
        self.fit_band(2, tier, band(p, 44.), cx)
            .gap_1()
            .child(
                btn("search-kind", if hex { "HEX 字节" } else { "文本" })
                    .icon(icon(I::ChevronDown))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.set_mode(if hex { Mode::B } else { Mode::Hex }, w, cx)
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .max_w(px(if hex { 520. } else { 343. }))
                    .min_w_0()
                    .child(widgets::input(&l.query).small().cleanable(true)),
            )
            .when(!hex, |d| {
                d.child(
                    mark(btn("case", "Aa"), a.case, p)
                        .tooltip("区分大小写")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.log().update(cx, |l, cx| {
                                l.analysis_mut().case = !l.analysis().case;
                                l.lookup(false, true, cx)
                            })
                        })),
                )
                .child(
                    mark(btn("re", ".*"), a.regex, p)
                        .tooltip("正则表达式")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.log().update(cx, |l, cx| {
                                l.analysis_mut().regex = !l.analysis().regex;
                                l.lookup(false, true, cx)
                            })
                        })),
                )
            })
            .child(
                mono(label)
                    .max_w(px(if tier == 0 { 78. } else { 180. }))
                    .truncate()
                    .text_color(p.ink)
                    .mx_2(),
            )
            .when(a.progress.is_some(), |d| {
                d.child(
                    btn("cancel-scan", "取消")
                        .tooltip("取消查找，保留查询和过滤条件")
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.log().update(cx, |l, cx| {
                                l.clear_results();
                                l.status = "已取消".into();
                                cx.notify()
                            })
                        })),
                )
            })
            .child(tool("prev", I::ArrowUp, "上一处 Shift+F3").on_click(
                cx.listener(|s, _, _, cx| s.log().update(cx, |l, cx| l.lookup(true, false, cx))),
            ))
            .child(tool("next", I::ArrowDown, "下一处 F3").on_click(
                cx.listener(|s, _, _, cx| s.log().update(cx, |l, cx| l.lookup(false, false, cx))),
            ))
            .when(tier >= 2, |d| {
                d.child(sep(p))
                    .child(div().text_color(p.sub).child(if hex {
                        "原始字节流 · 跨行匹配"
                    } else {
                        "仅当前视图"
                    }))
                    .child(spacer())
                    .when(tier == 3 && !hex, |d| {
                        d.child(
                            div()
                                .text_color(p.sub)
                                .text_size(px(12.))
                                .child("Shift + F3 上一处      F3 下一处"),
                        )
                    })
            })
            .when(hex, |d| {
                d.child(tool("copy-bytes", I::Copy, "复制选中字节").on_click(
                    cx.listener(|s, _, _, cx| s.log().update(cx, |l, cx| l.copy_selection(cx))),
                ))
            })
            .child(
                tool("close-search", I::X, "关闭查找 Esc").on_click(cx.listener(|s, _, w, cx| {
                    s.search = false;
                    s.log().update(cx, |l, cx| {
                        l.clear_results();
                        l.focus.focus(w, cx);
                        cx.notify()
                    });
                    cx.notify()
                })),
            )
    }
    pub(super) fn inspector(&self, p: Palette, width: f32, cx: &mut Context<Self>) -> Div {
        let l = self.tab().log.read(cx);
        let r = l.selection.range();
        let a = l.analysis();
        let mut d =
            div()
                .w(px(width))
                .flex_shrink_0()
                .h_full()
                .bg(p.panel)
                .border_l_1()
                .border_color(p.edge)
                .child(
                    band(p, 36.)
                        .bg(p.chrome)
                        .child("字节检查器")
                        .child(spacer())
                        .child(tool("close-inspector", I::X, "收起字节检查器").on_click(
                            cx.listener(|s, _, _, cx| {
                                s.tabs[s.active].inspector = Some(false);
                                cx.notify()
                            }),
                        )),
                );
        if r.is_empty() {
            return d.child(div().p_4().text_color(p.sub).child("单击或拖选字节"));
        }
        let bytes = l.doc.slice(r.start..r.end.min(r.start + 8));
        let mut body = div()
            .id("byte-info")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                row()
                    .text_color(p.sub)
                    .child("选中范围")
                    .child(spacer())
                    .child(mono(format!("{} B", r.len()))),
            )
            .child(mono(if r.len() == 1 {
                format!("0x{:04X}", r.start)
            } else {
                format!("0x{:04X} – 0x{:04X}", r.start, r.end - 1)
            }))
            .when(r.len() == 1, |d| {
                d.child(
                    row()
                        .gap_3()
                        .child(
                            mono(format!("0x{:02X}", bytes[0]))
                                .text_size(px(18.))
                                .text_color(p.blue)
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(div().text_color(p.sub).child(match bytes[0] {
                            0 => "NUL · 空字符".into(),
                            9 => "TAB · 制表符".into(),
                            10 => "LF · 换行".into(),
                            13 => "CR · 回车".into(),
                            27 => "ESC · 转义".into(),
                            32 => "SPACE · 空格".into(),
                            127 => "DEL · 删除".into(),
                            b if b.is_ascii_graphic() => format!("ASCII  {}", char::from(b)),
                            b if b.is_ascii() => "ASCII 控制字符".into(),
                            _ => "非 ASCII 字节".into(),
                        })),
                )
            })
            .when(r.len() > 1, |d| {
                d.child(
                    mono(format!(
                        "{}{}",
                        hexstr(&bytes),
                        if r.len() > 8 { " …" } else { "" }
                    ))
                    .text_color(p.blue),
                )
            })
            .when(matches!(r.len(), 2 | 4 | 8), |d| {
                d.child(
                    row()
                        .child(div().text_color(p.sub).child("字节序"))
                        .child(spacer())
                        .child(mark(btn("little", "小端"), !a.big, p).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.log().update(cx, |l, cx| {
                                    l.analysis_mut().big = false;
                                    cx.notify()
                                })
                            },
                        )))
                        .child(mark(btn("big", "大端"), a.big, p).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.log().update(cx, |l, cx| {
                                    l.analysis_mut().big = true;
                                    cx.notify()
                                })
                            },
                        ))),
                )
            });
        if matches!(r.len(), 1 | 2 | 4 | 8) {
            let mut data = [0; 8];
            data[..bytes.len()].copy_from_slice(&bytes);
            if a.big {
                data[..bytes.len()].reverse()
            }
            let n = u64::from_le_bytes(data);
            let bits = r.len() * 8;
            let signed = ((n << (64 - bits)) as i64) >> (64 - bits);
            for (k, v) in [
                (format!("UInt{bits}"), n.to_string()),
                (format!("Int{bits}"), signed.to_string()),
                ("HEX".into(), format!("0x{n:0width$X}", width = r.len() * 2)),
            ] {
                if r.len() == 1 && k == "HEX" {
                    continue;
                }
                body = body.child(
                    row()
                        .child(div().text_color(p.sub).child(k))
                        .child(spacer())
                        .child(mono(v)),
                )
            }
            body = body.child(div().text_color(p.sub).child("二进制 · 原始顺序"));
            for b in bytes.chunks(2) {
                body = body.child(mono(
                    b.iter()
                        .map(|v| format!("{:04b} {:04b}", v >> 4, v & 15))
                        .collect::<Vec<_>>()
                        .join(" "),
                ))
            }
        } else {
            body = body.child("请选择 1、2、4 或 8 字节")
        }
        let bookmark = band(p, 36.)
            .px_2()
            .gap_1()
            .child(tool("copy-hex", I::Copy, "复制选中 HEX").on_click(
                cx.listener(|s, _, _, cx| s.log().update(cx, |l, cx| l.copy_selection(cx))),
            ))
            .child(
                btn("bookmark-bytes", "切换书签")
                    .icon(icon(I::Bookmark))
                    .on_click(cx.listener(|s, _, _, cx| s.bookmark(cx))),
            );
        d = d.flex().flex_col().child(body).child(bookmark);
        d
    }
    pub(super) fn tabs_bar(&self, p: Palette, width: f32, cx: &mut Context<Self>) -> Div {
        let a = self.tab().log.read(cx).analysis();
        let mut tabs = row()
            .id("view-scroll")
            .overflow_x_scroll()
            .flex_1()
            .min_w_0();
        for (i, v) in a.views.iter().enumerate() {
            tabs = tabs.child(
                mark(
                    btn(("view", i), v.title.clone()).flex_shrink_0(),
                    a.active == i,
                    p,
                )
                .on_click(cx.listener(move |s, _, w, cx| s.change_view(i, w, cx))),
            );
            if i >= 4 {
                let name = v.title.clone();
                tabs = tabs.when(a.active == i, |d| {
                    d.child(
                        Button::new(("rename-view", i))
                            .small()
                            .ghost()
                            .icon(icon(I::Pencil))
                            .tooltip("重命名视图")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.name_view(Some(name.clone()), w, cx)
                            })),
                    )
                });
                tabs = tabs.child(
                    Button::new(("dismiss-view", i))
                        .tooltip("关闭视图")
                        .small()
                        .ghost()
                        .icon(icon(I::X))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let (active, len) = {
                                let a = s.tab().log.read(cx).analysis();
                                (a.active, a.views.len())
                            };
                            if i < 4 || i >= len {
                                return;
                            }
                            if active == i {
                                s.change_view(0, w, cx);
                            }
                            s.log().update(cx, |l, cx| {
                                let a = l.analysis_mut();
                                if i >= 4 && i < a.views.len() {
                                    a.views.remove(i);
                                    if a.active > i {
                                        a.active -= 1;
                                    }
                                    if a.active >= a.views.len() {
                                        a.active = 0;
                                    }
                                    cx.notify();
                                }
                            })
                        })),
                )
            }
        }
        band(p, 38.)
            .gap_1()
            .child(tabs)
            .child(
                tool("add-view", I::Plus, "另存过滤视图")
                    .on_click(cx.listener(|s, _, w, cx| s.name_view(None, w, cx))),
            )
            .when(width < SPLIT_WIDTH, |d| {
                d.child(
                    btn("adc-only", "记录表").on_click(cx.listener(|s, _, _, cx| {
                        s.table_only = !s.table_only;
                        cx.notify()
                    })),
                )
            })
            .child(
                tool("close-split", I::X, "收起多视图").on_click(cx.listener(|s, _, w, cx| {
                    s.table_only = false;
                    s.split(w, cx)
                })),
            )
    }
    pub(super) fn adc_table(&self, p: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let log = self.log();
        let a = log.read(cx).analysis();
        let demo = log.read(cx).sim().sample_mode;
        let count = if demo {
            a.samples.len()
        } else {
            log.read(cx).doc.lines()
        };
        let columns = if demo {
            ["VBUS / mV", "IBUS / mA", "TEMP / °C", "seq"]
        } else {
            ["行号", "方向", "偏移", "字节数"]
        };
        let table = a.table.clone();
        let linked = a.linked;
        let fields = a.fields;
        let mut head = band(p, 36.)
            .bg(p.chrome)
            .gap_0()
            .child(div().w(px(118.)).child("时间"));
        for (i, name) in columns.iter().enumerate() {
            if fields[i] {
                head = head.child(mono(*name).flex_1().text_right().pr_2())
            }
        }
        let status = a.message.clone();
        let mut bar = band(p, 38.)
            .child(
                div()
                    .text_color(p.ink)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if demo { "采样示例" } else { "记录表" }),
            )
            .child(spacer())
            .child(
                mark(btn("linked", "按记录联动").icon(icon(I::Link)), linked, p).on_click(
                    cx.listener(|s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            l.analysis_mut().linked = !l.analysis().linked;
                            cx.notify()
                        })
                    }),
                ),
            );
        if self.table_only {
            bar = bar.child(
                btn("close-table", "返回日志").on_click(cx.listener(|s, _, _, cx| {
                    s.table_only = false;
                    cx.notify()
                })),
            )
        }
        let mut footer = band(p, 38.)
            .child(if status.is_empty() {
                format!("共 {count} 条")
            } else {
                status
            })
            .child(spacer());
        if self.fields_open {
            for (i, name) in (if demo {
                ["电压", "电流", "温度", "序号"]
            } else {
                columns
            })
            .iter()
            .enumerate()
            {
                footer = footer.child(mark(btn(("field", i), *name), fields[i], p).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            let f = &mut l.analysis_mut().fields;
                            if !f[i] || f.iter().filter(|&&b| b).count() > 1 {
                                f[i] = !f[i]
                            }
                            cx.notify()
                        })
                    }),
                ))
            }
        }
        footer = footer.child(
            btn(
                "fields",
                if self.fields_open {
                    "完成"
                } else {
                    "编辑字段"
                },
            )
            .on_click(cx.listener(|s, _, _, cx| {
                s.fields_open = !s.fields_open;
                cx.notify()
            })),
        );
        let focus = self.table_focus.clone();
        div()
            .id("records-table")
            .track_focus(&self.table_focus)
            .tab_stop(true)
            .focus_visible(|d| d.border_1().border_color(p.blue))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .border_l_1()
            .border_color(p.edge)
            .child(bar)
            .child(head)
            .child(
                div().flex_1().min_h_0().child(
                    uniform_list("adc", count, move |range, _, cx| {
                        let l = log.read(cx);
                        let a = l.analysis();
                        range
                            .map(|j| {
                                let id = if demo { a.samples[j].row } else { j };
                                let values = if demo {
                                    a.samples[j].fields.clone()
                                } else {
                                    [
                                        (id + 1).to_string(),
                                        if l.sim().tx_at(id) {
                                            "↑ TX"
                                        } else {
                                            "↓ RX"
                                        }
                                        .to_string(),
                                        format!("{:08X}", l.doc.start(id)),
                                        ((if id + 1 < l.doc.lines() {
                                            l.doc.start(id + 1)
                                        } else {
                                            l.doc.byte_len()
                                        }) - l.doc.start(id))
                                        .to_string(),
                                    ]
                                };
                                let target = log.downgrade();
                                let handle = focus.clone();
                                let mut line = row()
                                    .w_full()
                                    .h(px(22.))
                                    .px_4()
                                    .when(a.table_selected == Some(id), |d| {
                                        d.bg(p.row_selected).font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .child(mono(l.sim().time(id)).text_color(p.sub).w(px(118.)));
                                for (i, v) in values.into_iter().enumerate() {
                                    if fields[i] {
                                        line = line.child(mono(v).flex_1().text_right().pr_2())
                                    }
                                }
                                line.cursor_pointer().on_mouse_down(
                                    MouseButton::Left,
                                    move |_, w, cx| {
                                        handle.focus(w, cx);
                                        let _ = target.update(cx, |l, cx| l.link(id, true, cx));
                                    },
                                )
                            })
                            .collect()
                    })
                    .size_full()
                    .track_scroll(&table),
                ),
            )
            .child(footer)
    }
}

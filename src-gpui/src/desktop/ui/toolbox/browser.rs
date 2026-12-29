use super::*;

fn location(p: &Profile, id: u16) -> String {
    p.locations
        .get(&id)
        .map_or_else(|| "—".into(), |l| format!("{}:{}", l.file, l.line))
}
fn parts(text: &str) -> (String, &str) {
    let (level, msg) = text
        .split_once(':')
        .filter(|(l, _)| {
            !l.is_empty() && l.len() <= 10 && l.bytes().all(|b| b.is_ascii_alphabetic())
        })
        .unwrap_or(("LOG", text));
    (level.to_ascii_uppercase(), msg)
}
fn template(text: &str, p: Palette) -> Div {
    let text = text.replace(['\r', '\n'], " ");
    let mut marks = Vec::new();
    let mut start = 0;
    while let Some(i) = text[start..].find('{') {
        let a = start + i;
        let Some(j) = text[a..].find('}') else { break };
        start = a + j + 1;
        marks.push((
            a..start,
            HighlightStyle {
                color: Some(p.rx),
                ..Default::default()
            },
        ));
    }
    div()
        .font_family("Consolas")
        .min_w_0()
        .flex_1()
        .truncate()
        .child(StyledText::new(text).with_highlights(marks))
}
fn full(profile: &Profile, base: Option<&Profile>, id: u16) -> String {
    let show = |v: &Profile| {
        v.templates.get(&id).map_or_else(
            || "—".into(),
            |t| format!("{}  {}\n{}", t.kind, t.text, location(v, id)),
        )
    };
    let mut text = format!("#{id}   {}", show(profile));
    if let Some(b) = base {
        text = format!(
            "基准  {}\n{}\n当前  {}\n{text}",
            &b.build[..12],
            show(b),
            &profile.build[..12]
        )
    }
    text
}
impl Toolbox {
    pub(super) fn take_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Ok(Some((profile, id))) = self.owner.update(cx, |s, _| s.trice_jump.take()) else {
            return;
        };
        if self
            .profile
            .as_ref()
            .is_none_or(|p| p.build != profile.build)
        {
            self.base = None;
        }
        self.search.update(cx, |q, cx| q.set_value("", w, cx));
        self.focus.focus(w, cx);
        self.profile = Some(profile);
        self.diff = false;
        self.choice = 0;
        self.confirm = None;
        self.preview_only = false;
        self.page = 1;
        self.details = true;
        self.selected = Some(id);
        self.note = format!("定位日志 #{id} · 仅浏览该事件的字典");
        self.error = false;
        self.filter(cx);
        if let Some(i) = self.rows.iter().position(|n| *n == id) {
            self.scroll.scroll_to_item(i, ScrollStrategy::Center)
        } else {
            self.note = format!("当前搜索未显示 #{id} · 请清空搜索");
        }
    }
    pub(super) fn filter(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.profile else {
            self.rows = Arc::default();
            self.selected = None;
            cx.notify();
            return;
        };
        let q = self
            .search
            .read(cx)
            .value()
            .trim()
            .trim_start_matches('#')
            .to_lowercase();
        let mut lv = std::collections::BTreeMap::<String, usize>::new();
        for t in p.templates.values() {
            *lv.entry(parts(&t.text).0).or_default() += 1
        }
        self.levels = lv.into_iter().collect();
        self.levels.sort_by_key(|(k, _)| match k.as_str() {
            "INFO" => 0,
            "WARNING" => 1,
            "ERROR" => 2,
            _ => 3,
        });
        let mut ids = if self.diff {
            if self.base.is_none() {
                self.stats = [0; 4];
                Vec::new()
            } else {
                let (ids, stats) = differences(p, self.base.as_deref());
                self.stats = stats;
                ids
            }
        } else {
            p.templates.keys().copied().collect::<Vec<_>>()
        };
        ids.retain(|&id| {
            if self.choice != 0 {
                let idx = self.choice - 1;
                if self.diff {
                    if CHANGES.get(idx).copied() != Some(change(p, self.base.as_deref(), id)) {
                        return false;
                    }
                } else if !self
                    .levels
                    .get(idx)
                    .is_some_and(|(l, _)| *l == parts(&p.templates[&id].text).0)
                {
                    return false;
                }
            }
            q.is_empty()
                || id.to_string().contains(&q)
                || [Some(p.as_ref()), self.base.as_deref().filter(|_| self.diff)]
                    .into_iter()
                    .flatten()
                    .any(|v| {
                        v.templates.get(&id).is_some_and(|t| {
                            t.text.to_lowercase().contains(&q)
                                || parts(&t.text).0.to_lowercase().contains(&q)
                        }) || location(v, id).to_lowercase().contains(&q)
                    })
        });
        if !self.selected.is_some_and(|id| ids.contains(&id)) {
            self.selected = ids.first().copied()
        }
        if ids != *self.rows {
            self.rows = Arc::new(ids);
            self.scroll = Default::default();
        }
        cx.notify();
    }
    pub(super) fn reset_browser(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.confirm = None;
        self.choice = 0;
        self.selected = None;
        self.scroll = Default::default();
        self.details = true;
        self.search.update(cx, |q, cx| q.set_value("", w, cx));
        self.focus.focus(w, cx);
        self.filter(cx)
    }
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if crate::desktop::ui::menus::active(w,cx){return}
        let key = e.keystroke.key.as_str();
        let search = self.search.read(cx);
        if search.is_composing() || self.inputs.iter().any(|i| i.read(cx).is_composing()) {
            return;
        }
        let searching = search.focus_handle(cx).is_focused(w);
        match (e.keystroke.modifiers.control, key) {
            (true, "f") => {
                self.page = 1;
                self.confirm = None;
                self.search.update(cx, |q, cx| q.focus(w, cx))
            }
            (false, "f5") if !self.busy => self.task("正在刷新…", || Ok(Outcome::Versions), cx),
            (false, "escape") if self.confirm.is_some() => self.confirm = None,
            _ if self.page != 1 => return,
            (false, "escape") if searching => {
                self.search.update(cx, |q, cx| q.set_value("", w, cx));
                self.focus.focus(w, cx)
            }
            (false, "escape") => self.details = false,
            (false, "enter") if searching || self.focus.is_focused(w) => {
                self.details = true;
                self.focus.focus(w, cx)
            }
            (false, "up" | "down" | "pageup" | "pagedown" | "home" | "end")
                if (searching || self.focus.is_focused(w)) && !self.rows.is_empty() =>
            {
                let i = self
                    .rows
                    .iter()
                    .position(|id| Some(*id) == self.selected)
                    .unwrap_or(0);
                let last = self.rows.len() - 1;
                let ix = match key {
                    "up" => i.saturating_sub(1),
                    "down" => (i + 1).min(last),
                    "pageup" => i.saturating_sub(10),
                    "pagedown" => (i + 10).min(last),
                    "home" => 0,
                    _ => last,
                };
                self.selected = Some(self.rows[ix]);
                if !paging::glide_to_row(&self.scroll, ix, self.rows.len(), ScrollStrategy::Nearest)
                {
                    self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
                }
                self.focus.focus(w, cx)
            }
            (true, "c") if self.focus.is_focused(w) => {
                if let (Some(id), Some(p)) = (self.selected, &self.profile) {
                    let value = if e.keystroke.modifiers.shift || self.diff {
                        full(p, self.base.as_deref().filter(|_| self.diff), id)
                    } else {
                        p.templates[&id].text.clone()
                    };
                    copy(value, cx);
                    self.note = format!("已复制 #{id}");
                    self.error = false
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify()
    }
    fn versions(&self, base: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let selected = if base { &self.base } else { &self.profile };
        let current = selected
            .as_ref()
            .map(|p| p.build.clone())
            .unwrap_or_default();
        let items = self.versions.clone();
        let caption = if let Some(p) = selected {
            let date = items
                .iter()
                .find(|(key, _)| key == &current)
                .map(|(_, d)| d.as_str())
                .unwrap_or(if self.preview_only {
                    "预览"
                } else {
                    "当前字典"
                });
            format!(
                "{}  ·  {}  ·  {} ID",
                date,
                &p.build[..12],
                p.templates.len()
            )
        } else {
            "选择已登记版本".into()
        };
        let weak = cx.weak_entity();
        btn(if base { "base" } else { "current" }, caption)
            .outline()
            .dropdown_caret(true)
            .tooltip("本机字典库创建时间（UTC）· 非固件编译时间")
            .disabled(items.is_empty() || self.busy)
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut m, _, _| {
                for (key, date) in &items {
                    let id = key.clone();
                    let weak = weak.clone();
                    m = m.item(
                        PopupMenuItem::new(format!("{date}    {}…{}", &id[..12], &id[56..]))
                            .checked(*key == current)
                            .on_click(move |_, _, cx| {
                                let key = id.clone();
                                let _ = weak.update(cx, |s, cx| {
                                    s.task(
                                        "正在读取版本…",
                                        move || {
                                            Ok(Outcome::Loaded(
                                                Arc::new(Profile::lookup(&key)?),
                                                base,
                                            ))
                                        },
                                        cx,
                                    )
                                });
                            }),
                    );
                }
                m
            })
    }
    pub(super) fn table(
        &self,
        p: Palette,
        w: &Window,
        cx: &Context<Self>,
        scan: Option<(&Scan, Arc<Vec<u16>>)>,
    ) -> Div {
        let preview = scan.is_some();
        let diff = !preview && self.diff;
        let (profile, base, rows, scroll) = if let Some((s, ids)) = scan {
            (
                s.report.profile.clone(),
                s.report.previous.clone(),
                ids,
                &s.scroll,
            )
        } else {
            (
                self.profile.clone().expect("browser requires a dictionary"),
                self.base.clone(),
                self.rows.clone(),
                &self.scroll,
            )
        };
        let count = rows.len();
        let narrow = w.viewport_size().width < px(920.);
        let loc = if narrow {
            143.
        } else if diff {
            183.
        } else if preview {
            208.
        } else {
            273.
        };
        let id_width = if diff { 70. } else { 87. };
        let head = band(p, 32.)
            .text_size(px(12.))
            .text_color(p.sub)
            .when(diff, |d| d.child(div().w_20().child("差异")))
            .child(div().w(px(id_width)).child("ID"))
            .child(div().w_24().child("等级"))
            .child(div().flex_1().child("日志模板"))
            .when(diff, |d| d.child(div().w(px(loc)).child("基准位置")))
            .child(
                div()
                    .w(px(loc))
                    .child(if diff { "当前位置" } else { "副本位置" }),
            )
            .when(preview, |d| d.child(div().w_24().child("状态")))
            .child(div().w(px(scroll::GUTTER - 8.)));
        let body = div().flex_1().min_h_0().flex().flex_col().child(head);
        if count == 0 {
            return body.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(label(
                        if diff && base.is_none() {
                            "选择基准版本以查看差异"
                        } else if diff && base.as_ref().is_some_and(|b| b.build == profile.build) {
                            "基准和当前版本相同，请更换版本"
                        } else {
                            "没有符合条件的条目"
                        },
                        p,
                    )),
            );
        }
        let width = w.viewport_size().width - px(scroll::GUTTER);
        let weak = cx.weak_entity();
        let selected = self.selected;
        let list = uniform_list(
            if preview {
                "scan-list"
            } else {
                "dictionary-list"
            },
            count,
            move |range, _, _| {
                range
                    .map(|i| {
                        let id = rows[i];
                        let old = base.as_deref();
                        let (level, msg) = parts(
                            &profile
                                .templates
                                .get(&id)
                                .or_else(|| old?.templates.get(&id))
                                .unwrap()
                                .text,
                        );
                        let flag = change(&profile, old, id);
                        let mark = || {
                            div()
                                .text_size(px(12.))
                                .text_color(match flag {
                                    "新增" => p.good,
                                    "移除" => p.bad,
                                    "" => p.sub,
                                    _ => p.accent,
                                })
                                .child(match flag {
                                    "新增" => "+  新增",
                                    "位置" => "→  位置变化",
                                    "移除" => "−  移除",
                                    "变更" => "模板变更",
                                    _ => "保留",
                                })
                        };
                        let selected = !preview && Some(id) == selected;
                        let hint = full(&profile, old.filter(|_| diff), id);
                        let weak = weak.clone();
                        row()
                            .id(("trice-id", id as usize))
                            .w(width)
                            .h(px(if preview {
                                32.
                            } else if diff {
                                36.
                            } else {
                                28.
                            }))
                            .px_4()
                            .gap_2()
                            .border_b_1()
                            .border_color(p.edge)
                            .when_else(
                                selected,
                                |r| r.bg(p.row_selected),
                                |r| r.hover(|d| d.bg(p.hover)),
                            )
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(hint.clone())
                                    .build(w, cx)
                            })
                            .on_click(move |_, w, cx| {
                                let _ = weak.update(cx, |s, cx| {
                                    if preview && let Some(a) = &s.scan {
                                        s.profile = Some(a.report.profile.clone());
                                        s.base = a.report.previous.clone();
                                        s.preview_only = !a.report.published;
                                        s.diff = !a.report.profile.templates.contains_key(&id);
                                        s.page = 1;
                                        s.reset_browser(w, cx)
                                    }
                                    s.selected = Some(id);
                                    s.details = true;
                                    s.focus.focus(w, cx);
                                    if preview && let Some(i) = s.rows.iter().position(|x| *x == id)
                                    {
                                        s.scroll.scroll_to_item(i, ScrollStrategy::Center)
                                    }
                                    cx.notify()
                                });
                            })
                            .when(diff, |r| r.child(mark().w_20()))
                            .child(mono(id.to_string()).w(px(id_width)).when(selected, |d| {
                                d.font_weight(FontWeight::BOLD).text_color(p.blue)
                            }))
                            .child(
                                mono(level.clone())
                                    .w_24()
                                    .truncate()
                                    .text_color(trice::level_color(&level, p))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(template(msg, p))
                            .when(diff, |r| {
                                r.child(
                                    mono(old.map_or_else(|| "—".into(), |b| location(b, id)))
                                        .w(px(loc))
                                        .truncate()
                                        .text_color(p.sub),
                                )
                            })
                            .child(
                                mono(location(&profile, id))
                                    .w(px(loc))
                                    .truncate()
                                    .text_color(p.sub),
                            )
                            .when(preview, |r| r.child(mark().w_24()))
                            .into_any_element()
                    })
                    .collect()
            },
        )
        .size_full()
        .track_scroll(scroll);
        body.child(
            row()
                .flex_1()
                .min_h_0()
                .child(div().flex_1().min_w_0().h_full().child(list))
                .child(scroll::vertical(scroll, p)),
        )
    }

    fn detail(&self, p: Palette, id: u16, a: &Profile, cx: &Context<Self>) -> Div {
        let b = self.base.as_deref().filter(|_| self.diff);
        let t = a
            .templates
            .get(&id)
            .or_else(|| b?.templates.get(&id))
            .unwrap();
        let (lv, msg) = parts(&t.text);
        let top = row()
            .gap_3()
            .h_9()
            .child(mono(format!("#{id}")).font_weight(FontWeight::SEMIBOLD))
            .child(mono(lv.clone()).text_color(trice::level_color(&lv, p)))
            .child(sep(p))
            .child(template(msg, p))
            .child(copy_button("copy-id", "复制 ID", id.to_string(), cx))
            .child(copy_button(
                "copy-line",
                if self.diff {
                    "复制差异"
                } else {
                    "复制完整条目"
                },
                full(a, b, id),
                cx,
            ))
            .child(
                tool("hide-detail", I::ChevronDown, "收起详情 · Esc").on_click(cx.listener(
                    |s, _, _, cx| {
                        s.details = false;
                        cx.notify()
                    },
                )),
            );
        let root = div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(p.stroke)
            .px_4()
            .py_1()
            .child(top);
        if let Some(b) = b {
            let mut cols = row().gap_3().bg(p.panel).rounded_md().p_3();
            for (j, v) in [b, a].into_iter().enumerate() {
                let loc = location(v, id);
                let desc = v.templates.get(&id).map_or_else(
                    || "该版本无此 ID".into(),
                    |t| format!("{}  {}", t.kind, t.text),
                );
                cols = cols.when(j == 1, |r| r.child(sep(p))).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(label(
                            format!(
                                "{}   {}",
                                if j == 0 {
                                    "基准版本"
                                } else {
                                    "当前版本"
                                },
                                &v.build[..12]
                            ),
                            p,
                        ))
                        .child(
                            row()
                                .h_8()
                                .child(
                                    mono(loc.clone()).flex_1().truncate().text_color(if j == 0 {
                                        p.tx
                                    } else {
                                        p.blue
                                    }),
                                )
                                .child(copy_button(
                                    if j == 0 { "old-loc" } else { "new-loc" },
                                    "复制位置",
                                    loc,
                                    cx,
                                )),
                        )
                        .child(mono(desc).truncate()),
                )
            }
            root.child(cols).child(
                label(
                    if change(a, Some(b), id) == "位置" {
                        "仅副本位置发生变化，模板保持不变。"
                    } else {
                        "以字典 ID 对齐，位置取自 li.json，可能包含历史条目。"
                    },
                    p,
                )
                .text_size(px(12.))
                .my_2(),
            )
        } else {
            let loc = location(a, id);
            root.child(
                row()
                    .gap_2()
                    .h_8()
                    .child(label("副本位置", p))
                    .child(mono(loc.clone()).flex_1().truncate())
                    .child(copy_button("location", "复制位置", loc, cx))
                    .child(sep(p))
                    .child(label("构建标识", p))
                    .child(mono(a.build[..12].to_string()))
                    .child(copy_button("copy-build", "复制", a.build.clone(), cx)),
            )
        }
    }
    fn actions(&self, p: Palette, a: &Profile, cx: &Context<Self>) -> Div {
        let bar = band(p, 48.).border_t_1().bg(p.bg);
        let Some(t) = &self.target else {
            return bar.child(label("原目标已关闭或已改变，请重新选择目标会话。", p));
        };
        if self.preview_only {
            return bar.child(label("扫描预览 · 请先生成并登记再应用", p));
        }
        let blocked = t.changed || t.received.as_ref().is_some_and(|id| *id != a.build);
        if self.confirm.is_some() {
            return bar
                .child(format!(
                    "将 {} 指定到 {}，重新解析缓存，不发送数据。",
                    &a.build[..12],
                    self.name
                ))
                .child(spacer())
                .child(btn("dismiss", "取消").on_click(cx.listener(|s, _, _, cx| {
                    s.confirm = None;
                    cx.notify()
                })))
                .child(
                    Button::new("accept")
                        .small()
                        .primary()
                        .disabled(self.busy || blocked)
                        .label("确认应用")
                        .on_click(cx.listener(|s, _, _, cx| s.apply(true, cx))),
                );
        }
        let status = if t.changed {
            "流中途换版 · 保存后分段采集".into()
        } else if blocked {
            "与接收标识不符，禁止指定".into()
        } else if let Some(id) = &t.manual {
            format!("手动 {} · 版本未经验证", &id[..12])
        } else {
            "按接收标识自动匹配".into()
        };
        bar.child(led(if t.connected { p.good } else { p.sub }))
            .child(self.name.clone())
            .child(
                div()
                    .text_color(if blocked || t.manual.is_some() {
                        p.tx
                    } else {
                        p.sub
                    })
                    .truncate()
                    .child(status),
            )
            .child(spacer())
            .child(
                btn("auto", "恢复自动匹配")
                    .disabled(self.busy || t.changed || t.manual.is_none())
                    .on_click(cx.listener(|s, _, _, cx| s.apply(false, cx))),
            )
            .child(
                Button::new("manual")
                    .small()
                    .primary()
                    .label(format!("应用到 {}…", self.name))
                    .disabled(self.busy || blocked)
                    .on_click(cx.listener(|s, _, _, cx| s.apply(true, cx))),
            )
    }
    pub(super) fn browser(&self, p: Palette, w: &Window, cx: &Context<Self>) -> Div {
        let narrow = w.viewport_size().width < px(940.);
        let root = div().flex().flex_col().flex_1().min_h_0();
        let switch = btn(
            "compare",
            if self.diff {
                "返回字典"
            } else {
                "对比版本"
            },
        )
        .icon(icon(if self.diff { I::ArrowLeft } else { I::Columns2 }))
        .disabled(self.busy || self.profile.is_none())
        .on_click(cx.listener(|s, _, w, cx| {
            s.diff = !s.diff;
            s.reset_browser(w, cx);
        }));
        let find = div()
            .flex_1()
            .min_w_0()
            .child(widgets::input(&self.search).small().cleanable(true));
        let bar = band(p, 50.).bg(p.bg);
        let root = if self.diff {
            root.child(
                bar.child(switch)
                    .child(sep(p))
                    .child(title("版本对比"))
                    .child(spacer())
                    .child(find),
            )
            .child(
                band(p, 45.)
                    .bg(p.bg)
                    .child(label("基准", p))
                    .child(self.versions(true, cx))
                    .child(icon(I::ArrowRight))
                    .child(label("当前", p))
                    .child(self.versions(false, cx))
                    .child(spacer())
                    .child(
                        tool("swap", I::RotateCcw, "交换版本")
                            .disabled(self.busy || self.base.is_none() || self.preview_only)
                            .on_click(cx.listener(|s, _, w, cx| {
                                std::mem::swap(&mut s.profile, &mut s.base);
                                s.reset_browser(w, cx)
                            })),
                    ),
            )
        } else {
            root.child(
                bar.when(!narrow, |r| r.child(label("浏览版本", p)))
                    .child(self.versions(false, cx))
                    .child(find)
                    .child(
                        tool("refresh", I::RefreshCw, "刷新版本 · F5")
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.task("正在刷新…", || Ok(Outcome::Versions), cx)
                            })),
                    )
                    .child(switch)
                    .child(
                        btn("import", "导入字典…")
                            .outline()
                            .icon(icon(I::FolderOpen))
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, w, cx| s.pick(3, w, cx))),
                    ),
            )
        };
        let Some(a) = &self.profile else {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .child(label("选择已登记版本、导入字典或扫描工程", p)),
            );
        };
        let total = if self.diff {
            self.stats.iter().sum()
        } else {
            a.templates.len()
        };
        let mut tags = vec![(
            format!("{}  {total}", if self.diff { "全部差异" } else { "全部" }),
            p.ink,
        )];
        if self.diff {
            for (i, name) in ["新增", "位置变化", "模板变更", "移除"].iter().enumerate()
            {
                tags.push((
                    format!("{name}  {}", self.stats[i]),
                    if self.stats[i] == 0 {
                        p.sub
                    } else {
                        [p.good, p.blue, p.sub, p.bad][i]
                    },
                ))
            }
        } else {
            for (level, n) in self.levels.iter().take(if narrow { 4 } else { 6 }) {
                tags.push((format!("{level}  {n}"), trice::level_color(level, p)))
            }
        }
        let mut line = band(p, 39.).bg(p.bg);
        for (i, (name, c)) in tags.into_iter().enumerate() {
            line = line.child(
                mark(btn(("tags", i), name).text_color(c), self.choice == i, p).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.choice = i;
                        s.filter(cx)
                    }),
                ),
            )
        }
        let root = root
            .child(
                line.child(spacer())
                    .child(label(format!("{} / {total} 条", self.rows.len()), p)),
            )
            .child(self.table(p, w, cx, None));
        let root = if let Some(id) = self.selected.filter(|_| self.details) {
            root.child(self.detail(p, id, a, cx))
        } else {
            root
        };
        root.when(!self.diff, |d| d.child(self.actions(p, a, cx)))
    }
}

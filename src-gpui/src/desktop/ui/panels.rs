use super::*;
fn label(text: &'static str, p: Palette) -> Div {
    div().text_color(p.sub).text_size(px(12.)).child(text)
}
fn line(text: &'static str, p: Palette) -> Div {
    row().gap_2().child(label(text, p).w(px(42.)))
}
impl Console {
    pub(super) fn rules_panel(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let tab = self.tab();
        let log = tab.log.read(cx);
        let a = log.analysis();
        let c = &tab.rules;
        let dirty = tab.draft_rules(cx) != a.views[a.active].criteria;
        let mut list = div()
            .id("rules")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                row()
                    .bg(p.bg)
                    .child(
                        mark(
                            btn("rules-select", "过滤条件").flex_1(),
                            !self.highlights,
                            p,
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.highlights = false;
                            cx.notify()
                        })),
                    )
                    .child(
                        mark(
                            btn("colors-select", "高亮规则").flex_1(),
                            self.highlights,
                            p,
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.highlights = true;
                            cx.notify()
                        })),
                    ),
            );
        if self.highlights {
            let colors = settings::swatch_colors::<5>(std::array::from_fn(|i| rgb(settings::defaults(p.dark)[i]).into()));
            list = list.child(
                mark(btn("syntax", "模块与关键词高亮"), a.colors, p).on_click(cx.listener(
                    |s, _, _, cx| {
                        s.log().update(cx, |l, cx| {
                            l.analysis_mut().colors = !l.analysis().colors;
                            cx.notify()
                        })
                    },
                )),
            );
            for (name, color) in [
                ("[INFO]", p.blue),
                ("[DEBUG]", p.rx),
                ("[WARN]", p.tx),
                ("ERROR", p.bad),
                ("[OK]", p.good),
            ] {
                list = list.child(
                    row()
                        .gap_3()
                        .child(led(color))
                        .child(mono(name).text_color(color)),
                )
            }
            list = list
                .child(label("自定义关键词 · 最多 16 条，每条 128 B", p))
                .child(widgets::input(&tab.highlight).small());
            let mut palette = row().gap_2();
            for (i, color) in colors.iter().enumerate() {
                palette = palette.child(
                    mark(
                        Button::new(("swatch", i))
                            .small()
                            .tooltip(["青色", "琥珀色", "红色", "绿色", "蓝色"][i])
                            .accessibility_label(["青色", "琥珀色", "红色", "绿色", "蓝色"][i])
                            .ghost()
                            .child(led(*color)),
                        i == tab.color,
                        p,
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.tabs[s.active].color = i;
                        cx.notify()
                    })),
                )
            }
            list = list
                .child(palette)
                .child(
                    btn("add-color", "添加高亮").on_click(cx.listener(|s, _, w, cx| {
                        let value = s.tab().highlight.read(cx).value().to_string();
                        let color = s.tab().color;
                        if value.trim().is_empty() || value.len() > 128 {
                            return;
                        }
                        s.log().update(cx, |l, cx| {
                            let a = l.analysis_mut();
                            a.colors = true;
                            a.custom.retain(|(v, _)| *v != value);
                            if a.custom.len() < 16 {
                                a.custom.push((value, color))
                            }
                            cx.notify()
                        });
                        s.tab()
                            .highlight
                            .update(cx, |state, cx| state.set_value("", w, cx))
                    })),
                );
            for (v, k) in &a.custom {
                let target = v.clone();
                let id = SharedString::from(format!("unmark:{v}"));
                list = list.child(
                    row()
                        .child(mono(v.clone()).truncate().flex_1().rounded(px(6.)).px_2().py_1().bg(colors[*k].opacity(0.15)).border_1().border_color(colors[*k].opacity(0.5)).text_color(p.ink))
                        .child(
                            Button::new(id)
                                .small()
                                .ghost()
                                .icon(icon(I::X))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.log().update(cx, |l, cx| {
                                        let a = l.analysis_mut();
                                        let before = a.custom.len();
                                        a.custom.retain(|(val, _)| val != &target);
                                        if a.custom.len() != before {
                                            cx.notify();
                                        }
                                    })
                                })),
                        ),
                )
            }
            return div().flex().flex_col().flex_1().min_h_0().child(list);
        }
        list = list
            .child("作用范围")
            .child(field("当前会话", 320., p).child(tab.target()))
            .child(label("数据方向", p))
            .child(self.directions(p, true, cx))
            .child(
                row()
                    .mt_2()
                    .child("匹配规则")
                    .child(spacer())
                    .child(choices(
                        self.log(),
                        btn(
                            "any",
                            if c.any {
                                "满足任一条件"
                            } else {
                                "满足全部条件"
                            },
                        ),
                        vec!["满足全部条件".into(), "满足任一条件".into()],
                        c.any as usize,
                        cx,
                        |s, i, _, _| s.tabs[s.active].rules.any = i == 1,
                    )),
            )
            .child(line("内容", p).child(choices(
                self.log(),
                btn("exclude", if c.invert { "排除" } else { "包含" }),
                vec!["包含".into(), "排除".into()],
                c.invert as usize,
                cx,
                |s, i, _, _| s.tabs[s.active].rules.invert = i == 1,
            )));
        for (i, term) in tab.terms.iter().enumerate() {
            let target = term.entity_id();
            list = list.child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(widgets::input(term).cleanable(true).small()),
                    )
                    .when(i > 0, |d| {
                        d.child(
                            Button::new(("rm-term", target))
                                .small()
                                .ghost()
                                .icon(icon(I::X))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    let terms = &mut s.tabs[s.active].terms;
                                    if let Some(pos) =
                                        terms.iter().position(|t| t.entity_id() == target)
                                        && pos > 0
                                    {
                                        terms.remove(pos);
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            )
        }
        list = list
            .child(
                row()
                    .gap_2()
                    .child(
                        mark(btn("rulecase", "区分大小写"), c.sensitive, p).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.tabs[s.active].rules.sensitive = !s.tab().rules.sensitive;
                                cx.notify()
                            },
                        )),
                    )
                    .child(
                        mark(btn("rulere", "正则表达式"), c.regex, p).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.tabs[s.active].rules.regex = !s.tab().rules.regex;
                                cx.notify()
                            },
                        )),
                    ),
            )
            .child(
                btn("more-rule", "添加条件")
                    .icon(icon(I::Plus))
                    .disabled(tab.terms.len() >= 4)
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.tabs[s.active].terms.push(Self::term("", w, cx));
                        cx.notify()
                    })),
            )
            .child(div().h_px().bg(p.edge).my_1())
            .child("历史范围")
            .child({
                let ranges = [
                    "本次会话的全部历史",
                    "最近 100 行",
                    "最近 1000 行",
                    "仅后续数据",
                ];
                choices(
                    self.log(),
                    crate::desktop::ui::widgets::action("hist-range").small().label(ranges[c.recent]),
                    ranges.map(String::from).to_vec(),
                    c.recent,
                    cx,
                    |s, i, _, _| {
                        let c = &mut s.tabs[s.active].rules;
                        c.recent = i;
                        if i == 3 {
                            c.future = true
                        }
                    },
                )
            })
            .child(
                mark(btn("future", "继续过滤后续数据"), c.future, p).on_click(cx.listener(
                    |s, _, _, cx| {
                        s.tabs[s.active].rules.future = !s.tab().rules.future;
                        cx.notify()
                    },
                )),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(
                band(p, 32.).text_size(px(12.)).child(
                    div()
                        .truncate()
                        .text_color(if !self.note.is_empty() {
                            p.bad
                        } else if dirty {
                            p.tx
                        } else {
                            p.sub
                        })
                        .child(if !self.note.is_empty() {
                            self.note.clone()
                        } else {
                            format!(
                                "{}显示 {} / {} 行",
                                if a.applying {
                                    "过滤中 · "
                                } else if dirty {
                                    "未应用 · "
                                } else {
                                    ""
                                },
                                log.displayed(),
                                log.doc.lines()
                            )
                        }),
                ),
            )
            .child(if let Some((input, old)) = &tab.naming {
                band(p, 59.)
                    .child(div().min_w_0().flex_1().child(widgets::input(input).small()))
                    .child(
                        btn("name-cancel", "取消").on_click(cx.listener(|s, _, _, cx| {
                            s.tabs[s.active].naming = None;
                            s.note.clear();
                            cx.notify()
                        })),
                    )
                    .child(
                        crate::desktop::ui::widgets::action("name-ok")
                            .small()
                            .primary()
                            .label(if old.is_some() {
                                "重命名"
                            } else {
                                "保存并打开"
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.save_view(w, cx))),
                    )
            } else {
                band(p, 59.)
                    .child(
                        btn("reset", "重置")
                            .on_click(cx.listener(|s, _, w, cx| s.reset_filter(w, cx))),
                    )
                    .child(spacer())
                    .child(
                        crate::desktop::ui::widgets::action("save-view")
                            .small()
                            .label("另存为视图…")
                            .on_click(cx.listener(|s, _, w, cx| s.name_view(None, w, cx))),
                    )
                    .child(
                        crate::desktop::ui::widgets::action("apply")
                            .small()
                            .primary()
                            .label(if dirty {
                                "应用过滤 ●"
                            } else {
                                "应用过滤"
                            })
                            .on_click(cx.listener(|s, _, w, cx| s.apply_rules(false, w, cx))),
                    )
            })
    }
    pub(super) fn library_panel(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        if self.file_busy {
            return div().p_4().text_color(p.sub).child("正在读写指令库…");
        }
        if let Some(error) = &self.storage_error {
            let mut body = div()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .min_w_0()
                .whitespace_normal()
                .child(
                    div()
                        .text_color(p.bad)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("指令库无法读取"),
                )
                .child(error.clone())
                .child("已暂停写入。请检查 commands.json，修复后重新加载，或选择有效的 JSON 备份。")
                .child(
                    row()
                        .gap_2()
                        .child(btn("locate-library", "打开文件夹").on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Ok(path) = commands::library_path() {
                                    cx.reveal_path(&path)
                                } else {
                                    s.library_note = "未找到用户目录".into();
                                    cx.notify()
                                }
                            },
                        )))
                        .child(
                            btn("retry-library", "重新加载")
                                .on_click(cx.listener(|s, _, _, cx| s.load_library(cx))),
                        ),
                );
            if let Some(items) = &self.recovery {
                body = body
                    .child(format!(
                        "从备份恢复 {} 条指令？原文件将保留在同一目录。",
                        items.len()
                    ))
                    .child(
                        row()
                            .child(btn("cancel-restore", "取消").on_click(cx.listener(
                                |s, _, _, cx| {
                                    s.recovery = None;
                                    s.library_note.clear();
                                    cx.notify()
                                },
                            )))
                            .child(
                                crate::desktop::ui::widgets::action("confirm-restore")
                                    .small()
                                    .primary()
                                    .label("确认恢复")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(items) = &s.recovery {
                                            s.persist(items.clone(), cx)
                                        }
                                    })),
                            ),
                    );
            } else {
                body = body.child(
                    crate::desktop::ui::widgets::action("import-backup")
                        .small()
                        .label("从备份恢复…")
                        .on_click(cx.listener(|s, _, _, cx| s.file(true, cx))),
                )
            }
            return div().flex_1().min_h_0().child(
                div()
                    .id("recover-scroll")
                    .h_full()
                    .overflow_y_scroll()
                    .child(
                        body.child(
                            div()
                                .whitespace_normal()
                                .text_color(p.bad)
                                .child(self.library_note.clone()),
                        ),
                    ),
            );
        }
        if let Some((next, report)) = &self.import_preview {
            let mut list = div()
                .id("import-preview")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            for item in &self.import_details {
                list = list.child(div().py_1().whitespace_normal().child(item.clone()));
            }
            let count = next.len() - self.library.len();
            return div()
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .flex_1()
                .min_h_0()
                .child("导入预览 · 保留已有指令")
                .child(report.clone())
                .child(list)
                .child(div().text_color(p.bad).child(self.library_note.clone()))
                .child(
                    row()
                        .child(
                            btn("cancel-import", "取消").on_click(cx.listener(|s, _, _, cx| {
                                s.import_preview = None;
                                s.library_note.clear();
                                cx.notify()
                            })),
                        )
                        .child(spacer())
                        .child(
                            crate::desktop::ui::widgets::action("apply-import")
                                .small()
                                .primary()
                                .label(format!("导入 {count} 条"))
                                .disabled(count == 0)
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if let Some((next, _)) = &s.import_preview {
                                        s.persist(next.clone(), cx)
                                    }
                                })),
                        ),
                );
        }
        let tab = self.tab();
        let term = self.filter.read(cx).value().to_lowercase();
        let mut preview = None;
        let mut list = div()
            .id("command-tree")
            .track_scroll(&self.command_scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2();
        let mut n = 0;
        for g in [4, 0, 1, 2, 3] {
            let group = &GROUPS[g];
            let entries = self
                .library
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    c.group == g
                        && (c.name.to_lowercase().contains(&term)
                            || c.data.to_lowercase().contains(&term))
                })
                .collect::<Vec<_>>();
            let open = self.groups[g] || !term.is_empty();
            if entries.is_empty() && !term.is_empty() {
                continue;
            }
            n += entries.len();
            list = list.child(
                row()
                    .h(px(35.))
                    .child(
                        btn(("group", g), *group)
                            .icon(icon(if open {
                                I::ChevronDown
                            } else {
                                I::ChevronRight
                            }))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.groups[g] = !s.groups[g];
                                cx.notify()
                            })),
                    )
                    .child(spacer())
                    .child(mono(entries.len().to_string()).text_color(p.blue).bg(p.blue.opacity(0.15)).rounded(px(5.)).px_2())
                    .child(
                        Button::new(("add-cmd", g))
                            .ghost()
                            .small()
                            .icon(icon(I::Plus))
                            .tooltip("组内新增")
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.edit(None, g, false, w, cx)),
                            ),
                    ),
            );
            if !open {
                continue;
            }
            for (i, c) in entries {
                let selected = tab.command_preview.as_ref() == Some(c);
                if selected {
                    preview = c.resolved(tab).ok()
                }
                let line = row()
                    .w_full()
                    .gap_2()
                    .child(
                        mono(if c.slot == 0 {
                            "—".into()
                        } else {
                            format!("{:02}", c.slot)
                        })
                        .w(px(20.))
                        .text_color(p.sub),
                    )
                    .child(div().w(px(82.)).truncate().child(c.name.clone()))
                    .child(
                        mono(c.data.replace(['\r', '\n'], " "))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if selected { p.selected_ink } else { p.sub }),
                    );
                list = list.child(
                    row()
                        .h(px(34.))
                        .rounded_md()
                        .when(selected, |d| d.bg(p.selected))
                        .child(
                            Button::new(("load", i))
                                .ghost()
                                .small()
                                .flex_1()
                                .min_w_0()
                                .child(line)
                                .tooltip(format!("{} · 单击预览，双击填入草稿", c.name))
                                .on_click(cx.listener(move |s, ev: &ClickEvent, w, cx| {
                                    if ev.click_count() == 2
                                        && s.tab().command_preview.as_ref() == Some(&s.library[i])
                                    {
                                        s.choose(i, w, cx);
                                        return;
                                    }
                                    s.tabs[s.active].feedback[Source::Command as usize] = None;
                                    s.tabs[s.active].command_preview = Some(s.library[i].clone());
                                    cx.notify()
                                })),
                        )
                        .child(
                            Button::new(("edit", i))
                                .small()
                                .ghost()
                                .icon(icon(I::Pencil))
                                .tooltip("编辑指令")
                                .on_click(
                                    cx.listener(move |s, _, w, cx| {
                                        s.edit(Some(i), g, false, w, cx)
                                    }),
                                ),
                        ),
                );
            }
        }
        if n == 0 {
            list = list.child(label(
                if self.library.is_empty() {
                    "点击「新建」，或先展开底部常用栏再添加"
                } else {
                    "未找到指令"
                },
                p,
            ))
        }
        let locked = self.editing.is_some() || self.file_busy;
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .px_4()
                    .pt_3()
                    .child(widgets::input(&self.filter).small().cleanable(true)),
            )
            .child(
                band(p, 38.)
                    .child(label("指令库 · 本机保存", p))
                    .child(spacer())
                    .child(
                        btn("import", "导入")
                            .disabled(locked)
                            .on_click(cx.listener(|s, _, _, cx| s.file(true, cx))),
                    )
                    .child(
                        btn("export", "导出")
                            .disabled(locked)
                            .on_click(cx.listener(|s, _, _, cx| s.file(false, cx))),
                    ),
            )
            .child({
                let stretch = bounce::Stretch::inside();
                let body = bounce::bouncing(
                    "command-tree-bounce",
                    &self.command_scroll,
                    list,
                    &stretch,
                    motion::enabled(cx),
                );
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(body)
                    .child(
                        scrollbar::scrollbar(
                            "command-tree-bar",
                            &self.command_scroll,
                            cx.theme().is_dark(),
                        )
                        .stretch(stretch),
                    )
            });
        if let Some(e) = &self.editing {
            let v = e.command(cx);
            let name_error = self.name_error(e.index, &v.name);
            let bytes = v
                .resolved(self.tab())
                .and_then(|(v, h, e)| self.tab().encode(&v, h, e));
            let invalid = name_error.is_some()
                || bytes.is_err()
                || e.name.read(cx).is_composing()
                || e.data.read(cx).is_composing();
            let edit = div()
                .id("edit-form")
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .p_3()
                .border_t_1()
                .border_color(p.edge)
                .child(
                    row()
                        .child(if e.index.is_some() {
                            "编辑指令"
                        } else {
                            "新增指令"
                        })
                        .child(spacer())
                        .child(choices(
                            self.log(),
                            btn("cmd-group", GROUPS[e.group]),
                            GROUPS.map(String::from).to_vec(),
                            e.group,
                            cx,
                            |s, i, _, _| {
                                if let Some(e) = &mut s.editing {
                                    e.group = i
                                }
                            },
                        )),
                )
                .child(
                    line("名称", p)
                        .my_1()
                        .child(div().flex_1().child(widgets::input(&e.name).small()))
                        .child(
                            mono(format!("{}/30", v.name.chars().count()))
                                .text_size(px(12.))
                                .text_color(p.sub),
                        ),
                )
                .when_some(name_error, |d, err| {
                    d.child(div().text_size(px(12.)).text_color(p.bad).child(err))
                })
                .child(
                    line("内容", p).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Textarea::new(&e.data).h(px(42.))),
                    ),
                )
                .child(
                    div().text_size(px(12.)).truncate().child(match bytes {
                        Ok(data) => mono(format!(
                            "{} B   {}",
                            data.len(),
                            hexstr(&data[..data.len().min(11)])
                        ))
                        .text_color(p.sub),
                        Err(err) => div().text_color(p.bad).child(err),
                    }),
                )
                .child(
                    line("格式", p)
                        .my_1()
                        .child(mark(btn("txt", "文本"), !e.hex, p).on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(e) = &mut s.editing {
                                    e.hex = false;
                                    e.end = 0
                                }
                                cx.notify()
                            },
                        )))
                        .child(mark(btn("binary", "HEX"), e.hex, p).on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(e) = &mut s.editing {
                                    e.hex = true;
                                    e.end = 3
                                }
                                cx.notify()
                            },
                        )))
                        .child(choices(
                            self.log(),
                            btn("cmd-end", ENDINGS[e.end].0),
                            endings(),
                            e.end,
                            cx,
                            |s, i, _, _| {
                                if let Some(e) = &mut s.editing {
                                    e.end = i
                                }
                            },
                        )),
                )
                .child(
                    row()
                        .gap_2()
                        .my_1()
                        .child(label("编码", p))
                        .child(choices(
                            self.log(),
                            btn("cmd-codec", ["随会话", "UTF-8", "ASCII", "GBK"][e.encoding])
                                .disabled(e.hex),
                            vec![
                                "随会话".into(),
                                "UTF-8".into(),
                                "ASCII".into(),
                                "GBK".into(),
                            ],
                            e.encoding,
                            cx,
                            |s, i, _, _| {
                                if let Some(e) = &mut s.editing {
                                    e.encoding = i
                                }
                            },
                        ))
                        .child(label("间隔 ms", p))
                        .child(div().w(px(78.)).child(widgets::input(&e.delay).small())),
                )
                .child(line("常用", p).child({
                    let slots: Vec<String> = (0..=7)
                        .map(|i| {
                            if i == 0 {
                                "不固定".into()
                            } else {
                                format!(
                                    "{i:02} · {}",
                                    self.library
                                        .iter()
                                        .find(|c| c.slot == i)
                                        .map_or("空位", |c| c.name.as_str())
                                )
                            }
                        })
                        .collect();
                    choices(
                        self.log(),
                        btn(
                            "slot",
                            if e.slot == 0 {
                                "不固定".to_string()
                            } else {
                                format!("{:02} · 固定到底部", e.slot)
                            },
                        )
                        .tooltip("已有指令时交换位置"),
                        slots,
                        e.slot,
                        cx,
                        |s, i, _, _| {
                            if let Some(e) = &mut s.editing {
                                e.slot = i
                            }
                        },
                    )
                }))
                .when_some(
                    self.library
                        .iter()
                        .enumerate()
                        .find(|(i, c)| e.slot > 0 && c.slot == e.slot && Some(*i) != e.index),
                    |d, (_, other)| {
                        let old = e.index.map_or(0, |i| self.library[i].slot);
                        d.child(div().text_color(p.tx).whitespace_normal().child(format!(
                            "「{}」将{}",
                            other.name,
                            if old == 0 {
                                "取消固定".into()
                            } else {
                                format!("移至 {old:02}")
                            }
                        )))
                    },
                )
                .when(!self.library_note.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(p.bad)
                            .whitespace_normal()
                            .child(self.library_note.clone()),
                    )
                })
                .child(
                    row()
                        .gap_2()
                        .when_some(e.index, |d, idx| {
                            let target_name = self
                                .library
                                .get(idx)
                                .map(|c| c.name.as_str())
                                .unwrap_or("此指令");
                            if e.deleting {
                                d.child(
                                    crate::desktop::ui::widgets::action("delete-confirm")
                                        .small()
                                        .danger()
                                        .label(format!("确认删除「{target_name}」"))
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            if let Some(e) = &mut s.editing
                                                && let Some(i) = e.index
                                            {
                                                let mut next = s.library.clone();
                                                next.remove(i);
                                                s.persist(next, cx);
                                            }
                                            cx.notify()
                                        })),
                                )
                                .child(btn("delete-cancel", "取消删除").on_click(cx.listener(
                                    |s, _, _, cx| {
                                        if let Some(e) = &mut s.editing {
                                            e.deleting = false;
                                        }
                                        cx.notify()
                                    },
                                )))
                            } else {
                                d.child(btn("delete", "删除").text_color(p.bad).on_click(
                                    cx.listener(|s, _, _, cx| {
                                        if let Some(e) = &mut s.editing {
                                            e.deleting = true;
                                        }
                                        cx.notify()
                                    }),
                                ))
                            }
                        })
                        .child(spacer())
                        .child(
                            btn("cancel-edit", "取消").on_click(cx.listener(|s, _, _, cx| {
                                s.editing = None;
                                s.library_note.clear();
                                cx.notify()
                            })),
                        )
                        .child(
                            crate::desktop::ui::widgets::action("commit")
                                .small()
                                .primary()
                                .label(if self.library_note.starts_with("保存失败") {
                                    "重新保存"
                                } else {
                                    "保存指令"
                                })
                                .disabled(invalid)
                                .on_click(cx.listener(|s, _, _, cx| s.commit(cx))),
                        ),
                );
            panel = div().flex().flex_col().flex_1().min_h_0().child(edit)
        }
        if self.editing.is_none() {
            panel = panel.child(self.entry_actions(preview, p, cx))
        }
        panel.when(
            self.editing.is_none() && !self.library_note.is_empty(),
            |d| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .whitespace_normal()
                        .text_color(if self.library_note.starts_with("已") {
                            p.good
                        } else {
                            p.bad
                        })
                        .child(self.library_note.clone()),
                )
            },
        )
    }
}

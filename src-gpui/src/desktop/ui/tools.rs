use super::*;
pub(super) fn meter(ratio: f32, p: Palette) -> Div {
    div()
        .w_full()
        .h(px(5.))
        .rounded_sm()
        .bg(p.edge)
        .child(div().h_full().w(relative(ratio)).rounded_sm().bg(p.blue))
}
fn group(title: &'static str, p: Palette) -> Div {
    row()
        .gap_2()
        .mt_2()
        .text_color(p.sub)
        .text_size(px(12.))
        .child(title)
        .child(div().h(px(1.)).flex_1().bg(p.edge))
}
pub(super) fn input(label: &'static str, value: &Entity<InputState>) -> Div {
    row()
        .gap_2()
        .h_7()
        .flex_shrink_0()
        .min_w_0()
        .child(label)
        .child(div().flex_1().min_w_0().child(widgets::input(value).small()))
}
fn list(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_3()
        .gap_2()
        .text_size(px(13.))
}
mod rules;
mod joint_panel;
pub(in crate::desktop) use rules::ToolsForm;
impl Console {
    pub(super) fn settings_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let t = self.tab();
        let mut bar = div().flex().flex_col().px_2().py_1().flex_shrink_0();
        let mut line = row().gap_0().flex_wrap();
        for (i, label) in ["收发", "文件", "校验", "自动化", "协议", "工作区", "报文", "触发", "离线", "联调"].iter().enumerate() {
            if i == 5 {
                bar = bar.child(line);
                line = row().gap_0().flex_wrap();
            }
            line = line.child(
                mark(btn(("section", i), *label), t.opts.section == i, p).on_click(cx.listener(
                    move |s, _, w, cx| {
                        if i == 9 { s.open_joint(s.joint.page,w,cx); return; }
                        if i >= 3 && s.tab().tools_form.is_none() {
                            let form = ToolsForm::new(w, cx);
                            s.tabs[s.active].tools_form = Some(form);
                        }
                        s.tabs[s.active].opts.section = i;
                        cx.notify()
                    },
                )),
            );
        }
        let content = match t.opts.section {
            1 => self.file_panel(p, cx),
            2 => self.check_panel(p, cx),
            3 => self.automation_panel(p, cx),
            4 => self.protocol_panel(p, cx),
            5..=8 => self.lab_panel(p, cx),
            9 => self.joint_panel(p, cx),
            _ => self.param_panel(p, cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(bar.child(line))
            .child(content)
    }
    fn check_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let t = self.tab();
        let o = &t.opts;
        let locked = t.timer.is_some() || o.file.running || t.serial.pending.is_some();
        let mut body = list("checksum-body")
            .child(group("草稿自动追加", p))
            .child(choices(
                self.log(),
                crate::desktop::ui::widgets::action("checksum")
                    .small()
                    .w_full()
                    .label(checksum::NAMES[o.check])
                    .disabled(locked),
                checksum::NAMES.map(String::from).to_vec(),
                o.check,
                cx,
                |s, i, _, cx| {
                    let t = &mut s.tabs[s.active];
                    if t.timer.is_none() && !t.opts.file.running && t.serial.pending.is_none() {
                        t.opts.check = i;
                        t.feedback[Source::Draft as usize] = None;
                        cx.notify()
                    }
                },
            ))
            .child(
                div()
                    .text_color(p.sub)
                    .child("仅草稿和草稿定时发送。校验插在结束符前。"),
            )
            .when(locked, |d| d.child("请等待写入完成或停止任务再修改"));
        if checksum::has_endian(o.check) {
            let mut order = row().gap_2().child("字节序");
            for (i, label) in ["小端", "大端"].iter().enumerate() {
                order = order.child(
                    mark(
                        btn(
                            ("byte-order", i),
                            t.payload(cx).map_or_else(
                                |_| label.to_string(),
                                |data| {
                                    let end = data.len() - ENDINGS[t.ending].1.len();
                                    let n = checksum::width(o.check);
                                    let mut bytes = data[end - n..end].to_vec();
                                    if o.big_endian != (i == 1) {
                                        bytes.reverse();
                                    }
                                    format!("{} {}", label, hexstr(&bytes))
                                },
                            ),
                        ),
                        o.big_endian == (i == 1),
                        p,
                    )
                    .disabled(locked)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let t = &mut s.tabs[s.active];
                        if t.timer.is_none() && !t.opts.file.running && t.serial.pending.is_none() {
                            t.opts.big_endian = i == 1;
                            t.feedback[Source::Draft as usize] = None;
                            cx.notify()
                        }
                    })),
                );
            }
            body = body.child(order);
        }
        if o.check != 0 {
            body = body.child(group("待发送字节", p));
            body = match t.payload(cx) {
                Ok(data) => {
                    let end = data.len() - ENDINGS[t.ending].1.len();
                    let n = checksum::width(o.check);
                    let sum = &data[end - n..end];
                    let mut canonical = sum.to_vec();
                    if !o.big_endian {
                        canonical.reverse();
                    }
                    let value = format!("0x{}", hexstr(&canonical).replace(' ', ""));
                    let full = hexstr(&data);
                    let copy = |id: &'static str, label: &'static str, text: String| {
                        btn(id, label).on_click(cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                        }))
                    };
                    body.child(
                        row()
                            .child("校验值")
                            .child(spacer())
                            .child(mono(value.clone()).text_color(p.tx))
                            .child(copy("copy-sum", "复制值", value)),
                    )
                    .child(
                        row()
                            .child("正文")
                            .child(spacer())
                            .child(mono(format!("{} B", end - n))),
                    )
                    .children(
                        data[..end - n]
                            .chunks(12)
                            .take(6)
                            .map(|chunk| mono(hexstr(chunk))),
                    )
                    .when(end - n > 72, |d| d.child("… 仅显示前 72 B 正文"))
                    .child(
                        row()
                            .child("校验字节")
                            .child(spacer())
                            .child(mono(hexstr(sum)).text_color(p.tx)),
                    )
                    .child(
                        row().child("结束符").child(spacer()).child(
                            mono(if end == data.len() {
                                "无".into()
                            } else {
                                hexstr(&data[end..])
                            })
                            .text_color(p.rx),
                        ),
                    )
                    .child(
                        row()
                            .child(format!("合计 {} B", data.len()))
                            .child(spacer())
                            .child(copy("copy-packet", "复制完整 HEX", full)),
                    )
                }
                Err(e) => body.child(div().text_color(p.sub).child(e)),
            };
        }
        div().flex().flex_col().min_h_0().flex_1().child(body)
    }
    fn file_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let t = self.tab();
        let f = &t.opts.file;
        let active = f.running;
        let settings = f.settings(cx);
        let body = list("file-body")
            .child(group("传输协议", p))
            .child(
                row().gap_2().child("协议").child(
                    div().flex_1().min_w_0().child(choices(
                        self.log(),
                        btn("file-mode", f.mode.label())
                            .outline()
                            .disabled(active)
                            .tooltip("原始流按固定分包发送；XMODEM/YMODEM 支持 Bootloader 握手、CRC16 与自动重传"),
                        xmodem::Mode::ALL
                            .iter()
                            .map(|m| m.label().to_owned())
                            .collect(),
                        f.mode.index(),
                        cx,
                        |s, i, _, cx| {
                            let f = &mut s.tabs[s.active].opts.file;
                            if !f.running {
                                f.mode = xmodem::Mode::from_index(i);
                                cx.notify();
                            }
                        },
                    )),
                ),
            )
            .child(group("待发送文件", p))
            .child(
                btn(
                    "pick-payload",
                    if f.loading {
                        "正在读取…"
                    } else if f.len() == 0 {
                        "选择文件…"
                    } else {
                        "更换文件…"
                    },
                )
                .disabled(f.loading || active)
                .on_click(cx.listener(|s, _, _, cx| s.pick_payload(cx))),
            )
            .when(f.len() > 0, |d| {
                d.child(
                    div()
                        .id("payload-name")
                        .flex_shrink_0()
                        .h_5()
                        .truncate()
                        .child(f.name.clone())
                        .tooltip({
                            let name = f.name.clone();
                            move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(name.clone())
                                    .build(w, cx)
                            }
                        }),
                )
                .child(mono(format!("{} B", count(f.len()))).flex_shrink_0())
            })
            .when(!f.mode.is_protocol(), |d| {
                d.child(group("分包发送", p).flex_shrink_0())
                    .child(
                        row().gap_2().child("每包 B").child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(widgets::input(&f.size).small().disabled(active)),
                        ),
                    )
                    .child(
                        row().gap_2().child("间隔 ms").child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(widgets::input(&f.gap).small().disabled(active)),
                        ),
                    )
                    .child(div().text_color(p.sub).child(f.mode.summary()))
                    .child(match settings {
                        Err(reason) => div().text_color(p.bad).child(reason),
                        Ok((size, _)) if f.len() > 0 => div().text_color(p.sub).child(format!(
                            "共 {} 包 · 末包 {} B",
                            count(f.len().div_ceil(size)),
                            count((f.len() - 1) % size + 1)
                        )),
                        _ => div(),
                    })
            })
            .when(f.mode.is_protocol(), |d| {
                let block_sz = if f.mode == xmodem::Mode::Xmodem128 {
                    128
                } else {
                    1024
                };
                d.child(group("协议参数", p).flex_shrink_0())
                    .child(
                        div()
                            .text_color(p.sub)
                            .whitespace_normal()
                            .child(f.mode.summary()),
                    )
                    .when(f.len() > 0, |d| {
                        let blocks = f.len().div_ceil(block_sz);
                        d.child(
                            div().text_color(p.sub).child(format!(
                                "预计 {} 块 · 握手超时 30 s · 单包超时 5 s",
                                count(blocks)
                            )),
                        )
                    })
            });
        let target = t
            .serial
            .selected
            .as_ref()
            .map_or_else(|| t.target(), |d| self.device_label(d));
        let reason = if active {
            ""
        } else {
            t.file_plan(cx).err().unwrap_or_default()
        };
        let action = if active {
            crate::desktop::ui::widgets::action("stop-file")
                .label(f.stop_label())
                .disabled(f.stopping)
                .on_click(cx.listener(|s, _, _, cx| {
                    s.tabs[s.active].opts.file.cancel();
                    cx.notify()
                }))
        } else {
            crate::desktop::ui::widgets::action("start-file")
                .primary()
                .label(format!(
                    "{} → {}",
                    if f.progress() > 0. {
                        "从头重发"
                    } else {
                        "发送文件"
                    },
                    t.target()
                ))
                .disabled(!reason.is_empty())
                .on_click(cx.listener(|s, _, _, cx| {
                    s.tabs[s.active].start_file(cx);
                    s.sync_island(cx);
                    cx.notify()
                }))
        };
        let footer = div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .p_3()
            .border_t_1()
            .border_color(p.edge)
            .text_size(px(12.))
            .when(active || f.progress() > 0., |d| {
                d.child(meter(f.progress(), p))
                    .child(mono(f.metrics()).text_color(p.sub))
            })
            .when(!f.note.is_empty(), |d| {
                d.child(
                    div()
                        .id("file-status")
                        .role(Role::Status)
                        .aria_label(f.note.clone())
                        .child(f.note.clone()),
                )
            })
            .when(!reason.is_empty() && settings.err() != Some(reason), |d| {
                d.child(div().text_color(p.sub).child(reason))
            })
            .child(
                row()
                    .gap_2()
                    .child(div().flex_1().min_w_0().truncate().child(target))
                    .child(mono(t.serial.summary(cx)).text_color(p.sub)),
            )
            .child(action.w_full());
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .child(body)
            .child(footer)
    }
    fn param_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let t = self.tab();
        let o = &t.opts;
        let l = t.log.read(cx);
        let locked = self.prefs.borrow().locked;
        let frame = ["换行", "空闲间隔", "固定长度", "分隔符", "帧头尾"];
        let live = t.timer.is_some();
        let mut body =
            list("session-settings").child(mono(t.target()).font_weight(FontWeight::SEMIBOLD));
        if locked {
            body = body.child(
                div()
                    .whitespace_normal()
                    .child("配置不可读。恢复前保留损坏原件，重启后生效。"),
            );
            for (reset, label) in [(false, "恢复上次备份"), (true, "保留原件并重置配置")]
            {
                body = body.child(btn(label, label).on_click(cx.listener(move |s, _, _, cx| {
                    let target = s.log();
                    s.tabs[s.active].opts.note = "正在恢复配置…".into();
                    cx.notify();
                    cx.spawn(async move |weak, cx| {
                        let result = cx
                            .background_spawn(async move { Preferences::recover(reset) })
                            .await;
                        let _ = weak.update(cx, |s, cx| {
                            if let Some(t) = s.tabs.iter_mut().find(|t| t.log == target) {
                                t.opts.note = result.unwrap_or_else(|e| format!("恢复失败 · {e}"));
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                })));
            }
        }
        if t.serial.selected.is_some() {
            body = body
                .child(row().child(input("设备别名", &o.alias).flex_1()))
                .child(
                    btn("save-profile", "记住设备与参数")
                        .disabled(
                            locked
                                || !t.serial.options(cx).valid()
                                || !t
                                    .serial
                                    .selected
                                    .as_ref()
                                    .is_some_and(|d| self.unique_device(d)),
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.prefs.borrow_mut().remember(s.tab(), cx);
                            s.tabs[s.active].opts.note = "正常退出时保存，不恢复 DTR / RTS".into();
                            cx.notify()
                        })),
                );
        }
        let n = self.library.iter().filter(|c| c.group == o.group).count();
        let body = body
            .child(group("接收显示 · 即时生效", p))
            .child(
                row()
                    .gap_2()
                    .child(mark(btn("mixed-hex", "混合 HEX"), l.sim().codec == 3, p)
                        .tooltip("仅改变接收显示，发送仍按工具栏编码")
                        .on_click(cx.listener(|s,_,_,cx| {
                            let t=&mut s.tabs[s.active];
                            t.opts.display = (t.opts.display != Some(3)).then_some(3);
                            t.log.update(cx, |l,cx| {
                                l.sim_mut().codec = t.opts.display.unwrap_or(t.serial.cfg.codec);
                                let c=l.analysis().criteria.clone();
                                l.clear_results();
                                if l.filtered(){l.project(c,cx);}
                                cx.notify()
                            });
                        })))
                    .child(
                        mark(
                            btn("control-chars", "显示控制符"),
                            l.sim().controls || l.sim().codec == 3,
                            p,
                        )
                        .disabled(l.sim().codec == 3)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.log().update(cx, |l, cx| {
                                l.sim_mut().controls ^= true;
                                l.clear_results();
                                if l.filtered() {
                                    l.project(l.analysis().criteria.clone(), cx);
                                }
                                cx.notify()
                            })
                        })),
                    ),
            )
            .child(group("接收分帧", p))
            .child(choices(
                self.log(),
                crate::desktop::ui::widgets::action("packet")
                    .small()
                    .w_full()
                    .label(frame[o.draft_frame]),
                frame.map(String::from).to_vec(),
                o.draft_frame,
                cx,
                |s, i, _, cx| {
                    let o = &mut s.tabs[s.active].opts;
                    o.draft_frame = i;
                    o.rx_note.clear();
                    cx.notify()
                },
            ))
            .when(o.draft_frame == 4, |b| {
                b.child(input("帧头 HEX", &o.head_field))
            })
            .when(o.draft_frame >= 3, |b| {
                b.child(input(
                    if o.draft_frame == 3 {
                        "分隔 HEX"
                    } else {
                        "帧尾 HEX"
                    },
                    &o.tail_field,
                ))
            })
            .child(if o.draft_frame == 2 {
                input("帧长 B", &o.length_field)
            } else {
                input("空闲超时 ms", &o.gap_field)
            })
            .when(o.draft_frame >= 3, |d| {
                d.child(
                    div()
                        .text_color(p.sub)
                        .child("标记随帧保留，超时或满 8192 B 提交残段。"),
                )
            })
            .child(
                row()
                    .child(div().text_color(p.sub).child(if t.dirty_receive(cx) {
                        format!("未应用 · 当前{}", frame[o.frame])
                    } else {
                        "已应用".into()
                    }))
                    .child(spacer())
                    .child(
                        crate::desktop::ui::widgets::action("apply-rx")
                            .small()
                            .label("应用分帧")
                            .disabled(!t.dirty_receive(cx))
                            .on_click(cx.listener(|s, _, _, cx| {
                                let t = &mut s.tabs[s.active];
                                t.opts.rx_note = t.apply_receive(cx).err().unwrap_or_default();
                                cx.notify()
                            })),
                    ),
            )
            .when(!o.rx_note.is_empty() && t.dirty_receive(cx), |d| {
                d.child(div().text_color(p.bad).child(o.rx_note.clone()))
            })
            .child(group("发送结束符", p))
            .child(row().child(input("HEX", &o.suffix).flex_1()))
            .child(
                btn("append-suffix", "替换结束符并转为 HEX 草稿").on_click(cx.listener(
                    |s, _, w, cx| {
                        let result = s.add_suffix(w, cx);
                        s.tabs[s.active].opts.note = result
                            .err()
                            .unwrap_or_else(|| "请核对 HEX 草稿，尚未发送".into());
                        cx.notify()
                    },
                )),
            )
            .child(group("定时与序列", p))
            .child(
                row()
                    .gap_2()
                    .child(input("周期 ms", &o.period).flex_1())
                    .child(input("次数", &o.times).flex_1()),
            )
            .child(
                div()
                    .text_color(p.sub)
                    .text_size(px(12.))
                    .child("次数为 0 时持续发送，序列按轮计数。"),
            )
            .child(
                crate::desktop::ui::widgets::action("apply-options")
                    .small()
                    .label("应用定时设置")
                    .disabled(live || !t.dirty_timer(cx))
                    .on_click(cx.listener(|s, _, _, cx| {
                        let t = &mut s.tabs[s.active];
                        t.opts.note = t
                            .apply_timer(cx)
                            .err()
                            .unwrap_or_else(|| "定时设置已应用，需手动启动".into());
                        cx.notify()
                    })),
            )
            .child(
                row()
                    .gap_2()
                    .child(choices(
                        self.log(),
                        btn("sequence-group", GROUPS[o.group]),
                        GROUPS.map(String::from).to_vec(),
                        o.group,
                        cx,
                        |s, i, _, _| s.tabs[s.active].opts.group = i,
                    ))
                    .child(
                        btn("sequence", format!("启动 {} 条 → {}", n, t.target()))
                            .disabled(live || t.dirty_timer(cx) || n == 0 || !t.ready_for_task(cx))
                            .on_click(cx.listener(|s, _, _, cx| {
                                let result = s.sequence(cx);
                                s.tabs[s.active].opts.note = result.err().unwrap_or_default();
                                cx.notify()
                            })),
                    ),
            )
            .child(group("发送历史", p))
            .child(if o.keep && o.confirm_clear_history {
                row()
                    .gap_2()
                    .child(
                        crate::desktop::ui::widgets::action("save-history-confirm")
                            .small()
                            .danger()
                            .label("确认移除本地历史")
                            .disabled(locked)
                            .on_click(cx.listener(|s, _, _, cx| {
                                let t = &mut s.tabs[s.active];
                                t.opts.keep = false;
                                t.opts.confirm_clear_history = false;
                                t.store_history(&mut s.prefs.borrow_mut());
                                t.opts.note = "已关闭并移除本地历史".into();
                                cx.notify()
                            })),
                    )
                    .child(btn("save-history-cancel", "取消").on_click(cx.listener(
                        |s, _, _, cx| {
                            s.tabs[s.active].opts.confirm_clear_history = false;
                            cx.notify()
                        },
                    )))
                    .into_any_element()
            } else {
                mark(
                    btn(
                        "save-history",
                        if t.serial.kind == Kind::Network {
                            "网络历史仅在当前会话保留"
                        } else if o.keep {
                            "关闭并移除本地历史…"
                        } else {
                            "本机明文保存最近 32 条"
                        },
                    ),
                    o.keep,
                    p,
                )
                .disabled(locked || t.serial.kind == Kind::Network || t.serial.kind == Kind::Physical && t.serial.selected.is_none())
                .on_click(cx.listener(|s, _, _, cx| {
                    let t = &mut s.tabs[s.active];
                    if t.opts.keep {
                        t.opts.confirm_clear_history = true;
                    } else {
                        t.opts.keep = true;
                        t.opts.confirm_clear_history = false;
                        t.store_history(&mut s.prefs.borrow_mut());
                        t.opts.note = "退出时更新本地历史".into();
                    }
                    cx.notify()
                }))
                .into_any_element()
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(body)
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_color(p.sub)
                    .whitespace_normal()
                    .child(if locked && o.note.is_empty() {
                        "本地配置不可读，已禁止覆盖".to_owned()
                    } else {
                        o.note.clone()
                    }),
            )
    }

    pub(super) fn pick_record_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let target = self.log();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择保存目录".into()),
        });
        cx.spawn_in(w, async move |weak, cx| {
            if let Some(dir) = picker
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|mut paths| paths.pop())
            {
                let _ = weak.update_in(cx, |s, w, cx| {
                    if let Some(t) = s.tabs.iter().find(|t| t.log == target)
                        && t.log.read(cx).sim().recorder.is_none()
                    {
                        t.opts.export.dir.update(cx, |v, cx| {
                            v.set_value(dir.to_string_lossy().to_string(), w, cx)
                        });
                        cx.notify()
                    }
                });
            }
        })
        .detach()
    }
    pub(super) fn export_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let t = self.tab();
        let e = &t.opts.export;
        let l = t.log.read(cx);
        let recorder = &l.sim().recorder;
        let active = recorder.as_ref().and_then(archive::Recorder::progress);
        let progress = active.as_ref().or(e.last.as_ref());
        let formats = [
            "BIN · 原始字节",
            "TXT · 时间与方向",
            "HEX · 十六进制",
            "CSV · time_ms / 方向 / 长度 / HEX",
        ];
        let directions = ["全部收发", "仅接收 RX", "仅发送 TX"];
        let scopes = [
            "当前缓存（含暂停数据）",
            "选区（当前视图）",
            "当前视图（含过滤）",
            "监视器选区（全部收发）",
            "事件片段（全部收发）",
        ];
        let selected_interval = if e.scope == 4 {
            e.event
        } else {
            l.sim().monitor.interval()
        };
        let body = list("export-options")
            .child(mono(t.target()))
            .child(group("保存目录 · 自动生成新文件", p))
            .when(e.format == 3 || e.csv, |d| {
                d.child(div().text_color(p.sub).whitespace_normal().child(
                    if t.serial.kind == ports::Kind::Demo {
                        "time_ms · 模拟时钟毫秒"
                    } else {
                        "time_ms · 上位机 UTC 时间戳（毫秒）"
                    },
                ))
            })
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(widgets::input(&e.dir).small().disabled(recorder.is_some())),
                    )
                    .child(
                        btn("pick-folder", "浏览…")
                            .disabled(recorder.is_some())
                            .on_click(cx.listener(|s, _, w, cx| s.pick_record_folder(w, cx))),
                    ),
            )
            .child(group("手动导出", p))
            .child(choices(
                self.log(),
                crate::desktop::ui::widgets::action("file-type")
                    .small()
                    .w_full()
                    .label(formats[e.format]),
                formats.map(String::from).to_vec(),
                e.format,
                cx,
                |s, i, _, _| s.tabs[s.active].opts.export.format = i,
            ))
            .child(choices(
                self.log(),
                crate::desktop::ui::widgets::action("scope").small().w_full().label(scopes[e.scope]),
                scopes.map(String::from).to_vec(),
                e.scope,
                cx,
                |s, i, _, _| s.tabs[s.active].opts.export.scope = i,
            ))
            .when(matches!(e.scope, 3 | 4), |d| {
                let label = if let Some(b) = selected_interval {
                    match l.sim().monitor.rows_in(b, l.sim().row_count()) {
                        Ok(rows) => format!(
                            "{} – {} UTC · {} 行 · {} B",
                            simulation::clock_text(b.start),
                            simulation::clock_text(b.time),
                            count(rows.len()),
                            count(b.bytes.iter().sum())
                        ),
                        Err(reason) => reason.into(),
                    }
                } else {
                    if e.scope == 4 {
                        "请从通信事件列表选择片段".into()
                    } else {
                        "请在通信监视器中选择时间区间".into()
                    }
                };
                d.child(div().text_color(p.sub).whitespace_normal().child(label))
            })
            .child(
                crate::desktop::ui::widgets::action("do-export")
                    .small()
                    .primary()
                    .label(if e.busy {
                        "正在处理…"
                    } else {
                        "导出文件"
                    })
                    .disabled(
                        e.busy
                            || l.sim().stored == 0
                            || matches!(e.scope, 3 | 4)
                                && selected_interval.is_none_or(|b| {
                                    l.sim().monitor.rows_in(b, l.sim().row_count()).is_err()
                                })
                            || matches!(e.scope, 1 | 2) && l.analysis().applying
                            || e.scope == 1 && l.selection.range().is_empty(),
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.export_snapshot(cx))),
            )
            .child(
                row().child(group("自动记录", p)).child(spacer()).child(
                    btn("recover-volume", "恢复分卷…")
                        .tooltip("从 .bin.partial 或 .csv.partial 另存副本，保留原件")
                        .disabled(e.busy || recorder.is_some())
                        .on_click(cx.listener(|s, _, _, cx| s.recover_volume(cx))),
                ),
            )
            .child(
                row()
                    .gap_2()
                    .child("格式")
                    .child(spacer())
                    .child(
                        mark(btn("auto-bin", "BIN 原始"), !e.csv, p)
                            .disabled(recorder.is_some())
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.tab().log.read(cx).sim().recorder.is_none() {
                                    s.tabs[s.active].opts.export.csv = false;
                                    cx.notify()
                                }
                            })),
                    )
                    .child(
                        mark(btn("auto-csv", "CSV · time_ms"), e.csv, p)
                            .disabled(recorder.is_some())
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.tab().log.read(cx).sim().recorder.is_none() {
                                    s.tabs[s.active].opts.export.csv = true;
                                    cx.notify()
                                }
                            })),
                    ),
            )
            .child(row().gap_2().child("方向").child(spacer()).child(choices(
                self.log(),
                btn("record-dir", directions[e.direction]).disabled(recorder.is_some()),
                directions.map(String::from).to_vec(),
                e.direction,
                cx,
                |s, i, _, cx| {
                    if s.tab().log.read(cx).sim().recorder.is_none() {
                        s.tabs[s.active].opts.export.direction = i
                    }
                },
            )))
            .child(
                row()
                    .gap_2()
                    .child(if e.csv {
                        "分卷 MiB · 1–64"
                    } else {
                        "分卷 MiB · 1–1024"
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(widgets::input(&e.size).small().disabled(recorder.is_some())),
                    ),
            )
            .child(
                row().gap_2().child("定时切卷").child(spacer()).child(choices(
                    self.log(),
                    btn(
                        "record-rotate",
                        archive::ROTATE_PRESETS
                            .get(e.rotate)
                            .map_or("关闭", |(_, s)| *s),
                    )
                    .disabled(recorder.is_some())
                    .tooltip("与分卷体积上限先到先切，适合长时间无人值守采集"),
                    archive::ROTATE_PRESETS
                        .iter()
                        .map(|(_, s)| (*s).to_owned())
                        .collect(),
                    e.rotate,
                    cx,
                    |s, i, _, cx| {
                        if s.tab().log.read(cx).sim().recorder.is_none() {
                            s.tabs[s.active].opts.export.rotate = i;
                            let keep = s.tabs[s.active].opts.export.keep;
                            s.prefs.borrow_mut().set_archive_policy(i, keep);
                            cx.notify();
                        }
                    },
                )),
            )
            .child(
                row().gap_2().child("滚动保留").child(spacer()).child(choices(
                    self.log(),
                    btn(
                        "record-keep",
                        archive::KEEP_PRESETS
                            .get(e.keep)
                            .map_or("不限", |(_, s)| *s),
                    )
                    .disabled(recorder.is_some())
                    .tooltip("仅清理本次录制超出上限的最旧分卷，不触碰目录中其他文件"),
                    archive::KEEP_PRESETS
                        .iter()
                        .map(|(_, s)| (*s).to_owned())
                        .collect(),
                    e.keep,
                    cx,
                    |s, i, _, cx| {
                        if s.tab().log.read(cx).sim().recorder.is_none() {
                            s.tabs[s.active].opts.export.keep = i;
                            let rotate = s.tabs[s.active].opts.export.rotate;
                            s.prefs.borrow_mut().set_archive_policy(rotate, i);
                            cx.notify();
                        }
                    },
                )),
            )
            .child(
                div()
                    .text_color(p.sub)
                    .child("暂停不影响记录。停止后完成分卷，异常中断可恢复副本。"),
            )
            .when_some(progress, |d, progress| {
                let t = progress.seconds;
                let path = progress.path.clone();
                let log_path = path.clone();
                let file = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                d.child(
                    row()
                        .gap_1()
                        .child(mono(format!(
                            "{:02}:{:02}:{:02}",
                            t / 3600,
                            t / 60 % 60,
                            t % 60
                        )))
                        .child(spacer())
                        .child(format!(
                            "分卷 {:03}{}",
                            progress.volume,
                            if progress.pruned > 0 {
                                format!(" · 已清理 {}", progress.pruned)
                            } else {
                                String::new()
                            }
                        ))
                        .child(spacer())
                        .child(mono(format!("{} B", count(progress.bytes)))),
                )
                .when(recorder.is_some(), |d| {
                    let mib = progress.free >> 20;
                    let eta = if progress.seconds > 0 && progress.bytes > 0 {
                        let secs = progress.free.saturating_sub(16 << 20) as f64
                            * progress.seconds as f64
                            / progress.bytes as f64;
                        if secs < 60. {
                            " · 预计不足 1 分钟".into()
                        } else if secs < 3600. {
                            format!(" · 约 {:.0} 分钟", secs / 60.)
                        } else {
                            format!(" · 按均速约 {:.1} h", secs / 3600.)
                        }
                    } else {
                        String::new()
                    };
                    d.child(
                        div()
                            .text_color(p.sub)
                            .child(format!("可用 {mib} MiB{eta}")),
                    )
                })
                .child(div().truncate().text_color(p.sub).child(file))
                .child(
                    row()
                        .child(
                            btn("open-archive-dir", "打开目录")
                                .icon(icon(I::FolderOpen))
                                .tooltip(path.display().to_string())
                                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path))),
                        )
                        .child(spacer())
                        .when(
                            recorder.is_none()
                                && progress.bytes > 0
                                && log_path.extension().is_some_and(|v| v == "csv"),
                            |d| {
                                d.child(
                                    btn("open-last-csv", "查看此卷")
                                        .disabled(self.offline.busy)
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.open_trace(log_path.clone(), w, cx)
                                        })),
                                )
                            },
                        ),
                )
            })
            .child(
                div()
                    .text_color(p.sub)
                    .whitespace_normal()
                    .child(e.note.clone()),
            );
        div().flex().flex_col().flex_1().min_h_0().child(body)
    }
}

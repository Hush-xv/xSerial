use super::*;

impl Console {
    pub(in crate::desktop) fn terminal_active(&self) -> bool {
        !self.offline.visible && !self.tabs.is_empty() && self.tab().term.active
    }

    pub(in crate::desktop) fn terminal_focused(&self, w: &Window, cx: &App) -> bool {
        self.terminal_active() && self.tab().term.view.read(cx).focus.is_focused(w)
    }

    pub(in crate::desktop) fn set_terminal_mode(
        &mut self,
        enable: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = &mut self.tabs[self.active];
        if tab.term.active == enable {
            if enable {
                tab.term.view.read(cx).focus.clone().focus(w, cx);
            }
            return;
        }
        tab.term.active = enable;
        if enable {
            // Leaving Trice decoded view if active so terminal takes center stage cleanly.
            self.search = false;
            tab.term.view.update(cx, |v, cx| {
                v.focus.focus(w, cx);
                v.scroll_to_bottom();
                cx.notify();
            });
        } else {
            self.focus_workspace(w, cx);
        }
        self.regions.batch(cx);
        cx.notify();
    }

    pub(in crate::desktop) fn terminal_page(&self, p: Palette, _cx: &Context<Self>) -> Div {
        let view = self.tab().term.view.clone();
        let mut box_div = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden();
        if theme::prism_enabled() && settings::current().optics.mode != 0 {
            let o = prism::effective(settings::optics());
            let mask = (o.log_mask as f32 / 100. + 0.04).min(1.);
            box_div = box_div.bg(p.bg.opacity(match o.material {
                2 => 1.,
                1 => mask + (1. - mask) * 0.48,
                _ => mask,
            }));
        } else {
            box_div = box_div.bg(p.bg);
        }
        box_div.child(view)
    }

    pub(in crate::desktop) fn export_terminal_log(&mut self, cx: &mut Context<Self>) {
        let text = self.tabs[self.active].term.view.read(cx).term.dump_text();
        if text.is_empty() {
            self.tabs[self.active].term.view.update(cx, |v, cx| {
                v.set_status("终端内容为空，无需导出".into());
                cx.notify();
            });
            self.regions.batch(cx);
            cx.notify();
            return;
        }
        let save = cx.prompt_for_new_path(
            std::path::Path::new("."),
            Some("xserial-terminal.txt"),
        );
        let target_log = self.log();
        cx.spawn(async move |weak, cx| {
            let path = save.await.ok().and_then(Result::ok).flatten();
            let Some(path) = path else {
                return;
            };
            let res = cx
                .background_spawn(async move { std::fs::write(&path, text.as_bytes()) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if let Some(tab) = s.tabs.iter_mut().find(|t| t.log == target_log) {
                    let msg = match res {
                        Ok(()) => "已导出终端日志".to_owned(),
                        Err(e) => format!("导出失败 · {e}"),
                    };
                    tab.term.view.update(cx, |v, cx| {
                        v.set_status(msg);
                        cx.notify();
                    });
                }
                s.regions.batch(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::desktop) fn send_terminal_command(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cmd) = self.library.get(index).cloned() else {
            return;
        };
        let tab = &mut self.tabs[self.active];
        let connected = tab.log.read(cx).sim().connected;
        if !connected || tab.opts.file.running || tab.serial.stopping {
            let msg = if !connected {
                "串口未连接 · 无法发送快捷指令"
            } else {
                "端口忙 · 暂无法发送快捷指令"
            };
            tab.term.view.update(cx, |v, cx| {
                v.set_status(msg.into());
                v.focus.focus(w, cx);
                cx.notify();
            });
            self.regions.batch(cx);
            cx.notify();
            return;
        }
        let codec = if cmd.encoding == 0 {
            tab.serial.cfg.codec
        } else {
            (cmd.encoding - 1) as u8
        };
        match Tab::encoded(&cmd.data, cmd.hex, cmd.end, codec) {
            Ok(bytes) if !bytes.is_empty() => {
                tab.term.tx.push_immediate(bytes);
                tab.pump_terminal(Instant::now(), cx);
                tab.term.view.update(cx, |v, cx| {
                    v.set_status(format!("已发送 · {}", cmd.name));
                    v.focus.focus(w, cx);
                    cx.notify();
                });
                self.loop_wake.notify();
            }
            Ok(_) => {
                tab.term.view.update(cx, |v, cx| {
                    v.set_status("指令内容为空".into());
                    v.focus.focus(w, cx);
                    cx.notify();
                });
            }
            Err(err) => {
                tab.term.view.update(cx, |v, cx| {
                    v.set_status(format!("指令编码失败 · {err}"));
                    v.focus.focus(w, cx);
                    cx.notify();
                });
            }
        }
        self.regions.batch(cx);
        cx.notify();
    }

    fn terminal_quick_bar(&self, p: Palette, connected: bool, cx: &Context<Self>) -> Div {
        let mut bar = band(p, 32.)
            .border_t_1()
            .border_color(p.edge)
            .bg(prism::panel(p.panel, 0.72))
            .gap_1();
        let mut count = 0usize;
        for slot in 1..=7 {
            let Some((i, c)) = self
                .library
                .iter()
                .enumerate()
                .find(|(_, v)| v.slot == slot)
            else {
                continue;
            };
            count += 1;
            let name = c.name.clone();
            let tip = format!("{:02} · {} · 点击直接发送到终端", slot, c.name);
            bar = bar.child(
                widgets::action(("term-quick", i))
                    .ghost()
                    .small()
                    .max_w(px(132.))
                    .disabled(!connected)
                    .tooltip(tip)
                    .child(
                        row()
                            .gap_1()
                            .child(
                                mono(format!("{slot:02}"))
                                    .text_size(px(11.))
                                    .text_color(p.sub),
                            )
                            .child(div().min_w_0().truncate().child(name)),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.send_terminal_command(i, w, cx);
                    })),
            );
        }
        if count == 0 {
            bar = bar
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.sub)
                        .child("快捷指令栏复用指令库常用位 01–07，当前尚未固定指令"),
                )
                .child(
                    btn("term-quick-setup", "去指令库配置")
                        .ghost()
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.pane = Some(Pane::Commands);
                            cx.notify();
                        })),
                );
        }
        bar.child(spacer()).child(
            tool("term-quick-manage", I::Plus, "打开指令库管理或新增常用指令")
                .on_click(cx.listener(|s, _, _, cx| {
                    s.pane = Some(Pane::Commands);
                    cx.notify();
                })),
        )
    }

    /// Compact 36px SecureCRT-inspired micro-bar (+ optional 32px quick command strip)
    /// replacing the draft composer in Terminal mode.
    pub(in crate::desktop) fn terminal_bar(&self, p: Palette, cx: &Context<Self>) -> Div {
        let tab = self.tab();
        let tv = tab.term.view.read(cx);
        let cfg = tv.cfg;
        let connected = tab.log.read(cx).sim().connected;
        let can_break = connected && tab.serial.kind == Kind::Physical;
        let cols = tv.term.cols();
        let rows = tv.term.rows();
        let alt = tv.term.alt_screen_active();
        let mouse_on = tv.term.mouse_reporting();
        let status_msg = tv.active_status().map(str::to_owned);
        let pasting = tab.term.tx.pending_chunks();
        let show_quick = self.prefs.borrow().terminal_quick_bar();
        let owner = cx.weak_entity();
        let session_id = self.log().entity_id();

        let opts_summary = format!(
            "终端选项{}",
            if cfg.local_echo { " · 回显" } else { "" }
        );
        let options_menu = btn("term-options-menu", opts_summary)
            .ghost()
            .dropdown_caret(true)
            .tooltip("套用嵌入式预设、配置回显/换行/编码、导出终端全文（Shift+右键可呼出菜单）")
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                #[derive(Clone, Copy)]
                enum Opt {
                    Preset(TermPreset),
                    Echo,
                    ImplicitCr,
                    EnterCrlf,
                    BackspaceDel,
                    CopyOnSelect,
                    Delay(u64),
                    CopyAll,
                    ExportText,
                }
                let apply = |owner: WeakEntity<Console>, opt: Opt| {
                    move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = owner.update(cx, |s, cx| {
                            match opt {
                                Opt::CopyAll => {
                                    let view = s.tabs[s.active].term.view.clone();
                                    view.update(cx, |v, cx| {
                                        v.copy_all(cx);
                                    });
                                    s.regions.batch(cx);
                                    cx.notify();
                                    return;
                                }
                                Opt::ExportText => {
                                    s.export_terminal_log(cx);
                                    return;
                                }
                                _ => {}
                            }
                            let cur = s.tabs[s.active].term.view.read(cx).cfg;
                            let mut next = cur;
                            let mut preset_note = None;
                            match opt {
                                Opt::Preset(pr) => {
                                    next = pr.apply(cur);
                                    preset_note = Some(format!("已应用预设 · {}", pr.short_name()));
                                }
                                Opt::Echo => next.local_echo ^= true,
                                Opt::ImplicitCr => next.implicit_cr_on_lf ^= true,
                                Opt::EnterCrlf => next.enter_crlf ^= true,
                                Opt::BackspaceDel => next.backspace_del ^= true,
                                Opt::CopyOnSelect => {
                                    next.copy_on_select ^= true;
                                    next.right_click_paste = next.copy_on_select;
                                }
                                Opt::Delay(ms) => next.paste_line_delay_ms = ms,
                                Opt::CopyAll | Opt::ExportText => unreachable!(),
                            }
                            for (ti, tab) in s.tabs.iter_mut().enumerate() {
                                let note = if ti == s.active {
                                    preset_note.clone()
                                } else {
                                    None
                                };
                                tab.term.view.update(cx, |v, cx| {
                                    v.cfg = next;
                                    if let Some(m) = note {
                                        v.set_status(m);
                                    }
                                    cx.notify();
                                });
                            }
                            s.prefs.borrow_mut().set_terminal_prefs(next);
                            s.regions.batch(cx);
                            cx.notify();
                        });
                    }
                };
                for (pi, preset) in TermPreset::ALL.into_iter().enumerate() {
                    menu = menu.item(
                        PopupMenuItem::new(preset.label())
                            .target(session_id, 100 + pi)
                            .checked(preset.matches(cfg))
                            .on_click(apply(owner.clone(), Opt::Preset(preset))),
                    );
                }
                menu = menu
                    .separator()
                    .item(
                        PopupMenuItem::new("本地回显（Local Echo）")
                            .target(session_id, 1)
                            .checked(cfg.local_echo)
                            .on_click(apply(owner.clone(), Opt::Echo)),
                    )
                    .item(
                        PopupMenuItem::new("隐式 LF → CRLF（防裸机阶梯换行）")
                            .target(session_id, 2)
                            .checked(cfg.implicit_cr_on_lf)
                            .on_click(apply(owner.clone(), Opt::ImplicitCr)),
                    )
                    .item(
                        PopupMenuItem::new(if cfg.enter_crlf {
                            "回车键发送 \\r\\n（切换为 \\r）"
                        } else {
                            "回车键发送 \\r（切换为 \\r\\n）"
                        })
                        .target(session_id, 3)
                        .checked(cfg.enter_crlf)
                        .on_click(apply(owner.clone(), Opt::EnterCrlf)),
                    )
                    .item(
                        PopupMenuItem::new(if cfg.backspace_del {
                            "退格键发送 DEL 0x7F（切换为 BS 0x08）"
                        } else {
                            "退格键发送 BS 0x08（切换为 DEL 0x7F）"
                        })
                        .target(session_id, 4)
                        .checked(cfg.backspace_del)
                        .on_click(apply(owner.clone(), Opt::BackspaceDel)),
                    )
                    .item(
                        PopupMenuItem::new("选即复制 & 右键粘贴（Shift+右键呼出菜单）")
                            .target(session_id, 5)
                            .checked(cfg.copy_on_select)
                            .on_click(apply(owner.clone(), Opt::CopyOnSelect)),
                    )
                    .separator();
                for (di, &ms) in PASTE_DELAY_PRESETS.iter().enumerate() {
                    let label = if ms == 0 {
                        "粘贴行延时：无延时 (0 ms)".to_owned()
                    } else {
                        format!("粘贴行延时：每行 {ms} ms")
                    };
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .target(session_id, 10 + di)
                            .checked(cfg.paste_line_delay_ms == ms)
                            .on_click(apply(owner.clone(), Opt::Delay(ms))),
                    );
                }
                menu.separator()
                    .item(
                        PopupMenuItem::new("复制终端全文")
                            .target(session_id, 30)
                            .on_click(apply(owner.clone(), Opt::CopyAll)),
                    )
                    .item(
                        PopupMenuItem::new("导出终端日志 (.txt)…")
                            .target(session_id, 31)
                            .on_click(apply(owner.clone(), Opt::ExportText)),
                    )
            });

        let main_bar = band(p, 36.)
            .border_t_1()
            .border_color(p.edge)
            .bg(prism::panel(p.chrome, 0.72))
            .gap_1()
            .child(
                btn("term-ctrl-c", "Ctrl+C")
                    .outline()
                    .disabled(!connected)
                    .text_color(p.bad)
                    .tooltip("立即发送中断信号 0x03（同时中止待粘贴队列）")
                    .on_click(cx.listener(|s, _, w, cx| {
                        let tab = &mut s.tabs[s.active];
                        tab.term.tx.cancel_paste(true);
                        tab.pump_terminal(Instant::now(), cx);
                        tab.term.view.read(cx).focus.clone().focus(w, cx);
                        cx.notify();
                    })),
            )
            .child(
                btn("term-break", "Break")
                    .outline()
                    .disabled(!can_break)
                    .tooltip(if can_break {
                        "发送 250 ms UART 硬件 Break 信号（U-Boot / Linux SysRq）"
                    } else {
                        "仅物理串口已连接时支持硬件 Break 信号"
                    })
                    .on_click(cx.listener(|s, _, w, cx| {
                        let tab = &mut s.tabs[s.active];
                        if tab.serial.link.as_ref().is_some_and(|l| l.send_break(250)) {
                            tab.term.view.update(cx, |v, cx| {
                                v.set_status("已发送 250 ms UART Break".into());
                                v.focus.focus(w, cx);
                                cx.notify();
                            });
                            s.regions.batch(cx);
                            cx.notify();
                        }
                    })),
            )
            .child(
                btn("term-clear", "清屏")
                    .ghost()
                    .tooltip("清空终端屏幕与回滚历史")
                    .on_click(cx.listener(|s, _, w, cx| {
                        let view = s.tabs[s.active].term.view.clone();
                        view.update(cx, |v, cx| {
                            v.clear_screen(cx);
                            v.focus.focus(w, cx);
                        });
                        s.regions.batch(cx);
                        cx.notify();
                    })),
            )
            .child(
                btn("term-reset", "复位")
                    .ghost()
                    .tooltip("复位 VT100 状态机（解决乱码/反色/备用屏卡死 · Ctrl+Shift+R）")
                    .on_click(cx.listener(|s, _, w, cx| {
                        let tab = &mut s.tabs[s.active];
                        tab.term.tx.cancel_paste(false);
                        let view = tab.term.view.clone();
                        view.update(cx, |v, cx| {
                            v.reset_terminal(cx);
                            v.focus.focus(w, cx);
                        });
                        s.regions.batch(cx);
                        cx.notify();
                    })),
            )
            .child(
                btn("term-find", "查找")
                    .ghost()
                    .tooltip("查找终端 10,000 行回滚历史 · Ctrl+Shift+F")
                    .on_click(cx.listener(|s, _, w, cx| {
                        let view = s.tabs[s.active].term.view.clone();
                        view.update(cx, |v, cx| v.open_search(w, cx));
                    })),
            )
            .child(
                btn("term-stty", "同步尺寸")
                    .ghost()
                    .disabled(!connected)
                    .tooltip(format!(
                        "向 Linux/BusyBox 发送 stty rows {rows} cols {cols} 适配当前窗口"
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let tab = &mut s.tabs[s.active];
                        let cmd = format!("stty rows {rows} cols {cols}\r");
                        tab.term.tx.push_immediate(cmd.into_bytes());
                        tab.pump_terminal(Instant::now(), cx);
                        tab.term.view.update(cx, |v, cx| {
                            v.set_status(format!("已发送 stty {cols}×{rows}"));
                            v.focus.focus(w, cx);
                            cx.notify();
                        });
                        s.regions.batch(cx);
                        cx.notify();
                    })),
            )
            .child(sep(p))
            .child(
                mark(btn("term-quick-toggle", "快捷"), show_quick, p)
                    .tooltip("展开或收起 SecureCRT 风格快捷指令栏（常用位 01–07 一点即发）")
                    .on_click(cx.listener(|s, _, _, cx| {
                        let next = !s.prefs.borrow().terminal_quick_bar();
                        s.prefs.borrow_mut().set_terminal_quick_bar(next);
                        s.regions.batch(cx);
                        cx.notify();
                    })),
            )
            .child(
                mark(
                    btn("term-cmd-drawer", "指令库"),
                    self.pane == Some(Pane::Commands),
                    p,
                )
                .tooltip("打开或关闭指令库抽屉")
                .on_click(cx.listener(|s, _, _, cx| {
                    s.pane = if s.pane == Some(Pane::Commands) {
                        None
                    } else {
                        Some(Pane::Commands)
                    };
                    cx.notify();
                })),
            )
            .child(
                mark(
                    btn("term-file-send", "传文件"),
                    self.pane == Some(Pane::Tools) && tab.opts.section == 1,
                    p,
                )
                .tooltip("打开文件发送面板（支持 XMODEM-128 / XMODEM-1K / YMODEM / 原始流）")
                .on_click(cx.listener(|s, _, _, cx| {
                    if s.pane == Some(Pane::Tools) && s.tabs[s.active].opts.section == 1 {
                        s.pane = None;
                    } else {
                        s.tabs[s.active].opts.section = 1;
                        s.pane = Some(Pane::Tools);
                    }
                    cx.notify();
                })),
            )
            .child(options_menu)
            .child(spacer())
            .when(pasting > 0, |r| {
                r.child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.tx)
                        .child(format!("粘贴中 · 剩 {pasting} 行")),
                )
                .child(
                    btn("term-paste-abort", "中止")
                        .ghost()
                        .text_color(p.bad)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.tabs[s.active].term.tx.cancel_paste(false);
                            s.loop_wake.notify();
                            cx.notify();
                        })),
                )
            })
            .when_some(status_msg, |r, msg| {
                r.child(div().text_size(px(12.)).text_color(p.good).child(msg))
            })
            .when(mouse_on, |r| {
                r.child(
                    div()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(p.accent.opacity(0.16))
                        .text_size(px(11.))
                        .text_color(p.accent)
                        .child("鼠标 · Shift选字"),
                )
            })
            .when(alt, |r| {
                r.child(
                    div()
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(p.blue.opacity(0.16))
                        .text_size(px(11.))
                        .text_color(p.blue)
                        .child("备用屏"),
                )
            })
            .child(
                mono(format!("{cols}×{rows}"))
                    .text_size(px(12.))
                    .text_color(p.sub),
            );

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .when(show_quick, |d| {
                d.child(self.terminal_quick_bar(p, connected, cx))
            })
            .child(main_bar)
    }
}

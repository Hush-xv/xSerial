use super::*;
use std::path::PathBuf;

pub(super) fn level_color(level: &str, p: Palette) -> Hsla {
    match level {
        "ERROR" | "ERR" | "FATAL" => p.bad,
        "WARNING" | "WARN" => p.tx,
        "BUILD" | "DEBUG" => p.rx,
        "RAW" => p.sub,
        _ => p.blue,
    }
}
impl Console {
    fn import_profile(&mut self, cx: &mut Context<Self>) {
        if self.offline.busy {
            return;
        }
        self.offline.busy = true;
        self.offline.busy_session = (!self.offline.visible).then(|| self.log());
        let target = self.log();
        let epoch = self.tab().trice.generation;
        let name = self.tab().target();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 manifest.json、til.json、li.json 或 XLOG".into()),
        });
        cx.spawn(async move |weak, cx| {
            let result = match picker.await {
                Ok(Ok(Some(files))) if files.len() == 1 => Some(
                    cx.background_spawn(async move {
                        xlog::import(&files[0]).map_err(|e| format!("导入失败 · {e:#}"))
                    })
                    .await,
                ),
                Ok(Ok(None)) => None,
                _ => Some(Err("导入失败 · 无法选择文件".to_string())),
            };
            let _ = weak.update(cx, |s, cx| {
                s.offline.busy = false;
                s.offline.busy_session = None;
                let note = match result {
                    Some(Ok((p, standalone))) => {
                        if !standalone {
                            s.dictionary_registered(&p.build, cx);
                        }
                        if let Some(t) = s.tabs.iter_mut().find(|t| t.log == target) {
                            if !standalone
                                && (t.trice.received.is_some() || t.trice.manual.is_some())
                            {
                                format!(
                                    "已登记 {} · 仅自动匹配相同构建，保留手动指定",
                                    &p.build[..12]
                                )
                            } else if t.target() != name || t.trice.generation != epoch {
                                "已登记 · 目标状态已变化，未切换字典".into()
                            } else {
                                match t.trice.select(Some(p)) {
                                    Ok(()) => {
                                        t.trice.project = None;
                                        t.trice.project_conflict = None;
                                        format!("{name} · 已应用字典")
                                    }
                                    Err(e) => e.to_string(),
                                }
                            }
                        } else {
                            "已导入字典 · 目标会话已关闭".to_string()
                        }
                    }
                    Some(Err(e)) => e,
                    None => String::new(),
                };
                let applied = note.ends_with("已应用字典") || note.contains("仅自动匹配相同构建");
                s.offline.report(note, applied);
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    pub(super) fn save_xlog(
        &mut self,
        data: xlog::Capture,
        suggested: PathBuf,
        compact: bool,
        cx: &mut Context<Self>,
    ) {
        if self.offline.busy {
            return;
        }
        self.offline.busy = true;
        self.offline.busy_session = (!self.offline.visible).then(|| self.log());
        self.offline.notice =
            "请选择新的 .xlog 文件名 · 包含全部采集字节及匹配的字典和源码位置".into();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let (suggested, note) = cx
                .background_spawn(async move { trp::suggest_export(suggested) })
                .await;
            let Ok(pick) = weak.update(cx, |s, cx| {
                if !note.is_empty() {
                    s.offline.notice = note
                }
                cx.notify();
                cx.prompt_for_new_path(
                    suggested.parent().unwrap_or(std::path::Path::new(".")),
                    suggested.file_name().and_then(|x| x.to_str()),
                )
            }) else {
                return;
            };
            let result = match pick.await {
                Ok(Ok(Some(path))) => {
                    let _ = weak.update(cx, |s, cx| {
                        s.offline.notice = "正在保存 XLOG…".into();
                        cx.notify()
                    });
                    cx.background_spawn(async move {
                        let marker = data.save_marker();
                        data.save(path, compact).map(|note| (note, marker))
                    })
                    .await
                    .map_err(|e| format!("保存失败 · {e:#}"))
                }
                Ok(Ok(None)) => Ok(("已取消保存 · 采集数据保留".into(), None)),
                _ => Err("保存失败 · 无法打开另存为窗口".into()),
            };
            let _ = weak.update(cx, |s, cx| {
                s.offline.busy = false;
                s.offline.busy_session = None;
                if s.exiting && !matches!(&result, Ok((_, Some(_)))) {
                    s.exiting = false;
                    s.save_on_exit = false;
                }
                let success = result.is_ok();
                let note = match result {
                    Ok((note, marker)) => {
                        if let Some((first, bytes)) = marker {
                            for t in &mut s.tabs {
                                t.trice.mark_saved(&first, bytes);
                            }
                        }
                        note
                    }
                    Err(e) => e,
                };
                s.offline.report(note, success);
                cx.notify()
            });
        })
        .detach()
    }
    pub(in crate::desktop) fn save_live(&mut self, compact: bool, cx: &mut Context<Self>) {
        let t = &self.tab().trice;
        if self.offline.busy || t.recorded() == 0 && t.bytes == 0 {
            return;
        }
        let data = if t.recorded() > 0 {
            t.recording_snapshot()
        } else {
            t.snapshot()
        };
        self.save_xlog(data, self.snapshot_path(), compact, cx)
    }
    fn snapshot_path(&self) -> PathBuf {
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        std::env::current_exe()
            .unwrap_or_default()
            .with_file_name(format!("{}-{ns}.xlog", self.tab().target()))
    }
    fn demonstrate(&mut self, cx: &mut Context<Self>) {
        // Both ends must be in-process. Never route demo bytes to a real session.
        let idx = match self.tab().serial.kind {
            Kind::Physical | Kind::Network => return,
            Kind::Demo => self.active,
            Kind::Pair => {
                let Some(i) = self
                    .tabs
                    .iter()
                    .enumerate()
                    .position(|(i, t)| i != self.active && t.serial.kind == Kind::Pair)
                else {
                    return;
                };
                i
            }
        };
        if !self.tabs[idx].ready(cx)
            || self.tabs[idx].timer.is_some()
            || self.tabs[idx].opts.file.running
            || !self.tab().log.read(cx).sim().connected
        {
            self.offline.notice = "演示未发送 · 请连接空闲的模拟或虚拟会话".into();
            return;
        }
        let live = &mut self.tabs[self.active].trice;
        if !live.enabled {
            return;
        }
        match xlog::demo(live.framing) {
            Ok(data) => {
                self.tabs[idx].submit_entry((hexstr(&data), true, 3), Source::Command, false, cx)
            }
            Err(e) => self.offline.notice = format!("演示失败 · {e}"),
        }
    }

    pub(super) fn trice_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let tab = self.tab();
        let t = &tab.trice;
        let busy = self.offline.busy;
        let ready = !busy && t.bytes > 0;
        let discard = t.protected_bytes() > 0;
        let label = if t.enabled {
            "关闭解码"
        } else {
            "启用解码"
        };
        use xlog::Framing;
        let pending_mode =
            t.actual == Framing::Auto && t.bytes > 0 && !t.failed && t.decoded.is_some();
        let framing = parameter(
            self.log(),
            btn("trice-framing", t.framing.label())
                .outline()
                .disabled(t.changed || busy)
                .tooltip("仅重新解析当前会话的 Trice 缓存，不发送数据。TCOBS 使用 v1"),
            Framing::MENU.iter().map(|m| m.label().to_owned()).collect(),
            Framing::MENU
                .iter()
                .position(|m| m.label() == t.framing.label())
                .unwrap_or(0),
            cx,
            |s, i, _, cx| {
                let tab = &mut s.tabs[s.active];
                let mode = Framing::MENU[i];
                if mode.label() != tab.trice.framing.label() {
                    tab.trice.set_framing(mode);
                    tab.poll_trice(cx);
                }
            },
        );
        let logs = t.count.saturating_sub(t.builds + t.raw);
        let conflict = t.failed && t.manual.is_some() && t.received.is_some() && !t.changed;
        let (decode, color) = if !t.enabled {
            ("未启用", p.sub)
        } else if t.changed {
            ("流中途换版", p.bad)
        } else if conflict {
            ("构建标识不匹配", p.tx)
        } else if t.failed {
            ("解码停止", p.tx)
        } else if t.lost {
            ("NONE 失步 · 已保留 RX", p.tx)
        } else if t.replay && t.processed < t.replay_bytes {
            ("正在重新解析…", p.accent)
        } else if pending_mode {
            ("封帧未确定", p.tx)
        } else if logs == 0 && t.raw != 0 {
            ("仅 RAW · 请检查封帧和字典", p.tx)
        } else if t.manual.is_some() {
            ("手动指定 · 版本未经验证", p.tx)
        } else if t.decoded.is_some() && logs == 0 {
            ("字典已匹配 · 等待完整记录", p.sub)
        } else if t.decoded.is_some() {
            ("已匹配字典", p.good)
        } else if t.enabled {
            ("等待构建标识", p.sub)
        } else {
            ("未启用", p.sub)
        };
        let auto = |primary: bool| {
            crate::desktop::ui::widgets::action("trice-auto")
                .small()
                .label(if t.manual.is_some() {
                    "恢复自动匹配"
                } else {
                    "重试匹配"
                })
                .when_else(primary, |b| b.primary(), |b| b.ghost())
                .disabled(t.changed || busy)
                .tooltip("退出手动指定，按接收标识重新解析缓存，不发送数据")
                .on_click(cx.listener(|s, _, _, cx| {
                    if let Err(e) = s.tabs[s.active].trice.select(None) {
                        s.offline.notice = e.to_string()
                    }
                    cx.notify()
                }))
        };
        let import = || {
            btn(
                "dictionary",
                if conflict {
                    "指定其他字典…"
                } else {
                    "导入字典…"
                },
            )
            .outline()
            .disabled(busy)
            .tooltip("独立字典直接应用到当前会话 · 同目录清单或 XLOG 参与自动匹配")
            .on_click(cx.listener(|s, _, _, cx| s.import_profile(cx)))
        };
        let info = |key: &'static str| {
            row()
                .min_h(unit(28.))
                .gap_2()
                .child(div().w(unit(72.)).flex_shrink_0().text_color(p.sub).child(key))
        };
        let field = |key: &'static str, control: AnyElement| {
            info(key).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(control),
            )
        };
        let section = |label| section_title(label, p);
        let metric = |name: &'static str, n: usize, color: Hsla| div().flex_1().min_w_0()
            .child(div().text_size(px(12.)).text_color(p.sub).child(name))
            .child(mono(count(n)).text_size(unit(16.)).line_height(unit(24.)).font_weight(FontWeight::SEMIBOLD).text_color(if n == 0 { p.sub } else { color }));
        let mut state =
            div()
                .flex()
                .flex_col()
                .gap(unit(6.))
                .child(section("实时解码"))
                .when(t.recording() || t.recorded() > 0, |d| {
                    let seconds = t.elapsed();
                    d.child(
                        info(if t.recording() {
                            "● 录制中"
                        } else {
                            "已停止录制"
                        })
                        .text_color(if t.recording() { p.bad } else { p.sub })
                        .child(mono(format!(
                            "{:02}:{:02}:{:02}  {} B",
                            seconds / 3600,
                            seconds / 60 % 60,
                            seconds % 60,
                            count(t.recorded())
                        )))
                        .child(spacer())
                        .child(if discard {
                            "未保存"
                        } else if t.recorded() > 0 {
                            "已保存"
                        } else {
                            "等待 RX"
                        }),
                    )
                })
                .child(
                    info("封帧方式").child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .when(
                                t.framing == Framing::Auto && t.actual != Framing::Auto,
                                |r| r.child(mono(t.actual.code().to_owned()).text_color(p.good)),
                            )
                            .child(framing),
                    ),
                )
                .when(t.framing!=Framing::Auto, |d| {
                    d.child(
                        field("16 位 ID", parameter(
                            self.log(),
                            btn(
                                "trice-d16",
                                if t.framing.doubled() {
                                    "重复 (-d16)"
                                } else {
                                    "标准"
                                },
                            )
                            .outline()
                            .disabled(t.changed || busy)
                            .tooltip("仅影响带 16 位时间戳的记录，需与固件输出一致"),
                            vec!["标准".into(), "重复 (-d16)".into()],
                            usize::from(t.framing.doubled()),
                            cx,
                            |s, i, _, cx| {
                                let tab = &mut s.tabs[s.active];
                                let next = tab.trice.framing.with_d16(i == 1);
                                if next != tab.trice.framing {
                                    tab.trice.set_framing(next);
                                    tab.poll_trice(cx);
                                }
                            },
                        ).into_any_element()),
                    )
                })
                .child(field("日志分行", parameter(
                    self.log(),
                    btn("trice-join", if t.join_lines { "换行拼接" } else { "按记录" })
                        .outline().tooltip("按记录保留独立等级和时间；拼接仅影响显示，导出保留原始记录"),
                    vec!["按记录".into(), "换行拼接".into()],
                    usize::from(t.join_lines), cx,
                    |s, i, _, cx| {
                        s.tabs[s.active].trice.set_join_lines(i == 1);
                        s.regions.batch(cx);
                        cx.notify();
                    },
                ).into_any_element()))
                .child(field("高级解码", btn("trice-options",if t.advanced{"收起"}else if t.options==Default::default(){"默认 · 展开"}else{"自定义 · 展开"})
                    .outline()
                    .tooltip("仅影响本会话的解码和 XLOG，不改变串口参数")
                    .on_click(cx.listener(|s,_,_,cx|{let live=&mut s.tabs[s.active].trice;live.advanced = !live.advanced;cx.notify()})).into_any_element()))
                .when(t.advanced,|d|{
                    use trice_protocol::{Width::*, Extension::*};
                    d
                    .child(field("默认位宽", parameter(self.log(),
                        btn("trice-width",["8 位", "16 位", "32 位", "64 位"][t.options.width as usize]).outline().disabled(t.changed || busy).tooltip("只影响未指定位宽的类型"),
                        ["8 位", "16 位", "32 位", "64 位"].into_iter().map(str::to_owned).collect(),t.options.width as usize,cx,
                        |s,i,_,_|{let live=&mut s.tabs[s.active].trice;let mut o=live.options;o.width=[Bits8,Bits16,Bits32,Bits64][i];live.configure(o)}
                    ).into_any_element()))
                    .child(field("目标字节序", parameter(self.log(),
                        btn("trice-big",["小端", "大端"][usize::from(t.options.big)]).outline().disabled(t.changed || busy).tooltip("记录头和标量参数使用目标字节序，动态数组遵循官方小端格式"),
                        ["小端", "大端"].into_iter().map(str::to_owned).collect(),usize::from(t.options.big),cx,
                        |s,i,_,_|{let live=&mut s.tabs[s.active].trice;let mut o=live.options;o.big=[false,true][i];live.configure(o)}
                    ).into_any_element()))
                    .child(field("TypeX0", parameter(self.log(),
                        btn("trice-extension",["报告错误", "HEX", "文本", "校验后忽略", "整包忽略"][t.options.extension as usize]).outline().disabled(t.changed || busy).tooltip("仅用于扩展记录。NONE 无包边界，「整包忽略」按声明长度跳过该条记录。"),
                        ["报告错误", "HEX", "文本", "校验后忽略", "整包忽略"].into_iter().map(str::to_owned).collect(),t.options.extension as usize,cx,
                        |s,i,_,_|{let live=&mut s.tabs[s.active].trice;let mut o=live.options;o.extension=[Error,Hex,Text,Ignore,AllIgnore][i];live.configure(o)}
                    ).into_any_element()))
                    .child(field("单记录包", parameter(self.log(),
                        btn("trice-single",["允许多条", "严格单条"][usize::from(t.options.single)]).outline().disabled(t.changed || busy).tooltip("仅对 COBS 和 TCOBS 生效"),
                        ["允许多条", "严格单条"].into_iter().map(str::to_owned).collect(),usize::from(t.options.single),cx,
                        |s,i,_,_|{let live=&mut s.tabs[s.active].trice;let mut o=live.options;o.single=[false,true][i];live.configure(o)}
                    ).into_any_element()))
                    .child(field("进制符号", parameter(self.log(),
                        btn("trice-radix",["无符号 (默认)", "有符号"][usize::from(t.options.signed_radix)]).outline().disabled(t.changed || busy).tooltip("控制 %x / %X / %o / %O / %b 是否按有符号输出（对应官方 -unsigned=false）"),
                        ["无符号 (默认)", "有符号"].into_iter().map(str::to_owned).collect(),usize::from(t.options.signed_radix),cx,
                        |s,i,_,_|{let live=&mut s.tabs[s.active].trice;let mut o=live.options;o.signed_radix=[false,true][i];live.configure(o)}
                    ).into_any_element()))
                })
                .child(field("状态", div().truncate().text_color(color).child(decode).into_any_element()))
                .when(t.replacing(), |d| d.child(div().text_color(p.sub).text_size(px(12.))
                    .child(if t.frozen { "恢复显示后更新结果，TXT / CSV 暂不可用" }
                        else if t.failed || t.lost || t.needs_choice || t.processed >= t.replay_bytes {
                            "等待有效结果 · 可导出原始 BIN 或 XLOG"
                        } else { "更新期间暂停 TXT / CSV 导出" })))
                .when(pending_mode && t.processed >= t.replay_bytes, |d| {
                    d.child(div().text_color(p.tx).child(if t.needs_choice {
                        "无法可靠识别，请手动选择封帧方式并核对字典。"
                    } else {
                        "等待更多有效记录，或手动选择封帧方式。"
                    }))
                })
                .when(t.frozen && t.replay, |d| {
                    d.child(
                        div()
                            .text_color(p.sub)
                            .child("已暂停显示，恢复后更新列表。"),
                    )
                })
                .when(t.lost, |d| {
                    d.child(
                        div()
                            .text_color(p.tx)
                            .child("请检查封帧及重复 ID 设置，或保存后重新采集。"),
                    )
                })
                .child(row().gap_2().child(section("字典").flex_1())
                    .child(btn("trice-tools", "工具箱…").icon(icon(I::FolderOpen))
                        .on_click(cx.listener(|s, _, _, cx| s.open_toolbox(cx)))))
                .child({
                    let projects = &self.project_watcher.registry.projects;
                    let mut names = vec!["自动匹配 (Build ID)".to_owned()];
                    names.extend(projects.iter().map(|e| e.name.clone()));
                    let manage_idx = names.len();
                    names.push("管理工程字典…".to_owned());
                    let selected_idx = t
                        .project
                        .as_ref()
                        .and_then(|lp| {
                            projects
                                .iter()
                                .position(|e| e.name.eq_ignore_ascii_case(&lp.name))
                                .map(|i| i + 1)
                        })
                        .unwrap_or(0);
                    let current_label = t
                        .project
                        .as_ref()
                        .map(|lp| lp.name.clone())
                        .unwrap_or_else(|| {
                            if projects.is_empty() {
                                "未登记工程".into()
                            } else {
                                "自动匹配".into()
                            }
                        });
                    field(
                        "当前工程",
                        parameter(
                            self.log(),
                            btn("trice-project", current_label)
                                .outline()
                                .disabled(t.changed || busy)
                                .tooltip("选择已登记的 Trice 工程，或按固件 Build ID 自动匹配"),
                            names.clone(),
                            selected_idx,
                            cx,
                            move |s, i, w, cx| {
                                if i == manage_idx {
                                    s.open_project_manager(w, cx);
                                    return;
                                }
                                let chosen = if i == 0 {
                                    None
                                } else {
                                    s.project_watcher
                                        .registry
                                        .projects
                                        .get(i - 1)
                                        .map(|e| e.name.clone())
                                };
                                s.select_trice_project(chosen, cx);
                            },
                        )
                        .into_any_element(),
                    )
                })
                .when_some(t.project.as_ref(), |d, lp| {
                    let watch_on = self
                        .project_watcher
                        .registry
                        .get(&lp.name)
                        .is_some_and(|e| e.watch);
                    d.child(field(
                        "自动更新",
                        gpui_kit::component::switch::Switch::new("trice-project-watch")
                            .checked(watch_on)
                            .color(p.accent)
                            .disabled(t.changed || busy)
                            .accessibility_label("自动更新工程字典")
                            .on_change(cx.listener(|s, v: &bool, _, cx| {
                                s.toggle_active_project_watch(*v, cx);
                            }))
                            .into_any_element(),
                    ))
                })
                .when_some(t.received.as_ref(), |d, id| {
                    d.child(info("接收标识").child(mono(id[..12].to_owned())))
                })
                .when_some(t.active_profile(), |d, v| {
                    let count_text = format!("{} 条", count(v.templates.len()));
                    let (dot_color, status_text, subtitle) = if conflict {
                        (p.tx, "构建标识不匹配", "请导入或切换与接收标识一致的字典")
                    } else if let Some(lp) = &t.project {
                        if lp.verified_manifest {
                            (p.good, "已加载", "清单已校验 · 工程自动管理")
                        } else if lp.build_verified {
                            (p.good, "已加载", "编译自动注册 · 摘要已核验")
                        } else {
                            (p.good, "已加载", "手动指定 · 版本未验证")
                        }
                    } else if t.manual.is_some() {
                        (p.good, "已加载", "手动指定 · 版本未验证")
                    } else {
                        (p.good, "已加载", "自动匹配 · Build ID 已验证")
                    };
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                row()
                                    .gap_2()
                                    .child(led(dot_color))
                                    .child(div().text_color(p.ink).child(status_text))
                                    .child(spacer())
                                    .child(mono(count_text).text_color(p.sub)),
                            )
                            .child(
                                div()
                                    .pl(px(14.))
                                    .text_size(unit(12.))
                                    .text_color(if conflict { p.tx } else { p.sub })
                                    .child(subtitle),
                            ),
                    )
                })
                .when_some(t.project_conflict.as_ref(), |d, pending| {
                    d.child(
                        div()
                            .p_2()
                            .rounded_md()
                            .border_1()
                            .border_color(p.tx.opacity(0.45))
                            .bg(p.search_match)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.tx)
                                    .child(format!(
                                        "⚠ 字典存在 {} 个 ID 冲突",
                                        pending.diff.conflicts.len()
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(unit(12.))
                                    .text_color(p.sub)
                                    .child("已保留当前字典"),
                            )
                            .child(
                                row()
                                    .gap_2()
                                    .pt_1()
                                    .child(btn("trice-diff-open", "查看差异").outline().on_click(
                                        cx.listener(|s, _, w, cx| s.open_project_diff(w, cx)),
                                    ))
                                    .child(spacer())
                                    .child(
                                        btn("trice-conflict-switch", "切换版本")
                                            .primary()
                                            .disabled(t.changed || busy)
                                            .on_click(cx.listener(|s, _, _, cx| {
                                                s.accept_trice_conflict(cx);
                                            })),
                                    ),
                            ),
                    )
                })
                .when(!t.stopped.is_empty(), |d| {
                    d.child(div().text_color(p.tx).child(t.stopped.clone()))
                });
        if t.failed {
            let reason = if t.changed {
                "流内构建标识变化，请保存后分段采集。".into()
            } else if t.frozen && t.available && t.manual.is_none() && t.enabled {
                "已登记匹配字典，恢复显示后重新解析。".into()
            } else if t.received.is_some() && t.available {
                "已找到匹配字典。切换后将重新解析缓存。".into()
            } else if conflict {
                "请导入与接收标识对应的清单。".into()
            } else {
                t.status.clone()
            };
            state = state.child(
                div()
                    .p_2()
                    .rounded_md()
                    .bg(p.search_match)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.tx)
                            .child(if t.enabled {
                                "解码已停止，原始 RX 仍在采集。"
                            } else {
                                "采集已停止，已保留原始 RX。"
                            }),
                    )
                    .child(div().text_size(px(12.)).child(reason))
                    .when(!t.changed, |d| {
                        d.child(
                            row()
                                .gap_2()
                                .when(t.received.is_some() || t.manual.is_some(), |r| {
                                    r.child(auto(true))
                                })
                                .child(
                                    btn("trice-dict-manager-fail", "字典管理")
                                        .outline()
                                        .disabled(busy)
                                        .on_click(cx.listener(|s, _, w, cx| {
                                            s.open_project_manager(w, cx)
                                        })),
                                )
                                .child(import()),
                        )
                    }),
            );
        } else {
            if t.replay && !t.replacing()
                && t.processed >= t.replay_bytes
                && t.decoded.is_some()
                && !pending_mode
                && !t.lost
                && logs > 0
            {
                state = state.child(
                    div()
                        .text_color(p.good)
                        .child(format!("✓ 已重新解析 {} B 缓存", t.replay_bytes)),
                )
            }
            let no_dict = t.received.is_none() && t.manual.is_none() && t.decoded.is_none();
            state = state.child(
                row()
                    .min_h(unit(28.))
                    .gap_2()
                    .child(
                        btn("trice-dict-manager", "字典管理")
                            .outline()
                            .disabled(busy)
                            .on_click(cx.listener(|s, _, w, cx| s.open_project_manager(w, cx))),
                    )
                    .when(t.manual.is_some() && t.project.is_none(), |r| {
                        r.child(auto(false))
                    })
                    .child(spacer())
                    .child(import()),
            );
            if no_dict {
                state = state.child(
                    div()
                        .text_size(unit(12.))
                        .text_color(p.sub)
                        .child("未加载 · 可添加工程自动监听，或直接导入字典"),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .relative()
                    .max_h(relative(if t.trigger.expanded || t.advanced {
                        if t.selection.is_none() { 0.86 } else { 0.74 }
                    } else {
                        0.65
                    }))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(
                        div()
                            .id("trice-state")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.project_watcher.panel_scroll)
                            .px(unit(12.))
                            .pr(px(12. + scrollbar::SIZE))
                            .py(unit(10.))
                            .flex()
                            .flex_col()
                            .gap(unit(8.))
                            .child(
                        row()
                            .gap_2()
                            .child(led(indicator(tab, p, cx)))
                            .child(mono(tab.target()))
                            .child(spacer())
                            .child(
                                btn("trice-toggle", label)
                                    .when_else(t.enabled, |b| b.outline(), |b| b.primary())
                                    .disabled(busy || t.recording())
                                    .tooltip(if t.recording() {
                                        "请先停止录制"
                                    } else {
                                        "在文本日志中显示解码结果，不更改收发编码"
                                    })
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        let l = &mut s.tabs[s.active].trice;
                                        if l.recording() {
                                            return;
                                        }
                                        l.toggle_decoder();
                                        let enabled_now = l.enabled;
                                        if !enabled_now {
                                            s.log().read(cx).focus.clone().focus(w, cx);
                                        } else {
                                            s.search = false;
                                            s.table_focus.focus(w, cx);
                                            s.auto_load_trice_project(s.active, cx);
                                        }
                                        cx.notify()
                                    })),
                            ),
                    )
                    .child(state.flex_shrink_0())
                    .child(self.trice_trigger_section(p, cx))
                    .child(
                        row()
                            .gap_1()
                            .flex_shrink_0()
                            .child(section("采集统计").flex_1())
                            .when(matches!(tab.serial.kind, Kind::Demo | Kind::Pair) && t.enabled, |d| {
                                d.child(
                                    btn("trice-demo", "演示")
                                        .disabled(t.manual.is_some())
                                        .tooltip("按当前封帧发送示例，自动识别时使用 COBS")
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.demonstrate(cx);
                                            cx.notify()
                                        })),
                                )
                            })
                            .child(
                                btn("trice-reset", "清空采集")
                                    .disabled(
                                        busy || t.recording()
                                            || (t.bytes == 0 && t.recorded() == 0),
                                    )
                                    .tooltip("清空 Trice 缓存与录制")
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        let live = &mut s.tabs[s.active].trice;
                                        if live.protected_bytes() > 0 {
                                            live.confirm = true;
                                        } else if !live.recording() {
                                            live.reset();
                                        }
                                        cx.notify()
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(p.edge.opacity(0.65))
                            .bg(p.bg.opacity(0.45))
                            .px(unit(10.))
                            .py(unit(8.))
                            .flex()
                            .flex_col()
                            .gap(unit(6.))
                            .child(
                                row()
                                    .gap_2()
                                    .child(mono(format!("RX {} B", count(t.bytes))).text_color(p.rx))
                                    .when(t.jumps > 0, |d| {
                                        d.child(
                                            mono(format!("Cycle 跳变 {}", count(t.jumps)))
                                                .text_color(p.tx),
                                        )
                                    })
                                    .child(spacer())
                                    .child(
                                        div()
                                            .text_size(unit(12.))
                                            .text_color(p.sub)
                                            .child(format!("{} 构建", count(t.builds))),
                                    ),
                            )
                            .child(
                                row()
                                    .gap_2()
                                    .child(metric("已解码", logs, p.ink))
                                    .child(metric("未知 ID", t.unknown, p.tx))
                                    .child(metric("解码异常", t.raw.saturating_sub(t.unknown), p.bad)),
                            ),
                    )
                    .when(t.confirm, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .child(if discard {
                                    format!(
                                        "Trice 尚有 {} B 未保存",
                                        super::count(t.protected_bytes())
                                    )
                                } else {
                                    "清空 Trice 缓存与录制？".into()
                                })
                                .child(
                                    row()
                                        .gap_1()
                                        .child(spacer())
                                        .child(btn("trice-no", "取消").on_click(cx.listener(
                                            |s, _, _, cx| {
                                                s.tabs[s.active].trice.confirm = false;
                                                cx.notify()
                                            },
                                        )))
                                        .when(discard, |r| {
                                            r.child(
                                                btn("trice-save-first", "保存 XLOG…")
                                                    .disabled(busy)
                                                    .tooltip("保存紧凑版快照，继续保留采集")
                                                    .on_click(cx.listener(|s, _, _, cx| {
                                                        s.save_live(true, cx)
                                                    })),
                                            )
                                        })
                                        .child(
                                            btn(
                                                "trice-yes",
                                                if discard { "丢弃并清空" } else { "清空" },
                                            )
                                            .disabled(busy)
                                            .text_color(p.bad)
                                            .on_click(
                                                cx.listener(move |s, _, _, cx| {
                                                    if s.offline.busy {
                                                        return;
                                                    }
                                                    let t = &mut s.tabs[s.active].trice;
                                                    if t.confirm
                                                        && !t.recording()
                                                        && (t.protected_bytes() > 0) == discard
                                                    {
                                                        t.reset();
                                                    }
                                                    cx.notify()
                                                }),
                                            ),
                                        ),
                                ),
                        )
                    }),
                    )
                    .child(scrollbar::scrollbar(
                        "trice-state-bar",
                        &self.project_watcher.panel_scroll,
                        p.dark,
                    )),
            )
            .child(self.trice_detail(p, cx))
            .child(
                band(p, 44.)
                    .border_t_1()
                    .child(
                        btn("trice-view", "查看快照")
                            .tooltip(if t.unsaved() > 0 {
                                "仅预览的缓存不会触发退出保存提示"
                            } else {
                                "查看全部 RX 快照"
                            })
                            .disabled(!ready)
                            .on_click(cx.listener(|s, _, w, cx| {
                                let name = format!("{} · RX 快照", s.tab().target());
                                s.read_trace(
                                    name,
                                    s.snapshot_path(),
                                    Some(s.tab().trice.snapshot()),
                                    w,
                                    cx,
                                )
                            })),
                    )
                    .child(spacer())
                    .child(choices(
                        self.log(),
                        btn(
                            "trice-save",
                            if t.recorded() > 0 {
                                "保存录制"
                            } else {
                                "保存 XLOG"
                            },
                        )
                        .disabled(busy || (t.recorded() == 0 && t.bytes == 0)),
                        vec!["分享版 · 含事件和字典".into(), "紧凑版 · RX 和字典".into()],
                        usize::MAX,
                        cx,
                        |s, i, _, cx| s.save_live(i == 1, cx),
                    )),
            )
    }

    fn trice_trigger_section(&self, p: Palette, cx: &Context<Self>) -> Div {
        use crate::desktop::xlog::trigger::{POST_PRESETS, PRE_PRESETS};
        use gpui_kit::component::switch::Switch;

        let tab = self.tab();
        let tr = &tab.trice.trigger;
        let armed = tr.armed();
        let pending_secs = tr.remaining_post_secs(Instant::now());
        let busy = self.offline.busy;
        let locked = armed || tr.saving;

        let summary_btn = if tr.expanded {
            "收起".to_owned()
        } else if let Some(rem) = pending_secs {
            format!("收尾 {rem}s · 展开")
        } else if tr.saving {
            "保存中…".to_owned()
        } else if armed {
            format!(
                "守卫中 · {}s+{}s",
                tr.config.pre_secs, tr.config.post_secs
            )
        } else {
            "未开启 · 配置".to_owned()
        };

        let mut box_div = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(unit(6.))
            .child(
                row()
                    .min_h(unit(28.))
                    .gap_2()
                    .child(section_title("异常抓拍", p).flex_1())
                    .when(armed || pending_secs.is_some(), |r| {
                        r.child(led(if pending_secs.is_some() {
                            p.tx
                        } else {
                            p.good
                        }))
                    })
                    .child(
                        btn("trice-trigger-toggle", summary_btn)
                            .outline()
                            .tooltip("命中异常日志时自动回溯前 N 秒并补采后 M 秒，保存为 .xlog")
                            .on_click(cx.listener(|s, _, _, cx| {
                                let tr = &mut s.tabs[s.active].trice.trigger;
                                tr.expanded = !tr.expanded;
                                cx.notify();
                            })),
                    ),
            );

        if tr.expanded {
            let pre_idx = PRE_PRESETS
                .iter()
                .position(|&s| s == tr.config.pre_secs)
                .unwrap_or(1);
            let post_idx = POST_PRESETS
                .iter()
                .position(|&s| s == tr.config.post_secs)
                .unwrap_or(2);

            box_div = box_div.child(
                div()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(if armed { p.accent.opacity(0.6) } else { p.edge.opacity(0.65) })
                    .bg(p.bg.opacity(0.45))
                    .px(unit(10.))
                    .py(unit(8.))
                    .flex()
                    .flex_col()
                    .gap(unit(6.))
                    .child(
                        row()
                            .gap_2()
                            .child(div().text_size(unit(12.)).text_color(p.sub).child("ERROR / FATAL"))
                            .child(
                                Switch::new("trice-trig-err")
                                    .checked(tr.config.level_error)
                                    .disabled(locked)
                                    .color(p.accent)
                                    .accessibility_label("触发条件：ERROR/CRITICAL/FATAL 等级")
                                    .on_change(cx.listener(|s, v: &bool, _, cx| {
                                        s.tabs[s.active].trice.trigger.config.level_error = *v;
                                        let cfg = s.tabs[s.active].trice.trigger.config.clone();
                                        s.save_trice_trigger_config(cfg);
                                        cx.notify();
                                    })),
                            )
                            .child(spacer())
                            .child(div().text_size(unit(12.)).text_color(p.sub).child("RAW 异常"))
                            .child(
                                Switch::new("trice-trig-raw")
                                    .checked(tr.config.level_raw)
                                    .disabled(locked)
                                    .color(p.accent)
                                    .accessibility_label("触发条件：RAW 解码异常")
                                    .on_change(cx.listener(|s, v: &bool, _, cx| {
                                        s.tabs[s.active].trice.trigger.config.level_raw = *v;
                                        let cfg = s.tabs[s.active].trice.trigger.config.clone();
                                        s.save_trice_trigger_config(cfg);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(div().w(unit(56.)).flex_shrink_0().text_size(unit(12.)).text_color(p.sub).child("关键词"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(widgets::input(&tab.trice_trig_kw).small().disabled(locked)),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(div().w(unit(56.)).flex_shrink_0().text_size(unit(12.)).text_color(p.sub).child("Trice ID"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(widgets::input(&tab.trice_trig_ids).small().disabled(locked)),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(div().text_size(unit(12.)).text_color(p.sub).child("预录"))
                            .child(parameter(
                                self.log(),
                                btn("trice-trig-pre", format!("前 {}s", tr.config.pre_secs))
                                    .outline()
                                    .disabled(locked),
                                PRE_PRESETS.iter().map(|s| format!("前 {s} 秒")).collect(),
                                pre_idx,
                                cx,
                                |s, i, _, cx| {
                                    s.tabs[s.active].trice.trigger.config.pre_secs = PRE_PRESETS[i];
                                    let cfg = s.tabs[s.active].trice.trigger.config.clone();
                                    s.save_trice_trigger_config(cfg);
                                    cx.notify();
                                },
                            ))
                            .child(spacer())
                            .child(div().text_size(unit(12.)).text_color(p.sub).child("后录"))
                            .child(parameter(
                                self.log(),
                                btn("trice-trig-post", format!("后 {}s", tr.config.post_secs))
                                    .outline()
                                    .disabled(locked),
                                POST_PRESETS.iter().map(|s| format!("后 {s} 秒")).collect(),
                                post_idx,
                                cx,
                                |s, i, _, cx| {
                                    s.tabs[s.active].trice.trigger.config.post_secs = POST_PRESETS[i];
                                    let cfg = s.tabs[s.active].trice.trigger.config.clone();
                                    s.save_trice_trigger_config(cfg);
                                    cx.notify();
                                },
                            )),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(div().text_size(unit(12.)).text_color(p.sub).child("命中暂停"))
                            .child(
                                Switch::new("trice-trig-pause")
                                    .checked(tr.config.pause_on_hit)
                                    .disabled(locked)
                                    .color(p.accent)
                                    .accessibility_label("触发命中时暂停显示")
                                    .on_change(cx.listener(|s, v: &bool, _, cx| {
                                        s.tabs[s.active].trice.trigger.config.pause_on_hit = *v;
                                        let cfg = s.tabs[s.active].trice.trigger.config.clone();
                                        s.save_trice_trigger_config(cfg);
                                        cx.notify();
                                    })),
                            )
                            .child(spacer())
                            .child(div().text_size(unit(12.)).text_color(p.sub).child("持续守卫"))
                            .child(
                                Switch::new("trice-trig-cont")
                                    .checked(tr.config.continuous)
                                    .disabled(locked)
                                    .color(p.accent)
                                    .accessibility_label("持续守卫（15 秒冷却）")
                                    .on_change(cx.listener(|s, v: &bool, _, cx| {
                                        s.tabs[s.active].trice.trigger.config.continuous = *v;
                                        let cfg = s.tabs[s.active].trice.trigger.config.clone();
                                        s.save_trice_trigger_config(cfg);
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .pt_1()
                            .child(
                                btn(
                                    "trice-trig-arm",
                                    if armed { "停止守卫" } else { "开启异常抓拍" },
                                )
                                .when_else(armed, |b| b.outline(), |b| b.primary())
                                .disabled(tr.saving)
                                .on_click(cx.listener(|s, _, _, cx| {
                                    let tab = &mut s.tabs[s.active];
                                    if tab.trice.trigger.armed() {
                                        tab.trice.trigger.disarm();
                                    } else {
                                        let kw = tab.trice_trig_kw.read(cx).value().to_string();
                                        let ids = tab.trice_trig_ids.read(cx).value().to_string();
                                        let cur_lines = tab.trice.lines.len();
                                        tab.trice.trigger.config.keyword = kw;
                                        tab.trice.trigger.config.ids = ids;
                                        let cfg = tab.trice.trigger.config.clone();
                                        if let Err(e) = tab.trice.trigger.arm(cur_lines) {
                                            tab.trice.trigger.error = e.to_string();
                                        } else {
                                            s.save_trice_trigger_config(cfg);
                                        }
                                    }
                                    cx.notify();
                                })),
                            )
                            .when(tr.hits > 0, |r| {
                                r.child(spacer()).child(
                                    div()
                                        .text_size(unit(12.))
                                        .text_color(p.sub)
                                        .child(format!("已命中 {} 次", tr.hits)),
                                )
                            }),
                    )
                    .when(!tr.error.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(unit(12.))
                                .text_color(p.bad)
                                .child(tr.error.clone()),
                        )
                    }),
            );
        }

        let now = Instant::now();
        let status_line = tr.live_status(now);
        let cooldown_active = tr.remaining_cooldown_secs(now).is_some();
        let last_hit = tr.last_hit_line;
        if armed && !tab.trice.enabled {
            box_div = box_div.child(
                div()
                    .text_size(unit(12.))
                    .text_color(p.tx)
                    .child("⚠ 实时解码未开启，请先启用上方「实时解码」使异常守卫生效"),
            );
        }
        let can_flush_now = pending_secs.is_some() && !tr.saving;
        if !status_line.is_empty() || tr.last_path.is_some() || last_hit.is_some() || can_flush_now {
            let last_path = tr.last_path.clone();
            box_div = box_div.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .when(!status_line.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(unit(12.))
                                .text_color(if pending_secs.is_some() || cooldown_active {
                                    p.tx
                                } else if tr.last_path.is_some() || armed {
                                    p.good
                                } else {
                                    p.sub
                                })
                                .child(status_line),
                        )
                    })
                    .when(last_path.is_some() || last_hit.is_some() || can_flush_now, |d| {
                        d.child(
                            row()
                                .gap_2()
                                .flex_wrap()
                                .when(can_flush_now, |r| {
                                    r.child(
                                        btn("trice-trig-flush", "立即保存")
                                            .outline()
                                            .tooltip("提前结束尾随补采并立刻写出异常抓拍 .xlog")
                                            .on_click(cx.listener(|s, _, _, cx| {
                                                let now = Instant::now();
                                                s.tabs[s.active].trice.trigger.flush_pending_now(now);
                                                s.poll_trice_triggers(now, cx);
                                                cx.notify();
                                            })),
                                    )
                                })
                                .when_some(last_hit, |r, hit_idx| {
                                    r.child(
                                        btn("trice-trig-locate", "定位命中行")
                                            .outline()
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                s.tabs[s.active].trice.focus_line(hit_idx);
                                                cx.notify();
                                            })),
                                    )
                                })
                                .when_some(last_path, |r, path| {
                                    let view_path = path.clone();
                                    let dir_path = path
                                        .parent()
                                        .map(std::path::Path::to_path_buf)
                                        .unwrap_or(path);
                                    r.child(
                                        btn("trice-trig-open", "查看抓拍")
                                            .outline()
                                            .disabled(busy)
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                let title = view_path
                                                    .file_name()
                                                    .map(|n| n.to_string_lossy().into_owned())
                                                    .unwrap_or_else(|| "异常抓拍".into());
                                                s.read_trace(title, view_path.clone(), None, w, cx);
                                            })),
                                    )
                                    .child(
                                        btn("trice-trig-dir", "打开目录")
                                            .ghost()
                                            .icon(icon(I::FolderOpen))
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.reveal_path(&dir_path);
                                            })),
                                    )
                                }),
                        )
                    }),
            );
        }

        box_div
    }
}

impl Console {
    pub(super) fn trice_badge(&self, p: Palette, cx: &Context<Self>) -> Button {
        let t = &self.tab().trice;
        let (symbol, color, state) = if t.changed || t.lost || !t.stopped.is_empty() {
            (I::CircleX, p.bad, "解码中断")
        } else if !t.enabled {
            (I::Circle, p.sub, "未启用")
        } else if t.failed || t.needs_choice || t.unknown > 0 {
            (I::TriangleAlert, p.tx, "请检查字典与封帧")
        } else if t.replacing() || t.decoded.is_none() || t.count == t.builds {
            (I::Clock, p.sub, "等待解码")
        } else if t.raw > 0 {
            (I::CircleX, p.bad, "存在解码异常")
        } else {
            (I::CircleCheck, p.good, "正常解码")
        };
        let label = "Trice";
        let tip = format!("{label} · {state} · 打开解码、字典与录制设置");
        btn("trice-status", label)
            .icon(icon(symbol).text_color(color))
            .accessibility_label(tip.clone())
            .tooltip(tip)
        .on_click(cx.listener(|s, _, _, cx| s.pane(Pane::Trice, cx)))
    }
    fn set_trice_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        let trice = &mut self.tabs[self.active].trice;
        if trice.frozen != paused {
            trice.toggle_freeze();
        }
        // A silent link may never deliver another batch to refresh the cached list.
        self.regions.batch(cx);
        cx.notify();
    }
    pub(super) fn trice_toolbar(&self, p: Palette, width: f32, cx: &Context<Self>) -> Div {
        let t = &self.tab().trice;
        let tier = self.fit_level(4, width, [740., 960., 1100.], cx);
        self.fit_band(4, tier, Self::log_band(p), cx)
            .when(tier <= 1, |d| d.gap_0().px_1())
            .bg(p.bg)
            .when(self.collapsed && !self.zen, |d| {
                d.child(
                    btn("port-config", "串口设置").icon(icon(I::ChevronRight))
                        .on_click(cx.listener(|s, _, w, cx| s.toggle_rail(w, cx))),
                ).child(sep(p))
            })
            .child(Self::log_controls(tier).child(
                motion::track(
                    row().rounded_md().bg(p.bg).p(px(2.)),
                    "view-format-mark",
                    0,
                    motion::Mark::Segment,
                    p,
                )
                .child(segment(btn("text", "文本"), true, p))
                .child(
                    segment(btn("hex", "HEX"), false, p)
                        .on_click(cx.listener(|s, _, w, cx| s.set_mode(Mode::Hex, w, cx))),
                )
                .child(
                    segment(btn("terminal", "终端"), false, p)
                        .tooltip("交互式 VT100/xterm 终端（SecureCRT 风格）")
                        .on_click(cx.listener(|s, _, w, cx| s.set_terminal_mode(true, w, cx))),
                ),
            )
                .child(self.codec_picker(cx)))
            .child(sep(p))
            .child(self.trice_badge(p, cx))
            .when(width > 950., |d| {
                d.child(div().text_color(p.sub).child(if t.failed {
                    "解码异常"
                } else if t.needs_choice {
                    "封帧未确定"
                } else if t.frozen {
                    "显示已暂停"
                } else {
                    ""
                }))
            })
            .child(spacer())
            .when(!t.follow && !t.frozen, |d| {
                d.child(
                    btn("follow-trice", "跟随").on_click(cx.listener(|s, _, _, cx| {
                        let t = &mut s.tabs[s.active].trice;
                        t.follow = true;
                        t.tail();
                        cx.notify()
                    })),
                )
            })
            .child(
                tool("pause-trice", if t.frozen { I::Play } else { I::Pause },
                    if t.frozen { "恢复显示" } else { "暂停显示，后台继续接收" })
                .when(tier > 0, |b| b.label(if t.frozen { "恢复显示" } else { "暂停显示" }))
                .on_click(cx.listener(|s, _, _, cx| {
                    s.set_trice_paused(!s.tab().trice.frozen, cx);
                })),
            )
            .when(tier > 0, |d| d.child(sep(p)))
            .child(self.record_control(p,tier,cx))
            .child(self.open_trace_button(cx))
            .child(self.trice_export_menu(cx))
            .when(tier > 0, |d| d.child(sep(p)))
            .child(self.more_menu(tier, cx))
    }
    fn trice_export_menu(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let live = &self.tab().trice;
        let target = self.log();
        let owner = cx.weak_entity();
        tool("trice-export", I::Download, "导出 Trice 日志")
            .disabled(self.offline.busy || live.bytes == 0)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, cx| {
                let Some(app)=owner.upgrade() else{return menu};
                let state=app.read(cx);
                if state.log()!=target || state.offline.busy || !state.decoded_text(cx) {return menu}
                let blocked=!state.tab().trice.can_export_rows();
                for (i, label) in ["TXT · 筛选结果", "CSV · 筛选结果", "BIN · 全部 RX", "XLOG · 全部预览"].into_iter().enumerate() {
                    let target = target.clone();
                    let owner = owner.clone();
                    menu = menu.item(PopupMenuItem::new(label).disabled(i < 2 && blocked)
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if s.log() != target || s.offline.busy || !s.decoded_text(cx) || (i<2 && !s.tab().trice.can_export_rows()) { return; }
                                if i == 3 {
                                    s.save_xlog(s.tab().trice.snapshot(), s.snapshot_path(), false, cx)
                                } else {
                                    s.export_live(i, cx)
                                }
                            });
                        }));
                }
                menu
            })
    }
    fn apply_trice(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        tab.trice.filter_mask(
            tab.trice.level_mask,
            Some(tab.trice_query.read(cx).value().to_string()),
        );
        self.table_focus.focus(w, cx);
        cx.notify()
    }
    pub(super) fn trice_main(&mut self, p: Palette, main: f32, cx: &mut Context<Self>) -> Div {
        let t = &self.tab().trice;
        let grid = Grid::Trice;
        let layout = self.widths(grid);
        let widths = grid.widths(
            layout,
            main - 165.,
            [main > 490., true, main > 570., main > 380., true],
        );
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .track_focus(&self.table_focus)
            .child(
                band(p, 38.)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(widgets::input(&self.tab().trice_query).small()),
                    )
                    .child(
                        btn("apply-trice", "筛选")
                            .on_click(cx.listener(|s, _, w, cx| s.apply_trice(w, cx))),
                    )
                    .child(mark(btn("trice-level",match t.level_mask.count_ones(){
                        0=>xlog::LEVELS[0].to_string(),
                        1=>xlog::LEVELS[t.level_mask.trailing_zeros() as usize].to_string(),
                        n=>format!("等级 · {n}"),
                    }),t.levels_open || t.level_mask!=0,p).on_click(cx.listener(|s,_,_,cx|{
                        let t=&mut s.tabs[s.active].trice;
                        t.levels_open = !t.levels_open;
                        s.regions.batch(cx);
                        cx.notify()
                    })))
                    .child(btn("clear-trice-filter", "重置").on_click(cx.listener(
                        |s, _, w, cx| {
                            s.tab()
                                .trice_query
                                .update(cx, |q, cx| q.set_value("", w, cx));
                            s.tabs[s.active].trice.filter(0, Some(String::new()));
                            s.table_focus.focus(w, cx);
                            cx.notify()
                        },
                    )))
                    .when(!t.source_files.is_empty(), |bar| {
                        let mut files = vec!["全部文件".to_owned()];
                        files.extend(t.source_files.iter().cloned());
                        let selected = if t.file_filter.is_empty() {
                            0
                        } else {
                            files
                                .iter()
                                .skip(1)
                                .position(|f| f.eq_ignore_ascii_case(&t.file_filter))
                                .map_or(0, |i| i + 1)
                        };
                        let label = if selected == 0 {
                            "文件".to_owned()
                        } else {
                            std::path::Path::new(&files[selected])
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| files[selected].clone())
                        };
                        let items = files.clone();
                        bar.child(choices(
                            self.log(),
                            mark(
                                btn("trice-file-filter", label)
                                    .tooltip("按 li.json 源文件模块过滤 Trice 日志"),
                                selected != 0,
                                p,
                            ),
                            files,
                            selected,
                            cx,
                            move |s, i, _, cx| {
                                let chosen = if i == 0 {
                                    String::new()
                                } else {
                                    items.get(i).cloned().unwrap_or_default()
                                };
                                s.tabs[s.active].trice.set_file_filter(chosen);
                                s.regions.batch(cx);
                                cx.notify();
                            },
                        ))
                    })
                    .child(self.observe_button(false,t.selected().find_map(|i|{
                        if t.lines[i].event.is_extension(){return None;}
                        let id=t.lines[i].event.id;
                        t.shown.as_ref()?.templates.get(&id)?.channels().map(|_|id)
                    }),cx))
                    .when(main >= 570., |bar| {
                        bar.child(div().text_color(p.sub).child(if t.dropped_rows > 0 {
                            format!(
                                "{} / {} 行（已裁剪 {}）",
                                count(t.visible.len()),
                                count(t.rows.len()),
                                count(t.dropped_rows)
                            )
                        } else {
                            format!(
                                "{} / {} 条",
                                count(t.visible.len()),
                                count(t.rows.len())
                            )
                        }))
                    }),
            )
            .when(t.levels_open,|d|{
                let mut chips=row().flex_wrap().gap_1().px_2().py_1().flex_shrink_0();
                for (i,name) in xlog::LEVELS.into_iter().enumerate(){
                    let bit=1usize<<i;
                    let on=if i==0 {t.level_mask==0}else{t.level_mask&bit!=0};
                    chips=chips.child(lanes::chip(("level-choice",i),name.into(),on,level_color(name,p),p)
                        .on_click(cx.listener(move|s,_,_,cx|{
                            let live=&mut s.tabs[s.active].trice;
                            live.filter_mask(if i==0 {0}else{live.level_mask^bit},None);
                            s.regions.batch(cx);
                            cx.notify()
                        })));
                }
                d.child(chips)
            })
            .child(
                self.column_menu(
                    self.headings(
                        band(p, 32.).px_3().gap_0().text_color(p.sub),
                        grid,
                        widths,
                        p,
                        cx,
                    )
                    .child("解码内容"),
                    grid,
                    cx,
                ),
            );
        if t.failed || t.needs_choice || t.changed || !t.stopped.is_empty() || t.dropped_rows > 0 {
            body = body.child(
                band(p, 32.)
                    .text_color(p.tx)
                    .child(if !t.stopped.is_empty() {
                        t.stopped.clone()
                    } else if t.needs_choice {
                        "封帧未确定 · 请在 Trice 设置中选择封帧方式".into()
                    } else if t.failed || t.changed {
                        t.status.clone()
                    } else {
                        format!(
                            "显示已达上限，裁剪早期 {} 行 · 原始 RX / Trice 记录（{} 条）及导出完整保留",
                            count(t.dropped_rows),
                            count(t.lines.len())
                        )
                    }),
            )
        }
        if t.frozen {
            let buffered = t.bytes.saturating_sub(t.processed);
            body = body.child(
                band(p, 28.)
                    .bg(p.row_selected)
                    .border_b_1()
                    .border_color(p.edge)
                    .child(icon(I::Pause).text_color(p.blue))
                    .child(div().text_color(p.ink).child(if buffered > 0 {
                        format!("Trice 显示已暂停 · 后台新增 {} B", count(buffered))
                    } else {
                        "Trice 显示已暂停 · 后台继续接收".into()
                    }))
                    .child(spacer())
                    .child(
                        crate::desktop::ui::widgets::action("trice-resume-banner")
                            .small()
                            .primary()
                            .label("恢复显示")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.set_trice_paused(false, cx);
                            })),
                    ),
            );
        }
        if t.visible.is_empty() {
            return body.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(p.sub)
                    .child(if t.frozen {
                        "显示已暂停"
                    } else if !t.lines.is_empty() {
                        "无匹配日志 · 可重置筛选"
                    } else if !t.enabled {
                        "请在 Trice 设置中启用解码"
                    } else if t.failed || t.needs_choice {
                        "原始 RX 已保留 · 可切换到 HEX 查看"
                    } else if t.bytes > 0 {
                        "等待完整记录"
                    } else if matches!(self.tab().serial.kind, Kind::Demo | Kind::Pair) {
                        "等待 RX · 可在 Trice 设置中点击「内置演示」"
                    } else {
                        "等待 RX · 无构建标识时请指定字典"
                    }),
            );
        }
        let owner = cx.weak_entity();
        let row_h = log_height();
        let font_size = px(log_size());
        let family = log_font().family;
        let pool = cell_pool(row_h);
        let list = uniform_list(
            ("trice-lines", self.log().entity_id()),
            t.visible.len(),
            move |range, _, cx| {
                let Some(entity) = owner.upgrade() else {
                    return vec![];
                };
                let t = &entity.read(cx).tab().trice;
                use argus_gpui_kit::{
                    cell_text::cell_text,
                    plain::{PlainStyled as _, plain},
                };
                range
                    .filter_map(|j| {
                        let i = *t.visible.get(j)?;
                        let display = t.rows.get(i)?;
                        let line = t.lines.get(display.records.start)?;
                        let e = &line.event;
                        let selected = t
                            .selection
                            .is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&j));
                        let cells = std::array::from_fn(|k| {
                            (widths[k] > 0.).then(|| match k {
                                0 => plain()
                                    .w(px(widths[0]))
                                    .h(px(row_h))
                                    .flex_shrink_0()
                                    .child(
                                        cell_text(
                                            (t.dropped_rows + i + 1).to_string().into(),
                                            font_size,
                                            px(0.),
                                            pool.clone(),
                                        )
                                        .font_family(family.clone())
                                        .color(p.sub)
                                        .truncate(),
                                    ),
                                1 => plain()
                                    .w(px(widths[1]))
                                    .h(px(row_h))
                                    .flex_shrink_0()
                                    .child(
                                        cell_text(
                                            simulation::clock_text(line.ms).into(),
                                            font_size,
                                            px(0.),
                                            pool.clone(),
                                        )
                                        .font_family(family.clone())
                                        .color(p.rx)
                                        .truncate(),
                                    ),
                                2 => plain()
                                    .w(px(widths[2]))
                                    .flex_shrink_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(p.rx)
                                    .child(p.direction(false, "↓ RX", selected, row_h)),
                                3 => {
                                    let color = level_color(&e.level, p);
                                    plain()
                                        .w(px(widths[3]))
                                        .flex_shrink_0()
                                        .flex()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_color(color)
                                        .child(p.level_badge(color, e.level.clone(), selected))
                                }
                                _ => plain()
                                    .w(px(widths[4]))
                                    .h(px(row_h))
                                    .flex_shrink_0()
                                    .child(
                                        cell_text(
                                            display.ids(&t.lines).into(),
                                            font_size,
                                            px(0.),
                                            pool.clone(),
                                        )
                                        .font_family(family.clone())
                                        .color(p.blue)
                                        .truncate(),
                                    ),
                            })
                        });
                        let down = owner.clone();
                        let drag = owner.clone();
                        let tip = owner.clone();
                        let session = entity.read(cx).log().entity_id();
                        let record = t.dropped_rows + i;
                        Some(
                            tips::target(row(),tips::id((session,record)),move |cx|{
                                    tip.upgrade().and_then(|console| {
                                        let s = console.read(cx);
                                        if s.log().entity_id() != session { return None; }
                                        let t = &s.tab().trice;
                                        let idx = record.checked_sub(t.dropped_rows)?;
                                        if t.visible.get(j) != Some(&idx) || t.dragging { return None; }
                                        let row = t.rows.get(idx)?;
                                        let event = &t.lines.get(row.records.start)?.event;
                                        Some(format!("{} · {}\n{}", row.ids(&t.lines), event.detail(),
                                            row.text.chars().take(512).collect::<String>()))
                                    })
                                }).id(("trice-hint", j)).group("log-record")
                                .px_3()
                                .gap_0()
                                .h(px(row_h))
                                .w_full()
                                .relative()
                                .cursor_text()
                                .when(selected, |d| d.bg(p.log_selection()).child(
                                    plain().absolute_at(px(0.), px(0.)).w(px(2.)).h(relative(1.)).bg(p.blue)
                                ))
                                .when(!selected, |d| d.hover(move |d| d.bg(p.hover)))
                                .children(layout.arranged(cells))
                                .child(
                                    plain()
                                        .min_w_0()
                                        .flex_1()
                                        .h(px(row_h))
                                        .child(
                                            cell_text(
                                                display.text.clone().into(),
                                                font_size,
                                                px(0.),
                                                pool.clone(),
                                            )
                                            .font_family(family.clone())
                                            .color(p.ink)
                                            .truncate(),
                                        ),
                                )
                                .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                                    let _ = down.update(cx, |s, cx| {
                                        s.table_focus.focus(w, cx);
                                        let t = &mut s.tabs[s.active].trice;
                                        t.select_row(j, e.modifiers.shift);
                                        t.dragging = e.click_count < 2;
                                        let jump = if e.click_count == 2 && !e.modifiers.shift {
                                            t.selected().next().and_then(|idx| {
                                                let ev = &t.lines[idx].event;
                                                (!ev.file.is_empty())
                                                    .then(|| (ev.file.clone(), ev.line))
                                            })
                                        } else {
                                            None
                                        };
                                        if let Some((jfile, jline)) = jump {
                                            s.jump_to_trice_source(&jfile, jline, cx);
                                        } else {
                                            cx.notify();
                                        }
                                    });
                                    cx.stop_propagation();
                                })
                                .on_mouse_move(move |e, _, cx| {
                                    if e.pressed_button == Some(MouseButton::Left) {
                                        let mut handled = false;
                                        let _ = drag.update(cx, |s, cx| {
                                            let t = &mut s.tabs[s.active].trice;
                                            if t.dragging {
                                                handled = true;
                                                if t.selection.is_some_and(|(_, end)| end != j) {
                                                    t.select_row(j, true);
                                                    cx.notify()
                                                }
                                            }
                                        });
                                        if handled {
                                            cx.stop_propagation();
                                        }
                                    }
                                }),
                        )
                    })
                    .collect()
            },
        )
        .size_full()
        .track_scroll(&t.scroll);
        let ctx_owner = cx.weak_entity();
        let ctx_session = self.log();
        body.child(
            div()
                .id("trice-list-area")
                .flex_1()
                .min_h_0()
                .flex()
                .track_focus(&self.table_focus)
                .focus_visible(|d| d.border_1().border_color(p.blue))
                .font(log_font())
                .text_size(px(log_size()))
                .line_height(px(log_height()))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|s, _, _, _| s.tabs[s.active].trice.dragging = false),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|s, _, _, _| s.tabs[s.active].trice.dragging = false),
                )
                .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                    let dy = f32::from(e.delta.pixel_delta(px(log_height())).y);
                    let t = &mut s.tabs[s.active].trice;
                    if dy > 0. {
                        if t.follow {
                            t.follow = false;
                            cx.notify();
                        }
                    } else if dy < 0. && !t.follow && !t.frozen {
                        let state = t.scroll.0.borrow();
                        let off = f32::from(state.base_handle.offset().y);
                        let max = f32::from(state.base_handle.max_offset().y);
                        drop(state);
                        if simulation::scroll_reaches_bottom(dy, off, max, log_height() * 1.5) {
                            t.follow = true;
                            t.tail();
                            cx.notify();
                        }
                    }
                }))
                .reason_context(move |mut menu, _, cx| {
                    let Some(app) = ctx_owner.upgrade() else {
                        return menu;
                    };
                    let state = app.read(cx);
                    if state.offline.visible || state.log() != ctx_session || !state.decoded_text(cx)
                    {
                        return menu;
                    }
                    let t = &state.tab().trice;
                    let has_sel = t.selection.is_some();
                    let has_rows = !t.visible.is_empty();
                    let has_bytes = t.bytes != 0;
                    let jump_target = t.selected().next().and_then(|idx| {
                        let e = &t.lines[idx].event;
                        (!e.file.is_empty()).then(|| (e.file.clone(), e.line))
                    });
                    if let Some((jfile, jline)) = jump_target {
                        let owner = ctx_owner.clone();
                        let session = ctx_session.clone();
                        let short = std::path::Path::new(&jfile)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| jfile.clone());
                        menu = menu
                            .item(
                                PopupMenuItem::new(format!(
                                    "跳转到源码（{short}:{}）",
                                    jline.max(1)
                                ))
                                .on_click(move |_, _, cx| {
                                    let _ = owner.update(cx, |s, cx| {
                                        if s.offline.visible || s.log() != session {
                                            return;
                                        }
                                        s.jump_to_trice_source(&jfile, jline, cx);
                                    });
                                }),
                            )
                            .separator();
                    }
                    for (idx, (label, sc, disabled)) in [
                        ("复制文本", Some("Ctrl+C"), !has_sel),
                        ("复制全部（含元信息）", Some("Ctrl+Shift+C"), !has_sel),
                        ("全选", Some("Ctrl+A"), !has_rows),
                        ("查找…", Some("Ctrl+F"), false),
                        ("清空收发日志", None, !has_bytes),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if idx == 4 {
                            menu = menu.separator();
                        }
                        let owner = ctx_owner.clone();
                        let session = ctx_session.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label)
                                .shortcut(sc.map(str::to_owned))
                                .disabled(disabled)
                                .on_click(move |_, w, cx| {
                                    let _ = owner.update(cx, |s, cx| {
                                        if s.offline.visible || s.log() != session {
                                            return;
                                        }
                                        match idx {
                                            0 => s.copy_trice(false, cx),
                                            1 => s.copy_trice(true, cx),
                                            2 => {
                                                let t = &mut s.tabs[s.active].trice;
                                                if let Some(last) = t.visible.len().checked_sub(1) {
                                                    t.selection = Some((0, last));
                                                    t.follow = false;
                                                }
                                            }
                                            3 => {
                                                let q = s.tab().trice_query.clone();
                                                q.update(cx, |q, cx| q.focus(w, cx));
                                            }
                                            4 => s.quick_clear(w, cx),
                                            _ => {}
                                        }
                                        cx.notify();
                                    });
                                }),
                        );
                    }
                    menu
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|s, e: &MouseDownEvent, w, cx| {
                                let t = &mut s.tabs[s.active].trice;
                                if let Some(last) = t.visible.len().checked_sub(1) {
                                    s.table_focus.focus(w, cx);
                                    t.select_row(last, e.modifiers.shift);
                                    t.dragging = true;
                                    cx.notify();
                                }
                            }),
                        )
                        .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                            if e.pressed_button == Some(MouseButton::Left) {
                                let t = &mut s.tabs[s.active].trice;
                                if t.dragging
                                    && let Some(last) = t.visible.len().checked_sub(1)
                                    && t.selection.is_some_and(|(_, end)| end != last)
                                {
                                    t.select_row(last, true);
                                    cx.notify();
                                }
                            }
                        }))
                        .child(list),
                )
                .child(scroll::vertical(&t.scroll, p)),
        ).when_some(t.scope.as_ref().map(scope_panel::dock_style), |d, style| {
            d.child(self.region(Part::DockedScope, style, cx, move |s, _, cx| {
                s.tab().trice.scope.as_ref()
                    .map(|q| s.scope_panel(q, false, p, cx).size_full().max_h(relative(1.)))
                    .unwrap_or_else(div)
                    .into_any_element()
            }))
        })
    }

    fn trice_detail(&self, p: Palette, cx: &Context<Self>) -> Div {
        let t = &self.tab().trice;
        let area = div().flex_1().min_h_0().border_t_1().border_color(p.edge);
        let mut detail = div()
            .id("trice-detail")
            .size_full()
            .overflow_y_scroll()
            .px(unit(12.))
            .py(unit(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("选中行详情"));
        for index in t.selected() {
            let line = &t.lines[index];
            let e = &line.event;
            let id = e.id;
            let profile = t.shown.clone().filter(|v| !e.is_extension() && v.templates.contains_key(&id));
            detail = detail
                .child(
                    row()
                        .gap_2()
                        .child(mono(simulation::clock_text(line.ms)))
                        .child(
                            div()
                                .text_color(level_color(&e.level, p))
                                .child(e.level.clone()),
                        )
                        .child(
                            btn(("trice-detail-id", index), if e.is_extension(){"X0".to_owned()}else{format!("#{id}")})
                                .disabled(profile.is_none())
                                .tooltip("在字典中定位")
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(v) = profile.clone() {
                                        s.trice_jump = Some((v, id));
                                        s.open_toolbox(cx);
                                        cx.notify()
                                    }
                                })),
                        ),
                )
                .when_some(e.target_stamp(), |d, stamp| d.child(mono(stamp).text_color(p.rx)))
                .when(!e.file.is_empty(), |d| {
                    let jfile = e.file.clone();
                    let jline = e.line;
                    let label = format!("{}:{} ↗", e.file, e.line.max(1));
                    d.child(
                        row().pt_1().child(
                            btn(("trice-detail-src", index), label)
                                .icon(icon(I::SquareTerminal))
                                .outline()
                                .tooltip("点击在外部编辑器中跳转到源码对应行（可在「字典管理」配置编辑器与源码目录）")
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.jump_to_trice_source(&jfile, jline, cx);
                                })),
                        ),
                    )
                })
                .child(div().font(log_font()).child(e.message.clone()))
                .children({
                    let raw = e.detail_without_stamp();
                    let stripped = if !e.file.is_empty() {
                        let prefix = format!("{}:{}", e.file, e.line);
                        raw.strip_prefix(&prefix)
                            .map(|s| s.trim_start())
                            .unwrap_or(&raw)
                            .to_owned()
                    } else {
                        raw
                    };
                    (!stripped.is_empty()).then_some(div().text_color(p.sub).child(stripped))
                })
                .child(
                    div()
                        .mt_2()
                        .text_color(p.sub)
                        .child(format!("原始包 · {} B", line.wire.len())),
                )
                .child(
                    div()
                        .font(log_font())
                        .text_color(p.rx)
                        .child(t.detail_hex(line.wire.clone())),
                );
        }
        if t.selection.is_none() {
            detail = detail.child(
                div()
                    .mt_2()
                    .text_color(p.sub)
                    .child("在文本日志中选择解码行，查看来源与原始字节。"),
            )
        }
        area.child(detail)
    }
    fn copy_trice(&mut self, full: bool, cx: &mut Context<Self>) {
        let Some((text, n)) = self.tab().trice.format_copy(full) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.offline.report(
            if full {
                format!("已复制全部 {n} 行（含元信息）")
            } else {
                format!("已复制 {n} 行文本")
            },
            true,
        );
    }
    pub(in crate::desktop) fn trice_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        let ctrl = e.keystroke.modifiers.control;
        let shift = e.keystroke.modifiers.shift;
        let q = self.tab().trice_query.clone();
        if q.read(cx).is_composing() {
            return false;
        }
        if ctrl && key == "f" {
            q.update(cx, |q, cx| q.focus(w, cx));
            return true;
        }
        if q.read(cx).focus_handle(cx).is_focused(w) {
            if !ctrl && key == "enter" {
                self.apply_trice(w, cx);
                return true;
            }
            if key == "escape" {
                self.table_focus.focus(w, cx);
                return true;
            }
            return false;
        }
        if !self.table_focus.is_focused(w) && !self.log().read(cx).focus.is_focused(w) {
            return false;
        }
        let Some(last) = self.tab().trice.visible.len().checked_sub(1) else {
            return false;
        };
        match (ctrl, key) {
            (true, "a") => {
                let t = &mut self.tabs[self.active].trice;
                t.selection = Some((0, last));
                t.follow = false
            }
            (true, "c") => {
                self.copy_trice(shift, cx);
            }
            (false, "escape") => {
                let t = &mut self.tabs[self.active].trice;
                if t.selection.is_some() || (!t.follow && !t.frozen) {
                    t.selection = None;
                    t.dragging = false;
                    if !t.frozen {
                        t.follow = true;
                        t.tail();
                    }
                } else {
                    return false;
                }
            }
            (false, "up" | "down" | "home" | "end" | "pageup" | "pagedown") => {
                let t = &mut self.tabs[self.active].trice;
                let j = match key {
                    "home" => 0,
                    "end" => last,
                    "pageup" => t.selection.map_or(0, |(_, j)| j.saturating_sub(20)),
                    "pagedown" => t.selection.map_or(0, |(_, j)| (j + 20).min(last)),
                    _ => t.selection.map_or(0, |(_, j)| {
                        if key == "up" {
                            j.saturating_sub(1)
                        } else {
                            (j + 1).min(last)
                        }
                    }),
                };
                t.select_row(j, shift);
                t.scroll.scroll_to_item(j, ScrollStrategy::Center);
                if key == "end" && !shift {
                    t.follow = true;
                    t.tail()
                }
            }
            _ => return false,
        }
        true
    }
    fn export_live(&mut self, format: usize, cx: &mut Context<Self>) {
        if self.offline.busy {
            return;
        }
        let t = &self.tab().trice;
        if format != 2 && !t.can_export_rows() {
            self.offline.notice = "没有可导出的解码结果 · 可保存全部 RX".into();
            cx.notify();
            return;
        }
        let snapshot = if format == 2 { t.snapshot() } else { t.displayed_capture() };
        // Export original records once, including every fragment of a matched row
        // and any records whose display rows were evicted by the display budget.
        let indices = t.export_indices();
        let suggested = self.snapshot_path().with_extension(trp::EXTENSIONS[format]);
        self.export_rows(
            suggested,
            move |path| {
                let data = snapshot.trace().map_err(|e| e.to_string())?;
                if format != 2
                    && indices
                        .iter()
                        .any(|&i| data.rows.get(i).is_none_or(|r| r.event.is_none()))
                {
                    return Err("快照与解码结果不一致，请重新解析".into());
                }
                data.export(path, format, &indices)
            },
            cx,
        )
    }
}

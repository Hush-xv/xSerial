use super::*;
use std::path::PathBuf;
use workbench::{Chart, FileData, Replay, Trigger};
type PatternCache = std::cell::RefCell<Option<(String, u8, Result<regex::bytes::Regex, String>)>>;
pub(super) struct Form {
    name: Entity<InputState>,
    condition: Entity<InputState>,
    match_rx: Entity<InputState>,
    timeout: Entity<InputState>,
    path: Entity<InputState>,
    mode: usize,
    pause: bool,
    save: bool,
    note: String,
    names: Vec<String>,
    replay_note: String,
    pattern: PatternCache,
    busy: bool,
    loaded: Option<FileData>,
    replace: Option<String>,
    pub(super) chart: Option<Chart>,
    offline: Option<Replay>,
    offset: usize,
    frame: usize,
}
impl Form {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let mut field = |s| practical::field(s, w, cx);
        Self {
            name: field("默认"),
            condition: field("PONG"),
            match_rx: field(""),
            timeout: field("1000"),
            path: field(""),
            mode: 0,
            pause: false,
            save: false,
            note: String::new(),
            names: vec![],
            replay_note: String::new(),
            pattern: Default::default(),
            busy: false,
            loaded: None,
            replace: None,
            chart: None,
            offline: None,
            offset: 0,
            frame: 0,
        }
    }
}
impl Tab {
    pub(in crate::desktop) fn poll_trigger(&mut self, cx: &mut Context<Console>) -> bool {
        let Some(outcome) = self
            .log
            .read(cx)
            .sim()
            .watch
            .trigger
            .as_ref()
            .and_then(Trigger::poll)
        else {
            return false;
        };
        let path = PathBuf::from(self.opts.export.dir.read(cx).value().trim());
        let save = self.log.update(cx, |l, cx| {
            let trig = l.sim_mut().watch.trigger.take().unwrap();
            let offset = match outcome {
                Err(e) => {
                    l.sim_mut().watch.trigger_note = e;
                    return None;
                }
                Ok(n) => n,
            };
            let end = l.sim().watch.committed.iter().sum::<u64>();
            let Some(pos) = offset.checked_sub(end.saturating_sub(l.sim().stored as u64)) else {
                l.sim_mut().watch.trigger_note = "命中记录已移出日志窗口".into();
                return None;
            };
            l.absorb_pending();
            let Some(i) = l.doc.row_at(pos as usize) else {
                l.sim_mut().watch.trigger_note = "命中位置已失效".into();
                return None;
            };
            l.analysis_mut().bookmarks.insert(i);
            if trig.pause {
                l.pause_manual();
            }
            let msg = format!(
                "已标记第 {} 行{}",
                i + 1,
                if trig.pause {
                    " · 已暂停显示"
                } else {
                    ""
                }
            );
            l.sim_mut().watch.trigger_note = msg.clone();
            l.status = msg;
            cx.notify();
            if trig.save {
                l.sim_mut().watch.saving_trigger = true;
                Some(archive::Snapshot::trigger(l))
            } else {
                None
            }
        });
        if let Some(snapshot) = save {
            let target = self.log.clone();
            cx.spawn(async move |weak, cx| {
                let msg = cx
                    .background_spawn(async move { snapshot.save(path, 3) })
                    .await
                    .unwrap_or_else(|e| format!("快照失败 · {e}"));
                let _ = weak.update(cx, |s, cx| {
                    if s.tabs.iter().any(|t| t.log == target) {
                        target.update(cx, |l, cx| {
                            let a = &mut l.sim_mut().watch;
                            a.saving_trigger = false;
                            a.trigger_note.push_str(&format!(" · {msg}"));
                            cx.notify();
                        });
                        s.regions.status(cx);
                        cx.notify()
                    }
                });
            })
            .detach();
        }
        true
    }
}
enum Task {
    Save(String, FileData, bool),
    Load(String),
    List,
    Import,
    Export(FileData),
    Replay(Protocol, PathBuf),
}
enum Done {
    Message(String),
    Names(Vec<String>),
    Exists(String),
    Read(Box<FileData>),
    Plot(Replay),
}
impl Console {
    fn form_mut(&mut self) -> &mut ToolsForm {
        self.tabs[self.active].tools_form.as_mut().unwrap()
    }
    fn file_data(&self, full: bool, cx: &App) -> FileData {
        let t = self.tab();
        let f = t.tools_form.as_ref().unwrap();
        let a = &t.log.read(cx).sim().watch;
        let workspace = full.then(|| Workspace {
            port: PortConfig {
                rts: 0,
                dtr: 0,
                ..t.serial.options(cx)
            },
            reply: f.reply,
            scripts: f.scripts.each_ref().map(|s| s.read(cx).value().to_string()),
            vars: f.vars.read(cx).value().to_string(),
            params: f.params.each_ref().map(|s| s.read(cx).value().to_string()),
            chart: if a.binary_ids.is_empty() {
                f.lab.chart.clone().unwrap_or_else(|| Chart::capture(a))
            } else {
                Chart::capture(a)
            },
        });
        FileData {
            version: 1,
            protocol: f.protocol(cx),
            workspace,
        }
    }
    fn lab_task(&mut self, task: Task, cx: &mut Context<Self>) {
        if self.form_mut().lab.busy {
            return;
        }
        let target = self.log();
        let lab = &mut self.form_mut().lab;
        let replay = matches!(task, Task::Replay(..));
        if replay {
            lab.replay_note = "正在解析…".into();
        } else {
            lab.note = "正在处理…".into();
        }
        lab.busy = true;
        lab.loaded = None;
        lab.replace = None;
        if matches!(task, Task::Replay(..)) {
            lab.offline = None
        }
        let open = matches!(&task, Task::Import).then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("选择协议 JSON".into()),
            })
        });
        let save = matches!(&task, Task::Export(_)).then(|| {
            cx.prompt_for_new_path(std::path::Path::new("."), Some("xserial-protocol.json"))
        });
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let path = if let Some(pick) = open {
                pick.await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                    .and_then(|v| v.into_iter().next())
            } else if let Some(pick) = save {
                pick.await.ok().and_then(Result::ok).flatten()
            } else {
                None
            };
            let out = cx
                .background_spawn(async move {
                    match task {
                        Task::Save(name, file, replace) => {
                            let path = workbench::workspace_path(&name)?;
                            if !replace && path.try_exists().map_err(|e| e.to_string())? {
                                return Ok(Done::Exists(name));
                            }
                            file.save(&path, replace)?;
                            Ok(Done::Message(format!("已保存工作区 · {name}")))
                        }
                        Task::List => {
                            let dir = workbench::workspace_path("x")?
                                .parent()
                                .unwrap()
                                .to_path_buf();
                            let mut names = vec![];
                            if dir.try_exists().map_err(|e| e.to_string())? {
                                for file in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
                                    let fname = file.map_err(|e| e.to_string())?.file_name();
                                    if let Some(n) = fname
                                        .to_str()
                                        .and_then(|s| s.strip_prefix("ws-"))
                                        .and_then(|s| s.strip_suffix(".json"))
                                        && workbench::workspace_path(n).is_ok()
                                    {
                                        names.push(n.to_owned())
                                    }
                                    if names.len() >= 100 {
                                        break;
                                    }
                                }
                            }
                            names.sort();
                            Ok(Done::Names(names))
                        }
                        Task::Load(name) => FileData::read(&workbench::workspace_path(&name)?)
                            .map(|f| Done::Read(Box::new(f))),
                        Task::Import => {
                            let mut f = FileData::read(&path.ok_or("已取消选择")?)?;
                            f.workspace = None;
                            Ok(Done::Read(Box::new(f)))
                        }
                        Task::Export(f) => {
                            let mut path = path.ok_or("已取消导出")?;
                            if path.extension().is_none() {
                                path.set_extension("json");
                            }
                            f.save(&path, false)?;
                            Ok(Done::Message("已导出协议".into()))
                        }
                        Task::Replay(p, path) => Replay::run(&p, &path).map(Done::Plot),
                    }
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                let Some(t) = s.tabs.iter_mut().find(|t| t.log == target) else {
                    return;
                };
                let lab = &mut t.tools_form.as_mut().unwrap().lab;
                lab.busy = false;
                let message = match out {
                    Err(e) => e,
                    Ok(Done::Message(m)) => m,
                    Ok(Done::Exists(n)) => {
                        lab.replace = Some(n.clone());
                        format!("已存在 · {n}")
                    }
                    Ok(Done::Names(names)) => {
                        lab.names = names;
                        if lab.names.is_empty() {
                            "还没有本地工作区".into()
                        } else {
                            "选择工作区查看配置，最多列出 100 项".into()
                        }
                    }
                    Ok(Done::Read(file)) => {
                        let msg = format!(
                            "待应用 · {} · 帧头 {} · {} 个字段",
                            if let Some(w) = &file.workspace {
                                format!("{} 波特", w.port.baud)
                            } else {
                                "仅协议".into()
                            },
                            file.protocol.header,
                            file.protocol.fields.lines().count()
                        );
                        lab.loaded = Some(*file);
                        msg
                    }
                    Ok(Done::Plot(data)) => {
                        lab.offline = Some(data);
                        "已完成离线分析".into()
                    }
                };
                if replay {
                    lab.replay_note = message;
                } else {
                    lab.note = message;
                }
                s.regions.status(cx);
                cx.notify()
            });
        })
        .detach();
    }
    fn apply_lab(&mut self, example: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let t = &mut self.tabs[self.active];
        let a = &t.log.read(cx).sim().watch;
        let f = t.tools_form.as_mut().unwrap();
        if t.automation.active()
            || t.timer.is_some()
            || t.serial.pending.is_some()
            || t.opts.file.running
            || t.pending.is_some()
            || !a.binary_ids.is_empty()
            || a.trigger.is_some()
        {
            f.lab.note = "先停止任务、触发或移除正在解析的协议".into();
            cx.notify();
            return;
        }
        let file = if let Some(i) = example {
            FileData {
                version: 1,
                workspace: None,
                protocol: Protocol::example(i),
            }
        } else {
            let Some(file) = f.lab.loaded.take() else {
                return;
            };
            file
        };
        let full = file.workspace.is_some();
        if let Some(ws) = file.workspace {
            let online = t.serial.link.is_some()
                || t.serial.bound
                || t.serial.reconnect.is_some()
                || t.log.read(cx).sim().connected;
            if !online {
                t.serial.cfg = ws.port;
                t.serial
                    .baud
                    .update(cx, |v, cx| v.set_value(ws.port.baud.to_string(), w, cx));
                t.log.update(cx, |l, cx| {
                    l.sim_mut().codec = t.opts.display.unwrap_or(ws.port.codec);
                    cx.notify()
                });
            }
            f.reply = ws.reply;
            for (entity, s) in f.scripts.iter().zip(ws.scripts) {
                entity.update(cx, |v, cx| v.set_value(s, w, cx));
            }
            for (entity, s) in f.params.iter().zip(ws.params) {
                entity.update(cx, |v, cx| v.set_value(s, w, cx));
            }
            f.vars.update(cx, |v, cx| v.set_value(ws.vars, w, cx));
            f.lab.chart = Some(ws.chart);
            f.lab.note = if online {
                "已载入 · 保留当前连接参数，未启动任务"
            } else {
                "已载入 · 未连接，未启动任务"
            }
            .into();
            t.automation.note.clear();
            t.automation.stats = Default::default();
        }
        if !full {
            f.lab.note = "已载入协议 · 可在协议页调整字段".into();
            f.lab.chart = None;
        }
        let p = file.protocol;
        f.check = p.check;
        f.big = p.big;
        f.framing = p.framing.min(serial_core::numeric::binary::Framing::NAMES.len() - 1);
        f.clock_mode = p.clock_mode.min(serial_core::numeric::binary::ClockMode::NAMES.len() - 1);
        for (e, s) in [
            (&f.header, p.header),
            (&f.length, p.length),
            (&f.start, p.start),
            (&f.clock_spec, p.clock_spec),
        ] {
            e.update(cx, |v, cx| v.set_value(s, w, cx));
        }
        f.fields.update(cx, |v, cx| v.set_value(p.fields, w, cx));
        f.preview = None;
        f.binary_note.clear();
        f.lab.loaded = None;
        f.lab.offline = None;
        f.lab.replay_note.clear();
        f.lab.frame = 0;
        f.lab.offset = 0;
        self.regions.batch(cx);
        cx.notify()
    }
    fn arm_trigger(&mut self, cx: &mut Context<Self>) {
        let t = self.tab();
        let f = t.tools_form.as_ref().unwrap();
        let lab = &f.lab;
        let input = lab.condition.read(cx).value().to_string();
        let mode = lab.mode;
        let pause = lab.pause;
        let save = lab.save;
        let p = f.protocol(cx);
        let codec = t.serial.cfg.codec;
        t.log.clone().update(cx, |l, cx| {
            let on = l.sim().connected;
            let a = &mut l.sim_mut().watch;
            if a.saving_trigger {
                return;
            }
            a.trigger_note = if a.trigger.take().is_some() {
                "已取消触发".into()
            } else if !on {
                "请先连接".into()
            } else {
                match Trigger::start(mode, &input, codec, &p, pause, save) {
                    Ok(trig) => {
                        a.trigger = Some(trig);
                        format!(
                            "等待{} · 书签{}{}",
                            ["接收匹配", "字段越限", "响应超时"][mode],
                            if pause { "、暂停显示" } else { "" },
                            if save { "、另存 CSV" } else { "" }
                        )
                    }
                    Err(e) => e,
                }
            };
            cx.notify()
        });
        self.regions.status(cx);
        cx.notify()
    }
    fn config_panel(&self, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let f = &self.tab().tools_form.as_ref().unwrap().lab;
        let replace = f.replace.as_deref() == Some(f.name.read(cx).value().as_ref());
        let buttons = row()
            .gap_1()
            .child(
                btn("ws-save", if replace { "确认覆盖" } else { "保存" })
                    .disabled(f.busy)
                    .on_click(cx.listener(|s, _, _, cx| {
                        let f = &s.tab().tools_form.as_ref().unwrap().lab;
                        let n = f.name.read(cx).value().to_string();
                        let replace = f.replace.as_ref() == Some(&n);
                        s.lab_task(Task::Save(n, s.file_data(true, cx), replace), cx)
                    })),
            )
            .child(
                btn("ws-load", "读取")
                    .disabled(f.busy)
                    .on_click(cx.listener(|s, _, _, cx| {
                        let n = s.form_mut().lab.name.read(cx).value().to_string();
                        s.lab_task(Task::Load(n), cx)
                    })),
            )
            .child(
                btn(
                    "ws-list",
                    if f.names.is_empty() {
                        "浏览"
                    } else {
                        "收起"
                    },
                )
                .disabled(f.busy)
                .on_click(cx.listener(|s, _, _, cx| {
                    if s.form_mut().lab.names.is_empty() {
                        s.lab_task(Task::List, cx)
                    } else {
                        let f = &mut s.form_mut().lab;
                        f.names.clear();
                        f.note.clear();
                        cx.notify()
                    }
                })),
            );
        let info = "保存串口参数、两套指令、变量和协议曲线。明文存储，请勿填入凭据。连接期间保留当前端口参数。";
        let mut body = list("lab-profiles")
            .child(group("本地工作区", p))
            .child(input("名称", &f.name))
            .child(buttons)
            .child(hint(info, p));
        for (i, name) in f.names.iter().enumerate() {
            let name = name.clone();
            body = body.child(
                btn(("workspace-name", i), name.clone())
                    .disabled(f.busy)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let f = &mut s.form_mut().lab;
                        f.name.update(cx, |v, cx| v.set_value(name.clone(), w, cx));
                        f.names.clear();
                        s.lab_task(Task::Load(name.clone()), cx)
                    })),
            );
        }
        if !f.note.is_empty() {
            body = body.child(hint(f.note.clone(), p));
        }
        if f.loaded.is_some() {
            body = body.child(
                row()
                    .gap_1()
                    .child(
                        btn("ws-apply", "应用到当前会话")
                            .on_click(cx.listener(|s, _, w, cx| s.apply_lab(None, w, cx))),
                    )
                    .child(
                        btn("ws-cancel", "取消").on_click(cx.listener(|s, _, _, cx| {
                            let f = &mut s.form_mut().lab;
                            f.loaded = None;
                            f.note.clear();
                            cx.notify()
                        })),
                    ),
            );
        }
        body = body.child(group("协议模板", p));
        for (i, label) in [
            "AA 55 · 电压、电流和温度",
            "Modbus RTU · 03 读保持寄存器",
            "Modbus RTU · 04 读输入寄存器",
            "AA · 定长帧与位域",
        ]
        .into_iter()
        .enumerate()
        {
            body = body.child(
                btn(("ws-ex", i), label)
                    .disabled(f.busy)
                    .on_click(cx.listener(move |s, _, w, cx| s.apply_lab(Some(i), w, cx))),
            );
        }
        body.child(hint(
            "点选模板替换协议草稿。RTU 预设解析站号 01 的读响应首个寄存器，可编辑帧头与字段。",
            p,
        ))
        .child(
            row()
                .gap_1()
                .child(
                    btn("ws-import", "导入 JSON")
                        .disabled(f.busy)
                        .on_click(cx.listener(|s, _, _, cx| s.lab_task(Task::Import, cx))),
                )
                .child(btn("ws-export", "仅导出协议").disabled(f.busy).on_click(
                    cx.listener(|s, _, _, cx| s.lab_task(Task::Export(s.file_data(false, cx)), cx)),
                )),
        )
    }

    fn trigger_panel(&self, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.tab();
        let f = &t.tools_form.as_ref().unwrap().lab;
        let a = &t.log.read(cx).sim().watch;
        let active = a.trigger.is_some();
        let mut body = list("trigger-config").child(group("命中一次后停止", p));
        if !active {
            let mut modes = row().gap_1().flex_wrap();
            for (i, label) in ["接收匹配", "字段越限", "响应超时"].into_iter().enumerate()
            {
                modes = modes.child(
                    mark(btn(("trigger-mode", i), label), i == f.mode, p).on_click(cx.listener(
                        move |s, _, w, cx| {
                            let f = &mut s.form_mut().lab;
                            if f.mode != i {
                                f.mode = i;
                                f.condition.update(cx, |v, cx| {
                                    v.set_value(
                                        ["PONG", "VBUS > 5.2", "1000"][i].to_string(),
                                        w,
                                        cx,
                                    )
                                });
                            }
                            cx.notify()
                        },
                    )),
                );
            }
            body = body
                .child(modes)
                .child(input(
                    if f.mode == 2 { "毫秒" } else { "条件" },
                    &f.condition,
                ))
                .child(hint(
                    [
                        "支持文本、hex:、re: 和 glob:，按提交到日志的 RX 字节匹配。",
                        "使用当前协议草稿。例 VBUS > 5.2，只判断通过校验的帧。",
                        "从最近提交的 TX 起算，收到任意 RX 即解除本次等待。",
                    ][f.mode],
                    p,
                ))
                .child(group("自动添加书签", p))
                .child(
                    row()
                        .gap_1()
                        .child(mark(btn("trigger-pause", "暂停显示"), f.pause, p).on_click(
                            cx.listener(|s, _, _, cx| {
                                s.form_mut().lab.pause ^= true;
                                cx.notify()
                            }),
                        ))
                        .child(mark(btn("trigger-save", "另存 CSV"), f.save, p).on_click(
                            cx.listener(|s, _, _, cx| {
                                s.form_mut().lab.save ^= true;
                                cx.notify()
                            }),
                        )),
                );
            if f.save {
                body = body.child(hint(
                    format!(
                        "保存当前缓冲区全部收发记录到 {}",
                        t.opts.export.dir.read(cx).value()
                    ),
                    p,
                ));
            }
        }
        body.child(
            btn(
                "arm-trigger",
                if active {
                    "停止触发"
                } else {
                    "开始监听"
                },
            )
            .disabled(a.saving_trigger)
            .on_click(cx.listener(|s, _, _, cx| s.arm_trigger(cx))),
        )
        .child(hint(
            if a.saving_trigger {
                "正在保存快照…".into()
            } else {
                a.trigger_note.clone()
            },
            p,
        ))
    }
    fn replay_panel(&self, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let f = &self.tab().tools_form.as_ref().unwrap().lab;
        let mut body =
            list("protocol-replay")
                .child(group("按当前协议重新解析", p))
                .child(input("文件", &f.path))
                .child(
                    row()
                        .gap_1()
                        .child(btn("replay-pick", "选择文件").disabled(f.busy).on_click(
                            cx.listener(|s, _, w, cx| {
                                let target = s.log();
                                let pick = cx.prompt_for_paths(PathPromptOptions {
                                    files: true,
                                    directories: false,
                                    multiple: false,
                                    prompt: Some("选择 BIN 或 CSV".into()),
                                });
                                cx.spawn_in(w, async move |weak, cx| {
                                    if let Some(path) = pick
                                        .await
                                        .ok()
                                        .and_then(Result::ok)
                                        .flatten()
                                        .and_then(|mut v| v.pop())
                                    {
                                        let _ = weak.update_in(cx, |s, w, cx| {
                                            if let Some(t) =
                                                s.tabs.iter_mut().find(|t| t.log == target)
                                            {
                                                let f = &mut t.tools_form.as_mut().unwrap().lab;
                                                f.path.update(cx, |v, cx| {
                                                    v.set_value(
                                                        path.to_string_lossy().to_string(),
                                                        w,
                                                        cx,
                                                    )
                                                });
                                                f.offline = None;
                                                f.replay_note.clear();
                                                cx.notify()
                                            }
                                        });
                                    }
                                })
                                .detach();
                            }),
                        ))
                        .child(btn("replay-run", "重新解析").disabled(f.busy).on_click(
                            cx.listener(|s, _, _, cx| {
                                let f = s.tab().tools_form.as_ref().unwrap();
                                let path = PathBuf::from(
                                    f.lab.path.read(cx).value().trim().trim_matches('"'),
                                );
                                s.lab_task(Task::Replay(f.protocol(cx), path), cx)
                            }),
                        )),
                )
                .child(hint(
                    "xSerial CSV 按 RX 时间绘图。原始 BIN 全部视为 RX，按字节偏移绘图。",
                    p,
                ))
                .child(hint(f.replay_note.clone(), p));
        if let Some(data) = &f.offline {
            body = body.child(hint(data.summary.clone(), p));
            for (i, (m, series)) in data.channels.iter().enumerate() {
                let pts = &series.points;
                let (Some(first), Some(last)) = (pts.front(), pts.back()) else {
                    body = body.child(hint(format!("{} · 暂无有效值", m.name), p));
                    continue;
                };
                let range = (
                    first.hit.time,
                    last.hit.time.max(first.hit.time + Duration::from_millis(1)),
                );
                let limits = pts.plot_limits(range);
                let axis = if data.indexed {
                    format!("偏移 {}–{} B", first.record, last.record)
                } else {
                    format!(
                        "{}–{}",
                        simulation::clock_text(first.hit.ms),
                        simulation::clock_text(last.hit.ms)
                    )
                };
                body = body
                    .child(group("通道", p))
                    .child(
                        mono(format!(
                            "{}   {} {} · {} 点",
                            m.name,
                            trend_panel::num(last.value),
                            m.unit,
                            pts.len()
                        ))
                        .whitespace_normal(),
                    )
                    .child(row().h(px(94.)).flex_shrink_0().child(trend_panel::plot(
                        0x71000000 + i as u64,
                        series,
                        range,
                        limits,
                        None,
                        None,
                        None,
                        None,
                        p,
                        trend_panel::color(p, &m.name),
                        false,
                    )))
                    .child(hint(axis, p));
                if let Some((lo, hi)) = limits {
                    body = body.child(hint(
                        format!(
                            "最小 {} · 最大 {} · 淘汰 {} · 遗漏 {}",
                            trend_panel::num(lo),
                            trend_panel::num(hi),
                            series.evicted,
                            series.missed
                        ),
                        p,
                    ));
                }
            }
            body = body.child(
                btn("release-analysis", "释放离线结果").on_click(cx.listener(|s, _, _, cx| {
                    let f = &mut s.form_mut().lab;
                    f.offline = None;
                    f.replay_note.clear();
                    cx.notify()
                })),
            );
        }
        body
    }
    fn report_panel(&self, p: Palette, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.tab();
        let log = t.log.read(cx);
        let sim = log.sim();
        let f = t.tools_form.as_ref().unwrap();
        let lab = &f.lab;
        let mut body = list("inspect-wire")
            .child(input("响应条件", &lab.match_rx))
            .child(input("窗口 ms", &lab.timeout))
            .child(hint(
                "点选 TX 或 RX 行查看关联。条件留空时优先检查 RTU 读响应，否则按相邻时间推测。",
                p,
            ));
        let sel = if log.mode == Mode::Hex {
            log.doc.row_at(log.selection.range().start)
        } else {
            log.analysis().selected.or(log.found)
        };
        let Some(i) = sel.filter(|i| *i < log.doc.lines()) else {
            return body.child(hint("请先点选一条原始日志", p));
        };
        let doc = &log.doc;
        let base = sim.watch.visible_start;
        let at = |j| base + doc.start(j) as u64;
        let boundary = |j| sim.watch.boundaries.binary_search(&at(j)).is_ok();
        let (ms, tx) = sim.row_stamp(i);
        let size = doc.start(i + 1) - doc.start(i);
        body = body.child(group("当前记录", p)).child(
            mono(format!(
                "{} · {} · 第 {} 行 · {} B",
                simulation::clock_text(ms),
                if tx { "TX" } else { "RX" },
                i + 1,
                size
            ))
            .whitespace_normal(),
        );
        let rx = lab.match_rx.read(cx).value().to_string();
        let matcher = if rx.is_empty() {
            Ok(None)
        } else {
            let mut cache = lab.pattern.borrow_mut();
            let codec = t.serial.cfg.codec;
            if cache
                .as_ref()
                .is_none_or(|(s, c, _)| *s != rx || *c != codec)
            {
                let regex = automation::pattern(&rx, codec);
                *cache = Some((rx, codec, regex));
            }
            cache.as_ref().unwrap().2.clone().map(Some)
        };
        if let (Ok(matcher), Some(window)) = (
            &matcher,
            lab.timeout
                .read(cx)
                .value()
                .trim()
                .parse()
                .ok()
                .filter(|v| (1..=600000).contains(v)),
        ) {
            let pair = workbench::partner(
                doc,
                i,
                |j| sim.row_stamp(j),
                boundary,
                window,
                matcher.as_ref(),
            );
            let expired = tx
                && pair.pending
                && !sim.sample_mode
                && sim.incoming.is_none()
                && sim.connected
                && ms > 86400000
                && std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|d| d.as_millis() > (ms as u128 + window as u128));
            body = body.child(hint(
                if expired {
                    format!("超时 · {window} ms 内无匹配")
                } else {
                    pair.description
                },
                p,
            ));
            if let Some(j) = pair.row {
                let epoch = log.generation;
                let pos = doc.start(j);
                let target = t.log.clone();
                body = body.child(
                    btn("wire-jump", if tx { "定位 RX" } else { "定位 TX" }).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if target != s.log() {
                                return;
                            }
                            target.update(cx, |l, cx| {
                                if l.generation != epoch
                                    || j >= l.doc.lines()
                                    || l.doc.start(j) != pos
                                {
                                    return;
                                }
                                if l.mode != Mode::Hex && l.visible(j).is_none() {
                                    l.status = "对应行已被筛选隐藏".into();
                                    cx.notify();
                                    return;
                                }
                                l.freeze();
                                l.analysis_mut().selected = Some(j);
                                l.found = Some(j);
                                if l.mode == Mode::Hex {
                                    l.selection.start(pos, false);
                                    l.selection.end = l.doc.start(j + 1);
                                    l.selection.dragging = false;
                                    l.jump(pos / l.hex_stride(), cx)
                                } else {
                                    l.seek(pos, cx)
                                }
                                cx.notify()
                            });
                            s.form_mut().lab.offset = 0;
                            s.form_mut().lab.frame = 0;
                            s.regions.batch(cx);
                            cx.notify()
                        },
                    )),
                );
            }
        } else {
            body = body.child(hint(
                matcher
                    .err()
                    .unwrap_or_else(|| "响应窗口应为 1–600000 ms".into()),
                p,
            ))
        }
        let mut end = i + 1;
        while end < doc.lines()
            && end - i < 1024
            && doc.start(end) - doc.start(i) < 8192
            && sim.row_stamp(end).1 == tx
            && !boundary(end)
        {
            end += 1
        }
        let raw = doc.slice(doc.start(i)..doc.start(end).min(doc.start(i) + 8192));
        let mut frame = 0;
        let mut focus = None;
        if let Ok((decoder, fields)) = f.binary(cx) {
            let header = payload(&f.header.read(cx).value(), true, 3).unwrap();
            let mut pos = 0;
            let mut n = 0;
            while pos < size.min(raw.len()) {
                let Some(off) = raw[pos..].windows(header.len()).position(|v| v == header) else {
                    break;
                };
                pos += off;
                if pos >= size {
                    break;
                }
                let result = decoder.inspect(&raw[pos..]);
                let len = result.as_ref().map_or(1, |r| r.len);
                if n == lab.frame || focus.is_none() {
                    focus = Some((pos, result));
                    frame = n;
                }
                n += 1;
                pos += len;
            }
            if let Some((start, info)) = focus {
                if n > 1 {
                    body = body.child(
                        row()
                            .gap_1()
                            .child(format!("帧 {} / {n}", frame + 1))
                            .child(btn("packet-prev", "上一帧").disabled(frame == 0).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    let l = &mut s.form_mut().lab;
                                    l.frame = frame.saturating_sub(1);
                                    l.offset = 0;
                                    cx.notify()
                                }),
                            ))
                            .child(
                                btn("packet-next", "下一帧")
                                    .disabled(frame + 1 >= n)
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        let l = &mut s.form_mut().lab;
                                        l.frame = frame + 1;
                                        l.offset = 0;
                                        cx.notify()
                                    })),
                            ),
                    );
                }
                match info {
                    Err(e) => body = body.child(hint(e, p)),
                    Ok(v) => {
                        let bytes = &raw[start..start + v.len];
                        let check = if v.expected.is_empty() {
                            "未启用校验".into()
                        } else {
                            format!(
                                "{} · 收到 {} · 计算 {}",
                                if v.valid {
                                    "校验通过"
                                } else {
                                    "校验失败"
                                },
                                hexstr(&bytes[v.trailer..]),
                                hexstr(&v.expected)
                            )
                        };
                        body = body
                            .child(group("协议字段", p))
                            .child(hint(format!("行内偏移 {start} · {} B · {check}", v.len), p));
                        for ((r, val), m) in v.values.into_iter().zip(fields) {
                            body =
                                body.child(
                                    mono(format!(
                                        "{} · {} {}\n{} · {}",
                                        m.name,
                                        trend_panel::num(val * m.scale),
                                        m.unit,
                                        m.group,
                                        hexstr(&bytes[r])
                                    ))
                                    .whitespace_normal()
                                    .text_color(if v.valid { p.ink } else { p.bad }),
                                );
                        }
                    }
                }
            } else {
                body = body.child(hint("本行未发现当前协议帧头", p))
            }
        } else {
            body = body.child(hint("请先在协议页检查格式", p))
        }
        let total = size.max(1);
        let offset = lab.offset.min((total - 1) / 32 * 32);
        let bytes = doc.slice(doc.start(i) + offset..doc.start(i) + (offset + 32).min(total));
        body =
            body.child(group("字节 · 偏移 / HEX / 十进制 / 二进制", p))
                .child(
                    row()
                        .gap_1()
                        .child(btn("byte-prev", "上一页").disabled(offset == 0).on_click(
                            cx.listener(move |s, _, _, cx| {
                                s.form_mut().lab.offset = offset.saturating_sub(32);
                                cx.notify()
                            }),
                        ))
                        .child(
                            btn("byte-next", "下一页")
                                .disabled(offset + 32 >= total)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.form_mut().lab.offset = offset + 32;
                                    cx.notify()
                                })),
                        ),
                );
        for (k, b) in bytes.iter().enumerate() {
            body = body.child(
                mono(format!("{:04}    {b:02X}    {b:3}    {b:08b}", offset + k))
                    .text_size(px(12.))
                    .flex_shrink_0(),
            );
        }
        body
    }
    pub(in crate::desktop::ui) fn lab_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let body = match self.tab().opts.section {
            5 => self.config_panel(p, cx),
            6 => self.report_panel(p, cx),
            7 => self.trigger_panel(p, cx),
            _ => self.replay_panel(p, cx),
        };
        div().flex().flex_col().min_h_0().flex_1().child(body)
    }
}

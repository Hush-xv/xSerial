use super::*;
use crate::desktop::joint::{self, Form, Preview};
use transport::network::Endpoint;
fn hint(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .text_color(p.sub)
        .whitespace_normal()
        .w_full()
        .flex_shrink_0()
        .text_size(px(12.))
        .child(text.into())
}
fn net_status(t: &Tab, cx: &App) -> String {
    if t.serial.stopping {
        return "正在停止…".into();
    }
    if t.serial.link.is_none() {
        return t.serial.notice.clone();
    }
    let Some((ep, addr)) = &t.serial.network else {
        return String::new();
    };
    if t.log.read(cx).sim().connected {
        "已连接"
    } else if matches!(ep, Endpoint::Server(_)) {
        if addr.local.get().is_some() {
            "监听中 · 等待客户端"
        } else {
            "正在绑定"
        }
    } else {
        "正在连接"
    }
    .into()
}
impl Console {
    pub(in crate::desktop::ui) fn network_rail(
        &self,
        rates: AnyElement,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.tab();
        let mut info = div()
            .id("net-summary")
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .gap_2()
            .p_3()
            .overflow_y_scroll();
        if let Some((ep, addr)) = &t.serial.network {
            info = info
                .child(
                    row()
                        .gap_2()
                        .child(led(indicator(t, p, cx)))
                        .child(t.target())
                        .child(ep.name()),
                )
                .child(hint(net_status(t, cx), p));
            for (label, socket) in [("本地", addr.local.get()), ("对端", addr.peer.get())] {
                if let Some(s) = socket {
                    info = info.child(hint(format!("{label} · {s}"), p));
                }
            }
            if addr.local.get().is_none() {
                info = info.child(hint(ep.description(), p));
            }
        }
        info = info
            .child(
                btn("net-settings", "联调工具")
                    .on_click(cx.listener(|s, _, w, cx| s.open_joint(0, w, cx))),
            )
            .child(rates);
        let busy = t.serial.link.is_some();
        div()
            .flex_col()
            .flex()
            .min_h_0()
            .flex_1()
            .child(info)
            .child(
                div().p_3().child(
                    widgets::action("net-stop")
                        .w_full()
                        .h_9()
                        .label(if busy {
                            "断开或取消"
                        } else {
                            "新建网络会话"
                        })
                        .disabled(t.serial.stopping)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if busy {
                                s.connection(cx)
                            } else {
                                s.open_joint(0, w, cx)
                            }
                        })),
                ),
            )
    }
    pub(in crate::desktop::ui) fn open_joint(
        &mut self,
        page: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.joint.form.is_none() {
            let script = cx.new(|cx| {
                TextareaState::new(w, cx)
                    .default_value("repeat 1\nsend PING\\r\\n\nassert PONG".to_string())
            });
            cx.subscribe(&script, |s, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) && s.joint.preview.is_some() {
                    s.joint.reset_preview();
                    cx.notify()
                }
            })
            .detach();
            let mut field = |v| practical::field(v, w, cx);
            let f = Form {
                local: field("127.0.0.1:9001"),
                remote: field("127.0.0.1:9000"),
                limit: field("65536"),
                timeout: field("1000"),
                script,
            };
            for input in [&f.local, &f.remote, &f.limit, &f.timeout] {
                cx.subscribe(input, |s, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) && s.joint.preview.take().is_some() {
                        s.joint.note.clear();
                        cx.notify()
                    }
                })
                .detach();
            }
            self.joint.form = Some(f);
        }
        self.joint
            .selected
            .retain(|id| self.tabs.iter().any(|t| t.log.entity_id() == *id));
        if page != self.joint.page {
            self.joint.selected.clear();
            self.joint.preview = None;
        }
        self.joint.page = page;
        if !self.joint.running() {
            self.joint.reset_preview()
        }
        self.tabs[self.active].opts.section = 9;
        self.zen = false;
        self.pane = Some(Pane::Tools);
        if page == 2 && self.joint.marks.is_empty() {
            self.capture_timeline(cx)
        }
        self.regions.batch(cx);
        cx.notify();
    }
    fn confirm_joint(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        match self.joint_preview(cx) {
            Ok((spec, _)) if self.joint.preview.as_ref() == Some(&spec) => {
                if let Err(msg) = self.start_joint(spec, w, cx) {
                    self.joint.note = msg
                }
            }
            Ok((spec, msg)) => {
                self.joint.preview = Some(spec);
                self.joint.note = msg
            }
            Err(e) => {
                self.joint.preview = None;
                self.joint.note = e
            }
        }
        cx.notify()
    }
    fn joint_bar(&self, p: Palette, cx: &Context<Self>) -> Div {
        let mut bar = row().gap_1().flex_wrap().flex_shrink_0().px_2().py_1();
        for (i, name) in ["网络", "桥接", "时间轴", "批测脚本"]
            .into_iter()
            .enumerate()
        {
            bar = bar.child(
                mark(btn(("joint-tool", i), name), self.joint.page == i, p)
                    .on_click(cx.listener(move |s, _, w, cx| s.open_joint(i, w, cx))),
            );
        }
        bar
    }
    pub(in crate::desktop::ui) fn joint_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let h = &self.joint;
        let f = h.form.as_ref().unwrap();
        let results = h.page == 3 && h.results_view;
        let checking = h.page == 3 && matches!(h.preview, Some(Preview::Tests(..)));
        let mut body = list(if results {
            "batch-results"
        } else if checking {
            "batch-preview"
        } else {
            [
                "network-config",
                "forward-config",
                "time-list",
                "batch-config",
            ][h.page]
        });
        let active = h.running();
        if active {
            body = body.child(
                btn(
                    "joint-stop",
                    if h.batch {
                        "停止整批"
                    } else {
                        "停止桥接"
                    },
                )
                .text_color(p.bad)
                .on_click(cx.listener(|s, _, _, cx| s.stop_joint(cx))),
            );
        }
        if h.page == 0 && active {
            body = body.child(hint("结束当前联调任务后可新建网络会话", p));
        } else if h.page == 0 {
            let mut modes = row().gap_1().flex_wrap();
            for (i, name) in ["TCP 客户端", "TCP 服务端", "UDP"].into_iter().enumerate() {
                modes = modes.child(mark(btn(("net-mode", i), name), h.mode == i, p).on_click(
                    cx.listener(move |s, _, _, cx| {
                        let h = &mut s.joint;
                        h.mode = i;
                        h.reset_preview();
                        cx.notify()
                    }),
                ));
            }
            body = body.child(modes);
            if h.mode != 0 {
                body = body.child(input("本地", &f.local))
            }
            if h.mode != 1 {
                body = body.child(input("对端", &f.remote))
            }
            body = body.child(hint(
                [
                    "新建一路 TCP 连接。请填写 IP 和端口。",
                    "单连接监听。127.0.0.1 仅限本机，其他绑定可能对外开放。",
                    "指定本地和固定对端，端口须配对。每个数据报 1–8192 B。",
                ][h.mode],
                p,
            ));
        } else if h.page == 2 {
            body = self.timeline_panel(body, p, cx);
        } else if (results || checking) && !active {
            body = body.child(
                btn("batch-back", "返回编辑脚本")
                    .disabled(h.exporting)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.joint.reset_preview();
                        s.joint.results_view = false;
                        cx.notify()
                    })),
            );
        } else if !active {
            if h.page == 3 && !h.reports.is_empty() {
                body = body.child(btn("last-results", "查看上次结果").on_click(cx.listener(
                    |s, _, _, cx| {
                        s.joint.reset_preview();
                        s.joint.results_view = true;
                        cx.notify()
                    },
                )));
            }
            body = body.child(group(
                if h.page == 1 {
                    "依次选择来源和目标"
                } else {
                    "选择测试会话"
                },
                p,
            ));
            for (i, t) in self.tabs.iter().enumerate() {
                let id = t.log.entity_id();
                let picked = h.selected.iter().position(|v| *v == id);
                let ready =
                    t.log.read(cx).sim().connected && t.serial.link.is_some() && !t.serial.stopping;
                let title = format!(
                    "{}{}{}",
                    picked.map_or(String::new(), |k| format!("{} · ", k + 1)),
                    t.target(),
                    if ready { "" } else { " · 不可用" }
                );
                body = body.child(
                    mark(btn(("joint-target", i), title), picked.is_some(), p)
                        .disabled(!ready && picked.is_none())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let h = &mut s.joint;
                            h.reset_preview();
                            if let Some(k) = h.selected.iter().position(|v| *v == id) {
                                h.selected.remove(k);
                            } else if h.page == 1 && h.selected.len() >= 2 {
                                h.note = "请先取消已选端点".into()
                            } else {
                                h.selected.push(id)
                            }
                            cx.notify()
                        })),
                );
            }
            if h.page == 1 {
                body = body
                    .child(
                        row()
                            .gap_1()
                            .child(mark(btn("one-way", "单向 →"), !h.duplex, p).on_click(
                                cx.listener(|s, _, _, cx| {
                                    s.joint.duplex = false;
                                    s.joint.reset_preview();
                                    cx.notify()
                                }),
                            ))
                            .child(mark(btn("two-way", "双向 ↔"), h.duplex, p).on_click(
                                cx.listener(|s, _, _, cx| {
                                    s.joint.duplex = true;
                                    s.joint.reset_preview();
                                    cx.notify()
                                }),
                            )),
                    )
                    .child(input("每向 B", &f.limit))
                    .child(hint(
                        "只转新 RX。两端锁定其他发送。禁止接入回显环路，达到限额、积压或断线即停。",
                        p,
                    ));
            } else {
                let guide = "let 参数、repeat 轮数、wait 毫秒、send 报文、assert 应答。分支用 if 应答 => 命中去向 => 超时去向。";
                body = body
                    .child(input("超时 ms", &f.timeout))
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(Textarea::new(&f.script).h(unit(124.))),
                    )
                    .child(hint(guide, p));
            }
        }
        if h.page != 2 {
            if !h.note.is_empty() {
                body = body.child(hint(h.note.clone(), p))
            }
            if !active && !results && !h.exporting {
                let title = match h.preview {
                    None => "检查并预览",
                    Some(Preview::Socket(_)) => "确认新建网络会话",
                    Some(Preview::Forward(..)) => "确认启动桥接",
                    Some(Preview::Tests(..)) => "确认批量发送",
                };
                body = body.child(
                    widgets::action("joint-go")
                        .small()
                        .label(title)
                        .on_click(cx.listener(|s, _, w, cx| s.confirm_joint(w, cx))),
                );
            }
        }
        if h.page == 1 && h.route.is_some() {
            for t in &self.tabs {
                if let Some(r) = &t.relay {
                    body = body.child(hint(
                        format!(
                            "{} · 接纳 {} B · 已写 {} B",
                            t.target(),
                            r.accepted,
                            r.delivered
                        ),
                        p,
                    ));
                }
            }
        }
        if results {
            body = body.child(group("测试结果", p));
            for r in &h.reports {
                body = body.child(hint(
                    format!(
                        "{} · {}\n写入 {} · 匹配 {} · 超时 {} · P95 {}",
                        r.name,
                        r.outcome,
                        r.writes,
                        r.matches,
                        r.timeouts,
                        r.percentiles_ms
                            .map_or_else(|| "—".into(), |p| format!("{:.2} ms", p[1]))
                    ),
                    p,
                ));
                if let Some(v) = r.steps.last() {
                    body = body.child(hint(
                        format!("第 {} 轮 · 步骤 {} · {}", v.round, v.step, v.outcome),
                        p,
                    ))
                }
            }
            if !h.batch {
                body = body.child(
                    btn("export-tests", "导出逐步报告 JSON")
                        .disabled(h.exporting)
                        .on_click(cx.listener(|s, _, _, cx| s.export_joint(cx))),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .child(self.joint_bar(p, cx))
            .child(body)
    }
    fn export_joint(&mut self, cx: &mut Context<Self>) {
        if self.joint.batch || self.joint.exporting {
            return;
        }
        let data = match serde_json::to_vec_pretty(&self.joint.reports) {
            Ok(b) => b,
            Err(e) => {
                self.joint.note = e.to_string();
                cx.notify();
                return;
            }
        };
        self.joint.exporting = true;
        cx.notify();
        let pick = cx.prompt_for_new_path(std::path::Path::new("."), Some("xserial-test.json"));
        cx.spawn(async move |weak, cx| {
            let msg = match pick.await {
                Ok(Ok(Some(mut path))) => {
                    cx.background_spawn(async move {
                        use std::io::Write;
                        if path.extension().is_none() {
                            path.set_extension("json");
                        }
                        let write = || -> std::io::Result<()> {
                            let mut tmp = tempfile::NamedTempFile::new_in(
                                path.parent().ok_or(std::io::ErrorKind::InvalidInput)?,
                            )?;
                            tmp.write_all(&data)?;
                            tmp.as_file().sync_all()?;
                            tmp.persist_noclobber(&path).map_err(|e| e.error)?;
                            Ok(())
                        };
                        write().map_or_else(
                            |e| format!("报告未保存 · {e}"),
                            |_| "已保存逐步测试报告".into(),
                        )
                    })
                    .await
                }
                Ok(Ok(None)) => "已取消保存".into(),
                _ => "无法打开保存窗口".into(),
            };
            let _ = weak.update(cx, |s, cx| {
                s.joint.exporting = false;
                s.joint.note = msg;
                cx.notify()
            });
        })
        .detach();
    }

    fn capture_timeline(&mut self, cx: &App) {
        let mut rows = vec![];
        for t in &self.tabs {
            let log = t.log.read(cx);
            let doc = &log.doc;
            for i in doc.lines().saturating_sub(128)..doc.lines() {
                let (ms, tx) = log.sim().row_stamp(i);
                let from = doc.start(i);
                let end = doc.start(i + 1);
                rows.push(joint::Row {
                    log: t.log.entity_id(),
                    generation: log.generation,
                    i,
                    name: t.target(),
                    ms,
                    tx,
                    bytes: doc.slice(from..end).into_owned(),
                });
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.ms));
        self.joint.timeline = rows;
        self.joint.marks.clear();
        self.joint.offset = 0;
        self.joint.diff_page = 0;
    }
    fn timeline_jump(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(r) = self.joint.timeline.get(k) else {
            return;
        };
        let i = r.i;
        let Some(index) = self.tabs.iter().position(|t| t.log.entity_id() == r.log) else {
            self.joint.note = "原会话已关闭".into();
            cx.notify();
            return;
        };
        let log = self.tabs[index].log.clone();
        let l = log.read(cx);
        if l.generation != r.generation
            || l.doc.lines() <= i
            || l.sim().row_stamp(i) != (r.ms, r.tx)
            || l.doc.slice(l.doc.start(i)..l.doc.start(i + 1)).as_ref() != r.bytes
        {
            self.joint.note = "记录已变化，请重新抓取时间轴".into();
            cx.notify();
            return;
        }
        if l.mode != Mode::Hex && l.visible(i).is_none() {
            self.joint.note = "该记录被过滤隐藏".into();
            cx.notify();
            return;
        }
        self.activate_tab(index);
        self.tabs[index].opts.section = 9;
        log.update(cx, |l, cx| {
            l.freeze();
            l.analysis_mut().selected = Some(i);
            l.found = Some(i);
            let pos = l.doc.start(i);
            if l.mode == Mode::Hex {
                l.selection.start(pos, false);
                l.selection.end = l.doc.start(i + 1);
                l.selection.dragging = false;
                l.jump(pos / l.hex_stride(), cx)
            } else {
                l.seek(pos, cx)
            }
            cx.notify()
        });
        self.regions.batch(cx);
        cx.notify()
    }
    fn timeline_panel(
        &self,
        mut body: Stateful<Div>,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let h = &self.joint;
        body = body
            .child(
                row()
                    .gap_1()
                    .child(
                        btn("capture-rows", "刷新快照").on_click(cx.listener(|s, _, _, cx| {
                            s.capture_timeline(cx);
                            s.joint.note.clear();
                            cx.notify()
                        })),
                    )
                    .child(format!("{} 条 · 最新在前", h.timeline.len())),
            )
            .child(hint(
                "每路取最近 128 条日志，选两行比较。模拟时钟与真实时钟可能不同。",
                p,
            ));
        if !h.note.is_empty() {
            body = body.child(hint(h.note.clone(), p))
        }
        if let [a, b] = h.marks.as_slice() {
            let a = &h.timeline[*a];
            let b = &h.timeline[*b];
            let diff = joint::differences(&a.bytes, &b.bytes);
            body = body.child(group("A / B 比较", p)).child(hint(
                format!(
                    "{} #{} / {} #{} · Δt {:+} ms\n{} B / {} B · {} 处差异",
                    a.name,
                    a.i + 1,
                    b.name,
                    b.i + 1,
                    b.ms as i128 - a.ms as i128,
                    a.bytes.len(),
                    b.bytes.len(),
                    diff.len()
                ),
                p,
            ));
            let byte = |v: Option<&u8>| v.map_or_else(|| "—".into(), |b| format!("{b:02X}"));
            for &i in diff.iter().skip(h.diff_page).take(8) {
                body = body.child(
                    mono(format!(
                        "+{i:04}     {}    {}",
                        byte(a.bytes.get(i)),
                        byte(b.bytes.get(i))
                    ))
                    .flex_shrink_0(),
                );
            }
            if diff.len() > 8 {
                body = body.child(
                    row()
                        .gap_1()
                        .child(
                            btn("up-diff", "前 8 处")
                                .disabled(h.diff_page == 0)
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.joint.diff_page = s.joint.diff_page.saturating_sub(8);
                                    cx.notify()
                                })),
                        )
                        .child(
                            btn("down-diff", "后 8 处")
                                .disabled(h.diff_page + 8 >= diff.len())
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.joint.diff_page += 8;
                                    cx.notify()
                                })),
                        ),
                );
            }
        }
        body = body.child(
            row()
                .gap_1()
                .child(
                    btn("time-new", "较新")
                        .disabled(h.offset == 0)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.joint.offset = s.joint.offset.saturating_sub(20);
                            cx.notify()
                        })),
                )
                .child(
                    btn("time-old", "较早")
                        .disabled(h.offset + 20 >= h.timeline.len())
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.joint.offset += 20;
                            cx.notify()
                        })),
                ),
        );
        for (k, r) in h.timeline.iter().enumerate().skip(h.offset).take(20) {
            let selected = h.marks.iter().position(|n| *n == k);
            let prefix = match selected {
                Some(0) => "A ",
                Some(_) => "B ",
                _ => "",
            };
            let name = format!(
                "{prefix}{} {} {}",
                simulation::clock_text(r.ms),
                r.name,
                if r.tx { "TX" } else { "RX" }
            );
            body = body
                .child(
                    row()
                        .gap_1()
                        .child(
                            mark(btn(("choose-record", k), name), selected.is_some(), p).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    let h = &mut s.joint;
                                    h.diff_page = 0;
                                    if let Some(i) = h.marks.iter().position(|i| *i == k) {
                                        h.marks.remove(i);
                                    } else {
                                        if h.marks.len() == 2 {
                                            h.marks.remove(0);
                                        }
                                        h.marks.push(k);
                                    }
                                    cx.notify()
                                }),
                            ),
                        )
                        .child(
                            btn(("jump-record", k), "定位")
                                .on_click(cx.listener(move |s, _, _, cx| s.timeline_jump(k, cx))),
                        ),
                )
                .child(hint(
                    format!(
                        "#{} · {} B · {}",
                        r.i + 1,
                        r.bytes.len(),
                        hexstr(&r.bytes[..r.bytes.len().min(8)])
                    ),
                    p,
                ));
        }
        body
    }
}

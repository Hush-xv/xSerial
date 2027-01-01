//! Extra tool pages are instantiated only when the operator opens one.
use super::*;
mod lab;
use crate::desktop::workbench::{Protocol, Workspace};
use serial_core::numeric::{Mapping, binary::Decoder};

#[derive(PartialEq)]
struct Snapshot {
    reply: bool,
    script: String,
    vars: String,
    params: [String; 4],
    codec: u8,
    target: String,
    connected: Option<Instant>,
}
pub(in crate::desktop) struct ToolsForm {
    lab: lab::Form,
    reply: bool,
    scripts: [Entity<TextareaState>; 2],
    vars: Entity<InputState>,
    params: [Entity<InputState>; 4],
    preview: Option<(Snapshot, String)>,
    help: bool,
    header: Entity<InputState>,
    length: Entity<InputState>,
    fields: Entity<TextareaState>,
    check: usize,
    big: bool,
    start: Entity<InputState>,
    framing: usize,
    clock_mode: usize,
    clock_spec: Entity<InputState>,
    binary_note: String,
    remove: bool,
}
impl ToolsForm {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Console>) -> Self {
        let scripts = [r"PING\r\n => PONG", r"PING => PONG\r\n"]
            .map(|s| cx.new(|cx| TextareaState::new(w, cx).default_value(s.to_string())));
        for field in &scripts {
            cx.subscribe(field, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
        }
        let lab = lab::Form::new(w, cx);
        let (vars, params, header, length, start, clock_spec) = {
            let mut make = |v: &str| practical::field(v, w, cx);
            (
                make(""),
                ["50", "1", "1000", "0"].map(&mut make),
                make("AA 55"),
                make("2 u8 +5"),
                make("0"),
                make(""),
            )
        };
        let fields = cx.new(|cx| {
            TextareaState::new(w, cx).default_value(
                "VBUS 3 u16le 0.001 V\nIBUS 5 i16le 0.001 A\nTEMP 7 i16le 0.1 °C".to_string(),
            )
        });
        for inp in [&header, &length, &start, &clock_spec] {
            cx.subscribe(inp, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
        }
        cx.subscribe(&fields, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        Self {
            lab,
            reply: false,
            scripts,
            vars,
            params,
            preview: None,
            help: false,
            header,
            length,
            start,
            clock_spec,
            fields,
            check: 1,
            big: false,
            framing: 0,
            clock_mode: 0,
            binary_note: String::new(),
            remove: false,
        }
    }
    fn apply_protocol(&mut self, proto: Protocol, w: &mut Window, cx: &mut Context<Console>) {
        self.header
            .update(cx, |v, cx| v.set_value(proto.header, w, cx));
        self.length
            .update(cx, |v, cx| v.set_value(proto.length, w, cx));
        self.fields
            .update(cx, |v, cx| v.set_value(proto.fields, w, cx));
        self.start
            .update(cx, |v, cx| v.set_value(proto.start, w, cx));
        self.clock_spec
            .update(cx, |v, cx| v.set_value(proto.clock_spec, w, cx));
        self.check = proto.check;
        self.big = proto.big;
        self.framing = proto.framing;
        self.clock_mode = proto.clock_mode;
        self.binary_note.clear();
    }
    fn snapshot(&self, t: &Tab, cx: &App) -> Snapshot {
        Snapshot {
            reply: self.reply,
            script: self.scripts[self.reply as usize]
                .read(cx)
                .value()
                .to_string(),
            vars: self.vars.read(cx).value().to_string(),
            params: self
                .params
                .each_ref()
                .map(|v| v.read(cx).value().to_string()),
            codec: t.serial.cfg.codec,
            target: t.target(),
            connected: t.log.read(cx).sim().connected_at,
        }
    }
    fn protocol(&self, cx: &App) -> Protocol {
        Protocol {
            header: self.header.read(cx).value().to_string(),
            length: self.length.read(cx).value().to_string(),
            fields: self.fields.read(cx).value().to_string(),
            check: self.check,
            big: self.big,
            start: self.start.read(cx).value().to_string(),
            framing: self.framing,
            clock_mode: self.clock_mode,
            clock_spec: self.clock_spec.read(cx).value().to_string(),
        }
    }
    fn binary(&self, cx: &App) -> Result<(Decoder, Vec<Mapping>), String> {
        self.protocol(cx).parse()
    }
}
fn hint(text: impl Into<SharedString>, p: Palette) -> Div {
    div()
        .text_color(p.sub)
        .whitespace_normal()
        .w_full()
        .flex_shrink_0()
        .text_size(px(12.))
        .child(text.into())
}
impl Console {
    pub(in crate::desktop) fn stop_rules(&mut self, cx: &mut Context<Self>) {
        let t = &mut self.tabs[self.active];
        t.automation.stop(if t.serial.pending.is_some() {
            "已停止后续发送 · 已提交的写入仍会完成"
        } else {
            "已手动停止"
        });
        self.regions.automation_changed(true, cx);
        cx.notify()
    }
    fn arm(&mut self, cx: &mut Context<Self>) {
        let wake = self.loop_wake.clone();
        let t = &mut self.tabs[self.active];
        if t.automation.active() {
            return;
        }
        let f = t.tools_form.as_ref().unwrap();
        if f.scripts[f.reply as usize].read(cx).is_composing() {
            return;
        }
        let snapshot = f.snapshot(t, cx);
        let confirmed = f.preview.as_ref().is_some_and(|(v, _)| *v == snapshot);
        let result = (|| {
            let plan = automation::Plan::parse(
                snapshot.reply,
                &snapshot.script,
                &snapshot.vars,
                snapshot.params.each_ref().map(String::as_str),
                snapshot.codec,
            )?;
            if !confirmed {
                let bytes = plan.preview()?;
                let preview = format!(
                    "首条示例 · {} B\n{}{}",
                    bytes.len(),
                    hexstr(&bytes[..bytes.len().min(48)]),
                    if bytes.len() > 48 { " …" } else { "" }
                );
                t.tools_form.as_mut().unwrap().preview = Some((snapshot, preview));
                t.automation.note.clear();
                t.automation.stats = Default::default();
                return Ok(());
            }
            if !t.ready_for_task(cx)
                || t.serial.link.is_none()
                || t.timer.is_some()
                || t.pending.is_some()
                || t.opts.closing
            {
                return Err("请连接端口并停止其他发送任务".to_string());
            }
            t.tools_form.as_mut().unwrap().preview = None;
            t.automation.start(plan, wake.clone())?;
            wake.notify();
            Ok(())
        })();
        if t.automation.active() {
            self.regions.automation_changed(true, cx);
        }
        if let Err(e) = result {
            t.automation.note = e;
            t.tools_form.as_mut().unwrap().preview = None
        }
        cx.notify()
    }
    pub(in crate::desktop::ui) fn automation_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let t = self.tab();
        let f = t.tools_form.as_ref().unwrap();
        let active = t.automation.active();
        let mut content = list("rules-editor");
        let mut bar = row().gap_1();
        for (i, title) in ["智能序列", "自动应答"].into_iter().enumerate() {
            bar = bar.child(
                mark(btn(("rule-mode", i), title), f.reply == (i == 1), p)
                    .disabled(active)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let t = &mut s.tabs[s.active];
                        if t.automation.active() {
                            return;
                        }
                        let f = t.tools_form.as_mut().unwrap();
                        f.reply = i == 1;
                        f.preview = None;
                        t.automation.note.clear();
                        t.automation.stats = Default::default();
                        cx.notify()
                    })),
            )
        }
        let ready = t.ready(cx)
            && t.serial.link.is_some()
            && t.timer.is_none()
            && t.pending.is_none()
            && !t.opts.closing;
        let preview = f
            .preview
            .as_ref()
            .filter(|(v, _)| !active && *v == f.snapshot(t, cx));
        let mut status = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .px_3()
            .py_2()
            .gap_1()
            .text_size(px(13.))
            .child(
                row()
                    .gap_2()
                    .child(div().min_w_0().flex_1().truncate().child(t.target()))
                    .child(if active {
                        btn("stop-auto", "停止自动化")
                            .text_color(p.bad)
                            .on_click(cx.listener(|s, _, _, cx| s.stop_rules(cx)))
                    } else {
                        widgets::action("start-auto")
                            .small()
                            .label(if preview.is_none() {
                                "检查并预览"
                            } else if f.reply {
                                "确认监听"
                            } else {
                                "确认发送"
                            })
                            .disabled(preview.is_some() && !ready)
                            .on_click(cx.listener(|s, _, _, cx| s.arm(cx)))
                    }),
            );
        if !t.automation.note.is_empty() {
            status = status.child(div().whitespace_normal().child(t.automation.note.clone()))
        }
        if let Some((_, bytes)) = preview {
            status = status
                .child(mono(bytes.clone()).whitespace_normal().text_size(px(12.)))
                .child(hint(
                    if !ready {
                        "请连接端口并停止其他发送任务"
                    } else if f.reply {
                        "匹配后自动发送，达到次数上限即停止"
                    } else {
                        "请核对目标和全部步骤，重试会重复写入"
                    },
                    p,
                ));
        }
        let stats = &t.automation.stats;
        if active || stats.writes > 0 {
            status = status.child(mono(format!(
                "写入 {}  匹配 {}  超时 {}",
                stats.writes, stats.matches, stats.timeouts
            )));
            if !f.reply && stats.matches == 0 && stats.timeouts > 0 {
                status = status.child(hint("响应成功率 0% · 暂无有效计时", p));
            }
            if !f.reply && stats.matches > 0 {
                let [a, b, c] = stats.p;
                let rate = 100. * stats.matches as f64 / (stats.matches + stats.timeouts) as f64;
                status = status
                    .child(hint(format!("响应成功率 {rate:.1}% · 写入回执至匹配"), p))
                    .child(
                        mono(format!("P50 {a:.2}   P95 {b:.2}   P99 {c:.2} ms"))
                            .whitespace_normal()
                            .text_size(px(12.)),
                    )
            }
        }
        content = content.child(bar).child(hint(
            if f.reply {
                "每行一条 · 接收条件 => 回复内容"
            } else {
                "每行一步 · 发送内容 => 等待条件"
            },
            p,
        ));
        if active {
            content = content
                .child(
                    mono(f.scripts[f.reply as usize].read(cx).value().to_string())
                        .whitespace_normal(),
                )
                .child(hint("运行中锁定当前配置，切换会话后仍执行。断开即停。", p))
        } else {
            content = content
                .child(
                    div()
                        .flex_shrink_0()
                        .child(Textarea::new(&f.scripts[f.reply as usize]).h(unit(88.))),
                )
                .child(input("变量", &f.vars))
                .child(
                    row()
                        .gap_2()
                        .child(input("延迟 ms", &f.params[0]).flex_1())
                        .child(input(if f.reply { "上限" } else { "轮数" }, &f.params[1]).flex_1()),
                )
                .when(!f.reply, |v| {
                    v.child(
                        row()
                            .gap_2()
                            .child(input("超时 ms", &f.params[2]).flex_1())
                            .child(input("重试", &f.params[3]).flex_1()),
                    )
                })
                .child(hint(
                    if f.reply {
                        "按顺序取首条命中。应答期间不再触发，最小延迟 10 ms。"
                    } else {
                        "可省略等待条件。超时默认停止，重试沿用原字节。"
                    },
                    p,
                ))
        }
        content = content.child(
            btn(
                "rules-help",
                if f.help {
                    "收起格式帮助"
                } else {
                    "格式与示例"
                },
            )
            .on_click(cx.listener(|s, _, _, cx| {
                s.tabs[s.active].tools_form.as_mut().unwrap().help ^= true;
                cx.notify()
            })),
        );
        if f.help {
            for text in [
                r"文本按会话编码，换行写 \r\n。二进制用 hex:AA 55。",
                "匹配用文本、hex:AA ??、re:正则 或 glob:OK*。",
                "序列可追加 => 成功去向 => 超时去向，填步骤号、next、ok 或 fail。",
                r"GET\r\n => OK => next => fail",
                "变量示例 id=01;cmd=02。内置 {seq}、{ms}、{rand}。",
                "hex:AA {id} {len8:3:5} {cmd} {seq} {crc16:0}",
                "字节从 0 计，范围左闭右开。支持 len16、crc32、sum8、xor8。多字节默认小端，加 be 切换。",
                "每次最多 10000 次写入。仅对允许重复执行的命令开启重试。",
            ] {
                content = content.child(hint(text, p));
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(status)
            .child(content)
    }

    fn start_binary(&mut self, cx: &mut Context<Self>) {
        let f = self.tab().tools_form.as_ref().unwrap();
        if f.fields.read(cx).is_composing() {
            return;
        }
        let result = match f.binary(cx) {
            Ok((decoder, fields)) => {
                let chart = f.lab.chart.clone();
                self.watch_change(cx, |a| {
                    a.observe_binary(decoder, fields);
                    if !a.binary_ids.is_empty()
                        && let Some(chart) = chart
                    {
                        chart.restore(a);
                    }
                });
                self.log().read(cx).sim().watch.message.clone()
            }
            Err(e) => e,
        };
        self.tabs[self.active]
            .tools_form
            .as_mut()
            .unwrap()
            .binary_note = result;
        cx.notify()
    }
    pub(in crate::desktop::ui) fn protocol_panel(&self, p: Palette, cx: &Context<Self>) -> Div {
        let t = self.tab();
        let f = t.tools_form.as_ref().unwrap();
        let a = &t.log.read(cx).sim().watch;
        let mut panel = list("binary-protocol").child(
            row()
                .gap_2()
                .child(mono(t.target()).flex_1().truncate())
                .child("RX · 二进制"),
        );
        if a.binary_ids.is_empty() {
            let live_check = f.binary(cx);
            let live_ok = live_check.is_ok();
            panel = panel
                .when(!f.binary_note.is_empty(), |v| {
                    v.child(
                        div()
                            .whitespace_normal()
                            .text_color(p.bad)
                            .child(f.binary_note.clone()),
                    )
                })
                .child(
                    widgets::action("binary-go")
                        .small()
                        .label("开始解析并添加曲线")
                        .disabled(!live_ok)
                        .on_click(cx.listener(|s, _, _, cx| s.start_binary(cx))),
                )
                .child(match &live_check {
                    Ok((_, maps)) => div()
                        .text_size(px(12.))
                        .text_color(p.good)
                        .child(format!("配置有效 · 将创建 {} 个曲线通道", maps.len())),
                    Err(err) => div()
                        .text_size(px(12.))
                        .text_color(p.bad)
                        .whitespace_normal()
                        .child(err.clone()),
                })
                .child(
                    row()
                        .gap_1()
                        .flex_wrap()
                        .child(div().text_size(px(12.)).text_color(p.sub).child("模板"))
                        .child(
                            btn("proto-tpl-std", "标准帧")
                                .tooltip("AA 55 帧头 + 长度字节 + CRC16/MODBUS")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.tabs[s.active]
                                        .tools_form
                                        .as_mut()
                                        .unwrap()
                                        .apply_protocol(Protocol::example(0), w, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            btn("proto-tpl-cobs", "COBS·1kHz")
                                .tooltip("COBS 脱帧 + CRC16/CCITT + 1 kHz 固定时钟 + 零偏校准")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.tabs[s.active]
                                        .tools_form
                                        .as_mut()
                                        .unwrap()
                                        .apply_protocol(Protocol::example(4), w, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            btn("proto-tpl-slip", "SLIP·计数器")
                                .tooltip("SLIP 脱帧 + 帧内 32 位硬件微秒计数器 + CRC8")
                                .on_click(cx.listener(|s, _, w, cx| {
                                    s.tabs[s.active]
                                        .tools_form
                                        .as_mut()
                                        .unwrap()
                                        .apply_protocol(Protocol::example(5), w, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .child(group("帧结构", p))
                .child(
                    row()
                        .gap_1()
                        .child("脱帧方式")
                        .child(spacer())
                        .child(choices(
                            self.log(),
                            btn(
                                "binary-framing",
                                serial_core::numeric::binary::Framing::NAMES[f.framing],
                            ),
                            serial_core::numeric::binary::Framing::NAMES
                                .map(String::from)
                                .to_vec(),
                            f.framing,
                            cx,
                            |s, i, _, cx| {
                                s.tabs[s.active].tools_form.as_mut().unwrap().framing = i;
                                cx.notify()
                            },
                        )),
                )
                .child(input("帧头 HEX", &f.header))
                .child(input("长度", &f.length))
                .child(hint(
                    "填写总字节数，或 偏移 类型 修正值。例 2 u8 +5 表示第 3 字节加 5。",
                    p,
                ))
                .child(
                    row()
                        .gap_1()
                        .child("帧尾校验")
                        .child(spacer())
                        .child(choices(
                            self.log(),
                            btn("binary-sum", checksum::NAMES[f.check]),
                            checksum::NAMES.map(String::from).to_vec(),
                            f.check,
                            cx,
                            |s, i, _, cx| {
                                s.tabs[s.active].tools_form.as_mut().unwrap().check = i;
                                cx.notify()
                            },
                        )),
                )
                .when(f.check > 0, |v| {
                    v.child(
                        row()
                            .gap_1()
                            .child(input("校验起点", &f.start).flex_1())
                            .when(checksum::has_endian(f.check), |r| {
                                r.child(
                                    btn("binary-endian", if f.big { "大端" } else { "小端" })
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.tabs[s.active].tools_form.as_mut().unwrap().big ^=
                                                true;
                                            cx.notify()
                                        })),
                                )
                            }),
                    )
                })
                .child(
                    row()
                        .gap_1()
                        .child("时间轴")
                        .child(spacer())
                        .child(choices(
                            self.log(),
                            btn(
                                "binary-clock",
                                serial_core::numeric::binary::ClockMode::NAMES[f.clock_mode],
                            ),
                            serial_core::numeric::binary::ClockMode::NAMES
                                .map(String::from)
                                .to_vec(),
                            f.clock_mode,
                            cx,
                            |s, i, _, cx| {
                                s.tabs[s.active].tools_form.as_mut().unwrap().clock_mode = i;
                                cx.notify()
                            },
                        )),
                )
                .when(f.clock_mode > 0, |v| {
                    v.child(input(
                        if f.clock_mode == 1 {
                            "采样率 Hz"
                        } else {
                            "计数器规格"
                        },
                        &f.clock_spec,
                    ))
                    .child(hint(
                        if f.clock_mode == 1 {
                            "例如 1000 表示 1 kHz 固定周期展开，消除 USB 批次时间戳抖动。"
                        } else {
                            "格式：偏移 类型 [微秒/计数]，如 9 u32le 1；自动展开 16/32 位回绕，复位自动切段。"
                        },
                        p,
                    ))
                })
                .child(group("曲线字段", p))
                .child(hint(
                    "每行填 名称 偏移 类型 [倍率] [零偏] [单位]。偏移从帧头 0 开始，零偏默认 0。",
                    p,
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(Textarea::new(&f.fields).h(unit(96.))),
                )
                .child(hint(
                    "整数 u / i，浮点 f32 / f64，le 小端、be 大端。u8.2.3 从低位第 2 位取 3 位。",
                    p,
                ))
                .child(hint(
                    "只分析后续接收数据。错误帧保留原文，曲线标记断点。",
                    p,
                ));
        } else {
            panel = panel.child(
                row()
                    .gap_1()
                    .child(
                        btn(
                            "binary-trend",
                            if a.trend.open {
                                "收起曲线"
                            } else {
                                "查看曲线"
                            },
                        )
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.rate_focus.focus(w, cx);
                            s.watch_change(cx, |a| {
                                a.trend.open ^= true;
                                a.trend.reset()
                            })
                        })),
                    )
                    .child(spacer())
                    .child(
                        btn(
                            "binary-stop",
                            if f.remove {
                                "确认移除"
                            } else {
                                "移除协议"
                            },
                        )
                        .text_color(p.bad)
                        .on_click(cx.listener(|s, _, _, cx| {
                            let f = s.tabs[s.active].tools_form.as_mut().unwrap();
                            f.remove ^= true;
                            if !f.remove {
                                f.binary_note.clear();
                                s.watch_change(cx, |a| {
                                    for id in std::mem::take(&mut a.binary_ids) {
                                        a.remove(id)
                                    }
                                })
                            }
                            cx.notify()
                        })),
                    ),
            );
            if f.remove {
                panel = panel
                    .child(hint("移除本协议及对应曲线样本，保留原始日志。", p))
                    .child(
                        btn("keep-binary", "取消移除").on_click(cx.listener(|s, _, _, cx| {
                            s.tabs[s.active].tools_form.as_mut().unwrap().remove = false;
                            cx.notify()
                        })),
                    )
            }
            panel = panel.child(hint(
                format!(
                    "帧头 {} · 长度 {} · {}",
                    f.header.read(cx).value(),
                    f.length.read(cx).value(),
                    checksum::NAMES[f.check]
                ),
                p,
            ));
            if a.worker.as_ref().is_some_and(|w| w.failed) {
                panel = panel.child(
                    div()
                        .text_color(p.bad)
                        .child("观察线程已停止，移除后重新启用"),
                );
            } else if let Some((_, b)) = a
                .worker
                .as_ref()
                .and_then(|w| w.binary.as_ref())
                .filter(|(id, _)| a.binary_ids.contains(id))
            {
                panel = panel
                    .child(mono(format!(
                        "有效 {}  校验错 {}  长度错 {}",
                        b.good, b.bad_sum, b.bad_len
                    )))
                    .child(hint(
                        format!("重同步跳过 {} B · 待补齐 {} B", b.noise, b.buffered),
                        p,
                    ));
                if b.last_len > 0 {
                    panel = panel.child(group("最近完整帧", p)).child(hint(
                        format!(
                            "{} B · {}",
                            b.last_len,
                            if f.check == 0 {
                                "未启用校验"
                            } else if b.valid {
                                "校验通过"
                            } else {
                                "校验失败"
                            }
                        ),
                        p,
                    ));
                    for chunk in b.last.chunks(12) {
                        panel = panel.child(mono(hexstr(chunk)).text_size(px(12.)))
                    }
                    if b.last_len > b.last.len() {
                        panel = panel.child(hint("仅预览前 64 B", p))
                    }
                }
            } else {
                panel = panel.child(hint("等待解析结果", p))
            }
            panel = panel.child(group("最近有效值", p));
            for c in a
                .trend
                .channels
                .iter()
                .filter(|c| a.binary_ids.contains(&c.map.id))
            {
                let series = a
                    .worker
                    .as_ref()
                    .and_then(|w| w.numeric.iter().find(|x| x.0 == c.map.id))
                    .map(|p| &p.1);
                let value = series
                    .and_then(|s| s.points.back())
                    .map(|s| trend_panel::num(s.value))
                    .unwrap_or_else(|| "—".into());
                panel = panel
                    .child(
                        row()
                            .gap_1()
                            .child(mono(c.map.name.clone()).flex_1().truncate())
                            .child(
                                mono(format!("{} {}", value, c.map.unit))
                                    .max_w(relative(0.65))
                                    .truncate(),
                            ),
                    )
                    .child(hint(
                        format!(
                            "{} × {} · 无效 {} · 遗漏 {}",
                            c.map.group,
                            c.map.scale,
                            series.map_or(0, |s| s.invalid),
                            series.map_or(0, |s| s.missed)
                        ),
                        p,
                    ))
            }
        }
        div().flex().flex_col().min_h_0().flex_1().child(panel)
    }
}

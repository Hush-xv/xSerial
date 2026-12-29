use super::*;
const RATES: [u32; 13] = [
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600, 3000000, 6000000,
];
impl Console {
    pub(super) fn rail_panel(
        &mut self,
        p: Palette,
        width: f32,
        short: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let virtual_port = self.tab().serial.kind != Kind::Physical;
        let height = f32::from(w.viewport_size().height) / settings::current().scale();
        let compact = height < if virtual_port { 630. } else { 850. };
        let rates = self.region(
            Part::Rates,
            StyleRefinement::default().w_full().flex_1()
                .min_h(unit(if compact { 190. } else { 242. }))
                .max_h(unit(338.)),
            cx,
            move |s, w, cx| s.rail_rates(p, compact, w, cx).into_any_element(),
        );
        let t = self.tab();
        let label = match t.serial.kind {
            Kind::Physical => "串口设置",
            Kind::Demo => "模拟回环",
            Kind::Pair => "虚拟对连",
            Kind::Network => "网络调试",
        };
        div()
            .flex()
            .flex_col()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .relative()
            // With wallpaper the blurred layer above this base supplies the transmission.
            .bg(if theme::prism_enabled() && prism::effective(settings::optics()).wallpaper!=0 {
                p.panel
            }else{prism::panel(p.panel, 0.76)})
            .child(prism::frost(None))
            .border_r_1()
            .border_color(p.edge)
            .child(
                band(p, BAR_HEIGHT)
                    .bg(prism::panel(p.panel, 0.34))
                    .px(unit(12.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(unit(14.))
                            .child(settings::tr(label)),
                    )
                    .child(spacer())
                    .child(
                        moving_tool("fold-ports", "ChevronLeft", I::ChevronLeft, "收起串口设置 · Ctrl+B", p, cx)
                            .on_click(cx.listener(|s, _, w, cx| s.toggle_rail(w, cx))),
                    ),
            )
            .child(self.port_panel(p, short, rates, w, cx))
    }
    fn port_panel(&self, p: Palette, short: bool, rates: AnyElement, w: &Window, cx: &Context<Self>) -> Div {
        let section = |name| section_title(name, p)
            .text_size(unit(12.)).mt(unit(if short { 0. } else { 4. }));
        let label = |name: &'static str| {
            div()
                .w(px((settings::current().size() * 4. + 4.).max(56.)))
                .flex_shrink_0()
                .text_color(p.sub)
                .child(name)
        };
        let t = self.tab();
        let port = &t.serial;
        let mut list = div()
            .id("port-options")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(unit(if short { 2. } else { 4. }))
            .px(unit(12.))
            .py_2();
        if port.kind == Kind::Network { return self.network_rail(rates, p, cx); }
        if port.kind != Kind::Physical {
            let sim = t.log.read(cx).sim();
            let pair = port.kind == Kind::Pair;
            let connected = sim.connected;
            let mut info = div().id("virtual-options").min_h_0().overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(unit(8.))
                .p(unit(12.))
                .flex_1()
                .child(
                    btn("virtual-list", settings::tr("管理设备"))
                        .on_click(cx.listener(|s, _, w, cx| s.open_browser(w, cx))),
                )
                .child(
                    row()
                        .gap_2()
                        .child(led(indicator(t, p, cx)))
                        .child(mono(t.target()).font_weight(FontWeight::SEMIBOLD))
                        .child(spacer())
                        .child(if connected { settings::tr("已连接") } else { settings::tr("已断开") }),
                )
                .child(div().text_color(p.sub).child(if pair {
                    settings::tr("发送的字节由另一端接收。")
                } else {
                    settings::tr("发送内容在本会话原样返回。")
                }));
            for (key, value) in [
                (
                    settings::tr("数据源"),
                    if pair {
                        format!("VIRT{}", 3 - t.port)
                    } else {
                        settings::tr("本地回环").into()
                    },
                ),
                (settings::tr("日志行数"), count(sim.row_count())),
                ("待显示", format!("{} B", count(sim.paused_bytes))),
            ] {
                info = info.child(
                    row()
                        .child(div().text_color(p.sub).child(key))
                        .child(spacer())
                        .child(mono(value)),
                )
            }
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(info.child(rates))
                .child(
                    div()
                        .px(unit(12.))
                        .text_size(px(12.))
                        .text_color(p.sub)
                        .child(if pair {
                            settings::tr("断开后请新建虚拟对连。")
                        } else {
                            settings::tr("离线模拟，不访问真实串口。")
                        }),
                )
                .child(
                    div().p_3().child(
                        crate::desktop::ui::widgets::action("offline-link")
                            .w_full()
                            .h_9()
                            .label(if port.stopping {
                                settings::tr("正在断开…")
                            } else if connected {
                                settings::tr("断开连接")
                            } else if pair {
                                settings::tr("已断开")
                            } else {
                                settings::tr("重新连接")
                            })
                            .disabled(port.stopping || (pair && !connected))
                            .on_click(cx.listener(|s, _, _, cx| s.connection(cx))),
                    ),
                );
        }
        let busy = port.link.is_some();
        let cfg = port.options(cx);
        let present = port.selected.as_ref().is_some_and(|d| self.unique_device(d));
        let idle = !port.bound && !busy && matches!(port.notice.as_str(), "" | "已断开");
        let selected = port.selected.as_ref().filter(|_| present || !idle);
        use ports::Discovery;
        let failed = matches!(self.discovery, Discovery::Failed(_));
        let (placeholder, summary) = match &self.discovery {
            Discovery::Pending => ("正在查找…", "正在查找串口…".to_owned()),
            Discovery::Failed(error) => ("枚举失败", error.clone()),
            Discovery::Ready if self.devices.is_empty() => {
                (settings::tr("请选择串口"), "未发现串口 · 接入设备后自动刷新".to_owned())
            }
            Discovery::Ready => (
                settings::tr("请选择串口"),
                format!("发现 {} 个串口 · 自动刷新", self.devices.len()),
            ),
        };
        list = list
            .child(
                row()
                    .child(div().text_color(p.sub).child(settings::tr("串口设备")))
                    .child(
                        btn("manage-ports", settings::tr("管理"))
                            .on_click(cx.listener(|s, _, w, cx| s.open_browser(w, cx))),
                    )
                    .child(spacer())
                    .child(
                        btn(
                            "favorite-device",
                            if selected
                                .as_ref()
                                .is_some_and(|d| self.prefs.borrow().starred(d))
                            {
                                "★"
                            } else {
                                "☆"
                            },
                        )
                        .tooltip("收藏或取消收藏 · 收藏优先，其次最近使用")
                        .disabled(!present || self.prefs.borrow().locked)
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(d) = &s.tab().serial.selected
                                && s.unique_device(d)
                            {
                                s.prefs.borrow_mut().toggle_star(d);
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        moving_tool("rescan", "RefreshIcon", I::RefreshCw, "立即刷新串口列表 · 插拔时自动刷新", p, cx)
                            .on_click(cx.listener(|s, _, _, cx| s.scan(cx))),
                    ),
            )
            .child(
                Button::new("device")
                    .small()
                    .w_full()
                    .h(unit(30.))
                    .label(
                        selected
                            .as_ref()
                            .map_or_else(|| placeholder.to_owned(), |d| format!("COM{}", d.number)),
                    )
                    .icon(icon(I::ChevronDown))
                    .tooltip("查看设备与会话，不自动打开串口")
                    .on_click(cx.listener(|s, _, w, cx| s.open_browser(w, cx))),
            )
            .when(!short || failed, |d| {
                d.child(
                    div()
                        .text_color(if failed { p.bad } else { p.sub })
                        .text_size(px(12.))
                        .child(summary),
                )
            });
        if let Some(dev) = selected {
            let identity = dev.identity();
            list = list
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(if present { p.ink } else { p.bad })
                        .child(dev.name.clone()),
                )
                .child(
                    div()
                        .id("dev-id")
                        .overflow_x_scroll()
                        .child(mono(identity).text_color(p.sub).text_size(unit(12.)).whitespace_nowrap()),
                );
            if !present && self.devices.contains(dev) {
                list = list.child(div().text_color(p.bad).child("设备身份冲突，请重新选择"));
            } else if !present {
                list = list.child(div().text_color(p.bad).child(if failed {
                    "无法确认设备状态"
                } else {
                    if port.bound && port.reconnect.is_none() {
                        "已绑定设备离线 · 接入后手动连接"
                    } else {
                        "设备离线 · 等待重新接入"
                    }
                }))
            }
        }
        list = list.child(section(settings::tr("通信参数"))).child(
            row().h(unit(30.)).flex_shrink_0().child(label(settings::tr("波特率"))).child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(unit(30.))
                    .child(parameter(
                        self.log(),
                        Button::new("baud-list")
                            .small()
                            .h(unit(30.))
                            .w_full()
                            .label("")
                            .when(
                                !busy && port.baud.read(cx).focus_handle(cx).is_focused(w),
                                |b| b.border_color(p.blue),
                            )
                            .accessibility_label("常用波特率")
                            .tooltip("选择常用波特率")
                            .disabled(busy),
                        RATES.iter().map(u32::to_string).collect(),
                        RATES
                            .iter()
                            .position(|n| *n == cfg.baud)
                            .unwrap_or(usize::MAX),
                        cx,
                        |s, i, w, cx| {
                            if s.tab().serial.link.is_none() {
                                s.tab()
                                    .serial
                                    .baud
                                    .update(cx, |v, cx| v.set_value(RATES[i].to_string(), w, cx))
                            }
                        },
                    ))
                    // Keep the same frame and caret as the other selectors. Only the value is editable.
                    .child(
                        div()
                            .absolute()
                            .left(px(1.))
                            .right(unit(28.))
                            .top(px(1.))
                            .bottom(px(1.))
                            .occlude()
                            .child(
                                widgets::input(&port.baud)
                                    .small()
                                    .appearance(false)
                                    .h_full()
                                    .disabled(busy),
                            ),
                    ),
            ),
        );
        for (id, name, values, idx) in [
            ("bits", settings::tr("数据位"), &["5", "6", "7", "8"][..], cfg.bits - 5),
            ("stop", settings::tr("停止位"), &["1", "2"], cfg.stops - 1),
            (
                "parity",
                settings::tr("校验位"),
                &["无", "奇 O", "偶 E", "标记 M", "空格 S"],
                cfg.parity,
            ),
            ("flow", settings::tr("流控"), &["无", "RTS/CTS", "XON/XOFF"], cfg.flow),
            ("dtr", "DTR", &["关闭", "开启"], u8::from(cfg.dtr == 2)),
            (
                "rts",
                "RTS",
                if cfg.flow == 1 {
                    &["流控接管"][..]
                } else {
                    &["关闭", "开启"]
                },
                u8::from(cfg.flow != 1 && cfg.rts == 2),
            ),
        ] {
            if id == "dtr" {
                list = list.child(section(settings::tr("控制信号")))
            }
            let locked = busy || id == "rts" && cfg.flow == 1;
            list = list.child(
                row().h(unit(30.)).flex_shrink_0().child(label(name)).child(
                    div().flex_1().min_w_0().child(parameter(
                        self.log(),
                        Button::new(id)
                            .small()
                            .h(unit(30.))
                            .w_full()
                            .label(values[idx as usize])
                            .disabled(locked),
                        values.iter().map(|v| v.to_string()).collect(),
                        idx as usize,
                        cx,
                        move |s, i, _, _cx| {
                            let t = &mut s.tabs[s.active];
                            if t.serial.link.is_some() {
                                return;
                            }
                            let v = i as u8;
                            let c = &mut t.serial.cfg;
                            match id {
                                "bits" => c.bits = v + 5,
                                "stop" => c.stops = v + 1,
                                "parity" => c.parity = v,
                                "flow" => {
                                    c.flow = v;
                                    if v == 1 {
                                        c.rts = 0
                                    }
                                }
                                "dtr" => c.dtr = v * 2,
                                "rts" if c.flow != 1 => c.rts = v * 2,
                                _ => {}
                            }
                        },
                    )),
                ),
            )
        }
        list = list.child(row().h(unit(30.)).flex_shrink_0().child(label(settings::tr("自动重连"))).child(
            div().flex_1().min_w_0().child(parameter(
                self.log(),
                crate::desktop::ui::widgets::action("auto-reconnect").small().h(unit(30.)).w_full()
                    .label(if port.auto_reconnect { "开启" } else { "关闭" })
                    .tooltip("启动只恢复选择。意外断线后，原设备、端口和参数一致才重连一次，不恢复发送。手动断开不重连。需关闭 DTR 和手动 RTS。"),
                vec!["关闭".into(), "开启".into()], usize::from(port.auto_reconnect), cx,
                |s, i, _, cx| {
                    let enabled = i == 1;
                    let mut state = s.layout.get();
                    state.auto_reconnect = enabled;
                    s.layout.set(state);
                    let t = &mut s.tabs[s.active];
                    t.serial.auto_reconnect = enabled;
                    if !enabled {
                        t.serial.reconnect = None;
                        t.serial.absent = false;
                    } else if t.log.read(cx).sim().connected && !t.serial.stopping {
                        t.serial.arm_reconnect();
                    }
                },
            )),
        ));
        if !cfg.valid() {
            list = list.child(
                div()
                    .text_color(p.bad)
                    .child("检查波特率或数据位与停止位组合"),
            )
        }
        if !port.notice.is_empty() {
            list = list.child(
                div()
                    .text_color(
                        if matches!(port.notice.as_str(), "已断开" | "正在打开…" | "正在断开…")
                        {
                            p.sub
                        } else {
                            p.bad
                        },
                    )
                    .child(port.notice.clone()),
            )
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(list.child(rates))
            .child(
                div().p_3().flex_shrink_0().child(
                    Button::new("open-device")
                        .tooltip("开关串口时 DTR / RTS 变化可能使设备复位。")
                        .w_full()
                        .h_9()
                        .when(!busy, |b| b.primary())
                        .label(if port.stopping {
                            format!("正在断开 {}…", t.target())
                        } else if busy && !t.log.read(cx).sim().connected {
                            format!("正在打开 {}…（取消）", t.target())
                        } else if busy {
                            format!("断开 {}", t.target())
                        } else {
                            selected.map_or_else(
                                || settings::tr("打开串口").to_owned(),
                                |d| {
                                    format!(
                                        "{} COM{}",
                                        if port.bound {
                                            settings::tr("重新连接")
                                        } else {
                                            settings::tr("确认打开")
                                        },
                                        d.number
                                    )
                                },
                            )
                        })
                        .disabled(if busy {
                            port.stopping
                        } else {
                            !present || !cfg.valid() || port.baud.read(cx).is_composing()
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if busy {
                                s.connection(cx)
                            } else {
                                s.connect(cx)
                            }
                        })),
                ),
            )
    }
}

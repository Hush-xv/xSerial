use super::*;

#[derive(Clone)]
pub(in crate::desktop) struct DeviceBrowser {
    restore: Option<FocusHandle>,
    query: Entity<InputState>,
    alias: Entity<InputState>,
    editing_alias: bool,
    selected: Option<Device>,
    offline: bool,
    physical: bool,
    copied: bool,
    scroll: gpui_kit::ScrollHandle,
}

impl DeviceBrowser {
    pub(super) fn search_composer(&self, w: &Window, cx: &App) -> Option<AnyElement> {
        let searching = self.query.read(cx).focus_handle(cx).is_focused(w);
        let editing_alias = self.editing_alias && self.alias.read(cx).focus_handle(cx).is_focused(w);
        let query = self.query.clone();
        type_search::composer_element(self.query.clone(), !searching && !editing_alias, move |w, cx| {
            query.update(cx, |state, cx| state.focus(w, cx));
        })
    }
}

impl Console {
    fn browser_devices(&self, physical: bool) -> Vec<Device> {
        if !physical {
            return self
                .tabs
                .iter()
                .filter(|t| t.serial.kind != Kind::Physical)
                .map(|t| Device {
                    number: t.port.into(),
                    name: t.target(),
                    instance: format!("local:{}", t.target()),
                })
                .collect();
        }
        let mut devices = self.devices.clone();
        let prefs = self.prefs.borrow();
        for (id, (number, name)) in &prefs.known {
            if !devices.iter().any(|d| d.instance == *id) {
                devices.push(Device {
                    instance: id.clone(),
                    number: *number,
                    name: name.clone(),
                });
            }
        }
        devices.sort_by_key(|d| prefs.rank(d));
        devices
    }
    fn device_tab(&self, d: &Device, physical: bool) -> Option<usize> {
        self.tabs.iter().position(|t| {
            if physical {
                !d.instance.is_empty()
                    && t.serial
                        .selected
                        .as_ref()
                        .is_some_and(|v| v.instance == d.instance)
            } else {
                t.serial.kind != Kind::Physical && t.target() == d.name
            }
        })
    }
    pub(in crate::desktop) fn open_browser(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let physical = self.tab().serial.kind == Kind::Physical;
        let devices = self.browser_devices(physical);
        let selected = devices
            .iter()
            .find(|d| self.device_tab(d, physical) == Some(self.active))
            .or(devices.first())
            .cloned();
        let alias = selected
            .as_ref()
            .map(|d| self.prefs.borrow().details(d).0)
            .unwrap_or_default();
        let query = cx.new(|cx| InputState::new(w, cx).placeholder("搜索串口、别名、VID / PID"));
        cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let restore=w.focused(cx);
        query.read(cx).focus_handle(cx).focus(w, cx);
        self.browser = Some(DeviceBrowser {
            restore,
            physical,
            query,
            selected,
            alias: practical::field(&alias, w, cx),
            editing_alias: false,
            offline: false,
            copied: false,
            scroll: Default::default(),
        });
        cx.notify()
    }
    pub(in crate::desktop) fn close_browser(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle)=self.browser.take().and_then(|b|b.restore){handle.focus(w,cx)}else{self.focus_workspace(w,cx)}
        cx.notify()
    }
    fn browser_groups(&self, b: &DeviceBrowser, cx: &Context<Self>) -> [Vec<Device>; 4] {
        let physical = b.physical;
        let prefs = self.prefs.borrow();
        let q = argus_gpui_logic::search_fold::fold(b.query.read(cx).value().trim());
        let mut groups: [Vec<Device>; 4] = Default::default();
        for d in self.browser_devices(physical) {
            let haystack = format!(
                "{} {} {} {}",
                if physical {
                    self.device_label(&d)
                } else {
                    String::new()
                },
                d.name,
                d.instance,
                d.identity()
            );
            if !argus_gpui_logic::search_fold::contains(&haystack, &q) {
                continue;
            }
            let group = if physical && !self.devices.contains(&d) {
                3
            } else if prefs.starred(&d) {
                0
            } else if prefs.rank(&d).1 < 12 {
                1
            } else {
                2
            };
            groups[group].push(d);
        }
        groups
    }
    fn accept_device(&mut self, d: Device, physical: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = self.browser.as_ref() else {
            return;
        };
        if b.physical != physical
            || !self
                .browser_groups(b, cx)
                .iter()
                .take(if b.offline { 4 } else { 3 })
                .flatten()
                .any(|v| v == &d)
        {
            return;
        }
        let reuse = physical
            && !self.tab().serial.bound
            && self.tab().serial.link.is_none()
            && self.tab().serial.reconnect.is_none();
        if let Some(i) = self.device_tab(&d, physical) {
            self.activate_tab(i)
        } else if physical && self.discovery == ports::Discovery::Ready && self.unique_device(&d) {
            if !reuse {
                if self.tabs.len() >= 4 {
                    return;
                }
                self.add(0, w, cx);
            }
            self.select_device(d, w, cx)
        } else {
            return;
        }
        self.close_browser(w, cx)
    }
    pub(in crate::desktop) fn browser_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(b) = &self.browser else { return false };
        if b.editing_alias && b.alias.read(cx).focus_handle(cx).is_focused(w) {
            if b.alias.read(cx).is_composing() {
                return false;
            }
            if key == "escape" {
                let saved = b
                    .selected
                    .as_ref()
                    .map(|d| self.prefs.borrow().details(d).0)
                    .unwrap_or_default();
                if let Some(b) = &mut self.browser {
                    b.editing_alias = false;
                    b.alias.update(cx, |v, cx| v.set_value(saved, w, cx));
                    b.query.read(cx).focus_handle(cx).focus(w, cx);
                }
                cx.notify();
                return true;
            }
            if key == "enter" {
                let value = b.alias.read(cx).value().trim().to_owned();
                let selected = b.selected.clone();
                let physical = b.physical;
                if physical
                    && value.chars().count() <= 24
                    && !self.prefs.borrow().locked
                    && self.discovery == ports::Discovery::Ready
                    && let Some(d) = selected
                    && self.unique_device(&d)
                {
                    self.prefs.borrow_mut().rename(&d, value.clone());
                    if let Some(i) = self.device_tab(&d, true) {
                        self.tabs[i]
                            .opts
                            .alias
                            .update(cx, |v, cx| v.set_value(value.clone(), w, cx));
                    }
                    if let Some(b) = &mut self.browser {
                        b.editing_alias = false;
                        b.query.read(cx).focus_handle(cx).focus(w, cx);
                    }
                    cx.notify();
                }
                return true;
            }
            return false;
        }
        let q = b.query.read(cx);
        if q.is_composing()
            || !q.focus_handle(cx).is_focused(w)
            || !matches!(
                key,
                "up" | "down" | "pageup" | "pagedown" | "home" | "end" | "enter"
            )
        {
            return false;
        }
        let mut rows = Vec::new();
        let mut slot = 0;
        for (g, items) in self.browser_groups(b, cx).into_iter().enumerate() {
            if items.is_empty() || g == 3 && !b.offline {
                continue;
            }
            slot += 1;
            for item in items {
                rows.push((slot, item));
                slot += 1;
            }
        }
        if rows.is_empty() {
            return true;
        }
        let cur = rows
            .iter()
            .position(|(_, v)| Some(v) == b.selected.as_ref());
        if key == "enter"
            && let Some(i) = cur
        {
            self.accept_device(rows[i].1.clone(), b.physical, w, cx);
            return true;
        }
        let last = rows.len() - 1;
        let i = match (key, cur) {
            ("up", Some(i)) => i.saturating_sub(1),
            ("down", Some(i)) => (i + 1).min(last),
            ("pageup", Some(i)) => i.saturating_sub(8),
            ("pagedown", Some(i)) => (i + 8).min(last),
            ("home", _) => 0,
            ("end", _) => last,
            _ => 0,
        };
        let (slot, d) = rows.swap_remove(i);
        let alias = self.prefs.borrow().details(&d).0;
        if let Some(b) = &mut self.browser {
            b.scroll.scroll_to_item(slot);
            b.selected = Some(d);
            b.copied = false;
            b.editing_alias = false;
            b.alias.update(cx, |v, cx| v.set_value(alias, w, cx));
        }
        cx.notify();
        true
    }
    pub(super) fn device_browser(
        &self,
        b: &DeviceBrowser,
        p: Palette,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let physical = b.physical;
        let prefs = self.prefs.borrow();
        let groups = self.browser_groups(b, cx);
        let visible = groups
            .iter()
            .take(if b.offline { 4 } else { 3 })
            .flatten()
            .any(|v| Some(v) == b.selected.as_ref());
        let mut list = div()
            .id("device-items")
            .track_scroll(&b.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if groups.iter().all(Vec::is_empty) {
            list = list.child(div().p_3().text_color(p.sub).child("没有匹配设备"));
        }
        for (group, items) in groups.into_iter().enumerate() {
            if items.is_empty() {
                continue;
            }
            let name = ["收藏", "最近连接", "其他在线设备", "已离线设备"][group];
            if group == 3 {
                list = list.child(
                    btn("show-offline", format!("{} ({})", name, items.len()))
                        .icon(icon(if b.offline {
                            I::ChevronDown
                        } else {
                            I::ChevronRight
                        }))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(b) = &mut s.browser {
                                b.offline = !b.offline;
                                cx.notify()
                            }
                        })),
                );
                if !b.offline {
                    continue;
                }
            } else {
                list = list.child(
                    div()
                        .mt_2()
                        .mb_1()
                        .text_color(p.sub)
                        .text_size(px(12.))
                        .child(if physical { name } else { "本地会话" }),
                );
            }
            for d in items {
                let selected = b.selected.as_ref() == Some(&d);
                let connected = self
                    .device_tab(&d, physical)
                    .is_some_and(|i| self.tabs[i].log.read(cx).sim().connected);
                let id = SharedString::from(format!("{}-{}", d.number, d.instance));
                let star = d.clone();
                let alias = prefs.details(&d).0;
                let title = if physical {
                    format!("COM{}  {}", d.number, alias)
                } else {
                    d.name.clone()
                };
                list = list.child(
                    row()
                        .rounded_md()
                        .when(selected, |r| r.relative().bg(p.selected).child(widgets::selection_mark(p.accent)))
                        .when(physical, |r| {
                            let is_starred = prefs.starred(&d);
                            r.child(
                                Button::new(SharedString::from(format!("fav-{id}")))
                                    .small()
                                    .ghost()
                                    .icon(icon(I::Bookmark))
                                    .text_color(if is_starred { p.tx } else { p.sub })
                                    .accessibility_label(if is_starred {
                                        "取消收藏此串口"
                                    } else {
                                        "收藏此串口"
                                    })
                                    .tooltip(if is_starred {
                                        "已收藏 · 点击取消收藏"
                                    } else {
                                        "收藏此串口"
                                    })
                                    .disabled(prefs.locked || !(group == 3 || self.unique_device(&d)))
                                    .on_click(cx.listener(
                                        move |s, _, _, cx| {
                                            s.prefs.borrow_mut().toggle_star(&star);
                                            cx.notify()
                                        },
                                    )),
                            )
                        })
                        .child(
                            div()
                                .id(id)
                                .role(Role::Button)
                                .aria_label(title.clone())
                                .flex_1()
                                .min_w_0()
                                .p_2()
                                .hover(|r| r.bg(p.hover))
                                .child(
                                    row()
                                        .gap_2()
                                        .child(
                                            div()
                                                .truncate()
                                                .flex_1()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(if connected { p.good } else { p.sub })
                                                .child(if connected {
                                                    "已连接"
                                                } else if group == 3 {
                                                    "离线"
                                                } else {
                                                    "未连接"
                                                }),
                                        ),
                                )
                                .child(div().text_color(p.sub).text_size(px(12.)).truncate().child(
                                    if physical {
                                        d.name.clone()
                                    } else {
                                        "离线模拟".into()
                                    },
                                ))
                                .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                                    if event.click_count() == 2 {
                                        s.accept_device(d.clone(), physical, w, cx);
                                        return;
                                    }
                                    if let Some(b) = &mut s.browser {
                                        if b.selected.as_ref() == Some(&d) { return; }
                                        b.selected = Some(d.clone());
                                        b.copied = false;
                                        b.editing_alias = false;
                                        b.alias
                                            .update(cx, |v, cx| v.set_value(alias.clone(), w, cx));
                                        cx.notify()
                                    }
                                })),
                        ),
                );
            }
        }
        let mut detail = div()
            .id("device-info")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut actions = row().gap_2();
        if let Some(d) = b.selected.clone().filter(|_| visible) {
            let tab = self.device_tab(&d, physical);
            let available =
                !physical || (self.discovery == ports::Discovery::Ready && self.unique_device(&d));
            let reuse = physical
                && !self.tab().serial.bound
                && self.tab().serial.link.is_none()
                && self.tab().serial.reconnect.is_none();
            let connected = tab.is_some_and(|i| self.tabs[i].log.read(cx).sim().connected);
            let key = d.instance.clone();
            let saved_alias = if physical {
                prefs.details(&d).0
            } else {
                String::new()
            };
            let title = if physical {
                if saved_alias.is_empty() {
                    format!("COM{}", d.number)
                } else {
                    format!("COM{} · {}", d.number, saved_alias)
                }
            } else {
                d.name.clone()
            };
            let can_rename = physical && !prefs.locked && available;
            let open_alias = saved_alias.clone();
            detail = detail
                .child(
                    row()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .when(can_rename && !b.editing_alias, |r| {
                            r.child(
                                btn(
                                    "device-alias-edit",
                                    if saved_alias.is_empty() {
                                        "设置别名"
                                    } else {
                                        "修改"
                                    },
                                )
                                .icon(icon(I::Pencil))
                                .tooltip("为该设备设置或修改易读别名")
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if let Some(b) = &mut s.browser {
                                        b.editing_alias = true;
                                        b.alias.update(cx, |v, cx| {
                                            v.set_value(open_alias.clone(), w, cx);
                                            v.focus(w, cx);
                                        });
                                        cx.notify();
                                    }
                                })),
                            )
                        }),
                )
                .child(div().my_2().whitespace_normal().child(if physical {
                    d.name.clone()
                } else {
                    "本地模拟 · 不访问真实串口".into()
                }))
                .child(
                    div()
                        .mb_2()
                        .text_color(if connected { p.good } else { p.sub })
                        .child(if connected {
                            "已连接"
                        } else if !available {
                            "设备离线或身份冲突"
                        } else {
                            "未连接"
                        }),
                );
            if physical {
                let edit = d.clone();
                let cancel_alias = saved_alias.clone();
                let value = b.alias.read(cx).value().trim().to_owned();
                let value_too_long = value.chars().count() > 24;
                detail = detail
                    .when(b.editing_alias, |r| {
                        r.child(
                            row()
                                .my_2()
                                .gap_1()
                                .child("别名")
                                .child(div().flex_1().min_w_0().child(widgets::input(&b.alias).small()))
                                .child(
                                    btn("device-alias", "保存")
                                        .primary()
                                        .disabled(
                                            prefs.locked
                                                || !available
                                                || value_too_long
                                                || value == saved_alias,
                                        )
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            if s.unique_device(&edit) {
                                                s.prefs.borrow_mut().rename(&edit, value.clone());
                                                if let Some(i) = s.device_tab(&edit, true) {
                                                    s.tabs[i].opts.alias.update(cx, |v, cx| {
                                                        v.set_value(value.clone(), w, cx)
                                                    });
                                                }
                                                if let Some(b) = &mut s.browser {
                                                    b.editing_alias = false;
                                                    b.query.read(cx).focus_handle(cx).focus(w, cx);
                                                }
                                                cx.notify()
                                            }
                                        })),
                                )
                                .child(
                                    btn("device-alias-cancel", "取消").on_click(cx.listener(
                                        move |s, _, w, cx| {
                                            if let Some(b) = &mut s.browser {
                                                b.editing_alias = false;
                                                b.alias.update(cx, |v, cx| {
                                                    v.set_value(cancel_alias.clone(), w, cx)
                                                });
                                                b.query.read(cx).focus_handle(cx).focus(w, cx);
                                                cx.notify();
                                            }
                                        },
                                    )),
                                ),
                        )
                        .when(value_too_long, |r| {
                            r.child(div().text_color(p.bad).child("别名最多 24 字"))
                        })
                    })
                    .child(div().text_color(p.sub).child("设备标识"))
                    .child(div().truncate().child(d.identity()))
                    .child(div().mt_2().text_color(p.sub).child("设备实例"))
                    .child({
                        let tip = key.clone();
                        div()
                            .id("instance-scroll")
                            .min_w_0()
                            .truncate()
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            })
                            .child(mono(key.clone()))
                    });
            }
            let cfg = tab
                .map(|i| self.tabs[i].serial.options(cx))
                .or_else(|| prefs.details(&d).1);
            if let Some(c) = cfg {
                detail = detail
                    .child(div().mt_3().border_t_1().border_color(p.edge).pt_2().child(
                        if tab.is_some() {
                            "会话参数"
                        } else {
                            "已保存参数"
                        },
                    ))
                    .when(physical, |r| {
                        r.child(row().child("通信参数").child(spacer()).child(mono(format!(
                            "{} · {}{}{}",
                            c.baud,
                            c.bits,
                            ["N", "O", "E", "M", "S"][c.parity as usize],
                            c.stops
                        ))))
                    })
                    .child(
                        row()
                            .child("收发编码")
                            .child(spacer())
                            .child(mono(["UTF-8", "ASCII", "GBK"][c.codec as usize])),
                    );
            }
            detail = detail.child(
                div()
                    .mt_3()
                    .p_2()
                    .bg(p.chrome)
                    .text_color(p.sub)
                    .whitespace_normal()
                    .child(format!(
                        "当前会话 {} · 浏览详情不会切换目标",
                        self.tab().target()
                    )),
            );
            actions = actions
                .child(
                    btn(
                        "copy-device",
                        if b.copied {
                            "已复制"
                        } else {
                            "复制标识"
                        },
                    )
                    .disabled(key.is_empty())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(key.clone()));
                        if let Some(b) = &mut s.browser {
                            b.copied = true;
                        }
                        cx.notify()
                    })),
                )
                .child(spacer())
                .child(
                    crate::desktop::ui::widgets::action("device-open")
                        .primary()
                        .small()
                        .label(if tab == Some(self.active) {
                            "返回当前会话"
                        } else if tab.is_some() {
                            "切换到标签"
                        } else if reuse {
                            "选择此串口"
                        } else if self.tabs.len() >= 4 {
                            "会话已满"
                        } else {
                            "新建会话"
                        })
                        .disabled(
                            tab.is_none()
                                && (!available || (!reuse && self.tabs.len() >= 4) || !physical),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.accept_device(d.clone(), physical, w, cx)
                        })),
                );
        }
        dialogs::scrim()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| s.close_browser(w, cx)),
            )
            .child(
                row()
                    .w(px((width - 24.).clamp(320., 670.)))
                    .h(px((height - 24.).clamp(240., 482.)))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .bg(p.panel)
                    .border_1()
                    .border_color(p.stroke)
                    .rounded_lg()
                    .shadow(widgets::flyout_shadow(p.bg.l < 0.5))
                    .child(
                        div()
                            .w(px(((width - 24.).clamp(320., 670.) * 0.49).min(328.)))
                            .h_full()
                            .flex()
                            .flex_col()
                            .p_3()
                            .border_r_1()
                            .border_color(p.edge)
                            .child(row().mb_2().child("设备管理").child(spacer()).when(
                                physical,
                                |r| {
                                    r.child(
                                        btn("refresh-browser", "刷新")
                                            .disabled(self.discovery_scan.running)
                                            .on_click(cx.listener(|s, _, _, cx| s.scan(cx))),
                                    )
                                },
                            ))
                            .child(widgets::input(&b.query).small().cleanable(true))
                            .child({
                                let stretch = bounce::Stretch::inside();
                                let body = bounce::bouncing(
                                    "device-items-bounce",
                                    &b.scroll,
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
                                            "device-items-bar",
                                            &b.scroll,
                                            cx.theme().is_dark(),
                                        )
                                        .stretch(stretch),
                                    )
                            })
                            .child(
                                div()
                                    .text_color(p.sub)
                                    .text_size(px(12.))
                                    .child("单击 / ↑↓ 选择 · 双击 / Enter 确认 · Esc 关闭"),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .p_3()
                            .child(
                                row().mb_3().child("设备详情").child(spacer()).child(
                                    tool("close-browser", I::X, "关闭 · Esc").on_click(
                                        cx.listener(|s, _, w, cx| s.close_browser(w, cx)),
                                    ),
                                ),
                            )
                            .child(detail)
                            .child(actions),
                    ),
            )
    }
}

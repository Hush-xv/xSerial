use super::super::trend::*;
use super::*;
use serial_core::numeric::{Sample, Series};
use simulation::clock_text;

fn sample_time(session:&watch::Session, point:Sample)->String {
    if let Some(file)=&session.replay{
        offline::player::precise_duration(point.hit.time.saturating_duration_since(file.bounds.0).as_nanos() as u64)
    } else {clock_text(point.hit.ms)}
}

fn reading(t:&Trend,id:u64,v:f64)->String{
    match t.styles.get(&id).map_or(0,|s|s.format) {
        1 if v.fract()==0. && v>=0. && v<=(1u64<<53) as f64 => format!("0x{:X}",v as u64),
        2 if v.fract()==0. && v>=0. && v<=(1u64<<53) as f64 => format!("0b{:b}",v as u64),
        3=>format!("{v:.3}"),
        4=>format!("{v:.4e}"),
        5=>v.to_string(),
        _=>num(v),
    }
}

pub(super) fn color(p: Palette, group: &str) -> Hsla {
    let i = match group {
        "volt" => 0,
        "amp" => 1,
        "temp" => 2,
        other => other
            .bytes()
            .fold(0usize, |n, b| n.wrapping_mul(31).wrapping_add(b as usize)),
    };
    let palette = settings::defaults(p.dark);
    let index = i % palette.len();
    settings::swatch_color(index, rgb(palette[index]).into())
}
fn quote(s: &str) -> String {
    format!(
        "\"{}{}\"",
        if s.trim_start().starts_with(['+', '-', '=', '@']) {
            "'"
        } else {
            ""
        },
        s.replace('"', "\"\"")
    )
}
pub(super) fn num(v: f64) -> String {
    if !v.is_finite() {
        return "超出范围".into();
    }
    if v.abs() >= 1e6 || v != 0. && v.abs() < 0.001 {
        format!("{v:.4e}")
    } else {
        let mut s = format!("{v:.5}");
        while s.ends_with('0') && s.len() - s.find('.').unwrap_or(0) > 3 {
            s.pop();
        }
        s
    }
}
pub(super) fn head(s: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(s.into())
}
pub(super) fn rule(p: Palette) -> Div {
    div().h(px(1.)).w_full().bg(p.edge).flex_shrink_0()
}
impl Console {
    pub(super) fn number_editor(&self, mut panel: Div, p: Palette, cx: &Context<Self>) -> Div {
        let Some(d) = &self.tab().watch_form.numeric else {
            return panel;
        };
        let mut modes = row().gap_1().child("提取方式");
        for (i, label) in ["简单", "正则表达式"].into_iter().enumerate() {
            modes = modes.child(
                mark(btn(("ntype", i), label), d.simple == (i == 0), p).on_click(cx.listener(
                    move |s, _, w, cx| {
                        if let Some(d) = &mut s.tabs[s.active].watch_form.numeric {
                            if d.simple == (i == 0) {
                                return;
                            }
                            d.simple = i == 0;
                            let value = std::mem::replace(
                                &mut d.alternate,
                                d.pattern.read(cx).value().to_string(),
                            );
                            d.pattern.update(cx, |v, cx| v.set_value(value, w, cx));
                            s.preview_numeric(s.active, w, cx)
                        }
                    },
                )),
            )
        }
        panel = panel
            .child(rule(p))
            .child(
                row().child(head("新增数值观察")).child(spacer()).child(
                    btn("nrefresh", "刷新预览")
                        .on_click(cx.listener(|s, _, w, cx| s.preview_numeric(s.active, w, cx))),
                ),
            )
            .child(modes.child(spacer()).child(choices(
                self.log(),
                btn("ndir", if d.tx { "TX" } else { "RX" }),
                vec!["RX".into(), "TX".into()],
                d.tx as usize,
                cx,
                |s, i, w, cx| {
                    if let Some(d) = &mut s.tabs[s.active].watch_form.numeric {
                        d.tx = i == 1;
                        s.preview_numeric(s.active, w, cx)
                    }
                },
            )))
            .child(row().text_color(p.sub).child(if d.simple {
                "数值前缀，例如 V="
            } else {
                "正则表达式 · 命名捕获组"
            }))
            .child(
                div()
                    .font(log_font())
                    .child(Textarea::new(&d.pattern).h(px(if d.simple { 44. } else { 122. }))),
            );
        let maps = d.mappings(cx);
        match &d.result {
            None => panel = panel.child("正在检查…"),
            Some(Err(e)) => {
                panel = panel.child(div().text_color(p.bad).whitespace_normal().child(e.clone()))
            }
            Some(Ok(re)) => {
                panel = panel
                    .child(
                        row()
                            .child(div().text_color(p.good).child("表达式有效"))
                            .child(spacer())
                            .child(format!("近期 {} 行匹配 {} 行", d.tested, d.lines.len())),
                    )
                    .child(rule(p))
                    .child(head("通道映射"))
                    .child(
                        row()
                            .text_color(p.sub)
                            .child(div().w(px(76.)).child("捕获组"))
                            .child("通道名称")
                            .child(spacer())
                            .child(div().w(px(46.)).child("单位"))
                            .child(div().w(px(50.)).child("倍率"))
                            .child(div().w(px(50.)).child("零偏")),
                    );
                for (i, f) in d.fields.iter().enumerate() {
                    let col = color(p, &f.group);
                    panel = panel.child(
                        row()
                            .gap_1()
                            .child(
                                div().w(px(72.)).overflow_hidden().child(
                                    mark(btn(("ngroup", i), f.group.clone()), f.enabled, p)
                                        .text_color(col)
                                        .tooltip("切换此捕获组")
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            if let Some(f) = s.tabs[s.active]
                                                .watch_form
                                                .numeric
                                                .as_mut()
                                                .and_then(|d| d.fields.get_mut(i))
                                            {
                                                f.enabled = !f.enabled;
                                                cx.notify()
                                            }
                                        })),
                                ),
                            )
                            .child(div().min_w_0().flex_1().child(widgets::input(&f.name).small()))
                            .child(div().w(px(44.)).child(widgets::input(&f.unit).small()))
                            .child(div().w(px(48.)).child(widgets::input(&f.scale).small()))
                            .child(div().w(px(48.)).child(widgets::input(&f.offset).small())),
                    )
                }
                panel =
                    panel.child(rule(p)).child(
                        row()
                            .child(head("提取预览"))
                            .child(spacer())
                            .child(
                                btn("nprev", "较早")
                                    .disabled(d.index + 1 >= d.lines.len())
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(d) = &mut s.tabs[s.active].watch_form.numeric {
                                            d.index += 1;
                                            cx.notify()
                                        }
                                    })),
                            )
                            .child(btn("nnext", "较新").disabled(d.index == 0).on_click(
                                cx.listener(|s, _, _, cx| {
                                    if let Some(d) = &mut s.tabs[s.active].watch_form.numeric {
                                        d.index = d.index.saturating_sub(1);
                                        cx.notify()
                                    }
                                }),
                            )),
                    );
                if maps.is_ok() {
                    if let Some(line) = d
                        .lines
                        .get(d.index)
                        .and_then(|t| re.captures(t).map(|c| (t, c)))
                    {
                        let mut raw = row().bg(p.bg).p_2().overflow_hidden();
                        let mut end = 0;
                        let mut values = row().gap_2().flex_wrap();
                        let mut spans = vec![];
                        for f in d.fields.iter().filter(|f| f.enabled) {
                            if let Some(m) = line.1.name(&f.group) {
                                spans.push((m.start(), m.end(), color(p, &f.group)));
                            }
                            if let Ok(map) = f.mapping(cx) {
                                let value = line
                                    .1
                                    .name(&f.group)
                                    .and_then(|m| m.as_str().parse::<f64>().ok())
                                    .map(|v| v * map.scale + map.offset)
                                    .filter(|v| v.is_finite());
                                values = values.child(div().text_color(color(p, &f.group)).child(
                                    format!(
                                        "{} {} {}",
                                        map.name,
                                        value.map(num).unwrap_or("无效".into()),
                                        map.unit
                                    ),
                                ))
                            }
                        }
                        spans.sort_by_key(|v| v.0);
                        for (lo, hi, c) in spans {
                            if lo >= end {
                                raw = raw.child(mono(line.0[end..lo].to_string())).child(
                                    mono(line.0[lo..hi].to_string())
                                        .bg(c.opacity(0.14))
                                        .text_color(c),
                                );
                                end = hi;
                            }
                        }
                        panel = panel
                            .child(raw.child(mono(line.0[end..].to_owned())))
                            .child(values);
                    } else {
                        panel = panel.child(
                            div()
                                .text_color(p.sub)
                                .child("暂无匹配 · 可先添加，等待新数据"),
                        )
                    }
                } else if let Err(e) = &maps {
                    panel = panel.child(div().text_color(p.bad).child(e.clone()))
                }
            }
        }
        panel
    }
    pub(super) fn number_actions(&self, p: Palette, cx: &Context<Self>) -> Div {
        let Some(d) = &self.tab().watch_form.numeric else {
            return div();
        };
        let n = d.mappings(cx).map_or(0, |v| v.len());
        let valid = matches!(d.result, Some(Ok(_))) && n > 0;
        band(p, 42.).child(spacer()).child(
            row()
                .gap_2()
                .child(spacer())
                .child(btn("ncancel", "取消").on_click(cx.listener(|s, _, _, cx| {
                    s.tabs[s.active].watch_form.numeric = None;
                    cx.notify()
                })))
                .child(
                    crate::desktop::ui::widgets::action("nsave")
                        .small()
                        .primary()
                        .disabled(!valid)
                        .label(format!("添加 {n} 个通道"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            let Some(d) = &s.tab().watch_form.numeric else {
                                return;
                            };
                            if let (Some(Ok(re)), Ok(fields)) = (&d.result, d.mappings(cx)) {
                                let codec = s.log().read(cx).sim().codec;
                                s.watch_change(cx, |a| {
                                    a.trend.reset();
                                    a.observe(re.clone(), d.tx, codec, fields)
                                });
                                if s.log().read(cx).sim().watch.message.is_empty() {
                                    s.tabs[s.active].watch_form.numeric = None;
                                    s.log().update(cx, |l, cx| l.release_hold(false, cx));
                                }
                            }
                        })),
                ),
        )
    }

    pub(super) fn cache_panel(&self, mut panel: Div, p: Palette, cx: &Context<Self>) -> Div {
        let a = &self.tab().log.read(cx).sim().watch;
        let cfg = &a.storage;
        panel =
            panel
                .child(rule(p))
                .child(head("会话缓存"))
                .child(div().whitespace_normal().child(format!(
                "原始收发明文 · {} / xSerial-cache · 单会话 {} GiB，总量目标 {} GiB，预留 {} GiB",
                if cfg.parent.is_empty() {
                    "程序目录"
                } else {
                    cfg.parent.as_str()
                },
                cfg.single,
                cfg.total,
                cfg.reserve
            )));
        if a.cache.as_ref().is_none_or(|c| c.last.done) {
            if let Some(fields) = &a.storage_form {
                for (f, label) in fields.iter().zip([
                    "上级目录（留空使用程序目录）",
                    "单会话 GiB",
                    "总量 GiB",
                    "预留 GiB",
                ]) {
                    panel = panel.child(label).child(widgets::input(f).small())
                }
                let v = |i: usize| {
                    fields[i]
                        .read(cx)
                        .value()
                        .trim()
                        .parse::<u64>()
                        .unwrap_or(0)
                };
                let cfg = session_cache::Config {
                    parent: fields[0].read(cx).value().trim().to_owned(),
                    single: v(1),
                    total: v(2),
                    reserve: v(3),
                };
                let ok = cfg.single > 0
                    && cfg.single <= cfg.total
                    && cfg.total <= 4096
                    && (1..=4096).contains(&cfg.reserve)
                    && (cfg.parent.is_empty() || std::path::Path::new(&cfg.parent).is_absolute());
                return panel
                    .when(!ok, |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.bad)
                                .child("请检查绝对路径及容量（1–4096 GiB，且单会话不超过总量）"),
                        )
                    })
                    .child(
                        btn("storage-ok", "应用至当前标签")
                            .disabled(!ok)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if ok {
                                    s.watch_change(cx, |a| {
                                        a.storage = cfg.clone();
                                        a.storage_form = None
                                    })
                                }
                            })),
                    )
                    .child(btn("storage-no", "取消").on_click(
                        cx.listener(|s, _, _, cx| s.watch_change(cx, |a| a.storage_form = None)),
                    ));
            }
            panel = panel.child(btn("cache-config", "位置与容量 · 当前标签").on_click(
                cx.listener(|s, _, w, cx| {
                    let cfg = s.log().read(cx).sim().watch.storage.clone();
                    let fields = [
                        cfg.parent,
                        cfg.single.to_string(),
                        cfg.total.to_string(),
                        cfg.reserve.to_string(),
                    ]
                    .map(|v| practical::field(&v, w, cx));
                    s.watch_change(cx, |a| a.storage_form = Some(fields))
                }),
            ));
        }
        if let Some(c) = &a.cache {
            panel = panel
                .child(c.last.status.clone())
                .child(format!("接收 {} B · 写入 {} B", c.received, c.last.written))
                .child(format!(
                    "已同步 {} B · 待写入 {} B",
                    c.last.synced,
                    c.received.saturating_sub(c.last.written)
                ))
                .child(format!(
                    "剩余磁盘 {:.2} GiB · {} s",
                    c.last.free as f64 / 1073741824.,
                    c.start.elapsed().as_secs()
                ));
            if c.running() && c.last.written > 0 {
                let rate = c.last.written as f64 / c.start.elapsed().as_secs_f64().max(0.001);
                let left = (cfg.single << 30)
                    .saturating_sub(c.last.written)
                    .min(c.last.room);
                panel = panel.child(format!(
                    "按载荷估计剩余 ≤ {:.1} 分钟",
                    left as f64 / rate / 60.
                ));
            }
            if !c.error.is_empty() {
                panel = panel.child(
                    div()
                        .text_color(p.bad)
                        .whitespace_normal()
                        .child(c.error.clone()),
                )
            }
            if c.running() {
                panel = panel.child(btn("stop-cache", "停止缓存").on_click(cx.listener(
                    |s, _, _, cx| {
                        s.watch_change(cx, |a| {
                            if let Some(c) = &mut a.cache {
                                c.stop()
                            }
                        })
                    },
                )))
            }
        }
        if a.cache.as_ref().is_none_or(|c| c.last.done) {
            panel = panel.child(
                btn("enable-cache", "启用本次缓存")
                    .text_color(p.accent)
                    .on_click(cx.listener(|s, _, _, cx| {
                        let name =
                            format!("{} · {} baud", s.tab().target(), s.tab().serial.cfg.baud);
                        s.watch_change(cx, |a| {
                            if a.cache.as_ref().is_none_or(|c| c.last.done) {
                                a.cache = Some(session_cache::Cache::start(
                                    a.committed.iter().sum(),
                                    name,
                                    a.storage.clone(),
                                ))
                            }
                        })
                    })),
            )
        }
        panel = panel.child(btn("scan-cache", "检查本地会话").on_click(cx.listener(
            |s, _, _, cx| {
                let cfg = s.log().read(cx).sim().watch.storage.clone();
                cx.spawn(async move |weak, cx| {
                    let v = cx
                        .background_spawn(async move { session_cache::list(true, &cfg) })
                        .await;
                    let _ = weak.update(cx, |s, cx| {
                        s.cache_entries = v.0;
                        s.cache_notice = v.1;
                        s.cache_delete = None;
                        cx.notify()
                    });
                })
                .detach()
            },
        )));
        if !self.cache_notice.is_empty() {
            panel = panel.child(
                div()
                    .text_color(p.bad)
                    .whitespace_normal()
                    .child(self.cache_notice.clone()),
            )
        }
        let current = a
            .cache
            .as_ref()
            .filter(|c| c.last.done && !c.last.path.as_os_str().is_empty())
            .map(|c| &c.last.path);
        for (i, path) in current
            .into_iter()
            .chain(
                self.cache_entries
                    .iter()
                    .map(|v| &v.path)
                    .filter(|p| Some(*p) != current),
            )
            .enumerate()
        {
            if let Some(entry) = self.cache_entries.iter().find(|v| &v.path == path) {
                panel = panel.child(rule(p)).child(entry.label.clone());
                if entry.closed {
                    let entry = entry.clone();
                    let confirm = self.cache_delete.as_ref() == Some(path);
                    let mut actions = row().child(
                        btn(
                            ("cache-del", i),
                            if confirm {
                                "永久删除此缓存"
                            } else {
                                "删除…"
                            },
                        )
                        .text_color(if confirm { p.bad } else { p.sub })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if !confirm {
                                s.cache_delete = Some(entry.path.clone());
                                cx.notify();
                                return;
                            }
                            if s.cache_delete.take().as_ref() != Some(&entry.path) {
                                return;
                            }
                            let log = s.log();
                            let item = entry.clone();
                            let path = item.path.clone();
                            cx.spawn(async move |weak, cx| {
                                let result = cx
                                    .background_spawn(async move { session_cache::remove(item) })
                                    .await;
                                let _ = weak.update(cx, |s, cx| {
                                    if result.is_ok() {
                                        s.cache_entries.retain(|e| e.path != path)
                                    }
                                    log.update(cx, |l, cx| {
                                        let a = &mut l.sim_mut().watch;
                                        if result.is_ok()
                                            && a.cache
                                                .as_ref()
                                                .is_some_and(|c| c.last.done && c.last.path == path)
                                        {
                                            a.cache = None
                                        }
                                        a.message = result.map_or_else(
                                            |e| format!("删除失败 · {e}"),
                                            |_| "缓存已删除".into(),
                                        );
                                        cx.notify()
                                    });
                                    cx.notify()
                                });
                            })
                            .detach()
                        })),
                    );
                    if confirm {
                        actions = actions.child(btn("cancel-cache-delete", "取消").on_click(
                            cx.listener(|s, _, _, cx| {
                                s.cache_delete = None;
                                cx.notify()
                            }),
                        ))
                    }
                    panel = panel.child(actions)
                }
            }
            let path = path.clone();
            panel = panel
                .child(rule(p))
                .child(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                )
                .child(
                    btn(("recover-cache", i), "校验并另存 CSV").on_click(cx.listener(
                        move |s, _, _, cx| {
                            let path = path.clone();
                            let log = s.log();
                            let pick = cx.prompt_for_new_path(
                                std::path::Path::new("."),
                                Some("recovered.csv"),
                            );
                            cx.spawn(async move |_, cx| {
                                let Ok(Ok(Some(dest))) = pick.await else {
                                    return;
                                };
                                let msg = cx
                                    .background_spawn(async move {
                                        session_cache::recover(&path, &dest)
                                    })
                                    .await
                                    .unwrap_or_else(|e| format!("恢复失败 · {e}"));
                                log.update(cx, |l, cx| {
                                    l.sim_mut().watch.message = msg;
                                    cx.notify()
                                });
                            })
                            .detach()
                        },
                    )),
                )
        }
        panel.child(
            btn("close-cache", "返回日志观察")
                .on_click(cx.listener(|s, _, _, cx| s.watch_change(cx, |a| a.cache_open = false))),
        )
    }
    pub(super) fn number_list(&self, mut panel: Div, p: Palette, cx: &Context<Self>) -> Div {
        let a = &self.tab().log.read(cx).sim().watch;
        let t = &a.trend;
        if t.range.is_some() || t.focus || (t.open && t.pair.is_some()) {
            return self.trend_detail(panel, p, cx);
        }
        panel = panel.child(rule(p)).child(
            row()
                .text_color(p.sub)
                .child("数值通道 · 最新值")
                .child(spacer())
                .child("最近 30 秒"),
        );
        for c in &t.channels {
            let id = c.map.id;
            let col = color(p, &c.map.group);
            let is_derived = a.derived.iter().any(|d| d.id == id);
            let mut item = div().flex().flex_col().gap_1().child(
                row()
                    .gap_1()
                    .child(
                        lanes::chip(("nvis",id as usize),c.map.name.clone(),c.visible,col,p)
                            .tooltip(|w,cx|widgets::tooltip("单击显隐 · 拖到波形上合并",w,cx))
                            .when(c.visible,|d|{
                                let name=c.map.name.clone();
                                d.on_drag(lanes::Lift(self.log().entity_id(),lanes::Source::Text,id,false),move|_,_,_,cx|cx.new(|_|TabPreview(name.clone())))
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.watch_change(cx, |a| {
                                    if let Some(ch) = a.trend.channels.iter().find(|c| c.map.id == id) {
                                        a.trend.set_channel_visible(id, !ch.visible);
                                    }
                                })
                            })),
                    )
                    .when(is_derived, |r| {
                        r.child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(p.bg)
                                .border_1()
                                .border_color(p.edge)
                                .text_size(px(11.))
                                .text_color(p.sub)
                                .child("fx"),
                        )
                    })
                    .child(mono(c.map.group.clone()).truncate().text_color(p.sub))
                    .child(spacer())
                    .child(if c.tx { "TX" } else { "RX" })
                    .child(
                        btn(("ndrop", id as usize), "删除")
                            .text_color(p.sub)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.watch_change(cx, |a| a.trend.delete = Some(id))
                            })),
                    ),
            );
            if let Some((_, v)) = a
                .worker
                .as_ref()
                .and_then(|w| w.numeric.iter().find(|entry| entry.0 == id))
            {
                if let Some(last) = v.points.back() {
                    let range = (
                        last.hit
                            .time
                            .checked_sub(Duration::from_secs(30))
                            .unwrap_or_else(|| v.points.front().unwrap().hit.time),
                        last.hit.time,
                    );
                    if let Some(limits) = v.points.plot_limits(range) {
                        let now = Instant::now();
                        let hz = v.points.len() - v.points.partition_point(|s| {
                            now.saturating_duration_since(s.hit.time) >= Duration::from_secs(1)
                        });
                        item = item
                            .child(
                                row()
                                    .gap_2()
                                    .child(
                                        mono(num(last.value))
                                            .text_size(px(21.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(col),
                                    )
                                    .child(c.map.unit.clone())
                                    .child(
                                        plot(
                                            charts::hash_id("trend-spark", id),
                                            v,
                                            range,
                                            Some(limits),
                                            None,
                                            None,
                                            None,
                                            None,
                                            p,
                                            col,
                                            true,
                                        )
                                        .h(px(44.)),
                                    ),
                            )
                            .child(
                                row()
                                    .text_color(p.sub)
                                    .text_size(px(12.))
                                    .child(format!(
                                        "最小 {}    最大 {}",
                                        num(limits.0),
                                        num(limits.1)
                                    ))
                                    .child(spacer())
                                    .child(mono(format!("{hz} Hz  {}", clock_text(last.hit.ms)))),
                            )
                    }
                } else {
                    item = item.child(div().text_color(p.sub).child("等待匹配数据…"))
                }
                if let (Some(first), Some(last)) = (v.points.front(), v.points.back()) {
                    item = item.child(div().text_size(px(12.)).text_color(p.sub).child(format!(
                        "保留 {} 点 · {:.2} s · 已淘汰 {}",
                        v.points.len(),
                        distance(first.hit.time, last.hit.time).as_secs_f64(),
                        v.evicted
                    )));
                }
                if v.pending != 0 {
                    item = item.child(
                        div()
                            .text_color(p.sub)
                            .child(format!("等待样本 · {}", reasons(v.pending, false))),
                    )
                }
                if v.invalid + v.missed > 0 {
                    item = item.child(
                        div()
                            .text_color(p.tx)
                            .child(format!("无效 {} 次 · 跳过 {} B", v.invalid, v.missed)),
                    )
                }
            }
            if t.delete == Some(id) {
                item = item.child(
                    row()
                        .child("清除通道及样本？")
                        .child(spacer())
                        .child(btn("cancel-n", "取消").on_click(
                            cx.listener(|s, _, _, cx| {
                                s.watch_change(cx, |a| a.trend.delete = None)
                            }),
                        ))
                        .child(btn("yes-n", "确认删除").text_color(p.bad).on_click(
                            cx.listener(move |s, _, _, cx| s.watch_change(cx, |a| a.remove(id))),
                        )),
                )
            }
            panel = panel.child(item).child(rule(p));
        }
        panel = panel.child(
            crate::desktop::ui::widgets::action("nopen")
                .small()
                .label(if t.open {
                    "收起实时曲线"
                } else {
                    "展开实时曲线"
                })
                .on_click(cx.listener(|s, _, w, cx| {
                    s.rate_focus.focus(w, cx);
                    s.watch_change(cx, |a| {
                        a.trend.open = !a.trend.open;
                        a.trend.reset()
                    })
                })),
        );
        if t.open && t.cursor.is_some() {
            panel = self.trend_detail(panel, p, cx)
        }
        panel
    }
}
type ChartHit = (Instant, Duration, Option<(f64, f64, f32)>);
type WindowRange = (Instant, Instant);
fn ratio(t: Instant, r: WindowRange) -> f32 {
    let span = r.1.saturating_duration_since(r.0).as_secs_f32();
    if span <= 1e-9 {
        0.
    } else {
        (t.saturating_duration_since(r.0).as_secs_f32() / span).clamp(0., 1.)
    }
}

#[cfg(test)]
mod p0_2_tests {
    use super::ratio;
    use std::time::{Duration, Instant};

    #[test]
    fn ratio_zero_span_never_produces_nan() {
        let now = Instant::now();
        let r = ratio(now, (now, now));
        assert!(r.is_finite() && r == 0.0);
        let later = now + Duration::from_secs(1);
        assert_eq!(ratio(later, (now, now)), 0.0);
    }
}
fn normalized(v: f64, lo: f64, hi: f64) -> f32 {
    if v < lo {
        return 0.;
    }
    if v > hi {
        return 1.;
    }
    if hi == lo {
        0.5
    } else if (hi - lo).is_infinite() {
        0.08 + 0.84 * ((v / 2. - lo / 2.) / (hi / 2. - lo / 2.)) as f32
    } else {
        0.08 + 0.84 * ((v - lo) / (hi - lo)) as f32
    }
}
fn append_extended_metrics(
    mut d: Div,
    ext: serial_core::dsp::IntervalMetrics,
    unit: &str,
    p: Palette,
) -> Div {
    d = d
        .child(rule(p))
        .child(
            row()
                .h_7()
                .gap_2()
                .child("交流有效值 (AC RMS)")
                .child(spacer())
                .child(
                    mono(format!("{} {unit}", num(ext.ac_rms)))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(
            row()
                .h_7()
                .gap_2()
                .child("分位数 P5 / P50")
                .child(spacer())
                .child(mono(format!("{} / {}", num(ext.p5), num(ext.p50)))),
        )
        .child(
            row()
                .h_7()
                .gap_2()
                .child("分位数 P95 / P99")
                .child(spacer())
                .child(mono(format!("{} / {}", num(ext.p95), num(ext.p99)))),
        );
    if let Some(hz) = ext.zero_cross_hz {
        let duty_text = ext
            .duty_cycle
            .map(|dc| format!(" · 占空比 {:.1}%", dc * 100.0))
            .unwrap_or_default();
        d = d.child(
            row()
                .h_7()
                .gap_2()
                .child("过零主频")
                .child(spacer())
                .child(mono(format!("{hz:.2} Hz{duty_text}"))),
        );
    }
    if let Some(os) = ext.overshoot_pct {
        d = d.child(
            row()
                .h_7()
                .gap_2()
                .child("阶跃超调")
                .child(spacer())
                .child(mono(format!("{os:.1}%")).text_color(p.tx)),
        );
    }
    d
}

pub(super) fn plot(
    chart_id: u64,
    series: &Series,
    r: WindowRange,
    limits: Option<(f64, f64)>,
    overlay: Option<(&Trend, u64, Option<(f64,f64)>, bool, usize)>,
    interval: Option<WindowRange>,
    sync_time: Option<Instant>,
    trigger_overlay: Option<(Option<f64>, Option<Instant>)>,
    p: Palette,
    color: Hsla,
    small: bool,
) -> Div {
    let mut d = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden();
    let Some(limits) = limits else {
        return d.child("无样本");
    };
    let trend = overlay.map(|v| v.0);
    let (lo, hi) = overlay
        .and_then(|(t,id,scale,..)|scale.or_else(||t.scales.get(&id).copied()))
        .unwrap_or(limits);
    let secondary=overlay.is_some_and(|v|v.3);
    let style=overlay.and_then(|(t,id,..)|t.styles.get(&id).copied()).unwrap_or_default();
    let fill_opacity=if style.no_fill || style.shape==2{0.}else{charts::waveform_fill(p.dark,overlay.map_or(1,|v|v.4))};
    let points = &series.points;
    let evicted = series.evicted;
    let norm = move |v| normalized(v, lo, hi);
    if let Some((a, b)) = interval {
        let x = ratio(a, r);
        d = d.child(
            div()
                .absolute()
                .left(relative(x))
                .w(relative(ratio(b, r) - x))
                .h_full()
                .bg(p.accent.opacity(0.12))
                .border_l_1()
                .border_r_1()
                .border_color(p.accent),
        );
    }
    let show_breaks = !small || interval.is_some();
    let pts_pre = points.clone();
    let break_points = show_breaks.then(|| points.clone());
    let trig_line_y = (!small)
        .then(|| {
            trigger_overlay
                .and_then(|(th, _)| th)
                .filter(|th| th.is_finite() && *th >= lo && *th <= hi)
                .map(|th| 1. - normalized(th, lo, hi))
        })
        .flatten();
    d = d.child(
        canvas(
            move |b, w, cx| {
                let width = f32::from(b.size.width);
                let height = f32::from(b.size.height);
                let density = charts::raster_density(w, width, height);
                let span = (r.1 - r.0).as_secs_f64().max(1e-9);
                let rev = {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    (Arc::as_ptr(&pts_pre) as usize).hash(&mut h);
                    pts_pre.len().hash(&mut h);
                    evicted.hash(&mut h);
                    r.0.hash(&mut h);
                    r.1.hash(&mut h);
                    lo.to_bits().hash(&mut h);
                    hi.to_bits().hash(&mut h);
                    width.to_bits().hash(&mut h);
                    height.to_bits().hash(&mut h);
                    density.to_bits().hash(&mut h);
                    fill_opacity.to_bits().hash(&mut h);
                    style.shape.hash(&mut h);
                    small.hash(&mut h);
                    color.h.to_bits().hash(&mut h);
                    color.s.to_bits().hash(&mut h);
                    color.l.to_bits().hash(&mut h);
                    color.a.to_bits().hash(&mut h);
                    h.finish()
                };
                let pts_build = pts_pre;
                let prepared = charts::prepare_cached(chart_id, rev, b, w, cx, move || {
                    let (pixels, _, _) = charts::raster::dimensions(width, height, density);
                    let mut runs = Vec::new();
                    let mut cur:Vec<(f64,f64)> = Vec::new();
                    pts_build.plot_samples(r, pixels as usize, |s| {
                        if s.gap && !cur.is_empty() {
                            runs.push(std::mem::take(&mut cur));
                        }
                        if s.value.is_finite() {
                            let t = if s.hit.time >= r.0 {
                                (s.hit.time - r.0).as_secs_f64()
                            } else {
                                -(r.0 - s.hit.time).as_secs_f64()
                            };
                            if style.shape==2 {
                                let radius=span/f64::from(pixels.max(1));
                                runs.push(vec![(t-radius,s.value),(t+radius,s.value)]);
                            }else{
                                if style.shape==1 && let Some(&(_,prev))=cur.last(){cur.push((t,prev));}
                                cur.push((t, s.value));
                            }
                        } else if !cur.is_empty() {
                            runs.push(std::mem::take(&mut cur));
                        }
                    });
                    if !cur.is_empty() {
                        runs.push(cur);
                    }
                    let lanes = if !runs.is_empty() {
                        vec![charts::RasterLane {
                            runs: Arc::new(runs),
                            lane_top: 0.,
                            lane_bottom: height,
                            min: lo,
                            max: hi,
                            pad_fraction: 0.08,
                            color,
                            stroke: 1.6,
                            fill: fill_opacity,
                        }]
                    } else {
                        Vec::new()
                    };
                    charts::RasterInput {
                        lanes,
                        start: 0.0,
                        end: span,
                        width,
                        height,
                        density,
                        #[cfg(test)]
                        direct: false,
                    }
                });
                prepared
            },
            move |b, prepared, w, cx| {
                if !small && !secondary {
                    let mut grid = PathBuilder::stroke(px(1.));
                    for i in 0..=4 {
                        let x = b.origin.x + b.size.width * (i as f32 / 4.);
                        grid.move_to(point(x, b.origin.y));
                        grid.line_to(point(x, b.bottom()));
                    }
                    for i in 0..=2 {
                        let y = b.origin.y + b.size.height * (i as f32 / 2.);
                        grid.move_to(point(b.origin.x, y));
                        grid.line_to(point(b.right(), y));
                    }
                    if let Ok(path) = grid.build() {
                        w.paint_path(path, p.edge)
                    }
                }
                charts::paint_prepared(prepared, b, w, cx);
                if let Some(points) = break_points {
                    let mut breaks = PathBuilder::stroke(px(2.));
                    let mut any = false;
                    points.plot_gaps(r, |s| {
                        let x = b.origin.x + b.size.width * ratio(s.hit.time, r);
                        breaks.move_to(point(x, b.bottom() - px(6.)));
                        breaks.line_to(point(x, b.bottom()));
                        any = true;
                    });
                    if any && let Ok(path) = breaks.build() {
                        w.paint_path(path, p.tx)
                    }
                }
                if let Some(y_frac) = trig_line_y {
                    let y = b.origin.y + b.size.height * y_frac;
                    let total_w = f32::from(b.size.width).max(1.);
                    let step = 10.0f32;
                    let mut x = 0.0f32;
                    while x < total_w {
                        let seg = (total_w - x).min(6.0);
                        w.paint_quad(fill(
                            Bounds::new(point(b.origin.x + px(x), y), size(px(seg), px(1.2))),
                            p.tx.opacity(0.85),
                        ));
                        x += step;
                    }
                }
            },
        )
        .absolute()
        .size_full(),
    );
    let pair = trend.and_then(|t| t.pair);
    if let Some(pair) = pair {
        for (i, pt) in pair.points.into_iter().enumerate() {
            let Some(c) = pt.filter(|v| (r.0..=r.1).contains(&v.hit.time)) else {
                continue;
            };
            let x = ratio(c.hit.time, r);
            let ink = if pair.active == i { p.accent } else { p.ink };
            let mut line = div()
                .absolute()
                .left(relative(x))
                .ml(px(-1.))
                .h_full()
                .w(px(if pair.active == i { 2. } else { 1. }));
            if i == 0 {
                line = line.bg(ink)
            } else {
                for j in 0..10 {
                    line = line.child(
                        div()
                            .absolute()
                            .top(relative(j as f32 / 10.))
                            .w_full()
                            .h(relative(0.06))
                            .bg(ink),
                    )
                }
            }
            d = d.child(line);
            if let Ok(q) = aligned(&series.points, c)
                && (r.0..=r.1).contains(&q.hit.time)
            {
                d = d.child(
                    div()
                        .absolute()
                        .left(relative(ratio(q.hit.time, r)))
                        .top(relative(1. - norm(q.value)))
                        .ml(px(-4.))
                        .mt(px(-4.))
                        .size(px(9.))
                        .rounded_full()
                        .border_2()
                        .border_color(ink)
                        .bg(if i == 0 { ink } else { p.bg }),
                )
            }
            let badge = div()
                .absolute()
                .left(relative(x))
                .ml(px(if x > 0.94 { -20. } else { 3. }))
                .px_1()
                .rounded_sm()
                .text_size(px(12.))
                .bg(ink)
                .text_color(p.bg)
                .child(["A", "B"][i]);
            d = d.child(if i == 0 {
                badge.top_0()
            } else {
                badge.bottom_0()
            });
        }
    }
    let cursor = trend.filter(|t| t.pair.is_none()).and_then(|t| t.cursor);
    if let Some(c) = cursor.filter(|c| c.hit.time >= r.0 && c.hit.time <= r.1) {
        d = d.child(
            div()
                .absolute()
                .left(relative(ratio(c.hit.time, r)))
                .h_full()
                .w(px(1.))
                .bg(p.ink),
        );
        if let Ok(pt) = aligned(&series.points, c)
            && (r.0..=r.1).contains(&pt.hit.time)
        {
            d = d.child(
                div()
                    .absolute()
                    .left(relative(ratio(pt.hit.time, r)))
                    .top(relative(1. - norm(pt.value)))
                    .ml(px(-4.))
                    .mt(px(-4.))
                    .size(px(9.))
                    .rounded_full()
                    .bg(p.bg)
                    .border_2()
                    .border_color(color),
            )
        }
    }
    if let Some(st) = sync_time.filter(|&st| st >= r.0 && st <= r.1) {
        d = d.child(
            div()
                .absolute()
                .left(relative(ratio(st, r)))
                .h_full()
                .w(px(1.5))
                .bg(p.blue.opacity(0.68)),
        );
    }
    if !small
        && let Some((threshold, hit_time)) = trigger_overlay
    {
        if let Some(th) = threshold.filter(|v| v.is_finite()) {
            let mut pill = div()
                .absolute()
                .right_1()
                .px_1p5()
                .rounded_sm()
                .bg(p.bg.opacity(0.92))
                .border_1()
                .border_color(p.tx)
                .text_color(p.tx)
                .text_size(px(11.));
            pill = if th > hi {
                pill.top_1().child(mono(format!("阈值 ↑ {}", num(th))))
            } else if th < lo {
                pill.bottom_1().child(mono(format!("阈值 ↓ {}", num(th))))
            } else {
                let y_rel = 1. - norm(th);
                if y_rel > 0.62 {
                    pill.bottom_1()
                } else {
                    pill.top(relative(y_rel.max(0.04)))
                }
                .child(mono(format!("阈值 {}", num(th))))
            };
            d = d.child(pill);
        }
        if let Some(ht) = hit_time.filter(|&ht| ht >= r.0 && ht <= r.1) {
            let x = ratio(ht, r);
            d = d
                .child(
                    div()
                        .absolute()
                        .left(relative(x))
                        .h_full()
                        .w(px(2.))
                        .bg(p.tx),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(relative(x))
                        .ml(px(if x > 0.86 { -40. } else { 4. }))
                        .px_1p5()
                        .rounded_sm()
                        .bg(p.tx)
                        .text_color(p.bg)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("触发"),
                );
        }
    }
    if !small
        && let Some(span) = interval
        && let Some(selected) = stats(series, span)
    {
        let peak = selected.max;
        let x = ratio(peak.hit.time, r);
        d = d.child(
            div()
                .absolute()
                .left(relative(x))
                .top(relative(1. - norm(peak.value)))
                .mt(px(-4.))
                .ml(px(-4.))
                .size(px(9.))
                .rounded_full()
                .bg(p.bg)
                .border_2()
                .border_color(p.bad),
        );
        d = d.child(
            div()
                .absolute()
                .top_1()
                .left(relative(x))
                .ml(px(if x > 0.55 { -130. } else { 10. }))
                .px_2()
                .rounded_sm()
                .bg(p.bg)
                .border_1()
                .border_color(p.bad)
                .text_color(p.bad)
                .text_size(px(12.))
                .child(format!("最大 {}", num(peak.value))),
        );
    }
    d
}

impl Console {
    pub(in crate::desktop) fn trend_log(&self) -> Entity<Lab> {
        if self.offline.visible && let Some(v) = &self.offline.view {
            return v.trend_log.clone();
        }
        self.log()
    }

    pub(in crate::desktop) fn trend_change(&self, cx:&mut Context<Self>, change:impl FnOnce(&mut watch::Session)) {
        if !self.offline.visible {return self.watch_change(cx,change)}
        if let Some(v)=&self.offline.view {
            v.trend_log.update(cx, |l,cx| {
                change(&mut l.sim_mut().watch);
                cx.notify();
            });
            self.regions.waveforms(cx);
            self.regions.refresh(&[Part::Rail],cx);
            cx.notify();
        }
    }

    fn trend_readings(&mut self, show:bool) {
        if self.offline.visible {
            if let Some(v)=&mut self.offline.view {v.readings=show;}
        } else {
            self.pane=show.then_some(Pane::Stats);
        }
    }

    pub(super) fn trend_height(&self,h:f32,cx:&App)->f32 {
        let t=&self.trend_log().read(cx).sim().watch.trend;
        let reserved = if self.offline.visible { 350. } else { self.expanded + 340. };
        safe_trend_height(t.height, h, reserved)
    }
    pub(super) fn trend_view(&self, p: Palette, width: f32, h: f32, cx: &Context<Self>) -> Div {
        let l = self.trend_log().read(cx);
        let a = &l.sim().watch;
        let t = &a.trend;
        let sync_sample = l.analysis().selected.and_then(|row| {
            let sim = l.sim();
            let active_id = t.active();
            if sim.incoming.is_some() {
                // While paused, `row` indexes frozen `l.doc` / `sim.rows` rather than
                // `incoming`. Match via frozen row timestamp + direction to avoid
                // cross-document index drift after ring eviction.
                let (ms, tx) = sim.row_stamp_checked(row)?;
                let find_by_ms = |s: &Series| {
                    let idx = s.points.partition_point(|pt| pt.hit.ms < ms);
                    (idx..s.points.len())
                        .take(8)
                        .map(|k| s.points[k])
                        .take_while(|pt| pt.hit.ms == ms)
                        .find(|pt| pt.hit.tx == tx)
                };
                active_id
                    .and_then(|id| a.series(id))
                    .and_then(find_by_ms)
                    .or_else(|| {
                        t.channels
                            .iter()
                            .filter(|c| t.show(c))
                            .find_map(|c| find_by_ms(a.series(c.map.id)?))
                    })
            } else {
                let total = a.committed.iter().sum();
                active_id
                    .and_then(|id| a.series(id))
                    .and_then(|s| sample_for_row(&l.doc, total, row, s))
                    .or_else(|| {
                        t.channels.iter().filter(|c| t.show(c)).find_map(|c| {
                            sample_for_row(&l.doc, total, row, a.series(c.map.id)?)
                        })
                    })
            }
        });
        let offline = a.replay.is_some();
        let sync_time = a.replay.as_ref().map(|file|file.playhead.get()).or_else(||sync_sample.map(|s|s.hit.time));
        let focus = t.focus;
        let mut body = div()
            .flex()
            .flex_col()
            .min_h_0()
            .w_full()
            .bg(p.bg)
            .border_t_1()
            .border_color(p.edge);
        if focus {
            body = body.flex_1()
        } else {
            let height = self.trend_height(h,cx);
            body = body.flex_shrink_0().h(px(height)).child(
                row()
                    .id("trend-handle")
                    .cursor_row_resize()
                    .w_full()
                    .h(px(9.))
                    .flex_shrink_0()
                    .justify_center()
                    .bg(p.panel)
                    .child(div().w(px(54.)).h(px(4.)).rounded_sm().bg(p.stroke))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, e: &MouseDownEvent, _, _| {
                            s.drag = Some(Resize::Trend(f32::from(e.position.y), height))
                        }),
                    ),
            )
        }
        let mut bar = band(p, 36.).gap_1();
        if width > 660. {
            bar = bar
                .child(head(if focus {
                    "专注分析"
                } else {
                    "数值趋势"
                }))
                .child(sep(p))
        }
        bar = bar.child(choices(
            self.trend_log(),
            btn(
                "nspan",
                t.view.map_or_else(
                    || format!("{} 秒", SPANS[t.span]),
                    |(a,b)| if offline && (b-a).as_secs()>=60 { offline::player::duration((b-a).as_secs_f64()*1000.) }else{format!("{:.3} 秒",(b-a).as_secs_f64())},
                ),
            ),
            SPANS.map(|n| format!("{n} 秒")).to_vec(),
            t.span,
            cx,
            |s, i, _, cx| {
                s.trend_change(cx, |a| {
                    a.trend.span = i;
                    a.trend.view = None;
                    if a.trend.range_mode {
                        a.trend.reset()
                    }
                })
            },
        ));
        bar = bar
            .child(choices(
                self.trend_log(),
                btn("ntrack", if t.single||t.lanes.solo.is_some() {"单通道"}else{"布局"}),
                ["通道与排序…","全部独立","自动叠加（双轴）","按单位分组","恢复分组","叠加 · 独立量程"].map(String::from).into_iter()
                 .chain(t.channels.iter().map(|c|format!("单独观察 · {}",c.map.name))).collect(),
                t.channels.iter().position(|c|Some(c.map.id)==t.lanes.solo).map_or(usize::MAX,|j|j+6),
                cx,|s,i,w,cx|{
                    let Some(i)=i.checked_sub(1) else{return s.track_config(lanes::Source::Text,w,cx)};
                    s.trend_change(cx,|a|{
                    let t=&mut a.trend;t.single=false;
                    if i<3 || i==4 { t.independent=i==4;
                         t.lanes.preset(&lanes::signals(t),if i==4{1}else{i}); }
                    t.lanes.solo=i.checked_sub(5).and_then(|j|t.channels.get(j)).map(|c|c.map.id);
                    if t.lanes.solo.is_some(){t.selected=t.lanes.solo}
                    })
                },
            ))
            .when(
                t.channels
                    .iter()
                    .any(|c| a.series(c.map.id).and_then(|s| s.points.back()).is_some_and(|pt| pt.device_us.is_some())),
                |b| {
                    b.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(4.))
                            .bg(p.panel)
                            .text_size(px(11.))
                            .text_color(p.blue)
                            .child("设备时钟"),
                    )
                },
            )
            .when_some(sync_time, |b, st| {
                b.child(
                    btn(
                        "nsync-center",
                        if width > 860. { "定位选中行" } else { "定位行" },
                    )
                    .tooltip("将波形视口居中至当前日志选中行（不自动打断当前缩放）")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.rate_focus.focus(w, cx);
                        s.trend_change(cx, |a| {
                            let span = a
                                .trend
                                .view
                                .map(|(x, y)| y.saturating_duration_since(x))
                                .unwrap_or_else(|| Duration::from_secs(SPANS[a.trend.span]));
                            let half = span / 2;
                            let start = st.checked_sub(half).unwrap_or(st);
                            a.hold();
                            a.browse(start, span);
                        });
                    })),
                )
            })
            .child(spacer());
        if t.locked {
            bar = bar.child(
                btn(
                    "nfollow",
                    if width > 700. { "恢复跟随" } else { "跟随" },
                )
                .text_color(p.accent)
                .on_click(cx.listener(|s, _, _, cx| s.trend_resume(cx))),
            )
        } else if width > 820. {
            bar = bar.child(div().text_color(p.good).child(if offline {"回放时间"} else {"实时跟随"}))
        }
        bar = bar
            .child(
                mark(
                    btn(
                        "ncursor",
                        if width > 660. {
                            "共享游标"
                        } else {
                            "游标"
                        },
                    ),
                    !t.range_mode && t.pair.is_none(),
                    p,
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    s.trend_change(cx, |a| {
                        a.trend.pair = None;
                        a.trend.range_mode = false;
                        a.trend.clear_markers()
                    })
                })),
            )
            .child(
                mark(btn("ninterval", "区间"), t.range_mode, p).on_click(cx.listener(
                    |s, _, w, cx| {
                        s.trend_readings(f32::from(w.viewport_size().width)>=1200.);
                        s.rate_focus.focus(w, cx);
                        s.trend_log().update(cx, |l, cx| {
                            let sim = l.sim_mut();
                            sim.monitor.page = 2;
                            sim.watch.trend.clear_markers();
                            sim.watch.trend.pair = None;
                            sim.watch.trend.range_mode = true;
                            sim.watch.trend.range = None;
                            cx.notify()
                        });
                        cx.notify()
                    },
                )),
            )
            .child(
                mark(btn("ndual", "A/B"), t.pair.is_some(), p).on_click(cx.listener(
                    |s, _, w, cx| {
                        s.trend_readings(f32::from(w.viewport_size().width)>=1200.);
                        s.rate_focus.focus(w, cx);
                        s.trend_log().update(cx, |l, cx| {
                            let sim = l.sim_mut();
                            sim.monitor.page = 2;
                            let t = &mut sim.watch.trend;
                            t.clear_markers();
                            t.range_mode = false;
                            t.pair = Some(Pair::default());
                            cx.notify()
                        });
                        cx.notify()
                    },
                )),
            )
            .when(!offline, |b| b
            .child(
                mark(
                    btn(
                        "ntrig",
                        if a.num_trigger_hit.is_some_and(|h| h.frozen) {
                            "触发命中"
                        } else if a.num_trigger.is_some() {
                            "触发中"
                        } else {
                            "触发"
                        },
                    )
                    .tooltip("数值级预触发/后触发异常录波（阈值回差 / 斜率）"),
                    t.trigger_open || a.num_trigger.is_some(),
                    p,
                )
                .on_click(cx.listener(|s, _, w, cx| {
                    let seed = {
                        let a = &s.trend_log().read(cx).sim().watch;
                        let t = &a.trend;
                        (!t.trigger_open && t.trigger_inputs.is_none()).then(|| {
                            t.trigger_channel
                                .or_else(|| t.active())
                                .and_then(|id| a.series(id))
                                .and_then(|sr| sr.points.back())
                                .map(|pt| num(pt.value))
                                .unwrap_or_else(|| "4.5".into())
                        })
                    };
                    let inputs = seed.map(|default_val| {
                        [
                            practical::field(&default_val, w, cx),
                            practical::field("0.1", w, cx),
                            practical::field("32", w, cx),
                        ]
                    });
                    s.trend_log().update(cx, |l, cx| {
                        let t = &mut l.sim_mut().watch.trend;
                        t.trigger_open ^= true;
                        t.trigger_note.clear();
                        if t.trigger_open {
                            t.derived_open = false;
                            t.derived_note.clear();
                        }
                        if let Some(inp) = inputs {
                            t.trigger_inputs = Some(inp);
                        }
                        if t.trigger_channel.is_none() {
                            t.trigger_channel = t.active();
                        }
                        cx.notify();
                    });
                    cx.notify();
                })),
            )
            .child(
                mark(
                    btn("nderived", "衍生")
                        .tooltip("新增无损衍生数学通道或实时去噪滤波（原值不受影响）"),
                    t.derived_open || !a.derived.is_empty(),
                    p,
                )
                .on_click(cx.listener(|s, _, w, cx| {
                    let need_inputs = {
                        let t = &s.trend_log().read(cx).sim().watch.trend;
                        !t.derived_open && t.derived_inputs.is_none()
                    };
                    let inputs = need_inputs.then(|| {
                        [practical::field("0.2", w, cx), practical::field("", w, cx)]
                    });
                    s.trend_log().update(cx, |l, cx| {
                        let t = &mut l.sim_mut().watch.trend;
                        t.derived_open ^= true;
                        t.derived_note.clear();
                        if t.derived_open {
                            t.trigger_open = false;
                            t.trigger_note.clear();
                        }
                        if let Some(inp) = inputs {
                            t.derived_inputs = Some(inp);
                        }
                        if t.derived_a.is_none() {
                            t.derived_a = t.channels.first().map(|c| c.map.id);
                        }
                        if t.derived_b.is_none() {
                            t.derived_b = t
                                .channels
                                .get(1)
                                .or_else(|| t.channels.first())
                                .map(|c| c.map.id);
                        }
                        cx.notify();
                    });
                    cx.notify();
                })),
            )
            )
            .child(
                btn(
                    "nfocus",
                    if focus {
                        if width > 760. { "返回日志  Esc" } else { "返回" }
                    } else {
                        "专注"
                    },
                )
                .on_click(cx.listener(
                    |s, _, w, cx| {
                        s.trend_readings(f32::from(w.viewport_size().width)>=1200.);
                        s.rate_focus.focus(w, cx);
                        s.trend_log().update(cx, |l, cx| {
                            let sim = l.sim_mut();
                            sim.monitor.page = 2;
                            sim.watch.trend.focus = !sim.watch.trend.focus;
                            cx.notify()
                        });
                        cx.notify()
                    },
                )),
            )
            .child(
                tool("nclose", I::X, "收起曲线").on_click(cx.listener(|s, _, _, cx| {
                    s.trend_change(cx, |a| {
                        a.trend.reset();
                        a.trend.open = false;
                        a.trend.focus = false
                    })
                })),
            );
        if offline || self.pane != Some(Pane::Stats) {
            bar = bar.child(
                btn("trend-readings", "读数").on_click(cx.listener(|s, _, w, cx| {
                    s.trend_readings(true);
                    s.rate_focus.focus(w, cx);
                    s.trend_log().update(cx, |l, cx| {
                        l.sim_mut().monitor.page = 2;
                        cx.notify()
                    });
                    cx.notify()
                })),
            );
        }
        body = body.child(bar);
        if t.trigger_open && !t.channels.is_empty() {
            let sel_id = t.trigger_channel.unwrap_or_else(|| t.channels[0].map.id);
            let ch_idx = t
                .channels
                .iter()
                .position(|c| c.map.id == sel_id)
                .unwrap_or(0);
            let ch_label = t.channels[ch_idx].map.name.clone();
            let ch_names: Vec<String> = t.channels.iter().map(|c| c.map.name.clone()).collect();
            let kinds = ["高于阈值", "低于阈值", "单步斜率"];
            let armed = a.num_trigger.is_some();
            let mut trig_bar = band(p, 32.)
                .gap_1()
                .child(choices(
                    self.trend_log(),
                    btn("ntrig-ch", ch_label),
                    ch_names,
                    ch_idx,
                    cx,
                    |s, i, _, cx| {
                        s.trend_change(cx, |a| {
                            if let Some(c) = a.trend.channels.get(i) {
                                a.trend.trigger_channel = Some(c.map.id);
                            }
                        })
                    },
                ))
                .child(choices(
                    self.trend_log(),
                    btn("ntrig-kind", kinds[t.trigger_kind.min(2)]),
                    kinds.map(String::from).to_vec(),
                    t.trigger_kind.min(2),
                    cx,
                    |s, i, _, cx| {
                        s.trend_change(cx, |a| a.trend.trigger_kind = i);
                    },
                ));
            if let Some(inputs) = &t.trigger_inputs {
                trig_bar = trig_bar
                    .child(div().text_size(px(12.)).text_color(p.sub).child(if t.trigger_kind == 2 { "|Δy|" } else { "阈值" }))
                    .child(div().w(px(58.)).child(widgets::input(&inputs[0]).small()))
                    .when(t.trigger_kind < 2, |r| {
                        r.child(div().text_size(px(12.)).text_color(p.sub).child("回差"))
                            .child(div().w(px(48.)).child(widgets::input(&inputs[1]).small()))
                    })
                    .child(div().text_size(px(12.)).text_color(p.sub).child("后采"))
                    .child(div().w(px(48.)).child(widgets::input(&inputs[2]).small()));
            }
            let hit_frozen = a.num_trigger_hit.is_some_and(|h| h.frozen);
            if armed {
                if hit_frozen {
                    trig_bar = trig_bar.child(
                        btn("ntrig-rearm", "重新武装")
                            .text_color(p.accent)
                            .tooltip("解除本次冻结并等待下一次异常命中")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.trend_change(cx, |a| {
                                    a.trend.reset();
                                    let cfg = a.num_trigger;
                                    a.set_numeric_trigger(cfg);
                                    a.message = "数值触发已重新武装 · 等待下一次命中".into();
                                });
                            })),
                    );
                }
                trig_bar = trig_bar.child(
                    btn("ntrig-stop", "停止触发")
                        .text_color(p.bad)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.trend_change(cx, |a| a.set_numeric_trigger(None));
                        })),
                );
            } else {
                trig_bar = trig_bar.child(
                    btn("ntrig-arm", "启用触发")
                        .text_color(p.accent)
                        .tooltip("开始监测异常条件 · 输入框内按 Enter 快捷启用")
                        .on_click(cx.listener(|s, _, _, cx| s.submit_numeric_trigger(cx))),
                );
            }
            if !t.trigger_note.is_empty() {
                trig_bar = trig_bar.child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.bad)
                        .child(t.trigger_note.clone()),
                );
            }
            if let Some(hit) = a.num_trigger_hit
                && hit.frozen
            {
                trig_bar = trig_bar
                    .child(spacer())
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.tx)
                            .child(format!("命中 {:.4}", hit.value)),
                    )
                    .child(
                        btn("ntrig-jump", "定位原文")
                            .on_click(cx.listener(|s, _, _, cx| s.trend_jump(cx))),
                    );
            }
            body = body.child(trig_bar);
        }
        if t.derived_open && !t.channels.is_empty() {
            let op_idx = t.derived_op.min(serial_core::dsp::DerivedOp::NAMES.len() - 1);
            let is_binary = op_idx <= 3;
            let needs_param = matches!(op_idx, 8 | 9);
            let ch_names: Vec<String> = t.channels.iter().map(|c| c.map.name.clone()).collect();
            let sel_a = t.derived_a.unwrap_or(t.channels[0].map.id);
            let idx_a = t
                .channels
                .iter()
                .position(|c| c.map.id == sel_a)
                .unwrap_or(0);
            let sel_b = t
                .derived_b
                .unwrap_or_else(|| t.channels.get(1).unwrap_or(&t.channels[0]).map.id);
            let idx_b = t
                .channels
                .iter()
                .position(|c| c.map.id == sel_b)
                .unwrap_or(0);
            let mut d_bar = band(p, 32.)
                .gap_1()
                .child(choices(
                    self.trend_log(),
                    btn("nderived-op", serial_core::dsp::DerivedOp::NAMES[op_idx]),
                    serial_core::dsp::DerivedOp::NAMES
                        .map(String::from)
                        .to_vec(),
                    op_idx,
                    cx,
                    |s, i, w, cx| {
                        s.trend_log().update(cx, |l, cx| {
                            let t = &mut l.sim_mut().watch.trend;
                            t.derived_op = i;
                            if let Some(inp) = &t.derived_inputs {
                                let default_param = if i == 9 { "8" } else { "0.2" };
                                if matches!(i, 8 | 9) {
                                    inp[0].update(cx, |v, cx| v.set_value(default_param, w, cx));
                                }
                            }
                            cx.notify();
                        });
                        cx.notify();
                    },
                ))
                .child(div().text_size(px(12.)).text_color(p.sub).child("A"))
                .child(choices(
                    self.trend_log(),
                    btn("nderived-a", ch_names[idx_a].clone()),
                    ch_names.clone(),
                    idx_a,
                    cx,
                    |s, i, _, cx| {
                        s.trend_change(cx, |a| {
                            if let Some(c) = a.trend.channels.get(i) {
                                a.trend.derived_a = Some(c.map.id);
                            }
                        });
                    },
                ));
            if is_binary {
                d_bar = d_bar
                    .child(div().text_size(px(12.)).text_color(p.sub).child("B"))
                    .child(choices(
                        self.trend_log(),
                        btn("nderived-b", ch_names[idx_b].clone()),
                        ch_names,
                        idx_b,
                        cx,
                        |s, i, _, cx| {
                            s.trend_change(cx, |a| {
                                if let Some(c) = a.trend.channels.get(i) {
                                    a.trend.derived_b = Some(c.map.id);
                                }
                            });
                        },
                    ));
            }
            if let Some(inputs) = &t.derived_inputs {
                if needs_param {
                    d_bar = d_bar
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.sub)
                                .child(if op_idx == 8 { "α" } else { "窗口" }),
                        )
                        .child(div().w(px(48.)).child(widgets::input(&inputs[0]).small()));
                }
                d_bar = d_bar
                    .child(div().text_size(px(12.)).text_color(p.sub).child("单位"))
                    .child(div().w(px(46.)).child(widgets::input(&inputs[1]).small()));
            }
            d_bar = d_bar.child(
                btn("nderived-add", "添加")
                    .text_color(p.accent)
                    .tooltip("添加无损衍生通道 · 输入框内按 Enter 快捷提交")
                    .on_click(cx.listener(|s, _, _, cx| s.submit_derived_channel(cx))),
            );
            if !t.derived_note.is_empty() {
                d_bar = d_bar.child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.bad)
                        .child(t.derived_note.clone()),
                );
            }
            body = body.child(d_bar);
        }
        if focus && !offline {
            body = body.child(
                band(p, 30.)
                    .child("每通道")
                    .child(choices(
                        self.trend_log(),
                        btn("history", capacity_label(t.capacity, t.custom_limit)),
                        ["4 K", "64 K", "128 K", "256 K", "自定义"]
                            .map(str::to_string)
                            .to_vec(),
                        t.capacity,
                        cx,
                        |s, i, w, cx| {
                            if i == 4 {
                                let field = practical::field("65536", w, cx);
                                s.trend_change(cx, |a| a.trend.edit_limit = Some(field));
                                return;
                            }
                            s.trend_change(cx, |a| {
                                a.trend.edit_limit = None;
                                a.trend.capacity = i;
                                if let Some(w) = &mut a.worker {
                                    w.send(serial_app::watch::Action::Capacity(capacity_limit(
                                        i,
                                        a.trend.custom_limit,
                                    )))
                                }
                            })
                        },
                    ))
                    .child("滚轮缩放 · Shift 平移 · 中键拖动"),
            );
            if let Some(field) = &t.edit_limit {
                let limit = field.read(cx).value().trim().parse::<usize>().unwrap_or(0);
                let ok = (1024..=1_000_000).contains(&limit);
                body =
                    body.child(
                        band(p, 32.)
                            .child("每通道 1024–1000000 点")
                            .child(div().w(px(110.)).child(widgets::input(field).small()))
                            .child(btn("cap-apply", "应用").disabled(!ok).on_click(cx.listener(
                                move |s, _, _, cx| {
                                    if ok {
                                        s.trend_change(cx, |a| {
                                            a.trend.custom_limit = limit;
                                            a.trend.capacity = 4;
                                            a.trend.edit_limit = None;
                                            if let Some(w) = &mut a.worker {
                                                w.send(serial_app::watch::Action::Capacity(limit))
                                            }
                                        })
                                    }
                                },
                            )))
                            .child(btn("cap-cancel", "取消").on_click(cx.listener(
                                |s, _, _, cx| s.trend_change(cx, |a| a.trend.edit_limit = None),
                            ))),
                    )
            }
        }
        let Some(r) = a.window() else {
            return body.child(div().p_4().text_color(p.sub).child("等待匹配的数值样本…"));
        };
        let mut tracks = div()
            .id("ntracks")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3();
        use lanes::{Source::Text,Drop};
        let items=lanes::signals(t);
        let groups=t.lanes.rows(&items);
        let mut groups=groups.into_iter().map(|g|g.into_iter().filter_map(|id|t.channels.iter().find(|c| c.map.id==id && t.show(c) && a.series(id).is_some())).collect::<Vec<_>>()).filter(|g|!g.is_empty()).collect::<Vec<_>>();
        let dual=groups.iter().any(|g|g.iter().any(|c|c.map.unit.trim()!=g[0].map.unit.trim()));
        let anchors=groups.iter().map(|g|g[0].map.id).collect::<Vec<_>>();
        for (slot,group) in groups.drain(..).enumerate(){
            let first=group[0].map.id;
            let chosen=group.iter().find(|c|Some(c.map.id)==t.active()).unwrap_or(&group[0]).map.id;
            let mut header=row().gap_1().flex_shrink_0().flex_wrap().child(self.grip(Text,first,p));
            let mut stack=div().relative().flex_1().min_w_0().h_full().overflow_hidden();
            let mut axes=Vec::new();
            let mut scales=std::collections::HashMap::<&str,(f64,f64)>::new();
            let bounds_by_channel: Vec<_> = group.iter().map(|c| {
                a.series(c.map.id).and_then(|v| v.points.plot_limits(r))
            }).collect();
            for (c, limits) in group.iter().zip(&bounds_by_channel) {
                if let Some(auto) = *limits {
                    let (lo,hi)=t.scales.get(&c.map.id).copied().unwrap_or(auto);
                    scales.entry(c.map.unit.trim()).and_modify(|r|{r.0=r.0.min(lo);r.1=r.1.max(hi)}).or_insert((lo,hi));
                }
            }
            let mut chosen_limits=None;
            let mut hit_scales=Vec::new();
            let split_axes=t.independent || (offline && group.len()>1 && group.iter().any(|c|c.map.unit.is_empty()));
            if split_axes && group.len()>1 { header=header.child(div().text_color(p.sub).child("独立量程")); }
            for (j,c) in group.iter().enumerate(){

            let id = c.map.id;
            let col = color(p, &c.map.group);
            let Some(v) = a.series(id) else { continue };
            let selected = match t.cursor {
                Some(c) => aligned(&v.points, c),
                    None if offline => {
                        let source=a.replay.as_ref().map_or(0,|f|f.record.get());
                        let at=v.points.partition_point(|s|s.record<=source as u64);
                        at.checked_sub(1).and_then(|j| v.points.get(j)).copied().ok_or("尚无样本")
                    }
                None => v.points.back().copied().ok_or("无样本"),
            };
            let is_derived = a.derived.iter().any(|d| d.id == id);
            let mut label = row()
                .gap_2()
                .flex_shrink_0()
                .h(px(28.))
                .child(self.tag(Text,id,c.map.name.clone(),col,p,&items,group.len()>1,cx))
                .when(is_derived, |r| {
                    r.child(
                        div()
                            .px_1()
                            .rounded_sm()
                            .bg(p.panel)
                            .border_1()
                            .border_color(p.edge)
                            .text_size(px(11.))
                            .text_color(p.sub)
                            .child("fx"),
                    )
                })
                .child(c.map.unit.clone());
            if let Ok(pt) = selected {
                label = label.child(
                    mono(format!(
                        "{}{}",
                        reading(t,id,pt.value),
                        t.cursor.map(|c| offset(c, pt)).unwrap_or_default()
                    ))
                    .text_color(col)
                    .font_weight(FontWeight::SEMIBOLD),
                )
            }
            if let Err(reason) = selected {
                label = label.child(format!("— {reason}"))
            }
            let mut axis = div()
                .flex()
                .flex_col()
                .justify_between()
                .h_full()
                .w(px(64.))
                .text_size(px(12.))
                .text_color(p.sub);
            let limits = bounds_by_channel[j];
            if let Some(q) = &limits {
                let auto = *q;
                let (lo,hi)=if split_axes {t.scales.get(&id).copied().unwrap_or(auto)}else{scales.get(c.map.unit.trim()).copied().unwrap_or(auto)};
                axis = axis.child(mono(num(hi))).child(mono(num(lo)));
                if focus && group.len()==1 {
                    let scale_selected = match t.scales.get(&id).copied() {
                        None => 0,
                        Some((0., 5.)) => 2,
                        Some((0., 24.)) => 3,
                        Some((-100., 100.)) => 4,
                        Some((l, h)) if (l - auto.0).abs() < 1e-9 && (h - auto.1).abs() < 1e-9 => 1,
                        Some(_) => 5,
                    };
                    label = label.child(choices(
                        self.trend_log(),
                        btn(
                            ("scale", id as usize),
                            if t.scales.contains_key(&id) {
                                "固定量程"
                            } else {
                                "自动量程"
                            },
                        ),
                        ["自动", "锁定当前", "0–5", "0–24", "−100–100", "自定义"]
                            .map(str::to_string)
                            .to_vec(),
                        scale_selected,
                        cx,
                        move |s, i, w, cx| {
                            if i == 5 {
                                let fields = [
                                    practical::field(&lo.to_string(), w, cx),
                                    practical::field(&hi.to_string(), w, cx),
                                ];
                                s.trend_change(cx, |a| a.trend.edit_scale = Some((id, fields)));
                                return;
                            }
                            s.trend_change(cx, |a| {
                                a.trend.edit_scale = None;
                                if i == 0 {
                                    a.trend.scales.remove(&id);
                                } else {
                                    a.trend.scales.insert(
                                        id,
                                        [auto, auto, (0., 5.), (0., 24.), (-100., 100.)][i],
                                    );
                                }
                            })
                        },
                    ))
                }
                if q.0 < lo || q.1 > hi {
                    label = label.child("超量程")
                }
                if group.len()==1 {label = label.flex_1().child(spacer()).child(
                    mono(format!(
                        "最小 {}    最大 {}",
                        num(q.0),
                        num(q.1)
                    ))
                    .text_color(p.sub),
                )
                .when(is_derived || offline, |r| {
                    r.child(
                        Button::new(("ndrop-inline", id as usize))
                            .small()
                            .ghost()
                            .icon(icon(I::X))
                            .tooltip(if offline {"移除通道"} else {"移除衍生通道"})
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.trend_change(cx, |a| a.remove(id));
                            })),
                    )
                })
                }
            }
            if (split_axes && id==chosen) || (!split_axes && !group[..j].iter().any(|x|x.map.unit.trim()==c.map.unit.trim())){
                axes.push(axis.text_color(col).flex_shrink_0());
            }
            header=header.child(label);
            let scale=if split_axes{t.scales.get(&id).copied().or(limits)}else{scales.get(c.map.unit.trim()).copied()};
            if let Some(bounds)=scale{hit_scales.push((id,bounds));}
            if id==chosen {chosen_limits=scale}
            let tone=if t.lanes.hover.is_some_and(|k|k!=id && group.iter().any(|x|x.map.id==k)){col.opacity(0.32)}else{col};
            let trigger_overlay = if let Some(cfg) = a.num_trigger.filter(|cfg| cfg.channel_id == id) {
                let th = match cfg.kind {
                    serial_core::numeric::TriggerKind::Above { threshold, .. }
                    | serial_core::numeric::TriggerKind::Below { threshold, .. } => Some(threshold),
                    serial_core::numeric::TriggerKind::Slope { .. } => None,
                };
                let hit_t = a
                    .num_trigger_hit
                    .filter(|h| h.frozen && h.channel_id == id)
                    .map(|h| h.sample.hit.time);
                Some((th, hit_t))
            } else if t.trigger_open
                && t.trigger_kind < 2
                && t.trigger_channel.or_else(|| t.active()) == Some(id)
            {
                t.trigger_inputs
                    .as_ref()
                    .and_then(|inp| inp[0].read(cx).value().trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                    .map(|th| (Some(th), None))
            } else {
                None
            };
            if limits.is_some(){
                stack=stack.child(plot(charts::hash_id("trend-lane",id),v,r,limits,Some((t,id,scale,j>0,group.len())),if id==chosen {t.range}else{None},sync_time,trigger_overlay,p,tone,false).absolute().inset_0());
            }
            }
            let id=chosen;
            if focus
                && let Some((who, fields)) = &t.edit_scale
                && *who == id
            {
                let [lo, hi] = fields
                    .each_ref()
                    .map(|e| e.read(cx).value().trim().parse::<f64>().unwrap_or(f64::NAN));
                let ok = lo.is_finite() && hi.is_finite() && lo < hi;
                tracks = tracks.child(
                    row()
                        .flex_shrink_0()
                        .child("下限")
                        .child(div().w(px(96.)).child(widgets::input(&fields[0]).small()))
                        .child("上限")
                        .child(div().w(px(96.)).child(widgets::input(&fields[1]).small()))
                        .child(
                            btn(("apply-scale", id as usize), "应用")
                                .disabled(!ok)
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        if ok {
                                            s.trend_change(cx, |a| {
                                                a.trend.scales.insert(id, (lo, hi));
                                                a.trend.edit_scale = None
                                            })
                                        }
                                    },
                                )),
                        )
                        .when(!ok, |r| {
                            r.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.bad)
                                    .child("下限须小于上限且为有限数值"),
                            )
                        })
                        .child(
                            btn(("cancel-scale", id as usize), "取消").on_click(cx.listener(
                                |s, _, _, cx| s.trend_change(cx, |a| a.trend.edit_scale = None),
                            )),
                        ),
                );
            }
            let bounds = std::rc::Rc::new(std::cell::Cell::new((0f32, 1f32, 0f32, 1f32)));
            let measure = bounds.clone();
            let limits=chosen_limits;
            let pos = move |x: Pixels, y: Pixels| {
                let (left, w, top, h) = bounds.get();
                (
                    r.0 + r.1
                        .saturating_duration_since(r.0)
                        .mul_f32(((f32::from(x) - left) / w.max(1.)).clamp(0., 1.)),
                    r.1.saturating_duration_since(r.0).mul_f32(7. / w.max(1.)),
                    limits.map(|(lo, hi)| (lo, hi, 1. - (f32::from(y) - top) / h.max(1.))),
                )
            };
            let pick=move |s:&Console,hit:ChartHit,cx:&App|{
                let watch=&s.trend_log().read(cx).sim().watch;
                if hit_scales.len()<2 || watch.trend.pair.is_some() || watch.trend.range_mode{return (id,hit)}
                let Some((_,_,y))=hit.2 else{return (id,hit)};
                hit_scales.iter().filter_map(|&(key,(lo,hi))|{
                    let p=nearest(&watch.series(key)?.points,hit.0)?;
                    Some(((normalized(p.value,lo,hi)-y).abs(),key,(hit.0,hit.1,Some((lo,hi,y)))))
                }).min_by(|a,b|a.0.total_cmp(&b.0)).map_or((id,hit),|(_,key,h)|(key,h))
            };
            let pick_down=pick.clone();
            let wheel = pos.clone();
            let mid = pos.clone();
            let down = pos.clone();
            let chart = self.zone(Text,Drop::Overlay(first),stack,p,cx)
            .id(("trace", id as usize))
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                let at = wheel(e.position.x, e.position.y).0;
                let delta = e.delta.pixel_delta(px(22.));
                let v = f32::from(if delta.y == px(0.) { delta.x } else { delta.y });
                let frac = ratio(at, r);
                let len = r.1.saturating_duration_since(r.0).as_secs_f32();
                let zoom = if e.modifiers.shift {
                    len
                } else {
                    (len * if v > 0. { 0.8 } else { 1.25 }).clamp(0.01, 86400.)
                };
                let shift = if e.modifiers.shift {
                    len * v.signum() * 0.12
                } else {
                    0.
                };
                let begin = (at + Duration::from_secs_f32(shift.max(0.)))
                    .checked_sub(Duration::from_secs_f32(zoom * frac + (-shift).max(0.)))
                    .unwrap_or(r.0);
                s.trend_change(cx, |a| a.browse(begin, Duration::from_secs_f32(zoom)));
                cx.stop_propagation()
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    let at = mid(e.position.x, e.position.y).0;
                    s.trend_change(cx, |a| a.trend.pan = Some((at, r)))
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|s, _, _, cx| s.trend_change(cx, |a| a.trend.pan = None)),
            )
            .on_mouse_up_out(
                MouseButton::Middle,
                cx.listener(|s, _, _, cx| s.trend_change(cx, |a| a.trend.pan = None)),
            )
            .cursor_pointer()
            .child(
                canvas(
                    move |b, _, _| {
                        measure.set((
                            b.origin.x.into(),
                            b.size.width.into(),
                            b.origin.y.into(),
                            b.size.height.into(),
                        ))
                    },
                    |_, _, _, _| (),
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.rate_focus.focus(w, cx);
                    let (id,hit)=pick_down(s,down(e.position.x,e.position.y),cx);
                        s.point_at(id,hit,true,cx);
                        let t = &s.trend_log().read(cx).sim().watch.trend;
                        if t.pair.is_none() && (e.click_count >= 2 || (s.offline.visible && !t.range_mode && !t.focus)) {
                        s.trend_jump(cx)
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                let hit = pos(e.position.x, e.position.y);
                if let Some((anchor, _)) = s.trend_log().read(cx).sim().watch.trend.pan {
                    let begin = (r.0 + anchor.saturating_duration_since(hit.0))
                        .checked_sub(hit.0.saturating_duration_since(anchor))
                        .unwrap_or(r.0);
                    s.trend_change(cx, |a| a.browse(begin, r.1 - r.0))
                } else {
                    let (id,hit)=pick(s,hit,cx);
                        s.point_at(id, hit, false, cx)
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.finish_brush(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.finish_brush(cx)),
            );
            let axis=axes.remove(0);
            let min=if focus {138.}else{82.};
            let lane=div().flex().flex_col().min_h(px(min))
                .map(|d|if let Some(&size)=t.lanes.heights.get(&first){d.h(px(size.max(min))).flex_shrink_0()}else{d.flex_1()})
                .child(header)
                .child(row().w_full().min_h_0().flex_1().child(axis).child(chart).when(dual,|d|d.child(axes.pop().unwrap_or_else(||div().w(px(64.))).items_end())));
            let height=Rc::new(std::cell::Cell::new(0.));
            let copy=height.clone();
            let lane=lane.relative().child(canvas(move|b,_,_|copy.set(f32::from(b.size.height)),|_,_,_,_|{}).absolute().inset_0());
            tracks=tracks.child(self.zone(Text,Drop::Before(first),div().h(px(7.)).w_full().flex_shrink_0(),p,cx))
                .child(shift::reorder(("track-order",first as usize),slot,true,lane))
                .child(self.zone(Text,anchors.get(slot+1).copied().map_or(Drop::End,Drop::Before),div().h(px(6.)).flex_shrink_0().cursor_row_resize().hover(move|d|d.bg(p.accent.opacity(0.35)))
                    .on_mouse_down(MouseButton::Left,cx.listener(move|s,e:&MouseDownEvent,_,cx|{
                        s.drag=Some(Resize::Lane(first,f32::from(e.position.y),height.get()));cx.stop_propagation()
                    })),p,cx));
        }
        tracks=tracks.child(self.zone(Text,Drop::End,div().h(px(9.)).w_full().flex_shrink_0(),p,cx));
        if focus
            && let Some(v) = t.active().and_then(|id| a.series(id))
            && let (Some(first), Some(last)) = (v.points.front(), v.points.back())
            && last.hit.time > first.hit.time
        {
            let full = (first.hit.time, last.hit.time);
            let bounds = std::rc::Rc::new(std::cell::Cell::new((0f32, 1f32)));
            let b = bounds.clone();
            let nav = bounds.clone();
            tracks = tracks.child(
                row()
                    .h(px(40.))
                    .flex_shrink_0()
                    .child(
                        btn("overview", "全部").on_click(cx.listener(move |s, _, _, cx| {
                            s.trend_change(cx, |a| a.browse(full.0, full.1 - full.0))
                        })),
                    )
                    .child(
                        plot(
                            charts::hash_id("trend-overview", t.active().unwrap()),
                            v,
                            full,
                            v.points.plot_limits(full),
                            Some((t, t.active().unwrap(),None,false,1)),
                            Some(r),
                            sync_time,
                            None,
                            p,
                            p.accent,
                            true,
                        )
                        .id("overview-track")
                        .child(
                            canvas(
                                move |r, _, _| b.set((r.origin.x.into(), r.size.width.into())),
                                |_, _, _, _| (),
                            )
                            .absolute()
                            .size_full(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                                let (x, w) = bounds.get();
                                let at = full.0
                                    + (full.1 - full.0).mul_f32(
                                        ((f32::from(e.position.x) - x) / w.max(1.)).clamp(0., 1.),
                                    );
                                let tol = (full.1 - full.0).mul_f32(7. / w.max(1.));
                                let edge = if distance(at, r.0) <= tol {
                                    1
                                } else if distance(at, r.1) <= tol {
                                    2
                                } else {
                                    0
                                };
                                s.trend_change(cx, |a| {
                                    if e.click_count >= 2 {
                                        a.browse(full.0, full.1.saturating_duration_since(full.0));
                                        return;
                                    }
                                    if edge == 0 {
                                        let span = r.1.saturating_duration_since(r.0);
                                        a.browse(
                                            at.checked_sub(span / 2).unwrap_or(full.0),
                                            span,
                                        )
                                    }
                                    a.trend.navigator = Some((r.0, r.1, edge))
                                })
                            }),
                        )
                        .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                            let Some((lo, hi, edge)) = s.trend_log().read(cx).sim().watch.trend.navigator
                            else {
                                return;
                            };
                            let (x, w) = nav.get();
                            let at = full.0
                                + full.1.saturating_duration_since(full.0).mul_f32(
                                    ((f32::from(e.position.x) - x) / w.max(1.)).clamp(0., 1.),
                                );
                            let nav_span = hi.saturating_duration_since(lo);
                            s.trend_change(cx, |a| match edge {
                                1 => a.browse(at.min(hi), hi.saturating_duration_since(at)),
                                2 => a.browse(lo, at.saturating_duration_since(lo)),
                                _ => a.browse(
                                    at.checked_sub(nav_span / 2).unwrap_or(full.0),
                                    nav_span,
                                ),
                            })
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|s, _, _, cx| {
                                s.trend_change(cx, |a| a.trend.navigator = None)
                            }),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(|s, _, _, cx| {
                                if s.trend_log().read(cx).sim().watch.trend.navigator.is_some() {
                                    s.trend_change(cx, |a| a.trend.navigator = None)
                                }
                            }),
                        ),
                    ),
            );
        }
        let mut labels = row()
            .pl(px(44.))
            .pr(px(if dual {64.}else{12.}))
            .justify_between()
            .text_size(px(12.))
            .text_color(p.sub)
            .flex_shrink_0();
        if let Some(end) = a.end_point() {
            let span = r.1.saturating_duration_since(r.0);
            for i in 0..=4 {
                let at = r.0 + span.mul_f32(i as f32 / 4.);
                let label = if let Some(file) = &a.replay {
                    let elapsed=at.saturating_duration_since(file.bounds.0);
                    if span < Duration::from_millis(100) {
                        offline::player::precise_duration(elapsed.as_nanos() as u64)
                    } else { offline::player::duration(elapsed.as_millis() as f64) }
                } else {
                    clock_text(end.hit.ms.saturating_sub(end.hit.time.saturating_duration_since(at).as_millis() as u64))
                };
                labels = labels.child(mono(label))
            }
        }
        if focus {
            tracks =
                tracks.child(
                    row().justify_center().flex_shrink_0().child(
                        mono(t.cursor.map_or_else(
                            || "移动鼠标查看读数".into(),
                            |cur| sample_time(a,cur),
                        ))
                        .px_2()
                        .bg(if t.cursor.is_some() { p.ink } else { p.bg })
                        .text_color(if t.cursor.is_some() { p.bg } else { p.sub })
                        .rounded_sm(),
                    ),
                );
        }
        let summary = match t.pair.map(|v| v.points) {
            Some([Some(a), Some(b)]) => format!("Δt {:+.3} ms", delta_ms(a, b)),
            _ => format!("{} 个通道", t.channels.iter().filter(|c| t.show(c)).count()),
        };
        body.child(tracks).child(labels).child(
            band(p, 30.)
                .text_size(px(12.))
                .child(if let Some(cur) = t.cursor {
                    mono(sample_time(a,cur)).text_color(p.accent)
                } else {
                    mono(if offline {"回放时间"} else {"UTC"})
                })
                .child(if a.num_trigger_hit.is_some_and(|h| h.frozen) {
                    div()
                        .text_color(p.tx)
                        .child("触发已冻结 · 点击「恢复跟随」或按 End 自动重新武装")
                } else if let Some(pair) = t.pair {
                    div().child(if pair.points[0].is_none() {
                        "点击曲线放置 A"
                    } else if pair.points[1].is_none() {
                        "同一轨道点击放置 B"
                    } else {
                        "A / B 切换 · ← → 微调 · Shift ×10"
                    })
                } else if t.range_mode {
                    div().child("拖动选择区间 · 点击极值定位")
                } else if t.locked {
                    div().child("已锁定 · ← → 逐点移动 · Enter 定位")
                } else if a.num_trigger.is_some() {
                    div().text_color(p.accent).child("数值触发已武装 · 等待异常命中")
                } else {
                    div().child(if offline && !focus {"单击曲线定位原文"} else {"单击锁定游标，双击定位原文"})
                })
                .child(spacer())
                .child(summary),
        )
    }
    fn point_at(&self, id: u64, (at, tol, limits): ChartHit, down: bool, cx: &mut Context<Self>) {
        let prev_sel = self.trend_log().read(cx).sim().watch.trend.selected;
        let a = &self.trend_log().read(cx).sim().watch;
        let t = &a.trend;
        if (t.drag.is_some() || (t.pair.is_some() && t.cursor.is_some())) && t.active() != Some(id)
        {
            return;
        }
        if !down
            && t.drag.is_none()
            && ((t.locked && t.cursor.is_some()) || t.range_mode || t.pair.is_some())
        {
            return;
        }
        let Some(pt) = a.series(id).and_then(|v| {
            let (lo, hi, y) = limits?;
            let points = &v.points;
            let time = nearest(points, at)?.hit.time;
            // Equal timestamps share one x coordinate. Resolve by distance to the rendered value.
            let start = points.partition_point(|p| p.hit.time < time);
            let end = points.partition_point(|p| p.hit.time <= time);
            let dy = |s: &Sample| (normalized(s.value, lo, hi) - y).abs();
            points
                .range(start..end)
                .min_by(|a, b| dy(a).total_cmp(&dy(b)))
                .copied()
        }) else {
            return;
        };
        if t.pair.is_some() && distance(pt.hit.time, at) > tol {
            return;
        }
        if !down
            && t.cursor
                .is_some_and(|q| q.hit.end == pt.hit.end && q.hit.tx == pt.hit.tx)
            && t.active() == Some(id)
        {
            return;
        }
        // A hover changes only the cursor and its readings. Keep the file
        // list, toolbar and its selection surface out of the repaint.
        if a.replay.is_some() && !down && t.drag.is_none() {
            self.trend_log().update(cx, |l,_| {
                let t=&mut l.sim_mut().watch.trend;
                t.cursor=Some(pt);
                t.selected=Some(id);
            });
            self.regions.waveforms(cx);
            return;
        }
        self.trend_change(cx, |a| {
            if down {
                a.hold();
                if let Some(pair) = &mut a.trend.pair {
                    pair.active = pair.hit(at, tol);
                    a.trend.drag = Some(at)
                }
                if a.trend.range_mode {
                    let here = pt.hit.time;
                    let anchor = if let Some((x, y)) = a.trend.range {
                        if distance(x, at) <= tol {
                            y
                        } else if distance(y, at) <= tol {
                            x
                        } else {
                            here
                        }
                    } else {
                        here
                    };
                    a.trend.drag = Some(anchor)
                }
            }
            let t = &mut a.trend;
            t.cursor = Some(pt);
            t.selected = Some(id);
            if let Some(pair) = &mut t.pair {
                pair.points[pair.active] = Some(pt)
            } else if let Some(x) = t.drag {
                let y = pt.hit.time;
                t.range = Some((x.min(y), x.max(y)))
            }
        });
        if down && prev_sel != Some(id) && self.trend_log().read(cx).sim().watch.trend.fft_open {
            self.compute_fft_async(cx);
        }
    }
    fn finish_brush(&self, cx: &mut Context<Self>) {
        let need_fft = {
            let t = &self.trend_log().read(cx).sim().watch.trend;
            t.drag.is_some() && t.fft_open
        };
        if self.trend_log().read(cx).sim().watch.trend.drag.is_some() {
            self.trend_change(cx, |a| a.trend.drag = None);
            if need_fft {
                self.compute_fft_async(cx);
            }
        }
    }
    pub(in crate::desktop) fn trend_resume(&self, cx: &mut Context<Self>) {
        self.trend_log().update(cx, |l, cx| {
            let w = &mut l.sim_mut().watch;
            w.trend.reset();
            if w.num_trigger_hit.is_some_and(|h| h.frozen) {
                let cfg = w.num_trigger;
                w.set_numeric_trigger(cfg);
            }
            if w.replay.is_none() {l.resume(cx);}
            cx.notify()
        });
        cx.notify()
    }
    pub(in crate::desktop) fn trend_jump(&mut self, cx: &mut Context<Self>) {
        if self.offline.visible {
            if let Some(v) = &mut self.offline.view
                && let Some(point) = v.trend_log.read(cx).sim().watch.trend.cursor
                {
                if !v.locate(point.record as usize){
                    self.offline.notice=format!("源行 {} 已被筛选隐藏，请重置筛选",v.data.row_number(point.record as usize));
                    cx.notify();return;
                }
                v.trend_log.update(cx, |l,_|l.sim_mut().watch.trend.focus=false);
                self.regions.waveforms(cx);
                cx.notify();
            }
            return;
        }
        self.trend_log().update(cx, |l, cx| {
            if let Some(pt) = l.sim().watch.trend.cursor {
                l.sim_mut().watch.trend.focus = false;
                l.watch_locate(pt.hit, pt.len, cx)
            }
        });
        cx.notify()
    }

    pub(in crate::desktop) fn submit_numeric_trigger(&mut self, cx: &mut Context<Self>) {
        let parsed = {
            let l = self.trend_log().read(cx);
            let tr = &l.sim().watch.trend;
            let cid = tr
                .trigger_channel
                .filter(|id| tr.channels.iter().any(|c| c.map.id == *id))
                .or_else(|| tr.active());
            tr.trigger_inputs.as_ref().zip(cid).and_then(|(inp, cid)| {
                let val = inp[0]
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())?;
                let hyst = inp[1]
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(0.0);
                let post = inp[2]
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .unwrap_or(32)
                    .min(4096);
                let kind = match tr.trigger_kind {
                    1 => serial_core::numeric::TriggerKind::Below {
                        threshold: val,
                        hysteresis: hyst,
                    },
                    2 => serial_core::numeric::TriggerKind::Slope { delta: val.abs() },
                    _ => serial_core::numeric::TriggerKind::Above {
                        threshold: val,
                        hysteresis: hyst,
                    },
                };
                Some(serial_core::numeric::TriggerConfig {
                    channel_id: cid,
                    kind,
                    hold_ms: 0,
                    post_samples: post,
                })
            })
        };
        self.trend_change(cx, |a| {
            if let Some(cfg) = parsed {
                a.trend.reset();
                a.trend.trigger_note.clear();
                a.set_numeric_trigger(Some(cfg));
                a.message = "数值触发已武装 · 等待异常条件命中".into();
            } else {
                a.trend.trigger_note = "请填写有效阈值（有限数值）".into();
                a.message = a.trend.trigger_note.clone();
            }
        });
    }

    pub(in crate::desktop) fn submit_derived_channel(&mut self, cx: &mut Context<Self>) {
        let req = {
            let l = self.trend_log().read(cx);
            let tr = &l.sim().watch.trend;
            let op_i = tr.derived_op;
            let param = tr
                .derived_inputs
                .as_ref()
                .and_then(|inp| inp[0].read(cx).value().trim().parse::<f64>().ok())
                .unwrap_or(if op_i == 9 { 8.0 } else { 0.2 });
            let unit = tr
                .derived_inputs
                .as_ref()
                .map(|inp| inp[1].read(cx).value().to_string())
                .unwrap_or_default();
            let op = serial_core::dsp::DerivedOp::from_index(op_i, param);
            let a_id = tr
                .derived_a
                .filter(|id| tr.channels.iter().any(|c| c.map.id == *id))
                .or_else(|| tr.channels.first().map(|c| c.map.id));
            let b_id = op
                .is_binary()
                .then(|| {
                    tr.derived_b
                        .filter(|id| tr.channels.iter().any(|c| c.map.id == *id))
                        .or_else(|| {
                            tr.channels
                                .get(1)
                                .or_else(|| tr.channels.first())
                                .map(|c| c.map.id)
                        })
                })
                .flatten();
            a_id.map(|a_id| (op, a_id, b_id, unit))
        };
        self.trend_change(cx, |a| {
            if let Some((op, a_id, b_id, unit)) = req {
                if let Err(e) = a.add_derived(op, a_id, b_id, unit) {
                    a.trend.derived_note = e.clone();
                    a.message = e;
                } else {
                    a.trend.derived_note.clear();
                    a.trend.derived_open = false;
                }
            } else {
                a.trend.derived_note = "请先添加至少 1 个源通道".into();
            }
        });
    }

    fn flash_copy(&self, tag: &'static str, cx: &mut Context<Self>) {
        let log = self.trend_log();
        let now = Instant::now();
        log.update(cx, |l, cx| {
            l.sim_mut().watch.trend.copy_flash = Some((tag, now));
            cx.notify();
        });
        cx.notify();
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1650))
                .await;
            let _ = weak.update(cx, |_, cx| {
                log.update(cx, |l, cx| {
                    let t = &mut l.sim_mut().watch.trend;
                    if t.copy_flash == Some((tag, now)) {
                        t.copy_flash = None;
                        cx.notify();
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::desktop) fn compute_fft_async(&self, cx: &mut Context<Self>) {
        let log = self.trend_log();
        let req = log.update(cx, |l, cx| {
            let a = &mut l.sim_mut().watch;
            let scope = a
                .trend
                .pair
                .and_then(Pair::span)
                .or(a.trend.range)
                .or_else(|| a.window())?;
            let id = a.trend.active()?;
            let series = a.series(id)?.clone();
            let window = a.trend.fft_window;
            let key = (id, scope.0, scope.1, window, series.points.len());
            a.trend.fft_rev = a.trend.fft_rev.wrapping_add(1);
            let rev = a.trend.fft_rev;
            a.trend.fft_key = Some(key);
            a.trend.fft_busy = true;
            a.trend.fft_hover = None;
            cx.notify();
            Some((rev, series, scope, window))
        });
        let Some((rev, series, scope, window)) = req else {
            return;
        };
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_spawn(async move {
                    serial_core::dsp::compute_fft(&series, scope, window).map(Arc::new)
                })
                .await;
            log.update(cx, |l, cx| {
                let t = &mut l.sim_mut().watch.trend;
                if t.fft_rev == rev && t.fft_busy {
                    t.fft_busy = false;
                    t.fft_result = result;
                    cx.notify();
                }
            });
            let _ = weak.update(cx, |s,cx| {
                if s.trend_log() == log {s.regions.waveforms(cx);}
            });
        })
        .detach();
    }

    pub(super) fn trend_detail(&self, mut d: Div, p: Palette, cx: &Context<Self>) -> Div {
        let l = self.trend_log().read(cx);
        let a = &l.sim().watch;
        let offline = a.replay.is_some();
        let time_source = if offline {"replay_ms"} else {"host_batch"};
        if offline && !a.message.is_empty() {
            d = d.child(div().text_color(p.sub).child(a.message.clone()));
        }
        let t = &a.trend;
        let Some(scope) = t
            .pair
            .and_then(Pair::span)
            .or(t.range)
            .or_else(|| a.window())
        else {
            return d.child("等待样本");
        };
        if let Some(pair) = t.pair {
            let doc = l.sim().incoming.as_ref().unwrap_or(&l.doc);
            let total = a.committed.iter().sum();
            let mut bar = row().child(head("双游标")).child(spacer());
            if pair.span().is_some() {
                bar = bar.child(btn("swap-ab", "交换").on_click(cx.listener(|s, _, w, cx| {
                    s.rate_focus.focus(w, cx);
                    s.trend_change(cx, |a| {
                        if let Some(pair) = &mut a.trend.pair {
                            pair.points.swap(0, 1);
                            pair.active = 1 - pair.active
                        }
                    });
                })));
            }
            d = d.child(bar.child(btn("clear-ab", "清除").on_click(
                cx.listener(|s, _, _, cx| s.trend_change(cx, |a| a.trend.clear_markers())),
            )));
            d = d.child(
                div()
                    .text_color(p.sub)
                    .text_size(px(12.))
                    .child(if offline {"回放相对时间 · 对应文件源行"} else {"上位机批次时间 UTC · 同批次不代表同步"}),
            );
            for (i, pt) in pair.points.into_iter().enumerate() {
                let label = ["A", "B"][i];
                let Some(pt) = pt else {
                    d = d.child(format!(
                        "{label}   点击{}曲线放置",
                        if i == 1 { "同一轨道" } else { "" }
                    ));
                    continue;
                };
                let off = a
                    .window()
                    .is_some_and(|(x, y)| !(x..=y).contains(&pt.hit.time));
                let mut r = row()
                    .child(
                        mark(
                            btn(("marker", i), format!("{label}  {}", sample_time(a,pt))),
                            i == pair.active,
                            p,
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.rate_focus.focus(w, cx);
                            s.trend_change(cx, |a| a.trend.select_marker(i))
                        })),
                    )
                    .child(spacer());
                if off {
                    r = r.child("窗外")
                }
                d = d.child(if offline || source(doc, total, pt).is_some() {
                    r.child(btn(("jump-marker", i), "定位原文").on_click(cx.listener(
                        move |s, _, w, cx| {
                            s.rate_focus.focus(w, cx);
                            s.trend_change(cx, |a| a.trend.select_marker(i));
                            s.trend_jump(cx)
                        },
                    )))
                } else {
                    r.child("原文不可用")
                });
            }
            if let [Some(left), Some(right)] = pair.points {
                let dt = delta_ms(left, right);
                d = d.child(head(format!("Δt  {dt:+.3} ms  ·  B − A")));
                if dt == 0. {
                    d = d.child("同批次 · 时间差不可细分")
                }
                let mut csv = String::from(
                    "channel,unit,a_time_ms,b_time_ms,delta_ms,a_record,b_record,a_segment,b_segment,a_value,b_value,delta_value,a_offset_ms,b_offset_ms,status,time_source,a_match,b_match,a_source,b_source\r\n",
                );
                for ch in t.channels.iter().filter(|c| t.show(c)) {
                    use std::fmt::Write;
                    let series = a.series(ch.map.id);
                    let read = |c| series.ok_or("无样本").and_then(|s| aligned(&s.points, c));
                    let (x, y) = (read(left), read(right));
                    let (diff, status) = match (x, y) {
                        (Ok(x), Ok(y)) if x.segment != y.segment => (None, "跨连接"),
                        (Ok(x), Ok(y)) => {
                            let gap=series.is_some_and(|v|{
                        let low=x.record.min(y.record);
                        let high=x.record.max(y.record);
                        let i=v.points.partition_point(|p|p.record<=low);
                        let j=v.points.partition_point(|p|p.record<=high);
                        v.points.range(i..j).any(|q|q.gap)
                    });
                    let v = y.value - x.value;
                            if !v.is_finite() {
                                (None, "超出范围")
                            } else {
                                if gap { (None,"中间有断点") } else { (Some(v),"连续") }
                            }
                        }
                        _ => (None, "缺样"),
                    };
                    let val = |c, q: Result<Sample, &str>| match q {
                        Ok(v) => format!("{}{}", num(v.value), offset(c, v)),
                        Err(e) => format!("— {e}"),
                    };
                    let delta = diff.map(num).unwrap_or_else(|| "—".into());
                    d = d
                        .child(rule(p))
                        .child(
                            row()
                                .child(
                                    head(ch.map.name.clone()).text_color(color(p, &ch.map.group)),
                                )
                                .child(spacer())
                                .child(format!("Δ {delta} {} · {status}", ch.map.unit)),
                        )
                        .child(mono(format!("A {}   B {}", val(left, x), val(right, y))));
                    let field = |q: Result<Sample, &str>, f: fn(Sample) -> String| {
                        q.map(f).unwrap_or_default()
                    };
                    let shift = |c, q: Result<Sample, &str>| {
                        q.map(|v| delta_ms(c, v).to_string()).unwrap_or_default()
                    };
                    let state = |c: Sample, q: Result<Sample, &'static str>| match q {
                        Ok(v) if v.record == c.record => "exact",
                        Ok(_) => "nearest",
                        Err(e) => e,
                    };
                    let raw = |q: Result<Sample, &str>| {
                        if q.is_ok_and(|v| offline || source(doc, total, v).is_some()) {
                            "available"
                        } else {
                            "unavailable"
                        }
                    };
                    let _ = write!(
                        csv,
                        "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{time_source},{},{},{},{}\r\n",
                        quote(&ch.map.name),
                        quote(&ch.map.unit),
                        left.hit.ms,
                        right.hit.ms,
                        dt,
                        field(x, |v| v.record.to_string()),
                        field(y, |v| v.record.to_string()),
                        field(x, |v| v.segment.to_string()),
                        field(y, |v| v.segment.to_string()),
                        field(x, |v| v.value.to_string()),
                        field(y, |v| v.value.to_string()),
                        diff.map(|v| v.to_string()).unwrap_or_default(),
                        shift(left, x),
                        shift(right, y),
                        status,
                        state(left, x),
                        state(right, y),
                        raw(x),
                        raw(y)
                    );
                }
                let copy = csv.clone();
                let ab_copied = t.copied_recently("ab");
                d = d.child(
                    row()
                        .child(
                            btn("copy-ab", if ab_copied { "已复制" } else { "复制测量" })
                                .when(ab_copied, |b| b.text_color(p.good))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    s.flash_copy("ab", cx);
                                })),
                        )
                        .child(btn("save-ab", "测量 CSV").on_click(
                            cx.listener(move |s, _, _, cx| s.save_measurement(csv.clone(), cx)),
                        )),
                );
                if let Some(c) = t.channels.iter().find(|c| Some(c.map.id) == t.active())
                    && let Some(series) = a.series(c.map.id)
                    && t.drag.is_none() && let Some(ext) = interval_metrics(series, scope)
                {
                    d = append_extended_metrics(d, ext, &c.map.unit, p);
                }
            } else {
                return d;
            }
        } else {
            let mut top = row()
                .child(head(if t.range.is_some() {
                    "区间统计"
                } else {
                    "共享游标"
                }))
                .child(spacer());
            if t.range.is_some() {
                top = top.child(btn("clear-range", "清除区间").on_click(
                    cx.listener(|s, _, _, cx| s.trend_change(cx, |a| a.trend.clear_markers())),
                ))
            } else if t.locked {
                top =
                    top.child(btn("free-n", "解除锁定").on_click(
                        cx.listener(|s, _, _, cx| s.trend_change(cx, |a| a.trend.reset())),
                    ))
            }
            d = d.child(rule(p)).child(top).child(
                div()
                    .text_size(px(12.))
                    .text_color(p.sub)
                    .child(if offline {"回放相对时间 · 对应文件源行"} else {"上位机批次时间 · 同批次不代表同步"}),
            );
            if let Some((lo, hi)) = t.range {
                let Some(c) = t.channels.iter().find(|c| Some(c.map.id) == t.active()) else {
                    return d;
                };
                if let Some(series) = a.series(c.map.id)
                    && let Some(q) = stats(series, scope)
                {
                    let (first, last) = (q.first, q.last);
                    d = d.child(format!(
                        "有效相邻间隔合计 {} · 断点 {}",
                        if q.count > 1 && q.covered > Duration::ZERO {
                            format!("{:.3} s", q.covered.as_secs_f64())
                        } else {
                            "—".into()
                        },
                        q.breaks
                    ));
                    if q.intervals > 0 {
                        d = d.child(format!(
                            "有效平均间隔 {:.3} ms",
                            q.covered.as_secs_f64() * 1000. / q.intervals as f64
                        ))
                    }
                    for ch in t
                        .channels
                        .iter()
                        .filter(|ch| t.show(ch) && Some(ch.map.id) != t.active())
                    {
                        if let Some(v) = a.series(ch.map.id).and_then(|v| stats(v, scope)) {
                            d = d.child(format!(
                                "{} · 均值 {} · RMS {} {}",
                                ch.map.name,
                                num(v.avg),
                                num(v.rms),
                                ch.map.unit
                            ))
                        }
                    }
                    if q.flags != 0 {
                        d = d.child(
                            div().text_color(p.tx).child(
                                q.reasons
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, v)| **v > 0)
                                    .map(|(i, v)| format!("{} ×{}", reasons(1 << i, false), v))
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            ),
                        )
                    }
                    // Use the recorded wall times for display, monotonic time for elapsed duration.
                    d = d
                        .child(mono(format!(
                            "{}  →  {}",
                            sample_time(a,first),
                            sample_time(a,last)
                        )))
                        .child(row().child(head(c.map.name.clone())).child(spacer()).child(
                            format!("{:.3} s   ·   {} 个样本", (hi - lo).as_secs_f64(), q.count),
                        ))
                        .child(rule(p));
                    for (i, (name, val, point)) in [
                        ("最大值", q.max.value, Some(q.max)),
                        ("最小值", q.min.value, Some(q.min)),
                        ("平均值", q.avg, None),
                        ("均方根", q.rms, None),
                        ("标准差", q.stddev, None),
                        ("最大相邻变化", q.change, None),
                        ("峰峰值", q.max.value - q.min.value, None),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let mut r = row()
                            .h_8()
                            .gap_2()
                            .child(name)
                            .child(
                                mono(format!("{} {}", num(val), c.map.unit))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if i == 0 { p.bad } else { p.ink }),
                            )
                            .child(spacer());
                        if let Some(pt) = point {
                            r = r.child(
                                btn(("nextreme", i), sample_time(a,pt))
                                    .text_color(p.accent)
                                    .tooltip("定位原文")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.trend_change(cx, |a| a.trend.cursor = Some(pt));
                                        s.trend_jump(cx)
                                    })),
                            )
                        }
                        d = d.child(r)
                    }
                    if t.drag.is_none() && let Some(ext) = interval_metrics(series, scope) {
                        d = append_extended_metrics(d, ext, &c.map.unit, p);
                    }
                }
            } else if let Some(c) = t.cursor {
                d = d.child(
                    mono(sample_time(a,c))
                        .text_size(px(19.))
                        .font_weight(FontWeight::SEMIBOLD),
                );
                for ch in t.channels.iter().filter(|ch| t.show(ch)) {
                    let mut row = row().child(ch.map.name.clone()).child(spacer());
                    row = row.child(
                        match a
                            .series(ch.map.id)
                            .ok_or("无样本")
                            .and_then(|v| aligned(&v.points, c))
                        {
                            Ok(pt) => mono(format!(
                                "{} {}{}",
                                reading(t,ch.map.id,pt.value),
                                ch.map.unit,
                                offset(c, pt)
                            ))
                            .text_color(color(p, &ch.map.group)),
                            Err(reason) => mono(format!("— {reason}")).text_color(p.sub),
                        },
                    );
                    d = d.child(row)
                }
            }
        }
        if let Some(pt) = t.cursor && offline {
            if let Some(v)=&self.offline.view {
                let i=pt.record as usize;
                if let Some(r)=v.data.rows.get(i) {
                    d=d.child(rule(p)).child(row().child(head(format!("源行 {}",v.data.row_number(i))))
                        .child(spacer()).child(btn("replay-jump","定位原文")
                        .on_click(cx.listener(|s,_,_,cx|s.trend_jump(cx)))))
                        .child(mono(r.message.chars().take(240).collect::<String>()));
                }
            }
        } else if let Some(pt) = t.cursor {
            d = d.child(rule(p));
            let doc = l.sim().incoming.as_ref().unwrap_or(&l.doc);
            match source(doc, a.committed.iter().sum(), pt).ok_or(if pt.split_source { "字段跨越发送记录，无法连续高亮" } else { "原文已清空或淘汰" }) {
                Ok((i, ref hit)) => {
                    let r = doc.row_range(i);
                    let start = hit.start.saturating_sub(64).max(r.start);
                    let end = (hit.end + 64).min(doc.start(i + 1));
                    let value = |r| {
                        codec::decode(&doc.slice(r), l.sim().codec)
                            .trim_end_matches(['\n', '\r'])
                            .to_string()
                    };
                    let raw = value(start..end);
                    d = d
                        .child(
                            row().child(head("原始日志")).child(spacer()).child(
                                mono(format!(
                                    "{}  #{}   {}",
                                    if pt.hit.tx { "TX" } else { "RX" },
                                    i + 1,
                                    sample_time(a,pt)
                                ))
                                .text_color(p.sub),
                            ),
                        )
                        .child(
                            row()
                                .bg(p.bg)
                                .p_2()
                                .overflow_hidden()
                                .child(mono(value(start..hit.start)))
                                .child(
                                    mono(value(hit.clone()))
                                        .bg(p.search_current)
                                        .text_color(p.search_ink),
                                )
                                .child(mono(value(hit.end..end))),
                        )
                        .child(
                            row()
                                .child(
                                    btn("jump-n", "定位原文")
                                        .text_color(p.accent)
                                        .on_click(cx.listener(|s, _, _, cx| s.trend_jump(cx))),
                                )
                                .child(spacer())
                                .child({
                                    let snip_copied = t.copied_recently("snippet");
                                    btn(
                                        "copy-n",
                                        if snip_copied { "已复制" } else { "复制片段" },
                                    )
                                    .when(snip_copied, |b| b.text_color(p.good))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            raw.clone(),
                                        ));
                                        s.flash_copy("snippet", cx);
                                    }))
                                }),
                        )
                }
                Err(msg) => {
                    d = d.child(div().text_color(p.tx).child(msg));
                    if let Some(cache) = &a.cache
                        && !pt.split_source
                        && pt.document_end.saturating_sub(pt.len as u64) >= cache.base
                    {
                        let path = cache.last.path.clone();
                        d = d.child(btn("lookup-cache", "回查缓存原文").on_click(cx.listener(
                            move |s, _, _, cx| {
                                let path = path.clone();
                                let log = s.trend_log();
                                cx.spawn(async move |_, cx| {
                                    let result = cx
                                        .background_spawn(async move {
                                            session_cache::lookup(
                                                &path,
                                                pt.document_end - pt.len as u64,
                                                pt.len,
                                            )
                                        })
                                        .await;
                                    log.update(cx, |l, cx| {
                                        let a = &mut l.sim_mut().watch;
                                        if a.trend.cursor.is_some_and(|c| c.record == pt.record) {
                                            a.message = format!(
                                                "缓存 #{} · {}",
                                                pt.record,
                                                result.unwrap_or_else(|e| e.to_string())
                                            );
                                            cx.notify()
                                        }
                                    });
                                })
                                .detach()
                            },
                        )))
                    }
                }
            }
        }
        if t.locked || t.range.is_some() || t.pair.and_then(Pair::span).is_some() {
            let active_ch = t.channels.iter().find(|c| Some(c.map.id) == t.active());
            let cur_key = active_ch.and_then(|c| {
                let s = a.series(c.map.id)?;
                Some((c.map.id, scope.0, scope.1, t.fft_window, s.points.len()))
            });
            let stale = cur_key.is_some() && t.fft_key != cur_key;
            d = d.child(rule(p)).child(
                row()
                    .child(head("频谱 FFT"))
                    .child(spacer())
                    .child(
                        btn("nfft-toggle", if t.fft_open { "收起" } else { "展开" })
                            .text_color(p.accent)
                            .tooltip("在后台对当前冻结区间原始样本计算 Radix-2 FFT 频谱")
                            .on_click(cx.listener(|s, _, _, cx| {
                                let opened = s.trend_log().update(cx, |l, cx| {
                                    let t = &mut l.sim_mut().watch.trend;
                                    t.fft_open ^= true;
                                    cx.notify();
                                    t.fft_open
                                });
                                if opened {
                                    s.compute_fft_async(cx);
                                }
                                cx.notify();
                            })),
                    ),
            );
            if t.fft_open {
                let win_idx = usize::from(t.fft_window == serial_core::dsp::WindowKind::FlatTop);
                d = d.child(
                    row()
                        .gap_1()
                        .child(
                            btn("nfft-win", serial_core::dsp::WindowKind::NAMES[win_idx])
                                .tooltip("切换窗函数：Hann（频率分辨） / Flat-top（幅值精度）")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.trend_log().update(cx, |l, cx| {
                                        let t = &mut l.sim_mut().watch.trend;
                                        t.fft_window = match t.fft_window {
                                            serial_core::dsp::WindowKind::Hann => {
                                                serial_core::dsp::WindowKind::FlatTop
                                            }
                                            serial_core::dsp::WindowKind::FlatTop => {
                                                serial_core::dsp::WindowKind::Hann
                                            }
                                        };
                                        cx.notify();
                                    });
                                    s.compute_fft_async(cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            btn("nfft-scale", if t.fft_db { "dB" } else { "幅值" })
                                .tooltip("切换纵轴显示（线性幅值 / 对数 dB）")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.trend_change(cx, |a| a.trend.fft_db ^= true);
                                })),
                        )
                        .child(spacer())
                        .when_some(t.fft_result.clone(), |r, sp_copy| {
                            let ch_name = active_ch
                                .map(|c| c.map.name.clone())
                                .unwrap_or_else(|| "通道".into());
                            let unit = active_ch
                                .map(|c| c.map.unit.clone())
                                .unwrap_or_default();
                            let fft_copied = t.copied_recently("fft");
                            r.child(
                                btn("nfft-copy", if fft_copied { "已复制" } else { "复制" })
                                    .when(fft_copied, |b| b.text_color(p.good))
                                    .tooltip("复制 FFT 参数与 Top-3 频峰摘要")
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        let mut out = format!(
                                            "{ch_name} · FFT N={} · {} · fs={:.2} Hz ({})\n",
                                            sp_copy.n,
                                            serial_core::dsp::WindowKind::NAMES[usize::from(
                                                sp_copy.window
                                                    == serial_core::dsp::WindowKind::FlatTop
                                            )],
                                            sp_copy.basis.fs_hz(),
                                            if sp_copy.basis.is_device() {
                                                "设备时钟"
                                            } else {
                                                "主机时间戳估算"
                                            }
                                        );
                                        for (idx, pk) in sp_copy.peaks.iter().enumerate() {
                                            out.push_str(&format!(
                                                "#{} {:.2} Hz · {} {unit} ({:.1} dB)\n",
                                                idx + 1,
                                                pk.freq_hz,
                                                num(pk.amplitude),
                                                pk.db
                                            ));
                                        }
                                        cx.write_to_clipboard(ClipboardItem::new_string(out));
                                        s.flash_copy("fft", cx);
                                    })),
                            )
                        })
                        .child(
                            mark(
                                btn("nfft-refresh", if t.fft_busy { "计算中…" } else { "刷新" }),
                                stale && !t.fft_busy,
                                p,
                            )
                            .disabled(t.fft_busy)
                            .on_click(cx.listener(|s, _, _, cx| s.compute_fft_async(cx))),
                        ),
                );
                if let Some(sp) = t.fft_result.clone() {
                    let unit = active_ch.map(|c| c.map.unit.as_str()).unwrap_or("");
                    let basis_line = match sp.basis {
                        serial_core::dsp::TimeBasis::DeviceClock { fs_hz, .. } => div()
                            .text_size(px(11.))
                            .text_color(p.blue)
                            .child(format!(
                                "设备时钟 · fs ≈ {fs_hz:.1} Hz · N={} · Δf={:.2} Hz",
                                sp.n, sp.df_hz
                            )),
                        serial_core::dsp::TimeBasis::HostEstimated { fs_hz, jitter_cv } => div()
                            .text_size(px(11.))
                            .text_color(p.tx)
                            .child(format!(
                                "主机时间戳估算 · fs ≈ {fs_hz:.1} Hz · 抖动 {:.0}%（受 USB 抖动限制）",
                                jitter_cv * 100.0
                            )),
                    };
                    let sp_draw = sp.clone();
                    let use_db = t.fft_db;
                    let nyquist = sp.basis.fs_hz() * 0.5;
                    let non_dc_len = sp.amplitudes.len().saturating_sub(1);
                    let hovered_bin = t
                        .fft_hover
                        .filter(|&bin| bin >= 1 && bin < sp.amplitudes.len());
                    let fft_bounds = Rc::new(std::cell::Cell::new((0f32, 1f32)));
                    let fft_bounds_set = fft_bounds.clone();
                    d = d
                        .child(basis_line)
                        .child(
                            div()
                                .id("nfft-canvas")
                                .w_full()
                                .h(px(92.))
                                .rounded(px(6.))
                                .bg(p.bg)
                                .border_1()
                                .border_color(p.edge)
                                .overflow_hidden()
                                .cursor_crosshair()
                                .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                                    let (ox, w) = fft_bounds.get();
                                    let next = fft_bin_at_x(
                                        (f32::from(e.position.x) - ox) / w.max(1.),
                                        non_dc_len,
                                    );
                                    if s.trend_log().read(cx).sim().watch.trend.fft_hover != next {
                                        s.trend_change(cx, |a| a.trend.fft_hover = next);
                                    }
                                }))
                                .on_hover(cx.listener(|s, hovered: &bool, _, cx| {
                                    if !*hovered
                                        && s.trend_log()
                                            .read(cx)
                                            .sim()
                                            .watch
                                            .trend
                                            .fft_hover
                                            .is_some()
                                    {
                                        s.trend_change(cx, |a| a.trend.fft_hover = None);
                                    }
                                }))
                                .child(
                                    canvas(
                                        move |b, _, _| {
                                            fft_bounds_set
                                                .set((b.origin.x.into(), b.size.width.into()));
                                        },
                                        move |bounds, _, w, _| {
                                            let bw = f32::from(bounds.size.width).max(1.);
                                            let bh = f32::from(bounds.size.height).max(1.);
                                            // Subtle 25/50/75% horizontal guide lines.
                                            for frac in [0.25f32, 0.5, 0.75] {
                                                let gy = bounds.origin.y + px(bh * frac);
                                                w.paint_quad(fill(
                                                    Bounds::new(
                                                        point(bounds.origin.x, gy),
                                                        size(bounds.size.width, px(1.)),
                                                    ),
                                                    p.edge.opacity(0.45),
                                                ));
                                            }
                                            let vals = if use_db {
                                                &sp_draw.db
                                            } else {
                                                &sp_draw.amplitudes
                                            };
                                            if vals.len() <= 2 {
                                                return;
                                            }
                                            // Skip DC bin 0 for spectrum display.
                                            let data = &vals[1..];
                                            let (lo, hi) = if use_db {
                                                let max_db = data
                                                    .iter()
                                                    .copied()
                                                    .fold(f64::NEG_INFINITY, f64::max)
                                                    .max(-100.0);
                                                (max_db - 80.0, max_db + 2.0)
                                            } else {
                                                let max_a = data
                                                    .iter()
                                                    .copied()
                                                    .fold(0.0f64, f64::max)
                                                    .max(1e-9);
                                                (0.0, max_a * 1.05)
                                            };
                                            let span_y = (hi - lo).max(1e-9);
                                            let cols = (bw as usize).clamp(1, 256);
                                            let col_w = bw / cols as f32;
                                            let top_bin = sp_draw.peaks.first().and_then(|pk| {
                                                if sp_draw.df_hz > 0.0 {
                                                    ((pk.freq_hz / sp_draw.df_hz).round() as usize)
                                                        .checked_sub(1)
                                                } else {
                                                    None
                                                }
                                            });
                                            let hov_idx =
                                                hovered_bin.and_then(|b| b.checked_sub(1));
                                            for col in 0..cols {
                                                let i0 = col * data.len() / cols;
                                                let i1 = ((col + 1) * data.len() / cols)
                                                    .max(i0 + 1)
                                                    .min(data.len());
                                                let peak = data[i0..i1]
                                                    .iter()
                                                    .copied()
                                                    .fold(f64::NEG_INFINITY, f64::max);
                                                let norm =
                                                    ((peak - lo) / span_y).clamp(0.0, 1.0) as f32;
                                                let bar_h = (norm * (bh - 6.)).max(1.);
                                                let bx = bounds.origin.x + px(col as f32 * col_w);
                                                let by = bounds.bottom() - px(bar_h);
                                                let is_hov =
                                                    hov_idx.is_some_and(|hb| hb >= i0 && hb < i1);
                                                let is_top =
                                                    top_bin.is_some_and(|tb| tb >= i0 && tb < i1);
                                                w.paint_quad(fill(
                                                    Bounds::new(
                                                        point(bx, by),
                                                        size(px(col_w.max(1.2)), px(bar_h)),
                                                    ),
                                                    if is_hov {
                                                        p.ink
                                                    } else if is_top {
                                                        p.tx
                                                    } else {
                                                        p.accent.opacity(0.82)
                                                    },
                                                ));
                                            }
                                            if let Some(hb) = hov_idx {
                                                let hx = bounds.origin.x
                                                    + px(((hb as f32 + 0.5) / data.len() as f32)
                                                        * bw);
                                                w.paint_quad(fill(
                                                    Bounds::new(
                                                        point(hx, bounds.origin.y),
                                                        size(px(1.), bounds.size.height),
                                                    ),
                                                    p.ink.opacity(0.65),
                                                ));
                                            }
                                        },
                                    )
                                    .size_full(),
                                ),
                        )
                        .child(if let Some(bin) = hovered_bin {
                            let f_hz = bin as f64 * sp.df_hz;
                            let amp = sp.amplitudes[bin];
                            let db_v = sp.db[bin];
                            row()
                                .text_size(px(11.))
                                .text_color(p.ink)
                                .child("指针")
                                .child(spacer())
                                .child(mono(format!(
                                    "{f_hz:.2} Hz · {} {unit} ({db_v:.1} dB)",
                                    num(amp)
                                )))
                        } else {
                            row()
                                .text_size(px(11.))
                                .text_color(p.sub)
                                .child("0 Hz · 悬停查看频点")
                                .child(spacer())
                                .child(format!("{nyquist:.1} Hz"))
                        });
                    for (idx, pk) in sp.peaks.iter().enumerate() {
                        d = d.child(
                            row()
                                .h_6()
                                .gap_2()
                                .child(format!("峰值 #{}", idx + 1))
                                .child(spacer())
                                .child(mono(format!(
                                    "{:.2} Hz · {} {unit} ({:.1} dB)",
                                    pk.freq_hz,
                                    num(pk.amplitude),
                                    pk.db
                                ))),
                        );
                    }
                } else if !t.fft_busy {
                    d = d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(p.sub)
                            .child("需至少 64 个区间原始样本才能计算 FFT 频谱"),
                    );
                }
            }
        }
        if t.focus && t.range.is_none() && t.pair.is_none() {
            d = d.child(rule(p)).child(head("可见范围")).child(
                row()
                    .child("通道")
                    .child(spacer())
                    .child(mono("最小       平均       最大")),
            );
            for c in t.channels.iter().filter(|c| t.show(c)) {
                if let Some(q) = a.series(c.map.id).and_then(|s| stats(s, scope)) {
                    d = d.child(row().child(c.map.name.clone()).child(spacer()).child(mono(
                        format!(
                            "{:>8} {:>8} {:>8}",
                            num(q.min.value),
                            num(q.avg),
                            num(q.max.value)
                        ),
                    )))
                }
            }
        }
        if t.focus || t.range.is_some() || t.locked {
            d =
                d.child(rule(p))
                    .child(
                        crate::desktop::ui::widgets::action("export-n")
                            .small()
                            .label(if t.pair.is_some() {
                                "导出 A/B 区间 CSV"
                            } else if t.range.is_some() {
                                "导出所选区间 CSV"
                            } else {
                                "导出可见范围 CSV"
                            })
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.export_numbers(scope, false, cx)),
                            ),
                    )
                    .child(btn("csv-plus", "增强 CSV · 含断点与来源").on_click(
                        cx.listener(move |s, _, _, cx| s.export_numbers(scope, true, cx)),
                    ))
        }
        d
    }
    fn save_measurement(&self, csv: String, cx: &mut Context<Self>) {
        let target = self.trend_log();
        let pick = cx.prompt_for_new_path(std::path::Path::new("."), Some("xSerial-AB.csv"));
        cx.spawn(async move |_, cx| {
            let msg = match pick.await {
                Ok(Ok(Some(path))) => {
                    cx.background_spawn(async move {
                        match atomic_save(&path, format!("\u{feff}{csv}").as_bytes()) {
                            Ok(()) => "已导出双游标测量".to_string(),
                            Err(e) => format!("导出失败 · {e}"),
                        }
                    })
                    .await
                }
                Ok(Ok(None)) => return,
                _ => "无法打开保存窗口".to_string(),
            };
            target.update(cx, |l, cx| {
                l.sim_mut().watch.message = msg;
                cx.notify()
            });
        })
        .detach()
    }
    fn export_numbers(&self, r: WindowRange, enhanced: bool, cx: &mut Context<Self>) {
        let target = self.trend_log();
        let l = target.read(cx);
        let sim = l.sim();
        let a = &sim.watch;
        let data: Vec<_> = a
            .trend
            .channels
            .iter()
            .filter(|c| {
                if a.trend.range.is_some() {
                    Some(c.map.id) == a.trend.active()
                } else {
                    a.trend.show(c)
                }
            })
            .filter_map(|c| Some((c.map.clone(), a.series(c.map.id)?.points.clone())))
            .collect();
        let doc = sim.incoming.as_ref().unwrap_or(&l.doc).clone();
        let origin=a.replay.as_ref().map(|r|r.bounds.0);
        let trace = self.offline.view.as_ref().filter(|_|self.offline.visible).map(|v|v.data.clone());
        let total = a.committed.iter().sum::<u64>();
        let pick = cx.prompt_for_new_path(std::path::Path::new("."), Some("xSerial-trend.csv"));
        cx.spawn(async move |_, cx| {
            let msg = match pick.await {
                Ok(Ok(Some(path))) => {
                    cx.background_spawn(async move {
                        use std::io::Write;
                        let save=|| -> std::io::Result<usize> {
                            let mut tmp=tempfile::Builder::new().prefix(".xserial-save-").suffix(".tmp").tempfile_in(path.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
                            let mut out=std::io::BufWriter::with_capacity(65536,&mut tmp);
                            let header=if enhanced {"\u{feff}time_ms,direction,source_row,channel,value,unit,record_id,segment_id,gap_before,gap_reason,source_state,time_source,time_ns\r\n"}else{"\u{feff}time_ms,direction,source_row,channel,value,unit\r\n"};
                            out.write_all(header.as_bytes())?;
                            let mut count=0;
                            let mut heap=std::collections::BinaryHeap::new();
                            for (i,(_,pts)) in data.iter().enumerate(){
                                let j=pts.partition_point(|s|s.hit.time<r.0);
                                if let Some(s)=pts.get(j){heap.push(std::cmp::Reverse((s.hit.time,s.record,i,j)));}
                            }
                            while let Some(std::cmp::Reverse((at,_,i,j)))=heap.pop(){
                                if at>r.1{break}
                                let (c,pts)=&data[i];
                                let v=pts[j];let h=v.hit;
                                let row=if let Some(file)=&trace{file.row_number(v.record as usize).to_string()}
                                    else{source(&doc,total,v).map(|(i,_)|(i+1).to_string()).unwrap_or_default()};
                                let dir=trace.as_ref().and_then(|file|file.rows.get(v.record as usize).filter(|_|file.text_encoding.is_some() || file.serial_csv))
                                    .map_or(if h.tx{"TX"}else{"RX"},|r|crate::desktop::trp::text::direction(r.id));
                                let name=trace.as_ref().and_then(|file|file.rows.get(v.record as usize))
                                    .and_then(|r|r.wave.as_ref()).map_or(c.name.as_str(),|w|w.name.as_str());
                                write!(out,"{},{},{},{},{},{}",h.ms,dir,row,quote(name),v.value,quote(&c.unit))?;
                                if enhanced{
                                    let state=if row.is_empty(){"unavailable"}else{"available"};
                                    let time_source=if origin.is_some(){"replay_ns"}else{"host_batch"};
                                    let ns=origin.map_or(u128::from(h.ms)*1_000_000,|base|at.saturating_duration_since(base).as_nanos());
                                    write!(out,",{},{},{},{},{state},{time_source},{ns}",v.record,v.segment,u8::from(v.gap),reasons(v.reasons,true))?;
                                }
                                out.write_all(b"\r\n")?;
                                count+=1;
                                if let Some(n)=pts.get(j+1){heap.push(std::cmp::Reverse((n.hit.time,n.record,i,j+1)));}
                            }
                            out.flush()?;drop(out);tmp.as_file().sync_all()?;tmp.persist(&path).map_err(|e|e.error)?;
                            Ok(count)
                        };
                        match save(){
                            Ok(count)=>format!("已导出 {count} 个样本"),
                            Err(e) => format!("导出失败 · {e}"),
                        }
                    })
                    .await
                }
                Ok(Ok(None)) => return,
                _ => "无法打开保存窗口".to_string(),
            };
            target.update(cx, |l, cx| {
                l.sim_mut().watch.message = msg;
                cx.notify()
            });
        })
        .detach()
    }
}

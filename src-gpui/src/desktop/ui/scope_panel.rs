use super::*;
use crate::desktop::scope::Scope;
use std::{cell::Cell, rc::Rc};

struct WaveDrag(Entity<Lab>, bool, u16, usize);

fn visible_groups(q: &Scope, items: &lanes::Signals) -> Vec<Vec<usize>> {
    let v = &q.view;
    let channel = |key| {
        v.channels.iter().position(|c| c.visible && lanes::key(c.id, c.col) == key)
    };
    if let Some(i) = v.lanes.solo.and_then(channel) {
        return vec![vec![i]];
    }
    v.lanes.rows(items).into_iter()
        .map(|row| row.into_iter().filter_map(channel).collect::<Vec<_>>())
        .filter(|row| !row.is_empty())
        .collect()
}

fn dock_height(groups: &[Vec<usize>]) -> Pixels {
    let legends = groups.iter().map(Vec::len).sum::<usize>().max(1);
    px((146. + legends as f32 * 67.).min(340.))
}

pub(super) fn dock_style(q: &Scope) -> StyleRefinement {
    StyleRefinement::default().w_full().min_h_0()
        .h(dock_height(&visible_groups(q, &lanes::wave_items(&q.view)))).max_h(relative(0.48))
}
impl Console {
    fn observe_id(&mut self, offline: bool, id: u16, stride: usize) {
        if !offline && self.pane == Some(Pane::Trice) {
            self.pane = None;
        }
        let old = self.scope_slot(offline).and_then(Option::take);
        if offline {
            if let Some(v) = self.offline.view.as_mut() {
                v.observe(id, stride);
            }
        } else {
            self.tabs[self.active].trice.observe(id, stride);
        }
        if let Some(slot) = self.scope_slot(offline) {
            if let Some(mut q) = old {
                if let Some(new) = slot.take() {
                    q.merge(new)
                }
                *slot = Some(q)
            } else if let Some(q) = slot {
                q.setup()
            }
        }
    }
    pub(super) fn observe_button(
        &self,
        offline: bool,
        id: Option<u16>,
        cx: &Context<Self>,
    ) -> Button {
        btn("observe-trice", "添加到波形")
            .disabled(id.is_none())
            .tooltip("选择含数值的 Trice 日志，直接读取原始参数")
            .on_click(cx.listener(move |s, _, _, cx| {
                if let Some(id) = id {
                    s.observe_id(offline, id, 0);
                    cx.notify();
                }
            }))
    }
    pub(super) fn scope_slot(&mut self, offline: bool) -> Option<&mut Option<Scope>> {
        if offline {
            Some(&mut self.offline.view.as_mut()?.scope)
        } else {
            Some(&mut self.tabs[self.active].trice.scope)
        }
    }
    fn pick_point(&mut self, offline: bool, row: usize, element: usize) {
        let found = if offline {
            self.offline.view.as_mut().is_some_and(|v| v.locate(row))
        } else {
            let t = &mut self.tabs[self.active].trice;
            let j = t.visible.partition_point(|&i| t.rows[i].records.end <= row);
            if t.visible
                .get(j)
                .is_some_and(|&i| t.rows[i].records.contains(&row))
            {
                t.select_row(j, false);
                t.scroll.scroll_to_item(j, ScrollStrategy::Center);
                true
            } else {
                false
            }
        };
        if let Some(Some(q)) = self.scope_slot(offline) {
            q.cursor = Some((row, element));
            q.notice = if found {
                String::new()
            } else {
                "源记录已被筛选".into()
            };
        }
    }

    pub(in crate::desktop) fn wave_ref(&self, o: bool) -> Option<&Scope> {
        if o {
            self.offline.view.as_ref()?.scope.as_ref()
        } else {
            self.tab().trice.scope.as_ref()
        }
    }
    pub(in crate::desktop) fn wave_key(
        &mut self,
        key: &str,
        shift: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let o = self.offline.visible;
        if !o && !self.decoded_text(cx) {
            return false;
        }
        let focused = self.rate_focus.is_focused(w);
        let Some(Some(q)) = self.scope_slot(o) else {
            return false;
        };
        if key == "escape" && !q.view.edit.is_empty() {
            q.view.edit.clear();
            return true;
        }
        if q.view
            .edit
            .iter()
            .any(|e| e.read(cx).focus_handle(cx).is_focused(w))
        {
            return false;
        }
        if key == "f11" || key == "escape" && q.view.focus {
            q.view.focus = !q.view.focus;
            return true;
        }
        // Allow keyboard cursor stepping whenever the wave plot has focus or is in fullscreen focus.
        if !q.view.focus && !focused {
            return false;
        }
        match key {
            "home" | "end" => q.view.range = None,
            "tab" if q.view.marks.is_some() => q.view.active ^= 1,
            "a" if q.view.marks.is_some() => q.view.active = 0,
            "b" if q.view.marks.is_some() => q.view.active = 1,
            "left" | "right" if q.view.marks.is_some() => {
                let Some(ch) = q.view.channels.get(q.view.selected) else {
                    return false;
                };
                let t = q.track(ch.id);
                if t.points.is_empty() {
                    return true;
                }
                let idx = q.extent().2;
                let a = q.view.active;
                let step = if shift { 10 } else { 1 };
                if let Some(i) = t.nearest(q.view.marks.unwrap()[a], idx) {
                    let j = if key == "left" {
                        i.saturating_sub(step)
                    } else {
                        (i + step).min(t.points.len() - 1)
                    };
                    let x = t.time(j, idx);
                    q.view.marks.as_mut().unwrap()[a] = x;
                }
            }
            _ => return false,
        }
        true
    }
    fn wave_btn(
        &self,
        o: bool,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        cx: &Context<Self>,
        f: impl Fn(&mut Scope) + 'static,
    ) -> Button {
        btn(id, label).on_click(cx.listener(move |s, _, _, cx| {
            if let Some(Some(q)) = s.scope_slot(o) {
                f(q);
                s.regions.scope_layout(cx);
                cx.notify()
            }
        }))
    }
    pub(super) fn wave_side(&self, q: &Scope, o: bool, p: Palette, cx: &Context<Self>) -> Div {
        let v = &q.view;
        let colors = palette(p);
        let (_, _, idx) = q.window();
        let mut d = div()
            .w(px(310.))
            .h_full()
            .flex_shrink_0()
            .bg(p.panel)
            .border_l_1()
            .border_color(p.edge)
            .flex()
            .flex_col()
            .child(
                band(p, 40.)
                    .child("波形分析")
                    .child(spacer())
                    .child(
                        tool("hidewaves", I::X, "收起波形侧栏").on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(Some(q)) = s.scope_slot(o) {
                                    q.view.folded = true;
                                    cx.notify()
                                }
                            },
                        )),
                    ),
            );
        let mut tabs = band(p, 38.);
        for (i, label) in ["通道", "视图", "测量", "统计"].iter().enumerate() {
            tabs = tabs.child(
                self.wave_btn(o, ("wtab", i), *label, cx, move |q| {
                    q.view.page = i;
                    if i >= 2 && q.view.marks.is_none() {
                        markers(q)
                    }
                })
                .selected(i == v.page),
            );
        }
        d = d.child(tabs);
        let mut list = div().id("waveside").flex_1().min_h_0().overflow_y_scroll();
        let kv = |a: &str, b: String| {
            band(p, 32.)
                .child(div().text_color(p.sub).child(a.to_owned()))
                .child(spacer())
                .child(mono(b))
        };
        if v.page == 0 {
            list = list.child(kv(
                "观察来源",
                format!(
                    "{} ID · {} 路",
                    q.extra.len() + 1,
                    v.channels.iter().filter(|c| c.visible).count()
                ),
            ));
            for (i, c) in v.channels.iter().enumerate() {
                let t = q.track(c.id);
                let value = t
                    .points
                    .back()
                    .map(|pt| fmt(c.value(pt)))
                    .unwrap_or_default();
                let preview = c.name.clone();
                let caption=c.name.clone();
                list = list.child(shift::reorder(SharedString::from(format!("wave-flip-{}-{}",c.id,c.col)),i,true,
                    band(p, 42.)
                        .px_2()
                        .gap_1()
                        .when(i == v.selected, |d| d.bg(p.row_selected))
                        .child(
                            div()
                                .id(("wave-grip", i))
                                .cursor_move()
                                .text_color(p.sub)
                                .child("⠿")
                                .on_drag(
                                    WaveDrag(self.log(), o, c.id, c.col),
                                    move |_, _, _, cx| cx.new(|_| TabPreview(preview.clone())),
                                ),
                        )
                        .child(lanes::chip(("vis",i),format!("#{} {}",c.id,c.name.chars().take(10).collect::<String>()),c.visible,colors[c.color],p)
                            .tooltip(|w,cx|widgets::tooltip("单击显隐 · 拖到波形上合并",w,cx))
                            .when(c.visible,|d|d.on_drag(
                                lanes::Lift(self.log().entity_id(),lanes::Source::Scope(o),lanes::key(c.id,c.col),false),
                                move|_,_,_,cx|cx.new(|_|TabPreview(caption.clone()))))
                            .on_click(cx.listener(move|s,_,_,cx|{
                                if let Some(Some(q))=s.scope_slot(o){
                                    if let Some(c)=q.view.channels.get(i){
                                        if q.view.set_channel_visible(lanes::key(c.id,c.col),!c.visible){q.notice.clear();}
                                        else {q.notice="请保留 1 至 8 路".into()}
                                        s.regions.scope_layout(cx);
                                    }
                                    cx.notify()
                                }
                            })))
                        .child(spacer())
                        .child(mono(value).truncate())
                        .child(self.wave_btn(o,("wch",i),"编辑",cx,move|q|{q.view.selected=i;q.view.edit.clear();}))
                        .id(("wave-target", i))
                        .on_drop(cx.listener(move |s, d: &WaveDrag, _, cx| {
                            if d.0 != s.log() || o != d.1 {
                                return;
                            }
                            if let Some(Some(q)) = s.scope_slot(o)
                                && let Some(from) = q
                                    .view
                                    .channels
                                    .iter()
                                    .position(|c| c.id == d.2 && c.col == d.3)
                                && i < q.view.channels.len()
                                && q.view.edit.is_empty()
                            {
                                let c = q.view.channels.remove(from);
                                q.view.channels.insert(i, c);
                                q.view.selected = i;
                                s.regions.scope_layout(cx);
                                cx.notify()
                            }
                        })),
                ));
            }
            if let Some(c) = v.channels.get(v.selected) {
                let t = q.track(c.id);
                let id = c.id;
                let i = v.selected;
                list = list.child(kv("数据源", format!("#{} / {}", id, t.labels[c.col])));
                if t.array {
                    let mut modes = vec!["并行通道".to_string(), "连续采样".into()];
                    modes.extend((2..=8).map(|i| format!("{i} 路交织")));
                    list = list.child(band(p, 38.).child("数组模式").child(spacer()).child(
                        choices(
                            self.log(),
                            btn("wave-array", modes[t.stride].clone()),
                            modes,
                            t.stride,
                            cx,
                            move |s, k, _, cx| {
                                s.observe_id(o, id, k);
                                cx.notify()
                            },
                        ),
                    ));
                }
                if v.edit.is_empty() {
                    list = list.child(
                        band(p, 46.)
                            .child(btn("we", "编辑通道…").on_click(cx.listener(
                                move |s, _, w, cx| {
                                    if let Some(Some(q)) = s.scope_slot(o)
                                        && let Some(c) = q.view.channels.get(i)
                                    {
                                        q.view.tint = c.color;
                                        q.view.edit = [
                                            c.name.clone(),
                                            c.unit.clone(),
                                            c.scale.to_string(),
                                            c.offset.to_string(),
                                        ]
                                        .into_iter()
                                        .map(|x| {
                                            cx.new(|cx| InputState::new(w, cx).default_value(x))
                                        })
                                        .collect();
                                        cx.notify()
                                    }
                                },
                            )))
                            .child(spacer())
                            .child(self.wave_btn(o, "wup", "上移", cx, move |q| {
                                if i > 0 {
                                    q.view.channels.swap(i, i - 1);
                                    q.view.selected -= 1
                                }
                            }))
                            .child(self.wave_btn(o, "wdown", "下移", cx, move |q| {
                                if i + 1 < q.view.channels.len() {
                                    q.view.channels.swap(i, i + 1);
                                    q.view.selected += 1
                                }
                            })),
                    );
                } else {
                    for (k, e) in v.edit.iter().enumerate() {
                        list = list.child(
                            band(p, 40.)
                                .child(["名称", "单位", "倍率", "偏移"][k])
                                .child(div().flex_1().child(widgets::input(e).small())),
                        )
                    }
                    list = list.child(
                        band(p, 42.).child("颜色").child(choices(
                            self.log(),
                            btn(
                                "wcolor",
                                ["色 1", "色 2", "色 3", "色 4", "色 5", "色 6", "色 7", "色 8"][v.tint],
                            ),
                            ["色 1", "色 2", "色 3", "色 4", "色 5", "色 6", "色 7", "色 8"]
                                .map(String::from)
                                .to_vec(),
                            v.tint,
                            cx,
                            move |s, k, _, cx| {
                                if let Some(Some(q)) = s.scope_slot(o) {
                                    q.view.tint = k;
                                    cx.notify()
                                }
                            },
                        )),
                    );
                    list = list.child(
                        band(p, 42.)
                            .child(self.wave_btn(o, "wcancel", "取消", cx, |q| {
                                q.view.edit.clear();
                                q.view.error.clear()
                            }))
                            .child(btn("wsave", "应用").primary().on_click(cx.listener(
                                move |s, _, _, cx| {
                                    if let Some(Some(q)) = s.scope_slot(o) {
                                        let a = q
                                            .view
                                            .edit
                                            .iter()
                                            .map(|e| e.read(cx).value().trim().to_string())
                                            .collect::<Vec<_>>();
                                        if a.len() != 4 {
                                            return;
                                        }
                                        if let (Ok(scale), Ok(offset)) =
                                            (a[2].parse::<f64>(), a[3].parse::<f64>())
                                            && scale.is_finite()
                                            && scale != 0.
                                            && offset.is_finite()
                                            && (1..=16).contains(&a[0].chars().count())
                                            && a[1].chars().count() <= 8
                                        {
                                            let c = &mut q.view.channels[i];
                                            c.scale = scale;
                                            c.offset = offset;
                                            c.name = a[0].clone();
                                            c.unit = a[1].clone();
                                            c.color = q.view.tint;
                                            q.view.edit.clear();
                                            q.view.error.clear()
                                        } else {
                                            q.view.error =
                                                "检查名称、单位及数值，倍率不能为零".into()
                                        }
                                        cx.notify()
                                    }
                                },
                            ))),
                    );
                    list = list.child(div().px_3().text_color(p.bad).child(v.error.clone()));
                }
                list = list.child(
                    band(p, 42.)
                        .child(self.wave_btn(
                            o,
                            "wremove",
                            format!("移除 ID #{id}"),
                            cx,
                            move |q| q.remove(id),
                        ))
                        .when(id == q.id && q.extra.is_empty(), |d| d.invisible()),
                );
            }
        } else if v.page == 1 {
            let (a, b, index) = q.window();
            list = list
                .child(kv(
                    "时基",
                    if index {
                        "样本序号"
                    } else {
                        "接收时间 / ms"
                    }
                    .into(),
                ))
                .child(kv("起点", fmt(a)))
                .child(kv("终点", fmt(b)))
                .child(kv("窗口宽度", fmt(b - a)))
                .child(kv("指针缩放", "滚轮".into()))
                .child(kv("平移", "拖动波形".into()))
                .child(kv("重置", "专注模式 · Home".into()))
                .child(kv("吸附", "最近原始样本".into()));
        } else if let Some([a, b]) = v.marks {
            list = list.child(kv(
                "A → B",
                format!("{} {}", fmt(b - a), if idx { "点" } else { "ms" }),
            ));
            for c in v.channels.iter().filter(|c| c.visible) {
                let t = q.track(c.id);
                list = list.child(
                    band(p, 40.)
                        .text_color(colors[c.color])
                        .child(format!("{}  {}   #{}", c.name, c.unit, c.id)),
                );
                let measured = t.measure(c, a, b, idx);
                let ia = t.nearest(a, idx);
                let ib = t.nearest(b, idx);
                if v.page == 2 {
                    for (tag, k) in [("A", ia), ("B", ib)] {
                        let Some(k) = k else {
                            list = list.child(
                                band(p, 34.)
                                    .child(tag)
                                    .child(mono("缺失").text_color(p.tx))
                                    .child(spacer()),
                            );
                            continue;
                        };
                        let pt = t.points[k];
                        let val = c.value(&pt);
                        let val_text = if val.is_finite() {
                            fmt(val)
                        } else {
                            "缺失".into()
                        };
                        list = list.child(
                            band(p, 34.)
                                .child(tag)
                                .child(mono(val_text))
                                .child(spacer())
                                .child(
                                    btn(
                                        (
                                            "goto-wave",
                                            c.id as usize * 32
                                                + c.col * 2
                                                + usize::from(tag == "B"),
                                        ),
                                        format!("记录 {} ↗", pt.row + 1),
                                    )
                                    .on_click(cx.listener(
                                        move |s, _, _, cx| {
                                            if let Some(Some(q)) = s.scope_slot(o) {
                                                q.view.focus = false;
                                            }
                                            s.pick_point(o, pt.row, pt.element);
                                            cx.notify()
                                        },
                                    )),
                                ),
                        );
                    }
                    let va = ia.map(|k| c.value(&t.points[k])).filter(|v| v.is_finite());
                    let vb = ib.map(|k| c.value(&t.points[k])).filter(|v| v.is_finite());
                    if let (Some(va), Some(vb)) = (va, vb) {
                        list = list.child(kv("ΔY", fmt(vb - va)));
                    } else {
                        list = list.child(band(p, 32.).text_color(p.tx).child("游标落在缺失区间"));
                    }
                    if let Some(m) = measured
                        && m.missing > 0
                    {
                        list = list.child(
                            band(p, 30.)
                                .text_color(p.tx)
                                .child(format!("区间含 {} 处缺失（已按原始样本统计）", m.missing)),
                        );
                    }
                } else if let Some(m) = measured {
                    list = list.child(kv("有效样本", m.valid.to_string()));
                    if m.missing > 0 {
                        list = list.child(
                            band(p, 32.)
                                .text_color(p.tx)
                                .child("缺失 / 中断")
                                .child(spacer())
                                .child(mono(m.missing.to_string())),
                        );
                    }
                    for (k, val) in [
                        ("最小值", m.min),
                        ("最大值", m.max),
                        ("平均值", m.mean),
                        ("峰峰值", m.max - m.min),
                    ] {
                        list = list.child(kv(k, fmt(val)))
                    }
                } else {
                    list = list.child(band(p, 32.).text_color(p.tx).child("区间无有效样本"));
                }
            }
        }
        d.child(list)
    }

    pub(super) fn scope_panel(&self, q: &Scope, o: bool, p: Palette, cx: &Context<Self>) -> Div {
        let v = &q.view;
        let colors = palette(p);
        let (a, b, index) = q.window();
        let span = b - a;
        let (lo, hi, _) = q.extent();
        let marks = v.marks;
        // Reverse sync: map currently selected Trice log row -> scope X coordinate (non-intrusive).
        let log_sync_x: Option<f64> = if !o {
            let rec = self.tab().trice.selected();
            (!rec.is_empty()).then(|| {
                q.tracks().find_map(|track| {
                    let k = track.points.partition_point(|pt| pt.row < rec.start);
                    let pt = track.points.get(k)?;
                    (pt.row < rec.end).then(|| track.time(k, index))
                })
            }).flatten()
        } else {
            None
        };
        let mut bar = band(p, 38.)
            .px_2()
            .gap_1()
            .child("实时波形")
            .child(choices(self.log(),btn("track-mode","布局"),
                ["通道与排序…","全部独立","自动叠加（双轴）","按单位分组","恢复分组"].map(String::from).to_vec(),usize::MAX,cx,move|s,i,w,cx|{
                    let Some(i)=i.checked_sub(1) else{return s.track_config(lanes::Source::Scope(o),w,cx)};
                    if let Some(Some(q))=s.scope_slot(o){
                        let items=lanes::wave_items(&q.view);
                        if i<3 {q.view.lanes.preset(&items,i)}
                        q.view.lanes.solo=None;
                        s.regions.scope_layout(cx);
                        cx.notify()
                    }
                }))
            .child(self.wave_btn(o, "zoomout", "−", cx, move |q| {
                q.adjust(a - span / 2., span * 2.)
            }))
            .child(self.wave_btn(o, "zoomin", "＋", cx, move |q| {
                q.adjust(a + span / 4., span / 2.)
            }))
            .child(self.wave_btn(o, "fit", "适应", cx, |q| {
                q.view.range = None;
                q.cursor = None
            }))
            .when_some(log_sync_x, |b, sx| {
                b.child(
                    self.wave_btn(o, "sync-center", "定位选中行", cx, move |q| {
                        let (wa, wb, _) = q.window();
                        let w_span = (wb - wa).max(1.0);
                        q.adjust(sx - w_span / 2., w_span);
                    })
                    .tooltip("将波形视口居中至当前日志选中行（不自动打断当前缩放）"),
                )
            })
            .child(
                self.wave_btn(o, "markers", "双游标", cx, |q| {
                    if q.view.marks.is_some() {
                        q.view.marks = None;
                        q.view.page = 0
                    } else {
                        markers(q);
                        q.view.page = 2;
                        q.view.folded = false
                    }
                })
                .selected(marks.is_some()),
            )
            .child(self.wave_btn(o, "stat", "统计", cx, |q| {
                if q.view.marks.is_none() {
                    markers(q)
                }
                q.view.page = 3;
                q.view.folded = false
            }))
            .child(spacer())
            .child(self.wave_btn(o, "wside", "通道", cx, |q| {
                q.view.page = 0;
                q.view.folded = false
            }))
            .child(self.wave_btn(
                o,
                "wfocus",
                if v.focus {
                    "退出专注 Esc"
                } else {
                    "专注 F11"
                },
                cx,
                |q| q.view.focus = !q.view.focus,
            ));
        bar = bar.child(
            tool("scope-close", I::X, "关闭波形").on_click(cx.listener(move |s, _, _, cx| {
                if let Some(slot) = s.scope_slot(o) {
                    *slot = None;
                    cx.notify()
                }
            })),
        );
        let src=lanes::Source::Scope(o);
        let items = lanes::wave_items(v);
        let groups = visible_groups(q, &items);
        let dock_height = dock_height(&groups);
        let count=groups.len().max(1);
        let fills: Vec<_> = groups.iter().map(|g| charts::waveform_fill(p.dark, g.len())).collect();
        let mut slots=vec![];
        let mut edges=vec![0f32];
        for g in &groups{
            let c=&v.channels[g[0]];
            let weight=v.lanes.heights.get(&lanes::key(c.id,c.col)).copied().unwrap_or(160.*g.len().min(5) as f32);
            edges.push(edges.last().copied().unwrap_or_default()+weight);
        }
        let total=edges.last().copied().unwrap_or_default().max(1.);
        for y in &mut edges{*y/=total;}
        let hit_edges=edges.clone();
        let paint_edges=edges.clone();
        let mut targets=vec![];
        let mut hit_ids=vec![];
        let mut ranges=vec![];
        let mut right_axis=div().flex().flex_col().w(px(60.)).flex_shrink_0();
        let mut dual=false;
        let mut labels = div()
            .flex()
            .flex_col()
            .w(px(160.))
            .flex_shrink_0()
            .bg(p.panel)
            .overflow_hidden();
        let mut traces = vec![];
        let cursor = q.cursor.and_then(|key| {
            q.tracks().find_map(|t| {
                let i = t.points.partition_point(|pt| (pt.row, pt.element) < key);
                t.points
                    .get(i)
                    .filter(|pt| (pt.row, pt.element) == key)
                    .map(|_| t.time(i, index))
            })
        });
        for (slot,group) in groups.iter().enumerate(){
            let first=&v.channels[group[0]];
            let gid=lanes::key(first.id,first.col);
            targets.push(gid);
            hit_ids.push(v.channels[if group.contains(&v.selected){v.selected}else{group[0]}].id);
            let mut band=div().flex().flex_col().flex_1().min_h_0().id(("wave-labels",gid as usize)).overflow_y_scroll();
            let mut right=None;
            let start=traces.len();
            for &i in group{
            let c=&v.channels[i];
            let k=lanes::key(c.id,c.col);
            slots.push(slot);

            let t = q.track(c.id);
            let color = colors[c.color];
            let value = t
                .nearest(marks.map(|m| m[1]).or(cursor).unwrap_or(b), index)
                .map(|k| fmt(c.value(&t.points[k])))
                .unwrap_or_default();
            let (y_min, y_max) = t.plot_limits(c, a, b, index);
            let has_range = y_min.is_finite() && y_max.is_finite();
            if has_range && c.unit.trim()!=first.unit.trim() && right.is_none(){
                right=Some((c.unit.trim().to_owned(),color));
            }
            ranges.push((y_min,y_max));
            band=band.child(row().gap_1().h(px(29.)).flex_shrink_0()
                .when(i==group[0],|d|d.child(self.grip(src,gid,p)))
                .child(self.tag(src,k,c.name.clone(),color,p,&items,group.len()>1,cx)))
                .child(row().justify_between().px_1().flex_shrink_0().child(mono(format!("{} {}",value,c.unit)).text_color(color))
                    .when(has_range,|d|d.child(mono(format!("{}…{}",fmt(y_min),fmt(y_max))).text_size(px(10.)).text_color(p.sub))));
            let dim=v.lanes.hover.is_some_and(|h|h!=k && group.iter().any(|&idx|{
                let x=&v.channels[idx];lanes::key(x.id,x.col)==h
            }));
            traces.push((t.points.clone(), c.clone(), if dim {color.opacity(0.32)}else{color}, t.revision));
            }
            for i in start..traces.len(){
                for j in start..traces.len(){
                    if traces[i].1.unit.trim()==traces[j].1.unit.trim(){
                       ranges[i]=(ranges[i].0.min(ranges[j].0),ranges[i].1.max(ranges[j].1))
                    }
                }
            }
            let fraction=edges[slot+1]-edges[slot];
            let mut axis=div().h(relative(fraction)).flex_shrink_0().flex().flex_col().justify_between().text_size(px(11.)).pl_1();
            if let Some((unit,col))=right{
                dual=true;
                if let Some(j)=(start..traces.len()).find(|&j|traces[j].1.unit.trim()==unit){
                    axis=axis.text_color(col).child(mono(fmt(ranges[j].1))).child(unit).child(mono(fmt(ranges[j].0)));
                }
            }
            right_axis=right_axis.child(axis);
            labels=labels.child(shift::reorder(("wave-flip",gid as usize),slot,true,
                self.zone(src,lanes::Drop::Overlay(gid),div().flex().flex_col().h(relative(fraction)).flex_shrink_0().min_h_0(),p,cx)
                .child(self.zone(src,lanes::Drop::Before(gid),div().h(px(6.)).flex_shrink_0().bg(p.edge.opacity(0.3)),p,cx))
                .child(band)));
        }
        let bounds = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let down = bounds.clone();
        let wheel = bounds.clone();
        let drag = bounds.clone();
        let resize_bounds=bounds.clone();

        let selected = v.selected;
        let selected_id = v.channels.get(selected).map(|c| c.id);
        let graph = div()
            .id("wplot")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                if let Some(r) = wheel.get()
                    && let Some(Some(q)) = s.scope_slot(o)
                {
                    let f = frac(r, e.position.x);
                    let delta = f32::from(e.delta.pixel_delta(px(20.)).y);
                    let width = span * if delta > 0. { 0.8 } else { 1.25 };
                    q.adjust(a + f * (span - width), width);
                    cx.stop_propagation();
                    cx.notify()
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.rate_focus.focus(w, cx);
                    if let Some(r) = down.get()
                        && let Some(Some(q)) = s.scope_slot(o)
                    {
                        let f = frac(r, e.position.x);
                        let x = a + span * f;
                        let y=f32::from(e.position.y-r.origin.y)/f32::from(r.size.height).max(1.);
                        let j=hit_edges.partition_point(|&end|end<=y).saturating_sub(1).min(count-1);
                        let id=hit_ids.get(j).copied();
                        let Some(id) = id else { return };
                        let t = q.track(id);
                        let Some(k) = t.nearest(x, index) else { return };
                        let pt = t.points[k];
                        let snap = t.time(k, index);
                        let mut mode = 2;
                        if let Some(m) = q.view.marks.as_mut() {
                            let j = usize::from((x - m[0]).abs() > (x - m[1]).abs());
                            if (x - m[j]).abs() / span * (f32::from(r.size.width) as f64) < 16.
                                || e.modifiers.shift
                            {
                                mode = j;
                                q.view.active = j;
                                m[j] = snap;
                            }
                        }
                        q.view.drag = Some((f32::from(e.position.x), a, b, mode));
                        if mode == 2 {
                            s.pick_point(o, pt.row, pt.element)
                        }
                        cx.notify()
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if let Some(r) = drag.get()
                    && let Some(Some(q)) = s.scope_slot(o)
                {
                    if e.pressed_button != Some(MouseButton::Left) {
                        q.view.drag = None;
                        return;
                    }
                    if let Some((start, l, h, k)) = q.view.drag {
                        if k == 2 {
                            q.adjust(
                                l - (f32::from(e.position.x) - start) as f64
                                    / f32::from(r.size.width).max(1.) as f64
                                    * (h - l),
                                h - l,
                            )
                        } else if let Some(id) = selected_id {
                            let t = q.track(id);
                            if let Some(i) = t.nearest(a + frac(r, e.position.x) * span, index) {
                                let x = t.time(i, index);
                                if let Some(m) = q.view.marks.as_mut() {
                                    m[k] = x
                                }
                            }
                        }
                        cx.notify()
                    }
                }
            }))
            .child(
                canvas(
                    move |r, w, cx| {
                        bounds.set(Some(r));
                        let width = f32::from(r.size.width);
                        let height = f32::from(r.size.height);
                        let density = charts::raster_density(w, width, height);
                        let rev = scope_revision(a,b,index,&fills,width,height,density,&traces,&slots,&paint_edges);
                        let edges = paint_edges;
                        let chart_id = charts::hash_id("scope-main", u64::from(o));
                        charts::prepare_cached(chart_id, rev, r, w, cx, move || {

                            let mut lanes = Vec::with_capacity(traces.len());
                            for (j, (pts, c, color, _)) in traces.iter().enumerate() {
                                let l = if index {
                                    (a.floor().max(0.) as usize).saturating_sub(1)
                                } else {
                                    pts.partition_point(|pt| (pt.ms as f64) < a).saturating_sub(1)
                                };
                                let end = if index {
                                    (b.ceil().max(0.) as usize + 2).min(pts.len())
                                } else {
                                    (pts.partition_point(|pt| (pt.ms as f64) <= b) + 1)
                                        .min(pts.len())
                                };
                                if l >= end {
                                    continue;
                                }
                                let (mut min, mut max) = ranges[j];
                                let mut runs = Vec::new();
                                let mut current_run = Vec::with_capacity((end - l).min(4096));
                                for i in l..end {
                                    let pt = &pts[i];
                                    let val = c.value(pt);
                                    if pt.gap && !current_run.is_empty() {
                                        runs.push(std::mem::take(&mut current_run));
                                    }
                                    if val.is_finite() {
                                        let t = if index { i as f64 } else { pt.ms as f64 };
                                        current_run.push((t, val));
                                    } else if !current_run.is_empty() {
                                        runs.push(std::mem::take(&mut current_run));
                                    }
                                }
                                if !current_run.is_empty() {
                                    runs.push(current_run);
                                }
                                if min > max {
                                    for run in &runs {
                                        for &(_, val) in run {
                                            min = min.min(val);
                                            max = max.max(val);
                                        }
                                    }
                                }
                                if min > max || runs.is_empty() {
                                    continue;
                                }
                                let y0=edges[slots[j]]*height;
                                lanes.push(charts::RasterLane {
                                    runs: Arc::new(runs),
                                    lane_top: y0,
                                    lane_bottom: edges[slots[j]+1]*height,
                                    min,
                                    max,
                                    pad_fraction: 0.13,
                                    color: *color,
                                    stroke: 1.6,
                                    fill: fills[slots[j]],
                                });
                            }
                            charts::RasterInput {
                                lanes,
                                start: a,
                                end: b,
                                width,
                                height,
                                density,
                                #[cfg(test)]
                                direct: false,
                            }
                        })
                    },
                    move |r, prepared, w, cx| {
                        let width = f32::from(r.size.width);
                        let height = f32::from(r.size.height);
                        let x = |t: f64| r.origin.x + px(((t - a) / span) as f32 * width);
                        let lanes = count;
                        let h = height / lanes as f32;
                        let mut grid = PathBuilder::stroke(px(1.));
                        for k in 0..=8 {
                            let xx = x(a + span * k as f64 / 8.);
                            grid.move_to(point(xx, r.origin.y));
                            grid.line_to(point(xx, r.bottom()));
                        }
                        for k in 0..=lanes * 2 {
                            let y = r.origin.y + px(h * k as f32 / 2.);
                            grid.move_to(point(r.origin.x, y));
                            grid.line_to(point(r.right(), y))
                        }
                        if let Ok(path) = grid.build() {
                            w.paint_path(path, p.edge)
                        }
                        if let Some([u, v]) = marks {
                            let l = x(u.min(v).clamp(a, b));
                            let rr = x(u.max(v).clamp(a, b));
                            w.paint_quad(fill(
                                Bounds::new(point(l, r.origin.y), size(rr - l, r.size.height)),
                                p.accent.opacity(0.07),
                            ));
                        }
                        charts::paint_prepared(prepared, r, w, cx);
                        for (t, col) in [
                            (marks.map(|m| m[0]), p.accent),
                            (marks.map(|m| m[1]), p.tx),
                            (cursor.filter(|_| marks.is_none()), p.blue),
                            (log_sync_x, p.blue.opacity(0.65)),
                        ] {
                            if let Some(t) = t
                                && t >= a
                                && t <= b
                            {
                                let mut path = PathBuilder::stroke(px(2.));
                                path.move_to(point(x(t), r.origin.y));
                                path.line_to(point(x(t), r.bottom()));
                                if let Ok(path) = path.build() {
                                    w.paint_path(path, col)
                                }
                            }
                        }
                    },
                )
                .size_full(),
            );
        let mut graph = graph.relative().on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |s, _, _, _| {
                if let Some(Some(q)) = s.scope_slot(o) {
                    q.view.drag = None;
                }
            }),
        );
        if let Some([u, v]) = marks {
            for (t, tag, col) in [(u, "A", p.accent), (v, "B", p.tx)] {
                if t >= a && t <= b {
                    graph = graph.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(relative(((t - a) / span) as f32))
                            .child(
                                div()
                                    .ml(if t > b - span * 0.04 {
                                        px(-21.)
                                    } else {
                                        px(1.)
                                    })
                                    .bg(col)
                                    .text_color(p.bg)
                                    .px_1()
                                    .text_size(px(12.))
                                    .child(tag),
                            ),
                    );
                }
            }
        }
        for (slot,&id) in targets.iter().enumerate(){
            graph=graph.child(self.zone(src,lanes::Drop::Overlay(id),div().absolute().top(relative(edges[slot])).h(relative(edges[slot+1]-edges[slot])).w_full(),p,cx))
                .child(self.zone(src,lanes::Drop::Before(id),div().absolute().top(relative(edges[slot])).h(px(9.)).w_full()
                    .when(slot>0,|d|{
                        let prev=targets[slot-1];
                        let h1=v.lanes.heights.get(&prev).copied().unwrap_or(160.*groups[slot-1].len().min(5) as f32);
                        let h2=v.lanes.heights.get(&id).copied().unwrap_or(160.*groups[slot].len().min(5) as f32);
                        let measured=resize_bounds.clone();
                        d.cursor_row_resize().hover(move|d|d.bg(p.accent.opacity(0.25)))
                        .on_mouse_down(MouseButton::Left,cx.listener(move|s,e:&MouseDownEvent,_,cx|{
                            if let Some(r)=measured.get(){
                                s.drag=Some(Resize::ScopeLane(o,prev,id,f32::from(e.position.y),h1,h2,total/f32::from(r.size.height).max(1.)));
                                cx.stop_propagation();
                            }
                        }))
                    }),p,cx));
        }
        graph=graph.child(self.zone(src,lanes::Drop::End,div().absolute().bottom_0().h(px(9.)).w_full(),p,cx));
        let nav = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let hit = nav.clone();
        let drag = nav.clone();
        let summary = q
            .tracks()
            .find(|t| !t.points.is_empty())
            .map(|t| (t.points.clone(), t.revision));
        let overview = div()
            .id("wave-overview")
            .relative()
            .flex_1()
            .h_full()
            .bg(p.panel)
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if let Some(r) = hit.get()
                        && let Some(Some(q)) = s.scope_slot(o)
                    {
                        let x = lo + frac(r, e.position.x) * (hi - lo);
                        let offset = if x >= a && x <= b { x - a } else { span / 2. };
                        q.view.nav = Some(offset as f32);
                        q.adjust(x - offset, span);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if let Some(r) = drag.get()
                    && let Some(Some(q)) = s.scope_slot(o)
                {
                    if e.pressed_button != Some(MouseButton::Left) {
                        q.view.nav = None;
                        return;
                    }
                    if let Some(off) = q.view.nav {
                        q.adjust(lo + frac(r, e.position.x) * (hi - lo) - off as f64, span);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |s, _, _, _| {
                    if let Some(Some(q)) = s.scope_slot(o) {
                        q.view.nav = None;
                    }
                }),
            )
            .child(
                canvas(
                    move |r, w, cx| {
                        nav.set(Some(r));
                        let width = f32::from(r.size.width);
                        let height = f32::from(r.size.height);
                        let density = charts::raster_density(w, width, height);
                        let (pts, track_rev) = summary?;
                        let rev = overview_revision(lo, hi, index, width, height, density, &pts, track_rev, p.sub);
                        let chart_id = charts::hash_id("scope-overview", u64::from(o));
                        Some(charts::prepare_cached(chart_id, rev, r, w, cx, move || {
                            let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
                            let mut runs = Vec::new();
                            let mut cur = Vec::new();
                            for (i, pt) in pts.iter().enumerate() {
                                let v = pt.data[0];
                                if pt.gap && !cur.is_empty() {
                                    runs.push(std::mem::take(&mut cur));
                                }
                                if v.is_finite() {
                                    low = low.min(v);
                                    high = high.max(v);
                                    cur.push((if index { i as f64 } else { pt.ms as f64 }, v));
                                } else if !cur.is_empty() {
                                    runs.push(std::mem::take(&mut cur));
                                }
                            }
                            if !cur.is_empty() {
                                runs.push(cur);
                            }
                            let lanes = if low <= high && !runs.is_empty() {
                                vec![charts::RasterLane {
                                    runs: Arc::new(runs),
                                    lane_top: 0.,
                                    lane_bottom: height,
                                    min: low,
                                    max: high,
                                    pad_fraction: 0.12,
                                    color: p.sub,
                                    stroke: 1.1,
                                    fill: 0.0,
                                }]
                            } else {
                                Vec::new()
                            };
                            charts::RasterInput {
                                lanes,
                                start: lo,
                                end: hi,
                                width,
                                height,
                                density,
                                #[cfg(test)]
                                direct: false,
                            }
                        }))
                    },
                    move |r, prepared, w, cx| {
                        if let Some(prepared) = prepared {
                            charts::paint_prepared(prepared, r, w, cx);
                        }
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(relative(((a - lo) / (hi - lo)).clamp(0., 1.) as f32))
                    .w(relative((span / (hi - lo)).min(1.) as f32))
                    .h_full()
                    .bg(p.accent.opacity(0.14))
                    .border_1()
                    .border_color(p.accent),
            );
        let mut tick = band(p, 26.)
            .pl(px(160.))
            .pr_1()
            .text_size(px(12.))
            .text_color(p.sub);
        for i in 0..=4 {
            if i > 0 {
                tick = tick.child(spacer())
            }
            tick = tick.child(mono(fmt(a + span * i as f64 / 4.)))
        }
        let mut status = band(p, 30.).px_2().text_size(px(12.)).child(if index {
            "样本序号"
        } else {
            "接收时间 / ms"
        });
        if let Some([u, v]) = marks {
            status = status
                .child(mono(format!("A {}", fmt(u))).text_color(p.accent))
                .child(mono(format!("B {}", fmt(v))).text_color(p.tx))
                .child(mono(format!("Δ {}", fmt(v - u))));
        } else {
            status = status.child(format!("{:.1}×  ·  滚轮缩放，拖动平移", (hi - lo) / span))
        }
        let errors = q.tracks().map(|t| t.errors).sum::<usize>();
        if errors > 0 {
            status = status.child(format!("异常 {errors}"))
        }
        status = status
            .child(spacer())
            .child(div().text_color(p.tx).child(q.notice.clone()));
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .border_t_1()
            .border_color(p.edge)
            .when(v.focus, |d| d.flex_1().h_full())
            .when(!v.focus, |d| {
                d.h(dock_height)
                    .max_h(relative(0.54))
            })
            .child(bar)
            .child(tick)
            .child(div().flex().flex_1().min_h_0().child(labels).child(graph).when(dual,|d|d.child(right_axis)))
            .child(
                row()
                    .h(px(26.))
                    .flex_shrink_0()
                    .child(div().w(px(160.)).px_2().text_color(p.sub).child("全局概览"))
                    .child(overview),
            )
            .child(status)
    }
}
fn frac(r: Bounds<Pixels>, x: Pixels) -> f64 {
    (f32::from(x - r.origin.x) / f32::from(r.size.width).max(1.)).clamp(0., 1.) as f64
}
fn fmt(x: f64) -> String {
    if !x.is_finite() {
        "—".into()
    } else if x.abs() >= 1e7 || x != 0. && x.abs() < 0.001 {
        format!("{x:.3e}")
    } else {
        format!("{x:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}
pub(super) fn palette(p: Palette) -> [Hsla; 8] {
    settings::swatch_colors(settings::defaults(p.dark).map(|v| rgb(v).into()))
}
fn markers(q: &mut Scope) {
    let (a, b, _) = q.window();
    q.view.marks = Some([a + (b - a) * 0.4, a + (b - a) * 0.6]);
    q.view.range = Some((a, b));
}

fn scope_revision(
    a: f64,
    b: f64,
    index: bool,
    fills: &[f32],
    width: f32,
    height: f32,
    density: f32,
    traces: &[(crate::desktop::scope::PointPages, crate::desktop::scope::Channel, Hsla, u64)],
    slots:&[usize],edges:&[f32],
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    a.to_bits().hash(&mut h);
    b.to_bits().hash(&mut h);
    index.hash(&mut h);
    for fill in fills { fill.to_bits().hash(&mut h); }
    slots.hash(&mut h);for y in edges{y.to_bits().hash(&mut h)}
    width.to_bits().hash(&mut h);
    height.to_bits().hash(&mut h);
    density.to_bits().hash(&mut h);
    traces.len().hash(&mut h);
    for (pts, c, color, track_rev) in traces {
        pts.identity().hash(&mut h);
        track_rev.hash(&mut h);
        pts.len().hash(&mut h);
        if let Some(first) = pts.front() {
            first.row.hash(&mut h);
            first.element.hash(&mut h);
            first.ms.hash(&mut h);
        }
        if let Some(last) = pts.back() {
            last.row.hash(&mut h);
            last.element.hash(&mut h);
            last.ms.hash(&mut h);
        }
        c.col.hash(&mut h);c.unit.hash(&mut h);
        c.scale.to_bits().hash(&mut h);
        c.offset.to_bits().hash(&mut h);
        color.h.to_bits().hash(&mut h);
        color.s.to_bits().hash(&mut h);
        color.l.to_bits().hash(&mut h);
        color.a.to_bits().hash(&mut h);
    }
    h.finish()
}

fn overview_revision(
    lo: f64,
    hi: f64,
    index: bool,
    width: f32,
    height: f32,
    density: f32,
    pts: &crate::desktop::scope::PointPages,
    track_rev: u64,
    color: Hsla,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    lo.to_bits().hash(&mut h);
    hi.to_bits().hash(&mut h);
    index.hash(&mut h);
    width.to_bits().hash(&mut h);
    height.to_bits().hash(&mut h);
    density.to_bits().hash(&mut h);
    pts.identity().hash(&mut h);
    track_rev.hash(&mut h);
    pts.len().hash(&mut h);
    if let Some(last) = pts.back() {
        last.row.hash(&mut h);
        last.element.hash(&mut h);
        last.ms.hash(&mut h);
    }
    color.h.to_bits().hash(&mut h);
    color.s.to_bits().hash(&mut h);
    color.l.to_bits().hash(&mut h);
    color.a.to_bits().hash(&mut h);
    h.finish()
}

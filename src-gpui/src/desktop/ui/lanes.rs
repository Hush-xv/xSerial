//! Reasonix history/lanes + tray/monitor option chips, adapted to session-owned channels.
use super::*;
mod config;

impl trend::Trend {
    pub(super) fn set_channel_visible(&mut self, id: u64, on: bool) -> bool {
        if !on && !self.channels.iter().any(|c| c.map.id != id && c.visible) {
            return false;
        }
        let Some(c) = self.channels.iter_mut().find(|c| c.map.id == id) else {
            return false;
        };
        c.visible = on;
        if !self
            .channels
            .iter()
            .any(|c| c.visible && Some(c.map.id) == self.selected)
        {
            self.selected = self.channels.iter().find(|c| c.visible).map(|c| c.map.id);
        }
        self.lanes.solo = None;
        self.single = false;
        true
    }
}
impl scope::View {
    pub(super) fn set_channel_visible(&mut self, id: u64, on: bool) -> bool {
        let n = self.channels.iter().filter(|c| c.visible).count();
        let Some(c) = self.channels.iter_mut().find(|c| key(c.id, c.col) == id) else {
            return false;
        };
        if c.visible != on && ((!on && n <= 1) || (on && n >= 8)) {
            return false;
        }
        c.visible = on;
        self.lanes.solo = None;
        true
    }
}
use std::collections::HashMap;
pub(in crate::desktop) type Signals = Vec<(u64, String, String)>;

#[derive(Default)]
pub(in crate::desktop) struct Layout {
    groups: Vec<Vec<u64>>,
    pub heights: HashMap<u64, f32>,
    pub solo: Option<u64>,
    pub hover: Option<u64>,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Source {
    Text,
    Scope(bool),
}
#[derive(Clone, Copy)]
pub(super) enum Drop {
    Overlay(u64),
    Before(u64),
    End,
    Split,
    Up,
    Down,
    Solo,
}
#[derive(Clone)]
pub(super) struct Lift(pub EntityId, pub Source, pub u64, pub bool);
pub(super) fn key(id: u16, col: usize) -> u64 {
    ((id as u64) << 48) | col as u64
}
fn unit(items: &Signals, id: u64) -> &str {
    items
        .iter()
        .find(|x| x.0 == id)
        .map(|x| x.1.trim())
        .unwrap_or("")
}
impl Layout {
    pub fn rows(&self, items: &Signals) -> Vec<Vec<u64>> {
        let mut rows = Vec::new();
        for g in &self.groups {
            let mut r = vec![];
            let mut axes = vec![];
            for &id in g {
                if !items.iter().any(|x| x.0 == id) {
                    continue;
                }
                let u = unit(items, id);
                if !axes.contains(&u) && axes.len() == 2 {
                    rows.push(std::mem::take(&mut r));
                    axes.clear()
                }
                if !axes.contains(&u) {
                    axes.push(u)
                }
                r.push(id);
            }
            if !r.is_empty() {
                rows.push(r)
            }
        }
        for &(id, _, _) in items {
            if !rows.iter().flatten().any(|&v| v == id) {
                rows.push(vec![id])
            }
        }
        rows
    }
    // Persist ordinal positions only. Runtime channel IDs change when rules are imported.
    pub fn snapshot(&self, items: &Signals) -> Vec<(Vec<usize>, Option<f32>)> {
        self.rows(items)
            .into_iter()
            .map(|g| {
                let height = self.heights.get(&g[0]).copied();
                (
                    g.iter()
                        .filter_map(|id| items.iter().position(|a| a.0 == *id))
                        .collect(),
                    height,
                )
            })
            .collect()
    }
    pub fn restore(&mut self, items: &Signals, rows: &[(Vec<usize>, Option<f32>)]) {
        *self = Self::default();
        for (positions, h) in rows {
            let g: Vec<_> = positions
                .iter()
                .filter_map(|&i| items.get(i).map(|x| x.0))
                .collect();
            if let Some(&first) = g.first() {
                if let Some(h) = h {
                    self.heights.insert(first, *h);
                }
                self.groups.push(g)
            }
        }
    }
    pub fn preset(&mut self, items: &Signals, mode: usize) {
        self.hover = None;
        self.solo = None;
        self.groups.clear();
        self.heights.clear();
        for &(id, _, _) in items {
            let u = unit(items, id);
            let dest = self.groups.iter_mut().find(|g| match mode {
                1 => {
                    g.iter().any(|&v| unit(items, v) == u)
                        || g.iter().all(|&v| unit(items, v) == unit(items, g[0]))
                }
                2 => !u.is_empty() && unit(items, g[0]) == u,
                _ => false,
            });
            if let Some(g) = dest {
                g.push(id)
            } else {
                self.groups.push(vec![id])
            }
        }
    }
    fn change(&mut self, items: &Signals, id: u64, whole: bool, to: Drop) -> bool {
        let mut rows = self.rows(items);
        let Some(from) = rows.iter().position(|g| g.contains(&id)) else {
            return false;
        };
        if matches!(to, Drop::Solo) {
            self.solo = if self.solo == Some(id) {
                None
            } else {
                Some(id)
            };
            return true;
        }
        if matches!(to, Drop::Up | Drop::Down) {
            let i = if matches!(to, Drop::Up) {
                from.saturating_sub(1)
            } else {
                (from + 1).min(rows.len() - 1)
            };
            rows.swap(from, i);
        } else {
            let take = if whole {
                rows.remove(from)
            } else {
                rows[from].retain(|&x| x != id);
                if rows[from].is_empty() {
                    rows.remove(from);
                }
                vec![id]
            };
            match to {
                Drop::Overlay(other) => {
                    if whole || other == id {
                        return true;
                    }
                    let Some(dest) = rows.iter_mut().find(|g| g.contains(&other)) else {
                        return true;
                    };
                    let mut axes = vec![];
                    for &k in dest.iter().chain(take.iter()) {
                        if !axes.contains(&unit(items, k)) {
                            axes.push(unit(items, k))
                        }
                    }
                    if axes.len() > 2 {
                        return false;
                    }
                    dest.extend(take)
                }
                Drop::Before(other) if id == other && !whole => rows.insert(from, take),
                Drop::Before(other) => {
                    let Some(i) = rows.iter().position(|g| g.contains(&other)) else {
                        return true;
                    };
                    rows.insert(i, take)
                }
                Drop::Split => rows.insert((from + 1).min(rows.len()), take),
                Drop::End => rows.push(take),
                _ => unreachable!(),
            }
        }
        self.hover = None;
        self.groups = rows;
        self.solo = None;
        self.heights.retain(|k, _| items.iter().any(|x| x.0 == *k));
        true
    }
}
pub(super) fn signals(t: &trend::Trend) -> Signals {
    t.channels
        .iter()
        .map(|c| (c.map.id, c.map.unit.clone(), c.map.name.clone()))
        .collect()
}
pub(super) fn wave_items(v: &scope::View) -> Signals {
    v.channels
        .iter()
        .map(|c| (key(c.id, c.col), c.unit.clone(), c.name.clone()))
        .collect()
}
impl Console {
    fn move_signal(&mut self, src: Source, id: u64, whole: bool, to: Drop, cx: &mut Context<Self>) {
        let mut ok = true;
        match src {
            Source::Text => self.trend_change(cx, |a| {
                let t = &mut a.trend;
                ok = t.lanes.change(&signals(t), id, whole, to);
                if ok {
                    t.single = false;
                    t.selected = Some(id)
                }
            }),
            Source::Scope(o) => {
                if let Some(Some(q)) = self.scope_slot(o) {
                    let v = &mut q.view;
                    ok = v.lanes.change(&wave_items(v), id, whole, to);
                    if ok {
                        v.selected = v
                            .channels
                            .iter()
                            .position(|c| key(c.id, c.col) == id)
                            .unwrap_or(v.selected);
                        v.edit.clear();
                    }
                }
            }
        }
        if let Source::Scope(_) = src {
            self.regions.scope_layout(cx)
        }
        if !ok {
            self.offline
                .report("每条轨道最多两种单位，请拖到分隔线新建轨道".into(), false)
        }
        cx.notify()
    }
    pub(super) fn zone(
        &self,
        src: Source,
        to: Drop,
        base: Div,
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        let log = self.trend_log().entity_id();
        base.drag_over::<Lift>(move |d, l, _, _| {
            if l.0 != log || l.1 != src {
                return d;
            }
            match to {
                Drop::Overlay(id) if !l.3 && l.2 != id => d.bg(p.blue.opacity(0.13)),
                Drop::Before(_) | Drop::End => d.bg(p.blue),
                _ => d,
            }
        })
        .on_drop(cx.listener(move |s, l: &Lift, _, cx| {
            if l.0 == s.trend_log().entity_id() && l.1 == src {
                s.move_signal(src, l.2, l.3, to, cx)
            }
        }))
    }
    pub(super) fn grip(&self, src: Source, id: u64, p: Palette) -> impl IntoElement {
        div()
            .id(("lane-grip", id as usize))
            .text_color(p.sub)
            .cursor_move()
            .px_1()
            .child("⠿")
            .tooltip(|w, cx| widgets::tooltip("拖动整条轨道排序", w, cx))
            .on_drag(
                Lift(self.trend_log().entity_id(), src, id, true),
                |_, _, _, cx| cx.new(|_| TabPreview("移动轨道".into())),
            )
    }
    pub(super) fn tag(
        &self,
        src: Source,
        id: u64,
        label: String,
        col: Hsla,
        p: Palette,
        items: &Signals,
        grouped: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let owner = cx.weak_entity();
        let log = self.trend_log().entity_id();
        let preview = label.clone();
        let tint = p.tint(col);
        let mut options = vec![("切换单独观察".to_string(), Drop::Solo)];
        if grouped {
            options.push(("拆分为独立轨道".into(), Drop::Split))
        }
        options.extend([
            ("轨道上移".into(), Drop::Up),
            ("轨道下移".into(), Drop::Down),
        ]);
        for (other, _, name) in items {
            if *other != id {
                options.push((format!("合并到 {name}"), Drop::Overlay(*other)))
            }
        }
        div()
            .id(("lane-tag", id as usize))
            .flex()
            .items_center()
            .px(px(7.))
            .gap(px(5.))
            .h(px(25.))
            .rounded(px(6.))
            .border_1()
            .border_color(tint.edge)
            .bg(tint.base)
            .text_color(p.ink)
            .child(div().size(px(9.)).rounded(px(3.)).bg(col))
            .child(div().max_w(px(120.)).truncate().child(label))
            .hover(move |d| d.bg(tint.hover))
            .active(move |d| d.bg(tint.selected))
            .cursor_move()
            .tooltip(|w, cx| {
                widgets::tooltip(
                    "拖入图内叠加，拖到分隔线拆分 · 双击单独观察 · 右键管理",
                    w,
                    cx,
                )
            })
            .on_drag(Lift(log, src, id, false), move |_, _, _, cx| {
                cx.new(|_| TabPreview(preview.clone()))
            })
            .on_hover(cx.listener(move |s, on: &bool, _, cx| {
                if cx.has_active_drag() && *on {
                    return;
                }
                if let Source::Scope(o) = src {
                    if let Some(Some(q)) = s.scope_slot(o) {
                        let old = q.view.lanes.hover;
                        if (*on && old != Some(id)) || (!*on && old == Some(id)) {
                            q.view.lanes.hover = on.then_some(id);
                            s.regions.scope_layout(cx)
                        }
                    }
                } else {
                    let next = on.then_some(id);
                    let old = s.trend_log().read(cx).sim().watch.trend.lanes.hover;
                    if old != next && (*on || old == Some(id)) {
                        s.trend_change(cx, |a| a.trend.lanes.hover = next)
                    }
                }
            }))
            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                if e.click_count() == 2 {
                    s.move_signal(src, id, false, Drop::Solo, cx);
                    return;
                }
                match src {
                    Source::Text => s.trend_change(cx, |a| a.trend.selected = Some(id)),
                    Source::Scope(o) => {
                        if let Some(Some(q)) = s.scope_slot(o)
                            && let Some(i) =
                                q.view.channels.iter().position(|c| key(c.id, c.col) == id)
                        {
                            q.view.selected = i;
                            q.view.edit.clear();
                            s.regions.scope_layout(cx);
                            cx.notify()
                        }
                    }
                }
            }))
            .reason_context(move |mut menu, _, _| {
                for (name, action) in &options {
                    let owner = owner.clone();
                    let action = *action;
                    menu = menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if s.trend_log().entity_id() == log {
                                s.move_signal(src, id, false, action, cx)
                            }
                        });
                    }))
                }
                menu
            })
    }
}
pub(super) fn chip(
    id: impl Into<ElementId>,
    name: String,
    on: bool,
    tone: Hsla,
    p: Palette,
) -> Stateful<Div> {
    let tint = p.tint(tone);
    let check = div()
        .size(px(14.))
        .flex_shrink_0()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| {
            d.bg(tone)
                .child(div().text_color(p.bg).text_size(px(11.)).child("✓"))
        })
        .when(!on, |d| d.border_1().border_color(p.stroke));
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(name.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .h(px(28.))
        .pl(px(7.))
        .pr(px(9.))
        .rounded(px(6.))
        .border_1()
        .border_color(if on { tint.edge } else { p.stroke })
        .bg(if on { tint.base } else { p.panel })
        .hover(move |s| s.bg(if on { tint.hover } else { p.hover }))
        .active(move |s| s.bg(if on { tint.selected } else { p.pressed }))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(px(12.5))
        .child(check)
        .child(div().truncate().child(name))
}

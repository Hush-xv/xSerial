use super::*;
#[derive(Clone)]
pub(in crate::desktop) struct ColumnDraft {
    g: Grid,
    cursor: usize,
    button: usize,
    layout: Widths,
    focus: FocusHandle,
    restore: Option<FocusHandle>,
}

impl Console {
    pub(in crate::desktop) fn keyboard_columns(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let g = if self.offline.visible {
            let Some(v) = &self.offline.view else { return };
            v.grid()
        } else if self.decoded_text(cx) { Trice } else if self.log().read(cx).mode == Mode::Hex {
            Hex
        } else {
            Text
        };
        self.manage_columns(g, w, cx);
    }
    fn manage_columns(&mut self, g: Grid, w: &mut Window, cx: &mut Context<Self>) {
        let mut layout = self.widths(g);
        if matches!(g, Text) {
            let a = self.tab().log.read(cx).analysis();
            let [time, dir, line, bytes] = a.columns;
            let flags = [line, time, a.delta, dir, bytes];
            layout.hidden = (0..5).fold(0, |m, i| m | (u8::from(!flags[i]) << i));
        }
        let restore = w.focused(cx);
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        self.columns_dialog = Some(ColumnDraft {
            g,
            layout,
            cursor: 0,
            button: 0,
            focus,
            restore,
        });
        cx.notify()
    }
    pub(in crate::desktop) fn close_columns(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.column_start = None;
        if let Some(d) = self.columns_dialog.take() {
            self.return_from_columns(d.restore, w, cx);
        }
        cx.notify();
    }
    pub(in crate::desktop) fn column_keys(
        &mut self,
        key: &str,
        shift: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d)=&mut self.columns_dialog else{return};
        if key=="tab" {
            d.button=(d.button+if shift{3}else{1})%4;
            cx.notify();return
        }
        if key=="enter" || (d.button!=0 && matches!(key,"space"|" ")) {
            match d.button {
                1=>{d.layout=Widths::default();if matches!(d.g,Text){d.layout.hidden=16}cx.notify()},
                2=>self.close_columns(w, cx),
                _=>self.apply_columns(w, cx)
            }
            return;
        }
        d.button=0;
        let order = d.layout.order();
        let i = order[d.cursor];
        match key {
            "up" | "down" => {
                let next = if key == "up" {
                    d.cursor.saturating_sub(1)
                } else {
                    (d.cursor + 1).min(d.g.labels().len() - 1)
                };
                if shift && next != d.cursor {
                    d.layout.shift(i, order[next]);
                }
                d.cursor = next;
            }
            "left" | "right" => {
                let w = d.layout.width[i];
                let w = if w == 0 { d.g.defaults()[i] } else { w };
                d.layout.width[i] = (w as f32 + if key == "left" { -8. } else { 8. })
                    .clamp(d.g.min(i), 360.) as u16;
            }
            "space" | " " => d.layout.hidden ^= 1 << i,
            "home" => d.layout.width[i] = 0,
            _ => return,
        }
        cx.notify();
    }
    fn apply_columns(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.column_start = None;
        let Some(mut d) = self.columns_dialog.take() else {
            return;
        };
        let restore = d.restore.take();
        let g = d.g;
        if matches!(g, Text) {
            let visible = |i: usize| d.layout.hidden & (1 << i) == 0;
            self.log().update(cx, |l, cx| {
                let a = l.analysis_mut();
                a.columns = [visible(1), visible(3), visible(0), visible(4)];
                a.delta = visible(2);
                a.pan.set(0.);
                cx.notify();
            });
            d.layout.hidden = 0;
        }
        if matches!(g, Csv | Trp | Xlog) {
            self.reset_trace_selection()
        }
        let mut state = self.layout.get();
        state.grids[g as usize] = d.layout;
        self.layout.set(state);
        self.return_from_columns(restore, w, cx);
        cx.notify()
    }
    fn return_from_columns(&self, previous: Option<FocusHandle>, w: &mut Window, cx: &mut Context<Self>) {
        if self.exit_dialog || self.exiting {
            self.exit_focus.focus(w, cx)
        } else if let Some(handle) = previous {
            handle.focus(w, cx)
        } else {
            self.focus_workspace(w, cx)
        }
    }
    fn column_label(
        &self,
        g: Grid,
        i: usize,
        draft: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let target = self.context_column.clone();
        div()
            .id((
                "column-title",
                i + (g as usize) * 5 + usize::from(draft) * 30,
            ))
            .flex_1()
            .min_w_0()
            .truncate()
            .cursor_pointer()
            .when(
                self.column_start.is_some_and(|(src, from, _, editing)| {
                    src as usize == g as usize && editing == draft && i != from
                }),
                |d| d.hover(|d| d.bg(cx.theme().accent)),
            )
            .child(g.labels()[i])
            .when(matches!((g, i), (Text, 1 | 2) | (Hex, 0)), |d| {
                d.tooltip(move |w, cx| {
                    // A delayed hover can finish after the context menu takes focus.
                    if menus::active(w, cx) {
                        return cx.new(|_| gpui_kit::gpui::EmptyView).into();
                    }
                    gpui_kit::component::tooltip::Tooltip::new(if i == 2 {
                        "相邻记录的上位机时间差。同批数据可能为 0 ms，不能据此判断设备采样周期"
                    } else {
                        "上位机读写完成时间（UTC），分帧按首批字节计时。模拟会话使用模拟时钟"
                    })
                    .build(w, cx)
                })
            })
            .on_mouse_down(MouseButton::Right, move |_, _, _| target.set(Some(i)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.column_start = Some((g, i, e.position.x, draft));
                    if let Some(d) = &mut s.columns_dialog {
                        d.cursor = d
                            .layout
                            .order()
                            .iter()
                            .position(|v| *v == i)
                            .unwrap_or_default();
                    }
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, _, cx| {
                    let Some((src, from, x, editing)) = s.column_start.take() else {
                        return;
                    };
                    cx.notify();
                    if src as usize != g as usize
                        || editing != draft
                        || from == i
                        || (!draft && f32::from(e.position.x - x).abs() < 5.)
                    {
                        return;
                    }
                    if let Some(d) = s.columns_dialog.as_mut() {
                        if draft {
                            d.layout.shift(from, i);
                            d.cursor = d
                                .layout
                                .order()
                                .iter()
                                .position(|v| *v == from)
                                .unwrap_or_default();
                        }
                    } else if !draft {
                        let mut state = s.layout.get();
                        state.grids[g as usize].shift(from, i);
                        s.layout.set(state);
                        if matches!(g, Csv | Trp | Xlog) {
                            s.reset_trace_selection()
                        }
                    }
                    cx.notify();
                }),
            )
    }

    pub(super) fn columns_popup(&self, d: &ColumnDraft, p: Palette, cx: &Context<Self>) -> Div {
        let g = d.g;
        let order = d.layout.order();
        let n = g.labels().len();
        let mut body = dialogs::card(p, 480.)
            .id("columns-dialog")
            .role(Role::Dialog)
            .aria_label("管理列")
            .track_focus(&d.focus)
            .p_4()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("管理列"))
            .child(
                div()
                    .text_color(p.sub)
                    .child("↑↓ 选列 · ←→ 调宽 · Shift+↑↓ 移动 · 空格显隐 · Enter 应用"),
            );
        let width = self.log().read(cx).analysis().width;
        for (slot, &i) in order[..n].iter().enumerate() {
            let visible = d.layout.hidden & (1 << i) == 0;
            let size = d.layout.width[i];
            let mut item = row()
                .when(slot == d.cursor && d.button==0, |r| r.bg(p.selected))
                .gap_2()
                .child(self.column_label(g, i, true, cx))
                .child(mono(if size == 0 && !d.layout.fixed {
                    "自动".to_owned()
                } else {
                    format!("{} px", if size == 0 { g.defaults()[i] } else { size })
                }))
                .when(visible && g.folded(i, width), |row| {
                    row.child(div().text_color(p.sub).child("窄窗自动隐藏"))
                })
                .child(
                    mark(
                        btn(("visible", i), if visible { "显示" } else { "隐藏" }),
                        visible,
                        p,
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(d) = s.columns_dialog.as_mut() {
                            d.layout.hidden ^= 1 << i;
                            cx.notify()
                        }
                    })),
                );
            for up in [true, false] {
                let to = if up {
                    slot.saturating_sub(1)
                } else {
                    (slot + 1).min(n - 1)
                };
                item = item.child(
                    btn(
                        ("move-column", i * 2 + usize::from(up)),
                        if up { "上移" } else { "下移" },
                    )
                    .disabled(to == slot)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(d) = s.columns_dialog.as_mut() {
                            d.layout.shift(i, order[to]);
                            cx.notify()
                        }
                    })),
                );
            }
            body = body.child(shift::reorder(("column-order",g as usize*5+i),slot,true,item));
        }
        body = body.child(
            row()
                .child(btn("reset-columns", "恢复默认").when(d.button==1,|b|b.outline().border_2().border_color(p.accent)).on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(d) = s.columns_dialog.as_mut() {
                            d.layout = Widths::default();
                            if matches!(g, Text) {
                                d.layout.hidden = 16
                            }
                            cx.notify()
                        }
                    },
                )))
                .child(spacer())
                .child(
                    btn("cancel-columns", "取消").when(d.button==2,|b|b.outline().border_2().border_color(p.accent)).on_click(cx.listener(|s, _, w, cx| {
                        s.close_columns(w, cx);
                    })),
                )
                .child(
                    btn("apply-columns", "应用").when(d.button==3,|b|b.outline().border_2().border_color(p.accent))
                        .primary()
                        .on_click(cx.listener(move |s, _, w, cx| s.apply_columns(w, cx))),
                ),
        );
        dialogs::scrim()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.close_columns(w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(body)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.column_start = None),
            )
    }
}
#[derive(Clone, Copy)]
pub(in crate::desktop) enum Grid {
    Text,
    Hex,
    Csv,
    Trp,
    Xlog,
    Trice,
}
use Grid::*;
impl Grid {
    fn folded(self, i: usize, width: f32) -> bool {
        matches!(self, Text) && i == 2 && width < 1040.
            || matches!(self, Hex) && i < 2 && width < 880.
    }
    fn labels(self) -> &'static [&'static str] {
        match self {
            Text => &["行号", "时间", "间隔 / ms", "方向", "字节"],
            Hex => &["首字节时间", "方向", "偏移量"],
            Csv => &["源行", "时间", "长度 / B", "方向", "相邻 Δ ms"],
            Trp => &["行号", "时间", "Ticks", "ID", "相邻 Δ ms"],
            Xlog => &["行号", "时间 UTC", "等级", "ID", "相邻 Δ ms"],
            Trice => &["行号", "时间 UTC", "方向", "等级", "ID"],
        }
    }
    fn defaults(self) -> [u16; 5] {
        match self {
            Text => [64, 116, 97, 78, 64],
            Hex => [116, 60, 80, 0, 0],
            Trice => [56, 118, 54, 84, 68],
            _ => [66, 124, 108, 56, 118],
        }
    }
    fn min(self, i: usize) -> f32 {
        match self {
            Text => [44., 72., 72., 56., 44.][i],
            Hex => [80., 46., 58.][i],
            Trice => [42., 88., 46., 58., 48.][i],
            _ => [42., 72., 62., 42., 76.][i],
        }
    }
    pub(in crate::desktop) fn widths(
        self,
        state: Widths,
        space: f32,
        visible: [bool; 5],
    ) -> [f32; 5] {
        let mut widths = [0.; 5];
        let mut minimum = 0.;
        for (i, _) in self.labels().iter().enumerate() {
            if !visible[i] || state.hidden & (1 << i) != 0 {
                continue;
            }
            let value = state.width[i];
            let chars = match self {
                Hex => [12.,4.,8.,0.,0.][i],
                Trice => [7.,12.,4.,7.,7.][i],
                _ => 0.,
            };
            widths[i] = (if value != 0 { value as f32 }
                else if !state.fixed && chars > 0. { (chars * log_size() * 0.62 + 20.).ceil() }
                else { self.defaults()[i] as f32 })
                .clamp(self.min(i), 360.);
            minimum += self.min(i);
        }
        let sum = widths.iter().sum::<f32>();
        if sum > space && sum > minimum {
            let ratio = ((space - minimum) / (sum - minimum)).max(0.);
            for (i, w) in widths.iter_mut().enumerate() {
                if *w > 0. {
                    *w = self.min(i) + ((*w - self.min(i)) * ratio).floor()
                }
            }
        }
        widths
    }
}
#[derive(Default, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq)]
pub(in crate::desktop) struct Widths {
    width: [u16; 5],
    hidden: u8,
    #[serde(default)]
    fixed: bool,
    #[serde(default)]
    order: [u8; 5],
}
impl Widths {
    pub(in crate::desktop) fn valid_backup(&self)->bool{
        let mut order=self.order;
        order.sort_unstable();
        (order==[0;5] || order==[0,1,2,3,4]) && self.hidden<32 && self.width.iter().all(|x|*x<=360)
    }

    // A nonzero user width takes precedence over measurements.
    pub(in crate::desktop) fn measured(mut self, chars: [usize; 5], advance: f32) -> Self {
        if !self.fixed {
            for (i, width) in self.width.iter_mut().enumerate() {
                if *width == 0 {
                    *width = (chars[i] as f32 * advance + 20.).ceil().min(360.) as u16;
                }
            }
        }
        self
    }
    pub(in crate::desktop) fn order(self) -> [usize; 5] {
        let mut check = self.order;
        check.sort_unstable();
        if check == [0, 1, 2, 3, 4] {
            self.order.map(usize::from)
        } else {
            [0, 1, 2, 3, 4]
        }
    }
    pub(in crate::desktop) fn arranged<T>(
        self,
        mut cells: [Option<T>; 5],
    ) -> impl Iterator<Item = T> {
        self.order()
            .into_iter()
            .filter_map(move |i| cells[i].take())
    }
    fn shift(&mut self, from: usize, to: usize) {
        let mut order = self.order();
        let a = order.iter().position(|v| *v == from).unwrap();
        let b = order.iter().position(|v| *v == to).unwrap();
        if a < b {
            order[a..=b].rotate_left(1)
        } else {
            order[b..=a].rotate_right(1)
        }
        self.order = order.map(|v| v as u8);
    }
}
impl Console {
    pub(super) fn widths(&self, g: Grid) -> Widths {
        self.layout.get().grids[g as usize]
    }
    fn set_width(&mut self, g: Grid, i: usize, w: f32, cx: &mut Context<Self>) {
        let mut state = self.layout.get();
        state.grids[g as usize].width[i] = w.clamp(g.min(i), 360.).round() as u16;
        self.layout.set(state);
        cx.notify()
    }
    pub(super) fn change_columns(&mut self, g: Grid, i: usize, cx: &mut Context<Self>) {
        let mut state = self.layout.get();
        let grid = &mut state.grids[g as usize];
        let reset = i == g.labels().len();
        if reset {
            *grid = Widths::default()
        }
        if matches!(g, Csv | Trp | Xlog) {
            self.reset_trace_selection();
        }
        if matches!(g, Text) {
            self.log().update(cx, |l, cx| {
                let a = l.analysis_mut();
                match i {
                    2 => a.delta = !a.delta,
                    0..=4 => {
                        let index = [2, 0, 0, 1, 3][i];
                        a.columns[index] ^= true
                    }
                    _ => {
                        a.columns = [true, true, true, false];
                        a.delta = true
                    }
                }
                a.pan.set(0.);
                cx.notify();
            });
        } else if !reset {
            grid.hidden ^= 1 << i
        }
        self.layout.set(state);
        cx.notify()
    }
    pub(super) fn headings(
        &self,
        mut bar: Div,
        g: Grid,
        widths: [f32; 5],
        p: Palette,
        cx: &Context<Self>,
    ) -> Div {
        for (slot,i) in self.widths(g).order().into_iter().take(g.labels().len()).enumerate() {
            let label = g.labels()[i];
            let w = widths[i];
            if w == 0. {
                continue;
            }
            let active = matches!(self.drag,Some(Resize::Column(kind,j,..)) if kind as usize==g as usize && i==j);
            let handle = div()
                .id(("resize-log", g as usize * 5 + i))
                .role(Role::Splitter)
                .aria_label(format!("调整{label}列宽"))
                .cursor_col_resize()
                .w(px(10.))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when(active, |d| d.bg(p.blue.opacity(0.22)))
                .hover(|d| d.bg(p.blue.opacity(0.16)))
                .child(
                    div()
                        .w(px(1.))
                        .h_4()
                        .bg(if active { p.blue } else { p.stroke.opacity(0.56) }),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        if e.click_count == 2 {
                            s.drag = None;
                                    if s.widths(g).fixed {
                                        s.set_width(g, i, s.fit_column(g, i, cx), cx);
                                    } else {
                                        let mut state = s.layout.get();
                                        state.grids[g as usize].width[i] = 0;
                                        s.layout.set(state);
                                        cx.notify();
                                    }
                        } else {
                            s.drag = Some(Resize::Column(g, i, f32::from(e.position.x), w));
                            cx.notify()
                        }
                        cx.stop_propagation()
                    }),
                );
            bar = bar.child(shift::reorder(("heading-order",g as usize*5+i),slot,false,
                row()
                    .w(px(w))
                    .h_full()
                    .flex_shrink_0()
                    .gap_0()
                    .child(self.column_label(g, i, false, cx))
                    .child(handle),
            ));
        }
        bar
    }
    pub(super) fn column_menu(&self, bar: Div, g: Grid, cx: &Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let hidden = self.widths(g).hidden;
        let session = self.log();
        let offline = self.offline.visible;
        let target = self.context_column.clone();
        let a = self.tab().log.read(cx).analysis();
        let [time, dir, line, bytes] = a.columns;
        let width = a.width;
        let flags = [line, time, a.delta, dir, bytes];
        let auto = !self.widths(g).fixed;
        bar.reason_context(move |mut menu, _, _| {
            let owner_auto = owner.clone();
            let session_auto = session.clone();
            menu = menu.item(PopupMenuItem::new("自动适应列宽").checked(auto).on_click(move |_,_,cx| {
                let _ = owner_auto.update(cx, |s,cx| {
                    if s.log() != session_auto || s.offline.visible != offline { return; }
                    let mut layout = s.layout.get();
                    let grid = &mut layout.grids[g as usize];
                    grid.fixed = auto;
                    if !auto {
                        grid.width = [0;5];
                    } else {
                        for (i, slot) in grid.width[..g.labels().len()].iter_mut().enumerate() {
                            if *slot == 0 {
                                *slot = s.fit_column(g, i, cx).ceil() as u16;
                            }
                        }
                    }
                    s.layout.set(layout);
                    cx.notify();
                });
            }));
            let current = target.take().filter(|&i| i < g.labels().len());
            for (action, title) in ["管理列…", "适应列宽", "适应此列", "恢复此列宽度"]
                .into_iter()
                .enumerate()
            {
                if action >= 2 && current.is_none() {
                    continue;
                }
                let owner = owner.clone();
                let session = session.clone();
                menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if s.log() != session || s.offline.visible != offline {
                            return;
                        }
                        if action == 0 {
                            s.manage_columns(g, w, cx);
                        } else {
                            for i in 0..g.labels().len() {
                                if action == 1 || Some(i) == current {
                                    let width = if action == 3 {
                                        g.defaults()[i] as f32
                                    } else {
                                        s.fit_column(g, i, cx)
                                    };
                                    s.set_width(g, i, width, cx);
                                }
                            }
                        }
                        cx.notify()
                    });
                }));
            }
            menu = menu.separator();
            for (i, label) in g
                .labels()
                .iter()
                .copied()
                .chain(["恢复默认布局"])
                .enumerate()
            {
                let reset = i == g.labels().len();
                if reset {
                    menu = menu.separator()
                }
                let checked = !reset
                    && if matches!(g, Text) {
                        flags[i]
                    } else {
                        hidden & (1 << i) == 0
                    };
                let owner = owner.clone();
                let session = session.clone();
                let title = if checked && g.folded(i, width) {
                    format!("{label} · 窄窗自动隐藏")
                } else {
                    label.to_string()
                };
                menu = menu.item(PopupMenuItem::new(title).stay(!reset).checked(checked).on_click(
                    move |_, _, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if s.log() == session && s.offline.visible == offline {
                                s.change_columns(g, i, cx)
                            }
                        });
                    },
                ));
            }
            menu.group(if current.is_some(){5}else{3},"显示列")
        })
        .into_any_element()
    }
    fn fit_column(&self, g: Grid, i: usize, cx: &App) -> f32 {
        let log = self.tab().log.read(cx);
        let mut chars = 0;
        let pad = 14.;
        match g {
            Csv | Trp | Xlog => return self.fit_trace(i).max(g.min(i)),
            Hex => chars = [12, 4, 8][i],
            Trice => chars = [6, 12, 3, 8, 6][i],
            Text => {
                let n = log.displayed();
                for k in 0..n.min(256) {
                    let row = log.source(k * (n - 1) / n.min(256).saturating_sub(1).max(1));
                    chars = chars.max(match i {
                        0 => (row + 1).to_string().len(),
                        1 => 12,
                        2 => log.sim().interval(row).len(),
                        3 => 4,
                        _ => log.doc.row_range(row).len().to_string().len(),
                    })
                }
            }
        }
        if chars == 0 {
            g.defaults()[i] as f32
        } else {
            (chars as f32 * log.advance + pad).ceil().max(g.min(i))
        }
    }
    pub(super) fn drag_column(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(Resize::Column(g, i, x, w)) = self.drag {
            if e.pressed_button == Some(MouseButton::Left) {
                self.set_width(g, i, w + f32::from(e.position.x) - x, cx)
            } else {
                self.drag = None;
                cx.notify()
            }
        }
    }
}

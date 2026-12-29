//! Reasonix-Desktop frontend/pages/settings/fonts.rs: modal layout and virtual rows.
use super::*;
/// The list's rows, as high as a drop-down list's.
const ROW: f32 = 32.;
const LIST_WIDTH: f32 = 248.;
/// The list's height where the window has room; at least `MIN_LIST_HEIGHT`.
const LIST_HEIGHT: f32 = 320.;
const MIN_LIST_HEIGHT: f32 = 160.;
/// What the rest of the dialog takes of the window's height: title, search,
/// footer and margins.
const DIALOG_CHROME: f32 = 300.;
/// The dialog's width where the window has room (`Desktop::dialog`), what
/// it keeps from the window's edges, and the least width of the preview
/// beside the list: a narrower dialog puts the preview under the list.
const DIALOG_WIDTH: f32 = 640.;
const DIALOG_MARGIN: f32 = 16.;
const MIN_PREVIEW_WIDTH: f32 = 200.;

pub(super) struct Picker {
    pub open: bool,
    previous: Option<FocusHandle>,
    mono: bool,
    code: bool,
    query: Entity<InputState>,
    families: Vec<fonts::Family>,
    loading: bool,
    filtered: Vec<usize>,
    cursor: usize,
    preview: Option<usize>,
    scroll: UniformListScrollHandle,
}
impl Picker {
    pub fn new(w: &mut Window, cx: &mut Context<Settings>) -> Self {
        let query =
            cx.new(|cx| InputState::new(w, cx).placeholder("搜索字体名称，如 微软雅黑、Consolas"));
        cx.subscribe(&query, |s, _, event: &InputEvent, cx| {
            if s.picker.open && matches!(event, InputEvent::Change) {
                s.filter_fonts(cx);
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            let families = cx.background_spawn(async { fonts::list() }).await;
            let _ = weak.update(cx, |s, cx| {
                s.picker.loading = false;
                s.picker.families = families;
                if s.picker.open {
                    s.filter_fonts(cx);
                }
            });
        })
        .detach();
        Self {
            query,
            open: false,
            previous: None,
            mono: false,
            code:false,
            families: vec![],
            loading: true,
            filtered: vec![],
            cursor: 0,
            preview: None,
            scroll: UniformListScrollHandle::new(),
        }
    }
    fn selected(&self) -> Option<&fonts::Family> {
        self.filtered.get(self.cursor).map(|&i| &self.families[i])
    }
}
impl Settings {
    fn chosen(&self, mono: bool) -> &str {
        if mono {
            &self.draft.mono
        } else {
            &self.draft.ui
        }
    }
    fn filter_fonts(&mut self, cx: &mut Context<Self>) {
        let p = &mut self.picker;
        let query = fonts::fold(&p.query.read(cx).value());
        // Follow the picked family across query changes, as in Reasonix followed_pick.
        let picked = p.filtered.get(p.cursor).copied();
        p.preview = None;
        let chosen = if p.code {&self.draft.code_family} else if p.mono {
            &self.draft.mono
        } else {
            &self.draft.ui
        };
        p.filtered = p
            .families
            .iter()
            .enumerate()
            .filter(|(_, f)| (!p.mono || f.mono) && f.matches(&query))
            .map(|(i, _)| i)
            .collect();
        p.cursor = picked
            .and_then(|index| p.filtered.iter().position(|&i| i == index))
            .or_else(|| {
                picked
                    .is_none()
                    .then(|| {
                        p.filtered
                            .iter()
                            .position(|&i| p.families[i].name.eq_ignore_ascii_case(chosen))
                    })
                    .flatten()
            })
            .unwrap_or(0);
        if !p.filtered.is_empty() {
            p.scroll
                .scroll_to_item_strict(p.cursor, ScrollStrategy::Center);
        }
        cx.notify();
    }
    pub(super) fn font_button(&self, mono: bool, cx: &Context<Self>) -> Button {
        self.font_target(mono,false,cx)
    }
    pub(super) fn font_target(&self, mono:bool,code:bool,cx:&Context<Self>)->Button {
        let name=if code && self.draft.code_family.is_empty(){"选择字体"}else if code{&self.draft.code_family}else{self.chosen(mono)}.to_string();
        widgets::plain(
            if code {"code-face"}else if mono { "log-face" } else { "ui-face" },
            Palette::settings(cx),
        )
        .max_w_full()
        .pl(px(11.))
        .pr(px(10.))
        .gap(px(10.))
        .accessibility_label(name.clone())
        .child(
            div()
                .min_w_0()
                .max_w(px(240.))
                // Clipped to its line when cut short: a line as tall as
                // the family's descenders.
                .line_height(relative(1.5))
                .truncate()
            .font(if code{self.draft.code_face()}else{self.draft.face(mono)})
                .child(name.clone()),
        )
        .child(icon(I::ChevronRight).size(px(12.)))
        .tooltip(name)
        .on_click(cx.listener(move |s, _, w, cx| {
            s.picker.previous = w.focused(cx);
            s.picker.open = true;
            s.picker.mono = mono;
                s.picker.code=code;
            s.picker.filtered.clear();
            s.picker.query.update(cx, |q, cx| {
                q.set_value("", w, cx);
                q.focus(w, cx);
            });
            s.filter_fonts(cx)
        }))
    }
    pub(super) fn finish_picker(&mut self, accept: bool, w: &mut Window, cx: &mut Context<Self>) {
        if accept {
            let Some(f) = self.picker.selected() else {
                return;
            };
            if self.picker.code {
                self.draft.code_family = f.name.as_str().into();
                self.draft.optics.code_font=6;
            }else if self.picker.mono {
                self.draft.mono = f.name.as_str().into()
            } else {
                self.draft.ui = f.name.as_str().into()
            }
            self.note = "";
        }
        self.picker.open = false;
        self.picker
            .previous
            .take()
            .unwrap_or_else(|| self.focus.clone())
            .focus(w, cx);
        cx.notify()
    }
    pub(super) fn picker_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.picker.query.read(cx).is_composing() {
            return;
        }
        let p = &mut self.picker;
        p.preview = None;
        match e.keystroke.key.as_str() {
            "escape" => self.finish_picker(false, w, cx),
            "enter" => self.finish_picker(true, w, cx),
            "up" | "down" if !p.filtered.is_empty() => {
                p.cursor = if e.keystroke.key == "up" {
                    p.cursor.saturating_sub(1)
                } else {
                    (p.cursor + 1).min(p.filtered.len() - 1)
                };
                p.scroll.scroll_to_item(p.cursor, ScrollStrategy::Center);
                cx.notify()
            }
            "pageup" | "pagedown" | "home" | "end" if !p.filtered.is_empty() => {
                let last = p.filtered.len() - 1;
                let step = 8usize;
                p.cursor = match e.keystroke.key.as_str() {
                    "home" => 0,
                    "end" => last,
                    "pageup" => p.cursor.saturating_sub(step),
                    _ => (p.cursor + step).min(last),
                };
                if !paging::glide_to_row(
                    &p.scroll,
                    p.cursor,
                    p.filtered.len(),
                    ScrollStrategy::Nearest,
                ) {
                    p.scroll.scroll_to_item(p.cursor, ScrollStrategy::Nearest);
                }
                cx.notify()
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
    }
    pub(super) fn font_browser(
        &self,
        p: Palette,
        height: f32,
        available_width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let picker = &self.picker;
        let mono = picker.mono;
        let n = picker.filtered.len();
    let code=picker.code; let heading=if code {"发送框字体"}else if mono {
            "日志等宽字体"
        } else {
            "界面字体"
        };
        let owner = cx.weak_entity();
        let list = uniform_list("installed-fonts", n, move |range, _, cx| {
            let Some(view) = owner.upgrade() else {
                return vec![];
            };
            let state = view.read(cx);
            let picker = &state.picker;
            range
                .filter_map(|i| {
                    let &index = picker.filtered.get(i)?;
                    let family = &picker.families[index];
            let current = family.name == if code{state.draft.code_family.as_ref()}else{state.chosen(mono)};
                    let hover = owner.clone();
                    let click = owner.clone();
                    Some(
                        div()
                            .id(("font-family", i))
                            .relative()
                            .w_full()
                            .h(px(ROW))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded(px(4.))
                            .text_size(widgets::font_size(13.))
                            .text_color(p.ink)
                            .cursor_pointer()
                            .gap_2()
                            .when(i == picker.cursor, |d| {
                                d.bg(p.row_selected)
                                    .child(widgets::selection_mark(p.accent))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(family.shown.clone()),
                            )
                            .when(family.shown != family.name, |d| {
                                d.child(
                                    div()
                                        .max_w(px(230.))
                                        .truncate()
                                        .text_color(p.sub)
                                        .child(family.name.clone()),
                                )
                            })
                            .when(current, |d| {
                                d.child(div().text_color(p.accent).child("已选"))
                            })
                            .hover(move |style| style.bg(p.hover))
                            .on_hover(move |over, _, cx| {
                                let _ = hover.update(cx, |s, cx| {
                                    let p = &mut s.picker;
                                    if !p.open || p.filtered.get(i) != Some(&index) {
                                        return;
                                    }
                                    if *over {
                                        p.preview = Some(index)
                                    } else if p.preview == Some(index) {
                                        p.preview = None
                                    } else {
                                        return;
                                    }
                                    cx.notify()
                                });
                            })
                            .on_click(move |event: &ClickEvent, w, cx| {
                                let _ = click.update(cx, |s, cx| {
                                    if s.picker.filtered.get(i) == Some(&index) {
                                        s.picker.cursor = i;
                                        s.picker.preview = None;
                                        if event.click_count() >= 2 {
                                            s.finish_picker(true, w, cx)
                                        } else {
                                            cx.notify()
                                        }
                                    }
                                });
                            }),
                    )
                })
                .collect()
        })
        .size_full()
        .track_scroll(&picker.scroll);
        let mut preview = div()
            .bg(p.bg)
            .border_1()
            .border_color(p.edge)
            .rounded(px(6.))
            .min_w_0()
            .p_3()
            .flex_1()
            .flex()
            .flex_col()
            .justify_center();
        if let Some(f) = picker
            .preview
            .and_then(|i| picker.families.get(i))
            .or_else(|| picker.selected())
        {
            let mut draft = self.draft.clone();
            if mono {
                draft.mono = f.name.as_str().into()
            } else {
                draft.ui = f.name.as_str().into()
            }
            let size = if mono { draft.log_size() } else { draft.size() };
            preview = preview
                .child(
                    div()
                        .text_color(p.sub)
                        .truncate()
                        .child(format!("预览  ·  {}     {:.1} px", f.name, size)),
                )
                .child(
                    div()
                        .font(draft.face(mono))
                        .text_size(px(size))
                        .line_height(px(if mono {
                            draft.log_height()
                        } else {
                            (size * 1.5).round()
                        }))
                        .child(
                            div()
                                .truncate()
                                .child("串口调试  Serial Monitor   0O 1Il 8B"),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(p.rx)
                                .child("↓ RX   00 55 AA FF   0123456789"),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(p.tx)
                                .child("↑ TX   AT+INFO       WiMi  .,:;"),
                        ),
                );
        }
        let empty = if picker.loading {
            "正在读取系统字体…"
        } else if picker.families.is_empty() {
            "读取字体失败，请重新打开设置中心"
        } else {
            "没有匹配字体，试试更短的名称"
        };

        let list_height = (height - DIALOG_CHROME).clamp(MIN_LIST_HEIGHT, LIST_HEIGHT);
        let width = (available_width - 2. * DIALOG_MARGIN).min(DIALOG_WIDTH);
        let stacked = width - 48. < LIST_WIDTH + 16. + MIN_PREVIEW_WIDTH;
        let list = div()
            .size_full()
            .flex()
            .relative()
            .when(n > 0, |d| {
                d.child(div().min_w_0().flex_1().h_full().child(list))
                    .child(scroll::vertical(&picker.scroll, p))
            })
            .when(n == 0, |d| {
                d.items_center()
                    .justify_center()
                    .text_color(p.sub)
                    .child(empty)
            });
        let title = row()
            .gap_2()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(widgets::font_size(18.))
                    .child(heading),
            )
            .child(div().text_color(p.sub).child(format!("{n} 款")))
            .child(spacer())
            .child(
                tool("font-back", I::X, "取消选择 · Esc")
                    .on_click(cx.listener(|s, _, w, cx| s.finish_picker(false, w, cx))),
            );
        let body = div()
            .px(px(24.))
            .pt(px(22.))
            .pb(px(20.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(title)
            .when(mono, |d| {
                d.child(
                    div()
                        .text_color(p.sub)
                        .child("仅显示可打印 ASCII 等宽的字体"),
                )
            })
            .child(
                widgets::input(&picker.query)
                    .cleanable(true)
                    .prefix(icon(I::Search)),
            )
            .child(
                div()
                    .flex()
                    .when(stacked, |d| d.flex_col())
                    .gap(px(16.))
                    .when(!stacked, |d| d.h(px(list_height)))
                    .child(
                        div()
                            .when(stacked, |d| d.h(px(list_height)))
                            .when(!stacked, |d| d.w(px(LIST_WIDTH)).flex_shrink_0().h_full())
                            .border_1()
                            .border_color(p.edge)
                            .rounded(px(6.))
                            .bg(p.bg)
                            .overflow_hidden()
                            .child(list),
                    )
                    .child(preview),
            );
        div()
            .w(px(width))
            .max_h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(p.panel)
            .border_1()
            .border_color(p.edge)
            .rounded(px(8.))
            .shadow(widgets::flyout_shadow(p.dark))
            .child(body)
            .child(
                row()
                    .gap_2()
                    .p_4()
                    .bg(p.bg)
                    .border_t_1()
                    .border_color(p.edge)
                    .child(
                        div()
                            .text_size(widgets::font_size(12.))
                            .text_color(p.sub)
                            .child("↑ ↓ 预览    Enter 选择    Esc 返回"),
                    )
                    .child(spacer())
                    .child(
                        Button::new("select-font")
                            .primary()
                            .bg(p.accent)
                            .border_color(p.accent)
                            .min_w(px(96.))
                            .label("选择")
                            .disabled(n == 0)
                            .on_click(cx.listener(|s, _, w, cx| s.finish_picker(true, w, cx))),
                    )
                    .child(
                        widgets::plain("cancel-font", p)
                            .min_w(px(96.))
                            .label("取消")
                            .on_click(cx.listener(|s, _, w, cx| s.finish_picker(false, w, cx))),
                    ),
            )
    }
}

use super::*;

pub(super) fn utf16_range_to_utf8(text: &str, range: Range<usize>) -> Range<usize> {
    let start_u16 = range.start.min(range.end);
    let end_u16 = range.start.max(range.end);
    let mut u16_pos = 0usize;
    let mut start_byte = None;
    let mut end_byte = None;
    for (byte_idx, ch) in text.char_indices() {
        if start_byte.is_none() && u16_pos >= start_u16 {
            start_byte = Some(byte_idx);
        }
        if end_byte.is_none() && u16_pos >= end_u16 {
            end_byte = Some(byte_idx);
            break;
        }
        let next_u16 = u16_pos + ch.len_utf16();
        if start_byte.is_none() && next_u16 > start_u16 {
            start_byte = Some(byte_idx);
        }
        if end_byte.is_none() && next_u16 > end_u16 {
            end_byte = Some(byte_idx + ch.len_utf8());
            break;
        }
        u16_pos = next_u16;
    }
    let len = text.len();
    let lo = start_byte.unwrap_or(len);
    if start_u16 == end_u16 {
        return lo..lo;
    }
    let hi = end_byte.unwrap_or(len).max(lo);
    lo..hi
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let utf8 = utf16_range_to_utf8(&self.ime_marked, range);
        let lo_u16 = self.ime_marked[..utf8.start].encode_utf16().count();
        let hi_u16 = lo_u16 + self.ime_marked[utf8.clone()].encode_utf16().count();
        *adjusted_range = Some(lo_u16..hi_u16);
        Some(self.ime_marked[utf8].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let n = self.ime_marked.encode_utf16().count();
        Some(UTF16Selection {
            range: n..n,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        (!self.ime_marked.is_empty()).then(|| 0..self.ime_marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.ime_marked.is_empty() {
            self.ime_marked.clear();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked.clear();
        if text.is_empty() {
            cx.notify();
            return;
        }
        let bytes = encode_text_bytes(text, self.codec);
        if !bytes.is_empty() {
            self.selection = None;
            self.follow = true;
            self.scroll_to_bottom();
            cx.emit(TerminalEvent::SendImmediate(bytes));
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ime_marked = new_text.to_owned();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (crow, ccol) = self.term.cursor_pos();
        let x = element_bounds.origin.x + px(self.pad_x + ccol as f32 * self.cell_w);
        let y = element_bounds.origin.y + px(self.pad_y + crow as f32 * self.cell_h);
        Some(Bounds::new(
            point(x, y),
            size(px(self.cell_w.max(8.)), px(self.cell_h.max(16.))),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(0)
    }
}

impl Render for TerminalView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let focused = self.focus.is_focused(w);
        let total_rows = self.term.total_rows();
        let (cur_global_row, cur_col) = self.term.cursor_global_pos();
        let cur_visible = self.term.cursor_visible();
        let selection = self.normalized_selection();
        let sel_bg = cx.theme().selection;
        let row_h = log_height();
        let font_size = px(log_size());
        let entity = cx.entity();
        let ime_preedit = self.ime_marked.clone();
        let pad_x = self.pad_x;
        let pad_y = self.pad_y;
        let active_hit = self.search_hits.get(self.search_idx).copied();

        let list = uniform_list("serial-terminal-rows", total_rows, move |range, _, cx| {
            let this = entity.read(cx);
            range
                .map(|global_row| {
                    let is_cursor_row = cur_visible && global_row == cur_global_row;
                    let preedit = if is_cursor_row && !ime_preedit.is_empty() {
                        Some(ime_preedit.as_str())
                    } else {
                        None
                    };
                    let row_hits: Vec<(usize, usize, bool)> = this
                        .search_hits
                        .iter()
                        .filter(|&&(r, _, _)| r == global_row)
                        .map(|&(r, c0, c1)| (c0, c1, active_hit == Some((r, c0, c1))))
                        .collect();
                    let (text, marks) = build_row_styled(
                        this.term.row_at(global_row),
                        &RowPaintCtx {
                            global_row,
                            cursor_col: is_cursor_row.then_some(cur_col),
                            focused,
                            selection,
                            search_hits: &row_hits,
                            ime_preedit: preedit,
                            p,
                            sel_bg,
                        },
                    );
                    let row_entity_down = entity.clone();
                    let row_entity_move = entity.clone();
                    let row_entity_up = entity.clone();
                    let row_entity_rdown = entity.clone();
                    div()
                        .id(("term-row", global_row))
                        .h(px(row_h))
                        .w_full()
                        .px(px(pad_x))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .cursor_text()
                        .child(StyledText::new(text).with_highlights(marks))
                        .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                            row_entity_down.update(cx, |v, cx| {
                                v.focus.focus(w, cx);
                                let col = v.col_for_x(e.position.x);
                                let sb = v.term.scrollback_len();
                                if v.term.mouse_reporting()
                                    && !e.modifiers.shift
                                    && global_row >= sb
                                {
                                    if let Some(bytes) =
                                        v.term.encode_mouse(0, col, global_row - sb, true)
                                    {
                                        cx.emit(TerminalEvent::SendImmediate(bytes));
                                    }
                                    return;
                                }
                                if e.click_count >= 2 {
                                    v.selection = v.word_bounds(global_row, col);
                                    v.dragging = false;
                                    if v.cfg.copy_on_select {
                                        v.copy_selection(cx);
                                    }
                                } else {
                                    v.selection = Some(((global_row, col), (global_row, col)));
                                    v.dragging = true;
                                }
                                cx.notify();
                            });
                            cx.stop_propagation();
                        })
                        .on_mouse_down(MouseButton::Right, move |e, w, cx| {
                            row_entity_rdown.update(cx, |v, cx| {
                                v.focus.focus(w, cx);
                                let col = v.col_for_x(e.position.x);
                                let sb = v.term.scrollback_len();
                                if v.term.mouse_reporting()
                                    && !e.modifiers.shift
                                    && global_row >= sb
                                {
                                    if let Some(bytes) =
                                        v.term.encode_mouse(2, col, global_row - sb, true)
                                    {
                                        cx.emit(TerminalEvent::SendImmediate(bytes));
                                    }
                                } else if v.cfg.right_click_paste && !e.modifiers.shift {
                                    v.paste_from_clipboard(cx);
                                } else {
                                    v.open_context_menu(e.position, w, cx);
                                }
                            });
                            cx.stop_propagation();
                        })
                        .on_mouse_move(move |e, _, cx| {
                            if e.pressed_button == Some(MouseButton::Left) {
                                row_entity_move.update(cx, |v, cx| {
                                    if v.dragging {
                                        let col = v.col_for_x(e.position.x);
                                        if let Some((start, _)) = v.selection {
                                            v.selection = Some((start, (global_row, col)));
                                            cx.notify();
                                        }
                                    }
                                });
                            }
                        })
                        .on_mouse_up(MouseButton::Left, move |e, _, cx| {
                            row_entity_up.update(cx, |v, cx| {
                                let sb = v.term.scrollback_len();
                                if v.term.mouse_reporting()
                                    && !e.modifiers.shift
                                    && !v.dragging
                                    && global_row >= sb
                                {
                                    let col = v.col_for_x(e.position.x);
                                    if let Some(bytes) =
                                        v.term.encode_mouse(0, col, global_row - sb, false)
                                    {
                                        cx.emit(TerminalEvent::SendImmediate(bytes));
                                    }
                                    return;
                                }
                                if v.dragging {
                                    v.dragging = false;
                                    let single_click =
                                        v.selection.is_some_and(|(a, b)| a == b);
                                    if single_click {
                                        v.selection = None;
                                    } else if v.cfg.copy_on_select {
                                        v.copy_selection(cx);
                                    }
                                    cx.notify();
                                }
                            });
                        })
                })
                .collect()
        })
        .size_full()
        .track_scroll(&self.scroll);

        // Transparent geometry + IME registration layer over the terminal viewport.
        let ime_entity = cx.entity();
        let ime_paint_entity = cx.entity();
        let focus_handle = self.focus.clone();
        let geom_and_ime = canvas(
            move |bounds, w, cx| {
                let changed = ime_entity
                    .read(cx)
                    .last_viewport
                    .is_none_or(|prev| prev != bounds);
                if changed {
                    ime_entity.update(cx, |v, _| v.sync_size(bounds, w));
                }
                bounds
            },
            move |bounds, _, w, cx| {
                w.handle_input(
                    &focus_handle,
                    ElementInputHandler::new(bounds, ime_paint_entity.clone()),
                    cx,
                );
            },
        )
        .absolute()
        .inset_0();

        let confirm_banner = self.paste_confirm.as_ref().map(|(text, lines)| {
            let full_text = text.clone();
            let first_line = text
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .lines()
                .find(|l| !l.is_empty())
                .unwrap_or_default()
                .to_owned();
            let delay = self.cfg.paste_line_delay_ms;
            band(p, 36.)
                .bg(p.tx.opacity(0.14))
                .border_b_1()
                .border_color(p.tx.opacity(0.5))
                .child(div().text_color(p.tx).font_weight(FontWeight::SEMIBOLD).child(format!(
                    "多行粘贴确认：共 {lines} 行（行延时 {delay} ms），避免误触发多条命令"
                )))
                .child(spacer())
                .child(
                    btn("term-paste-ok", "确认全部粘贴")
                        .primary()
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.request_paste_text(full_text.clone(), true, cx);
                        })),
                )
                .child(
                    btn("term-paste-one", "仅粘首行")
                        .outline()
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.request_paste_text(first_line.clone(), true, cx);
                        })),
                )
                .child(
                    btn("term-paste-cancel", "取消")
                        .ghost()
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.paste_confirm = None;
                            cx.notify();
                        })),
                )
        });

        let search_banner = self.search_open.then(|| {
            let hit_summary = if self.search_query.trim().is_empty() {
                "输入关键词查找回滚历史".to_owned()
            } else if self.search_hits.is_empty() {
                "无匹配".to_owned()
            } else {
                format!("第 {} / {} 处", self.search_idx + 1, self.search_hits.len())
            };
            band(p, 36.)
                .bg(p.chrome)
                .border_b_1()
                .border_color(p.edge)
                .gap_2()
                .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                    match e.keystroke.key.as_str() {
                        "escape" => {
                            v.close_search(w, cx);
                            cx.stop_propagation();
                            w.prevent_default();
                        }
                        "enter" => {
                            v.step_search(!e.keystroke.modifiers.shift, cx);
                            cx.stop_propagation();
                            w.prevent_default();
                        }
                        _ => {}
                    }
                }))
                .child(div().w(px(240.)).child(widgets::input(&self.search_input).small()))
                .child(div().text_size(px(12.)).text_color(p.sub).child(hit_summary))
                .child(
                    btn("term-find-prev", "上一处")
                        .ghost()
                        .disabled(self.search_hits.is_empty())
                        .on_click(cx.listener(|v, _, _, cx| v.step_search(false, cx))),
                )
                .child(
                    btn("term-find-next", "下一处")
                        .ghost()
                        .disabled(self.search_hits.is_empty())
                        .on_click(cx.listener(|v, _, _, cx| v.step_search(true, cx))),
                )
                .child(spacer())
                .child(
                    tool("term-find-close", I::X, "关闭查找 · Esc")
                        .on_click(cx.listener(|v, _, w, cx| v.close_search(w, cx))),
                )
        });

        div()
            .id("serial-terminal-surface")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .track_focus(&self.focus)
            .when(focused, |d| d.key_context(TERMINAL_CONTEXT))
            .border_1()
            .border_color(p.blue.opacity(0.))
            .focus_visible(|d| d.border_color(p.blue))
            .font(log_font())
            .text_size(font_size)
            .line_height(px(row_h))
            .text_color(p.ink)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _, w, cx| {
                    v.focus.focus(w, cx);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|v, e: &MouseDownEvent, w, cx| {
                    v.focus.focus(w, cx);
                    if v.cfg.right_click_paste && !e.modifiers.shift {
                        v.paste_from_clipboard(cx);
                    } else {
                        v.open_context_menu(e.position, w, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, _, _, cx| {
                    if v.dragging {
                        v.dragging = false;
                        if v.cfg.copy_on_select && v.selection.is_some_and(|(a, b)| a != b) {
                            v.copy_selection(cx);
                        }
                        cx.notify();
                    }
                }),
            )
            .on_scroll(cx.listener(|v, e: &ScrollEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(v.cell_h)).y);
                if v.term.mouse_reporting() && !e.modifiers.shift && dy.abs() > 0.1 {
                    let btn = if dy > 0. { 64 } else { 65 };
                    if let Some(bytes) = v.term.encode_mouse(btn, 0, 0, true) {
                        cx.emit(TerminalEvent::SendImmediate(bytes));
                    }
                    cx.stop_propagation();
                    return;
                }
                if dy > 0. {
                    v.follow = false;
                } else if dy < 0. {
                    let top = v.scroll.0.borrow().base_handle.logical_scroll_top().0;
                    if top + v.term.rows() + 2 >= v.term.total_rows() {
                        v.follow = true;
                    }
                }
                cx.notify();
            }))
            .children(search_banner)
            .children(confirm_banner)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .py(px(pad_y))
                    .child(geom_and_ime)
                    .child(list)
                    .when(!self.follow && self.term.scrollback_len() > 0, |d| {
                        d.child(
                            div().absolute().right_4().bottom_3().child(
                                btn("term-jump-bottom", "↓ 回到最新")
                                    .outline()
                                    .bg(p.flyout)
                                    .tooltip("跳回最新输出并恢复自动跟随 · Shift+End")
                                    .on_click(cx.listener(|v, _, w, cx| {
                                        v.scroll_to_bottom();
                                        v.focus.focus(w, cx);
                                        cx.notify();
                                    })),
                            ),
                        )
                    })
                    .child(scrollbar::scrollbar(
                        "term-scroll",
                        &self.scroll.0.borrow().base_handle,
                        p.dark,
                    )),
            )
    }
}

pub(super) fn measure_cell(w: &Window) -> (f32, f32) {
    let ts = w.text_system();
    let cw = ts
        .advance(ts.resolve_font(&log_font()), px(log_size()), '0')
        .map_or((log_size() * 0.6).max(6.), |a| f32::from(a.width).max(6.));
    (cw, log_height().max(14.))
}

fn cell_style(
    attrs: Attrs,
    is_selected: bool,
    is_cursor: bool,
    focused: bool,
    p: Palette,
    sel_bg: Hsla,
) -> Option<HighlightStyle> {
    if is_cursor {
        return Some(HighlightStyle {
            color: Some(if focused { p.bg } else { p.ink }),
            background_color: Some(if focused { p.accent } else { p.accent.opacity(0.35) }),
            ..Default::default()
        });
    }
    if is_selected {
        return Some(HighlightStyle {
            color: Some(p.ink),
            background_color: Some(sel_bg),
            ..Default::default()
        });
    }
    if attrs == Attrs::default() {
        return None;
    }
    let mut fg = attrs.fg.to_rgb().map(|v| Hsla::from(rgb(v)));
    let mut bg = attrs.bg.to_rgb().map(|v| Hsla::from(rgb(v)));
    if attrs.inverse() {
        let f = fg.unwrap_or(p.ink);
        let b = bg.unwrap_or(p.bg);
        fg = Some(b);
        bg = Some(f);
    }
    if attrs.hidden() {
        fg = Some(bg.unwrap_or(p.bg));
    } else if attrs.dim() {
        fg = Some(fg.unwrap_or(p.ink).opacity(0.55));
    }
    Some(HighlightStyle {
        color: fg,
        background_color: bg,
        font_weight: attrs.has(ATTR_BOLD).then_some(FontWeight::BOLD),
        font_style: attrs.has(ATTR_ITALIC).then_some(FontStyle::Italic),
        underline: attrs.has(ATTR_UNDERLINE).then(|| UnderlineStyle {
            thickness: px(1.),
            color: fg,
            wavy: false,
        }),
        strikethrough: attrs.has(ATTR_STRIKE).then(|| StrikethroughStyle {
            thickness: px(1.),
            color: fg,
        }),
        ..Default::default()
    })
}

struct RowPaintCtx<'a> {
    global_row: usize,
    cursor_col: Option<usize>,
    focused: bool,
    selection: Option<((usize, usize), (usize, usize))>,
    search_hits: &'a [(usize, usize, bool)],
    ime_preedit: Option<&'a str>,
    p: Palette,
    sel_bg: Hsla,
}

/// Coalesces consecutive cells with identical visual style into minimal `HighlightStyle` runs.
fn build_row_styled(
    row: Option<&serial_core::terminal::Row>,
    ctx: &RowPaintCtx<'_>,
) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let RowPaintCtx {
        global_row,
        cursor_col,
        focused,
        selection,
        search_hits,
        ime_preedit,
        p,
        sel_bg,
    } = *ctx;
    let Some(row) = row else {
        return (" ".into(), Vec::new());
    };
    let cols = row.cells.len();
    let mut last = cols;
    while last > 0 && row.cells[last - 1].width == 1 && row.cells[last - 1].ch == ' ' && row.cells[last - 1].attrs == Attrs::default() {
        last -= 1;
    }
    if let Some(cc) = cursor_col {
        last = last.max((cc + 1).min(cols));
    }
    if let Some(((r0, _), (r1, c1))) = selection
        && global_row >= r0
        && global_row <= r1
    {
        let need = if global_row == r1 { (c1 + 1).min(cols) } else { cols };
        last = last.max(need);
    }
    if last == 0 && ime_preedit.is_none() {
        return (" ".into(), Vec::new());
    }

    let mut text = String::with_capacity(last + ime_preedit.map_or(0, str::len));
    let mut marks: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut cur_run: Option<(usize, HighlightStyle)> = None;

    let push_piece = |s: &str, style: Option<HighlightStyle>, text: &mut String, marks: &mut Vec<(Range<usize>, HighlightStyle)>, cur_run: &mut Option<(usize, HighlightStyle)>| {
        let start = text.len();
        text.push_str(s);
        let end = text.len();
        match (cur_run.as_mut(), style) {
            (Some((_, existing)), Some(st)) if *existing == st => {}
            (Some(_), Some(st)) => {
                let (r_start, prev_st) = cur_run.take().unwrap();
                marks.push((r_start..start, prev_st));
                *cur_run = Some((start, st));
            }
            (Some(_), None) => {
                let (r_start, prev_st) = cur_run.take().unwrap();
                marks.push((r_start..start, prev_st));
            }
            (None, Some(st)) => {
                *cur_run = Some((start, st));
            }
            (None, None) => {}
        }
        let _ = end;
    };

    let mut c = 0;
    while c < last {
        if let Some(pre) = ime_preedit
            && cursor_col == Some(c)
        {
            let ime_style = Some(HighlightStyle {
                color: Some(p.ink),
                background_color: Some(p.accent.opacity(0.22)),
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(p.accent),
                    wavy: false,
                }),
                ..Default::default()
            });
            push_piece(pre, ime_style, &mut text, &mut marks, &mut cur_run);
        }
        let cell = row.cells[c];
        if cell.width == 0 {
            c += 1;
            continue;
        }
        let is_selected = selection.is_some_and(|((r0, c0), (r1, c1))| {
            if global_row < r0 || global_row > r1 {
                false
            } else if r0 == r1 {
                c >= c0 && c <= c1
            } else if global_row == r0 {
                c >= c0
            } else if global_row == r1 {
                c <= c1
            } else {
                true
            }
        });
        let is_cursor = cursor_col == Some(c) && ime_preedit.is_none();
        let search_match = search_hits
            .iter()
            .find(|&&(c0, c1, _)| c >= c0 && c <= c1)
            .map(|&(_, _, is_active)| is_active);
        let style = if let Some(is_active) = search_match
            && !is_cursor
            && !is_selected
        {
            Some(HighlightStyle {
                color: Some(if is_active { p.bg } else { p.search_ink }),
                background_color: Some(if is_active { p.accent } else { p.search_match }),
                ..Default::default()
            })
        } else {
            cell_style(cell.attrs, is_selected, is_cursor, focused, p, sel_bg)
        };
        let mut buf = [0u8; 4];
        let s = cell.ch.encode_utf8(&mut buf);
        push_piece(s, style, &mut text, &mut marks, &mut cur_run);
        c += 1;
    }

    if let Some((r_start, st)) = cur_run.take()
        && r_start < text.len()
    {
        marks.push((r_start..text.len(), st));
    }
    if text.is_empty() {
        text.push(' ');
    }
    (text, marks)
}

#[cfg(test)]
mod tests {
    use super::utf16_range_to_utf8;

    #[test]
    fn utf16_range_to_utf8_handles_cjk_surrogates_inverted_and_oob() {
        let s = "a你好😀b";
        // UTF-16 offsets: 'a'=0, '你'=1, '好'=2, '😀'=3..5, 'b'=5..6
        assert_eq!(&s[utf16_range_to_utf8(s, 0..1)], "a");
        assert_eq!(&s[utf16_range_to_utf8(s, 1..3)], "你好");
        assert_eq!(&s[utf16_range_to_utf8(s, 3..5)], "😀");
        // Midpoint inside surrogate pair snaps cleanly to valid UTF-8 char boundaries.
        assert_eq!(&s[utf16_range_to_utf8(s, 3..4)], "😀");
        assert_eq!(&s[utf16_range_to_utf8(s, 4..5)], "😀");
        assert_eq!(&s[utf16_range_to_utf8(s, 4..4)], "");
        // Inverted and out-of-bounds ranges never panic.
        assert_eq!(&s[utf16_range_to_utf8(s, 5..1)], "你好😀");
        assert_eq!(&s[utf16_range_to_utf8(s, 0..999)], s);
        assert_eq!(&s[utf16_range_to_utf8(s, 50..99)], "");
    }
}

use super::*;
use std::ops::Range;

// Coordinates are in the filtered list, then column, then UTF-8 byte.
// Sorting two positions gives the same range for forward and reverse drags.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Pos(pub usize, pub usize, pub usize);

#[derive(Default)]
pub(super) struct Selection {
    anchor: Option<Pos>,
    end: Option<Pos>,
    dragging: bool,
    edge: AutoScroll,
    pub(super) line: Option<Entity<DragLine>>,
}

// A horizontal drag changes just one line. Keep its cached view only for
// the gesture, and keep the same row renderer and caret hit testing.
pub(super) type DrawLine = Rc<dyn Fn(usize, Option<(Pos, Pos)>) -> Stateful<Div>>;
#[derive(Default)]
pub(super) struct DragLine {
    pub(super) draw: std::cell::RefCell<Option<DrawLine>>,
    pub(super) span: std::cell::Cell<Option<(Pos, Pos)>>,
    pub(super) row: usize,
}

impl Render for DragLine {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.draw.get_mut().as_ref().map_or_else(
            || div().into_any_element(),
            |draw| draw(self.row, self.span.get()).into_any_element(),
        )
    }
}

impl Selection {
    // Windows counts consecutive presses across widgets. After filtering, a second
    // press on the disappearing menu must not start a selection in the new rows.
    pub(super) fn accepts_press(&self, row: usize, clicks: usize) -> bool {
        clicks <= 1 || self.end.is_some_and(|pos| pos.0 == row)
    }

    // The last move event can precede the release by several characters.
    pub(super) fn finish(&mut self, pos: Pos) -> bool {
        if !self.dragging {
            return false;
        }
        self.end = Some(pos);
        self.stop();
        true
    }
    pub(super) fn stop(&mut self) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        self.line = None;
        self.edge.stop();
    }
    pub(super) fn start(&mut self, pos: Pos, extend: bool) {
        self.stop();
        if !extend || self.anchor.is_none() {
            self.anchor = Some(pos);
        }
        self.end = Some(pos);
        self.dragging = true;
    }
    pub(super) fn all(&mut self, rows: usize) {
        self.stop();
        self.anchor = Some(Pos(0, 0, 0));
        self.end = Some(Pos(rows - 1, 5, usize::MAX));
    }
    pub(super) fn span(&self) -> Option<(Pos, Pos)> {
        let (a, b) = (self.anchor?, self.end?);
        (a != b).then_some((a.min(b), a.max(b)))
    }
}

// Render and copy exactly the same six fields, including the original row
// number and the delta relative to the previous record in the source.
pub(super) fn cells(data: &Trace, i: usize) -> [String; 6] {
    let [a,b,c,d,e] = metadata(data,i);
    [a,b,c,d,e,data.rows[i].message.clone()]
}
pub(super) fn metadata(data: &Trace, i: usize) -> [String; 5] {
    let r = &data.rows[i];
    [
        data.row_number(i).to_string(),
        r.time
            .get(11..)
            .filter(|_| r.time.as_bytes().get(10) == Some(&b' '))
            .unwrap_or(&r.time)
            .to_owned(),
        if data.serial_csv || data.text_encoding.is_some() {
            r.payload.len().to_string()
        } else {
            r.event
                .as_ref()
                .map_or_else(|| r.ticks.to_string(), |e| e.level.clone())
        },
        if data.serial_csv || data.text_encoding.is_some() {
            trp::text::direction(r.id).into()
        } else if r.event.is_some() {
            if r.is_extension() {
                "X0".into()
            } else {
                r.id.to_string()
            }
        } else {
            format!("{:02X}", r.id)
        },
        if i == 0 || (data.text_encoding.is_some() && (r.time.is_empty() || data.rows[i-1].time.is_empty() || r.id == 2 || data.rows[i-1].id == 2)) {
            "—".into()
        } else {
            trp::timeline::delta_ms(r,&data.rows[i-1],false)
        },
    ]
}

pub(super) fn selected(
    span: (Pos, Pos),
    row: usize,
    col: usize,
    text: &str,
) -> Option<Range<usize>> {
    let (a, b) = span;
    let cell = (row, col);
    if cell < (a.0, a.1) || cell > (b.0, b.1) {
        return None;
    }
    let start = if cell == (a.0, a.1) {
        text.floor_char_boundary(a.2.min(text.len()))
    } else {
        0
    };
    let end = if cell == (b.0, b.1) {
        text.floor_char_boundary(b.2.min(text.len()))
    } else {
        text.len()
    };
    Some(start..end)
}

fn copy_text_only(
    _order: [usize; 5],
    data: &Trace,
    shown: &[usize],
    span: (Pos, Pos),
) -> Option<(String, usize)> {
    // The live text view copies only the intersection with the message column.
    let mut text = String::new();
    let mut units = 1usize;
    let mut count = 0usize;
    for row in span.0.0..=span.1.0 {
        let value = &data.rows.get(*shown.get(row)?)?.message;
        let Some(range) = selected(span, row, 5, value) else { continue };
        let slice = &value[range];
        if count > 0 {
            text.push_str("\r\n");
            units += 2;
        }
        units += slice.encode_utf16().count();
        if units > 8 * 1024 * 1024 {
            return None;
        }
        text.push_str(slice);
        count += 1;
    }
    Some((text, count))
}

fn copy_full_rows(
    order: [usize; 5],
    widths: [f32; 5],
    data: &Trace,
    shown: &[usize],
    rows: std::ops::RangeInclusive<usize>,
) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut units = 1usize;
    let mut count = 0usize;
    for row in rows {
        let values = cells(data, *shown.get(row)?);
        if count > 0 {
            text.push_str("\r\n");
            units += 2;
        }
        let mut first = true;
        for col in order.into_iter().chain([5]) {
            if col < 5 && widths[col] == 0. {
                continue;
            }
            if !first {
                text.push('\t');
                units += 1;
            }
            first = false;
            let value = &values[col];
            units += value.encode_utf16().count();
            if units > 8 * 1024 * 1024 {
                return None;
            }
            text.push_str(value);
        }
        count += 1;
    }
    Some((text, count))
}

impl TraceView {
    // A click has no character range. Copy the current message without
    // turning the row highlight into a text selection or losing the anchor.
    pub(super) fn copy_bounds(&self) -> Option<(Pos, Pos)> {
        self.shown.get(self.selected)?;
        Some(self.selection.span().unwrap_or((
            Pos(self.selected, 5, 0),
            Pos(self.selected, 5, usize::MAX),
        )))
    }

    pub(super) fn select_all_rows(&mut self) {
        if !self.shown.is_empty() {
            self.player.last = None;
            self.selection.all(self.shown.len());
        }
    }
}

impl Console {
    pub(super) fn copy_trace(&mut self, full: bool, cx: &mut Context<Self>) {
        let Some(grid) = self.offline.view.as_ref().map(TraceView::grid) else {
            return;
        };
        let widths = grid.widths(self.widths(grid), f32::MAX, [true; 5]);
        let order = self.widths(grid).order();
        let Some(v) = self.offline.view.as_mut() else {
            return;
        };
        let Some(bounds) = v.copy_bounds() else { return };
        v.player.last = None;
        v.selection.stop();
        let data = v.data.clone();
        let shown = v.shown.clone();
        cx.spawn(async move |weak, cx| {
            let (result, shown) = cx
                .background_spawn(async move {
                    let res = if full {
                        copy_full_rows(order, widths, &data, &shown, bounds.0.0..=bounds.1.0)
                    } else {
                        copy_text_only(order, &data, &shown, bounds)
                    };
                    (res, shown)
                })
                .await;
            let _ = weak.update(cx, |s, cx| {
                if !s.offline.visible
                    || !s.offline.view.as_ref().is_some_and(|v| {
                        Arc::ptr_eq(&v.shown, &shown) && v.copy_bounds() == Some(bounds)
                    })
                {
                    return;
                }
                if let Some((text, n)) = result {
                    if text.is_empty() {
                        return;
                    }
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    s.offline.report(
                        if full {
                            format!("已复制全部 {n} 行（含元信息）")
                        } else {
                            format!("已复制 {n} 行文本")
                        },
                        true,
                    );
                    cx.notify();
                } else {
                    s.offline.notice = "选区超过 16 MiB，请缩小选区或导出日志".into();
                    cx.notify();
                }
            });
        })
        .detach()
    }

    pub(super) fn trace_drag(&mut self, pos: Option<Pos>, y: Pixels, w: &Window, cx: &mut Context<Self>) {
        let Some(v) = &mut self.offline.view else {
            return;
        };
        if !v.selection.dragging {
            return;
        }
        if let Some(at) = pos
            && Some(at) != v.selection.end
        {
            v.selection.end = Some(at);
            if let Some(line) = &v.selection.line
                && at.0 == v.selected && line.read(cx).draw.borrow().is_some()
            {
                line.read(cx).span.set(v.selection.span());
                w.request_isolated_view_redraw(line.entity_id());
            } else {
                v.selection.line = None;
                if v.selected != at.0 {
                    v.player.pause_at(at.0);
                    v.selected = at.0;
                    self.regions.refresh(&[Part::Playback, Part::Trend], cx);
                }
                self.regions.refresh(&[Part::Offline], cx);
            }
        }
        let bounds = v.scroll.0.borrow().base_handle.bounds();
        // Edge scrolling should not move the first/last visible row out
        // from under a horizontal selection or spin at a document boundary.
        let delta = AutoScroll::compute_delta(y, bounds).filter(|&dy| {
            let outside = y < bounds.top() || y > bounds.bottom();
            (outside || v.selection.anchor.map(|a| a.0) != Some(v.selected))
                && if dy < px(0.) { v.selected > 0 } else { v.selected + 1 < v.shown.len() }
        });
        v.selection.edge.set(delta, cx, |delta, s, cx| {
            let Some(v) = &mut s.offline.view else { return };
            if !s.offline.visible || !v.selection.dragging {
                v.selection.stop();
                return;
            }
            let Some(Pos(row, col, byte)) = v.selection.end else {
                return;
            };
            let down = delta > px(0.);
            let step = (f32::from(delta).abs() / log_height()).ceil() as usize;
            let next = if down {
                (row + step).min(v.shown.len() - 1)
            } else {
                row.saturating_sub(step)
            };
            if next == row {
                v.selection.edge.stop();
                return;
            }
            v.selection.line = None;
            v.selection.end = Some(Pos(next, col, byte));
            v.player.pause_at(next);
            v.selected = next;
            v.scroll.scroll_to_item(
                next,
                if down {
                    ScrollStrategy::Bottom
                } else {
                    ScrollStrategy::Top
                },
            );
            s.refresh_replay(true, cx);
        });
    }
}

#[cfg(test)]
mod dual_copy_tests {
    use super::{Pos, Selection, copy_full_rows, copy_text_only};
    use crate::desktop::trp::{Record, Trace};
    use serial_core::Document;

    #[test]
    fn follow_up_click_requires_a_press_in_the_same_projection() {
        let mut selection = Selection::default();
        assert!(selection.accepts_press(2, 1));
        selection.start(Pos(2, 5, 0), false);
        assert!(selection.finish(Pos(2, 5, 2)));
        assert!(selection.accepts_press(2, 2));
        assert!(!selection.accepts_press(0, 2));
        let filtered = Selection::default();
        assert!(!filtered.accepts_press(0, 2));
        assert!(filtered.accepts_press(0, 1));
    }

    #[test]
    fn offline_dual_copy_text_only_and_full_metadata() {
        let trace = Trace {
            text_encoding: None,
            serial_csv: true,
            csv_crc: 0,
            csv_cuts: Vec::new(),
            csv_warning: String::new(),
            colors: Default::default(),
            source_rows: vec![1, 2],
            rows: vec![
                Record {
                    wave: None,
                    time: "2026-12-25 12:05:48.397".into(),
                    millis: 1000,
                    ticks: 0,
                    id: 1,
                    event: None,
                    message: "hello".into(),
                    payload: 0..5,
                },
                Record {
                    wave: None,
                    time: "2026-12-25 12:05:48.400".into(),
                    millis: 1003,
                    ticks: 0,
                    id: 0,
                    event: None,
                    message: "world".into(),
                    payload: 5..10,
                },
            ],
            ids: vec![0, 1],
            capture: None,
            raw: Document::default(),
        };
        let shown = [0usize, 1];
        let order = [0, 1, 2, 3, 4];
        let widths = [60., 100., 50., 50., 50.];

        let (plain, n_plain) =
            copy_text_only(order, &trace, &shown, (Pos(0, 0, 0), Pos(1, 5, 5))).unwrap();
        assert_eq!(n_plain, 2);
        assert_eq!(plain, "hello\r\nworld");

        let (full, n_full) = copy_full_rows(order, widths, &trace, &shown, 0..=1).unwrap();
        assert_eq!(n_full, 2);
        let lines: Vec<_> = full.split("\r\n").collect();
        assert_eq!(lines[0], "1\t12:05:48.397\t5\tTX\t—\thello");
        assert_eq!(lines[1], "2\t12:05:48.400\t5\tRX\t3\tworld");
    }
}

//! Sparse mapping: ordinary rows remain native GPUI list items. Only oversized
//! records add continuation items, each holding at most 16 short text elements.
use super::*;
use std::ops::Range;
const GROUP: usize = 16;
struct Entry {
    row: usize,
    item: usize,
    parts: usize,
}
#[derive(Default)]
pub(super) struct Wrap {
    entries: Vec<Entry>,
    columns: usize,
    extra: usize,
    wide_rows: Vec<(usize, usize)>,
    anchor: Option<(usize, usize)>,
}
impl Wrap {
    fn wide_matches(&self, doc: &Document) -> bool {
        let wide = doc.wide_rows();
        self.wide_rows.len() == wide.len()
            && self
                .wide_rows
                .iter()
                .zip(wide.iter())
                .all(|(&(r, len), &row)| r == row && len == doc.row_range(row).len())
    }
    fn layout(&mut self, doc: &Document, columns: usize) {
        self.entries.clear();
        self.wide_rows.clear();
        self.columns = columns;
        self.extra = 0;
        for &row in doc.wide_rows() {
            let len = doc.row_range(row).len();
            let parts = len.div_ceil(columns * GROUP);
            self.wide_rows.push((row, len));
            self.entries.push(Entry {
                row,
                item: row + self.extra,
                parts,
            });
            self.extra += parts - 1;
        }
    }
    pub(super) fn item(&self, row: usize) -> usize {
        let n = self.entries.partition_point(|e| e.row < row);
        if n == 0 {
            return row;
        }
        let e = &self.entries[n - 1];
        row + e.item - e.row + e.parts - 1
    }
    fn logical(&self, item: usize) -> (usize, usize) {
        let n = self.entries.partition_point(|e| e.item <= item);
        if n == 0 {
            return (item, 0);
        }
        let e = &self.entries[n - 1];
        let part = item - e.item;
        if part < e.parts {
            (e.row, part)
        } else {
            (e.row + part + 1 - e.parts, 0)
        }
    }
    fn offset(&self, doc: &Document, byte: usize, height: f32) -> ListOffset {
        let row = doc.row_at(byte).unwrap_or(0);
        let col = byte.saturating_sub(doc.start(row));
        let visual = if doc.row_range(row).len() > serial_core::WIDE {
            col / self.columns.max(1)
        } else {
            0
        };
        ListOffset {
            item_ix: self.item(row) + visual / GROUP,
            offset_in_item: px((visual % GROUP) as f32 * height),
        }
    }
    fn bytes(&self, doc: &Document, item: usize, sub: usize) -> Range<usize> {
        let (row, part) = self.logical(item);
        let r = doc.row_range(row);
        let start = r.start + (part * GROUP + sub) * self.columns;
        if start >= r.end {
            return r.end..r.end;
        }
        let end = (start + self.columns).min(r.end);
        doc.character_floor(start)..doc.character_floor(end)
    }
}
impl Lab {
    pub(super) fn line_px(&self) -> f32 {
        self.simulation.as_ref().map_or(20., |s| s.row_height())
    }
    pub(super) fn flow_top(&self) -> usize {
        if self.doc.lines() == 0 {
            return 0;
        }
        let ofs = self.flow.logical_scroll_top();
        if self.filtered() {
            let row = self.source(ofs.item_ix);
            return self.doc.start(row.min(self.doc.lines().saturating_sub(1)));
        }
        let row = self.wrap.logical(ofs.item_ix).0;
        if row >= self.doc.lines() {
            return self.doc.byte_len();
        }
        if self.doc.row_range(row).len() <= serial_core::WIDE {
            return self.doc.start(row);
        }
        let sub =
            ((f32::from(ofs.offset_in_item) / self.line_px()).floor() as usize).min(GROUP - 1);
        self.wrap.bytes(&self.doc, ofs.item_ix, sub).start
    }
    pub(super) fn reflow(&mut self, width: f32) {
        if self.filtered() {
            return;
        }
        if self.doc.wide_rows().is_empty() {
            if !self.wrap.entries.is_empty() {
                self.wrap = Wrap::default();
                self.flow.reset(self.doc.lines());
            }
            return;
        }
        let columns = (((width - 2.) / self.advance).floor() as usize).max(8);
        if columns == self.wrap.columns && self.wrap.wide_matches(&self.doc) {
            return;
        }
        let live = self.simulation.as_ref().is_some_and(|s| s.live());
        let top = self.flow_top();
        let anchor = self
            .wrap
            .anchor
            .filter(|(previous, _)| *previous == top)
            .map_or(top, |(_, a)| a);
        self.wrap.layout(&self.doc, columns);
        self.flow.reset(self.wrap.item(self.doc.lines()));
        if live {
            self.flow.scroll_to_end();
            self.wrap.anchor = None;
        } else {
            self.flow
                .scroll_to(self.wrap.offset(&self.doc, anchor, self.line_px()));
            self.wrap.anchor = Some((self.flow_top(), anchor));
        }
    }
    pub(super) fn seek(&mut self, byte: usize, cx: &mut Context<Self>) {
        self.cancel_log_glides();
        let row = self.doc.row_at(byte).unwrap_or(0);
        match self.mode {
            Mode::Flow => {
                if self.filtered() {
                    if let Some(i) = self.visible(row) {
                        self.jump(i, cx)
                    }
                    return;
                }
                self.flow
                    .scroll_to(self.wrap.offset(&self.doc, byte, self.line_px()));
                // Preserve the exact requested byte across width changes. The
                // first painted column can precede it by a full visual line.
                self.wrap.anchor = Some((self.flow_top(), byte));
            }
            Mode::Hex => self.jump(byte / self.hex_stride(), cx),
            Mode::B => {
                let Some(index) = self.visible(row) else {
                    return;
                };
                self.jump(index, cx);
                let x = (byte - self.doc.start(row)) as f32 * self.advance;
                if self.simulation.is_some() {
                    self.set_desktop_pan(x);
                } else {
                    let handle = &self.uniform.0.borrow().base_handle;
                    handle.set_offset(point(px(-x), handle.offset().y));
                }
            }
            _ => self.jump(row, cx),
        }
        cx.notify();
    }
    pub(super) fn flow_item(&self, v: &Entity<Lab>, item: usize, cx: &App) -> AnyElement {
        if self.filtered() {
            return make_row(self, v, item, cx);
        }
        let row = self.wrap.logical(item).0;
        if row >= self.doc.lines() {
            return div().into_any_element();
        }
        if self.doc.row_range(row).len() <= serial_core::WIDE {
            return make_row(self, v, row, cx);
        }
        let mut group = div().w_full();
        for sub in 0..GROUP {
            let bytes = self.wrap.bytes(&self.doc, item, sub);
            if bytes.is_empty() {
                break;
            }
            group = group.child(make_fragment(self, v, row, bytes, cx));
        }
        group.into_any_element()
    }
}
#[cfg(test)]
mod tests {
    use super::{Document, GROUP, Wrap};
    #[test]
    fn round_trip() {
        let mut d = Document::default();
        d.append(b"prefix\n");
        d.append(&vec![b'z'; 65536]);
        d.append(b"\nshort\n");
        d.append("中文".repeat(2500).as_bytes());
        let mut wrap = Wrap::default();
        for cols in [57, 113, 57] {
            wrap.layout(&d, cols);
            for i in 0..d.lines() {
                assert_eq!(wrap.logical(wrap.item(i)), (i, 0));
            }
            for &i in d.wide_rows() {
                let mut pos = d.start(i);
                for item in wrap.item(i)..wrap.item(i + 1) {
                    for sub in 0..GROUP {
                        let r = wrap.bytes(&d, item, sub);
                        assert_eq!(r.start, pos);
                        assert!(std::str::from_utf8(&d.slice(r.clone())).is_ok());
                        pos = r.end;
                    }
                }
                assert_eq!(pos, d.row_range(i).end);
            }
        }
    }

    #[test]
    fn wide_matches_detects_new_or_cleared_wide_rows_at_same_columns() {
        let mut d = Document::default();
        d.append(&vec![b'a'; serial_core::WIDE + 1024]);
        d.append(b"\n");
        let mut wrap = Wrap::default();
        wrap.layout(&d, 80);
        assert_eq!(d.wide_rows().len(), 1);
        assert!(wrap.wide_matches(&d));

        // Appending a second wide row at identical column width must invalidate wrap layout.
        d.append(&vec![b'b'; serial_core::WIDE + 1024]);
        d.append(b"\n");
        assert_eq!(d.wide_rows().len(), 2);
        assert!(!wrap.wide_matches(&d));
        wrap.layout(&d, 80);
        assert!(wrap.wide_matches(&d));
    }
}

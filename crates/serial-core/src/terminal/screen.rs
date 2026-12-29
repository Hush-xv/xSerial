use super::*;
use std::collections::VecDeque;

#[derive(Clone, Debug)]
pub(super) struct SavedCursor {
    pub(super) col: usize,
    pub(super) row: usize,
    pub(super) attrs: Attrs,
    pub(super) pending_wrap: bool,
    pub(super) origin_mode: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Screen {
    pub(super) cols: usize,
    pub(super) rows: usize,
    pub(super) grid: Vec<Row>,
    pub(super) scrollback: VecDeque<Row>,
    pub(super) cursor_col: usize,
    pub(super) cursor_row: usize,
    pub(super) pending_wrap: bool,
    pub(super) scroll_top: usize,
    pub(super) scroll_bottom: usize,
    pub(super) origin_mode: bool,
    pub(super) saved: Option<SavedCursor>,
    pub(super) tab_stops: Vec<bool>,
}

impl Screen {
    pub(super) fn new(cols: usize, rows: usize, next_gen: &mut u64) -> Self {
        let mut grid = Vec::with_capacity(rows);
        for _ in 0..rows {
            *next_gen += 1;
            grid.push(Row::blank(cols, Attrs::default(), *next_gen));
        }
        let mut tab_stops = vec![false; cols];
        for i in (8..cols).step_by(8) {
            tab_stops[i] = true;
        }
        Self {
            cols,
            rows,
            grid,
            scrollback: VecDeque::new(),
            cursor_col: 0,
            cursor_row: 0,
            pending_wrap: false,
            scroll_top: 0,
            scroll_bottom: rows.saturating_sub(1),
            origin_mode: false,
            saved: None,
            tab_stops,
        }
    }

    pub(super) fn touch_row(&mut self, r: usize, next_gen: &mut u64) {
        if let Some(row) = self.grid.get_mut(r) {
            *next_gen += 1;
            row.generation = *next_gen;
        }
    }

    pub(super) fn reset_tabs(&mut self) {
        self.tab_stops.clear();
        self.tab_stops.resize(self.cols, false);
        for i in (8..self.cols).step_by(8) {
            self.tab_stops[i] = true;
        }
    }

    pub(super) fn clear_wide_conflict(&mut self, row: usize, col: usize, blank: Cell) {
        let cells = &mut self.grid[row].cells;
        if col >= cells.len() {
            return;
        }
        match cells[col].width {
            0 => {
                if col > 0 {
                    cells[col - 1] = blank;
                }
                cells[col] = blank;
            }
            2 => {
                cells[col] = blank;
                if col + 1 < cells.len() {
                    cells[col + 1] = blank;
                }
            }
            _ => {}
        }
    }

    pub(super) fn scroll_up(&mut self, n: usize, attrs: Attrs, save_scrollback: bool, next_gen: &mut u64) {
        if self.scroll_top > self.scroll_bottom || self.scroll_bottom >= self.rows {
            return;
        }
        let region_len = self.scroll_bottom - self.scroll_top + 1;
        let count = n.min(region_len);
        let full_top = save_scrollback && self.scroll_top == 0 && self.scroll_bottom + 1 == self.rows;
        for _ in 0..count {
            let removed = self.grid.remove(self.scroll_top);
            if full_top {
                if self.scrollback.len() >= MAX_SCROLLBACK {
                    self.scrollback.pop_front();
                }
                self.scrollback.push_back(removed);
            }
            *next_gen += 1;
            self.grid.insert(self.scroll_bottom, Row::blank(self.cols, attrs, *next_gen));
        }
    }

    pub(super) fn scroll_down(&mut self, n: usize, attrs: Attrs, next_gen: &mut u64) {
        if self.scroll_top > self.scroll_bottom || self.scroll_bottom >= self.rows {
            return;
        }
        let region_len = self.scroll_bottom - self.scroll_top + 1;
        let count = n.min(region_len);
        for _ in 0..count {
            self.grid.remove(self.scroll_bottom);
            *next_gen += 1;
            self.grid.insert(self.scroll_top, Row::blank(self.cols, attrs, *next_gen));
        }
    }

    pub(super) fn line_feed(&mut self, attrs: Attrs, save_scrollback: bool, next_gen: &mut u64) {
        self.pending_wrap = false;
        if self.cursor_row == self.scroll_bottom {
            self.scroll_up(1, attrs, save_scrollback, next_gen);
        } else if self.cursor_row + 1 < self.rows {
            self.cursor_row += 1;
        }
    }

    pub(super) fn reverse_index(&mut self, attrs: Attrs, next_gen: &mut u64) {
        self.pending_wrap = false;
        if self.cursor_row == self.scroll_top {
            self.scroll_down(1, attrs, next_gen);
        } else if self.cursor_row > 0 {
            self.cursor_row -= 1;
        }
    }

    pub(super) fn resize(&mut self, new_cols: usize, new_rows: usize, keep_scrollback: bool, next_gen: &mut u64) {
        let new_cols = new_cols.clamp(MIN_COLS, MAX_COLS);
        let new_rows = new_rows.clamp(MIN_ROWS, MAX_ROWS);
        if new_cols == self.cols && new_rows == self.rows {
            return;
        }
        for row in &mut self.grid {
            if new_cols < row.cells.len() {
                row.cells.truncate(new_cols);
                if let Some(last) = row.cells.last_mut()
                    && last.width == 2
                {
                    *last = Cell::default();
                }
            } else if new_cols > row.cells.len() {
                row.cells.resize(new_cols, Cell::default());
            }
            *next_gen += 1;
            row.generation = *next_gen;
        }
        if new_rows < self.rows {
            let excess = self.rows - new_rows;
            // Push top rows above cursor into scrollback so the prompt stays visible.
            let drop_top = excess.min(self.cursor_row);
            for _ in 0..drop_top {
                let r = self.grid.remove(0);
                if keep_scrollback {
                    if self.scrollback.len() >= MAX_SCROLLBACK {
                        self.scrollback.pop_front();
                    }
                    self.scrollback.push_back(r);
                }
            }
            self.cursor_row = self.cursor_row.saturating_sub(drop_top);
            self.grid.truncate(new_rows);
        } else if new_rows > self.rows {
            let add = new_rows - self.rows;
            // Pull back recent scrollback lines when expanding main screen.
            if keep_scrollback {
                let mut pulled = 0;
                while pulled < add {
                    let Some(mut r) = self.scrollback.pop_back() else {
                        break;
                    };
                    if r.cells.len() < new_cols {
                        r.cells.resize(new_cols, Cell::default());
                    } else if r.cells.len() > new_cols {
                        r.cells.truncate(new_cols);
                        if let Some(last) = r.cells.last_mut()
                            && last.width == 2
                        {
                            *last = Cell::default();
                        }
                    }
                    *next_gen += 1;
                    r.generation = *next_gen;
                    self.grid.insert(0, r);
                    self.cursor_row += 1;
                    pulled += 1;
                }
            }
            while self.grid.len() < new_rows {
                *next_gen += 1;
                self.grid.push(Row::blank(new_cols, Attrs::default(), *next_gen));
            }
        }
        self.cols = new_cols;
        self.rows = new_rows;
        self.cursor_col = self.cursor_col.min(new_cols.saturating_sub(1));
        self.cursor_row = self.cursor_row.min(new_rows.saturating_sub(1));
        self.pending_wrap = false;
        self.scroll_top = 0;
        self.scroll_bottom = new_rows.saturating_sub(1);
        self.reset_tabs();
    }
}

impl Terminal {
    /// Searches all scrollback + active screen rows for `needle` (ASCII case-insensitive
    /// with zero heap allocation, Unicode lowercase fallback for non-ASCII queries).
    /// Returns `(global_row, col_start, col_end_inclusive)` matches capped at `max_hits`.
    pub fn find_matches(&self, needle: &str, max_hits: usize) -> Vec<(usize, usize, usize)> {
        let needle = needle.trim();
        if needle.is_empty() || max_hits == 0 {
            return Vec::new();
        }
        let mut hits = Vec::new();
        let ascii_needle = needle.is_ascii().then_some(needle.as_bytes());
        let unicode_needle = (!needle.is_ascii()).then(|| needle.to_lowercase());
        let total = self.total_rows();
        let mut row_chars: Vec<(char, usize)> = Vec::new();
        let mut row_str = String::new();
        for global_row in 0..total {
            let Some(row) = self.row_at(global_row) else {
                continue;
            };
            if let Some(pat) = ascii_needle {
                let plen = pat.len();
                let cells = &row.cells;
                if cells.len() >= plen {
                    let mut c = 0;
                    while c + plen <= cells.len() {
                        let mut ok = true;
                        for (k, &pb) in pat.iter().enumerate() {
                            let cell = cells[c + k];
                            if cell.width != 1 || !cell.ch.is_ascii()
                                || !(cell.ch as u8).eq_ignore_ascii_case(&pb)
                            {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            hits.push((global_row, c, c + plen - 1));
                            if hits.len() >= max_hits {
                                return hits;
                            }
                            c += plen;
                        } else {
                            c += 1;
                        }
                    }
                }
            } else if let Some(pat) = &unicode_needle {
                row_chars.clear();
                row_str.clear();
                for (col, cell) in row.cells.iter().enumerate() {
                    if cell.width != 0 {
                        let lc = cell.ch.to_lowercase();
                        for ch in lc {
                            row_chars.push((ch, col));
                            row_str.push(ch);
                        }
                    }
                }
                let mut offset = 0;
                while let Some(pos) = row_str[offset..].find(pat.as_str()) {
                    let byte_start = offset + pos;
                    let byte_end = byte_start + pat.len();
                    let ci_start = row_str[..byte_start].chars().count();
                    let ci_end = row_str[..byte_end].chars().count().saturating_sub(1);
                    if let (Some(&(_, c0)), Some(&(_, c1))) =
                        (row_chars.get(ci_start), row_chars.get(ci_end))
                    {
                        hits.push((global_row, c0, c1));
                        if hits.len() >= max_hits {
                            return hits;
                        }
                    }
                    offset = byte_end;
                }
            }
        }
        hits
    }

    /// Extracts plain UTF-8 text from an inclusive `(row, col)` selection in global coordinates.
    pub fn extract_text(&self, a: (usize, usize), b: (usize, usize)) -> String {
        let total = self.total_rows();
        if total == 0 {
            return String::new();
        }
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let r0 = start.0.min(total - 1);
        let r1 = end.0.min(total - 1);
        let mut out = String::new();
        for r in r0..=r1 {
            let Some(row) = self.row_at(r) else {
                continue;
            };
            let cols = row.cells.len();
            let c0 = if r == r0 { start.1.min(cols) } else { 0 };
            let c1 = if r == r1 {
                (end.1 + 1).min(cols)
            } else {
                cols
            };
            if c0 < c1 {
                let mut slice_end = c1;
                if r < r1 || end.1 + 1 >= cols {
                    while slice_end > c0
                        && row.cells[slice_end - 1].width == 1
                        && row.cells[slice_end - 1].ch == ' '
                    {
                        slice_end -= 1;
                    }
                }
                for cell in &row.cells[c0..slice_end] {
                    if cell.width != 0 {
                        out.push(cell.ch);
                    }
                }
            }
            if r < r1 && !row.wrapped {
                out.push_str("\r\n");
            }
        }
        out
    }

    /// Exports the full scrollback history plus active screen as plain UTF-8 text,
    /// skipping wide-char continuation cells, trimming trailing spaces on each line,
    /// preserving soft-wrapped lines, and omitting trailing empty screen rows.
    pub fn dump_text(&self) -> String {
        let total = self.total_rows();
        if total == 0 {
            return String::new();
        }
        let mut last_non_empty = None;
        for r in (0..total).rev() {
            if let Some(row) = self.row_at(r)
                && row.cells.iter().any(|c| c.width != 0 && c.ch != ' ')
            {
                last_non_empty = Some(r);
                break;
            }
        }
        let Some(end_row) = last_non_empty else {
            return String::new();
        };
        let mut out = String::with_capacity((end_row + 1) * 48);
        for r in 0..=end_row {
            let Some(row) = self.row_at(r) else {
                continue;
            };
            let mut slice_end = row.cells.len();
            while slice_end > 0
                && row.cells[slice_end - 1].width == 1
                && row.cells[slice_end - 1].ch == ' '
            {
                slice_end -= 1;
            }
            for cell in &row.cells[..slice_end] {
                if cell.width != 0 {
                    out.push(cell.ch);
                }
            }
            if r < end_row && !row.wrapped {
                out.push_str("\r\n");
            }
        }
        out
    }
}

use super::screen::SavedCursor;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ParseState {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParam,
    CsiIgnore,
    OscString,
    OscEscape,
    DcsPassthrough,
    DcsEscape,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Charset {
    #[default]
    Ascii,
    DecLineDrawing,
}

#[derive(Clone, Debug)]
pub(super) struct Parser {
    pub(super) state: ParseState,
    pub(super) params: [u16; MAX_CSI_PARAMS],
    pub(super) param_seps: [u8; MAX_CSI_PARAMS],
    next_sep: u8,
    pub(super) param_count: usize,
    pub(super) current_param: u16,
    pub(super) has_param: bool,
    pub(super) private_prefix: Option<u8>,
    pub(super) intermediate: Option<u8>,
    pub(super) osc_buf: Vec<u8>,
}

impl Default for Parser {
    fn default() -> Self {
        Self {
            state: ParseState::Ground,
            params: [0; MAX_CSI_PARAMS],
            param_seps: [b';'; MAX_CSI_PARAMS],
            next_sep: b';',
            param_count: 0,
            current_param: 0,
            has_param: false,
            private_prefix: None,
            intermediate: None,
            osc_buf: Vec::new(),
        }
    }
}

impl Parser {
    pub(super) fn clear_csi(&mut self) {
        self.param_count = 0;
        self.current_param = 0;
        self.has_param = false;
        self.next_sep = b';';
        self.private_prefix = None;
        self.intermediate = None;
    }

    fn finish_param(&mut self, trailing_sep: u8) {
        if self.param_count < MAX_CSI_PARAMS {
            self.params[self.param_count] = self.current_param;
            self.param_seps[self.param_count] = self.next_sep;
            self.param_count += 1;
        }
        self.current_param = 0;
        self.has_param = false;
        self.next_sep = trailing_sep;
    }

    pub(super) fn param(&self, idx: usize, default: u16) -> u16 {
        let v = if idx < self.param_count {
            self.params[idx]
        } else {
            0
        };
        if v == 0 { default } else { v }
    }
}

impl Terminal {
    fn active_charset(&self) -> Charset {
        if self.use_g1 {
            self.charset_g1
        } else {
            self.charset_g0
        }
    }

    pub(super) fn feed_bytes(&mut self, data: &[u8], codec: u8, cfg: Config) {
        let mut i = 0;
        while i < data.len() {
            let b = data[i];
            if self.parser.state != ParseState::Ground {
                self.advance_byte(b, cfg);
                i += 1;
                continue;
            }
            // Fast path: contiguous printable ASCII run in standard ASCII charset.
            if (0x20..=0x7E).contains(&b) && self.active_charset() == Charset::Ascii {
                let start = i;
                while i < data.len() && (0x20..=0x7E).contains(&data[i]) {
                    i += 1;
                }
                self.put_ascii_run(&data[start..i]);
                continue;
            }
            if b < 0x80 {
                self.advance_byte(b, cfg);
                i += 1;
                continue;
            }
            // Non-ASCII lead byte in Ground state: decode multibyte UTF-8 or GBK safely.
            match codec {
                1 => {
                    self.put_char('.', cfg);
                    i += 1;
                }
                2 => {
                    let rem = &data[i..];
                    if let Some((ch, consumed)) = decode_gbk_one(rem) {
                        self.put_char(ch, cfg);
                        i += consumed;
                    } else {
                        // Incomplete trailing GBK/GB18030 sequence: keep up to 3 bytes for next chunk.
                        self.pending_bytes.extend_from_slice(rem);
                        break;
                    }
                }
                _ => {
                    let rem = &data[i..];
                    let expected = utf8_seq_len(b);
                    if expected == 0 {
                        self.put_char('\u{FFFD}', cfg);
                        i += 1;
                    } else if rem.len() < expected {
                        if rem[1..].iter().all(|&x| (x & 0xC0) == 0x80) {
                            self.pending_bytes.extend_from_slice(rem);
                            break;
                        } else {
                            self.put_char('\u{FFFD}', cfg);
                            i += 1;
                        }
                    } else if let Ok(s) = std::str::from_utf8(&rem[..expected])
                        && let Some(ch) = s.chars().next()
                    {
                        self.put_char(ch, cfg);
                        i += expected;
                    } else {
                        self.put_char('\u{FFFD}', cfg);
                        i += 1;
                    }
                }
            }
        }
    }

    fn advance_byte(&mut self, b: u8, cfg: Config) {
        // C0 controls executed immediately in most states (except inside OSC/DCS strings).
        if matches!(b, 0x18 | 0x1A) {
            self.parser.state = ParseState::Ground;
            return;
        }
        if b == 0x1B && !matches!(self.parser.state, ParseState::OscString | ParseState::DcsPassthrough) {
            self.parser.clear_csi();
            self.parser.state = ParseState::Escape;
            return;
        }

        match self.parser.state {
            ParseState::Ground => match b {
                0x00..=0x1F | 0x7F => self.execute_c0(b, cfg),
                0x20..=0x7E => {
                    let ch = if self.active_charset() == Charset::DecLineDrawing {
                        map_dec_graphics(b)
                    } else {
                        b as char
                    };
                    self.put_char(ch, cfg);
                }
                _ => self.put_char('\u{FFFD}', cfg),
            },
            ParseState::Escape => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => self.execute_c0(b, cfg),
                b'[' => {
                    self.parser.clear_csi();
                    self.parser.state = ParseState::CsiEntry;
                }
                b']' => {
                    self.parser.osc_buf.clear();
                    self.parser.state = ParseState::OscString;
                }
                b'P' | b'X' | b'^' | b'_' => {
                    self.parser.state = ParseState::DcsPassthrough;
                }
                0x20..=0x2F => {
                    self.parser.intermediate = Some(b);
                    self.parser.state = ParseState::EscapeIntermediate;
                }
                b'7' => {
                    self.save_cursor();
                    self.parser.state = ParseState::Ground;
                }
                b'8' => {
                    self.restore_cursor();
                    self.parser.state = ParseState::Ground;
                }
                b'D' => {
                    let attrs = self.attrs;
                    let save_sb = !self.alt_active;
                    let next_gen = &mut self.next_gen;
                    let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                    s.line_feed(attrs, save_sb, next_gen);
                    self.parser.state = ParseState::Ground;
                }
                b'E' => {
                    let attrs = self.attrs;
                    let save_sb = !self.alt_active;
                    let next_gen = &mut self.next_gen;
                    let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                    s.cursor_col = 0;
                    s.line_feed(attrs, save_sb, next_gen);
                    self.parser.state = ParseState::Ground;
                }
                b'M' => {
                    let attrs = self.attrs;
                    let next_gen = &mut self.next_gen;
                    let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                    s.reverse_index(attrs, next_gen);
                    self.parser.state = ParseState::Ground;
                }
                b'H' => {
                    let s = self.active_mut();
                    let col = s.cursor_col;
                    if col < s.tab_stops.len() {
                        s.tab_stops[col] = true;
                    }
                    self.parser.state = ParseState::Ground;
                }
                b'c' => {
                    self.reset();
                }
                _ => {
                    self.parser.state = ParseState::Ground;
                }
            },
            ParseState::EscapeIntermediate => match b {
                0x20..=0x2F => {}
                0x30..=0x7E => {
                    // VT100 G0/G1 charset designators: ESC ( 0 / ESC ( B / ESC ) 0 / ESC ) B
                    match self.parser.intermediate {
                        Some(b'(') => {
                            self.charset_g0 = if b == b'0' {
                                Charset::DecLineDrawing
                            } else {
                                Charset::Ascii
                            };
                        }
                        Some(b')') => {
                            self.charset_g1 = if b == b'0' {
                                Charset::DecLineDrawing
                            } else {
                                Charset::Ascii
                            };
                        }
                        _ => {}
                    }
                    self.parser.state = ParseState::Ground;
                }
                _ => self.parser.state = ParseState::Ground,
            },
            ParseState::CsiEntry => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => self.execute_c0(b, cfg),
                b'?' | b'>' | b'<' | b'=' => {
                    self.parser.private_prefix = Some(b);
                    self.parser.state = ParseState::CsiParam;
                }
                b'0'..=b'9' => {
                    self.parser.current_param = u16::from(b - b'0');
                    self.parser.has_param = true;
                    self.parser.state = ParseState::CsiParam;
                }
                b';' | b':' => {
                    self.parser.finish_param(b);
                    self.parser.state = ParseState::CsiParam;
                }
                0x20..=0x2F => {
                    self.parser.intermediate = Some(b);
                    self.parser.state = ParseState::CsiParam;
                }
                0x40..=0x7E => {
                    self.dispatch_csi(b);
                    self.parser.state = ParseState::Ground;
                }
                _ => self.parser.state = ParseState::CsiIgnore,
            },
            ParseState::CsiParam => match b {
                0x00..=0x17 | 0x19 | 0x1C..=0x1F => self.execute_c0(b, cfg),
                b'0'..=b'9' => {
                    self.parser.current_param = self
                        .parser
                        .current_param
                        .saturating_mul(10)
                        .saturating_add(u16::from(b - b'0'));
                    self.parser.has_param = true;
                }
                b';' | b':' => {
                    self.parser.finish_param(b);
                }
                0x20..=0x2F => {
                    self.parser.intermediate = Some(b);
                }
                0x40..=0x7E => {
                    if self.parser.has_param || self.parser.param_count > 0 {
                        self.parser.finish_param(b';');
                    }
                    self.dispatch_csi(b);
                    self.parser.state = ParseState::Ground;
                }
                _ => self.parser.state = ParseState::CsiIgnore,
            },
            ParseState::CsiIgnore => {
                if (0x40..=0x7E).contains(&b) {
                    self.parser.state = ParseState::Ground;
                }
            }
            ParseState::OscString => match b {
                0x07 => {
                    self.dispatch_osc();
                    self.parser.state = ParseState::Ground;
                }
                0x1B => {
                    self.parser.state = ParseState::OscEscape;
                }
                _ => {
                    if self.parser.osc_buf.len() < MAX_OSC_BYTES {
                        self.parser.osc_buf.push(b);
                    }
                }
            },
            ParseState::OscEscape => {
                if b == b'\\' {
                    self.dispatch_osc();
                    self.parser.state = ParseState::Ground;
                } else {
                    self.parser.state = ParseState::Ground;
                    self.advance_byte(b, cfg);
                }
            }
            ParseState::DcsPassthrough => {
                if b == 0x1B {
                    self.parser.state = ParseState::DcsEscape;
                }
            }
            ParseState::DcsEscape => {
                if b == b'\\' {
                    self.parser.state = ParseState::Ground;
                } else {
                    self.parser.state = ParseState::DcsPassthrough;
                }
            }
        }
    }

    fn execute_c0(&mut self, b: u8, cfg: Config) {
        match b {
            0x07 => {
                self.bell_count = self.bell_count.saturating_add(1);
            }
            0x08 => {
                let s = self.active_mut();
                if s.pending_wrap {
                    s.pending_wrap = false;
                } else if s.cursor_col > 0 {
                    s.cursor_col -= 1;
                }
            }
            0x09 => {
                let s = self.active_mut();
                s.pending_wrap = false;
                let mut next = s.cursor_col + 1;
                while next < s.cols && !s.tab_stops.get(next).copied().unwrap_or(false) {
                    next += 1;
                }
                s.cursor_col = next.min(s.cols.saturating_sub(1));
            }
            0x0A..=0x0C => {
                let attrs = self.attrs;
                let save_sb = !self.alt_active;
                let implicit_cr = self.lnm || cfg.implicit_cr_on_lf;
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                if implicit_cr {
                    s.cursor_col = 0;
                }
                s.line_feed(attrs, save_sb, next_gen);
            }
            0x0D => {
                let s = self.active_mut();
                s.cursor_col = 0;
                s.pending_wrap = false;
            }
            0x0E => self.use_g1 = true,
            0x0F => self.use_g1 = false,
            _ => {}
        }
    }

    fn put_ascii_run(&mut self, run: &[u8]) {
        if run.is_empty() {
            return;
        }
        let attrs = self.attrs;
        let decawm = self.decawm;
        let save_sb = !self.alt_active;
        let next_gen = &mut self.next_gen;
        let s = if self.alt_active { &mut self.alt } else { &mut self.main };
        let blank = Cell::blank(attrs);
        for &b in run {
            if s.pending_wrap {
                if decawm {
                    s.grid[s.cursor_row].wrapped = true;
                    s.cursor_col = 0;
                    s.line_feed(attrs, save_sb, next_gen);
                } else {
                    s.pending_wrap = false;
                }
            }
            let row = s.cursor_row;
            let col = s.cursor_col;
            if s.grid[row].cells[col].width != 1 {
                s.clear_wide_conflict(row, col, blank);
            }
            s.grid[row].cells[col] = Cell {
                ch: b as char,
                attrs,
                width: 1,
            };
            s.touch_row(row, next_gen);
            if col + 1 >= s.cols {
                s.cursor_col = s.cols - 1;
                s.pending_wrap = true;
            } else {
                s.cursor_col = col + 1;
            }
        }
        self.last_graphic = Some(*run.last().unwrap() as char);
    }

    fn put_char(&mut self, ch: char, _cfg: Config) {
        let w = char_display_width(ch);
        if w == 0 {
            return;
        }
        self.last_graphic = Some(ch);
        let attrs = self.attrs;
        let decawm = self.decawm;
        let save_sb = !self.alt_active;
        let next_gen = &mut self.next_gen;
        let s = if self.alt_active { &mut self.alt } else { &mut self.main };

        if s.pending_wrap {
            if decawm {
                s.grid[s.cursor_row].wrapped = true;
                s.cursor_col = 0;
                s.line_feed(attrs, save_sb, next_gen);
            } else {
                s.pending_wrap = false;
            }
        }
        if w == 2 && s.cursor_col + 1 >= s.cols {
            if decawm && s.cols >= 2 {
                // Leave a blank pad cell at line end and wrap wide char to next line.
                let row = s.cursor_row;
                let col = s.cursor_col;
                s.clear_wide_conflict(row, col, Cell::blank(attrs));
                s.grid[row].cells[col] = Cell::blank(attrs);
                s.grid[row].wrapped = true;
                s.touch_row(row, next_gen);
                s.cursor_col = 0;
                s.line_feed(attrs, save_sb, next_gen);
            } else {
                return;
            }
        }

        let row = s.cursor_row;
        let col = s.cursor_col;
        let blank = Cell::blank(attrs);
        s.clear_wide_conflict(row, col, blank);
        if w == 2 {
            s.clear_wide_conflict(row, col + 1, blank);
            s.grid[row].cells[col] = Cell { ch, attrs, width: 2 };
            s.grid[row].cells[col + 1] = Cell { ch: ' ', attrs, width: 0 };
        } else {
            s.grid[row].cells[col] = Cell { ch, attrs, width: 1 };
        }
        s.touch_row(row, next_gen);

        let advance = usize::from(w);
        if col + advance >= s.cols {
            s.cursor_col = s.cols - 1;
            s.pending_wrap = true;
        } else {
            s.cursor_col = col + advance;
        }
    }

    fn save_cursor(&mut self) {
        let attrs = self.attrs;
        let s = self.active_mut();
        s.saved = Some(SavedCursor {
            col: s.cursor_col,
            row: s.cursor_row,
            attrs,
            pending_wrap: s.pending_wrap,
            origin_mode: s.origin_mode,
        });
    }

    fn restore_cursor(&mut self) {
        let saved = self.active_mut().saved.clone();
        if let Some(sc) = saved {
            self.attrs = sc.attrs;
            let s = self.active_mut();
            s.cursor_col = sc.col.min(s.cols.saturating_sub(1));
            s.cursor_row = sc.row.min(s.rows.saturating_sub(1));
            s.pending_wrap = sc.pending_wrap;
            s.origin_mode = sc.origin_mode;
        }
    }

    fn dispatch_osc(&mut self) {
        let Ok(text) = std::str::from_utf8(&self.parser.osc_buf) else {
            return;
        };
        if let Some((code, val)) = text.split_once(';')
            && matches!(code, "0" | "2")
        {
            self.title = val.chars().take(128).collect();
        }
    }

    fn dispatch_csi(&mut self, final_byte: u8) {
        let private = self.parser.private_prefix;
        if private == Some(b'?') {
            match final_byte {
                b'h' => self.set_private_modes(true),
                b'l' => self.set_private_modes(false),
                _ => {}
            }
            return;
        }
        if private == Some(b'>') {
            // DA2 queries omit the parameter or use zero. A three-parameter
            // report echoed by the peer must not trigger another report.
            if final_byte == b'c'
                && self.parser.intermediate.is_none()
                && matches!(&self.parser.params[..self.parser.param_count], [] | [0])
            {
                self.push_response(b"\x1b[>0;10;1c".to_vec());
            }
            return;
        }
        if private.is_some() {
            return;
        }

        let p1 = self.parser.param(0, 1) as usize;
        let p2 = self.parser.param(1, 1) as usize;
        let p0_raw = if self.parser.param_count > 0 {
            self.parser.params[0]
        } else {
            0
        };

        match final_byte {
            b'A' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                let top = if s.cursor_row >= s.scroll_top { s.scroll_top } else { 0 };
                s.cursor_row = s.cursor_row.saturating_sub(p1).max(top);
            }
            b'B' | b'e' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                let bot = if s.cursor_row <= s.scroll_bottom {
                    s.scroll_bottom
                } else {
                    s.rows.saturating_sub(1)
                };
                s.cursor_row = (s.cursor_row + p1).min(bot);
            }
            b'C' | b'a' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                s.cursor_col = (s.cursor_col + p1).min(s.cols.saturating_sub(1));
            }
            b'D' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                s.cursor_col = s.cursor_col.saturating_sub(p1);
            }
            b'E' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                s.cursor_col = 0;
                s.cursor_row = (s.cursor_row + p1).min(s.rows.saturating_sub(1));
            }
            b'F' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                s.cursor_col = 0;
                s.cursor_row = s.cursor_row.saturating_sub(p1);
            }
            b'G' | b'`' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                s.cursor_col = p1.saturating_sub(1).min(s.cols.saturating_sub(1));
            }
            b'd' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                s.cursor_row = p1.saturating_sub(1).min(s.rows.saturating_sub(1));
            }
            b'H' | b'f' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                let base_row = if s.origin_mode { s.scroll_top } else { 0 };
                let max_row = if s.origin_mode {
                    s.scroll_bottom
                } else {
                    s.rows.saturating_sub(1)
                };
                s.cursor_row = (base_row + p1.saturating_sub(1)).min(max_row);
                s.cursor_col = p2.saturating_sub(1).min(s.cols.saturating_sub(1));
            }
            b'J' => {
                let blank = Cell::blank(self.attrs);
                let next_gen = &mut self.next_gen;
                let alt_active = self.alt_active;
                let s = if alt_active { &mut self.alt } else { &mut self.main };
                let cr = s.cursor_row;
                let cc = s.cursor_col;
                match p0_raw {
                    0 => {
                        s.clear_wide_conflict(cr, cc, blank);
                        for cell in &mut s.grid[cr].cells[cc..] {
                            *cell = blank;
                        }
                        s.grid[cr].wrapped = false;
                        s.touch_row(cr, next_gen);
                        for r in (cr + 1)..s.rows {
                            *next_gen += 1;
                            s.grid[r] = Row::blank(s.cols, self.attrs, *next_gen);
                        }
                    }
                    1 => {
                        for r in 0..cr {
                            *next_gen += 1;
                            s.grid[r] = Row::blank(s.cols, self.attrs, *next_gen);
                        }
                        let end = (cc + 1).min(s.cols);
                        s.clear_wide_conflict(cr, cc, blank);
                        for cell in &mut s.grid[cr].cells[..end] {
                            *cell = blank;
                        }
                        s.touch_row(cr, next_gen);
                    }
                    2 => {
                        for r in 0..s.rows {
                            *next_gen += 1;
                            s.grid[r] = Row::blank(s.cols, self.attrs, *next_gen);
                        }
                    }
                    3 if !alt_active => {
                        s.scrollback.clear();
                    }
                    _ => {}
                }
            }
            b'K' => {
                let blank = Cell::blank(self.attrs);
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                let cr = s.cursor_row;
                let cc = s.cursor_col;
                match p0_raw {
                    0 => {
                        s.clear_wide_conflict(cr, cc, blank);
                        for cell in &mut s.grid[cr].cells[cc..] {
                            *cell = blank;
                        }
                        s.grid[cr].wrapped = false;
                    }
                    1 => {
                        let end = (cc + 1).min(s.cols);
                        s.clear_wide_conflict(cr, cc, blank);
                        for cell in &mut s.grid[cr].cells[..end] {
                            *cell = blank;
                        }
                    }
                    2 => {
                        s.grid[cr].cells.fill(blank);
                        s.grid[cr].wrapped = false;
                    }
                    _ => {}
                }
                s.touch_row(cr, next_gen);
            }
            b'X' => {
                let blank = Cell::blank(self.attrs);
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                let cr = s.cursor_row;
                let cc = s.cursor_col;
                let end = (cc + p1).min(s.cols);
                s.clear_wide_conflict(cr, cc, blank);
                if end > 0 {
                    s.clear_wide_conflict(cr, end - 1, blank);
                }
                for cell in &mut s.grid[cr].cells[cc..end] {
                    *cell = blank;
                }
                s.touch_row(cr, next_gen);
            }
            b'@' => {
                // ICH: Insert blank characters at cursor.
                let blank = Cell::blank(self.attrs);
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                let cr = s.cursor_row;
                let cc = s.cursor_col;
                let count = p1.min(s.cols - cc);
                // Only split an existing wide character if the cursor sits on its trailing cell.
                if s.grid[cr].cells[cc].width == 0 {
                    s.clear_wide_conflict(cr, cc, blank);
                }
                let cells = &mut s.grid[cr].cells;
                cells.splice(cc..cc, std::iter::repeat_n(blank, count));
                cells.truncate(s.cols);
                if let Some(last) = cells.last_mut()
                    && last.width == 2
                {
                    *last = blank;
                }
                s.touch_row(cr, next_gen);
            }
            b'P' => {
                // DCH: Delete characters at cursor.
                let blank = Cell::blank(self.attrs);
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                let cr = s.cursor_row;
                let cc = s.cursor_col;
                let count = p1.min(s.cols - cc);
                s.clear_wide_conflict(cr, cc, blank);
                // Only clear at the right boundary when a wide char straddles the cut.
                if cc + count < s.cols && s.grid[cr].cells[cc + count].width == 0 {
                    s.clear_wide_conflict(cr, cc + count, blank);
                }
                let cells = &mut s.grid[cr].cells;
                cells.drain(cc..cc + count);
                cells.resize(s.cols, blank);
                s.touch_row(cr, next_gen);
            }
            b'L' => {
                // IL: Insert blank lines within scroll region.
                let attrs = self.attrs;
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                if s.cursor_row >= s.scroll_top && s.cursor_row <= s.scroll_bottom {
                    let count = p1.min(s.scroll_bottom - s.cursor_row + 1);
                    for _ in 0..count {
                        s.grid.remove(s.scroll_bottom);
                        *next_gen += 1;
                        s.grid.insert(s.cursor_row, Row::blank(s.cols, attrs, *next_gen));
                    }
                    s.cursor_col = 0;
                    s.pending_wrap = false;
                }
            }
            b'M' => {
                // DL: Delete lines within scroll region.
                let attrs = self.attrs;
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                if s.cursor_row >= s.scroll_top && s.cursor_row <= s.scroll_bottom {
                    let count = p1.min(s.scroll_bottom - s.cursor_row + 1);
                    for _ in 0..count {
                        s.grid.remove(s.cursor_row);
                        *next_gen += 1;
                        s.grid.insert(s.scroll_bottom, Row::blank(s.cols, attrs, *next_gen));
                    }
                    s.cursor_col = 0;
                    s.pending_wrap = false;
                }
            }
            b'S' => {
                let attrs = self.attrs;
                let save_sb = !self.alt_active;
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                s.scroll_up(p1, attrs, save_sb, next_gen);
            }
            b'T' => {
                let attrs = self.attrs;
                let next_gen = &mut self.next_gen;
                let s = if self.alt_active { &mut self.alt } else { &mut self.main };
                s.scroll_down(p1, attrs, next_gen);
            }
            b'r' => {
                // DECSTBM: Set Top and Bottom Margins.
                let bot_param = if self.parser.param_count >= 2 && self.parser.params[1] > 0 {
                    Some(self.parser.params[1] as usize)
                } else {
                    None
                };
                let s = self.active_mut();
                let top = p1.saturating_sub(1);
                let bot_raw = bot_param.unwrap_or(s.rows);
                let bot = bot_raw.saturating_sub(1).min(s.rows.saturating_sub(1));
                if top < bot {
                    s.scroll_top = top;
                    s.scroll_bottom = bot;
                } else {
                    s.scroll_top = 0;
                    s.scroll_bottom = s.rows.saturating_sub(1);
                }
                s.cursor_col = 0;
                s.cursor_row = if s.origin_mode { s.scroll_top } else { 0 };
                s.pending_wrap = false;
            }
            b's' => self.save_cursor(),
            b'u' => self.restore_cursor(),
            b'm' => self.apply_sgr(),
            b'h' => {
                for i in 0..self.parser.param_count {
                    if self.parser.params[i] == 20 {
                        self.lnm = true;
                    }
                }
            }
            b'l' => {
                for i in 0..self.parser.param_count {
                    if self.parser.params[i] == 20 {
                        self.lnm = false;
                    }
                }
            }
            b'n' => {
                // DSR: Device Status Report (used by Linux `resize` to auto-detect serial window size).
                match p0_raw {
                    5 => self.push_response(b"\x1b[0n".to_vec()),
                    6 => {
                        let s = self.active();
                        let reply = format!("\x1b[{};{}R", s.cursor_row + 1, s.cursor_col + 1);
                        self.push_response(reply.into_bytes());
                    }
                    _ => {}
                }
            }
            b'c' => {
                if p0_raw == 0 {
                    self.push_response(b"\x1b[?62;c".to_vec());
                }
            }
            b'g' => {
                let s = self.active_mut();
                match p0_raw {
                    0 => {
                        let col = s.cursor_col;
                        if col < s.tab_stops.len() {
                            s.tab_stops[col] = false;
                        }
                    }
                    3 => s.tab_stops.fill(false),
                    _ => {}
                }
            }
            b'b' => {
                // REP: Repeat the preceding graphic character Ps times.
                if let Some(ch) = self.last_graphic {
                    for _ in 0..p1.min(1024) {
                        self.put_char(ch, Config::default());
                    }
                }
            }
            b'I' => {
                let limit = p1.min(self.active().cols);
                for _ in 0..limit {
                    let prev_col = self.active().cursor_col;
                    self.execute_c0(0x09, Config::default());
                    if self.active().cursor_col == prev_col {
                        break;
                    }
                }
            }
            b'Z' => {
                let s = self.active_mut();
                s.pending_wrap = false;
                let limit = p1.min(s.cols);
                for _ in 0..limit {
                    if s.cursor_col == 0 {
                        break;
                    }
                    let mut prev = s.cursor_col;
                    while prev > 0 {
                        prev -= 1;
                        if s.tab_stops.get(prev).copied().unwrap_or(false) {
                            break;
                        }
                    }
                    s.cursor_col = prev;
                }
            }
            _ => {}
        }
    }

    fn set_private_modes(&mut self, enable: bool) {
        for i in 0..self.parser.param_count {
            match self.parser.params[i] {
                1 => self.decckm = enable,
                6 => {
                    let s = self.active_mut();
                    s.origin_mode = enable;
                    s.cursor_col = 0;
                    s.cursor_row = if enable { s.scroll_top } else { 0 };
                    s.pending_wrap = false;
                }
                7 => self.decawm = enable,
                25 => self.dectcem = enable,
                47 | 1047 => {
                    if enable && !self.alt_active {
                        self.enter_alt_screen(false);
                    } else if !enable && self.alt_active {
                        self.leave_alt_screen(false);
                    }
                }
                1049 => {
                    if enable && !self.alt_active {
                        self.enter_alt_screen(true);
                    } else if !enable && self.alt_active {
                        self.leave_alt_screen(true);
                    }
                }
                2004 => self.bracketed_paste = enable,
                m @ (1000 | 1002 | 1003) => {
                    if enable {
                        self.mouse_mode = m;
                    } else if self.mouse_mode == m {
                        self.mouse_mode = 0;
                    }
                }
                1006 => self.sgr_mouse = enable,
                _ => {}
            }
        }
    }

    fn enter_alt_screen(&mut self, save_cursor: bool) {
        if save_cursor {
            self.save_cursor();
        }
        let cols = self.main.cols;
        let rows = self.main.rows;
        self.alt = Screen::new(cols, rows, &mut self.next_gen);
        self.alt_active = true;
    }

    fn leave_alt_screen(&mut self, restore_cursor: bool) {
        self.alt_active = false;
        if restore_cursor {
            self.restore_cursor();
        }
    }

    fn apply_sgr(&mut self) {
        if self.parser.param_count == 0 {
            self.attrs = Attrs::default();
            return;
        }
        let mut i = 0;
        let n = self.parser.param_count;
        while i < n {
            match self.parser.params[i] {
                0 => self.attrs = Attrs::default(),
                1 => self.attrs.flags |= ATTR_BOLD,
                2 => self.attrs.flags |= ATTR_DIM,
                3 => self.attrs.flags |= ATTR_ITALIC,
                4 => self.attrs.flags |= ATTR_UNDERLINE,
                7 => self.attrs.flags |= ATTR_INVERSE,
                8 => self.attrs.flags |= ATTR_HIDDEN,
                9 => self.attrs.flags |= ATTR_STRIKE,
                22 => self.attrs.flags &= !(ATTR_BOLD | ATTR_DIM),
                23 => self.attrs.flags &= !ATTR_ITALIC,
                24 => self.attrs.flags &= !ATTR_UNDERLINE,
                27 => self.attrs.flags &= !ATTR_INVERSE,
                28 => self.attrs.flags &= !ATTR_HIDDEN,
                29 => self.attrs.flags &= !ATTR_STRIKE,
                c @ 30..=37 => self.attrs.fg = Color::Indexed((c - 30) as u8),
                39 => self.attrs.fg = Color::Default,
                c @ 40..=47 => self.attrs.bg = Color::Indexed((c - 40) as u8),
                49 => self.attrs.bg = Color::Default,
                c @ 90..=97 => self.attrs.fg = Color::Indexed((c - 90 + 8) as u8),
                c @ 100..=107 => self.attrs.bg = Color::Indexed((c - 100 + 8) as u8),
                mode @ (38 | 48) if i + 1 < n => match self.parser.params[i + 1] {
                    5 if i + 2 < n => {
                        let col = Color::Indexed(self.parser.params[i + 2].min(255) as u8);
                        if mode == 38 {
                            self.attrs.fg = col;
                        } else {
                            self.attrs.bg = col;
                        }
                        i += 2;
                    }
                    2 => {
                        // Support both `38;2;R;G;B` and ITU T.416 `38:2::R:G:B` (with colorspace slot).
                        let colon_sub = i + 2 < n && self.parser.param_seps[i + 2] == b':';
                        let has_cs_slot = colon_sub
                            && i + 5 < n
                            && self.parser.param_seps[i + 3] == b':'
                            && self.parser.param_seps[i + 4] == b':'
                            && self.parser.param_seps[i + 5] == b':';
                        if has_cs_slot {
                            let col = Color::Rgb(
                                self.parser.params[i + 3].min(255) as u8,
                                self.parser.params[i + 4].min(255) as u8,
                                self.parser.params[i + 5].min(255) as u8,
                            );
                            if mode == 38 {
                                self.attrs.fg = col;
                            } else {
                                self.attrs.bg = col;
                            }
                            i += 5;
                        } else if i + 4 < n {
                            let col = Color::Rgb(
                                self.parser.params[i + 2].min(255) as u8,
                                self.parser.params[i + 3].min(255) as u8,
                                self.parser.params[i + 4].min(255) as u8,
                            );
                            if mode == 38 {
                                self.attrs.fg = col;
                            } else {
                                self.attrs.bg = col;
                            }
                            i += 4;
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
            i += 1;
        }
    }
}

fn utf8_seq_len(lead: u8) -> usize {
    match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    }
}

fn decode_gbk_one(rem: &[u8]) -> Option<(char, usize)> {
    let b0 = rem[0];
    if !(0x81..=0xFE).contains(&b0) {
        return Some(('\u{FFFD}', 1));
    }
    if rem.len() < 2 {
        return None;
    }
    let b1 = rem[1];
    if b1.is_ascii_digit() {
        // Preserve the ASCII digit and following bytes on an invalid GB18030 prefix.
        if !(0x81..=0xFE).contains(rem.get(2)?) || !rem.get(3)?.is_ascii_digit() {
            return Some(('\u{FFFD}', 1));
        }
        let (decoded, _, _) = encoding_rs::GB18030.decode(&rem[..4]);
        return Some((decoded.chars().next().unwrap_or('\u{FFFD}'), 4));
    }
    if !matches!(b1, 0x40..=0x7E | 0x80..=0xFE) {
        return Some(('\u{FFFD}', 1));
    }
    let (decoded, _, _) = encoding_rs::GBK.decode(&rem[..2]);
    Some((decoded.chars().next().unwrap_or('\u{FFFD}'), 2))
}

fn map_dec_graphics(b: u8) -> char {
    match b {
        0x5F => ' ',
        0x60 => '◆',
        0x61 => '▒',
        0x62 => '␉',
        0x63 => '␌',
        0x64 => '␍',
        0x65 => '␊',
        0x66 => '°',
        0x67 => '±',
        0x68 => '␤',
        0x69 => '␋',
        0x6A => '┘',
        0x6B => '┐',
        0x6C => '┌',
        0x6D => '└',
        0x6E => '┼',
        0x6F => '⎺',
        0x70 => '⎻',
        0x71 => '─',
        0x72 => '⎼',
        0x73 => '⎽',
        0x74 => '├',
        0x75 => '┤',
        0x76 => '┴',
        0x77 => '┬',
        0x78 => '│',
        0x79 => '≤',
        0x7A => '≥',
        0x7B => 'π',
        0x7C => '≠',
        0x7D => '£',
        0x7E => '·',
        _ => b as char,
    }
}

#[test]
fn malformed_gbk_preserves_following_ascii_and_controls() {
    for bytes in [b"\x81\n".as_slice(), b"\x81 ", b"\x811\r", b"\x810\x81!"] {
        assert_eq!(decode_gbk_one(bytes), Some(('\u{FFFD}', 1)));
    }
    assert_eq!(decode_gbk_one(b"\x810\x81"), None);
    assert_eq!(decode_gbk_one(b"\x810\x810"), Some(('\u{80}', 4)));
    assert_eq!(decode_gbk_one(b"\xd6\xd0"), Some(('中', 2)));
}

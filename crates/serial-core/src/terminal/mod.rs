//! Pure Rust (`#![forbid(unsafe_code)]`) VT100 / xterm-256color terminal emulator
//! tailored for embedded serial consoles (RT-Thread FinSH/MSH, Zephyr Shell,
//! U-Boot, Linux serial console `vim`/`top`/`htop`/`menuconfig`).
#![forbid(unsafe_code)]

mod input;
mod parser;
mod screen;
#[cfg(test)]
mod tests;

pub use input::{KeyInput, char_display_width, encode_text_bytes};
use parser::{Charset, Parser};
use screen::Screen;

pub const DEFAULT_COLS: usize = 100;
pub const DEFAULT_ROWS: usize = 30;
pub const MIN_COLS: usize = 20;
pub const MAX_COLS: usize = 300;
pub const MIN_ROWS: usize = 5;
pub const MAX_ROWS: usize = 120;
pub const MAX_SCROLLBACK: usize = 10_000;
pub const BRACKETED_PASTE_END: &[u8] = b"\x1b[201~";

const MAX_CSI_PARAMS: usize = 16;
const MAX_OSC_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

impl Color {
    /// Converts a standard 0..=255 xterm color index to `0xRRGGBB`.
    pub fn indexed_rgb(n: u8) -> u32 {
        const BASE: [u32; 16] = [
            0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5,
            0x666666, 0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
        ];
        match n {
            0..=15 => BASE[n as usize],
            16..=231 => {
                let v = n - 16;
                let c = |i: u8| [0u32, 95, 135, 175, 215, 255][i as usize];
                (c(v / 36) << 16) | (c(v / 6 % 6) << 8) | c(v % 6)
            }
            _ => (8 + (n as u32 - 232) * 10) * 0x010101,
        }
    }

    pub fn to_rgb(self) -> Option<u32> {
        match self {
            Self::Default => None,
            Self::Indexed(n) => Some(Self::indexed_rgb(n)),
            Self::Rgb(r, g, b) => Some(((r as u32) << 16) | ((g as u32) << 8) | (b as u32)),
        }
    }
}

pub const ATTR_BOLD: u8 = 1 << 0;
pub const ATTR_DIM: u8 = 1 << 1;
pub const ATTR_ITALIC: u8 = 1 << 2;
pub const ATTR_UNDERLINE: u8 = 1 << 3;
pub const ATTR_INVERSE: u8 = 1 << 4;
pub const ATTR_HIDDEN: u8 = 1 << 5;
pub const ATTR_STRIKE: u8 = 1 << 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    pub fg: Color,
    pub bg: Color,
    pub flags: u8,
}

impl Attrs {
    pub fn has(self, flag: u8) -> bool {
        self.flags & flag != 0
    }
    pub fn bold(self) -> bool {
        self.has(ATTR_BOLD)
    }
    pub fn dim(self) -> bool {
        self.has(ATTR_DIM)
    }
    pub fn italic(self) -> bool {
        self.has(ATTR_ITALIC)
    }
    pub fn underline(self) -> bool {
        self.has(ATTR_UNDERLINE)
    }
    pub fn inverse(self) -> bool {
        self.has(ATTR_INVERSE)
    }
    pub fn hidden(self) -> bool {
        self.has(ATTR_HIDDEN)
    }
    pub fn strike(self) -> bool {
        self.has(ATTR_STRIKE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub attrs: Attrs,
    /// `1` = normal cell, `2` = leading cell of a wide character, `0` = trailing continuation cell.
    pub width: u8,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            attrs: Attrs::default(),
            width: 1,
        }
    }
}

impl Cell {
    fn blank(attrs: Attrs) -> Self {
        Self {
            ch: ' ',
            attrs: Attrs {
                fg: Color::Default,
                bg: attrs.bg,
                flags: 0,
            },
            width: 1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub cells: Vec<Cell>,
    pub wrapped: bool,
    pub generation: u64,
}

impl Row {
    fn blank(cols: usize, attrs: Attrs, generation: u64) -> Self {
        Self {
            cells: vec![Cell::blank(attrs); cols],
            wrapped: false,
            generation,
        }
    }

    /// Returns trimmed text of this row (without trailing default spaces).
    pub fn trimmed_text(&self) -> String {
        let mut last = self.cells.len();
        while last > 0 && self.cells[last - 1].width == 1 && self.cells[last - 1].ch == ' ' {
            last -= 1;
        }
        let mut s = String::with_capacity(last);
        for c in &self.cells[..last] {
            if c.width != 0 {
                s.push(c.ch);
            }
        }
        s
    }
}

/// Persistent user-configurable terminal preferences (SecureCRT-style).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub local_echo: bool,
    pub implicit_cr_on_lf: bool,
    pub enter_crlf: bool,
    pub backspace_del: bool,
    pub copy_on_select: bool,
    pub right_click_paste: bool,
    pub paste_line_delay_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            local_echo: false,
            implicit_cr_on_lf: true,
            enter_crlf: false,
            backspace_del: false,
            copy_on_select: true,
            right_click_paste: true,
            paste_line_delay_ms: 10,
        }
    }
}

impl Config {
    pub fn enter_bytes(self) -> &'static [u8] {
        if self.enter_crlf { b"\r\n" } else { b"\r" }
    }

    pub fn backspace_byte(self) -> u8 {
        if self.backspace_del { 0x7F } else { 0x08 }
    }
}

/// One-click wire-behavior presets for common embedded serial targets.
/// Applying a preset updates echo / newline / enter / backspace semantics while
/// preserving user clipboard & paste-pacing preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    LinuxUboot,
    RtosCli,
    AtModem,
    BareMetal,
}

impl Preset {
    pub const ALL: [Self; 4] = [
        Self::LinuxUboot,
        Self::RtosCli,
        Self::AtModem,
        Self::BareMetal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LinuxUboot => "预设：Linux / U-Boot（无回显 · \\r · DEL）",
            Self::RtosCli => "预设：RT-Thread / FreeRTOS CLI（LF→CRLF · \\r\\n · BS）",
            Self::AtModem => "预设：AT 模组（本地回显 · \\r\\n · BS）",
            Self::BareMetal => "预设：裸机 UART（本地回显 · LF→CRLF · \\r\\n · DEL）",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::LinuxUboot => "Linux / U-Boot",
            Self::RtosCli => "RT-Thread / CLI",
            Self::AtModem => "AT 模组",
            Self::BareMetal => "裸机 UART",
        }
    }

    pub fn apply(self, base: Config) -> Config {
        match self {
            Self::LinuxUboot => Config {
                local_echo: false,
                implicit_cr_on_lf: false,
                enter_crlf: false,
                backspace_del: true,
                ..base
            },
            Self::RtosCli => Config {
                local_echo: false,
                implicit_cr_on_lf: true,
                enter_crlf: true,
                backspace_del: false,
                ..base
            },
            Self::AtModem => Config {
                local_echo: true,
                implicit_cr_on_lf: true,
                enter_crlf: true,
                backspace_del: false,
                ..base
            },
            Self::BareMetal => Config {
                local_echo: true,
                implicit_cr_on_lf: true,
                enter_crlf: true,
                backspace_del: true,
                ..base
            },
        }
    }

    pub fn matches(self, cfg: Config) -> bool {
        self.apply(cfg) == cfg
    }
}


/// Complete VT100 / xterm-256color terminal emulator instance (one per session tab).
pub struct Terminal {
    main: Screen,
    alt: Screen,
    alt_active: bool,
    attrs: Attrs,
    decckm: bool,
    decawm: bool,
    dectcem: bool,
    lnm: bool,
    bracketed_paste: bool,
    mouse_mode: u16,
    sgr_mouse: bool,
    charset_g0: Charset,
    charset_g1: Charset,
    use_g1: bool,
    last_graphic: Option<char>,
    title: String,
    bell_count: u64,
    responses: Vec<Vec<u8>>,
    pending_bytes: Vec<u8>,
    parser: Parser,
    next_gen: u64,
    revision: u64,
}

impl Default for Terminal {
    fn default() -> Self {
        Self::new(DEFAULT_COLS, DEFAULT_ROWS)
    }
}

impl Terminal {
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.clamp(MIN_COLS, MAX_COLS);
        let rows = rows.clamp(MIN_ROWS, MAX_ROWS);
        let mut next_gen = 1;
        let main = Screen::new(cols, rows, &mut next_gen);
        let alt = Screen::new(cols, rows, &mut next_gen);
        Self {
            main,
            alt,
            alt_active: false,
            attrs: Attrs::default(),
            decckm: false,
            decawm: true,
            dectcem: true,
            lnm: false,
            bracketed_paste: false,
            mouse_mode: 0,
            sgr_mouse: false,
            charset_g0: Charset::Ascii,
            charset_g1: Charset::Ascii,
            use_g1: false,
            last_graphic: None,
            title: String::new(),
            bell_count: 0,
            responses: Vec::new(),
            pending_bytes: Vec::new(),
            parser: Parser::default(),
            next_gen,
            revision: 1,
        }
    }

    pub fn cols(&self) -> usize {
        self.active().cols
    }

    pub fn rows(&self) -> usize {
        self.active().rows
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn alt_screen_active(&self) -> bool {
        self.alt_active
    }

    pub fn cursor_visible(&self) -> bool {
        self.dectcem
    }

    pub fn app_cursor_keys(&self) -> bool {
        self.decckm
    }

    pub fn bracketed_paste(&self) -> bool {
        self.bracketed_paste
    }

    pub fn mouse_reporting(&self) -> bool {
        self.mouse_mode != 0
    }


    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn bell_count(&self) -> u64 {
        self.bell_count
    }

    /// Pops any terminal-generated responses (e.g. `DSR \x1b[row;colR` for `resize`)
    /// that must be written back to the serial port.
    pub fn take_responses(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.responses)
    }

    pub fn scrollback_len(&self) -> usize {
        if self.alt_active {
            0
        } else {
            self.main.scrollback.len()
        }
    }

    pub fn total_rows(&self) -> usize {
        self.scrollback_len() + self.active().rows
    }

    pub fn row_at(&self, global_row: usize) -> Option<&Row> {
        if self.alt_active {
            return self.alt.grid.get(global_row);
        }
        let sb = self.main.scrollback.len();
        if global_row < sb {
            self.main.scrollback.get(global_row)
        } else {
            self.main.grid.get(global_row - sb)
        }
    }

    /// Returns `(global_row, col)` of the cursor in `0..total_rows()` coordinates.
    pub fn cursor_global_pos(&self) -> (usize, usize) {
        let s = self.active();
        (self.scrollback_len() + s.cursor_row, s.cursor_col)
    }

    /// Returns `(row, col)` relative to the visible viewport (`0..rows`, `0..cols`).
    pub fn cursor_pos(&self) -> (usize, usize) {
        let s = self.active();
        (s.cursor_row, s.cursor_col)
    }

    fn active(&self) -> &Screen {
        if self.alt_active {
            &self.alt
        } else {
            &self.main
        }
    }

    fn active_mut(&mut self) -> &mut Screen {
        if self.alt_active {
            &mut self.alt
        } else {
            &mut self.main
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.clamp(MIN_COLS, MAX_COLS);
        let rows = rows.clamp(MIN_ROWS, MAX_ROWS);
        if cols == self.main.cols && rows == self.main.rows {
            return;
        }
        self.main.resize(cols, rows, true, &mut self.next_gen);
        self.alt.resize(cols, rows, false, &mut self.next_gen);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Clears the visible screen and optionally clears scrollback history.
    pub fn clear(&mut self, clear_scrollback: bool) {
        let cols = self.cols();
        let rows = self.rows();
        let attrs = Attrs::default();
        let next_gen = &mut self.next_gen;
        let s = if self.alt_active {
            &mut self.alt
        } else {
            &mut self.main
        };
        for row in &mut s.grid {
            *next_gen += 1;
            *row = Row::blank(cols, attrs, *next_gen);
        }
        if clear_scrollback && !self.alt_active {
            s.scrollback.clear();
        }
        s.cursor_col = 0;
        s.cursor_row = 0;
        s.pending_wrap = false;
        s.scroll_top = 0;
        s.scroll_bottom = rows.saturating_sub(1);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Full VT100 Reset to Initial State (`RIS`, `ESC c`).
    pub fn reset(&mut self) {
        let cols = self.main.cols;
        let rows = self.main.rows;
        self.main = Screen::new(cols, rows, &mut self.next_gen);
        self.alt = Screen::new(cols, rows, &mut self.next_gen);
        self.alt_active = false;
        self.attrs = Attrs::default();
        self.decckm = false;
        self.decawm = true;
        self.dectcem = true;
        self.lnm = false;
        self.bracketed_paste = false;
        self.mouse_mode = 0;
        self.sgr_mouse = false;
        self.charset_g0 = Charset::Ascii;
        self.charset_g1 = Charset::Ascii;
        self.use_g1 = false;
        self.last_graphic = None;
        self.title.clear();
        self.interrupt_input();
        self.revision = self.revision.wrapping_add(1);
    }

    /// Keep the screen and scrollback, but never complete a pending input
    /// sequence with bytes from another connection or terminal mode.
    pub fn interrupt_input(&mut self) {
        self.pending_bytes.clear();
        self.responses.clear();
        self.parser = Parser::default();
    }

    pub(super) fn push_response(&mut self, bytes: Vec<u8>) {
        // Cap queued DSR/DA replies to prevent TX amplification floods from noisy/hostile RX.
        const MAX_RESPONSES: usize = 16;
        if self.responses.len() < MAX_RESPONSES {
            self.responses.push(bytes);
        }
    }

    /// Feeds raw serial RX bytes into the terminal state machine.
    /// `codec`: `0` = UTF-8, `1` = ASCII, `2` = GBK/GB18030.
    pub fn feed(&mut self, data: &[u8], codec: u8, cfg: Config) {
        if data.is_empty() {
            return;
        }
        if !self.pending_bytes.is_empty() {
            self.pending_bytes.extend_from_slice(data);
            let combined = std::mem::take(&mut self.pending_bytes);
            self.feed_bytes(&combined, codec, cfg);
        } else {
            self.feed_bytes(data, codec, cfg);
        }
        self.revision = self.revision.wrapping_add(1);
    }
}

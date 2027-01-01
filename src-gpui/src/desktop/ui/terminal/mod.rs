//! SecureCRT-inspired VT100 / xterm-256color interactive serial terminal view.
//! Zero theme/Prism mutations: inherits active `Palette`, `log_font()`, and `log_size()`.
use super::*;
use serial_core::terminal::{
    ATTR_BOLD, ATTR_ITALIC, ATTR_STRIKE, ATTR_UNDERLINE, Attrs, Config as TermConfig, KeyInput,
    Preset as TermPreset, Terminal, encode_text_bytes,
};
use std::collections::VecDeque;
use std::ops::Range;

mod bar;
mod render;
use render::measure_cell;

const MAX_TX_QUEUE_BYTES: usize = 256 * 1024;
const MULTILINE_PASTE_CONFIRM_LINES: usize = 3;
pub(in crate::desktop) const PASTE_DELAY_PRESETS: [u64; 4] = [0, 10, 25, 50];

const TERMINAL_CONTEXT: &str = "SerialTerminal";

pub(in crate::desktop) fn bind_keys(cx: &mut App) {
    // Root normally moves focus before key-down handlers run. Let the terminal
    // encoder handle both keys while its input surface owns focus.
    cx.bind_keys(
        ["tab", "shift-tab"].map(|key| KeyBinding::new(key, NoAction {}, Some(TERMINAL_CONTEXT))),
    );
}

/// Events emitted from `TerminalView` up to `Console` for serial TX / notifications.
pub(in crate::desktop) enum TerminalEvent {
    SendImmediate(Vec<u8>),
    SendPaste { lines: Vec<Vec<u8>>, bracketed: bool },
    UrgentCtrlC,
    ExportText,
    StatusChanged,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

struct TxChunk {
    data: Vec<u8>,
    label: Option<String>,
    delay_ms: u64,
    bracket_open_after: bool,
}

/// Bounded, line-paced TX queue bridging rapid terminal typing/pasting onto
/// xSerial's safe single-in-flight `Link::send` transport.
#[derive(Default)]
pub(in crate::desktop) struct TxQueue {
    chunks: VecDeque<TxChunk>,
    bytes: usize,
    next_due: Option<Instant>,
    bracket_open: bool,
}

impl TxQueue {
    pub(in crate::desktop) fn input(
        &mut self,
        ev: &TerminalEvent,
        delay_ms: u64,
        available: bool,
    ) -> Result<(), &'static str> {
        if !available {
            return Err("端口忙 · 请先停止其他发送任务");
        }
        match ev {
            TerminalEvent::SendImmediate(bytes) => self.push_immediate(bytes.clone()),
            TerminalEvent::SendPaste { lines, bracketed } => {
                self.push_paste(lines.clone(), delay_ms, *bracketed)
            }
            TerminalEvent::UrgentCtrlC => {
                self.cancel_paste(true);
                Ok(())
            }
            TerminalEvent::ExportText | TerminalEvent::StatusChanged => Ok(()),
        }
    }

    pub(in crate::desktop) fn accept_replies(
        &mut self,
        replies: Vec<Vec<u8>>,
        active: bool,
        disconnected: bool,
    ) {
        if disconnected {
            self.clear();
        } else if active {
            for reply in replies {
                let _ = self.push_immediate(reply);
            }
        }
    }

    pub(in crate::desktop) fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub(in crate::desktop) fn pending_chunks(&self) -> usize {
        self.chunks.len()
    }

    pub(in crate::desktop) fn next_due(&self) -> Option<Instant> {
        (!self.chunks.is_empty()).then(|| self.next_due.unwrap_or_else(Instant::now))
    }

    pub(in crate::desktop) fn push_immediate(&mut self, data: Vec<u8>) -> Result<(), &'static str> {
        self.enqueue(data, None)
    }

    fn enqueue(&mut self, data: Vec<u8>, label: Option<String>) -> Result<(), &'static str> {
        if data.is_empty() || data.len() > serial_core::WIDE {
            return Err("未发送 · 单次写入应为 1–8192 B");
        }
        if self.bytes + data.len() > MAX_TX_QUEUE_BYTES {
            return Err("未发送 · 终端队列已满（最多 256 KiB）");
        }
        self.bytes += data.len();
        self.chunks.push_back(TxChunk { data, label, delay_ms: 0, bracket_open_after: false });
        Ok(())
    }

    pub(in crate::desktop) fn push_paste(
        &mut self,
        lines: Vec<Vec<u8>>,
        line_delay_ms: u64,
        bracketed: bool,
    ) -> Result<(), &'static str> {
        // Check the final wire lengths including line endings and bracket marks
        // before queuing any line. Never run the suffix of a rejected paste.
        if lines.iter().any(|line| line.len() > serial_core::WIDE) {
            return Err("粘贴未发送 · 单行编码后超过 8192 B");
        }
        let added: usize = lines.iter().map(Vec::len).sum();
        if added == 0 || self.bytes + added > MAX_TX_QUEUE_BYTES {
            return Err("粘贴未发送 · 队列最多容纳 256 KiB");
        }
        let mut lines = lines.into_iter().filter(|line| !line.is_empty()).peekable();
        let mut delay_ms = 0;
        while let Some(data) = lines.next() {
            self.bytes += data.len();
            self.chunks.push_back(TxChunk {
                data,
                label: None,
                delay_ms,
                bracket_open_after: bracketed && lines.peek().is_some(),
            });
            delay_ms = line_delay_ms;
        }
        Ok(())
    }

    /// Close an in-progress paste before the peer interprets Ctrl+C as pasted text.
    /// Keep the open state until the closing write is accepted, even on repeated cancel.
    pub(in crate::desktop) fn cancel_paste(&mut self, interrupt: bool) {
        self.chunks.clear();
        self.bytes = 0;
        self.next_due = None;
        let mut data = Vec::new();
        if self.bracket_open {
            data.extend_from_slice(serial_core::terminal::BRACKETED_PASTE_END);
        }
        if interrupt {
            data.push(0x03);
        }
        let _ = self.push_immediate(data);
    }

    /// A disconnected peer must never leave a closing marker for a new session.
    pub(in crate::desktop) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(in crate::desktop) fn submitted(&mut self, bracket_open_after: bool) {
        self.bracket_open = bracket_open_after;
    }

    pub(in crate::desktop) fn pop_due(&mut self, now: Instant) -> Option<(Vec<u8>, bool, Option<String>)> {
        if let Some(due) = self.next_due
            && now < due
        {
            return None;
        }
        let chunk = self.chunks.pop_front()?;
        self.bytes = self.bytes.saturating_sub(chunk.data.len());
        self.next_due = self
            .chunks
            .front()
            .and_then(|c| (c.delay_ms > 0).then(|| now + Duration::from_millis(c.delay_ms)));
        Some((chunk.data, chunk.bracket_open_after, chunk.label))
    }
}

#[cfg(test)]
mod tx_tests {
    use super::{TermConfig, Terminal, TerminalEvent, TxQueue};
    use std::time::Instant;

    #[test]
    fn passive_and_final_rx_never_send_terminal_responses() {
        let mut screen = Terminal::default();
        let mut tx = TxQueue::default();
        let now = Instant::now();
        for (active, end) in [(false, false), (true, false), (true, true)] {
            screen.feed(b"\x1b[5n", 0, TermConfig::default());
            if end {
                tx.push_immediate(b"old".to_vec()).unwrap();
            }
            tx.accept_replies(screen.take_responses(), active, end);
            let sent = tx.pop_due(now).map(|(bytes, _, _)| bytes);
            assert_eq!(sent, (active && !end).then(|| b"\x1b[0n".to_vec()));
            assert!(tx.is_empty());
        }
    }

    #[test]
    fn busy_terminal_never_defers_ctrl_c_or_replaces_an_open_paste() {
        let mut tx = TxQueue::default();
        tx.submitted(true);
        tx.push_immediate(vec![42]).unwrap();
        for ev in [
            TerminalEvent::UrgentCtrlC,
            TerminalEvent::SendImmediate(vec![9]),
            TerminalEvent::SendPaste {
                lines: vec![vec![7]],
                bracketed: true,
            },
        ] {
            assert!(tx.input(&ev, 0, false).is_err());
        }
        assert_eq!(tx.pop_due(Instant::now()).unwrap().0, [42]);
        assert!(tx.is_empty());
        tx.input(&TerminalEvent::UrgentCtrlC, 0, true).unwrap();
        assert_eq!(tx.pop_due(Instant::now()).unwrap().0, b"\x1b[201~\x03");
        assert!(tx.is_empty());
    }

    #[test]
    fn virtual_pair_only_receives_the_active_terminal_reply() {
        use serial_app::transport::{Event, Link, virtual_pair};
        use std::time::Duration;

        fn next(link: &Link) -> Event {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if let Ok(event) = link.try_event() {
                    return event;
                }
                assert!(Instant::now() < deadline, "missing virtual serial event");
                std::thread::yield_now();
            }
        }

        let (mut host, mut peer) = virtual_pair().unwrap();
        assert!(matches!(next(&host), Event::Open));
        assert!(matches!(next(&peer), Event::Open));
        let mut screen = Terminal::default();
        let mut tx = TxQueue::default();
        for active in [false, true] {
            assert!(peer.send(b"\x1b[5n".to_vec()));
            assert!(matches!(next(&peer), Event::Written(_, 4)));
            let Event::Rx(_, data) = next(&host) else { panic!("expected query") };
            screen.feed(&data, 0, TermConfig::default());
            tx.accept_replies(screen.take_responses(), active, false);
            if let Some((bytes, _, _)) = tx.pop_due(Instant::now()) {
                assert!(host.send(bytes));
                assert!(matches!(next(&host), Event::Written(_, 4)));
            }
            // FIFO marker bounds the observation without a sleep or a negative timeout.
            assert!(host.send(vec![0xff]));
            assert!(matches!(next(&host), Event::Written(_, 1)));
            if active {
                assert!(matches!(next(&peer), Event::Rx(_, d) if d == b"\x1b[0n"));
            }
            assert!(matches!(next(&peer), Event::Rx(_, d) if d == [0xff]));
            assert!(tx.is_empty());
        }
        // A rejected interrupt must not reappear once the competing job releases TX.
        assert!(tx.input(&TerminalEvent::UrgentCtrlC, 0, false).is_err());
        tx.input(&TerminalEvent::SendImmediate(vec![0x7e]), 0, true).unwrap();
        let (bytes, _, _) = tx.pop_due(Instant::now()).unwrap();
        assert!(host.send(bytes));
        assert!(matches!(next(&host), Event::Written(_, 1)));
        assert!(matches!(next(&peer), Event::Rx(_, d) if d == [0x7e]));
        assert!(tx.is_empty());
        host.close();
        peer.close();
    }

    #[test]
    fn cancelling_open_paste_closes_once_without_releasing_queued_commands() {
        let mut tx = TxQueue::default();
        let now = Instant::now();
        tx.push_paste(vec![b"first".to_vec(), b"last".to_vec()], 50, true).unwrap();
        let (_, opened, _) = tx.pop_due(now).unwrap();
        tx.submitted(opened);
        tx.enqueue(b"stty".to_vec(), Some("stty".into())).unwrap();
        tx.cancel_paste(false);
        tx.cancel_paste(false);
        let (close, opened, _) = tx.pop_due(now).unwrap();
        assert_eq!(close, serial_core::terminal::BRACKETED_PASTE_END);
        tx.submitted(opened);
        assert!(!tx.bracket_open && tx.is_empty());
    }

    #[test]
    fn paste_checks_every_encoded_line_before_queuing_any_bytes() {
        let mut tx = TxQueue::default();
        let now = Instant::now();
        for n in [8191, 8192, 8193] {
            let batch = vec![b"first".to_vec(), vec![b'A'; n], b"last".to_vec()];
            let ret = tx.push_paste(batch.clone(), 0, false);
            if n > 8192 {
                assert!(ret.is_err());
            } else {
                ret.unwrap();
                for bytes in batch {
                    assert_eq!(tx.pop_due(now).unwrap().0, bytes);
                }
            }
            assert!(tx.is_empty());
        }
        tx.push_paste(vec![vec![b'a'; 8192]; 32], 0, false).unwrap();
        assert!(tx.enqueue(b"stty".to_vec(), Some("stty".into())).is_err());
        assert_eq!(tx.pending_chunks(), 32);
    }
}

/// Per-tab terminal state owned by `Tab`.
pub(in crate::desktop) struct Session {
    pub active: bool,
    pub input_since: Instant,
    pub view: Entity<TerminalView>,
    pub tx: TxQueue,
}

impl Session {
    pub(in crate::desktop) fn status(&mut self, msg: String, cx: &mut Context<Console>) {
        self.view.update(cx, |v, cx| {
            v.set_status(msg);
            cx.emit(TerminalEvent::StatusChanged);
            cx.notify();
        });
    }

    pub(in crate::desktop) fn interrupt(&mut self, cx: &mut Context<Console>) {
        self.input_since = Instant::now();
        self.tx.clear();
        self.view.update(cx, |v, cx| {
            v.term.interrupt_input();
            v.paste_confirm = None;
            v.ime_marked.clear();
            cx.notify();
        });
    }

    pub(in crate::desktop) fn new(
        cfg: TermConfig,
        codec: u8,
        w: &mut Window,
        cx: &mut Context<Console>,
    ) -> Self {
        let view = cx.new(|cx| TerminalView::new(cfg, codec, w, cx));
        Self {
            active: false,
            input_since: Instant::now(),
            view,
            tx: TxQueue::default(),
        }
    }
}

pub(in crate::desktop) struct TerminalView {
    pub term: Terminal,
    pub cfg: TermConfig,
    pub codec: u8,
    pub focus: FocusHandle,
    scroll: UniformListScrollHandle,
    follow: bool,
    selection: Option<((usize, usize), (usize, usize))>,
    dragging: bool,
    ime_marked: String,
    paste_confirm: Option<(String, usize)>,
    search_open: bool,
    search_input: Entity<InputState>,
    search_query: String,
    search_hits: Vec<(usize, usize, usize)>,
    search_idx: usize,
    cell_w: f32,
    cell_h: f32,
    pad_x: f32,
    pad_y: f32,
    last_viewport: Option<Bounds<Pixels>>,
    last_status: Option<(String, Instant)>,
}

impl TerminalView {
    pub(in crate::desktop) fn new(
        cfg: TermConfig,
        codec: u8,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (cell_w, cell_h) = measure_cell(w);
        let search_input = cx.new(|cx| InputState::new(w, cx).placeholder("查找终端回滚历史…"));
        cx.subscribe(&search_input, |v, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                v.refresh_search(cx);
            }
        })
        .detach();
        Self {
            term: Terminal::default(),
            cfg,
            codec,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            follow: true,
            selection: None,
            dragging: false,
            ime_marked: String::new(),
            paste_confirm: None,
            search_open: false,
            search_input,
            search_query: String::new(),
            search_hits: Vec::new(),
            search_idx: 0,
            cell_w,
            cell_h,
            pad_x: 12.,
            pad_y: 8.,
            last_viewport: None,
            last_status: None,
        }
    }

    pub(in crate::desktop) fn open_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_input.update(cx, |inp, cx| inp.focus(w, cx));
        self.refresh_search(cx);
        cx.notify();
    }

    pub(in crate::desktop) fn close_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search_hits.clear();
        self.search_idx = 0;
        self.focus.clone().focus(w, cx);
        cx.notify();
    }

    fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_input.read(cx).value().to_string();
        self.search_query = q;
        self.search_hits = self.term.find_matches(&self.search_query, 2000);
        if self.search_hits.is_empty() {
            self.search_idx = 0;
        } else {
            self.search_idx = self.search_hits.len() - 1;
            self.jump_search_hit();
        }
        cx.notify();
    }

    fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.search_hits.is_empty() {
            return;
        }
        let n = self.search_hits.len();
        self.search_idx = if forward {
            (self.search_idx + 1) % n
        } else {
            (self.search_idx + n - 1) % n
        };
        self.jump_search_hit();
        cx.notify();
    }

    fn jump_search_hit(&mut self) {
        if let Some(&(global_row, _, _)) = self.search_hits.get(self.search_idx) {
            self.follow = false;
            self.scroll.scroll_to_item(global_row, ScrollStrategy::Center);
        }
    }

    pub(in crate::desktop) fn feed_rx(&mut self, data: &[u8], codec: u8) -> Vec<Vec<u8>> {
        self.codec = codec;
        self.term.feed(data, codec, self.cfg);
        if self.follow {
            self.scroll_to_bottom();
        }
        self.term.take_responses()
    }

    pub(in crate::desktop) fn feed_local_echo(&mut self, data: &[u8], codec: u8) {
        if !self.cfg.local_echo || data.is_empty() {
            return;
        }
        self.term.feed(data, codec, self.cfg);
        // Local echo is display-only. Never release a local query on the next RX.
        let _ = self.term.take_responses();
        if self.follow {
            self.scroll_to_bottom();
        }
    }

    pub(in crate::desktop) fn scroll_to_bottom(&mut self) {
        self.follow = true;
        if let Some(last) = self.term.total_rows().checked_sub(1) {
            self.scroll
                .scroll_to_item_strict(last, ScrollStrategy::Bottom);
        }
    }

    pub(in crate::desktop) fn set_status(&mut self, msg: String) {
        self.last_status = Some((msg, Instant::now() + Duration::from_secs(3)));
    }

    pub(in crate::desktop) fn active_status(&self) -> Option<&str> {
        self.last_status
            .as_ref()
            .filter(|(_, until)| Instant::now() < *until)
            .map(|(s, _)| s.as_str())
    }

    pub(in crate::desktop) fn clear_screen(&mut self, cx: &mut Context<Self>) {
        self.term.clear(true);
        self.selection = None;
        self.dragging = false;
        self.scroll = UniformListScrollHandle::new();
        self.follow = true;
        self.set_status("终端已清屏".into());
        cx.emit(TerminalEvent::StatusChanged);
        cx.notify();
    }

    pub(in crate::desktop) fn reset_terminal(&mut self, cx: &mut Context<Self>) {
        self.term.reset();
        self.selection = None;
        self.dragging = false;
        self.ime_marked.clear();
        self.paste_confirm = None;
        self.scroll = UniformListScrollHandle::new();
        self.follow = true;
        self.set_status("终端状态机已复位".into());
        cx.emit(TerminalEvent::StatusChanged);
        cx.notify();
    }

    fn normalized_selection(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, b) = self.selection?;
        if a <= b { Some((a, b)) } else { Some((b, a)) }
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((a, b)) = self.normalized_selection() else {
            return false;
        };
        let text = self.term.extract_text(a, b);
        if text.is_empty() {
            return false;
        }
        let chars = text.chars().count();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_status(format!("已复制 {chars} 字"));
        cx.emit(TerminalEvent::StatusChanged);
        cx.notify();
        true
    }

    pub(in crate::desktop) fn copy_all(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.term.dump_text();
        if text.is_empty() {
            self.set_status("终端内容为空".into());
            cx.emit(TerminalEvent::StatusChanged);
            cx.notify();
            return false;
        }
        let lines = text.lines().count();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.set_status(format!("已复制终端全文（{lines} 行）"));
        cx.emit(TerminalEvent::StatusChanged);
        cx.notify();
        true
    }

    fn open_context_menu(&self, pos: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let has_sel = self.normalized_selection().is_some_and(|(a, b)| a != b);
        let weak = cx.weak_entity();
        menus::open_context(
            pos,
            move |menu, _, _| {
                let w1 = weak.clone();
                let w2 = weak.clone();
                let w3 = weak.clone();
                let w4 = weak.clone();
                let w5 = weak.clone();
                let w6 = weak.clone();
                let w7 = weak.clone();
                let w8 = weak.clone();
                menu.item(
                    PopupMenuItem::new("复制选区")
                        .shortcut("Ctrl+Shift+C".to_owned())
                        .disabled(!has_sel)
                        .on_click(move |_, _, cx| {
                            let _ = w1.update(cx, |v, cx| {
                                v.copy_selection(cx);
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new("粘贴")
                        .shortcut("Ctrl+Shift+V".to_owned())
                        .on_click(move |_, _, cx| {
                            let _ = w2.update(cx, |v, cx| {
                                v.paste_from_clipboard(cx);
                            });
                        }),
                )
                .item(PopupMenuItem::new("复制终端全文").on_click(move |_, _, cx| {
                    let _ = w3.update(cx, |v, cx| {
                        v.copy_all(cx);
                    });
                }))
                .item(
                    PopupMenuItem::new("导出终端日志 (.txt)…").on_click(move |_, _, cx| {
                        let _ = w4.update(cx, |_, cx| {
                            cx.emit(TerminalEvent::ExportText);
                        });
                    }),
                )
                .separator()
                .item(
                    PopupMenuItem::new("查找回滚历史")
                        .shortcut("Ctrl+Shift+F".to_owned())
                        .on_click(move |_, w, cx| {
                            let _ = w5.update(cx, |v, cx| v.open_search(w, cx));
                        }),
                )
                .item(PopupMenuItem::new("发送 Ctrl+C 中断").on_click(move |_, _, cx| {
                    let _ = w6.update(cx, |v, cx| {
                        v.paste_confirm = None;
                        v.follow = true;
                        v.scroll_to_bottom();
                        cx.emit(TerminalEvent::UrgentCtrlC);
                        cx.notify();
                    });
                }))
                .item(PopupMenuItem::new("清屏").on_click(move |_, _, cx| {
                    let _ = w7.update(cx, |v, cx| v.clear_screen(cx));
                }))
                .item(
                    PopupMenuItem::new("复位终端")
                        .shortcut("Ctrl+Shift+R".to_owned())
                        .on_click(move |_, _, cx| {
                            let _ = w8.update(cx, |v, cx| v.reset_terminal(cx));
                        }),
                )
            },
            w,
            cx,
        );
    }

    fn request_paste_text(&mut self, text: String, force: bool, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let line_count = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .lines()
            .filter(|l| !l.is_empty())
            .count();
        if !force && line_count >= MULTILINE_PASTE_CONFIRM_LINES {
            self.paste_confirm = Some((text, line_count));
            cx.notify();
            return;
        }
        self.paste_confirm = None;
        let chunks = self.term.encode_paste(&text, self.cfg, self.codec);
        if !chunks.is_empty() {
            self.follow = true;
            self.scroll_to_bottom();
            cx.emit(TerminalEvent::SendPaste {
                lines: chunks,
                bracketed: self.term.bracketed_paste(),
            });
            cx.notify();
        }
    }

    fn paste_from_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.request_paste_text(text, false, cx);
        }
    }

    fn col_for_x(&self, x: Pixels) -> usize {
        let left = self
            .last_viewport
            .map_or(0., |b| f32::from(b.origin.x))
            + self.pad_x;
        let rel = (f32::from(x) - left).max(0.);
        ((rel / self.cell_w.max(1.)).floor() as usize).min(self.term.cols().saturating_sub(1))
    }

    fn word_bounds(&self, global_row: usize, col: usize) -> Option<((usize, usize), (usize, usize))> {
        let row = self.term.row_at(global_row)?;
        if col >= row.cells.len() {
            return None;
        }
        let is_word = |ch: char| {
            ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '~' | '+')
        };
        let mut c = col;
        if row.cells[c].width == 0 && c > 0 {
            c -= 1;
        }
        if !is_word(row.cells[c].ch) {
            return Some(((global_row, c), (global_row, c)));
        }
        let mut lo = c;
        while lo > 0 {
            let prev = lo - 1;
            let ch = if row.cells[prev].width == 0 && prev > 0 {
                row.cells[prev - 1].ch
            } else {
                row.cells[prev].ch
            };
            if is_word(ch) {
                lo = if row.cells[prev].width == 0 && prev > 0 {
                    prev - 1
                } else {
                    prev
                };
            } else {
                break;
            }
        }
        let mut hi = c;
        while hi + 1 < row.cells.len() {
            let next = hi + 1;
            if row.cells[next].width == 0 {
                hi = next;
                continue;
            }
            if is_word(row.cells[next].ch) {
                hi = next;
            } else {
                break;
            }
        }
        if hi + 1 < row.cells.len() && row.cells[hi + 1].width == 0 {
            hi += 1;
        }
        Some(((global_row, lo), (global_row, hi)))
    }

    fn sync_size(&mut self, bounds: Bounds<Pixels>, w: &Window) {
        self.last_viewport = Some(bounds);
        let (cw, ch) = measure_cell(w);
        self.cell_w = cw;
        self.cell_h = ch;
        let inner_w = (f32::from(bounds.size.width) - self.pad_x * 2. - scrollbar::SIZE).max(160.);
        let inner_h = (f32::from(bounds.size.height) - self.pad_y * 2.).max(80.);
        let cols = (inner_w / cw.max(1.)).floor() as usize;
        let rows = (inner_h / ch.max(1.)).floor() as usize;
        let old = (self.term.cols(), self.term.rows());
        self.term.resize(cols, rows);
        if (self.term.cols(), self.term.rows()) != old && self.follow {
            self.scroll_to_bottom();
        }
    }

    fn handle_key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(w) || !self.ime_marked.is_empty() {
            return;
        }
        let mods = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();

        // App-level / terminal clipboard chords (Shift+Ctrl never conflict with POSIX Ctrl+C/V)
        if mods.control && mods.shift && !mods.alt {
            match key {
                "c" => {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    return;
                }
                "v" => {
                    self.paste_from_clipboard(cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    return;
                }
                "r" => {
                    self.reset_terminal(cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    return;
                }
                "f" => {
                    self.open_search(w, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    return;
                }
                _ => return,
            }
        }

        // Shift+PageUp / Shift+PageDown / Shift+End: local scrollback navigation
        if mods.shift && !mods.control && !mods.alt && matches!(key, "pageup" | "pagedown" | "end")
        {
            let total = self.term.total_rows();
            if total > 0 {
                if key == "end" {
                    self.scroll_to_bottom();
                } else {
                    let page = self.term.rows().saturating_sub(2).max(1);
                    let top = self.scroll.0.borrow().base_handle.logical_scroll_top().0;
                    if key == "pageup" {
                        self.follow = false;
                        self.scroll
                            .scroll_to_item(top.saturating_sub(page), ScrollStrategy::Top);
                    } else {
                        let target = (top + page).min(total - 1);
                        self.scroll.scroll_to_item(target, ScrollStrategy::Top);
                        if target + self.term.rows() >= total {
                            self.follow = true;
                        }
                    }
                }
                cx.notify();
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }

        // Ctrl+C -> immediate urgent SIGINT (0x03), aborting any active multi-line paste!
        if mods.control && !mods.shift && !mods.alt && key == "c" {
            self.paste_confirm = None;
            self.selection = None;
            self.follow = true;
            self.scroll_to_bottom();
            cx.emit(TerminalEvent::UrgentCtrlC);
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }

        // Let ordinary printable keys (no Ctrl, no Alt, not special navigation/control keys)
        // flow through Windows WM_CHAR -> EntityInputHandler::replace_text_in_range to avoid
        // double-typing and to preserve exact keyboard layout & IME composition.
        let is_special = matches!(
            key,
            "enter"
                | "backspace"
                | "tab"
                | "escape"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
                | "insert"
                | "delete"
                | "pageup"
                | "pagedown"
                | "f1"
                | "f2"
                | "f3"
                | "f4"
                | "f5"
                | "f6"
                | "f7"
                | "f8"
                | "f9"
                | "f10"
                | "f11"
                | "f12"
        );
        if !is_special && !mods.control && !mods.alt {
            return;
        }

        if let Some(bytes) = self.term.encode_key(
            KeyInput {
                key,
                key_char: e.keystroke.key_char.as_deref(),
                ctrl: mods.control,
                alt: mods.alt,
                shift: mods.shift,
            },
            self.cfg,
            self.codec,
        ) {
            self.selection = None;
            self.follow = true;
            self.scroll_to_bottom();
            cx.emit(TerminalEvent::SendImmediate(bytes));
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
        }
    }
}


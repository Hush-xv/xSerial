use super::*;

#[test]
fn finsh_line_edit_backspace_and_implicit_crlf() {
    let mut t = Terminal::new(40, 10);
    let cfg = Config::default();
    t.feed(b"msh > helo\x08lo\nnext", 0, cfg);
    assert_eq!(t.row_at(0).unwrap().trimmed_text(), "msh > hello");
    assert_eq!(t.row_at(1).unwrap().trimmed_text(), "next");
    assert_eq!(t.cursor_pos(), (1, 4));
}

#[test]
fn alt_screen_preserves_main_content_and_cursor() {
    let mut t = Terminal::new(40, 6);
    let cfg = Config::default();
    t.feed(b"root@board:~# top\r\n", 0, cfg);
    assert_eq!(t.cursor_pos(), (1, 0));

    // Enter alt screen (like top / vim)
    t.feed(b"\x1b[?1049h\x1b[1;1HTOP PID CPU\x1b[3;5H1234", 0, cfg);
    assert!(t.alt_screen_active());
    assert_eq!(t.row_at(0).unwrap().trimmed_text(), "TOP PID CPU");
    assert_eq!(t.row_at(2).unwrap().trimmed_text(), "    1234");

    // Leave alt screen -> main prompt & cursor restored!
    t.feed(b"\x1b[?1049l", 0, cfg);
    assert!(!t.alt_screen_active());
    assert_eq!(t.row_at(0).unwrap().trimmed_text(), "root@board:~# top");
    assert_eq!(t.cursor_pos(), (1, 0));
}

#[test]
fn decstbm_scroll_region_scrolls_only_inside_margins() {
    let mut t = Terminal::new(20, 5);
    let cfg = Config::default();
    t.feed(b"HEADER\r\nL1\r\nL2\r\nL3\r\nFOOTER", 0, cfg);
    // Set scroll margins rows 2..=4 (1-indexed) and write beyond row 4.
    t.feed(b"\x1b[2;4r\x1b[4;1H\r\nL4", 0, cfg);
    assert_eq!(t.row_at(0).unwrap().trimmed_text(), "HEADER");
    assert_eq!(t.row_at(1).unwrap().trimmed_text(), "L2");
    assert_eq!(t.row_at(2).unwrap().trimmed_text(), "L3");
    assert_eq!(t.row_at(3).unwrap().trimmed_text(), "L4");
    assert_eq!(t.row_at(4).unwrap().trimmed_text(), "FOOTER");
}

#[test]
fn split_escape_sequence_and_wide_chinese_across_packets() {
    let mut t = Terminal::new(20, 5);
    let cfg = Config::default();
    let s = "\x1b[38;2;255;128;0m你好世界\x1b[0m";
    // Feed 1 byte at a time to stress both ESC and UTF-8 cross-packet buffering.
    for b in s.as_bytes() {
        t.feed(&[*b], 0, cfg);
    }
    let row = t.row_at(0).unwrap();
    assert_eq!(row.trimmed_text(), "你好世界");
    assert_eq!(row.cells[0].ch, '你');
    assert_eq!(row.cells[0].width, 2);
    assert_eq!(row.cells[1].width, 0);
    assert_eq!(row.cells[0].attrs.fg, Color::Rgb(255, 128, 0));
    assert_eq!(t.cursor_pos(), (0, 8));
    assert_eq!(t.extract_text((0, 0), (0, 7)), "你好世界");
}

#[test]
fn stream_boundary_drops_pending_query_and_old_replies_but_keeps_text() {
    let mut term = Terminal::default();
    term.feed(b"hello\x1b[5n\x1b[", 0, Config::default());
    term.interrupt_input();
    term.feed(b"5n", 0, Config::default());
    assert!(term.take_responses().is_empty());
    assert!(term.dump_text().contains("hello5n"));
}

#[test]
fn dsr_cursor_query_emits_standard_cpr_response() {
    let mut t = Terminal::new(80, 24);
    let cfg = Config::default();
    t.feed(b"\x1b[999;999H\x1b[6n", 0, cfg);
    assert_eq!(t.take_responses(), vec![b"\x1b[24;80R".to_vec()]);
}

#[test]
fn key_encoder_handles_decckm_ctrl_and_paste_chunking() {
    let mut t = Terminal::new(80, 24);
    let cfg = Config::default();
    assert_eq!(
        t.encode_key(
            KeyInput { key: "up", key_char: None, ctrl: false, alt: false, shift: false },
            cfg,
            0
        ),
        Some(b"\x1b[A".to_vec())
    );
    t.feed(b"\x1b[?1h\x1b[?2004h", 0, cfg);
    assert_eq!(
        t.encode_key(
            KeyInput { key: "up", key_char: None, ctrl: false, alt: false, shift: false },
            cfg,
            0
        ),
        Some(b"\x1bOA".to_vec())
    );
    assert_eq!(
        t.encode_key(
            KeyInput { key: "c", key_char: Some("c"), ctrl: true, alt: false, shift: false },
            cfg,
            0
        ),
        Some(vec![0x03])
    );
    let paste = t.encode_paste("ls\r\npwd", cfg, 0);
    assert_eq!(paste, vec![b"\x1b[200~ls\r".to_vec(), b"pwd\x1b[201~".to_vec()]);
}

#[test]
fn dec_line_drawing_charset_renders_menuconfig_boxes() {
    let mut t = Terminal::new(20, 5);
    let cfg = Config::default();
    t.feed(b"\x1b(0lqqk\r\nx  x\r\nmqqj\x1b(B OK", 0, cfg);
    assert_eq!(t.row_at(0).unwrap().trimmed_text(), "┌──┐");
    assert_eq!(t.row_at(1).unwrap().trimmed_text(), "│  │");
    assert_eq!(t.row_at(2).unwrap().trimmed_text(), "└──┘ OK");
}

#[test]
fn sgr_colon_truecolor_rep_and_secondary_da() {
    let mut t = Terminal::new(30, 4);
    let cfg = Config::default();
    t.feed(b"\x1b[38:2::255:128:64m#\x1b[4b\x1b[0m\x1b[>c", 0, cfg);
    let row = t.row_at(0).unwrap();
    assert_eq!(row.trimmed_text(), "#####");
    assert_eq!(row.cells[0].attrs.fg, Color::Rgb(255, 128, 64));
    assert_eq!(row.cells[4].attrs.fg, Color::Rgb(255, 128, 64));
    assert_eq!(t.take_responses(), vec![b"\x1b[>0;10;1c".to_vec()]);
}

#[test]
fn sgr_mouse_reporting_and_scrollback_search() {
    let mut t = Terminal::new(40, 4);
    let cfg = Config::default();
    t.feed(b"\x1b[?1000h\x1b[?1006h", 0, cfg);
    assert!(t.mouse_reporting());
    assert_eq!(t.encode_mouse(0, 9, 2, true), Some(b"\x1b[<0;10;3M".to_vec()));
    assert_eq!(t.encode_mouse(0, 9, 2, false), Some(b"\x1b[<0;10;3m".to_vec()));
    t.feed(b"Boot OK\r\nWARN temp high\r\nerror bus off\r\nwarn again\r\n", 0, cfg);
    let hits = t.find_matches("warn", 100);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0], (1, 0, 3));
    assert_eq!(hits[1], (3, 0, 3));
}

#[test]
fn presets_configure_wire_semantics_without_resetting_clipboard_prefs() {
    let base = Config {
        copy_on_select: false,
        right_click_paste: false,
        paste_line_delay_ms: 25,
        ..Config::default()
    };
    let linux = Preset::LinuxUboot.apply(base);
    assert!(Preset::LinuxUboot.matches(linux));
    assert!(!linux.local_echo && !linux.implicit_cr_on_lf && !linux.enter_crlf && linux.backspace_del);
    assert!(!linux.copy_on_select && !linux.right_click_paste && linux.paste_line_delay_ms == 25);

    let rtos = Preset::RtosCli.apply(base);
    assert!(Preset::RtosCli.matches(rtos));
    assert!(!rtos.local_echo && rtos.implicit_cr_on_lf && rtos.enter_crlf && !rtos.backspace_del);

    let at = Preset::AtModem.apply(base);
    assert!(Preset::AtModem.matches(at));
    assert!(at.local_echo && at.implicit_cr_on_lf && at.enter_crlf && !at.backspace_del);

    let bare = Preset::BareMetal.apply(base);
    assert!(Preset::BareMetal.matches(bare));
    assert!(bare.local_echo && bare.implicit_cr_on_lf && bare.enter_crlf && bare.backspace_del);
}

#[test]
fn dump_text_includes_scrollback_wide_chars_and_trims_trailing_blanks() {
    let mut t = Terminal::new(20, MIN_ROWS);
    let cfg = Config::default();
    assert_eq!(t.dump_text(), "");
    t.feed(
        "line1   \r\n中文测试\r\nline3\r\nline4\r\nline5\r\nline6".as_bytes(),
        0,
        cfg,
    );
    assert_eq!(t.scrollback_len(), 1);
    assert_eq!(
        t.dump_text(),
        "line1\r\n中文测试\r\nline3\r\nline4\r\nline5\r\nline6"
    );
}

#[test]
fn ich_and_dch_preserve_adjacent_wide_chars_and_clear_orphaned_continuations() {
    let mut t = Terminal::new(20, MIN_ROWS);
    let cfg = Config::default();
    // Row 0: "中A文" -> cols 0..2 = '中', col 2 = 'A', cols 3..5 = '文'
    t.feed("中A文".as_bytes(), 0, cfg);
    // Move cursor to col 2 ('A') and delete 1 char (DCH) -> "中文" must stay intact!
    t.feed(b"\x1b[1;3H\x1b[1P", 0, cfg);
    let row0 = t.dump_text();
    assert_eq!(row0, "中文");

    // Insert 1 char at col 2 (left edge of '文') -> "中 文", neither wide char corrupted!
    t.feed(b"\x1b[1;3H\x1b[1@", 0, cfg);
    assert_eq!(t.dump_text(), "中 文");

    // Splitting inside a wide char at col 1 (continuation cell of '中') clears orphan cleanly.
    t.feed(b"\x1b[1;2H\x1b[1P", 0, cfg);
    let cells = &t.row_at(0).unwrap().cells;
    assert_ne!(cells[1].width, 0, "no orphaned continuation cell should remain");
}

#[test]
fn response_queue_caps_at_16_and_clears_on_reset() {
    let mut t = Terminal::new(40, MIN_ROWS);
    let cfg = Config::default();
    // Flood 40 DSR device-status queries (`CSI 5 n`).
    let flood = b"\x1b[5n".repeat(40);
    t.feed(&flood, 0, cfg);
    let replies = t.take_responses();
    assert_eq!(replies.len(), 16, "response queue must be capped at 16 entries");
    assert!(t.take_responses().is_empty());

    // RIS reset (`ESC c`) must drop pending unconsumed responses.
    t.feed(b"\x1b[5n\x1b[5n", 0, cfg);
    t.reset();
    assert!(t.take_responses().is_empty());
}

#[test]
fn cht_and_cbt_clamp_at_margins_with_huge_counts() {
    let mut t = Terminal::new(40, MIN_ROWS);
    let cfg = Config::default();
    t.feed(b"\x1b[999999I", 0, cfg);
    assert_eq!(t.cursor_pos(), (0, 39));
    t.feed(b"\x1b[999999Z", 0, cfg);
    assert_eq!(t.cursor_pos(), (0, 0));
}

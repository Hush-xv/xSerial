use super::*;

impl Terminal {
    /// Encodes an xterm mouse event (`button`: `0`=left, `1`=middle, `2`=right, `64`=wheel up, `65`=wheel down).
    /// `col` and `row` are 0-indexed viewport coordinates.
    pub fn encode_mouse(&self, button: u8, col: usize, row: usize, pressed: bool) -> Option<Vec<u8>> {
        if self.mouse_mode == 0 {
            return None;
        }
        let cx = col.saturating_add(1).min(999);
        let cy = row.saturating_add(1).min(999);
        if self.sgr_mouse {
            let suffix = if pressed { 'M' } else { 'm' };
            Some(format!("\x1b[<{button};{cx};{cy}{suffix}").into_bytes())
        } else {
            if !pressed && button < 64 {
                let cb = 3u8 + 32;
                let bx = (cx.min(223) as u8) + 32;
                let by = (cy.min(223) as u8) + 32;
                return Some(vec![0x1B, b'[', b'M', cb, bx, by]);
            }
            let cb = button.saturating_add(32);
            let bx = (cx.min(223) as u8) + 32;
            let by = (cy.min(223) as u8) + 32;
            Some(vec![0x1B, b'[', b'M', cb, bx, by])
        }
    }

    /// Encodes a GPUI-style keyboard event into VT100/xterm wire bytes.
    pub fn encode_key(&self, input: KeyInput<'_>, cfg: Config, codec: u8) -> Option<Vec<u8>> {
        let mod_code = xterm_modifier(input.shift, input.alt, input.ctrl);
        let arrow = |ch: char| -> Vec<u8> {
            if let Some(m) = mod_code {
                format!("\x1b[1;{m}{ch}").into_bytes()
            } else if self.decckm {
                vec![0x1B, b'O', ch as u8]
            } else {
                vec![0x1B, b'[', ch as u8]
            }
        };
        let tilde = |num: u8| -> Vec<u8> {
            if let Some(m) = mod_code {
                format!("\x1b[{num};{m}~").into_bytes()
            } else {
                format!("\x1b[{num}~").into_bytes()
            }
        };

        match input.key {
            "enter" => {
                let mut out = Vec::with_capacity(3);
                if input.alt {
                    out.push(0x1B);
                }
                out.extend_from_slice(cfg.enter_bytes());
                return Some(out);
            }
            "backspace" => {
                let mut out = Vec::with_capacity(2);
                if input.alt {
                    out.push(0x1B);
                }
                out.push(if input.ctrl { 0x08 } else { cfg.backspace_byte() });
                return Some(out);
            }
            "tab" => {
                return Some(if input.shift {
                    b"\x1b[Z".to_vec()
                } else {
                    vec![b'\t']
                });
            }
            "escape" => return Some(vec![0x1B]),
            "up" => return Some(arrow('A')),
            "down" => return Some(arrow('B')),
            "right" => return Some(arrow('C')),
            "left" => return Some(arrow('D')),
            "home" => return Some(arrow('H')),
            "end" => return Some(arrow('F')),
            "insert" => return Some(tilde(2)),
            "delete" => return Some(tilde(3)),
            "pageup" => return Some(tilde(5)),
            "pagedown" => return Some(tilde(6)),
            "f1" => return Some(fn_ss3('P', mod_code)),
            "f2" => return Some(fn_ss3('Q', mod_code)),
            "f3" => return Some(fn_ss3('R', mod_code)),
            "f4" => return Some(fn_ss3('S', mod_code)),
            "f5" => return Some(tilde(15)),
            "f6" => return Some(tilde(17)),
            "f7" => return Some(tilde(18)),
            "f8" => return Some(tilde(19)),
            "f9" => return Some(tilde(20)),
            "f10" => return Some(tilde(21)),
            "f11" => return Some(tilde(23)),
            "f12" => return Some(tilde(24)),
            _ => {}
        }

        if input.ctrl {
            let ctrl_byte = match input.key {
                "space" | "@" | "2" => Some(0x00),
                "[" => Some(0x1B),
                "\\" => Some(0x1C),
                "]" => Some(0x1D),
                "^" | "6" => Some(0x1E),
                "_" | "-" | "/" => Some(0x1F),
                k if k.len() == 1 => {
                    let b = k.as_bytes()[0].to_ascii_lowercase();
                    b.is_ascii_lowercase().then(|| b - b'a' + 1)
                }
                _ => None,
            };
            if let Some(b) = ctrl_byte {
                return Some(if input.alt { vec![0x1B, b] } else { vec![b] });
            }
        }

        if input.alt && !input.ctrl {
            if let Some(ch) = input.key_char.filter(|s| !s.is_empty()) {
                let mut out = vec![0x1B];
                out.extend_from_slice(&encode_text_bytes(ch, codec));
                return Some(out);
            }
            if input.key.len() == 1 {
                let mut b = input.key.as_bytes()[0];
                if input.shift {
                    b = b.to_ascii_uppercase();
                }
                return Some(vec![0x1B, b]);
            }
        }

        if !input.ctrl
            && let Some(text) = input.key_char.filter(|s| !s.is_empty())
        {
            return Some(encode_text_bytes(text, codec));
        }

        None
    }

    /// Encodes clipboard text for terminal paste, split into per-line chunks so
    /// callers can pace lines with `cfg.paste_line_delay_ms` to protect MCU UART FIFOs.
    pub fn encode_paste(&self, text: &str, cfg: Config, codec: u8) -> Vec<Vec<u8>> {
        if text.is_empty() {
            return Vec::new();
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let eol = cfg.enter_bytes();
        let mut chunks: Vec<Vec<u8>> = Vec::new();
        let parts: Vec<&str> = normalized.split('\n').collect();
        for (idx, part) in parts.iter().enumerate() {
            let mut line = encode_text_bytes(part, codec);
            if idx + 1 < parts.len() {
                line.extend_from_slice(eol);
            }
            if !line.is_empty() {
                chunks.push(line);
            }
        }
        if self.bracketed_paste && !chunks.is_empty() {
            let mut first = b"\x1b[200~".to_vec();
            first.extend_from_slice(&chunks[0]);
            chunks[0] = first;
            if let Some(last) = chunks.last_mut() {
                last.extend_from_slice(BRACKETED_PASTE_END);
            }
        }
        chunks
    }
}

#[derive(Clone, Copy, Debug)]
pub struct KeyInput<'a> {
    pub key: &'a str,
    pub key_char: Option<&'a str>,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

pub fn encode_text_bytes(text: &str, codec: u8) -> Vec<u8> {
    match codec {
        2 => encoding_rs::GBK.encode(text).0.into_owned(),
        1 => text
            .bytes()
            .filter(|b| b.is_ascii())
            .collect(),
        _ => text.as_bytes().to_vec(),
    }
}

fn xterm_modifier(shift: bool, alt: bool, ctrl: bool) -> Option<u8> {
    let bits = u8::from(shift) | (u8::from(alt) << 1) | (u8::from(ctrl) << 2);
    (bits != 0).then_some(bits + 1)
}

fn fn_ss3(ch: char, mod_code: Option<u8>) -> Vec<u8> {
    if let Some(m) = mod_code {
        format!("\x1b[1;{m}{ch}").into_bytes()
    } else {
        vec![0x1B, b'O', ch as u8]
    }
}

/// Fast East Asian Width helper (zero external crates).
pub fn char_display_width(c: char) -> u8 {
    let u = c as u32;
    if u < 0x20 || (0x7F..0xA0).contains(&u) {
        return 0;
    }
    if u < 0x0300 {
        return 1;
    }
    if matches!(
        u,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xFEFF
    ) {
        return 0;
    }
    if matches!(
        u,
        0x1100..=0x115F
            | 0x2329..=0x232A
            | 0x2E80..=0x303E
            | 0x3040..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    ) {
        2
    } else {
        1
    }
}

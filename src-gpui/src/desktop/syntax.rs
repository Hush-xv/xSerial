use super::*;
use std::ops::Range;

type Marks = Vec<(Range<usize>, HighlightStyle)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Bad,
    Tx,
    Good,
    Rx,
    Sub,
    Blue,
    Accent,
}

#[inline]
fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

#[inline]
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[inline]
fn is_word_before(text: &str, pos: usize) -> bool {
    if pos == 0 {
        return false;
    }
    let b = text.as_bytes()[pos - 1];
    if b < 0x80 {
        is_word_byte(b)
    } else {
        text[..pos].chars().next_back().is_some_and(is_word_char)
    }
}

#[inline]
fn is_word_after(text: &str, pos: usize) -> bool {
    let bytes = text.as_bytes();
    if pos >= bytes.len() {
        return false;
    }
    let b = bytes[pos];
    if b < 0x80 {
        is_word_byte(b)
    } else {
        text[pos..].chars().next().is_some_and(is_word_char)
    }
}

/// Scans `[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?\b` starting at `digit_start`,
/// backtracking through optional exponent and optional fraction to preserve
/// exact regex leftmost-longest semantics.
#[inline]
fn scan_number_end(text: &str, digit_start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut d_end = digit_start;
    while d_end < bytes.len() && bytes[d_end].is_ascii_digit() {
        d_end += 1;
    }
    let mut f_end = d_end;
    if f_end + 1 < bytes.len() && bytes[f_end] == b'.' && bytes[f_end + 1].is_ascii_digit() {
        f_end += 2;
        while f_end < bytes.len() && bytes[f_end].is_ascii_digit() {
            f_end += 1;
        }
    }
    let mut e_end = f_end;
    if e_end < bytes.len() && matches!(bytes[e_end], b'e' | b'E') {
        let mut p = e_end + 1;
        if p < bytes.len() && matches!(bytes[p], b'+' | b'-') {
            p += 1;
        }
        if p < bytes.len() && bytes[p].is_ascii_digit() {
            p += 1;
            while p < bytes.len() && bytes[p].is_ascii_digit() {
                p += 1;
            }
            e_end = p;
        }
    }
    if !is_word_after(text, e_end) {
        return Some(e_end);
    }
    if f_end != e_end && !is_word_after(text, f_end) {
        return Some(f_end);
    }
    if d_end != f_end && !is_word_after(text, d_end) {
        return Some(d_end);
    }
    None
}

#[inline]
fn classify_bracket_word(word: &[u8]) -> Option<TokenKind> {
    match word.len() {
        2 if word.eq_ignore_ascii_case(b"OK") => Some(TokenKind::Good),
        3 if word.eq_ignore_ascii_case(b"SYS") => Some(TokenKind::Sub),
        4 if word.eq_ignore_ascii_case(b"INFO") => Some(TokenKind::Blue),
        4 if word.eq_ignore_ascii_case(b"WARN") => Some(TokenKind::Tx),
        4 if word.eq_ignore_ascii_case(b"FAIL") => Some(TokenKind::Bad),
        5 if word.eq_ignore_ascii_case(b"ERROR") => Some(TokenKind::Bad),
        5 if word.eq_ignore_ascii_case(b"DEBUG") => Some(TokenKind::Rx),
        7 if word.eq_ignore_ascii_case(b"SUCCESS") => Some(TokenKind::Good),
        _ => None,
    }
}

#[inline]
fn classify_bare_word(word: &[u8]) -> Option<TokenKind> {
    match word.len() {
        2 if word.eq_ignore_ascii_case(b"OK") => Some(TokenKind::Good),
        4 if word.eq_ignore_ascii_case(b"FAIL") => Some(TokenKind::Bad),
        4 if word.eq_ignore_ascii_case(b"WARN") => Some(TokenKind::Tx),
        5 if word.eq_ignore_ascii_case(b"ERROR") => Some(TokenKind::Bad),
        6 if word.eq_ignore_ascii_case(b"ENABLE") => Some(TokenKind::Good),
        7 if word.eq_ignore_ascii_case(b"WARNING") => Some(TokenKind::Tx),
        7 if word.eq_ignore_ascii_case(b"DISABLE") => Some(TokenKind::Tx),
        7 if word.eq_ignore_ascii_case(b"SUCCESS") => Some(TokenKind::Good),
        _ => None,
    }
}

/// Zero-allocation byte lexer equivalent to the original syntax highlight regex:
/// `(?ix)\[(?:INFO|DEBUG|SYS|WARN|ERROR|OK|FAIL|SUCCESS)\]|\b(?:ERROR|FAIL|WARN|WARNING|OK|SUCCESS|ENABLE|DISABLE)\b|-?0x[0-9a-f]+\b|-?(?:\b[0-9]+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?)\b`
fn next_token(text: &str, start: usize) -> Option<(Range<usize>, TokenKind)> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = start;
    while i < len {
        let b = bytes[i];
        match b {
            b'[' => {
                let limit = (i + 9).min(len);
                let mut j = i + 1;
                while j < limit && bytes[j] != b']' {
                    j += 1;
                }
                if j < limit
                    && bytes[j] == b']'
                    && let Some(kind) = classify_bracket_word(&bytes[i + 1..j])
                {
                    return Some((i..j + 1, kind));
                }
            }
            b'-' => {
                if i + 3 < len
                    && bytes[i + 1] == b'0'
                    && matches!(bytes[i + 2], b'x' | b'X')
                    && bytes[i + 3].is_ascii_hexdigit()
                {
                    let mut j = i + 4;
                    while j < len && bytes[j].is_ascii_hexdigit() {
                        j += 1;
                    }
                    if !is_word_after(text, j) {
                        return Some((i..j, TokenKind::Tx));
                    }
                }
                if i + 1 < len
                    && bytes[i + 1].is_ascii_digit()
                    && let Some(end) = scan_number_end(text, i + 1)
                {
                    return Some((i..end, TokenKind::Tx));
                }
            }
            b'0' if i + 2 < len
                && matches!(bytes[i + 1], b'x' | b'X')
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                let mut j = i + 3;
                while j < len && bytes[j].is_ascii_hexdigit() {
                    j += 1;
                }
                if !is_word_after(text, j) {
                    return Some((i..j, TokenKind::Rx));
                }
            }
            b'0'..=b'9' => {
                if !is_word_before(text, i)
                    && let Some(end) = scan_number_end(text, i)
                {
                    return Some((i..end, TokenKind::Accent));
                }
            }
            b'A'..=b'Z' | b'a'..=b'z'
                if matches!(
                    b.to_ascii_uppercase(),
                    b'E' | b'F' | b'W' | b'O' | b'S' | b'D'
                ) && !is_word_before(text, i) =>
            {
                let max_end = (i + 8).min(len);
                let mut j = i + 1;
                while j < max_end && bytes[j].is_ascii_alphabetic() {
                    j += 1;
                }
                if !is_word_after(text, j)
                    && let Some(kind) = classify_bare_word(&bytes[i..j])
                {
                    return Some((i..j, kind));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

// Search and user-defined rules take priority over syntax colours.
pub(super) fn paint(
    text: &str,
    p: Palette,
    custom: &[(String, usize)],
    runs: ansi::Runs,
    auto: bool,
    marks: &mut Marks,
) {
    for (key, index) in custom.iter().rev() {
        let color =
            ui::settings::swatch_color(*index, rgb(ui::settings::defaults(p.dark)[*index]).into());
        for (start, _) in text.match_indices(key).take(128) {
            let end = start + key.len();
            if marks.iter().all(|(r, _)| r.end <= start || r.start >= end) {
                marks.push((
                    start..end,
                    HighlightStyle {
                        color: Some(color),
                        ..Default::default()
                    },
                ));
            }
        }
    }
    marks.sort_by_key(|m| m.0.start);
    if !runs.is_empty() {
        let priority = marks.len();
        let mut next = 0;
        for (mut r, colors) in runs {
            if !text.is_char_boundary(r.start) || !text.is_char_boundary(r.end) {
                continue;
            }
            let style = log_style(p, colors);
            while next < priority && marks[next].0.end <= r.start {
                next += 1;
            }
            for i in next..priority {
                let hit = marks[i].0.clone();
                if hit.start >= r.end {
                    break;
                }
                if r.start < hit.start {
                    marks.push((r.start..hit.start, style));
                }
                r.start = r.start.max(hit.end);
                if r.is_empty() {
                    break;
                }
            }
            if !r.is_empty() {
                marks.push((r, style));
            }
        }
        marks.sort_by_key(|m| m.0.start);
    }
    if !auto {
        return;
    }
    let priority = marks.len();
    let mut next = 0;
    let mut cursor = 0;
    let mut count = 0usize;
    while count < 512
        && let Some((range, kind)) = next_token(text, cursor)
    {
        cursor = range.end;
        count += 1;
        while next < priority && marks[next].0.end <= range.start {
            next += 1;
        }
        if next < priority && marks[next].0.start < range.end {
            continue;
        }
        let color = match kind {
            TokenKind::Bad => p.bad,
            TokenKind::Tx => p.tx,
            TokenKind::Good => p.good,
            TokenKind::Rx => p.rx,
            TokenKind::Sub => p.sub,
            TokenKind::Blue => p.blue,
            TokenKind::Accent => p.accent,
        };
        marks.push((
            range,
            HighlightStyle {
                color: Some(color),
                ..Default::default()
            },
        ));
    }
    if priority != 0 {
        marks.sort_by_key(|m| m.0.start);
    }
}

// Preserve explicit RGB unless the foreground would disappear against its background.
fn log_style(p: Palette, colors: ansi::Colors) -> HighlightStyle {
    fn luminance(ink: Hsla) -> f32 {
        let c = Rgba::from(ink);
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }
    let convert = |v| Hsla::from(rgb(v));
    let background_color = colors.bg.map(convert);
    let bg = luminance(background_color.unwrap_or(p.bg));
    let mut ink = colors.fg.map_or(p.ink, convert);
    for _ in 0..10 {
        let fg = luminance(ink);
        if (fg.max(bg) + 0.05) >= 4.5 * (fg.min(bg) + 0.05) {
            break;
        }
        ink.l = (ink.l + if bg < 0.179 { 0.1 } else { -0.1 }).clamp(0., 1.);
    }
    HighlightStyle {
        color: Some(ink),
        background_color,
        ..Default::default()
    }
}

// Keep the unselected ends of a long ANSI run.
pub(crate) fn select(marks: &mut Marks, range: Range<usize>, style: HighlightStyle) {
    if range.is_empty() {
        return;
    }
    let mut right = None;
    marks.retain_mut(|(r, old)| {
        if r.end <= range.start || r.start >= range.end {
            return true;
        }
        if r.end > range.end {
            right = Some((range.end..r.end, *old));
        }
        r.end = range.start;
        r.start < r.end
    });
    marks.extend(right);
    marks.push((range, style));
    marks.sort_by_key(|m| m.0.start);
}

#[cfg(test)]
mod tests {
    use super::{TokenKind, next_token};
    use std::ops::Range;

    fn reference_tokens(text: &str) -> Vec<(Range<usize>, TokenKind)> {
        let re = regex::Regex::new(
            r"(?ix)\[(?:INFO|DEBUG|SYS|WARN|ERROR|OK|FAIL|SUCCESS)\]|\b(?:ERROR|FAIL|WARN|WARNING|OK|SUCCESS|ENABLE|DISABLE)\b|-?0x[0-9a-f]+\b|-?(?:\b[0-9]+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?)\b",
        )
        .unwrap();
        re.find_iter(text)
            .take(512)
            .map(|m| {
                let word = m.as_str().trim_matches(['[', ']']);
                let kind = if word.starts_with('-') {
                    TokenKind::Tx
                } else if word.starts_with("0x") || word.starts_with("0X") {
                    TokenKind::Rx
                } else if word.as_bytes()[0].is_ascii_digit() {
                    TokenKind::Accent
                } else {
                    match word.to_ascii_uppercase().as_str() {
                        "ERROR" | "FAIL" => TokenKind::Bad,
                        "WARN" | "WARNING" | "DISABLE" => TokenKind::Tx,
                        "SUCCESS" | "OK" | "ENABLE" => TokenKind::Good,
                        "DEBUG" => TokenKind::Rx,
                        "SYS" => TokenKind::Sub,
                        _ => TokenKind::Blue,
                    }
                };
                (m.range(), kind)
            })
            .collect()
    }

    fn fast_tokens(text: &str) -> Vec<(Range<usize>, TokenKind)> {
        let mut out = Vec::new();
        let mut cursor = 0;
        while out.len() < 512
            && let Some(tok) = next_token(text, cursor)
        {
            cursor = tok.0.end;
            out.push(tok);
        }
        out
    }

    #[test]
    fn byte_lexer_matches_reference_regex_exactly() {
        let samples = [
            "[INFO] boot ok, vdd=3.30V temp=-12.5e-2 addr=0x2000_0000 reg=-0xFF",
            "[DEBUG] [SYS] [WARN] [ERROR] [OK] [FAIL] [SUCCESS] [WARNING] [UNKNOWN]",
            "error fail warn warning ok success enable disable info debug sys",
            "ERROR_CODE FAILED WARNINGS OKAY ENABLED DISABLED",
            "abc0x12 -0x12g 0x12g 0x12.5 0x -0x 10x12 foo0x1aB",
            "1.2.3 1.2abc 1.2e+x 1.2e3x 1e2x 1e- -1e-2 1e2-3 1-2 --123 a-123",
            "温度123度 电压=3.3V 错误ERROR 告警[WARN] 状态:OK 偏移-42",
            "[info]x [ok]123 -0XdeadBEEF +456 0 0.0 99e+10 1E-5",
            "",
        ];
        for sample in samples {
            assert_eq!(
                fast_tokens(sample),
                reference_tokens(sample),
                "mismatch on sample: {sample:?}"
            );
        }
    }
}

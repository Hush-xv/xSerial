//! Selection lives in source byte space. Rows can disappear without changing it.
use std::ops::Range;

pub fn preview(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes)
        && !bytes.contains(&0)
    {
        return s.to_owned();
    }
    // Binary fallback preserves exactly one column per byte, including NUL.
    bytes
        .iter()
        .map(|&b| {
            if (32..=126).contains(&b) {
                b as char
            } else {
                '.'
            }
        })
        .collect()
}

#[derive(Default, Clone, Debug)]
pub struct Anchor {
    pub origin: usize,
    pub end: usize,
    pub dragging: bool,
}
impl Anchor {
    pub fn start(&mut self, at: usize, extend: bool) {
        if !extend {
            self.origin = at;
        }
        self.end = at;
        self.dragging = true;
    }
    pub fn range(&self) -> Range<usize> {
        self.origin.min(self.end)..self.origin.max(self.end)
    }
    pub fn all(&mut self, end: usize) {
        *self = Self {
            origin: 0,
            end,
            dragging: false,
        };
    }
    pub fn project(&self, row: Range<usize>, hex: bool) -> Option<Range<usize>> {
        let r = self.range();
        let start = r.start.max(row.start);
        let end = r.end.min(row.end);
        if start >= end {
            return None;
        }
        let (lo, hi) = (start - row.start, end - row.start);
        Some(if hex {
            12 + lo * 3..12 + hi * 3 - 1
        } else {
            lo..hi
        })
    }
}
pub fn hex_hit(index: usize) -> usize {
    (index.saturating_sub(12) + 1) / 3
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binary_offsets() {
        assert_eq!(preview(b"A\0\xFFB"), "A..B");
        assert_eq!(preview("串口".as_bytes()), "串口");
    }
    #[test]
    fn reverse_and_hex() {
        let mut a = Anchor::default();
        a.start(18, false);
        a.end = 15;
        assert_eq!(a.project(0..16, true), Some(57..59));
        assert_eq!(a.project(16..32, true), Some(12..17));
        assert_eq!(a.project(32..48, true), None);
        for i in 0..=16 {
            assert_eq!(hex_hit(12 + 3 * i), i)
        }
        a.start(100, true);
        assert_eq!(a.range(), 18..100);
        a.all(100);
        assert_eq!(a.project(99..180, false), Some(0..1));
    }
}

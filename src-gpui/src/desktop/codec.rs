//! Keep selections and HEX in wire coordinates. Map decoded text and hidden SGR sequences back to raw bytes.
use super::selection;
pub(crate) fn decode(data: &[u8], codec: u8) -> String {
    match codec {
        3 => Map::display(data, codec).0,
        1 => data
            .iter()
            .map(|&b| {
                if b.is_ascii() && b != 0 {
                    char::from(b)
                } else {
                    '.'
                }
            })
            .collect(),
        2 => encoding_rs::GBK
            .decode_without_bom_handling(data)
            .0
            .replace('\0', "."),
        _ => selection::preview(data),
    }
}
#[derive(Default)]
pub(crate) struct Map(Vec<(usize, usize)>, Vec<Gap>);

struct Gap {
    raw: std::ops::Range<usize>,
    visible: usize,
}

pub(crate) fn strip<'a>(
    data: &'a [u8],
    index: Option<&super::ansi::Index>,
    start: usize,
) -> std::borrow::Cow<'a, [u8]> {
    compact(data, index, start).0
}

pub(super) fn compact<'a>(
    data: &'a [u8],
    index: Option<&super::ansi::Index>,
    start: usize,
) -> (std::borrow::Cow<'a, [u8]>, Map) {
    let hidden = index.map_or_else(Vec::new, |i| i.hidden(start, data.len()));
    if hidden.is_empty() {
        return (data.into(), Map::default());
    }
    let mut bytes = Vec::with_capacity(data.len());
    let mut gaps = Vec::with_capacity(hidden.len());
    let mut pos = 0;
    for raw in hidden {
        bytes.extend_from_slice(&data[pos..raw.start]);
        pos = raw.end;
        gaps.push(Gap {
            raw,
            visible: bytes.len(),
        });
    }
    bytes.extend_from_slice(&data[pos..]);
    (bytes.into(), Map(Vec::new(), gaps))
}
impl Map {
    pub(crate) fn log(
        data: &[u8],
        codec: u8,
        show: bool,
        index: Option<&super::ansi::Index>,
        start: usize,
        render: bool,
    ) -> (String, Self) {
        let (bytes, gaps) = compact(data, index, start);
        let (text, mut map) = if render {
            Self::render(&bytes, codec, show)
        } else {
            Self::display(&bytes, codec)
        };
        map.1 = gaps.1;
        (text, map)
    }
    pub(crate) fn render(data: &[u8], codec: u8, show: bool) -> (String, Self) {
        if codec == 3 {
            return Self::display(data, codec);
        }
        if !data
            .iter()
            .any(|c| matches!(c, 10 | 13) || show && c.is_ascii_control())
        {
            return Self::display(data, codec);
        }
        let mut table = vec![(0, 0)];
        let mut out = String::new();
        let mut start = 0;
        for (i, &c) in data.iter().enumerate() {
            if !matches!(c, 10 | 13) && !(show && c.is_ascii_control()) {
                continue;
            }
            let (chunk, map) = Self::display(&data[start..i], codec);
            let base = out.len();
            for n in 1..=i - start {
                table.push((start + n, base + map.shown(n)))
            }
            out.push_str(&chunk);
            out.push(if !show {
                ' '
            } else if c == 127 {
                '␡'
            } else {
                char::from_u32(0x2400 + c as u32).unwrap()
            });
            start = i + 1;
            table.push((start, out.len()));
        }
        let (tail, map) = Self::display(&data[start..], codec);
        let base = out.len();
        for n in 1..=data.len() - start {
            table.push((start + n, base + map.shown(n)))
        }
        out.push_str(&tail);
        (out, Self(table, Vec::new()))
    }
    pub(crate) fn display(data: &[u8], codec: u8) -> (String, Self) {
        if codec == 3 {
            use std::fmt::Write;
            let mut table = vec![(0, 0)];
            let mut text = String::with_capacity(data.len());
            for (i, &b) in data.iter().enumerate() {
                if b.is_ascii_graphic() || b == 32 {
                    text.push(b as char);
                } else {
                    let _ = write!(text, "<{b:02X}>");
                }
                table.push((i + 1, text.len()));
            }
            return (text, Self(table, Vec::new()));
        }
        if codec != 2 || data.is_ascii() {
            return (decode(data, codec), Self::default());
        }
        let mut table = vec![(0, 0)];
        let mut text = String::with_capacity(data.len());
        let mut i = 0;
        while i < data.len() {
            let b = data[i];
            if b < 128 {
                text.push(if b == 0 { '.' } else { char::from(b) });
                i += 1
            } else {
                let n = unit(&data[i..]);
                text.push_str(
                    &encoding_rs::GBK
                        .decode_without_bom_handling(&data[i..i + n])
                        .0,
                );
                i += n
            }
            table.push((i, text.len()))
        }
        (text, Self(table, Vec::new()))
    }
    pub(crate) fn raw(&self, i: usize) -> usize {
        let at = self.decoded_raw(i);
        self.expand(at, false)
    }
    fn expand(&self, at: usize, end: bool) -> usize {
        let n = self
            .1
            .partition_point(|gap| gap.visible < at || (!end && gap.visible == at));
        if n == 0 {
            at
        } else {
            let gap = &self.1[n - 1];
            gap.raw.end + (at - gap.visible)
        }
    }
    fn decoded_raw(&self, i: usize) -> usize {
        if self.0.is_empty() {
            i
        } else {
            self.0[self.0.partition_point(|&(_, t)| t <= i) - 1].0
        }
    }
    pub(crate) fn raw_end(&self, i: usize) -> usize {
        let at = self
            .0
            .get(self.0.partition_point(|&(_, t)| t < i))
            .map_or_else(|| self.decoded_raw(i), |x| x.0);
        self.expand(at, true)
    }
    pub(crate) fn shown(&self, i: usize) -> usize {
        let n = self.1.partition_point(|gap| gap.raw.start <= i);
        let i = if n == 0 {
            i
        } else {
            let gap = &self.1[n - 1];
            gap.visible + i.saturating_sub(gap.raw.end)
        };
        if self.0.is_empty() {
            i
        } else {
            self.0[self.0.partition_point(|&(r, _)| r <= i) - 1].1
        }
    }
}
fn unit(data: &[u8]) -> usize {
    if (0x81..=0xfe).contains(&data[0]) && data.len() >= 2 {
        if data.len() >= 4
            && data[1].is_ascii_digit()
            && (0x81..=0xfe).contains(&data[2])
            && data[3].is_ascii_digit()
        {
            return 4;
        }
        if (0x40..=0xfe).contains(&data[1]) && data[1] != 127 {
            return 2;
        }
    }
    1
}
pub(crate) fn gbk_floor(data: &[u8], col: usize) -> usize {
    let mut i = 0;
    while i < col && i < data.len() {
        let next = i + unit(&data[i..]);
        if next > col {
            break;
        }
        i = next;
    }
    i
}
pub(super) fn boundary(data: &[u8], codec: u8) -> usize {
    if codec == 2 {
        let mut i = 0;
        while i < data.len() {
            let rem = data.len() - i;
            let b0 = data[i];
            if (0x81..=0xfe).contains(&b0) {
                if rem == 1 {
                    return i;
                }
                let b1 = data[i + 1];
                if (0x30..=0x39).contains(&b1) {
                    // GB18030 4-byte sequence: [0x81..=0xFE, 0x30..=0x39, 0x81..=0xFE, 0x30..=0x39]
                    if rem == 2 {
                        return i;
                    }
                    if rem == 3 && (0x81..=0xfe).contains(&data[i + 2]) {
                        return i;
                    }
                }
            }
            i += unit(&data[i..]);
        }
    } else if codec == 0 && !data.is_empty() {
        // O(1): inspect only the trailing <= 3 bytes so earlier line noise never
        // splits a valid trailing multi-byte UTF-8 character across chunk boundaries.
        let tail = data.len().saturating_sub(3);
        for i in (tail..data.len()).rev() {
            let b = data[i];
            if b & 0x80 == 0 {
                break;
            }
            if b & 0xc0 == 0x80 {
                continue;
            }
            let expected = if (0xc2..=0xdf).contains(&b) {
                2
            } else if (0xe0..=0xef).contains(&b) {
                3
            } else if (0xf0..=0xf4).contains(&b) {
                4
            } else {
                break;
            };
            let available = data.len() - i;
            if available < expected {
                let valid_prefix = match (b, data.get(i + 1).copied()) {
                    (0xe0, Some(b1)) => (0xa0..=0xbf).contains(&b1),
                    (0xed, Some(b1)) => (0x80..=0x9f).contains(&b1),
                    (0xf0, Some(b1)) => (0x90..=0xbf).contains(&b1),
                    (0xf4, Some(b1)) => (0x80..=0x8f).contains(&b1),
                    (_, Some(b1)) => b1 & 0xc0 == 0x80,
                    (_, None) => true,
                } && data[i + 1..].iter().all(|c| c & 0xc0 == 0x80);
                if valid_prefix {
                    return i;
                }
            }
            break;
        }
    }
    data.len()
}

#[cfg(test)]
mod tests {
    use super::boundary;

    #[test]
    fn p0_4_utf8_noise_resilient_and_gb18030_four_byte_boundaries() {
        // UTF-8 with earlier noise 0xFF and trailing split 3-byte Chinese "中" (E4 B8 AD).
        let noisy_utf8 = [0xFF, b'A', b'B', 0xE4, 0xB8];
        assert_eq!(boundary(&noisy_utf8, 0), 3);

        // Complete UTF-8 with earlier noise must NOT hold back anything.
        let complete_utf8 = [0xFF, b'A', 0xE4, 0xB8, 0xAD];
        assert_eq!(boundary(&complete_utf8, 0), complete_utf8.len());

        // GB18030 incomplete 1-, 2-, and 3-byte prefixes of 4-byte sequence [0x81, '0', 0x81, '0'].
        assert_eq!(boundary(&[b'A', 0x81], 2), 1);
        assert_eq!(boundary(&[b'A', 0x81, b'0'], 2), 1);
        assert_eq!(boundary(&[b'A', 0x81, b'0', 0x81], 2), 1);
        assert_eq!(boundary(&[b'A', 0x81, b'0', 0x81, b'0'], 2), 5);
    }
}

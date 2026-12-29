//! Incremental RX decoding. Offsets refer to wire bytes, never to projected text.
use super::{Batch, Hit, INVALID, Mapping, Sample, Series};
use crate::WIDE;

#[derive(Clone, Copy)]
struct Number {
    offset: usize,
    size: usize,
    big: bool,
    kind: u8,
    shift: u32,
    bits: u32,
}
fn unsigned(s: &str) -> Result<usize, String> {
    s.parse::<usize>()
        .ok()
        .filter(|n| *n <= WIDE)
        .ok_or_else(|| "偏移或长度应为 0–8192".into())
}
impl Number {
    fn parse(offset: &str, format: &str) -> Result<Self, String> {
        let offset = unsigned(offset)?;
        let mut parts = format.split('.');
        let ty = parts.next().unwrap_or_default();
        let big = ty.ends_with("be");
        let core = ty
            .strip_suffix("le")
            .or_else(|| ty.strip_suffix("be"))
            .unwrap_or(ty);
        let kind = core.as_bytes().first().copied().unwrap_or(0);
        let size = match core {
            "u8" | "i8" => 1,
            "u16" | "i16" => 2,
            "u32" | "i32" | "f32" => 4,
            "u64" | "i64" | "f64" => 8,
            _ => return Err("类型示例 u8、i16le、u32be、f32le、u8.2.3".into()),
        };
        if offset + size > WIDE {
            return Err("字段末尾超过 8192 B".into());
        }
        let width = size as u32 * 8;
        let (shift, bits) = match (parts.next(), parts.next(), parts.next()) {
            (None, None, None) => (0, width),
            (Some(s), Some(n), None) if kind != b'f' => (unsigned(s)? as u32, unsigned(n)? as u32),
            _ => return Err("位域应为 整数类型.起始位.位数".into()),
        };
        if bits == 0 || shift + bits > width {
            return Err("位域越界".into());
        }
        Ok(Self {
            offset,
            size,
            big,
            kind,
            shift,
            bits,
        })
    }
    fn end(self) -> usize {
        self.offset + self.size
    }
    fn read(self, frame: &[u8]) -> f64 {
        let mut buf = [0u8; 8];
        buf[..self.size].copy_from_slice(&frame[self.offset..self.end()]);
        if self.big {
            buf[..self.size].reverse()
        }
        let raw = u64::from_le_bytes(buf);
        let pad = 64 - self.bits;
        let v = (raw >> self.shift) << pad;
        match self.kind {
            b'f' if self.size == 4 => f32::from_bits(raw as u32) as f64,
            b'f' => f64::from_bits(raw),
            b'i' => ((v as i64) >> pad) as f64,
            _ => (v >> pad) as f64,
        }
    }
}
enum Length {
    Fixed(usize),
    Variable(Number, i32),
}
pub type Checksum = fn(&[u8], usize, bool) -> Vec<u8>;
/// A single wire frame, independent of the live stream's carry buffer.
pub struct Inspection {
    pub len: usize,
    pub trailer: usize,
    pub expected: Vec<u8>,
    pub valid: bool,
    pub values: Vec<(std::ops::Range<usize>, f64)>,
}
pub struct Decoder {
    head: Vec<u8>,
    length: Length,
    min: usize,
    check: usize,
    big: bool,
    skip: usize,
    trailer: usize,
    checksum: Checksum,
    fields: Vec<Number>,
    tail: Vec<u8>,
    positions: Vec<u64>,
    pub stats: Stats,
}
#[derive(Clone, Default)]
pub struct Stats {
    pub good: u64,
    pub bad_sum: u64,
    pub bad_len: u64,
    pub noise: u64,
    pub buffered: usize,
    pub last: Vec<u8>,
    pub last_len: usize,
    pub valid: bool,
}
impl Decoder {
    pub fn parse(
        head: Vec<u8>,
        length: &str,
        fields: &str,
        check: usize,
        big: bool,
        skip: usize,
        checksum: Checksum,
    ) -> Result<(Self, Vec<Mapping>), String> {
        if !(1..=32).contains(&head.len()) {
            return Err("帧头需要 1–32 字节".into());
        }
        let trailer = match check {
            0 => 0,
            1 => 2,
            2 => 4,
            3 | 4 => 1,
            _ => return Err("校验方式无效".into()),
        };
        if skip >= WIDE || check == 0 && skip != 0 {
            return Err("请核对校验起点".into());
        }
        let mut min = head.len().max(skip + 1);
        let length = match length.split_whitespace().collect::<Vec<_>>().as_slice() {
            [fixed] => Length::Fixed(unsigned(fixed)?),
            [at, ty, add] => {
                let f = Number::parse(at, ty)?;
                if f.kind != b'u' || f.size > 4 || f.offset < head.len() {
                    return Err("长度字段应在帧头后，使用 u8、u16 或 u32".into());
                }
                min = min.max(f.end());
                let add = add
                    .parse::<i32>()
                    .ok()
                    .filter(|n| n.unsigned_abs() <= WIDE as u32)
                    .ok_or("长度修正值超出 ±8192")?;
                Length::Variable(f, add)
            }
            _ => return Err("填写总帧长，或 偏移 类型 修正值".into()),
        };
        let mut maps: Vec<Mapping> = vec![];
        let mut spec = vec![];
        for (line, text) in fields.lines().enumerate() {
            if text.trim().is_empty() {
                continue;
            }
            let tokens = text.split_whitespace().collect::<Vec<_>>();
            if !(3..=5).contains(&tokens.len()) {
                return Err(format!("第 {} 行需 名称 偏移 类型 [倍率] [单位]", line + 1));
            }
            let name = tokens[0];
            if maps.len() >= 16 || name.chars().count() > 24 || maps.iter().any(|m| m.name == name)
            {
                return Err("最多 16 个字段，名称不得重复或超过 24 字".into());
            }
            let field = Number::parse(tokens[1], tokens[2]).map_err(|e| format!("{name} · {e}"))?;
            let scale = tokens
                .get(3)
                .unwrap_or(&"1")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v != 0.)
                .ok_or("倍率应为非零有限数")?;
            let unit = *tokens.get(4).unwrap_or(&"");
            if unit.chars().count() > 12 {
                return Err("单位最多 12 字".into());
            }
            min = min.max(field.end());
            maps.push(Mapping {
                id: 0,
                name: name.into(),
                unit: unit.into(),
                scale,
                group: format!("{} {}", tokens[1], tokens[2]),
            });
            spec.push(field)
        }
        min += trailer;
        if maps.is_empty() || min > WIDE || matches!(length,Length::Fixed(v) if v<min) {
            return Err("需至少一个字段，帧长须容纳字段和校验".into());
        }
        Ok((
            Self {
                head,
                length,
                min,
                check,
                big,
                skip,
                trailer,
                checksum,
                fields: spec,
                tail: vec![],
                positions: vec![],
                stats: Stats::default(),
            },
            maps,
        ))
    }
    fn frame_len(&self, buf: &[u8]) -> Option<i64> {
        match self.length {
            Length::Fixed(n) => Some(n as i64),
            Length::Variable(f, add) => {
                (buf.len() >= f.end()).then(|| f.read(buf) as i64 + add as i64)
            }
        }
    }
    pub fn inspect(&self, bytes: &[u8]) -> Result<Inspection, String> {
        if !bytes.starts_with(&self.head) {
            return Err("帧头不匹配".into());
        }
        let n = self.frame_len(bytes).ok_or("长度字段不完整")?;
        if !(self.min as i64..=WIDE as i64).contains(&n) {
            return Err(format!("无效帧长 {n}"));
        }
        let len = n as usize;
        let frame = bytes
            .get(..len)
            .ok_or_else(|| format!("帧不完整 · 需要 {len} B"))?;
        let trailer = len - self.trailer;
        let expected = if self.trailer > 0 {
            (self.checksum)(&frame[self.skip..trailer], self.check, self.big)
        } else {
            vec![]
        };
        Ok(Inspection {
            len,
            trailer,
            valid: expected == frame[trailer..],
            expected,
            values: self
                .fields
                .iter()
                .map(|f| (f.offset..f.end(), f.read(frame)))
                .collect(),
        })
    }
    pub(super) fn clear(&mut self) {
        self.tail.clear();
        self.positions.clear();
        self.stats.buffered = 0;
    }
    pub(super) fn remove(&mut self, i: usize) {
        self.fields.remove(i);
    }
    pub(super) fn feed(
        &mut self,
        b: Batch,
        bytes: &[u8],
        origin: u64,
        segment: usize,
        channels: &mut [(Mapping, Series)],
    ) {
        for (i, chunk) in bytes.chunks(WIDE).enumerate() {
            let base = origin + (i * WIDE) as u64;
            self.tail.extend_from_slice(chunk);
            self.positions.extend(base..base + chunk.len() as u64);
            let mut pos = 0;
            let mut gap = false;
            while pos < self.tail.len() {
                let buf = &self.tail[pos..];
                if !buf.starts_with(&self.head) {
                    if buf.len() < self.head.len() && self.head.starts_with(buf) {
                        break;
                    }
                    pos += 1;
                    self.stats.noise += 1;
                    gap = true;
                    continue;
                }
                let Some(n) = self.frame_len(buf) else {
                    break;
                };
                if !(self.min as i64..=WIDE as i64).contains(&n) {
                    self.stats.bad_len += 1;
                    pos += 1;
                    gap = true;
                    continue;
                }
                let n = n as usize;
                if buf.len() < n {
                    break;
                }
                let end = n - self.trailer;
                self.stats.last.clear();
                self.stats.last.extend_from_slice(&buf[..n.min(64)]);
                self.stats.last_len = n;
                if self.trailer > 0
                    && (self.checksum)(&buf[self.skip..end], self.check, self.big) != buf[end..n]
                {
                    self.stats.bad_sum += 1;
                    self.stats.valid = false;
                    pos += 1;
                    gap = true;
                    continue;
                }
                self.stats.good += 1;
                self.stats.valid = true;
                for (field, (map, s)) in self.fields.iter().zip(channels.iter_mut()) {
                    let value = field.read(buf) * map.scale;
                    let last = pos + field.end() - 1;
                    let document_end = self.positions[last] + 1;
                    if gap {
                        s.pending |= INVALID
                    }
                    // Interleaved TX invalidates the contiguous highlight, not the RX value.
                    let split_source = document_end - self.positions[pos + field.offset] != field.size as u64;
                    if !value.is_finite() {
                        s.invalid += 1;
                        s.pending |= INVALID;
                        continue;
                    }
                    let end = b.start + (i * WIDE + chunk.len()) as u64
                        - (self.tail.len() - last - 1) as u64;
                    s.push(Sample {
                        document_end,
                        split_source,
                        record: self.positions[pos],
                        len: field.size,
                        value,
                        gap: false,
                        reasons: 0,
                        segment,
                        hit: Hit {
                            time: b.at,
                            ms: b.ms,
                            end,
                            tx: false,
                            delta: None,
                            same: false,
                        },
                    })
                }
                gap = false;
                pos += n;
            }
            if gap {
                for (_, s) in channels.iter_mut() {
                    s.pending |= INVALID
                }
            }
            self.tail.drain(..pos);
            self.positions.drain(..pos);
            self.stats.buffered = self.tail.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numeric::Extractor;
    use std::time::Instant;
    fn sum(b: &[u8], _: usize, _: bool) -> Vec<u8> {
        vec![b.iter().fold(0u8, |a, b| a.wrapping_add(*b))]
    }
    fn frame() -> Vec<u8> {
        let mut f = vec![
            0xaa, 0x55, 9, 0x88, 0x13, 0xff, 0xfe, 0x3f, 0x80, 0, 0, 0x1c,
        ];
        f.extend(sum(&f, 3, false));
        f
    }
    fn decoder() -> Extractor {
        let (d, mut fields) = Decoder::parse(
            vec![0xaa, 0x55],
            "2 u8 +4",
            "V 3 u16le 0.001 V\nI 5 i16be\nF 7 f32be\nB 11 u8.2.3",
            3,
            false,
            0,
            sum,
        )
        .unwrap();
        for (i, f) in fields.iter_mut().enumerate() {
            f.id = i as u64;
        }
        let mut m = Extractor::binary(d, fields);
        m.connect(Some(1));
        m
    }
    fn feed(m: &mut Extractor, data: &[u8], start: u64) {
        m.feed(
            Batch {
                tx: false,
                frame: true,
                ms: 1,
                at: Instant::now(),
                start,
            },
            data,
            start + 100,
        )
    }
    #[test]
    fn split_and_join_all_boundaries() {
        let f = frame();
        for i in 0..=f.len() {
            let mut m = decoder();
            feed(&mut m, &f[..i], 0);
            feed(&mut m, &[&f[i..], &f].concat(), i as u64);
            for ((_, s), v) in m.channels.iter().zip([5., -2., 1., 7.]) {
                assert_eq!(s.points.len(), 2);
                assert_eq!(s.points[0].value, v);
                assert!(!s.points[1].gap)
            }
            assert_eq!(m.channels[0].1.points[0].document_end, 105);
        }
    }
    #[test]
    fn tx_inside_field_preserves_rx_sample() {
        let f = frame();
        let mut m = decoder();
        feed(&mut m, &f[..4], 0);
        let b = Batch { at: Instant::now(), ms:2, start:4, tx:false, frame:true };
        m.feed(b, &f[4..], 106);
        let series = &m.channels[0].1;
        assert_eq!(series.points.len(), 1);
        assert_eq!(series.points[0].value, 5.);
        assert!(series.points[0].split_source);
        assert_eq!(series.invalid, 0);
    }
    #[test]
    fn corrupt_frame_noise_and_boundary_break_trace() {
        let mut m = decoder();
        let f = frame();
        let mut bad = f.clone();
        bad[3] = 1;
        let bytes = [&f[..], &[0xaa, 0xaa, 0x55, 1], &bad, &f, &f[..3]].concat();
        feed(&mut m, &bytes, 0);
        let stats = &m.binary.as_ref().unwrap().stats;
        assert_eq!(
            (stats.good, stats.bad_len, stats.bad_sum, stats.buffered),
            (2, 1, 1, 3)
        );
        assert!(m.channels[0].1.points[1].gap);
        m.rx_boundary();
        m.remove(1);
        feed(&mut m, &[&f[3..], &f].concat(), bytes.len() as u64);
        assert_eq!(m.channels[1].1.points[2].value, 1.);
        assert!(m.channels[1].1.points[2].gap);
    }
    #[test]
    fn bad_layout_rejected() {
        for (len, fields) in [
            ("4", "v 3 u16le"),
            ("8", "v 2 u8.7.2"),
            ("8", "v 3 u8 NaN"),
            ("1 i8 2", "v 1 u8"),
        ] {
            assert!(Decoder::parse(vec![1], len, fields, 3, false, 0, sum).is_err())
        }
    }
}

//! Wire templates are compiled and checked before arming a session.
use super::super::{checksum, payload};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
enum Value {
    Seq,
    Clock,
    Random,
}
enum Part {
    Bytes(Vec<u8>),
    Number(Value, usize, bool),
    Length(usize, bool, usize, Option<usize>),
    Check(usize, bool, usize, Option<usize>),
}
pub(super) struct Packet {
    parts: Vec<Part>,
    hex: bool,
}
pub(super) fn variables(s: &str) -> Result<BTreeMap<&str, &str>, String> {
    let mut vars = BTreeMap::new();
    for pair in s.split(';').filter(|s| !s.trim().is_empty()) {
        let (k, v) = pair
            .split_once('=')
            .ok_or("变量格式 name=value，多个用分号分隔")?;
        let key = k.trim();
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || vars.insert(key, v.trim()).is_some()
        {
            return Err("变量名无效或重复".into());
        }
    }
    Ok(vars)
}
fn literal(text: &str, hex: bool, codec: u8) -> Result<Vec<u8>, String> {
    if hex {
        return payload(text, true, 3);
    }
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' {
            match chars.next() {
                Some('r') => '\r',
                Some('n') => '\n',
                Some('t') => '\t',
                Some('\\') => '\\',
                Some('{') => '{',
                Some('}') => '}',
                _ => return Err(r"转义支持 \r \n \t \\".into()),
            }
        } else {
            c
        })
    }
    if out.is_empty() {
        return Err("空文本".into());
    }
    match codec {
        1 if !out.is_ascii() => Err("ASCII 无法表示非英文字符".into()),
        2 => {
            let (v, _, bad) = encoding_rs::GBK.encode(&out);
            if bad {
                Err("GBK 无法表示字符".into())
            } else {
                Ok(v.into_owned())
            }
        }
        _ => Ok(out.into_bytes()),
    }
}
pub(super) fn pattern_bytes(text: &str, codec: u8) -> Result<Vec<u8>, String> {
    literal(text, false, codec)
}
fn range(args: &[&str]) -> Result<(usize, Option<usize>), String> {
    let n = |s: &str| s.parse::<usize>().map_err(|_| "范围需使用字节偏移");
    match args {
        [] => Ok((0, None)),
        [a] => Ok((n(a)?, None)),
        [a, b] => Ok((n(a)?, Some(n(b)?))),
        _ => Err("范围格式 起点:终点（不含终点）".into()),
    }
}
impl Packet {
    pub fn compile(input: &str, vars: &BTreeMap<&str, &str>, codec: u8) -> Result<Self, String> {
        let hex = input.starts_with("hex:");
        let mut text = input
            .strip_prefix("hex:")
            .or_else(|| input.strip_prefix("txt:"))
            .unwrap_or(input);
        let mut parts = Vec::new();
        while !text.is_empty() {
            if parts.len() > 256 {
                return Err("模板片段过多".into());
            }
            let mut escaped = false;
            let first = text
                .char_indices()
                .find_map(|(i, c)| {
                    if escaped {
                        escaped = false;
                        return None;
                    }
                    escaped = c == '\\';
                    (c == '{').then_some(i)
                })
                .unwrap_or(text.len());
            let raw = &text[..first];
            if !raw.is_empty() && (!hex || !raw.trim().is_empty()) {
                parts.push(Part::Bytes(literal(raw, hex, codec)?))
            }
            if first == text.len() {
                break;
            }
            let (expr, rest) = text[first + 1..].split_once('}').ok_or("模板缺少 }")?;
            text = rest;
            let args = expr.split(':').collect::<Vec<_>>();
            let key = args[0];
            let big = key.ends_with("be");
            let base = key
                .strip_suffix("be")
                .or_else(|| key.strip_suffix("le"))
                .unwrap_or(key);
            let part = match base {
                "seq" | "seq16" | "seq32" | "ms" | "ms32" | "rand" | "rand16"
                    if args.len() == 1 =>
                {
                    let value = if base.starts_with("seq") {
                        Value::Seq
                    } else if base.starts_with("ms") {
                        Value::Clock
                    } else {
                        Value::Random
                    };
                    let size = match base {
                        "seq16" | "rand16" => 2,
                        "seq32" | "ms32" => 4,
                        "ms" => 8,
                        _ => 1,
                    };
                    Part::Number(value, size, big)
                }
                "len8" | "len16" if hex => {
                    let (a, b) = range(&args[1..])?;
                    Part::Length(if base == "len8" { 1 } else { 2 }, big, a, b)
                }
                "crc16" | "crc32" | "sum8" | "xor8" if hex => {
                    let (a, b) = range(&args[1..])?;
                    let kind = match base {
                        "crc16" => 1,
                        "crc32" => 2,
                        "sum8" => 3,
                        _ => 4,
                    };
                    Part::Check(kind, big, a, b)
                }
                _ if args.len() == 1 => Part::Bytes(literal(
                    vars.get(key).ok_or_else(|| format!("未知变量 {{{key}}}"))?,
                    hex,
                    codec,
                )?),
                _ => return Err(format!("无效模板 {{{expr}}}，长度和校验需 hex:")),
            };
            parts.push(part);
        }
        let p = Self { parts, hex };
        p.render(1, 0, 0)?;
        Ok(p)
    }
    pub fn bytes(&self, seq: u64) -> Result<Vec<u8>, String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        // Test data only. A fresh value per logical request, identical on retransmit.
        let mut r = now.as_nanos() as u64 ^ seq.rotate_left(17);
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        self.render(seq, now.as_millis() as u64, r)
    }
    fn render(&self, seq: u64, ms: u64, rand: u64) -> Result<Vec<u8>, String> {
        let mut data = Vec::new();
        let mut lens = Vec::new();
        let mut sums = Vec::new();
        for part in &self.parts {
            match *part {
                Part::Bytes(ref v) => data.extend_from_slice(v),
                Part::Number(ref v, size, big) => {
                    let n = match v {
                        Value::Seq => seq,
                        Value::Clock => ms,
                        Value::Random => rand & if size == 1 { 255 } else { 65535 },
                    };
                    if self.hex {
                        let mut raw = n.to_le_bytes();
                        if big {
                            raw[..size].reverse()
                        }
                        data.extend_from_slice(&raw[..size])
                    } else {
                        data.extend_from_slice(n.to_string().as_bytes())
                    }
                }
                Part::Length(n, big, a, b) => {
                    lens.push((data.len(), n, big, a, b));
                    data.resize(data.len() + n, 0)
                }
                Part::Check(kind, big, a, b) => {
                    sums.push((data.len(), kind, big, a, b));
                    data.resize(data.len() + [0, 2, 4, 1, 1][kind], 0)
                }
            }
            if data.len() > serial_core::WIDE {
                return Err("模板展开后超过 8192 B".into());
            }
        }
        if data.is_empty() {
            return Err("发送内容为空".into());
        }
        for (pos, n, big, a, b) in lens {
            let len = data
                .get(a..b.unwrap_or(data.len()))
                .ok_or("长度范围越界")?
                .len();
            if n == 1 && len > 255 {
                return Err("长度超过 len8".into());
            }
            let mut raw = (len as u16).to_le_bytes();
            if big && n == 2 {
                raw.reverse()
            }
            data[pos..pos + n].copy_from_slice(&raw[..n]);
        }
        for (pos, kind, big, a, b) in sums {
            let bytes = data[..pos]
                .get(a..b.unwrap_or(pos))
                .filter(|v| !v.is_empty())
                .ok_or("校验范围需位于校验字段之前且非空")?;
            let sum = checksum::checksum(bytes, kind, big);
            data[pos..pos + sum.len()].copy_from_slice(&sum)
        }
        Ok(data)
    }
}

//! Parsed once per dictionary entry. Length modifiers only affect spelling:
//! TREX types, not the host ABI, determine how many bytes to consume.
use super::*;
use serde_json::Value;
use std::fmt::Write;

const LIMIT: usize = 60 * 1024;
#[derive(Default, PartialEq)]
pub(crate) enum Compiled {
    #[default]
    Empty,
    Unsupported(String),
    Plan(Plan),
}
#[derive(PartialEq)]
pub(crate) struct Plan {
    level: String,
    newline: bool,
    big: bool,
    signed_radix: bool,
    prefix: String,
    tag: std::borrow::Cow<'static, str>,
    kind: Kind,
    width: usize,
    count: usize,
    bounded_scalar: bool,
    parts: Vec<Part>,
}
#[derive(PartialEq, Copy, Clone)]
enum Kind {
    Scalar,
    Array,
    String,
    Function,
    Constant,
}
#[derive(PartialEq)]
enum Part {
    Text(String),
    Arg(String, Spec),
}
#[derive(PartialEq, Default)]
struct Spec {
    verb: char,
    width: usize,
    precision: Option<usize>,
    left: bool,
    plus: bool,
    space: bool,
    sharp: bool,
    zero: bool,
}
impl Compiled {
    pub(crate) fn bounded_scalar(&self) -> bool {
        matches!(self, Self::Plan(p) if p.bounded_scalar)
    }
    pub(crate) fn accepts_size(&self, bytes: usize) -> bool {
        match self {
            Self::Plan(p) => match p.kind {
                Kind::String => true,
                Kind::Array | Kind::Function | Kind::Constant => bytes.is_multiple_of(p.width),
                Kind::Scalar => bytes == p.count * p.width,
            },
            _ => false,
        }
    }

    pub fn new_with_rules(
        name: &str,
        fmt: &str,
        options: Options,
        rules: Option<&TagRules>,
    ) -> Self {
        match Plan::compile(name, fmt, options, rules) {
            Ok(p) => Self::Plan(p),
            Err(e) => Self::Unsupported(e.to_string()),
        }
    }
    pub fn render(&self, payload: &[u8], event: &mut Event, watch: bool) -> Result<()> {
        match self {
            Self::Plan(p) => {
                if watch && matches!(p.kind, Kind::Array | Kind::Scalar) && p.count > 0 {
                    let count = payload.len() / p.width;
                    let mut values = Vec::with_capacity(if count == 1 { 0 } else { count });
                    p.render::<true>(payload, event, &mut values)?;
                    if count != 1 {
                        event.samples = Some(Samples::Many(values.into_boxed_slice()));
                    }
                } else {
                    p.render::<false>(payload, event, &mut Vec::new())?;
                }
                Ok(())
            }
            Self::Unsupported(reason) => bail!("{reason}"),
            Self::Empty => bail!("缺少模板"),
        }
    }
}
fn number(s: &mut &str) -> Result<usize> {
    let count = s.bytes().take_while(u8::is_ascii_digit).count();
    let n = if count == 0 { 0 } else { s[..count].parse()? };
    ensure!(n <= 128, "宽度或精度超过 128");
    *s = &s[count..];
    Ok(n)
}
impl Spec {
    fn parse(s: &mut &str) -> Result<Self> {
        let mut f = Self::default();
        while let Some(c) = s.as_bytes().first() {
            match c {
                b'-' => f.left = true,
                b'+' => f.plus = true,
                b' ' => f.space = true,
                b'#' => f.sharp = true,
                b'0' => f.zero = true,
                _ => break,
            }
            *s = &s[1..];
        }
        f.width = number(s)?;
        if let Some(rest) = s.strip_prefix('.') {
            *s = rest;
            f.precision = Some(number(s)?);
        }
        let len = ["hh", "ll", "h", "l", "j", "z", "t", "L"]
            .into_iter()
            .find(|m| {
                s.strip_prefix(m)
                    .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_alphabetic()))
            })
            .unwrap_or("");
        *s = &s[len.len()..];
        f.verb = s.chars().next().context("格式不完整")?;
        *s = &s[f.verb.len_utf8()..];
        let valid = match f.verb {
            'd' | 'i' | 'u' | 'x' | 'X' | 'o' | 'O' | 'b' | 'q' | 'U' => len != "L",
            'f' | 'F' | 'e' | 'E' | 'g' | 'G' => matches!(len, "" | "l" | "L"),
            's' | 't' | 'c' | 'p' => len.is_empty(),
            _ => false,
        };
        ensure!(valid, "不支持格式 %{len}{}", f.verb);
        Ok(f)
    }
}
impl Plan {
    fn compile(
        name: &str,
        text: &str,
        options: Options,
        rules: Option<&TagRules>,
    ) -> Result<Self> {
        let typ = name.to_ascii_lowercase();
        let alias = !typ.starts_with("trice");
        let wrapped = text.starts_with("SAlias_Strg('");
        ensure!(
            wrapped == text.ends_with("')SAlias_Strg"),
            "SAlias 包装不完整"
        );
        let text = if wrapped { "%s" } else { text };
        let normalized = match typ.strip_prefix("trice") {
            _ if wrapped => "_s",
            Some(t) => t,
            None if typ == "salias" || text.contains("%s") => "_s",
            None if typ.chars().all(|c| c.is_alphanumeric() || c == '_') => "",
            None => bail!("不支持别名"),
        };
        let (kind, rest) = match normalized {
            "s" | "_s" | "n" | "_n" => (Kind::String, ""),
            "c" | "_c" => (Kind::Constant, ""),
            t if t.ends_with("_c") => (Kind::Constant, &t[..t.len() - 2]),
            t if t.ends_with('b') => (Kind::Array, t[..t.len() - 1].trim_end_matches('_')),
            t if t.ends_with('f') => (Kind::Function, t[..t.len() - 1].trim_end_matches('_')),
            t => (Kind::Scalar, t),
        };
        let (bits, declared) = rest
            .split_once('_')
            .map_or((rest, None), |(b, n)| (b, Some(n)));
        let width = match bits {
            "" => options.width.bytes(),
            "0" | "32" => 4,
            "8" => 1,
            "16" => 2,
            "64" => 8,
            _ => bail!("不支持 {name}"),
        };
        // Tag priority (official rokath/trice v2.0.0):
        // 1. Explicit `-alias Name:Tag` override
        // 2. Alias name heuristic (`aliases::level`)
        // 3. Format string prefix (custom `-utag` or built-in)
        // 4. `untagged`
        let (mut tag, mut level, mut fmt) = tagged_with_rules(text, rules);
        if alias {
            if let Some((override_tag, override_level)) =
                rules.and_then(|r| r.aliases.get(name))
            {
                if tag.as_ref() != override_tag.as_str() {
                    fmt = text;
                }
                tag = std::borrow::Cow::Owned(override_tag.clone());
                level = override_level.clone();
            } else if let Some(t) = crate::aliases::level(&typ) {
                if tag.as_ref() != t {
                    fmt = text;
                }
                if let Some((canon, lvl)) =
                    rules.and_then(|r| r.tags.get(&t.to_ascii_lowercase()))
                {
                    tag = std::borrow::Cow::Owned(canon.clone());
                    level = lvl.clone();
                } else {
                    tag = std::borrow::Cow::Borrowed(t);
                    level = t.into();
                }
            }
        }
        let (prefix, fmt) = if kind == Kind::Array && fmt == text {
            fmt.split_once(':')
                .filter(|(p, _)| !p.contains(['%', '{']))
                .map_or((String::new(), fmt), |(p, s)| (format!("{p}:"), s))
        } else {
            (String::new(), fmt)
        };
        let tail = if kind == Kind::Array {
            fmt.strip_suffix(r"\n")
        } else {
            None
        };
        let fmt = tail.unwrap_or(fmt);
        let mut plan = Self {
            newline: tail.is_some(),
            prefix,
            big: options.big && kind == Kind::Scalar,
            signed_radix: options.signed_radix,
            level,
            tag,
            kind,
            width,
            count: 0,
            bounded_scalar: false,
            parts: Vec::new(),
        };
        let mut s = fmt;
        if matches!(kind, Kind::Function | Kind::Constant) {
            let mut literal = s.to_owned();
            escapes(&mut literal);
            plan.parts.push(Part::Text(literal));
            return Ok(plan);
        }
        let mut literal = String::new();
        let mut names = std::collections::BTreeSet::new();
        while let Some(c) = s.chars().next() {
            s = &s[c.len_utf8()..];
            if matches!(c, '{' | '}' | '%') && s.starts_with(c) {
                literal.push(c);
                s = &s[1..];
                continue;
            }
            let mut suffix = String::new();
            let (key, f) = match c {
                '{' => {
                    let (token, tail) = s.split_once('}').context("字段缺少右括号")?;
                    s = tail;
                    let (key, display) = token.split_once(':').unwrap_or((token, "%d"));
                    let key = key.trim().replace("->", ".");
                    ensure!(
                        key.split('.').all(|k| !k.is_empty()
                            && k.chars().enumerate().all(|(i, v)| v == '_'
                                || v.is_alphabetic()
                                || (i > 0 && v.is_numeric()))),
                        "无效字段 {key}"
                    );
                    ensure!(names.insert(key.clone()), "重复字段 {key}");
                    let mut spec = display;
                    let f = loop {
                        let (prefix, tail) = spec.split_once('%').context("字段缺少格式")?;
                        literal.push_str(prefix);
                        if let Some(rest) = tail.strip_prefix('%') {
                            literal.push('%');
                            spec = rest;
                            continue;
                        }
                        spec = tail;
                        break Spec::parse(&mut spec)?;
                    };
                    while let Some((prefix, tail)) = spec.split_once('%') {
                        suffix.push_str(prefix);
                        suffix.push('%');
                        spec = tail.strip_prefix('%').context("字段只能有一个转换符")?;
                    }
                    suffix.push_str(spec);
                    (key, f)
                }
                '}' => bail!("未配对的右括号"),
                '%' => (String::new(), Spec::parse(&mut s)?),
                _ => {
                    literal.push(c);
                    continue;
                }
            };
            if !literal.is_empty() {
                plan.parts.push(Part::Text(std::mem::take(&mut literal)));
            }
            if kind == Kind::String {
                ensure!(
                    f.verb == 's' || (key.is_empty() && matches!(f.verb, 'x' | 'X' | 'q')),
                    "字符串格式错误"
                );
            } else {
                ensure!(f.verb != 's', "字符串需要 triceS 或 triceN");
                ensure!(kind != Kind::Array || key.is_empty(), "数组不支持命名字段");
                ensure!(
                    !"fFeEgG".contains(f.verb) || width >= 4,
                    "浮点元素必须是 32 或 64 位"
                );
            }
            plan.parts.push(Part::Arg(key, f));
            literal.push_str(&suffix);
            plan.count += 1;
        }
        if !literal.is_empty() {
            plan.parts.push(Part::Text(literal));
        }
        if matches!(kind, Kind::Array | Kind::String) {
            ensure!(plan.count == 1, "动态类型需要一个占位符");
        }
        if let Some(n) = declared {
            ensure!(n.parse::<usize>()? == plan.count, "参数个数与字典不符");
        }
        if bits == "0" {
            ensure!(plan.count == 0, "零参数类型含占位符");
        }
        // Only dictionary literals use C escapes. Runtime paths and strings are data.
        escapes(&mut plan.prefix);
        for part in &mut plan.parts {
            if let Part::Text(text) = part { escapes(text); }
        }
        // Width and precision are capped at 128. Even fixed f64::MAX with
        // fractional digits fits 512 bytes. Dynamic templates still render in probes.
        plan.bounded_scalar = kind == Kind::Scalar
            && fmt.len().saturating_add(plan.count.saturating_mul(512)) <= LIMIT;
        Ok(plan)
    }
    fn render<const WATCH: bool>(
        &self,
        data: &[u8],
        event: &mut Event,
        values: &mut Vec<f64>,
    ) -> Result<()> {
        event.level.clone_from(&self.level);
        event.tag = self.tag.clone();
        let out = &mut event.message;
        if !self.prefix.is_empty() {
            out.push_str(&self.prefix);
        }
        if matches!(self.kind, Kind::Array | Kind::Function | Kind::Constant) {
            ensure!(data.len().is_multiple_of(self.width), "缓冲区长度未对齐");
        } else if self.kind != Kind::String {
            ensure!(self.count * self.width == data.len(), "参数与字典不符");
        }
        if matches!(self.kind, Kind::Function | Kind::Constant) {
            if let Part::Text(s) = &self.parts[0] {
                out.push_str(s);
            }
            for v in data.chunks_exact(self.width) {
                write!(out, "({:0w$x})", integer(v), w = self.width * 2)?;
                ensure!(out.len() < LIMIT, "输出过长");
            }
            out.push('\n');
            return Ok(());
        }
        // Each byte has a fixed two-digit representation. Avoid the per-element
        // printf dispatcher and its temporary numeric Value for byte dumps.
        if !WATCH && self.kind == Kind::Array && self.width == 1 && !self.signed_radix
            && let [Part::Arg(_, f), tail @ ..] = self.parts.as_slice()
            && matches!(f.verb, 'x' | 'X') && f.width == 2 && f.zero
            && !f.sharp && !f.plus && !f.space && !f.left && f.precision.is_none()
        {
            // Array templates have exactly one conversion and at most one trailing literal.
            let suffix = match tail {
                [Part::Text(s)] => s.as_str(),
                [] => "",
                _ => bail!("数组模板无效"),
            };
            let size = data.len().saturating_mul(2 + suffix.len());
            ensure!(size <= LIMIT.saturating_sub(out.len()), "输出过长");
            out.reserve(size + usize::from(self.newline));
            for &byte in data {
                hex_byte(out, byte, f.verb == 'X');
                out.push_str(suffix);
            }
            if self.newline {
                out.push('\n');
            }
            return Ok(());
        }
        let mut rest = data;
        let repeat = if self.kind == Kind::Array {
            data.len() / self.width
        } else {
            1
        };
        out.reserve((repeat * 8).clamp(24, LIMIT));
        for _ in 0..repeat {
            for part in &self.parts {
                match part {
                    Part::Text(t) => out.push_str(t),
                    Part::Arg(key, f) => {
                        let field = if self.kind == Kind::String {
                            f.string(out, data, !key.is_empty())?
                        } else {
                            let (elem, tail) = rest.split_at(self.width);
                            rest = tail;
                            let bits = read_number(elem, self.big);
                            if WATCH {
                                let v = sample(bits, self.width, f.verb, self.signed_radix && key.is_empty()).as_f64();
                                if data.len() == self.width {
                                    event.samples = Some(Samples::One(v));
                                } else {
                                    values.push(v);
                                }
                            }
                            f.numeric(out, bits, self.width, !key.is_empty(), self.signed_radix)?
                        };
                        if !key.is_empty() {
                            let field = if "fFeEgG".contains(f.verb) && !field.is_number() {
                                Value::Null
                            } else if f.verb == 'p' {
                                format!("0x{:x}", field.as_u64().unwrap_or(0)).into()
                            } else {
                                field
                            };
                            if !field.is_null() {
                                event.fields.insert(key.clone(), field);
                            }
                        }
                    }
                }
                ensure!(out.len() <= LIMIT, "输出过长");
            }
        }
        if self.newline {
            out.push('\n');
        }
        Ok(())
    }
}
fn integer(bytes: &[u8]) -> u64 {
    let mut buf = [0; 8];
    buf[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(buf)
}

fn quote(c: char, delim: char, ascii: bool, out: &mut String) {
    if c == delim || c == '\\' {
        out.push('\\');
        out.push(c);
        return;
    }
    match c {
        '\n' => out.push_str("\\n"),
        '\t' => out.push_str("\\t"),
        '\r' => out.push_str("\\r"),
        '\x07' => out.push_str("\\a"),
        '\x08' => out.push_str("\\b"),
        '\x0c' => out.push_str("\\f"),
        '\x0b' => out.push_str("\\v"),
        c if c.is_ascii_control() => write!(out, "\\x{:02x}", c as u32).unwrap(),
        c if c.is_control() || (ascii && !c.is_ascii()) => {
            if (c as u32) <= 65535 {
                write!(out, "\\u{:04x}", c as u32).unwrap()
            } else {
                write!(out, "\\U{:08x}", c as u32).unwrap()
            }
        }
        _ => out.push(c),
    }
}
// Trice v2 emitter.DecodeDisplayEscapes, applied after formatting counted bytes.
// Decode pairs directly so literal input cannot collide with a sentinel string.
fn display_escapes(text: String) -> String {
    if !text.contains(['\\','\r']) { return text; }
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek() {
                Some('\\') => output.push('\\'),
                Some('t') => output.push('\t'),
                Some('a') => output.push('\x07'),
                _ => { output.push(c); continue; }
            }
            chars.next();
        } else {
            output.push(c);
        }
    }
    output.replace("\\r\\n", "\n").replace("\\n", "\n").replace("\r\n", "\n")
}

impl CountedFormat {
    pub(crate) fn render(self, bytes: &[u8]) -> String {
        if self == Self::Text {
            return display_escapes(String::from_utf8_lossy(bytes).into_owned());
        }
        if self == Self::Quoted {
            let mut out = String::with_capacity(bytes.len() + 2);
            out.push('"');
            for chunk in bytes.utf8_chunks() {
                for ch in chunk.valid().chars() {
                    quote(ch, '"', false, &mut out);
                }
                for &b in chunk.invalid() {
                    out.push_str("\\x");
                    hex_byte(&mut out, b, false);
                }
            }
            out.push('"');
            return display_escapes(out);
        }
        let spaced = self == Self::SpacedUpper;
        let mut out = String::with_capacity(bytes.len() * if spaced { 3 } else { 2 });
        for &b in bytes {
            if spaced && !out.is_empty() { out.push(' '); }
            hex_byte(&mut out, b, self != Self::Lower);
        }
        out
    }
}

fn hex_byte(out: &mut String, v: u8, upper: bool) {
    let table = if upper {
        b"0123456789ABCDEF"
    } else {
        b"0123456789abcdef"
    };
    out.push(table[(v >> 4) as usize] as char);
    out.push(table[(v & 15) as usize] as char);
}
impl Spec {
    fn pad(&self, out: &mut String, sign: &str, prefix: &str, body: &str, zeros: usize) {
        let spaces = self
            .width
            .saturating_sub(sign.len() + prefix.len() + zeros + body.chars().count());
        if !self.left {
            out.extend(std::iter::repeat_n(' ', spaces));
        }
        out.push_str(sign);
        out.push_str(prefix);
        out.extend(std::iter::repeat_n('0', zeros));
        out.push_str(body);
        if self.left {
            out.extend(std::iter::repeat_n(' ', spaces));
        }
    }
    fn sign(&self, negative: bool) -> &'static str {
        if negative {
            "-"
        } else if self.plus {
            "+"
        } else if self.space {
            " "
        } else {
            ""
        }
    }
    fn string(&self, out: &mut String, data: &[u8], named: bool) -> Result<Value> {
        let mut text = String::new();
        let mut field = Value::Null;
        if matches!(self.verb, 'x' | 'X') {
            let upper = self.verb == 'X';
            for (i, &v) in data
                .iter()
                .take(self.precision.unwrap_or(data.len()))
                .enumerate()
            {
                if self.space && i != 0 {
                    text.push(' ');
                }
                if self.sharp && (i == 0 || self.space) {
                    text.push_str(if upper { "0X" } else { "0x" });
                }
                hex_byte(&mut text, v, upper);
                ensure!(text.len() <= LIMIT, "输出过长");
            }
        } else {
            let s = String::from_utf8_lossy(data);
            if named {
                field = s.trim().to_string().into();
            }
            let s = &s[..self
                .precision
                .and_then(|p| s.char_indices().nth(p).map(|x| x.0))
                .unwrap_or(s.len())];
            if self.verb == 'q' {
                text.push('"');
                for ch in s.chars() {
                    quote(ch, '"', self.plus, &mut text);
                    ensure!(text.len() <= LIMIT, "输出过长");
                }
                text.push('"');
            } else {
                text.push_str(s);
            }
        }
        let zeros = if self.zero && !self.left {
            self.width.saturating_sub(text.chars().count())
        } else {
            0
        };
        self.pad(out, "", "", &text, zeros);
        Ok(field)
    }
    fn numeric(
        &self,
        out: &mut String,
        v: u64,
        bytes: usize,
        named: bool,
        signed_radix: bool,
    ) -> Result<Value> {
        let shift = 64 - 8 * bytes;
        let signed = ((v << shift) as i64) >> shift;
        let verb = self.verb;
        // Direct writes avoid allocating a formatted string for every sample.
        if self.width == 0 && !self.sharp && !self.plus && !self.space {
            if verb == 'u' && self.precision.is_none() {
                write!(out, "{v}")?;
                return Ok(if named { v.into() } else { Value::Null });
            }
            if matches!(verb, 'f' | 'F') {
                let x = if bytes == 4 {
                    f32::from_bits(v as u32) as f64
                } else {
                    f64::from_bits(v)
                };
                if x.is_finite() {
                    write!(out, "{x:.p$}", p = self.precision.unwrap_or(6))?;
                    return Ok(if named { x.into() } else { Value::Null });
                }
            }
        }
        if "fFeEgG".contains(verb) {
            let (body, field) = floating(v, bytes, verb, self.precision, self.sharp);
            let sign = if body.starts_with('-') {
                "-"
            } else if body.starts_with('+') {
                "+"
            } else if body == "NaN" {
                ""
            } else {
                self.sign(false)
            };
            let digits = body.trim_start_matches(['-', '+']);
            let zeros = if self.zero && !self.left && field.is_number() {
                self.width.saturating_sub(digits.len() + sign.len())
            } else {
                0
            };
            self.pad(out, sign, "", digits, zeros);
            return Ok(field);
        }
        if verb == 't' {
            let b = if v == 0 { "false" } else { "true" };
            self.pad(
                out,
                "",
                "",
                b,
                if self.zero && !self.left {
                    self.width.saturating_sub(b.len())
                } else {
                    0
                },
            );
            return Ok((v != 0).into());
        }
        if matches!(verb, 'q' | 'c' | 'U') {
            let ch = u32::try_from(if verb == 'c' { signed as u64 } else { v })
                .ok()
                .and_then(char::from_u32)
                .unwrap_or(char::REPLACEMENT_CHARACTER);
            let mut body = String::new();
            match verb {
                'c' => body.push(ch),
                'q' => {
                    body.push('\'');
                    quote(ch, '\'', self.plus, &mut body);
                    body.push('\'');
                }
                _ => {
                    write!(body, "U+{v:04X}")?;
                    if self.sharp && !ch.is_control() {
                        write!(body, " '{ch}'")?;
                    }
                }
            }
            self.pad(
                out,
                "",
                "",
                &body,
                if self.zero && !self.left {
                    self.width.saturating_sub(body.chars().count())
                } else {
                    0
                },
            );
            // The message uses Go's signed %c formatting. ScalarField reads the raw rune.
            if !named { return Ok(Value::Null); }
            let raw = u32::try_from(v).ok().and_then(char::from_u32).unwrap_or(char::REPLACEMENT_CHARACTER);
            return Ok(raw.to_string().into());
        }
        let decimal = matches!(verb, 'i' | 'd');
        // Official `-unsigned=false` makes %x, %X, %o, %O, %b signed while keeping %p unsigned.
        let radix_signed = signed_radix && matches!(verb, 'x' | 'X' | 'o' | 'O' | 'b');
        let negative = (decimal || radix_signed) && signed < 0;
        let mag = if negative { signed.unsigned_abs() } else { v };
        let field = if decimal {
            Value::from(signed)
        } else {
            Value::from(v)
        };
        if !self.sharp && !self.plus && !self.space && self.precision.is_none() {
            if self.width == 0 {
                if negative {
                    out.push('-');
                }
                match verb {
                    'i' | 'd' => write!(out, "{mag}")?,
                    'u' => write!(out, "{v}")?,
                    'x' | 'p' => write!(out, "{mag:x}")?,
                    'X' => write!(out, "{mag:X}")?,
                    'o' => write!(out, "{mag:o}")?,
                    'O' => write!(out, "{mag:#o}")?,
                    'b' => write!(out, "{mag:b}")?,
                    _ => bail!("不支持转换 {verb}"),
                }
                return Ok(field);
            }
            if !negative
                && self.width == 2
                && self.zero
                && !self.left
                && v <= 255
                && matches!(verb, 'x' | 'X')
            {
                hex_byte(out, v as u8, verb == 'X');
                return Ok(field);
            }
        }
        let sign = self.sign(negative);
        let mut prefix = "";
        let digits = match verb {
            'd' | 'i' => mag.to_string(),
            'u' => v.to_string(),
            'p' | 'x' => {
                if self.sharp {
                    prefix = "0x";
                }
                format!("{mag:x}")
            }
            'X' => {
                if self.sharp {
                    prefix = "0X";
                }
                format!("{mag:X}")
            }
            'b' => {
                if self.sharp {
                    prefix = "0b";
                }
                format!("{mag:b}")
            }
            'o' | 'O' => {
                if verb == 'O' {
                    prefix = "0o";
                }
                format!("{mag:o}")
            }
            _ => bail!("不支持转换 {verb}"),
        };
        if v == 0 && self.precision == Some(0) {
            self.pad(out, "", "", "", 0);
            return Ok(field);
        }
        // Go fmt accounts for sign, but adds radix prefixes after zero padding.
        let min = self.precision.unwrap_or_else(|| {
            if self.zero && !self.left {
                self.width.saturating_sub(sign.len())
            } else {
                0
            }
        });
        let mut zeros = min.saturating_sub(digits.len());
        if self.sharp && matches!(verb, 'o' | 'O') && v != 0 {
            zeros = zeros.max(1);
        }
        self.pad(out, sign, prefix, &digits, zeros);
        Ok(field)
    }
}
// Trice uses Go-style %g: shortest by default, explicit precision in significant digits.
fn floating(
    bits: u64,
    bytes: usize,
    conv: char,
    precision: Option<usize>,
    sharp: bool,
) -> (String, serde_json::Value) {
    let v = if bytes == 4 {
        f32::from_bits(bits as u32) as f64
    } else {
        f64::from_bits(bits)
    };
    let x = v.abs();
    let letter = conv.to_ascii_lowercase();
    let p = precision.unwrap_or(6);
    let mut text = if x.is_nan() {
        "NaN".to_owned()
    } else if x.is_infinite() {
        "Inf".to_owned()
    } else if letter == 'f' {
        format!("{x:.p$}")
    } else {
        let general = letter == 'g';
        let sci = if general && precision.is_none() {
            if bytes == 4 {
                format!("{:e}", x as f32)
            } else {
                format!("{x:e}")
            }
        } else {
            let digits = if general { p.saturating_sub(1) } else { p };
            format!("{x:.digits$e}")
        };
        let (mantissa, exp) = sci.split_once('e').expect("finite scientific notation");
        let exp = exp.parse::<i32>().expect("numeric exponent");
        let mantissa = if general && mantissa.contains('.') {
            mantissa.trim_end_matches('0').trim_end_matches('.')
        } else {
            mantissa
        };
        if general && (-4..p.max(1) as i32).contains(&exp) {
            let digits = mantissa.replace('.', "");
            let point = exp + 1;
            if point <= 0 {
                format!("0.{}{digits}", "0".repeat((-point) as usize))
            } else if point as usize >= digits.len() {
                format!("{digits}{}", "0".repeat(point as usize - digits.len()))
            } else {
                let (a, b) = digits.split_at(point as usize);
                format!("{a}.{b}")
            }
        } else {
            let e = if conv.is_ascii_uppercase() { 'E' } else { 'e' };
            format!("{mantissa}{e}{exp:+03}")
        }
    };
    if sharp && v.is_finite() {
        let pos = text.find(['e', 'E']).unwrap_or(text.len());
        let suffix = text.split_off(pos);
        if !text.contains('.') {
            text.push('.');
        }
        if letter == 'g' {
            let sig = text
                .chars()
                .filter(|c| c.is_ascii_digit())
                .skip_while(|&c| c == '0')
                .count()
                .max(1);
            text.extend(std::iter::repeat_n('0', p.max(1).saturating_sub(sig)));
        }
        text.push_str(&suffix);
    }
    if v.is_sign_negative() && !v.is_nan() {
        text.insert(0, '-');
    } else if v.is_infinite() {
        text.insert(0, '+');
    }
    let field = if v.is_finite() {
        serde_json::Value::from(v)
    } else {
        text.clone().into()
    };
    (text, field)
}

impl Template {
    /// Labels in wire order. Dynamic buffers have one repeated conversion.
    pub fn channels(&self) -> Option<(bool, Vec<String>)> {
        let Compiled::Plan(plan) = &self.compiled else {
            return None;
        };
        if !matches!(plan.kind, Kind::Array | Kind::Scalar) || plan.count == 0 {
            return None;
        }
        let fields = plan
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Arg(key, _) => Some(key),
                _ => None,
            })
            .enumerate()
            .map(|(i, key)| {
                if key.is_empty() {
                    format!("arg{}", i + 1)
                } else {
                    key.clone()
                }
            })
            .collect();
        Some((plan.kind == Kind::Array, fields))
    }

    /// Visit the unformatted parameter payload without converting integer counters to f64.
    pub fn numbers(&self, data: &[u8], mut emit: impl FnMut(Number)) -> Result<()> {
        let Compiled::Plan(plan) = &self.compiled else {
            bail!("无数值模板")
        };
        ensure!(
            matches!(plan.kind, Kind::Array | Kind::Scalar) && plan.count > 0 && plan.width > 0,
            "非数值模板"
        );
        ensure!(
            data.len().is_multiple_of(plan.width)
                && (plan.kind == Kind::Array || data.len() == plan.width * plan.count),
            "参数长度错误"
        );
        let verbs = plan
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Arg(key, spec) => Some((spec.verb, key.is_empty())),
                _ => None,
            })
            .cycle();
        for (elem, (verb, unnamed)) in data.chunks_exact(plan.width).zip(verbs) {
            let v = read_number(elem, plan.big);
            emit(sample(v, plan.width, verb, plan.signed_radix && unnamed));
        }
        Ok(())
    }

}

fn escapes(text: &mut String) {
    if !text.as_bytes().contains(&b'\\') {
        return;
    }
    let mut buf = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            buf.push(c);
            continue;
        }
        match chars.next() {
            Some('"') => buf.push('"'),
            Some('n') => buf.push('\n'),
            Some('t') => buf.push('\t'),
            Some('r') => buf.push('\r'),
            Some('a') => buf.push('\x07'),
            Some('\\') | None => buf.push('\\'),
            Some(ch) => {
                buf.push('\\');
                buf.push(ch)
            }
        }
    }
    if buf.contains("\r\n") {
        buf = buf.replace("\r\n", "\n");
    }
    *text = buf;
}

pub(crate) fn builtin_tag(lower: &str) -> Option<(&'static str, &'static str)> {
    let pair = match lower {
        "em" | "emergency" => ("EMERGENCY", "FATAL"),
        "fatal" => ("FATAL", "FATAL"),
        "crit" | "critical" => ("CRITICAL", "CRITICAL"),
        "alarm" => ("ALARM", "ERROR"),
        "assert" => ("ASSERT", "ERROR"),
        "err" | "error" => ("ERROR", "ERROR"),
        "alert" => ("ALERT", "WARNING"),
        "att" | "attention" => ("ATTENTION", "WARNING"),
        "warn" | "warning" | "wrn" => ("WARNING", "WARNING"),
        "cfg" | "config" => ("CONFIG", "INFO"),
        "def" | "default" => ("DEFAULT", "INFO"),
        "inf" | "info" | "informal" => ("INFO", "INFO"),
        "message" | "msg" => ("MESSAGE", "INFO"),
        "note" | "notice" => ("NOTICE", "INFO"),
        "db" | "dbg" | "deb" | "debug" => ("DEBUG", "DEBUG"),
        "dia" | "diag" => ("DIAG", "DEBUG"),
        "rd" | "rd_" | "read" => ("READ", "DEBUG"),
        "receive" | "rx" => ("RECEIVE", "DEBUG"),
        "test" | "tst" => ("TEST", "DEBUG"),
        "transmit" | "tx" => ("TRANSMIT", "DEBUG"),
        "wr" | "wr_" | "write" => ("WRITE", "DEBUG"),
        "delta" | "delta-time" | "deltatime" | "dt" => ("DELTATIME", "TRACE"),
        "int" | "interrupt" | "isr" => ("INTERRUPT", "TRACE"),
        "microsec" | "microsecond" | "microseconds" | "us" | "usec" | "µs" | "µsec" => {
            ("MICROSECOND", "TRACE")
        }
        "millisec" | "millisecond" | "milliseconds" | "ms" | "msec" => ("MILLISECOND", "TRACE"),
        "sec" | "second" | "seconds" => ("SECOND", "TRACE"),
        "sig" | "signal" => ("SIGNAL", "TRACE"),
        "tim" | "time" | "timestamp" => ("TIME", "TRACE"),
        "tr" | "trace" => ("TRACE", "TRACE"),
        "verbose" => ("VERBOSE", "VERBOSE"),
        _ => return None,
    };
    Some(pair)
}

pub(crate) fn builtin_tag_name(lower: &str) -> Option<&'static str> {
    builtin_tag(lower).map(|(t, _)| t)
}

pub(crate) fn builtin_tag_level(lower: &str) -> Option<&'static str> {
    builtin_tag(lower).map(|(_, l)| l)
}

fn tagged_with_rules<'a>(
    text: &'a str,
    rules: Option<&TagRules>,
) -> (std::borrow::Cow<'static, str>, String, &'a str) {
    let fallback = (std::borrow::Cow::Borrowed("untagged"), "INFO".into(), text);
    let Some((prefix, body)) = text.split_once(':') else {
        return fallback;
    };
    if prefix.len() > 32 {
        return fallback;
    }
    let lower = prefix.to_ascii_lowercase();
    let trimmed = if prefix.bytes().all(|x| x.is_ascii_lowercase()) {
        body
    } else {
        text
    };
    if let Some(map) = rules.map(|r| &r.tags) {
        if let Some((tag, level)) = map.get(&lower) {
            return (
                std::borrow::Cow::Owned(tag.clone()),
                level.clone(),
                trimmed,
            );
        }
        // Also check if the built-in canonical tag name was overridden (e.g. `-utag message:750` on `msg:`).
        if let Some((canon, _)) = builtin_tag(&lower)
            && let Some((tag, level)) = map.get(&canon.to_ascii_lowercase())
        {
            return (
                std::borrow::Cow::Owned(tag.clone()),
                level.clone(),
                trimmed,
            );
        }
    }
    if prefix.len() <= 16
        && let Some((tag, level)) = builtin_tag(&lower)
    {
        return (std::borrow::Cow::Borrowed(tag), level.into(), trimmed);
    }
    fallback
}

impl Event {
    /// Same as -ts16delta %d -ts32delta %d. Only advance after successful formatting.
    pub fn log_json_with_deltas(&self, dictionary: &Dictionary, show_id: bool, clock: &mut StampDeltas) -> Result<String> {
        let mut out = self.log_json(dictionary, show_id)?;
        if let Some((key, ticks)) = clock.observe(self) {
            out.pop();
            write!(out, ",\"{key}\":\"{ticks}\"}}")?;
        }
        Ok(out)
    }

    /// Official-style JSON projection; XLOG retains its native metadata separately.
    pub fn log_json(&self, dictionary: &Dictionary, show_id: bool) -> Result<String> {
        let mut out = format!(
            r#"{{"tag":{},"level":{},"message":{}"#,
            serde_json::to_string(&self.tag)?,
            serde_json::to_string(&self.level)?,
            serde_json::to_string(&self.message)?
        );
        if show_id && !self.is_extension() {
            write!(out, ",\"id\":{}", self.id)?;
        }
        if !self.file.is_empty() {
            write!(out, ",\"file\":{}", serde_json::to_string(&self.file)?)?;
        }
        if self.line != 0 {
            write!(out, ",\"line\":{}", self.line)?;
        }
        for key in ["ts16", "ts32"] {
            if let Some(v) = self.extra.get(key).and_then(Value::as_u64) {
                let mut digits = v.to_string();
                for i in (3..digits.len()).step_by(3).rev() {
                    digits.insert(digits.len() - i, if i == 3 { '_' } else { ',' });
                }
                write!(out, ",\"{key}\":\"{digits}\"")?;
            }
        }
        if !self.fields.is_empty() {
            let t = dictionary
                .templates
                .get(&self.id)
                .context("字段缺少匹配字典")?;
            let Compiled::Plan(plan) = &t.compiled else {
                bail!("字段模板无效")
            };
            out.push_str(",\"fields\":{");
            let mut count = 0;
            for part in &plan.parts {
                if let Part::Arg(k, _) = part
                    && let Some(v) = self.fields.get(k)
                {
                    if count > 0 {
                        out.push(',')
                    };
                    count += 1;
                    write!(out, "{}:{}", serde_json::to_string(k)?, v)?;
                }
            }
            ensure!(count == self.fields.len(), "字段与字典不一致");
            out.push('}');
        }
        out.push('}');
        Ok(out)
    }
}

fn sample(v: u64, width: usize, verb: char, signed_radix: bool) -> Number {
    let shift = 64 - 8 * width;
    match verb {
        'i' | 'd' => Number::Signed(((v << shift) as i64) >> shift),
        'x' | 'X' | 'o' | 'O' | 'b' if signed_radix => Number::Signed(((v << shift) as i64) >> shift),
        't' => Number::Unsigned(u64::from(v != 0)),
        'f' | 'F' | 'e' | 'E' | 'g' | 'G' if width == 4 => Number::Float(f32::from_bits(v as u32) as f64),
        'f' | 'F' | 'e' | 'E' | 'g' | 'G' => Number::Float(f64::from_bits(v)),
        _ => Number::Unsigned(v),
    }
}

#[inline]
fn read_number(bytes: &[u8], big: bool) -> u64 {
    match bytes {
        [x] => *x as u64,
        [a, b] => {
            if big {
                u16::from_be_bytes([*a, *b]) as u64
            } else {
                u16::from_le_bytes([*a, *b]) as u64
            }
        }
        [a, b, c, d] => {
            if big {
                u32::from_be_bytes([*a, *b, *c, *d]) as u64
            } else {
                u32::from_le_bytes([*a, *b, *c, *d]) as u64
            }
        }
        _ => {
            let v = integer(bytes);
            if big { v.swap_bytes() } else { v }
        }
    }
}

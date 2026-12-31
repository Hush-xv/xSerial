//! Stateful TREX decoding. Use one Decoder per stream, and
//! share an immutable Dictionary between streams with the same firmware.
#![forbid(unsafe_code)]
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
mod aliases;
mod dictionary;
mod format;
mod measurement;
pub use measurement::{Number, StampDeltas};
pub mod framing;
pub mod trex;
pub mod xtea;
pub use dictionary::{Dictionary, Location, TagRules, Template, level_for_weight, valid as valid_build};
pub use framing::{Decoder, Framing};
pub use xtea::XteaKey;
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Event {
    /// Transient samples for subscribed IDs only. Never persisted in XLOG.
    #[serde(skip)]
    pub samples: Option<Samples>,
    #[serde(default)]
    pub id: u16,
    #[serde(default)]
    pub level: String,
    #[serde(default, skip_serializing_if = "str_empty")]
    pub tag: std::borrow::Cow<'static, str>,
    pub message: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub line: u32,
    #[serde(default)]
    pub fields: BTreeMap<String, serde_json::Value>,
    #[serde(default, flatten)]
    // Static wire keys (stamp/ts16/ts32, diagnostics) are shared. Serde
    // owns keys originating from untrusted XLOG metadata, preserving its schema.
    pub extra: BTreeMap<std::borrow::Cow<'static, str>, serde_json::Value>,
}
/// Maximum valid 14-bit TREX dictionary ID (`0..=16383`).
pub const MAX_ID: u16 = 16_383;

impl Event {
    pub fn is_extension(&self) -> bool {
        self.id == 0 && self.extra.contains_key("typeX0")
    }
    /// Normal Trice IDs are 14-bit (`0..=16383`); TypeX0 extensions carry `id == 0`.
    pub fn has_valid_id(&self) -> bool {
        if self.extra.contains_key("typeX0") {
            self.id == 0
        } else {
            self.id <= MAX_ID
        }
    }
    pub fn build(id: &str) -> Self {
        Self {
            level: "BUILD".into(),
            message: format!("构建 {id}"),
            ..Default::default()
        }
    }
    /// Keep embedded delimiters visible without creating extra table or TSV rows.
    fn row_body(&self) -> &str {
        self.message.strip_suffix("\r\n")
            .or_else(|| self.message.strip_suffix(['\r','\n'])).unwrap_or(&self.message)
    }

    pub fn row_text(&self) -> String {
        let text = self.row_body();
        if !text.contains(['\n','\r','\t']) { return text.to_owned(); }
        text.replace('\r', "\\r").replace('\n', "\\n").replace('\t', "\\t")
    }

    pub fn target_stamp(&self) -> Option<String> {
        [16,32].into_iter().find_map(|bits| {
            self.extra.get(if bits == 16 { "ts16" } else { "ts32" })
                .map(|v| format!("MCU · {bits} 位时间戳  {v}"))
        })
    }

    pub fn detail(&self) -> String {
        self.format_detail(false)
    }

    pub fn detail_without_stamp(&self) -> String {
        self.format_detail(true)
    }

    fn format_detail(&self, separate_stamp: bool) -> String {
        let mut text = String::new();
        self.write_detail(&mut text, separate_stamp).expect("writing to String");
        text
    }

    fn write_detail(&self, out: &mut impl std::fmt::Write, separate: bool) -> std::fmt::Result {
        let mut sep = "";
        if !self.file.is_empty() {
            write!(out, "{}:{}", self.file, self.line)?;
            sep = "   ";
        }
        let extra = self.extra.iter().filter(|(k, _)| match k.as_ref() {
            "tag" => false,
            "stamp" => !self.extra.contains_key("ts16") && !self.extra.contains_key("ts32"),
            "ts16" | "ts32" => !separate,
            _ => true,
        });
        let fields = self.fields.iter().map(|(k, v)| (k.as_str(), v));
        for (k, v) in fields.chain(extra.map(|(k, v)| (k.as_ref(), v))) {
            write!(out, "{sep}{k}={v}")?;
            sep = "   ";
        }
        Ok(())
    }

    /// Exact UTF-8 display budget without allocating a temporary row or detail.
    pub fn summary_len(&self) -> usize {
        struct Bytes(usize);
        impl std::fmt::Write for Bytes {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                self.0 += s.len();
                Ok(())
            }
        }
        let body = self.row_body();
        let escaped = body.bytes().filter(|b| matches!(b, b'\r' | b'\n' | b'\t')).count();
        let mut detail = Bytes(0);
        self.write_detail(&mut detail, false).expect("counting bytes");
        body.len() + escaped + if detail.0 == 0 { 0 } else { 4 + detail.0 }
    }
    pub fn summary(&self) -> String {
        let message = self.row_text();
        let more = self.detail();
        if more.is_empty() {
            message
        } else {
            format!("{message}    {more}")
        }
    }
    pub fn issue(note: impl Into<String>) -> Self {
        Self {
            level: "RAW".into(),
            message: note.into(),
            ..Default::default()
        }
    }
}
fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8]> {
    let (head, rest) = input.split_at_checked(count).context("TREX 记录截断")?;
    *input = rest;
    Ok(head)
}
fn str_empty(s: &str) -> bool {
    s.is_empty()
}

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum Extension {
    #[default]
    Error,
    Hex,
    Text,
    Ignore,
    /// Official `-typeX0 all:ignore`: discard complete selector-0 packets without length checks.
    /// In NONE mode the declared record length is the only available boundary.
    AllIgnore,
}
#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub enum Width {
    Bits8,
    Bits16,
    #[default]
    Bits32,
    Bits64,
}
impl Width {
    pub fn bytes(self) -> usize {
        1 << (self as usize)
    }
}
#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub big: bool,
    pub width: Width,
    pub extension: Extension,
    /// Optional official counted byte format for Text records. Legacy Text defaults to %s.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counted: Option<CountedFormat>,
    pub single: bool,
    /// Official `-unsigned=false`: print `%x`, `%X`, `%o`, `%O`, `%b` as signed values.
    #[serde(default)]
    pub signed_radix: bool,
    /// Optional XTEA stream decryption key. Never persisted to XLOG metadata.
    #[serde(skip)]
    pub xtea: Option<XteaKey>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CountedFormat {
    #[serde(rename = "%s")]
    Text,
    #[serde(rename = "%x")]
    Lower,
    #[serde(rename = "%X")]
    Upper,
    #[serde(rename = "% X")]
    SpacedUpper,
    #[serde(rename = "%q")]
    Quoted,
}
impl Options {
    #[inline]
    fn word(self, data: &[u8]) -> u16 {
        let raw = [data[0], data[1]];
        if self.big {
            u16::from_be_bytes(raw)
        } else {
            u16::from_le_bytes(raw)
        }
    }
}

/// Keep the common single sensor reading inline.
#[derive(Clone)]
pub enum Samples {
    One(f64),
    Many(Box<[f64]>),
}
impl std::ops::Deref for Samples {
    type Target = [f64];
    fn deref(&self) -> &Self::Target {
        match self {
            Self::One(v) => std::slice::from_ref(v),
            Self::Many(v) => v,
        }
    }
}

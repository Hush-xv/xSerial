//! XLOG v1. Transport blocks and decoded events have separate clocks and sequence numbers.
mod bind;
pub use bind::trice_cli;
mod dictionary;
pub(super) mod compare;
pub(super) mod projects;
pub(super) mod source_jump;
pub(super) mod trigger;
pub(super) use bind::{BuildControl, Project, Report};
pub(super) use dictionary::versions;
use trice_protocol::{framing, trex};
pub(super) use trice_protocol::Event;
#[cfg(test)]
mod framing_tests;
pub(super) use framing::Framing;
mod live;
mod save;
mod demo;
pub(super) use dictionary::{Profile, import};
pub(super) use live::{LEVELS, Live, ProjectReload};
pub(super) use demo::demo;

use super::trp::{Record, Trace};
use anyhow::{Context, Result, bail, ensure};
use mcap::records::{Record as McapRecord, op};
use serial_core::Document;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    path::Path,
    sync::Arc,
};

pub(super) fn demo_profile() -> Result<Arc<Profile>> {
    let til = include_bytes!("xlog/demo-data/til.json");
    Ok(Arc::new(Profile::from_parts(til.to_vec(), b"{}".to_vec(), &dictionary::hash(til))?))
}

const MIB: usize = 1024 * 1024;
const RAW: &str = "/rx/raw";
const EVENTS: &str = "/trice/event";
const MAX_EVENTS: usize = 100_000;
const MAX_RAW: usize = 16 * MIB;
/// Dedicated filter-list key for TypeX0 records, strictly outside 14-bit IDs (`0..=16383`).
pub(super) const EXTENSION_FILTER_ID: u16 = u16::MAX;

#[derive(Clone)]
struct Block {
    ns: u64,
    data: Arc<[u8]>,
}
#[derive(Default, Clone)]
pub(super) struct Capture {
    pub(super) options: trice_protocol::Options,
    pub(super) framing: Framing,
    blocks: Vec<Block>,
    cuts: Vec<usize>, // RX byte offsets at connection boundaries
    events: Vec<(u64, Arc<Event>)>,
    pub(super) profile: Option<Arc<Profile>>,
    pub note: String,
    pub build: String,
}
impl Capture {
    #[cfg(test)]
    pub(super) fn block_count(&self) -> usize {
        self.blocks.len()
    }
}
#[derive(Default)]
struct Reader {
    capture: Capture,
    attachments: BTreeMap<String, Vec<u8>>,
    channels: BTreeMap<u16, String>,
    raw_size: usize,
    expanded: usize,
    records: usize,
    data_end: bool,
    data_crc: Option<(usize, u32)>,
    footer: bool,
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8]> {
    let (head, rest) = input.split_at_checked(count).context("MCAP 记录截断")?;
    *input = rest;
    Ok(head)
}
fn field<'a>(input: &mut &'a [u8]) -> Result<&'a [u8]> {
    let n = u32::from_le_bytes(take(input, 4)?.try_into()?) as usize;
    take(input, n)
}
impl Reader {
    // Only inspect the data section, never seek to offsets supplied by a file.
    fn scan(&mut self, mut input: &[u8], nested: bool) -> Result<()> {
        while !input.is_empty() {
            self.records += 1;
            ensure!(
                self.records <= 500_000 && !self.footer,
                "记录数超限或结尾异常"
            );
            let code = take(&mut input, 1)?[0];
            let size = usize::try_from(u64::from_le_bytes(take(&mut input, 8)?.try_into()?))?;
            let body = take(&mut input, size)?;
            if code == op::FOOTER {
                ensure!(!nested && self.data_end && size == 20, "MCAP 文件尾错误");
                self.footer = true;
                continue;
            }
            if self.data_end {
                continue;
            }
            if code == op::DATA_END {
                ensure!(!nested && size == 4, "MCAP 数据段错误");
                self.data_crc = Some((input.len() + 13, u32::from_le_bytes(body.try_into()?)));
                self.data_end = true;
                continue;
            }
            if code == op::CHANNEL {
                let mut buf = body;
                let id = u16::from_le_bytes(take(&mut buf, 2)?.try_into()?);
                take(&mut buf, 2)?;
                let topic = std::str::from_utf8(field(&mut buf)?)?;
                ensure!(
                    matches!(topic, RAW | EVENTS)
                        && self.channels.get(&id).is_none_or(|s| s == topic),
                    "未知或重复的 XLOG 通道"
                );
                if topic == RAW {
                    field(&mut buf)?;
                    let mut metadata = field(&mut buf)?;
                    ensure!(buf.is_empty(), "RX 通道元数据长度错误");
                    let mut mode = None;
                    let mut cuts = None;
                    let mut options=None;
                    while !metadata.is_empty() {
                        let key = field(&mut metadata)?;
                        let value = field(&mut metadata)?;
                        if key==b"xserial.decoder"{
                            ensure!(options.is_none() && value.len()<=512,"解码选项重复或超限");
                            options=Some(serde_json::from_slice::<trice_protocol::Options>(value)?);
                        }
                        if key == b"xserial.cuts" {
                            ensure!(cuts.is_none() && value.len() <= MAX_EVENTS * 10, "断点信息重复或超限");
                            cuts = Some(serde_json::from_slice::<Vec<usize>>(value)?);
                        }
                        if key == b"xserial.framing" {
                            ensure!(mode.is_none(), "封帧配置重复");
                            mode = Some(Framing::parse(std::str::from_utf8(value)?)?);
                        }
                    }
                    // Legacy XLOG stored only COBS and no channel metadata.
                    let mode = mode.unwrap_or(Framing::Cobs);
                    ensure!(
                        !self.channels.values().any(|v| v == RAW) || self.capture.framing == mode,
                        "RX 封帧配置冲突"
                    );
                    let cuts = cuts.unwrap_or_default();
                    ensure!(!self.channels.values().any(|v| v == RAW) || self.capture.cuts == cuts, "RX 断点不一致");
                    let options=options.unwrap_or_default();
                    ensure!(!self.channels.values().any(|v|v==RAW)||self.capture.options==options,"RX 解码配置冲突");
                    self.capture.options=options;
                    self.capture.cuts = cuts;
                    self.capture.framing = mode;
                }
                self.channels.insert(id, topic.to_owned());
                continue;
            }
            if !matches!(code, op::MESSAGE | op::CHUNK | op::ATTACHMENT) {
                continue;
            }
            if code == op::ATTACHMENT {
                ensure!(!nested && size <= 4 * MIB, "字典附件过大");
                let mut buf = body;
                take(&mut buf, 16)?;
                field(&mut buf)?;
                field(&mut buf)?;
                let len = u64::from_le_bytes(take(&mut buf, 8)?.try_into()?);
                ensure!(
                    buf.len() >= 4 && len == (buf.len() - 4) as u64,
                    "附件长度错误"
                );
            }
            match mcap::parse_record(code, body)? {
                McapRecord::Attachment { header, data, .. } => {
                    ensure!(
                        matches!(
                            header.name.as_str(),
                            "manifest.json" | "til.json" | "li.json"
                        ) && self
                            .attachments
                            .insert(header.name, data.into_owned())
                            .is_none(),
                        "未知或重复附件"
                    );
                }
                McapRecord::Chunk { header, data } => {
                    ensure!(
                        !nested && header.uncompressed_size <= 8 * MIB as u64,
                        "嵌套或超大 MCAP 块"
                    );
                    let n = header.uncompressed_size as usize;
                    self.expanded += n;
                    ensure!(self.expanded <= 96 * MIB, "解压后超过 96 MiB");
                    let decoded = match header.compression.as_str() {
                        "" => data.into_owned(),
                        "zstd" => zstd::bulk::decompress(&data, n)?,
                        _ => bail!("仅支持 Zstd 和未压缩的 XLOG"),
                    };
                    ensure!(
                        decoded.len() == n
                            && (header.uncompressed_crc == 0
                                || header.uncompressed_crc == crc32fast::hash(&decoded)),
                        "日志块长度或 CRC 校验失败"
                    );
                    self.scan(&decoded, true)?;
                }
                McapRecord::Message { header, data } => {
                    let c = &mut self.capture;
                    let seq = header.sequence as usize;
                    match self.channels.get(&header.channel_id).map(String::as_str) {
                        Some(RAW) => {
                            self.raw_size += data.len();
                            ensure!(
                                self.raw_size <= MAX_RAW
                                    && seq == c.blocks.len()
                                    && seq < MAX_EVENTS,
                                "RX 超过 16 MiB / 10 万块或序号不连续"
                            );
                            c.blocks.push(Block {
                                ns: header.log_time,
                                data: Arc::from(data.as_ref()),
                            });
                        }
                        Some(EVENTS) => {
                            ensure!(
                                seq == c.events.len() && seq < MAX_EVENTS && data.len() <= 65536,
                                "事件过大、超过 10 万条或序号不连续"
                            );
                            let mut e: Event = serde_json::from_slice(&data)?;
                            ensure!(
                                e.has_valid_id(),
                                "Trice ID 超出 14 位范围（0..=16383）或与 X0 标记冲突"
                            );
                            if e.level.is_empty() {
                                e.level = "LOG".into()
                            }
                            ensure!(
                                e.level.len() <= 10
                                    && e.level
                                        .chars()
                                        .all(|c| c.is_ascii_alphanumeric() || c == '_'),
                                "日志等级无效"
                            );
                            c.events.push((header.log_time, Arc::new(e)));
                        }
                        _ => bail!("未声明的 MCAP 通道"),
                    }
                }
                _ => unreachable!(),
            }
        }
        Ok(())
    }
}
pub(super) fn open(path: &Path) -> Result<Trace> {
    let capture = read_capture(path)?;
    capture.trace_resolved()
}
fn read_capture(path: &Path) -> Result<Capture> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(64 * MIB as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 64 * MIB, "日志超过 64 MiB");
    let content = bytes
        .strip_prefix(mcap::MAGIC)
        .and_then(|s| s.strip_suffix(mcap::MAGIC))
        .context("无效或截断的 XLOG 文件")?;
    let mut reader = Reader::default();
    reader.scan(content, false)?;
    if let Some((remaining, expected)) = reader.data_crc
        && expected != 0
    {
        let end = mcap::MAGIC.len() + content.len() - remaining;
        ensure!(
            crc32fast::hash(&bytes[..end]) == expected,
            "MCAP 数据段 CRC 校验失败"
        );
    }
    ensure!(reader.footer && reader.raw_size > 0, "缺少文件尾或 RX 数据");
    let mut capture = reader.capture;
    capture.validate_cuts(reader.raw_size)?;
    if !reader.attachments.is_empty() {
        match Profile::parse(reader.attachments) {
            Ok(profile) => {
                capture.build = profile.build.clone();
                capture.profile = Some(Arc::new(profile));
            }
            Err(err) => {
                capture.events.clear();
                capture.note = format!("字典校验失败 · {err} · 仅显示原始数据");
            }
        }
    }
    Ok(capture)
}

fn row(ns: u64, event: Event, payload: std::ops::Range<usize>) -> Result<Record> {
    ensure!(
        event.has_valid_id(),
        "Trice ID 超出 14 位范围（0..=16383）或与 X0 标记冲突"
    );
    let dt = time::OffsetDateTime::from_unix_timestamp_nanos(ns as i128)?;
    let time = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        dt.year(),
        dt.month() as u8,
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second(),
        dt.millisecond()
    );
    Ok(Record {
        time,
        millis: (ns / 1_000_000) as i64,
        // X0 has no ID; keep its filter key outside the validated 14-bit namespace.
        id: if event.is_extension() {
            EXTENSION_FILTER_ID
        } else {
            event.id
        },
        ticks: 0,
        message: event.row_text(),
        event: Some(Box::new(event)),
        payload,
    })
}
impl Capture {
    fn validate_cuts(&self, raw_size: usize) -> Result<()> {
        let mut ends = self.blocks.iter().scan(0usize, |end, block| {
            *end += block.data.len();
            Some(*end)
        });
        for &cut in &self.cuts {
            ensure!(cut > 0 && cut < raw_size && ends.any(|end| end == cut), "无效的 RX 断点");
        }
        Ok(())
    }
    // A single continuous capture can emit the probed prefix exactly once. With
    // cuts, a later segment can identify an earlier short one; retain the prepass.
    pub(super) fn trace_resolved(mut self) -> Result<Trace> {
        if self.cuts.is_empty() {
            self.resolve_profile();
        } else {
            self.resolve();
        }
        self.trace()
    }
    fn resolve_profile(&mut self) {
        let first = self
            .blocks
            .iter()
            .flat_map(|b| b.data.iter().copied())
            .take(self.cuts.first().copied().unwrap_or(81).min(81))
            .take_while(|b| *b != 0)
            .collect::<Vec<_>>();
        if self.cuts.first().copied().unwrap_or_else(|| self.blocks.iter().map(|b| b.data.len()).sum::<usize>()) > first.len()
            && let Some(id) = trex::identity(&first)
        {
            self.build = id.to_owned();
            if self.profile.as_ref().is_some_and(|p| p.build != id) {
                self.events.clear();
                self.profile = None;
                self.note = "设备标识与附件不符 · 仅显示原始数据".into();
            } else if self.profile.is_none() && self.note.is_empty() {
                self.profile = Profile::lookup(id).ok().map(Arc::new);
            }
        } else if let Some(p) = &self.profile {
            self.build = p.build.clone();
            self.note = "手动字典 · 固件版本未经验证".into();
        }
        if let Some(profile)=&mut self.profile && let Err(e)=Profile::configured(profile,self.options){
            self.note=format!("解码配置无效 · {e}");self.profile=None;self.events.clear();
        }
    }

    pub fn resolve(&mut self) {
        self.resolve_profile();
        if self.framing == Framing::Auto
            && let Some(profile) = &self.profile
        {
            let mut decoder = framing::Decoder::default();
            let mut offset = 0;
            for block in &self.blocks {
                if self.cuts.binary_search(&offset).is_ok() {
                    decoder = framing::Decoder::default();
                }
                offset += block.data.len();
                let mut saw_ts16 = false;
                if decoder.feed(&block.data, profile, |event, _| {
                    saw_ts16 |= event.extra.contains_key("ts16");
                    Ok(())
                }).is_err() {
                    break;
                }
                if decoder.mode != Framing::Auto {
                    self.framing = decoder.mode;
                    // The first ts16 can arrive far after framing has locked.
                    if saw_ts16 { break; }
                }
            }
            if self.framing == Framing::Auto {
                self.events.clear();
                self.note = "封帧未确定 · 仅显示 RX，请在 Trice 面板指定封帧方式".into();
            }
        }
    }
    pub fn trace(mut self) -> Result<Trace> {
        if let Some(profile)=&mut self.profile {Profile::configured(profile,self.options)?;}
        let mut raw = Document::default();
        let mut rows = Vec::new();
        let mut ids = BTreeSet::new();
        let mut decoder = framing::Decoder::new(self.framing);
        let mut base = 0;
        let mut decoded = Vec::new();
        let mut text_size = 0;
        for block in &self.blocks {
            if self.cuts.binary_search(&raw.byte_len()).is_ok() {
                base = raw.byte_len();
                decoder = framing::Decoder::new(self.framing);
            }
            raw.append_frame(&block.data);
            if (self.framing != Framing::Auto || self.cuts.is_empty())
                && let Some(profile) = &self.profile
                && let Err(err) = decoder.feed(&block.data, profile, |event, span| {
                    text_size += event.summary_len();
                    ensure!(
                        decoded.len() < MAX_EVENTS && text_size <= 32 * MIB,
                        "解码超过 10 万条或 32 MiB"
                    );
                    decoded.push((event, base + span.start..base + span.end));
                    Ok(())
                })
            {
                self.note = format!("{err} · 仅显示原始数据");
                self.profile = None;
                self.events.clear();
                decoded.clear();
            }
        }
        if self.framing == Framing::Auto && self.profile.is_some() {
            self.framing = decoder.mode;
            if self.framing == Framing::Auto {
                self.events.clear();
                self.note = "封帧未确定 · 仅显示 RX，请在 Trice 面板指定封帧方式".into();
            }
        }
        // Wire + verified dictionary own the projection. Cached events from older
        // decoders may include synthetic tail diagnostics or different metadata.
        if (self.profile.is_none() || self.framing == Framing::Auto) && !self.events.is_empty(){
            for (ns,event) in &self.events{rows.push(row(*ns,(**event).clone(),0..0)?);}
            self.note="事件缓存 · 无法核实字节关联，BIN 可导出完整 RX".into();
        } else if self.profile.is_some() && self.framing != Framing::Auto {
            self.events.clear();
            let offset = base + decoder.consumed();
            // A probe may release several earlier records at once. Match live RX
            // time to the block containing the last byte, not the decision time.
            let mut block = 0;
            let mut end = self.blocks.first().map_or(0, |b| b.data.len());
            for (event, range) in decoded {
                while range.end > end && block + 1 < self.blocks.len() {
                    block += 1;
                    end += self.blocks[block].data.len();
                }
                rows.push(row(self.blocks[block].ns, event, range)?)
            }
            if offset < raw.byte_len() {
                let ns = self.blocks.last().context("缺少 RX")?.ns;
                rows.push(row(
                    ns,
                    Event::issue(if decoder.lost() {
                        "NONE 失步 · 剩余 RX 未解析"
                    } else {
                        "末帧不完整"
                    }),
                    offset..raw.byte_len(),
                )?);
            }
        } else {
            if self.note.is_empty() {
                self.note = "没有匹配的字典 · 仅显示原始数据".into()
            }
            let mut offset = 0;
            for block in &self.blocks {
                let end = offset + block.data.len();
                let msg = super::ui::hexstr(&block.data[..block.data.len().min(64)]);
                rows.push(row(block.ns, Event::issue(msg), offset..end)?);
                offset = end;
            }
        }
        if rows.is_empty() && raw.byte_len() > 0 {
            rows.push(row(
                self.blocks[0].ns,
                Event::issue("仅分隔填充"),
                0..raw.byte_len(),
            )?);
        }
        ensure!(!rows.is_empty(), "没有可查看的数据");
        for r in &rows {
            ids.insert(r.id);
        }
        Ok(Trace {
            serial_csv: false,
            csv_crc: 0,
            csv_warning: String::new(),
            colors: Default::default(),
            source_rows: Vec::new(),
            raw,
            rows,
            ids: ids.into_iter().collect(),
            capture: Some(self),
        })
    }
}

pub(super) fn export(
    trace: &Trace,
    mut out: impl Write,
    format: usize,
    indices: &[usize],
) -> std::io::Result<()> {
    if format == 2 {
        for block in &trace.capture.as_ref().expect("XLOG").blocks {
            out.write_all(&block.data)?;
        }
    } else {
        if format == 1 {
            writeln!(out, "\u{feff}Row,UTC,Level,ID,Message and fields")?;
        }
        for &i in indices {
            let r = &trace.rows[i];
            let identity = if r.is_extension() {
                "X0".into()
            } else {
                r.id.to_string()
            };
            let level = r.event.as_ref().map_or("", |e| e.level.as_str());
            let text = r.event.as_ref().map(|e| e.summary());
            let text = text.as_deref().unwrap_or(&r.message);
            if format == 1 {
                let guard = if text.trim_start().starts_with(['+', '-', '=', '@']) {
                    "'"
                } else {
                    ""
                };
                writeln!(
                    out,
                    "{},{},{},{},\"{}{}\"",
                    i + 1,
                    r.time,
                    level,
                    identity,
                    guard,
                    text.replace('"', "\"\"")
                )?;
            } else {
                writeln!(out, "{}\t{}\t{}\t{}", r.time, level, identity, text)?;
            }
        }
    }
    out.flush()
}

impl Capture {
    pub(super) fn crosses(&self,prev:usize,next:usize)->bool{
        self.cuts.partition_point(|c|*c<=prev)!=self.cuts.partition_point(|c|*c<=next)
    }
}

use super::*;
use mcap::{Attachment, Writer, records::MessageHeader};
use std::{io::BufWriter, path::PathBuf};

impl Capture {
    pub fn save(mut self, mut path: PathBuf, compact: bool) -> Result<String> {
        ensure!(!self.blocks.is_empty(), "尚未采集 RX");
        if path.extension().is_none() {
            path.set_extension("xlog");
        }
        ensure!(
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xlog")),
            "请选择 .xlog 文件名"
        );
        ensure!(!path.try_exists()?, "文件已存在，请使用新文件名");
        let total_raw: usize = self.blocks.iter().map(|b| b.data.len()).sum();
        ensure!(
            total_raw <= MAX_RAW && self.blocks.len() <= MAX_EVENTS,
            "录制数据超过 16 MiB / 10 万块上限，无法保存为可复盘的 .xlog"
        );
        self.validate_cuts(total_raw)?;
        self.resolve();
        // Cache an immutable snapshot independently of the live preview or its filters.
        if self.framing != Framing::Auto
            && !compact
            && self.events.is_empty()
            && self.profile.is_some()
        {
            let trace = self.clone().trace()?;
            ensure!(
                trace.capture.as_ref().is_some_and(|c| c.profile.is_some()),
                "构建变化或事件超限，请保存紧凑版保留 RX"
            );
            let mut block = 0;
            let mut end = self.blocks[0].data.len();
            for row in trace.rows {
                if row.event.as_ref().is_some_and(|e|e.level=="RAW"&&matches!(e.message.as_str(),"末帧不完整"|"NONE 失步 · 剩余 RX 未解析")){continue}
                while row.payload.end > end && block + 1 < self.blocks.len() {
                    block += 1;
                    end += self.blocks[block].data.len();
                }
                if let Some(event) = row.event {
                    self.events.push((self.blocks[block].ns, Arc::from(event)));
                }
            }
        }
        let dir = path.parent().context("请选择可写目录")?;
        let mut planned = self
            .blocks
            .iter()
            .map(|b| b.data.len() as u64 + 64)
            .sum::<u64>();
        if let Some(p) = &self.profile {
            planned += p.files.values().map(|v| v.len() as u64 + 128).sum::<u64>();
        }
        if !compact {
            for (_, event) in &self.events {
                planned += serde_json::to_vec(event.as_ref())?.len() as u64 + 64;
            }
        }
        super::super::archive::preflight(dir, planned)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        let mut writer = Writer::new(BufWriter::new(temp.as_file_mut()))?;
        let start = self.blocks[0].ns;
        if let Some(p) = &self.profile {
            for (name, data) in &p.files {
                writer.attach(&Attachment {
                    log_time: start,
                    create_time: start,
                    name: name.clone(),
                    media_type: "application/json".into(),
                    data: std::borrow::Cow::Borrowed(data),
                })?;
            }
        }
        let mut meta = BTreeMap::from([("xserial.framing".to_owned(), self.framing.code().to_owned())]);
        if !self.cuts.is_empty() {
            meta.insert("xserial.cuts".to_owned(), serde_json::to_string(&self.cuts)?);
        }
        if self.options!=trice_protocol::Options::default(){
            meta.insert("xserial.decoder".into(),serde_json::to_string(&self.options)?);
        }
        let raw = writer.add_channel(0, RAW, "application/octet-stream", &meta)?;
        let events = if !compact && !self.events.is_empty() {
            Some(writer.add_channel(0, EVENTS, "json", &BTreeMap::new())?)
        } else {
            None
        };
        let mut records: Vec<_> = self
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.ns, raw, i))
            .collect();
        if let Some(channel) = events {
            records.extend(
                self.events
                    .iter()
                    .enumerate()
                    .map(|(i, (t, _))| (*t, channel, i)),
            );
        }
        // Merge by observation order while keeping each channel's own sequence intact.
        if self.blocks.windows(2).all(|w| w[0].ns <= w[1].ns)
            && self.events.windows(2).all(|w| w[0].0 <= w[1].0)
        {
            records.sort_unstable();
        }
        for (ns, channel_id, i) in records {
            let encoded;
            let data = if channel_id == raw {
                self.blocks[i].data.as_ref()
            } else {
                ensure!(
                    self.events[i].1.has_valid_id(),
                    "Trice ID 超出 14 位范围（0..=16383）或与 X0 标记冲突"
                );
                encoded = serde_json::to_vec(&*self.events[i].1)?;
                ensure!(encoded.len() <= 65536, "事件超过 64 KiB，请保存紧凑版");
                encoded.as_slice()
            };
            writer.write_to_known_channel(
                &MessageHeader {
                    channel_id,
                    sequence: u32::try_from(i)?,
                    log_time: ns,
                    publish_time: ns,
                },
                data,
            )?;
        }
        writer.finish()?;
        writer.into_inner().flush()?;
        temp.as_file().sync_all()?;
        ensure!(
            temp.as_file().metadata()?.len() <= 64 * MIB as u64,
            "日志超过 64 MiB"
        );
        temp.persist_noclobber(&path).map_err(|e| e.error)?;
        let mode = if self.profile.is_none() {
            "仅 RX · 无匹配字典"
        } else if self.framing == Framing::Auto {
            "RX 和字典 · 封帧未确定"
        } else if compact {
            "紧凑版"
        } else {
            "分享版"
        };
        Ok(format!("已保存{mode} · {}", path.display()))
    }
}

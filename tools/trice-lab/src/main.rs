//! Offline MCAP experiment. Only consume fixtures from this lab.
use mcap::{Attachment, MessageStream, Summary, WriteOptions, records::MessageHeader};
use std::{
    env, fs,
    io::{BufWriter, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const ATTACHMENTS: [&str; 3] = ["manifest.json", "til.json", "li.json"];
const RAW: &str = "/rx/raw";
const EVENTS: &str = "/trice/event";

fn pack(dir: &Path, file: &Path, compact: bool, compressed: bool) -> Result<()> {
    let blocks: Vec<[u64; 2]> = serde_json::from_slice(&fs::read(dir.join("blocks.json"))?)?;
    let raw = fs::read(dir.join("capture.bin"))?;
    let mut input = raw.as_slice();
    let options = WriteOptions::new().compression(compressed.then_some(mcap::Compression::Zstd));
    let mut writer = options.create(BufWriter::new(fs::File::create_new(file)?))?;
    let start = blocks.first().ok_or("empty capture")?[0];
    for name in ATTACHMENTS {
        writer.attach(&Attachment {
            log_time: start,
            create_time: start,
            name: name.into(),
            media_type: "application/json".into(),
            data: fs::read(dir.join(name))?.into(),
        })?;
    }
    let rx = writer.add_channel(0, RAW, "application/octet-stream", &Default::default())?;
    // Index transport blocks independently. One read may contain a partial frame,
    // many events, or only bytes that the decoder rejects.
    let mut records = Vec::with_capacity(blocks.len());
    for (i, [time, len]) in blocks.iter().copied().enumerate() {
        let (data, rest) = input
            .split_at_checked(usize::try_from(len)?)
            .ok_or("short block")?;
        input = rest;
        records.push((time, rx, i, data));
    }
    if !input.is_empty() {
        return Err("unrecorded bytes".into());
    }
    let events;
    if !compact {
        let decoded = writer.add_channel(0, EVENTS, "json", &Default::default())?;
        let times: Vec<u64> = serde_json::from_slice(&fs::read(dir.join("event_times.json"))?)?;
        events = fs::read_to_string(dir.join("events.ndjson"))?;
        let mut lines = events.lines();
        for (i, time) in times.into_iter().enumerate() {
            let line = lines.next().ok_or("missing event")?;
            records.push((time, decoded, i, line.as_bytes()));
        }
        if lines.next().is_some() {
            return Err("missing event time".into());
        }
        records.sort_unstable_by_key(|&(t, ch, i, _)| (t, ch, i));
    }
    for (log_time, channel_id, i, data) in records {
        writer.write_to_known_channel(
            &MessageHeader {
                channel_id,
                sequence: u32::try_from(i)?,
                log_time,
                publish_time: log_time,
            },
            data,
        )?;
    }
    writer.finish()?;
    writer.into_inner().flush()?;
    Ok(())
}

fn unpack(file: &Path, dir: &Path) -> Result<()> {
    let bytes = fs::read(file)?;
    let summary = Summary::read(&bytes)?.ok_or("missing summary")?;
    fs::create_dir(dir)?;
    for item in &summary.attachment_indexes {
        let attachment = mcap::read::attachment(&bytes, item)?;
        let name = ATTACHMENTS
            .iter()
            .find(|&&n| n == attachment.name)
            .ok_or("unknown attachment")?;
        fs::File::create_new(dir.join(name))?.write_all(&attachment.data)?;
    }
    if summary.attachment_indexes.len() != ATTACHMENTS.len() {
        return Err("incomplete attachments".into());
    }
    let mut raw = BufWriter::new(fs::File::create_new(dir.join("capture.bin"))?);
    let mut events = BufWriter::new(fs::File::create_new(dir.join("events.ndjson"))?);
    let mut times = [Vec::new(), Vec::new()];
    let mut blocks = Vec::new();
    for record in MessageStream::new(&bytes)? {
        let msg = record?;
        let stream = match msg.channel.topic.as_str() {
            RAW => {
                raw.write_all(&msg.data)?;
                blocks.push([msg.log_time, msg.data.len() as u64]);
                0
            }
            EVENTS => {
                serde_json::from_slice::<serde_json::Value>(&msg.data)?;
                events.write_all(&msg.data)?;
                events.write_all(b"\n")?;
                1
            }
            _ => return Err("unexpected channel".into()),
        };
        if msg.sequence as usize != times[stream].len() {
            return Err("sequence gap".into());
        }
        times[stream].push(msg.log_time);
    }
    raw.flush()?;
    events.flush()?;
    if blocks.is_empty() {
        return Err("missing raw stream".into());
    }
    fs::write(dir.join("blocks.json"), serde_json::to_vec(&blocks)?)?;
    fs::write(dir.join("event_times.json"), serde_json::to_vec(&times[1])?)?;
    let mut indexed = 0;
    for chunk in &summary.chunk_indexes {
        for (channel, entries) in summary.read_message_indexes(&bytes, chunk)? {
            indexed += entries.len();
            let entry = entries.get(entries.len() / 2).ok_or("empty index")?;
            let msg = summary.seek_message(&bytes, chunk, entry)?;
            let stream = usize::from(channel.topic == EVENTS);
            if msg.channel.id != channel.id
                || times[stream].get(msg.sequence as usize) != Some(&msg.log_time)
                || msg.log_time != entry.log_time
            {
                return Err("seek mismatch".into());
            }
        }
    }
    if indexed != times[0].len() + times[1].len() {
        return Err("incomplete index".into());
    }
    println!(
        "blocks={} events={} indexed={indexed} chunks={}",
        times[0].len(),
        times[1].len(),
        summary.chunk_indexes.len()
    );
    Ok(())
}

// Read a shared capture without the Trice executable or any local dictionary.
fn view(file: &Path) -> Result<()> {
    let bytes = fs::read(file)?;
    let mut out = BufWriter::new(std::io::stdout().lock());
    let mut found = false;
    for record in MessageStream::new(&bytes)? {
        let msg = record?;
        if msg.channel.topic == EVENTS {
            let row: serde_json::Value = serde_json::from_slice(&msg.data)?;
            writeln!(
                out,
                "{}  [{}]  {}",
                msg.log_time,
                row["level"].as_str().unwrap_or("-"),
                row["message"].as_str().ok_or("missing message")?.trim_end()
            )?;
            found = true;
        }
    }
    if !found {
        return Err("no cached events, decode the raw capture first".into());
    }
    out.flush()?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [action, file] if action == "view" => view(file.as_ref()),
        [action, from, to] if action == "pack" || action == "plain" || action == "compact" => pack(
            from.as_ref(),
            to.as_ref(),
            action == "compact",
            action != "plain",
        ),
        [action, from, to] if action == "unpack" => unpack(from.as_ref(), to.as_ref()),
        _ => Err("expected view FILE, pack|plain|compact DIR FILE or unpack FILE DIR".into()),
    }
}

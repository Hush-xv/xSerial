//! File-only worker: the only transport constructor used is virtual_pair.
use anyhow::{Context, Result, bail, ensure};
use serial_app::transport::{Event, Link, virtual_pair};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
    sync::mpsc::TryRecvError,
    thread,
    time::{Duration, Instant},
};
use trice_protocol::{
    CountedFormat, Decoder, Dictionary, Extension, Framing, Options, StampDeltas,
};

fn next(link: &Link) -> Result<Event> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match link.try_event() {
            Ok(Event::End(why)) => bail!("link ended: {why}"),
            Ok(Event::Line(..)) => bail!("line fault"),
            Ok(event) => return Ok(event),
            Err(TryRecvError::Empty) if Instant::now() < deadline => {
                thread::sleep(Duration::from_micros(100))
            }
            Err(err) => bail!("virtual link unavailable: {err}"),
        }
    }
}

fn virtual_rx(data: &[u8]) -> Result<Vec<Vec<u8>>> {
    let (tx, rx) = virtual_pair()?;
    ensure!(matches!(next(&tx)?, Event::Open) && matches!(next(&rx)?, Event::Open));
    let mut blocks = vec![];
    let mut pos = 0;
    for size in [1, 7, 17, 257, 4093].into_iter().cycle() {
        let end = data.len().min(pos + size);
        ensure!(tx.send(data[pos..end].to_vec()), "TX rejected at {pos}");
        ensure!(
            matches!(next(&tx)?, Event::Written(_, n) if n == end - pos),
            "short write at {pos}"
        );
        while pos < end {
            let Event::Rx(_, block) = next(&rx)? else {
                bail!("missing RX")
            };
            ensure!(
                !block.is_empty() && data[pos..end].starts_with(&block),
                "RX mismatch at {pos}"
            );
            pos += block.len();
            blocks.push(block);
        }
        if pos == data.len() {
            break;
        }
    }
    Ok(blocks)
}

#[derive(PartialEq)]
struct Row {
    span: std::ops::Range<usize>,
    json: String,
    jump: bool,
}

fn decode<'a>(
    blocks: impl IntoIterator<Item = &'a [u8]>,
    dict: &Dictionary,
    mode: Framing,
    len: usize,
) -> Result<Vec<Row>> {
    let mut decoder = Decoder::new(mode);
    let mut rows = vec![];
    for block in blocks {
        decoder.feed(block, dict, |event, span| {
            ensure!(event.level != "RAW", "raw at {span:?}: {}", event.message);
            ensure!(
                event.summary_len() == event.summary().len(),
                "summary budget at {span:?}"
            );
            rows.push(Row {
                span,
                json: event.log_json(dict, true)?,
                jump: event.extra.contains_key("cycle_jump"),
            });
            Ok(())
        })?;
    }
    ensure!(
        decoder.consumed() == len,
        "consumed {} of {len}",
        decoder.consumed()
    );
    ensure!(!rows.is_empty(), "empty decode");
    Ok(rows)
}

fn chunks(mut data: &[u8], size: usize) -> impl Iterator<Item = &[u8]> {
    let mut seed = 1337_u32;
    std::iter::from_fn(move || {
        if data.is_empty() {
            return None;
        }
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = if size == 0 {
            1 + (seed as usize % 997)
        } else {
            size
        };
        let (part, rest) = data.split_at(n.min(data.len()));
        data = rest;
        Some(part)
    })
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let file = PathBuf::from(args.next().context("input")?);
    let dir = PathBuf::from(args.next().context("dictionary")?);
    let mode = Framing::parse(&args.next().context("framing")?.to_string_lossy())?;
    let big = args.next().context("order")? == "big";
    let meta = args.next();
    let vector = args.next();
    let counted = match vector.as_ref().and_then(|s| s.to_str()) {
        None => None,
        Some("%s") => Some(CountedFormat::Text),
        Some("%x") => Some(CountedFormat::Lower),
        Some("%X") => Some(CountedFormat::Upper),
        Some("% X") => Some(CountedFormat::SpacedUpper),
        Some("%q") => Some(CountedFormat::Quoted),
        _ => bail!("invalid byte format"),
    };
    let dict = Dictionary::configured(
        String::new(),
        &fs::read(dir.join("til.json"))?,
        &fs::read(dir.join("li.json"))?,
        Options {
            big,
            counted,
            signed_radix: vector.is_some(),
            extension: Extension::Text,
            ..Default::default()
        },
    )?;
    let bytes = fs::read(file)?;
    let len = bytes.len();
    ensure!(len > 0 && len <= 16 * 1024 * 1024);
    if vector.is_some() {
        let mut decoder = Decoder::new(mode);
        let mut clock = StampDeltas::default();
        let mut jumps = vec![];
        let mut index = 0;
        for block in virtual_rx(&bytes)? {
            decoder.feed(&block, &dict, |event, _| {
                ensure!(event.level != "RAW", "{}", event.message);
                if let Some(n) = event.extra.get("suspected_missing") {
                    jumps.push((index, n.as_u64().context("missing count")?));
                }
                println!("{}", event.log_json_with_deltas(&dict, true, &mut clock)?);
                index += 1;
                Ok(())
            })?;
        }
        ensure!(
            decoder.consumed() == len && jumps == [(4, 2)],
            "cycle {jumps:?}"
        );
        fs::write(meta.context("vector diagnostics")?, format!("{jumps:?}"))?;
        return Ok(());
    }
    let reference = decode(bytes.chunks(65536), &dict, mode, len)?;
    for framing in [mode, Framing::Auto] {
        for size in [1, 2, 3, 4, 7, 16, 17, 64, 256, 4096, 0, len] {
            let rows = decode(chunks(&bytes, size), &dict, framing, len)
                .with_context(|| format!("{framing:?} split {size}"))?;
            ensure!(
                rows == reference,
                "{framing:?} split {size} differs at {:?}",
                rows.iter().zip(&reference).position(|(a, b)| a != b)
            );
        }
    }
    let jumps: Vec<_> = reference
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.jump.then_some(i))
        .collect();
    ensure!(jumps.is_empty(), "unexpected cycle jump {jumps:?}");
    if let Some(meta) = meta {
        fs::write(
            meta,
            format!("{{\"chunks\":12,\"auto\":true,\"cycle_jumps\":{jumps:?}}}"),
        )?;
    }
    let rx = virtual_rx(&bytes)?;
    ensure!(
        decode(rx.iter().map(Vec::as_slice), &dict, mode, len)? == reference,
        "virtual RX differs"
    );
    ensure!(
        decode(rx.iter().map(Vec::as_slice), &dict, Framing::Auto, len)? == reference,
        "virtual auto differs"
    );
    if !mode.unframed() {
        let mut damaged = Decoder::new(mode);
        let mut recovered = vec![];
        damaged.feed(&[2, 0], &dict, |e, _| {
            ensure!(e.level == "RAW", "bad packet accepted");
            recovered.push(e.level);
            Ok(())
        })?;
        ensure!(recovered.len() == 1, "missing corruption diagnostic");
        recovered.clear();
        damaged.feed(&bytes, &dict, |e, _| {
            recovered.push(e.log_json(&dict, true)?);
            Ok(())
        })?;
        ensure!(
            reference.iter().map(|r| &r.json).eq(&recovered),
            "recovery differs"
        );
    }
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in reference {
        writeln!(out, "{}", line.json)?;
    }
    out.flush()?;
    Ok(())
}

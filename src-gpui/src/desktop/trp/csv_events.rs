//! Join recorder diagnostics only at exact byte boundaries of the matching volume.
use serial_core::numeric::{OVERFLOW, RX_ERROR};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read},
    path::Path,
};

pub(in crate::desktop) fn identity(path: &Path) -> Option<(&str, u64)> {
    if !path.extension()?.eq_ignore_ascii_case("csv") {
        return None;
    }
    let (key, part) = path.file_stem()?.to_str()?.rsplit_once("-part")?;
    let (stamp, seq) = key.strip_prefix("xserial-")?.split_once('-')?;
    stamp.parse::<u128>().ok()?;
    seq.parse::<usize>().ok()?;
    let n = part.parse::<u64>().ok()?;
    (n > 0 && part == format!("{n:06}")).then_some((key, n))
}

// Pre-local-offset recordings only have a cumulative byte count. Without all
// preceding parts it cannot be converted reliably, even if timestamps match.
fn legacy_base(path: &Path, key: &str, part: u64) -> Option<u64> {
    let mut total = 0u64;
    for n in 1..part {
        let file = path.with_file_name(format!("{key}-part{n:06}.csv"));
        let meta = file.symlink_metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        total = total.checked_add(meta.len())?;
    }
    Some(total)
}

pub(super) fn offsets(path: &Path, csv: &[u8]) -> BTreeMap<u64, u8> {
    let mut result = BTreeMap::new();
    let Some((key, part)) = identity(path) else {
        return result;
    };
    let sidecar = path.with_file_name(format!("{key}.events.txt"));
    let Ok(meta) = sidecar.symlink_metadata() else {
        return result;
    };
    if !meta.is_file() {
        return result;
    }
    let Ok(file) = fs::File::open(sidecar) else {
        return result;
    };
    // Bound each line and snapshot the length, even while a recorder appends.
    let mut reader = BufReader::new(file.take(meta.len()));
    let mut raw = Vec::with_capacity(512);
    let mut skipping = false;
    let mut base = None;
    loop {
        raw.clear();
        match reader.by_ref().take(512).read_until(b'\n', &mut raw) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if !raw.ends_with(b"\n") {
            skipping = true;
            continue;
        }
        if std::mem::take(&mut skipping) {
            continue;
        }
        let Ok(line) = std::str::from_utf8(&raw) else {
            continue;
        };
        let field = |prefix: &str| {
            line.split_ascii_whitespace()
                .find_map(|s| s.strip_prefix(prefix))
        };
        let number = |prefix| field(prefix)?.parse::<u64>().ok();
        let (Some(_), Some(stored), Some(flags)) = (
            number("time_ms="),
            number("stored_bytes="),
            field("flags=0x").and_then(|s| u32::from_str_radix(s, 16).ok()),
        ) else {
            continue;
        };
        let offset = match (field("part="), field("offset=")) {
            (None, None) => base
                .get_or_insert_with(|| legacy_base(path, key, part))
                .and_then(|start| stored.checked_sub(start)),
            (Some(_), Some(_)) if number("part=") == Some(part) => number("offset="),
            _ => None,
        };
        if let Some(pos) = offset
            && pos < csv.len() as u64
            && (pos == 0 || csv[pos as usize - 1] == b'\n')
        {
            // A valid CSV is already limited to 500,000 rows.
            if result.len() > 500_001 {
                break;
            }
            *result.entry(pos).or_default() |= if flags == 0 { OVERFLOW } else { RX_ERROR };
        }
    }
    result
}

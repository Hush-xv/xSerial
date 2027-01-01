use super::{Document, File, Path, Read, Record, Trace, Write, color_messages};
use regex::Regex;

pub(crate) fn direction(id: u16) -> &'static str {
    match id {
        0 => "RX",
        1 => "TX",
        2 => "SYS",
        _ => "—",
    }
}

#[derive(Default)]
struct Clock {
    previous: Option<i64>,
    day: i64,
}

impl Clock {
    fn parse(&mut self, stamp: &str, system: bool) -> Option<i64> {
        let (date, clock) = stamp
            .split_once([' ', 'T'])
            .map_or((None, stamp), |(d, c)| (Some(d), c));
        let (hms, sub) = clock.split_once(['.', ',']).unwrap_or((clock, ""));
        if !sub.bytes().all(|b| b.is_ascii_digit()) || hms.split(':').count() != 3 {
            return None;
        }
        let mut parts = hms.split(':');
        let ms = sub
            .bytes()
            .take(3)
            .zip([100, 10, 1])
            .map(|(b, m)| u16::from(b - b'0') * m)
            .sum();
        let t = time::Time::from_hms_milli(
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            ms,
        )
        .ok()?;
        let mut day = self.day;
        if let Some(date) = date {
            let mut fields = date.split(['-', '/']);
            let date = time::Date::from_calendar_date(
                fields.next()?.parse().ok()?,
                time::Month::try_from(fields.next()?.parse::<u8>().ok()?).ok()?,
                fields.next()?.parse().ok()?,
            )
            .ok()?;
            day = date.midnight().assume_utc().unix_timestamp() * 1000;
        }
        let mut value = day
            + ((t.hour() as i64 * 60 + t.minute() as i64) * 60 + t.second() as i64) * 1000
            + ms as i64;
        if date.is_none() && self.previous.is_some_and(|prev| prev - value > 43_200_000) {
            day += 86_400_000;
            value += 86_400_000;
        }
        if !system {
            self.previous = Some(value);
            self.day = day;
        }
        Some(value)
    }
}

pub(super) fn load(path: &Path, limit: u64) -> Result<Trace, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("文本日志超过 64 MiB，请分段打开".into());
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    if bytes.contains(&0) {
        return Err("文件含空字节，请选择 UTF-8 或 GBK 文本日志".into());
    }
    let utf8 = std::str::from_utf8(bytes).is_ok();
    let stamp=Regex::new(r"^\s*\[?((?:[0-9]{4}[-/][0-9]{2}[-/][0-9]{2}[ T])?[0-9]{2}:[0-9]{2}:[0-9]{2}(?:[.,][0-9]{1,9})?)\]?\s*").map_err(|e|e.to_string())?;
    let dir = Regex::new(r"(?i)^\s*(?:[↓↑]\s*)?(?:\[(RX|TX|SYS)\]|(RX|TX|SYS)(?:\s|:|$))\s*:?\s*")
        .map_err(|e| e.to_string())?;
    let mut raw = Document::default();
    let mut rows = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    let mut clock = Clock::default();
    for (i, line) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
        if i >= 500_000 {
            return Err("文本日志超过 50 万行，请分段打开".into());
        }
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let s = if utf8 {
            std::borrow::Cow::Borrowed(std::str::from_utf8(line).map_err(|e| e.to_string())?)
        } else {
            encoding_rs::GBK
                .decode_without_bom_handling_and_without_replacement(line)
                .ok_or_else(|| format!("第 {} 行不是有效的 UTF-8 或 GBK 文本", i + 1))?
        };
        if s.len() > 256 * 1024 {
            return Err(format!("第 {} 行超过 256 KiB，请拆分长行后打开", i + 1));
        }
        let mut body = s.as_ref();
        let mut time = String::new();
        let mut id = 3;
        if let Some(m) = stamp.captures(body) {
            time = m[1].replace('T', " ");
            body = &body[m[0].len()..];
        }
        if let Some(m) = dir.captures(body) {
            id = match m
                .get(1)
                .or_else(|| m.get(2))
                .map(|v| v.as_str().to_ascii_uppercase())
                .as_deref()
            {
                Some("RX") => 0,
                Some("TX") => 1,
                _ => 2,
            };
            body = &body[m[0].len()..];
        }
        let millis = if time.is_empty() {
            0
        } else {
            clock
                .parse(&time, id == 2)
                .ok_or_else(|| format!("第 {} 行时间无效 · {time}", i + 1))?
        };
        let start = raw.byte_len();
        // Prefixes are ASCII except for optional UTF-8 arrows and whitespace.
        let prefix = if utf8 {
            s.len() - body.len()
        } else {
            encoding_rs::GBK.encode(&s[..s.len() - body.len()]).0.len()
        };
        let payload = line
            .get(prefix..)
            .ok_or_else(|| format!("第 {} 行编码不一致", i + 1))?;
        if !payload.is_empty() {
            raw.append_frame(payload);
        }
        rows.push(Record {
            wave: None,
            time,
            millis,
            ticks: 0,
            id,
            event: None,
            message: body.to_owned(),
            payload: start..raw.byte_len(),
        });
        ids.insert(id);
    }
    if rows.is_empty() {
        return Err("日志为空".into());
    }
    Ok(Trace {
        text_encoding: Some(if utf8 { "UTF-8" } else { "GBK" }),
        serial_csv: false,
        colors: color_messages(&mut rows, &raw, false),
        csv_crc: 0,
        csv_cuts: Vec::new(),
        csv_warning: String::new(),
        source_rows: Vec::new(),
        rows,
        ids: ids.into_iter().collect(),
        capture: None,
        raw,
    })
}

pub(super) fn export(
    data: &Trace,
    mut out: impl Write,
    format: usize,
    indices: &[usize],
) -> std::io::Result<()> {
    if format == 1 {
        writeln!(out, "\u{feff}Row,Timestamp,Direction,Message,HEX")?;
    }
    for &i in indices {
        let r = &data.rows[i];
        match format {
            0 => {
                if !r.time.is_empty() {
                    write!(out, "[{}] ", r.time)?;
                }
                if r.id < 3 {
                    write!(out, "[{}] ", direction(r.id))?;
                }
                writeln!(out, "{}", r.message)?;
            }
            1 => {
                let guard = if r.message.trim_start().starts_with(['=', '+', '-', '@']) {
                    "'"
                } else {
                    ""
                };
                writeln!(
                    out,
                    "{},\"{}\",{},\"{}{}\",\"{}\"",
                    data.row_number(i),
                    r.time.replace('"', "\"\""),
                    direction(r.id),
                    guard,
                    r.message.replace('"', "\"\""),
                    super::super::ui::hexstr(&data.payload(i))
                )?;
            }
            _ => out.write_all(&data.payload(i))?,
        }
    }
    out.flush()
}

// A bare apostrophe is ambiguous in older files. Guard spreadsheet formulas
// with a tagged prefix and escape the prefix itself for lossless re-export.
const WAVE_GUARD: &str = "'xSerial:wave:";

fn guard_wave_label(label: &str) -> bool {
    label.trim_start().starts_with(['+', '-', '=', '@']) || label.starts_with(WAVE_GUARD)
}

pub(crate) fn quote_wave_label(label: &str) -> String {
    let guard = if guard_wave_label(label) { WAVE_GUARD } else { "" };
    format!("\"{guard}{}\"", label.replace('"', "\"\""))
}

// Text CSV is a separate schema. Never reinterpret damaged wire CSV as text.
fn cells(mut s: &str) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    loop {
        if fields.len() == 256 {
            return None;
        }
        if let Some(mut tail) = s.strip_prefix('"') {
            let mut field = String::new();
            loop {
                let (part, rest) = tail.split_once('"')?;
                field.push_str(part);
                if let Some(more) = rest.strip_prefix('"') {
                    field.push('"');
                    tail = more;
                } else {
                    s = rest;
                    break;
                }
            }
            fields.push(field);
        } else {
            let end = s.find(',').unwrap_or(s.len());
            fields.push(s[..end].to_owned());
            s = &s[end..];
        }
        if s.is_empty() {
            return Some(fields);
        }
        s = s.strip_prefix(',')?;
    }
}

pub(super) fn read_csv(bytes: &[u8]) -> Result<Trace, String> {
    let s = std::str::from_utf8(bytes).map_err(|_| "文本 CSV 需要 UTF-8 编码")?;
    let mut lines = s.trim_start_matches('\u{feff}').lines();
    let header = cells(
        lines
            .next()
            .filter(|line| line.len() <= 64 * 1024)
            .ok_or("CSV 缺少表头或表头过长")?,
    )
    .ok_or("CSV 表头无效")?;
    let find = |keys: &[&str]| {
        header
            .iter()
            .position(|v| keys.iter().any(|k| v.trim().eq_ignore_ascii_case(k)))
    };
    let time_col = find(&["time", "timestamp", "time_ms", "时间", "时间戳"])
        .ok_or("CSV 需要 time、timestamp 或 time_ms 时间列")?;
    let wave = header.iter().take(6).map(String::as_str).eq([
        "time_ms",
        "direction",
        "source_row",
        "channel",
        "value",
        "unit",
    ]);
    let ns_col = find(&["time_ns"]);
    let segment_col = find(&["segment_id"]);
    let gap_col = find(&["gap_before"]);
    let reason_col = find(&["gap_reason"]);
    let dir_col = find(&["direction", "dir", "方向"]);
    let msg_col = find(&["message", "text", "content", "内容", "日志内容"]);
    let hex_col = find(&["hex"]);
    if header.len() < 2 || (msg_col.is_none() && (hex_col.is_some() || find(&["length"]).is_some()))
    {
        return Err(
            "串口 CSV 表头应为 time_ms,direction,length,hex 或 time,direction,length,hex".into(),
        );
    }
    let mut raw = Document::default();
    let mut clock = Clock::default();
    let mut rows = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    let mut source_rows = Vec::new();
    for (j, line) in lines.enumerate() {
        if j >= 500_000 || line.len() > 256 * 1024 || raw.byte_len() > 64 * 1024 * 1024 {
            return Err("CSV 超出 50 万行、单行 256 KiB 或载荷 64 MiB 限制".into());
        }
        let bad = || format!("CSV 第 {} 行 · 请检查时间、方向、引号和列数", j + 2);
        let mut values = cells(line)
            .filter(|v| v.len() == header.len())
            .ok_or_else(bad)?;
        let id = match dir_col
            .map(|i| values[i].trim().to_ascii_uppercase())
            .as_deref()
        {
            Some("RX" | "↓ RX") => 0,
            Some("TX" | "↑ TX") => 1,
            Some("SYS") => 2,
            None | Some("—" | "") => 3,
            _ => return Err(bad()),
        };
        let stamp = values[time_col].trim();
        let (time, millis) = if stamp.is_empty() {
            (String::new(), 0)
        } else if let Ok(n) = stamp.parse::<u64>() {
            let dt = time::OffsetDateTime::from_unix_timestamp_nanos(n as i128 * 1_000_000)
                .map_err(|_| bad())?;
            let clock = super::super::simulation::clock_text(n);
            (
                if n < 86_400_000 {
                    clock
                } else {
                    format!("{} {clock}", dt.date())
                },
                n as i64,
            )
        } else {
            (
                stamp.replace('T', " "),
                clock.parse(stamp, id == 2).ok_or_else(bad)?,
            )
        };
        let mut time = time;
        let wave_row = if wave {
            for col in [3, 5] {
                if values[col].strip_prefix(WAVE_GUARD).is_some_and(guard_wave_label) {
                    values[col].drain(..WAVE_GUARD.len());
                }
            }
            if let Some(col) = ns_col {
                let ns = values[col].parse::<u64>().map_err(|_| bad())?;
                if (ns / 1_000_000) as i64 != millis {
                    return Err(bad());
                }
                if !ns.is_multiple_of(1_000_000) {
                    time.push_str(&format!("{:06}", ns % 1_000_000));
                }
            }
            let value = values[4].parse::<f64>().map_err(|_| bad())?;
            if values[3].is_empty() || !value.is_finite() {
                return Err(bad());
            }
            let segment = segment_col
                .map(|k| values[k].parse::<usize>())
                .transpose()
                .map_err(|_| bad())?
                .unwrap_or_default();
            let mut reasons = 0;
            if let Some(col) = reason_col {
                for bit in 0..8 {
                    let key = super::super::trend::reasons(1 << bit, true);
                    if values[col].split('|').any(|k| k == key) {
                        reasons |= 1 << bit
                    }
                }
            }
            if reasons == 0 && gap_col.is_some_and(|k| values[k] == "1") {
                reasons = serial_core::numeric::DISCONNECT;
            }
            Some(Box::new(super::WaveRow {
                name: values[3].clone(),
                unit: values[5].clone(),
                value,
                segment,
                reasons,
                hex: false,
            }))
        } else {
            None
        };
        let message = if wave {
            format!("{}={}", values[3], values[4])
        } else if let Some(col) = msg_col {
            values[col].clone()
        } else {
            let mut body = String::new();
            for (k, value) in values.iter().enumerate() {
                if k == time_col || Some(k) == dir_col {
                    continue;
                }
                if body.len() + header[k].len() + value.len() > 256 * 1024 {
                    return Err(bad());
                }
                if !body.is_empty() {
                    body.push(' ')
                }
                body.push_str(&header[k]);
                body.push('=');
                body.push_str(value);
            }
            body
        };
        let start = raw.byte_len();
        if let Some(k) = hex_col {
            let payload = values[k]
                .split_ascii_whitespace()
                .map(|token| u8::from_str_radix(token, 16).map_err(|_| bad()))
                .collect::<Result<Vec<_>, _>>()?;
            if !payload.is_empty() {
                raw.append_frame(&payload);
            }
        } else if !message.is_empty() {
            raw.append_frame(message.as_bytes());
        }
        ids.insert(id);
        rows.push(Record {
            wave: wave_row,
            time,
            millis,
            id,
            ticks: 0,
            event: None,
            message,
            payload: start..raw.byte_len(),
        });
        source_rows.push(if wave {
            values[2].parse().unwrap_or(j + 2)
        } else {
            j + 2
        });
    }
    if rows.is_empty() {
        return Err("CSV 没有记录".into());
    }
    if wave {
        // Older exports were written one channel at a time.
        let mut ordered = rows.into_iter().zip(source_rows).collect::<Vec<_>>();
        ordered.sort_by_key(|(r, i)| (r.millis, super::timeline::sub_ms(&r.time), *i));
        (rows, source_rows) = ordered.into_iter().unzip();
    }
    Ok(Trace {
        text_encoding: Some("UTF-8"),
        serial_csv: false,
        colors: color_messages(&mut rows, &raw, false),
        csv_crc: 0,
        csv_cuts: Vec::new(),
        csv_warning: String::new(),
        source_rows,
        rows,
        ids: ids.into_iter().collect(),
        capture: None,
        raw,
    })
}

#[test]
fn wave_csv_formula_guards_keep_names_and_units_distinct() {
    let labels = ["+V", "'+V", "=V", " -V", "@V", "'xSerial:wave:+V", "a,\"b\""];
    for enhanced in [false, true] {
        let mut file = String::from("time_ms,direction,source_row,channel,value,unit");
        if enhanced {
            file.push_str(",record_id,segment_id,gap_before,gap_reason,source_state,time_source,time_ns");
        }
        for (i, label) in labels.iter().enumerate() {
            let quoted = quote_wave_label(label);
            assert!(!quoted[1..].trim_start().starts_with(['+', '-', '=', '@']));
            file.push_str(&format!("\n0,RX,1,{quoted},{i},{quoted}"));
            if enhanced {
                file.push_str(",1,0,0,,available,replay_ns,0");
            }
        }
        let data = read_csv(file.as_bytes()).unwrap();
        let timeline = super::timeline::Timeline::build(&data);
        assert_eq!(timeline.series.len(), labels.len());
        for (i, series) in timeline.series.iter().enumerate() {
            assert_eq!(series.name, labels[i]);
            assert_eq!(series.unit, labels[i]);
            assert_eq!(series.values.as_slice(), &[(i as u32, i as f64)]);
        }
    }
}

#[test]
fn csv_roundtrip_preserves_comma_fraction_and_quoted_message() {
    let data = read_csv(b"time,direction,message\n\"12:34:56,789\",RX,\"a,b\"\n").unwrap();
    let mut bytes = Vec::new();
    export(&data, &mut bytes, 1, &[0]).unwrap();
    let copy = read_csv(&bytes).unwrap();
    assert_eq!(copy.rows[0].time, "12:34:56,789");
    assert_eq!(copy.rows[0].message, "a,b");
}

use super::Trace;
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
pub(crate) struct Series {
    pub name: String,
    pub complete: bool,
    pub hex: bool,
    pub unit: String,
    pub values: Arc<Vec<(u32, f64)>>,
}

// Keep byte ranges identical to text selection and index the same tokens
// that the context menu can offer. No parsing on pointer moves.
pub(crate) fn message_fields(
    text: &str,
) -> impl Iterator<Item = (&str, std::ops::Range<usize>, f64)> {
    static PATTERN: std::sync::LazyLock<Option<regex::Regex>> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:^|[^a-z0-9_.])([a-z_][a-z0-9_.]{0,47})\s*(?:[=:]\s*|\s+)(0x[0-9a-f]+|[-+]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:e[-+]?[0-9]+)?)").ok()
    });
    let parse = |s: &str| {
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            u64::from_str_radix(hex, 16).ok().map(|v| v as f64)
        } else {
            s.parse::<f64>().ok()
        }
        .filter(|v| v.is_finite())
    };
    let scalar = parse(text.trim()).map(|v| ("数值", 0..text.len(), v));
    scalar
        .into_iter()
        .chain(PATTERN.iter().flat_map(move |pattern| {
            pattern
                .captures_iter(text)
                .take(64)
                .filter_map(move |captures| {
                    let name = captures.get(1)?;
                    let token = captures.get(2)?;
                    Some((
                        name.as_str(),
                        name.start()..token.end(),
                        parse(token.as_str())?,
                    ))
                })
        }))
}

/// The file clock never depends on a search predicate. Times are relative ns.
pub(crate) struct Timeline {
    pub times: Arc<Vec<u64>>,
    pub compact: Vec<u64>,
    pub synthetic: bool,
    pub origin: usize,
    pub series: Vec<Series>,
    pub cuts: Arc<Vec<(u32, u8)>>,
    pub limited: bool,
}

pub(crate) fn sub_ms(t: &str) -> u64 {
    let Some((_, digits)) = t.rsplit_once(['.', ',']) else {
        return 0;
    };
    digits
        .bytes()
        .skip(3)
        .take(6)
        .zip([100000, 10000, 1000, 100, 10, 1])
        .take_while(|(c, _)| c.is_ascii_digit())
        .map(|(c, p)| (c - b'0') as u64 * p)
        .sum()
}

pub(crate) fn delta_ms(a: &super::Record, b: &super::Record, sign: bool) -> String {
    let ns = (i128::from(a.millis) - i128::from(b.millis)) * 1_000_000
        + i128::from(sub_ms(&a.time))
        - i128::from(sub_ms(&b.time));
    let prefix = if ns < 0 {
        "-"
    } else if sign {
        "+"
    } else {
        ""
    };
    let n = ns.unsigned_abs();
    let mut out = format!("{prefix}{}", n / 1_000_000);
    if !n.is_multiple_of(1_000_000) {
        out.push_str(format!(".{:06}", n % 1_000_000).trim_end_matches('0'));
    }
    out
}

fn tag(text: &str) -> &str {
    text.trim_start()
        .strip_prefix('[')
        .and_then(|s| s.split_once(']'))
        .map(|(t, _)| t.trim())
        .filter(|s| !s.is_empty() && s.len() <= 64 && !s.contains(['[', '\n', '\r']))
        .unwrap_or("")
}

pub(crate) fn field_name(data: &Trace, i: usize, name: &str, out: &mut String) {
    use std::fmt::Write;
    let r = &data.rows[i];
    out.clear();
    if r.wave.is_none() {
        if data.text_encoding.is_some() || data.serial_csv {
            match r.id {
                0 => out.push_str("RX "),
                1 => out.push_str("TX "),
                _ => (),
            }
        } else {
            let _ = write!(out, "#{} ", r.id);
        }
        let source = tag(&r.message);
        if !source.is_empty() {
            let _ = write!(out, "[{source}] ");
        }
    }
    out.push_str(name);
}

pub(crate) fn visit(data: &Trace, i: usize, mut emit: impl FnMut(&str, f64, bool)) {
    let r = &data.rows[i];
    if r.is_extension() || (data.text_encoding.is_some() && r.id == 2) {
        return;
    }
    if let Some(w) = &r.wave {
        emit(&w.name, w.value, w.hex);
        return;
    }
    if let Some(e) = &r.event {
        for (k, v) in &e.fields {
            if let Some(n) = v.as_f64().filter(|n| n.is_finite()) {
                emit(k, n, false)
            }
        }
    }
    for (k, span, n) in message_fields(&r.message) {
        if r.event
            .as_ref()
            .is_some_and(|e| e.fields.get(k).is_some_and(|v| v.as_f64().is_some()))
        {
            continue;
        }
        let token = &r.message[span];
        emit(k, n, token.contains("0x") || token.contains("0X"))
    }
}

impl Timeline {
    pub fn build(data: &Trace) -> Self {
        use serial_core::numeric::{DECODE, DISCONNECT, OVERFLOW};
        let mut times = Vec::with_capacity(data.rows.len());
        let mut compact = Vec::with_capacity(data.rows.len());
        let mut started = false;
        let mut origin = 0;
        let mut ns = 0u64;
        let mut fast = 0u64;
        let mut series = Vec::<Series>::new();
        let mut fields = HashMap::<String, usize>::new();
        let mut key = String::new();
        let mut count = 0;
        let mut limited = false;
        let mut cuts = Vec::new();
        let mut last_stamp = None;
        for (i, r) in data.rows.iter().enumerate() {
            let system = data.text_encoding.is_some() && r.id == 2;
            let mut reasons = 0;
            if !system && !r.time.is_empty() {
                let stamp = i128::from(r.millis) * 1_000_000 + i128::from(sub_ms(&r.time));
                if !started {
                    origin = i;
                    started = true;
                }
                let delta = stamp - last_stamp.replace(stamp).unwrap_or(stamp);
                if delta < 0 {
                    reasons |= DISCONNECT;
                }
                let next = ns.saturating_add(delta.max(0) as u64);
                fast = fast.saturating_add((next - ns).min(2_000_000_000));
                ns = next;
            }
            times.push(ns);
            compact.push(fast);
            if i > 0
                && (data.capture.as_ref().is_some_and(|cap| {
                    cap.crosses(data.rows[i - 1].payload.start, r.payload.start)
                }) || (data.serial_csv
                    && data.row_number(i) > data.row_number(i - 1).saturating_add(1)))
            {
                reasons |= DISCONNECT;
            }
            if let Some(e) = &r.event {
                if e.extra.contains_key("cycle_jump") {
                    reasons |= OVERFLOW;
                }
                if e.level == "RAW" {
                    reasons |= DECODE;
                }
            }
            if reasons != 0 {
                cuts.push((i as u32, reasons))
            }
            visit(data, i, |name, value, hex| {
                field_name(data, i, name, &mut key);
                let idx = if let Some(&idx) = fields.get(&key) {
                    idx
                } else {
                    if fields.len() >= 1024 {
                        limited = true;
                        return;
                    }
                    let idx = series.len();
                    fields.insert(key.clone(), idx);
                    series.push(Series {
                        name: key.clone(),
                        unit: r.wave.as_ref().map(|w| w.unit.clone()).unwrap_or_default(),
                        hex,
                        complete: true,
                        values: Arc::default(),
                    });
                    idx
                };
                let field = &mut series[idx];
                if count >= 2_000_000 {
                    field.complete = false;
                    return;
                }
                Arc::make_mut(&mut field.values).push((i as u32, value));
                count += 1;
            });
        }
        let synthetic = !started && times.len() > 1;
        if synthetic {
            for (i, t) in times.iter_mut().enumerate() {
                *t = i as u64 * 100_000_000;
            }
            compact.clone_from(&times);
        }
        Self {
            times: Arc::new(times),
            compact,
            synthetic,
            origin,
            series,
            cuts: Arc::new(cuts),
            limited,
        }
    }
}

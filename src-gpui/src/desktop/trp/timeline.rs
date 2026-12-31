use super::Trace;
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
pub(crate) struct Series {
    pub name: String,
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

pub(crate) struct Timeline {
    pub times: Arc<Vec<u64>>,
    pub compact: Vec<u64>,
    pub synthetic: bool,
    pub origin: usize,
    pub series: Vec<Series>,
    pub limited: bool,
}

impl Timeline {
    pub fn build<'a>(data: &'a Trace, shown: &[usize]) -> Self {
        let mut times = Vec::with_capacity(shown.len());
        let mut compact = Vec::with_capacity(shown.len());
        let mut previous = None;
        let mut ms = 0u64;
        let mut fast = 0u64;
        let mut series = Vec::<Series>::new();
        let mut fields = HashMap::<&str, usize>::new();
        let mut count = 0;
        let mut limited = false;
        for (j, &i) in shown.iter().enumerate() {
            let r = &data.rows[i];
            let system = data.text_encoding.is_some() && r.id == 2;
            if !system && !r.time.is_empty() {
                let base = *previous.get_or_insert(r.millis);
                let delta = r.millis.saturating_sub(base).max(0) as u64;
                previous = Some(r.millis.max(base));
                ms = ms.saturating_add(delta);
                fast = fast.saturating_add(delta.min(2000));
            }
            times.push(ms);
            compact.push(fast);
            if system || r.is_extension() {
                continue;
            }
            let mut insert = |name: &'a str, value: f64| {
                if !value.is_finite() {
                    return;
                }
                if fields.len() >= 64 && !fields.contains_key(name) {
                    limited = true;
                    return;
                }
                let index = *fields.entry(name).or_insert_with(|| {
                    series.push(Series {
                        name: name.to_owned(),
                        values: Arc::default(),
                    });
                    series.len() - 1
                });
                if count >= 2_000_000 {
                    limited = true;
                    return;
                }
                let field = &mut series[index];
                Arc::make_mut(&mut field.values).push((j as u32, value));
                count += 1;
            };
            for (name, value) in values(data, i) {
                insert(name, value);
            }
        }
        let synthetic = ms == 0 && shown.len() > 1;
        if synthetic {
            for (i, t) in times.iter_mut().enumerate() {
                *t = i as u64 * 100;
            }
            compact.clone_from(&times);
        }
        Self {
            times: Arc::new(times),
            compact,
            synthetic,
            origin: if synthetic || data.text_encoding.is_none() {
                0
            } else {
                shown
                    .iter()
                    .position(|&i| data.rows[i].id != 2 && !data.rows[i].time.is_empty())
                    .unwrap_or(0)
            },
            series,
            limited,
        }
    }
}

pub(crate) fn values(data: &Trace, i: usize) -> impl Iterator<Item = (&str, f64)> {
    let r = &data.rows[i];
    let valid = !(r.is_extension() || (data.text_encoding.is_some() && r.id == 2));
    r.event
        .iter()
        .flat_map(|event| event.fields.iter().take(64))
        .filter_map(|(name, field)| Some((name.as_str(), field.as_f64()?)))
        .chain(message_fields(&r.message).map(|(name, _, v)| (name, v)))
        .filter(move |(_, v)| valid && v.is_finite())
}

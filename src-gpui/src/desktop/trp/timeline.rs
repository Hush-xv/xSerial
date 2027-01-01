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

/// One cursor per channel. Hidden samples can carry a discontinuity even if
/// their neighbours share a connection and the file has no global cut.
#[derive(Default)]
pub(crate) struct SampleProjection {
    cut: usize,
    shown_idx: usize,
    previous_segment: Option<usize>,
    pending: u8,
}

impl SampleProjection {
    pub(crate) fn step(
        &mut self,
        row: u32,
        wave: Option<&super::WaveRow>,
        cuts: &[(u32, u8)],
        shown: Option<&[usize]>,
    ) -> Option<(usize, u8)> {
        let mut reasons = 0;
        while self.cut < cuts.len() && cuts[self.cut].0 <= row {
            reasons |= cuts[self.cut].1;
            self.cut += 1;
        }
        let segment = wave.map_or(self.cut, |w| {
            reasons |= w.reasons;
            w.segment
        });
        if self.previous_segment.replace(segment).is_some_and(|old| old != segment)
            && reasons == 0
        {
            reasons = serial_core::numeric::DISCONNECT;
        }
        self.pending |= reasons;
        if let Some(shown) = shown {
            let row = row as usize;
            while self.shown_idx < shown.len() && shown[self.shown_idx] < row {
                self.shown_idx += 1;
            }
            if shown.get(self.shown_idx) != Some(&row) {
                return None;
            }
        }
        Some((segment, std::mem::take(&mut self.pending)))
    }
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
    // Waveform CSV has one channel per record. Zero means the row was not indexed.
    wave_channels: Vec<u16>,
    // Chronological files already have an ordered source_rows index.
    source_order: Vec<u32>,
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
    #[cfg(test)]
    pub(crate) fn from_test_csv(bytes: &[u8]) -> Self {
        Self::build(&super::text::read_csv(bytes).unwrap())
    }

    pub(crate) fn wave_channel(&self, row: usize) -> Option<usize> {
        self.wave_channels.get(row)?.checked_sub(1).map(usize::from)
    }

    /// Search only the matching source group. Keep "missing" distinct from
    /// "hidden" so that a filtered sibling never masks a visible sample.
    pub(crate) fn source_record(
        &self,
        data: &Trace,
        n: usize,
        shown: &[usize],
        active: Option<u64>,
    ) -> Result<usize, &'static str> {
        let rows = &data.source_rows;
        if rows.is_empty() {
            let row = n
                .checked_sub(1)
                .filter(|&i| i < data.rows.len())
                .ok_or("源行不存在")?;
            return self.choose_record(std::iter::once(row), shown, active);
        }
        let index = |i: usize| self.source_order.get(i).map_or(i, |&v| v as usize);
        let first = if self.source_order.is_empty() {
            rows.partition_point(|&v| v < n)
        } else {
            self.source_order.partition_point(|&i| rows[i as usize] < n)
        };
        let candidates = (first..rows.len()).map(index).take_while(|&r| rows[r] == n);
        self.choose_record(candidates, shown, active)
    }

    pub(crate) fn time_record(
        &self,
        ns: u64,
        shown: &[usize],
        active: Option<u64>,
    ) -> Result<usize, &'static str> {
        let first = self.times.partition_point(|&t| t < ns).max(self.origin);
        let stamp = *self.times.get(first).ok_or("时间超出文件范围")?;
        let end = self.times.partition_point(|&t| t <= stamp);
        let visible = &shown
            [shown.partition_point(|&row| row < first)..shown.partition_point(|&row| row < end)];
        let fallback = *visible.first().ok_or("该时间的记录已隐藏，请重置筛选")?;
        Ok(self
            .preferred(visible.iter().copied(), active)
            .unwrap_or(fallback))
    }

    fn preferred(
        &self,
        mut rows: impl Iterator<Item = usize>,
        active: Option<u64>,
    ) -> Option<usize> {
        let field = active?.checked_sub(1)? as usize;
        if self.wave_channels.is_empty() {
            return None;
        }
        rows.find(|&row| self.wave_channel(row) == Some(field))
    }

    fn choose_record(
        &self,
        mut rows: impl Iterator<Item = usize>,
        shown: &[usize],
        active: Option<u64>,
    ) -> Result<usize, &'static str> {
        let first = rows.next().ok_or("源行不存在")?;
        let mut visible = std::iter::once(first)
            .chain(rows)
            .filter(|i| shown.binary_search(i).is_ok());
        let fallback = visible.next().ok_or("源行已隐藏，请重置筛选")?;
        Ok(self
            .preferred(std::iter::once(fallback).chain(visible), active)
            .unwrap_or(fallback))
    }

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
        let mut wave_keys = HashMap::new();
        let mut wave_channels = if data.rows.first().is_some_and(|r| r.wave.is_some()) {
            vec![0u16; data.rows.len()]
        } else {
            Vec::new()
        };
        let mut key = String::new();
        let mut count = 0;
        let mut limited = false;
        let mut cuts = Vec::new();
        let mut csv_cuts = data.csv_cuts.iter().peekable();
        let mut last_stamp = None;
        for (i, r) in data.rows.iter().enumerate() {
            let system = data.text_encoding.is_some() && r.id == 2;
            let mut reasons = csv_cuts.next_if(|(row, _)| *row as usize == i)
                .map_or(0, |&(_, reasons)| reasons);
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
                if e.extra.contains_key("cycle_boundary") {
                    reasons |= serial_core::numeric::RX_ERROR;
                }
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
                let wave_key = r
                    .wave
                    .as_ref()
                    .map(|w| (w.name.as_str(), r.id, w.unit.as_str()));
                let existing = if let Some(channel) = wave_key {
                    wave_keys.get(&channel)
                } else {
                    field_name(data, i, name, &mut key);
                    fields.get(&key)
                };
                let idx = if let Some(&idx) = existing {
                    idx
                } else {
                    if series.len() >= 1024 {
                        limited = true;
                        return;
                    }
                    let idx = series.len();
                    if let Some(channel) = wave_key {
                        wave_keys.insert(channel, idx);
                        key.clear();
                        key.push_str(name);
                    } else {
                        fields.insert(key.clone(), idx);
                    }
                    series.push(Series {
                        name: key.clone(),
                        unit: r.wave.as_ref().map(|w| w.unit.clone()).unwrap_or_default(),
                        hex,
                        complete: true,
                        values: Arc::default(),
                    });
                    idx
                };
                if let Some(slot) = wave_channels.get_mut(i) {
                    *slot = idx as u16 + 1;
                }
                let field = &mut series[idx];
                if count >= 2_000_000 {
                    field.complete = false;
                    return;
                }
                Arc::make_mut(&mut field.values).push((i as u32, value));
                count += 1;
            });
        }
        // Display names are not channel keys. Deliver the original CSV names on export.
        if !wave_keys.is_empty() {
            let mut counts = HashMap::new();
            for &(name, _, _) in wave_keys.keys() {
                *counts.entry(name).or_insert(0usize) += 1;
            }
            let mut used = std::collections::HashSet::new();
            for (&name, &count) in &counts {
                if count == 1 {
                    used.insert(name.to_owned());
                }
            }
            let mut ordered = wave_keys.into_iter().collect::<Vec<_>>();
            ordered.sort_unstable_by_key(|&(_, idx)| idx);
            for ((name, dir, unit), idx) in ordered {
                if counts[name] == 1 {
                    continue;
                }
                let label = format!(
                    "{} [{}] {name}",
                    super::text::direction(dir),
                    if unit.is_empty() { "—" } else { unit }
                );
                let mut unique = label.clone();
                let mut suffix = 2;
                while !used.insert(unique.clone()) {
                    unique = format!("{label} ({suffix})");
                    suffix += 1;
                }
                series[idx].name = unique;
            }
        }
        let mut source_order = Vec::new();
        if !data.source_rows.is_sorted() {
            source_order.extend(0..data.source_rows.len() as u32);
            source_order.sort_unstable_by_key(|&i| (data.source_rows[i as usize], i));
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
            wave_channels,
            source_order,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::text::read_csv;
    use super::*;

    fn wave(rows: &str) -> (Trace, Timeline) {
        let file = format!("time_ms,direction,source_row,channel,value,unit\n{rows}");
        let data = read_csv(file.as_bytes()).unwrap();
        let t = Timeline::build(&data);
        (data, t)
    }

    #[test]
    fn waveform_identity_includes_direction_and_unit() {
        let (d, t) = wave(
            "0,RX,42,reading,10,V\n0,TX,42,reading,20,V\n0,RX,42,reading,30,mV\n1,RX,43,reading,11,V\n1,TX,43,reading,21,V\n1,RX,43,reading,31,mV",
        );
        assert_eq!(t.series.len(), 3);
        for (i, name) in ["RX [V] reading", "TX [V] reading", "RX [mV] reading"]
            .iter()
            .enumerate()
        {
            let base = 10. * (i + 1) as f64;
            assert_eq!(&t.series[i].name, name);
            assert_eq!(
                t.series[i].values.as_slice(),
                &[(i as u32, base), (i as u32 + 3, base + 1.)]
            );
            assert_eq!(t.wave_channel(i + 3), Some(i));
            assert_eq!(d.rows[i].wave.as_ref().unwrap().name, "reading");
        }
    }

    #[test]
    fn source_jump_prefers_visible_active_channel_with_filtered_fallback() {
        let (d, t) = wave("0,RX,1,A,1,V\n0,RX,1,B,2,V\n0,RX,1,C,3,V\n0,RX,1,D,4,V\n1,RX,2,A,5,V");
        assert!(t.source_order.is_empty());
        assert_eq!(t.source_record(&d, 1, &[3], Some(1)), Ok(3));
        assert_eq!(t.source_record(&d, 1, &[0, 2, 3], Some(4)), Ok(3));
        assert_eq!(t.time_record(0, &[0, 2, 3], Some(4)), Ok(3));
        assert!(t.time_record(0, &[4], None).is_err());
        assert_eq!(
            t.source_record(&d, 1, &[4], None),
            Err("源行已隐藏，请重置筛选")
        );
        assert_eq!(t.source_record(&d, 3, &[4], None), Err("源行不存在"));
        assert_eq!(t.series[3].name, "D");
    }

    #[test]
    fn nonmonotonic_source_rows_keep_time_order_and_duplicate_groups() {
        let (d, t) = wave("3,RX,7,B,4,V\n0,RX,7,A,1,V\n1,RX,1,A,2,V\n2,RX,9,A,3,V");
        assert_eq!(d.source_rows, [7, 1, 9, 7]);
        assert_eq!(t.source_record(&d, 7, &[0, 1, 2, 3], Some(2)), Ok(3));
        assert_eq!(t.source_record(&d, 7, &[3], None), Ok(3));
        assert_eq!(t.source_record(&d, 9, &[2, 3], None), Ok(2));
        assert_eq!(t.source_record(&d, 1, &[1], None), Ok(1));
        assert!(t.source_record(&d, 0, &[], None).is_err());
        assert_eq!(t.times.as_slice(), [0, 1_000_000, 2_000_000, 3_000_000]);
    }

    #[test]
    fn filtered_wave_preserves_hidden_breaks_only_on_the_affected_channel() {
        use serial_core::numeric::{DECODE, OVERFLOW};
        let data = read_csv(b"time_ms,direction,source_row,channel,value,unit,segment_id,gap_before,gap_reason\n\
            0,RX,1,V,10,V,1,0,\n0,RX,1,I,10,A,1,0,\n\
            1,RX,2,V,2,V,1,1,decode_error\n2,RX,3,V,3,V,1,1,queue_overflow\n\
            3,RX,4,V,11,V,1,0,\n3,RX,4,I,11,A,1,0,\n4,RX,5,V,12,V,1,0,\n").unwrap();
        let timeline = Timeline::build(&data);
        let projected = |channel: usize, shown: Option<&[usize]>| {
            let mut projection = SampleProjection::default();
            timeline.series[channel].values.iter().filter_map(|&(row, _)| {
                let wave = data.rows[row as usize].wave.as_deref();
                projection.step(row, wave, &timeline.cuts, shown)
            }).collect::<Vec<_>>()
        };
        let shown: &[usize] = &[0, 1, 4, 5, 6];
        assert_eq!(projected(0, Some(shown)), [(1, 0), (1, DECODE | OVERFLOW), (1, 0)]);
        assert_eq!(projected(1, Some(shown)), [(1, 0), (1, 0)]);
        assert_eq!(projected(0, None), [(1, 0), (1, DECODE), (1, OVERFLOW), (1, 0), (1, 0)]);
    }

    #[test]
    fn enhanced_csv_keeps_submillisecond_gaps_and_distinct_units() {
        let d=read_csv(b"time_ms,direction,source_row,channel,value,unit,record_id,segment_id,gap_before,gap_reason,source_state,time_source,time_ns\n0,RX,5,c,1,A,1,0,0,,available,replay_ns,100\n0,RX,6,c,2,mA,2,1,1,decode_error,available,replay_ns,201\n").unwrap();
        let t = Timeline::build(&d);
        assert_eq!(t.series.len(), 2);
        assert_eq!(t.times.as_slice(), [0, 101]);
        assert_eq!(t.time_record(101, &[0, 1], None), Ok(1));
        let w = d.rows[1].wave.as_ref().unwrap();
        assert_eq!(w.segment, 1);
        assert_eq!(w.reasons, serial_core::numeric::DECODE);
    }

    #[test]
    fn normal_messages_still_use_direction_and_tag() {
        let d = read_csv(
            b"time_ms,direction,message\n0,RX,[A] CFG=1\n0,RX,[B] CFG=2\n0,TX,[A] CFG=3\n",
        )
        .unwrap();
        let t = Timeline::build(&d);
        assert_eq!(
            t.series.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["RX [A] CFG", "RX [B] CFG", "TX [A] CFG"]
        );
        assert_eq!(t.wave_channel(0), None);
    }
}

//! Incremental, direction-local log observation. Positions are lifetime wire offsets.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq, Default)]
pub struct Rule {
    pub id: u64,
    pub name: String,
    pub text: String,
    pub hex: bool,
    pub codec: u8,
    pub direction: usize,
    pub fold: bool,
    pub frame: bool,
    pub paused: bool,
}
impl Rule {
    pub fn pattern(&self) -> Result<Vec<u8>, &'static str> {
        let data = if self.hex {
            let mut out = Vec::new();
            for part in self
                .text
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
            {
                let h = part
                    .strip_prefix("0x")
                    .or_else(|| part.strip_prefix("0X"))
                    .unwrap_or(part);
                if !h.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err("HEX 仅允许 0–9、A–F");
                }
                if h.is_empty() || h.len() % 2 != 0 {
                    return Err("HEX 每个字节需两位");
                }
                for i in (0..h.len()).step_by(2) {
                    out.push(u8::from_str_radix(&h[i..i + 2], 16).map_err(|_| "无效字节")?);
                }
            }
            out
        } else if self.codec == 2 {
            let (v, _, bad) = encoding_rs::GBK.encode(&self.text);
            if bad {
                return Err("GBK 无法表示此关键词");
            }
            v.into_owned()
        } else {
            if self.codec == 1 && !self.text.is_ascii() {
                return Err("ASCII 仅支持英文和符号");
            }
            self.text.as_bytes().to_vec()
        };
        if !(1..=256).contains(&data.len()) {
            return Err("匹配内容须为 1–256 B");
        }
        Ok(data)
    }
}
#[derive(Default, Clone, Copy)]
struct Cursor {
    prefix: usize,
    trail: u8,
}
// Tag continuation bytes so ASCII matches never begin inside a GBK character.
fn token(r: &Rule, trail: &mut u8, b: u8) -> u16 {
    if r.hex {
        return b as u16;
    }
    if *trail > 0 {
        if (r.codec == 2 && (0x40..=0xfe).contains(&b) && b != 127)
            || (r.codec == 0 && b & 192 == 128)
        {
            *trail -= 1;
            return 256 + b as u16;
        }
        *trail = 0;
    }
    *trail = match (r.codec, b) {
        (2, 0x81..=0xfe) | (0, 0xc2..=0xdf) => 1,
        (0, 0xe0..=0xef) => 2,
        (0, 0xf0..=0xf4) => 3,
        _ => 0,
    };
    if r.fold {
        b.to_ascii_lowercase() as u16
    } else {
        b as u16
    }
}
#[derive(Clone, Copy)]
pub struct Hit {
    pub time: Instant,
    pub ms: u64,
    pub end: u64,
    pub tx: bool,
    pub delta: Option<Duration>,
    pub same: bool,
}
#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub count: u64,
    pub intervals: u64,
    pub sum: f64,
    pub min: f64,
    pub max: f64,
}
impl Stats {
    fn add(&mut self, d: Option<Duration>) {
        self.count += 1;
        if let Some(d) = d {
            let v = d.as_secs_f64() * 1000.;
            if self.intervals == 0 || v < self.min {
                self.min = v;
            }
            self.max = self.max.max(v);
            self.intervals += 1;
            self.sum += v;
        }
    }
}
#[derive(Clone, Copy)]
pub struct Bin {
    pub at: Instant,
    pub count: u64,
    pub sum: f64,
    pub intervals: u32,
    pub gap: bool,
}
#[derive(Clone)]
pub struct Run {
    pub segment: usize,
    pub stats: Stats,
    pub hits: VecDeque<Hit>,
    pub bins: VecDeque<Bin>,
    pub missed: u64,
    pub until: Option<Instant>,
    pub since: Instant,
    pub elapsed: Duration,
    pub active: Option<Instant>,
}
impl Run {
    fn new(segment: usize, now: Instant, enabled: bool) -> Self {
        Self {
            segment,
            stats: Stats::default(),
            hits: VecDeque::new(),
            bins: VecDeque::new(),
            missed: 0,
            until: None,
            since: now,
            elapsed: Duration::ZERO,
            active: enabled.then_some(now),
        }
    }
    pub fn seconds(&self, now: Instant) -> f64 {
        (self.elapsed
            + self
                .active
                .map_or(Duration::ZERO, |s| now.saturating_duration_since(s)))
        .as_secs_f64()
    }
    pub fn freq(&self, now: Instant, span: u64) -> f64 {
        if span == 0 || self.stats.count == 0 {
            return 0.;
        }
        let end = self.until.unwrap_or(now);
        let elapsed = end.saturating_duration_since(self.since).as_secs_f64();
        let effective = (span as f64).min(elapsed.max(0.05));
        // Count a rolling window when the full set of hits is available.
        let recent = self
            .hits
            .iter()
            .take_while(|h| end.saturating_duration_since(h.time).as_secs() < span)
            .count();
        if recent < self.hits.len() || recent as u64 == self.stats.count {
            return recent as f64 / effective;
        }
        // Dense streams: use completed one-second buckets, not a partial last second.
        let full_secs = end.saturating_duration_since(self.since).as_secs();
        let edge = self.since + Duration::from_secs(full_secs);
        let n = self
            .bins
            .iter()
            .rev()
            .skip_while(|b| edge != self.since && b.at >= edge)
            .take_while(|b| edge.saturating_duration_since(b.at).as_secs() <= span)
            .map(|b| b.count)
            .sum::<u64>();
        let denom = if full_secs == 0 { effective } else { span.min(full_secs) as f64 };
        n as f64 / denom
    }
    pub fn preview(&self) -> Self {
        let mut result = Self::new(self.segment, self.since, false);
        result.stats = self.stats;
        result.active = self.active;
        result.elapsed = self.elapsed;
        result.until = self.until;
        result.missed = self.missed;
        result.bins.extend(
            self.bins
                .iter()
                .skip(self.bins.len().saturating_sub(61))
                .copied(),
        );
        result.hits.extend(self.hits.iter().take(32).copied());
        result
    }
    fn bin(&mut self, t: Instant) -> &mut Bin {
        let at =
            self.since + Duration::from_secs(t.saturating_duration_since(self.since).as_secs());
        if self.bins.back().is_none_or(|b| b.at != at) {
            while self
                .bins
                .front()
                .is_some_and(|b| at.saturating_duration_since(b.at).as_secs() >= 3600)
            {
                self.bins.pop_front();
            }
            self.bins.push_back(Bin {
                at,
                count: 0,
                sum: 0.,
                intervals: 0,
                gap: false,
            });
        }
        self.bins.back_mut().unwrap()
    }
}
#[derive(Clone, Copy)]
pub struct Batch {
    pub at: Instant,
    pub ms: u64,
    pub start: u64,
    pub tx: bool,
    pub frame: bool,
}
pub struct Matcher {
    pub rule: Rule,
    pub runs: VecDeque<Run>,
    pat: Vec<u16>,
    fallback: Vec<usize>,
    state: [Cursor; 2],
    prev: [Option<Instant>; 2],
}
impl Matcher {
    pub fn new(rule: Rule) -> Result<Self, &'static str> {
        let mut trail = 0;
        let pat: Vec<_> = rule
            .pattern()?
            .into_iter()
            .map(|b| token(&rule, &mut trail, b))
            .collect();
        let mut fallback = vec![0; pat.len()];
        for i in 1..pat.len() {
            let mut k = fallback[i - 1];
            while k > 0 && pat[k] != pat[i] {
                k = fallback[k - 1];
            }
            fallback[i] = k + usize::from(pat[k] == pat[i]);
        }
        Ok(Self {
            rule,
            runs: VecDeque::new(),
            pat,
            fallback,
            state: Default::default(),
            prev: [None; 2],
        })
    }
    pub fn break_stream(&mut self, now: Instant, missed: u64) {
        self.state = Default::default();
        self.prev = [None; 2];
        if let Some(run) = self.runs.front_mut().filter(|r| r.until.is_none()) {
            run.missed += missed;
            run.bin(now).gap = true;
        }
    }
    pub fn enable(&mut self, enabled: bool, now: Instant) {
        self.break_stream(now, 0);
        self.rule.paused = !enabled;
        if let Some(r) = self.runs.front_mut().filter(|r| r.until.is_none()) {
            if let Some(a) = r.active.take() {
                r.elapsed += now.saturating_duration_since(a);
            }
            if enabled {
                r.active = Some(now);
            }
        }
    }
    pub fn connect(&mut self, segment: Option<usize>, now: Instant) {
        let on = !self.rule.paused;
        self.enable(false, now);
        self.rule.paused = !on;
        if let Some(r) = self.runs.front_mut() {
            r.until.get_or_insert(now);
        }
        if let Some(id) = segment {
            self.runs.push_front(Run::new(id, now, on));
            self.runs.truncate(8);
            for r in self.runs.iter_mut().skip(1) {
                if r.bins.len() > 300 {
                    r.bins.drain(..r.bins.len() - 300);
                }
                r.bins.shrink_to_fit();
                r.hits.truncate(128);
                r.hits.shrink_to_fit();
            }
        }
    }
    pub fn feed(&mut self, b: Batch, bytes: &[u8]) {
        let d = b.tx as usize;
        if self.rule.paused
            || (self.rule.direction != 2 && self.rule.direction != d)
            || (!b.tx && b.frame != self.rule.frame)
        {
            return;
        }
        let Some(r) = self.runs.front_mut().filter(|r| r.active.is_some()) else {
            return;
        };
        if b.at < r.active.unwrap() {
            return;
        }
        let state = &mut self.state[d];
        if self.rule.frame {
            *state = Cursor::default();
        }
        for (i, &byte) in bytes.iter().enumerate() {
            let t = token(&self.rule, &mut state.trail, byte);
            let mut k = state.prefix;
            while k > 0 && self.pat[k] != t {
                k = self.fallback[k - 1];
            }
            k += usize::from(self.pat[k] == t);
            if k < self.pat.len() {
                state.prefix = k;
                continue;
            }
            state.prefix = 0;
            let last = self.prev[d].replace(b.at);
            let delta = last
                .and_then(|a| b.at.checked_duration_since(a))
                .filter(|d| !d.is_zero());
            r.stats.add(delta);
            let bin = r.bin(b.at);
            bin.count += 1;
            if let Some(d) = delta {
                bin.sum += d.as_secs_f64() * 1000.;
                bin.intervals += 1;
            }
            if r.hits.len() >= 1024 {
                r.hits.pop_back();
            }
            r.hits.push_front(Hit {
                time: b.at,
                ms: b.ms,
                end: b.start + i as u64 + 1,
                tx: b.tx,
                delta,
                same: last == Some(b.at),
            });
        }
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::{Batch, Instant, Matcher, Rule};
    #[test]
    fn rx_boundary_breaks_hex_and_text_without_erasing_history() {
        let at = Instant::now();
        for hex in [false, true] {
            let mut matcher = Matcher::new(Rule {
                text: if hex { "41 42" } else { "AB" }.into(),
                hex,
                ..Default::default()
            })
            .unwrap();
            matcher.connect(Some(1), at);
            let batch = Batch {
                at,
                ms: 123,
                start: 0,
                tx: false,
                frame: false,
            };
            matcher.feed(batch, b"ABA");
            matcher.break_stream(at, 0);
            matcher.feed(Batch { start: 3, ..batch }, b"BAB");
            let run = &matcher.runs[0];
            assert_eq!(run.hits.len(), 2);
            assert!(run.bins.iter().any(|b| b.gap));
        }
    }
    #[test]
    fn dense_startup_uses_elapsed_time_after_hit_eviction() {
        let start = Instant::now();
        let mut matcher = Matcher::new(Rule { text: "OK".into(), ..Default::default() }).unwrap();
        matcher.connect(Some(1), start);
        let now = start + std::time::Duration::from_millis(100);
        matcher.feed(Batch { at: now, ms: 100, start: 0, tx: false, frame: false }, &b"OK".repeat(1025));
        let run = &matcher.runs[0];
        assert!(run.stats.count > run.hits.len() as u64);
        assert_eq!(run.freq(now, 60), 10250.0);
    }

    #[test]
    fn p2_2_run_freq_guards_zero_span_and_short_startup() {
        use std::time::Duration;
        let t0 = Instant::now();
        let mut matcher = Matcher::new(Rule {
            text: "OK".into(),
            ..Default::default()
        })
        .unwrap();
        matcher.connect(Some(1), t0);
        for i in 0..10u64 {
            let at = t0 + Duration::from_millis(i * 50);
            matcher.feed(
                Batch {
                    at,
                    ms: i * 50,
                    start: i * 2,
                    tx: false,
                    frame: false,
                },
                b"OK",
            );
        }
        let now = t0 + Duration::from_millis(500);
        let run = &matcher.runs[0];
        assert_eq!(run.freq(now, 0), 0.0);
        let hz_60 = run.freq(now, 60);
        assert!(
            (hz_60 - 20.0).abs() < 1.0,
            "expected ~20 Hz over 0.5s startup, got {hz_60}"
        );
    }
}

//! Index only complete SGR sequences. All offsets remain in wire bytes.
use std::{collections::VecDeque, ops::Range};

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Colors {
    pub fg: Option<u32>,
    pub bg: Option<u32>,
}
pub(crate) type Runs = Vec<(Range<usize>, Colors)>;

fn indexed(n: u8) -> u32 {
    const BASE: [u32; 16] = [
        0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, 0x666666,
        0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
    ];
    match n {
        0..=15 => BASE[n as usize],
        16..=231 => {
            let v = n - 16;
            let c = |i: u8| [0, 95, 135, 175, 215, 255][i as usize];
            c(v / 36) << 16 | c(v / 6 % 6) << 8 | c(v % 6)
        }
        _ => (8 + (n as u32 - 232) * 10) * 0x010101,
    }
}

fn sgr(mut style: Colors, args: &[u8]) -> Option<Colors> {
    let mut args = args.split(|b| *b == b';' || *b == b':');
    let number = |s: &[u8]| std::str::from_utf8(s).ok()?.parse::<u8>().ok();
    while let Some(arg) = args.next() {
        match if arg.is_empty() { 0 } else { number(arg)? } {
            0 => style = Colors::default(),
            39 => style.fg = None,
            49 => style.bg = None,
            n @ (30..=37 | 90..=97) => style.fg = Some(indexed(n % 10 + 8 * u8::from(n >= 90))),
            n @ (40..=47 | 100..=107) => style.bg = Some(indexed(n % 10 + 8 * u8::from(n >= 100))),
            n @ (38 | 48 | 58) => {
                let color = match number(args.next()?)? {
                    5 => indexed(number(args.next()?)?),
                    2 => {
                        let r = args.next()?;
                        let r = if r.is_empty() { args.next()? } else { r };
                        u32::from_be_bytes([
                            0,
                            number(r)?,
                            number(args.next()?)?,
                            number(args.next()?)?,
                        ])
                    }
                    _ => return None,
                };
                if n == 38 {
                    style.fg = Some(color);
                }
                if n == 48 {
                    style.bg = Some(color);
                }
            }
            // Other SGR attributes do not change the log font or its metrics.
            _ => {}
        }
    }
    Some(style)
}

#[derive(Clone, Default)]
struct Stream {
    initial: Colors,
    codes: VecDeque<(Range<usize>, Colors)>,
    pending: Vec<u8>,
    parts: Vec<Range<usize>>,
}

impl Stream {
    fn current(&self) -> Colors {
        self.codes.back().map_or(self.initial, |v| v.1)
    }
    fn feed(&mut self, mut start: usize, mut data: &[u8]) {
        while !data.is_empty() {
            if self.pending.is_empty() {
                let Some(skip) = data.iter().position(|&b| b == 27) else {
                    break;
                };
                start += skip;
                data = &data[skip..];
            }
            let b = data[0];
            if b == 27 {
                self.pending.clear();
                self.parts.clear();
            }
            // The other direction may have arrived between two halves of a code.
            if let Some(last) = self.parts.last_mut().filter(|p| p.end == start) {
                last.end += 1;
            } else {
                self.parts.push(start..start + 1);
            }
            match (self.pending.len(), b) {
                (0, 27) | (1, b'[') | (2..=95, b'0'..=b'9' | b';' | b':') => self.pending.push(b),
                _ => {
                    if b == b'm'
                        && self.pending.len() >= 2
                        && let Some(style) = sgr(self.current(), &self.pending[2..])
                    {
                        for part in self.parts.drain(..) {
                            // No visible byte between consecutive codes: only the last style matters.
                            if let Some((prev, old)) = self.codes.back_mut()
                                && prev.end == part.start
                            {
                                prev.end = part.end;
                                *old = style;
                            } else {
                                self.codes.push_back((part, style));
                            }
                        }
                    }
                    self.pending.clear();
                    self.parts.clear();
                }
            }
            start += 1;
            data = &data[1..];
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Index {
    base: usize,
    streams: [Stream; 2],
}

impl Index {
    pub fn feed(&mut self, start: usize, tx: bool, data: &[u8]) {
        self.streams[tx as usize].feed(self.base + start, data);
    }
    // Ordinary packets need no copy of the paused/search snapshot.
    pub fn needs_feed(&self, tx: bool, data: &[u8]) -> bool {
        !self.streams[tx as usize].pending.is_empty() || data.contains(&27)
    }
    pub fn reconnect(&mut self, offset: usize) {
        for s in &mut self.streams {
            s.pending.clear();
            s.parts.clear();
            if s.current() != Colors::default() {
                let pos = self.base + offset;
                s.codes.push_back((pos..pos, Colors::default()));
            }
        }
    }
    pub fn discard(&mut self, bytes: usize) {
        self.base += bytes;
        for s in &mut self.streams {
            while s.codes.front().is_some_and(|v| v.0.end <= self.base) {
                s.initial = s.codes.pop_front().unwrap().1;
            }
        }
    }
    pub fn empty(&self) -> bool {
        self.streams
            .iter()
            .all(|s| s.codes.is_empty() && s.initial == Colors::default())
    }
    // Intersect a fragment with completed escapes, including both directions
    // for a multi-row copy. Return offsets relative to the fragment.
    pub fn hidden(&self, start: usize, len: usize) -> Vec<Range<usize>> {
        let start = start + self.base;
        let end = start + len;
        let mut ranges = Vec::new();
        for s in &self.streams {
            let i = s.codes.partition_point(|v| v.0.end <= start);
            for (r, _) in s.codes.range(i..) {
                if r.start >= end {
                    break;
                }
                if !r.is_empty() {
                    ranges.push(r.start.saturating_sub(start)..r.end.min(end) - start);
                }
            }
        }
        ranges.sort_unstable_by_key(|r| r.start);
        ranges
    }
    pub fn runs(&self, tx: bool, start: usize, len: usize, shown: impl Fn(usize) -> usize) -> Runs {
        let s = &self.streams[tx as usize];
        let start = self.base + start;
        let mut runs = Vec::new();
        let i = s.codes.partition_point(|v| v.0.end <= start);
        let mut style = if i == 0 { s.initial } else { s.codes[i - 1].1 };
        let mut from = 0;
        for (r, next) in s.codes.range(i..) {
            if r.start >= start + len {
                break;
            }
            let to = shown(r.start.saturating_sub(start));
            if style != Colors::default() && from < to {
                runs.push((from..to, style));
            }
            style = *next;
            from = shown((r.end - start).min(len));
        }
        if style != Colors::default() && from < shown(len) {
            runs.push((from..shown(len), style));
        }
        runs
    }
}

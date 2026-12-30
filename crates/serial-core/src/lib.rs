//! Append-only offline document. Byte and row coordinates stay stable across pages.
pub mod dsp;
pub mod history;
pub mod numeric;
pub mod terminal;
pub mod watch;
use encoding_rs::Encoding;
use regex::Regex;
use std::{
    borrow::Cow,
    collections::VecDeque,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

const BLOCK: usize = 256 * 1024;
const PAGE: usize = 8192;
pub const WIDE: usize = 8192;
#[derive(Default, Clone)]
struct Pages<T, const N: usize> {
    pages: VecDeque<Arc<Vec<T>>>,
    len: usize,
    head: usize,
}
impl<T: Copy, const N: usize> Pages<T, N> {
    fn append(&mut self, mut src: &[T]) {
        while !src.is_empty() {
            if (self.head + self.len).is_multiple_of(N) {
                self.pages.push_back(Arc::new(Vec::with_capacity(N)));
            }
            let page = self.pages.back_mut().unwrap();
            if Arc::get_mut(page).is_none() {
                let mut tail = Vec::with_capacity(N);
                tail.extend_from_slice(page);
                *page = Arc::new(tail);
            }
            let n = src.len().min(N - (self.head + self.len) % N);
            Arc::get_mut(page).unwrap().extend_from_slice(&src[..n]);
            self.len += n;
            src = &src[n..];
        }
    }
    fn drop_front(&mut self, count: usize) {
        let count = count.min(self.len);
        if count == 0 {
            return;
        }
        if count == self.len {
            self.pages.clear();
            self.len = 0;
            self.head = 0;
            return;
        }
        let offset = self.head + count;
        let full = offset / N;
        for _ in 0..full {
            self.pages.pop_front();
        }
        self.head = offset % N;
        self.len -= count;
    }
    fn get(&self, i: usize) -> T {
        let i = i + self.head;
        self.pages[i / N][i % N]
    }
    fn slice(&self, r: Range<usize>) -> Cow<'_, [T]> {
        assert!(r.start <= r.end && r.end <= self.len);
        if r.is_empty() {
            return Cow::Borrowed(&[]);
        }
        let r = r.start + self.head..r.end + self.head;
        let first = r.start / N;
        if first == (r.end - 1) / N {
            return Cow::Borrowed(&self.pages[first][r.start % N..(r.end - 1) % N + 1]);
        }
        let mut out = Vec::with_capacity(r.len());
        let mut pos = r.start;
        while pos < r.end {
            let n = (r.end - pos).min(N - pos % N);
            out.extend_from_slice(&self.pages[pos / N][pos % N..pos % N + n]);
            pos += n;
        }
        Cow::Owned(out)
    }
}
/// Which byte sequence ends a text line. `Auto` keeps the historical rule:
/// CRLF, LF and lone CR all end a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineBreak {
    #[default]
    Auto,
    CrLf,
    Lf,
    Cr,
}

fn ends_line(prev2: Option<u8>, prev: Option<u8>, next: u8, lb: LineBreak) -> bool {
    match (lb, prev) {
        (LineBreak::Auto, Some(b'\n')) => true,
        (LineBreak::Auto, Some(b'\r')) | (LineBreak::Cr, Some(b'\r')) => next != b'\n',
        (LineBreak::Lf, Some(b'\n')) => true,
        (LineBreak::Cr, Some(b'\n')) | (LineBreak::CrLf, Some(b'\n')) => prev2 == Some(b'\r'),
        _ => false,
    }
}

/// Offset just past the last complete line terminator in `buf`. A trailing CR
/// is left for the next chunk because it may be the first half of CRLF.
/// Scans backwards from the tail so typical newline-terminated chunks finish in O(1).
pub fn last_line_end(buf: &[u8], lb: LineBreak) -> Option<usize> {
    let n = buf.len();
    if n == 0 {
        return None;
    }
    match lb {
        LineBreak::Lf => buf.iter().rposition(|&b| b == b'\n').map(|i| i + 1),
        LineBreak::CrLf => {
            for i in (1..n).rev() {
                if buf[i] == b'\n' && buf[i - 1] == b'\r' {
                    return Some(i + 1);
                }
            }
            None
        }
        LineBreak::Auto => {
            for i in (0..n).rev() {
                let b = buf[i];
                if b == b'\n' {
                    return Some(i + 1);
                }
                if b == b'\r' && i + 1 < n && buf[i + 1] != b'\n' {
                    return Some(i + 1);
                }
            }
            None
        }
        LineBreak::Cr => {
            for i in (0..n).rev() {
                if buf[i] == b'\n' && i > 0 && buf[i - 1] == b'\r' {
                    return Some(i + 1);
                }
                if buf[i] == b'\r' && i + 1 < n && buf[i + 1] != b'\n' {
                    return Some(i + 1);
                }
            }
            None
        }
    }
}

/// Row count `append_record(bytes)` adds under `lb`: one record start plus internal breaks.
pub fn record_row_count(bytes: &[u8], lb: LineBreak) -> usize {
    let mut rows = 1;
    let (mut p2, mut p1) = (None, None);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && ends_line(p2, p1, b, lb) {
            rows += 1;
        }
        p2 = p1;
        p1 = Some(b);
    }
    rows
}

#[derive(Default, Clone)]
pub struct Document {
    bytes: Pages<u8, BLOCK>,
    starts: Pages<usize, PAGE>,
    /// 1 = binary frame (`append_frame`, preserve trailing CR/LF); 0 = text line.
    framed: Pages<u8, PAGE>,
    /// Monotonic byte offset subtracted from stored `starts` for O(1) discard.
    byte_base: usize,
    longest: usize,
    wide: Vec<usize>,
    line_break: LineBreak,
}
impl Document {
    pub fn capacities(&self) -> (usize, usize) {
        (
            self.bytes.pages.len() * BLOCK,
            self.starts.pages.len() * PAGE,
        )
    }
    /// Release complete byte and row-index blocks in amortized O(1) without copying.
    /// A pinned document keeps its original pages and coordinates.
    pub fn discard_rows(&mut self, count: usize) -> usize {
        let count = count.min(self.lines());
        let dropped = self.start(count);
        if count == 0 {
            return 0;
        }
        if count == self.lines() {
            let line_break = self.line_break;
            *self = Self::default();
            self.line_break = line_break;
            return dropped;
        }
        self.bytes.drop_front(dropped);
        self.starts.drop_front(count);
        self.framed.drop_front(count);
        self.byte_base += dropped;
        self.wide.retain_mut(|i| {
            if *i < count {
                return false;
            }
            *i -= count;
            true
        });
        self.longest = if self.longest >= count {
            self.longest - count
        } else {
            (0..self.lines())
                .max_by_key(|&i| self.row_range(i).len())
                .unwrap_or_default()
        };
        dropped
    }
    pub fn byte_len(&self) -> usize {
        self.bytes.len
    }
    pub fn line_break(&self) -> LineBreak {
        self.line_break
    }
    /// Applies to data appended from now on; existing row starts are kept.
    pub fn set_line_break(&mut self, line_break: LineBreak) {
        self.line_break = line_break;
    }
    pub fn append(&mut self, data: &[u8]) {
        self.append_inner(data, false);
    }
    /// Start a new display record without inserting a delimiter in the raw stream.
    pub fn append_record(&mut self, data: &[u8]) {
        self.append_inner(data, true);
    }
    /// The receiver already found the frame boundary. Embedded CR/LF are data.
    pub fn append_frame(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        let row = self.lines();
        let start = self.byte_base + self.byte_len();
        self.starts.append(&[start]);
        self.framed.append(&[1]);
        self.bytes.append(data);
        let len = self.row_range(row).len();
        if len > WIDE {
            self.wide.push(row);
        }
        if len > self.row_range(self.longest).len() {
            self.longest = row;
        }
    }
    fn append_inner(&mut self, data: &[u8], record: bool) {
        let base = self.byte_len();
        let start = base == 0 || record;
        let (mut prev2, mut prev) = if start {
            (None, None)
        } else {
            (
                (base > 1).then(|| self.bytes.get(base - 2)),
                Some(self.bytes.get(base - 1)),
            )
        };
        self.bytes.append(data);
        let first_changed = self.lines().saturating_sub(1);
        for (i, &b) in data.iter().enumerate() {
            if (start && i == 0) || ends_line(prev2, prev, b, self.line_break) {
                self.starts.append(&[self.byte_base + base + i]);
                self.framed.append(&[0]);
            }
            prev2 = prev;
            prev = Some(b);
        }
        for i in first_changed..self.lines() {
            if self.row_range(i).len() > WIDE && self.wide.last() != Some(&i) {
                self.wide.push(i);
            }
            if self.row_range(i).len() > self.row_range(self.longest).len() {
                self.longest = i;
            }
        }
    }
    pub fn longest_row(&self) -> Option<usize> {
        (self.lines() > 0).then_some(self.longest)
    }
    pub fn wide_rows(&self) -> &[usize] {
        &self.wide
    }
    pub fn character_floor(&self, mut pos: usize) -> usize {
        let floor = pos.saturating_sub(3);
        while pos > floor && pos < self.byte_len() && self.bytes.get(pos) & 0xc0 == 0x80 {
            pos -= 1;
        }
        pos
    }
    pub fn lines(&self) -> usize {
        self.starts.len
    }
    pub fn start(&self, i: usize) -> usize {
        if i < self.lines() {
            self.starts.get(i) - self.byte_base
        } else {
            self.byte_len()
        }
    }
    pub fn row_at(&self, byte: usize) -> Option<usize> {
        if byte >= self.byte_len() || self.lines() == 0 {
            return None;
        }
        let target = byte + self.byte_base;
        let mut lo = 0usize;
        let mut hi = self.lines();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.starts.get(mid) <= target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo.checked_sub(1)
    }
    pub fn row_range(&self, i: usize) -> Range<usize> {
        let start = self.start(i);
        let mut end = self.start(i.saturating_add(1));
        if i < self.lines() && self.framed.get(i) != 0 {
            return start..end;
        }
        match self.line_break {
            LineBreak::CrLf => {
                if end >= start + 2
                    && self.bytes.get(end - 1) == b'\n'
                    && self.bytes.get(end - 2) == b'\r'
                {
                    end -= 2;
                }
            }
            LineBreak::Lf => {
                if end > start && self.bytes.get(end - 1) == b'\n' {
                    end -= 1;
                    if end > start && self.bytes.get(end - 1) == b'\r' {
                        end -= 1;
                    }
                }
            }
            LineBreak::Auto | LineBreak::Cr => {
                if end > start && self.bytes.get(end - 1) == b'\n' {
                    end -= 1;
                }
                if end > start && self.bytes.get(end - 1) == b'\r' {
                    end -= 1;
                }
            }
        }
        start..end
    }
    pub fn slice(&self, r: Range<usize>) -> Cow<'_, [u8]> {
        self.bytes.slice(r)
    }
    pub fn row(&self, i: usize) -> Cow<'_, [u8]> {
        self.slice(self.row_range(i))
    }
    pub fn decode(&self, i: usize, encoding: &'static Encoding) -> (Cow<'_, str>, bool) {
        match self.row(i) {
            Cow::Borrowed(data) => encoding.decode_without_bom_handling(data),
            Cow::Owned(data) => {
                let (s, bad) = encoding.decode_without_bom_handling(&data);
                (Cow::Owned(s.into_owned()), bad)
            }
        }
    }
    pub fn copy(&self, r: Range<usize>, budget: usize) -> Option<Cow<'_, [u8]>> {
        (r.start <= r.end && r.end <= self.byte_len() && r.len() <= budget).then(|| self.slice(r))
    }
    pub fn find_literal(
        &self,
        row: usize,
        q: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<usize> {
        if q.is_empty() {
            return None;
        }
        let r = self.row_range(row);
        if r.len() < q.len() {
            return None;
        }
        for start in (r.start..r.end).step_by(BLOCK.max(q.len())) {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            let end = (start + BLOCK.max(q.len()) + q.len() - 1).min(r.end);
            let chunk = self.slice(start..end);
            if let Some(i) = chunk.windows(q.len()).position(|w| w == q.as_bytes()) {
                return Some(start + i);
            }
        }
        None
    }
    pub fn search(
        &self,
        pattern: &Regex,
        generation: &AtomicU64,
        expected: u64,
    ) -> Option<Vec<usize>> {
        let mut hits = Vec::new();
        for i in 0..self.lines() {
            if generation.load(Ordering::Relaxed) != expected {
                return None;
            }
            if pattern.is_match(&String::from_utf8_lossy(&self.row(i))) {
                hits.push(i)
            }
        }
        (generation.load(Ordering::Relaxed) == expected).then_some(hits)
    }
}

pub fn hex_row(bytes: &[u8], row: usize) -> String {
    use std::fmt::Write;
    let Some(offset) = row.checked_mul(16) else {
        return String::new();
    };
    let Some(slice) = bytes.get(offset..) else {
        return String::new();
    };
    let mut out = format!("{offset:08X}    ");
    for x in slice.iter().take(16) {
        let _ = write!(out, "{x:02X} ");
    }
    out
}

pub fn line(i: usize, mixed: bool) -> String {
    let width = if !mixed {
        80
    } else {
        match i % 100 {
            99 => 4096,
            90..=98 => 256,
            _ => 48,
        }
    };
    let mut s = format!(
        "{i:08}  {}  {}  ",
        if i.is_multiple_of(2) { "RX" } else { "TX" },
        if i.is_multiple_of(1000) {
            "MARK"
        } else if i.is_multiple_of(17) {
            "WARN"
        } else {
            "INFO"
        }
    );
    s.push_str(if mixed {
        "通道 温度"
    } else {
        "stream 01   data  "
    });
    let fill = b"0123456789ABCDEF";
    while s.len() < width - 1 {
        s.push(fill[s.len() % 16] as char)
    }
    s.push('\n');
    s
}

pub fn corpus(count: usize, mixed: bool) -> Document {
    let mut doc = Document::default();
    for i in 0..count {
        doc.append(line(i, mixed).as_bytes())
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crossing_and_snapshot() {
        let mut d = Document::default();
        let mut raw = b"z\n".repeat(PAGE);
        raw.resize(BLOCK - 1, b'x');
        raw.extend_from_slice("串\r\n".as_bytes());
        d.append(&raw[..BLOCK]);
        let snap = d.clone();
        d.append(&raw[BLOCK..]);
        d.append(b"last");
        assert_eq!(d.row_at(BLOCK), Some(PAGE));
        assert_eq!(
            d.find_literal(PAGE, "串", &Default::default()),
            Some(BLOCK - 1)
        );
        assert_eq!(d.start(PAGE + 1), raw.len());
        assert_eq!(d.slice(BLOCK - 1..BLOCK + 2).as_ref(), "串".as_bytes());
        assert_eq!(snap.slice(0..BLOCK).as_ref(), &raw[..BLOCK]);
        assert_eq!(d.row(PAGE + 1).as_ref(), b"last");
        assert!(Arc::ptr_eq(&snap.bytes.pages[0], &d.bytes.pages[0]));
        assert!(Arc::ptr_eq(&snap.starts.pages[0], &d.starts.pages[0]));
    }
    #[test]
    fn width_hint_includes_tail() {
        let mut doc = Document::default();
        assert_eq!(doc.longest_row(), None);
        doc.append(b"abc\r\nx");
        assert_eq!(doc.longest_row(), Some(0));
        doc.append(b"yz1\r");
        doc.append(b"\nx\n");
        assert_eq!(doc.longest_row(), Some(1));
    }
    #[test]
    fn split_edges() {
        for data in [
            &b"a\r\nb\rc\n\nend"[..],
            "中文\r\n👩‍💻\re\u{301}\n\n終".as_bytes(),
        ] {
            for at in 0..=data.len() {
                let mut d = Document::default();
                d.append(&data[..at]);
                d.append(&data[at..]);
                assert_eq!(d.lines(), 5);
                assert_eq!(d.row(3).as_ref(), b"");
                assert_eq!(d.slice(0..d.byte_len()).as_ref(), data);
                for i in 0..5 {
                    assert_eq!(d.row_at(d.start(i)), Some(i))
                }
            }
        }
        let mut d = Document::default();
        for b in [0xd6, 0xd0, 0xce, 0xc4, 13, 10, 0xff] {
            d.append(&[b])
        }
        assert_eq!(d.decode(0, encoding_rs::GBK).0, "中文");
        assert!(d.decode(1, encoding_rs::UTF_8).1);
    }
    #[test]
    fn fixed_copy() {
        let mut d = corpus(100, false);
        let range = 15..d.byte_len();
        let old = d.slice(range.clone()).into_owned();
        d.append(b"more");
        assert_eq!(
            d.copy(range.clone(), old.len()).as_deref(),
            Some(old.as_slice())
        );
        assert_eq!(d.copy(range, old.len() - 1), None);
        assert_eq!(hex_row(&[42; 17], 1), "00000010    2A ");
    }
    #[test]
    fn million() {
        let d = corpus(1_000_000, false);
        assert_eq!(d.byte_len(), 80_000_000);
        for i in (0..1_000_000).step_by(997).chain(999900..1_000_000) {
            assert_eq!(d.start(i), 80 * i);
            assert_eq!(&d.row(i)[..8], format!("{i:08}").as_bytes())
        }
        let gen_id = AtomicU64::new(0);
        let q = Regex::new("MARK").unwrap();
        assert_eq!(
            d.search(&q, &gen_id, 0).unwrap(),
            (0..1_000_000).step_by(1000).collect::<Vec<_>>()
        );
        assert!(d.search(&q, &gen_id, 1).is_none());
    }
    #[test]
    fn p0_3_append_frame_preserves_trailing_crlf_and_discard_is_o1() {
        let mut d = Document::default();
        d.append_frame(&[0xAA, 0x55, 0x0D]);
        d.append_frame(&[0x01, 0x02, 0x0A]);
        d.append_frame(&[0x03, 0x0D, 0x0A]);
        d.append(b"text-line\r\n");
        assert_eq!(d.row(0).as_ref(), &[0xAA, 0x55, 0x0D]);
        assert_eq!(d.row(1).as_ref(), &[0x01, 0x02, 0x0A]);
        assert_eq!(d.row(2).as_ref(), &[0x03, 0x0D, 0x0A]);
        assert_eq!(d.row(3).as_ref(), b"text-line");

        // O(1) amortized discard_rows on 100k rows keeps row_at & framed flags accurate.
        let mut big = Document::default();
        for i in 0..100_000usize {
            let payload = [(i & 0xFF) as u8, 0x0D, 0x0A];
            big.append_frame(&payload);
        }
        let t0 = std::time::Instant::now();
        let dropped = big.discard_rows(25_000);
        let elapsed = t0.elapsed();
        assert_eq!(dropped, 75_000);
        assert_eq!(big.lines(), 75_000);
        assert_eq!(big.row(0).as_ref(), &[((25_000) & 0xFF) as u8, 0x0D, 0x0A]);
        assert_eq!(big.row_at(0), Some(0));
        assert_eq!(big.row_at(3), Some(1));
        assert!(elapsed.as_millis() < 200, "discard_rows too slow: {elapsed:?}");
    }
    #[test]
    fn line_break_policies_split_only_selected_terms() {
        let data = b"A\rB\r\nC\nD";
        let cases: [(LineBreak, &[&[u8]]); 4] = [
            (LineBreak::Auto, &[b"A", b"B", b"C", b"D"]),
            (LineBreak::CrLf, &[b"A\rB", b"C\nD"]),
            (LineBreak::Lf, &[b"A\rB", b"C", b"D"]),
            (LineBreak::Cr, &[b"A", b"B", b"C\nD"]),
        ];
        for (lb, rows) in cases {
            let mut whole = Document::default();
            whole.set_line_break(lb);
            whole.append(data);
            let mut split = Document::default();
            split.set_line_break(lb);
            for b in data {
                split.append(&[*b]);
            }
            for doc in [&whole, &split] {
                let got: Vec<Vec<u8>> = (0..doc.lines())
                    .map(|i| doc.row(i).into_owned())
                    .collect();
                let want: Vec<Vec<u8>> = rows.iter().map(|r| r.to_vec()).collect();
                assert_eq!(got, want, "{lb:?}");
            }
        }
    }
    #[test]
    fn line_break_policies_handle_split_crlf_and_records() {
        for lb in [LineBreak::Auto, LineBreak::CrLf, LineBreak::Lf, LineBreak::Cr] {
            let mut d = Document::default();
            d.set_line_break(lb);
            d.append(b"A\r");
            d.append(b"\nB");
            assert_eq!(d.row(0).as_ref(), b"A", "{lb:?}");
            assert_eq!(d.row(1).as_ref(), b"B", "{lb:?}");
            let mut rec = Document::default();
            rec.set_line_break(lb);
            let payload = b"one\r\ntwo\nthree\rfour";
            rec.append_record(payload);
            assert_eq!(rec.lines(), record_row_count(payload, lb), "{lb:?}");
            let mut framed = Document::default();
            framed.set_line_break(lb);
            framed.append_frame(b"x\ny\r\n");
            assert_eq!(framed.row(0).as_ref(), b"x\ny\r\n", "{lb:?}");
        }
    }
    #[test]
    fn last_line_end_leaves_ambiguous_trailing_cr() {
        let buf = b"a\r\nb\nc";
        assert_eq!(last_line_end(buf, LineBreak::Auto), Some(5));
        assert_eq!(last_line_end(buf, LineBreak::Lf), Some(5));
        assert_eq!(last_line_end(buf, LineBreak::CrLf), Some(3));
        assert_eq!(last_line_end(buf, LineBreak::Cr), Some(3));
        assert_eq!(last_line_end(b"abc\n", LineBreak::Auto), Some(4));
        assert_eq!(last_line_end(b"abc\n", LineBreak::CrLf), None);
        assert_eq!(last_line_end(b"abc\r\n", LineBreak::CrLf), Some(5));
        assert_eq!(last_line_end(b"abc\r", LineBreak::Auto), None);
        assert_eq!(last_line_end(b"abc\rdef", LineBreak::Cr), Some(4));
    }
    #[test]
    fn discard_rows_keeps_line_break_policy() {
        let mut d = Document::default();
        d.set_line_break(LineBreak::CrLf);
        d.append(b"a\r\nb\r\n");
        assert_eq!(d.lines(), 2);
        d.discard_rows(2);
        assert_eq!(d.lines(), 0);
        assert_eq!(d.line_break(), LineBreak::CrLf);
        d.append(b"c\nd\r\ne");
        assert_eq!(d.lines(), 2);
        assert_eq!(d.row(0).as_ref(), b"c\nd");
    }
}


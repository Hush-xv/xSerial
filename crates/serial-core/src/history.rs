//! One contiguous source interval retained as shared blocks, bounded by bytes.
use std::{collections::VecDeque, ops::Range, sync::Arc};

#[derive(Clone)]
pub struct History {
    limit: usize,
    bytes: usize,
    end: u64,
    blocks: VecDeque<(u64, Arc<[u8]>)>,
}
impl History {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            bytes: 0,
            end: 0,
            blocks: VecDeque::new(),
        }
    }
    pub fn push(&mut self, offset: u64, data: Arc<[u8]>) {
        if offset != self.end {
            // Do not join records separated by a gap.
            self.blocks.clear();
            self.bytes = 0;
        }
        self.end = offset + data.len() as u64;
        if data.is_empty() {
            return;
        }
        self.bytes += data.len();
        self.blocks.push_back((offset, data));
        while self.bytes > self.limit {
            if let Some((_, block)) = self.blocks.pop_front() {
                self.bytes -= block.len();
            }
        }
    }
    pub fn span(&self) -> Range<u64> {
        self.end - self.bytes as u64..self.end
    }
    pub fn read(&self, range: Range<u64>) -> Option<Vec<u8>> {
        if range.start < self.span().start || range.end > self.end || range.end < range.start {
            return None;
        }
        let mut buf = Vec::with_capacity((range.end - range.start) as usize);
        let first = self
            .blocks
            .partition_point(|(pos, _)| *pos <= range.start)
            .saturating_sub(1);
        for (offset, block) in self.blocks.iter().skip(first) {
            let pos = *offset;
            let next = pos + block.len() as u64;
            let lo = pos.max(range.start);
            let hi = next.min(range.end);
            if hi > lo {
                buf.extend_from_slice(&block[(lo - pos) as usize..(hi - pos) as usize]);
            }
            if next >= range.end {
                break;
            }
        }
        Some(buf)
    }
}
#[test]
fn expires_and_splits() {
    let mut ring = History::new(6);
    ring.push(0, Arc::from(&b"abc"[..]));
    ring.push(3, Arc::from(&b"def"[..]));
    assert_eq!(ring.read(2..5).unwrap(), b"cde");
    ring.push(6, Arc::from(&b"gh"[..]));
    assert!(ring.read(2..5).is_none());
    assert_eq!(ring.read(3..8).unwrap(), b"defgh");
    ring.push(10, Arc::from(&b"12"[..]));
    assert!(ring.read(6..12).is_none());
    assert_eq!(ring.span(), 10..12);
}

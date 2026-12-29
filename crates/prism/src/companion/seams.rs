// Adapted from Codex Prism 0.4.6 (efe7aea), ch10-rig, RMvdesi / XiGuaOhh.
// SPDX-License-Identifier: GPL-3.0-only
//! Resize the body by copying or removing plain rows and columns. Keep props rigid.
type Pixel = [u8; 4];
const N: usize = 24;
#[derive(Default)]
pub(super) struct Body([[Pixel; N]; N]);
impl Body {
    pub(super) fn put(&mut self, x: i32, y: i32, c: Pixel) {
        if let Some(pixel) = self
            .0
            .get_mut((y + 8) as usize)
            .and_then(|r| r.get_mut((x + 4) as usize))
        {
            *pixel = c
        }
    }
    pub(super) fn paint(
        &self,
        base: Pixel,
        dw: i32,
        dh: i32,
        draw: &mut impl FnMut(i32, i32, Pixel),
    ) -> [Axis; 2] {
        let mut cols = [[[0; 4]; N]; N];
        for (y, row) in self.0.iter().enumerate() {
            for (x, p) in row.iter().enumerate() {
                cols[x][y] = *p
            }
        }
        let xs = Axis::new(&cols, base, dw, 4, false);
        let ys = Axis::new(&self.0, base, dh, 8, true);
        for (y, &src_y) in ys.map.iter().enumerate() {
            for (x, &src_x) in xs.map.iter().enumerate() {
                let c = self.0[src_y][src_x];
                if c[3] != 0 {
                    draw(xs.start + x as i32, ys.start + y as i32, c)
                }
            }
        }
        [xs, ys]
    }
}
pub(super) struct Axis {
    map: Vec<usize>,
    start: i32,
    origin: i32,
}
impl Axis {
    fn new(lines: &[[Pixel; N]; N], base: Pixel, delta: i32, origin: i32, vertical: bool) -> Self {
        let visible = |r: &[Pixel; N]| r.iter().any(|p| p[3] != 0);
        let lo = lines.iter().position(visible).unwrap_or(0);
        let hi = lines.iter().rposition(visible).unwrap_or(N - 1);
        let len = hi + 1 - lo;
        let count = delta.unsigned_abs().min(len.saturating_sub(2) as u32) as usize;
        let mut picked = [false; N];
        let mut candidates = Vec::with_capacity(len);
        for i in lo..=hi {
            let blank = !visible(&lines[i]);
            let pure = !blank && lines[i].iter().all(|p| p[3] == 0 || *p == base);
            let same = i > lo && lines[i - 1] == lines[i] || i < hi && lines[i + 1] == lines[i];
            let score = (2 * i).abs_diff(lo + hi)
                + 2 * ((if pure {
                    0
                } else if same {
                    2
                } else {
                    20
                }) + 40 * blank as usize
                    + 30 * (vertical && i + 1 >= hi) as usize
                    + 8 * (i == lo || i == hi) as usize);
            candidates.push((score, i, pure));
        }
        candidates.sort_unstable();
        let mut chosen = 0;
        for force in [false, true] {
            for &(_, i, pure) in &candidates {
                if chosen == count {
                    break;
                }
                if picked[i] {
                    continue;
                }
                let ok = |j: usize| !picked[j] && lines[j] == lines[i];
                if !force && delta < 0 && !pure && !(i > lo && ok(i - 1) || i < hi && ok(i + 1)) {
                    continue;
                }
                picked[i] = true;
                chosen += 1;
            }
        }
        let mut map = Vec::with_capacity(len + count);
        for i in lo..=hi {
            if !picked[i] || delta > 0 {
                map.push(i)
            }
            if picked[i] && delta > 0 {
                map.push(i)
            }
        }
        let shift = len as i32 - map.len() as i32;
        let start = lo as i32 - origin
            + if vertical {
                shift
            } else {
                (shift + 1).div_euclid(2)
            };
        Self { map, start, origin }
    }
    pub(super) fn shift(&self, p: i32) -> i32 {
        let k = p + self.origin;
        let idx = self.map.partition_point(|&v| (v as i32) < k);
        let src = k.clamp(self.map[0] as i32, *self.map.last().unwrap() as i32 + 1);
        self.start + idx as i32 - src + self.origin
    }
}

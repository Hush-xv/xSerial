//! Coordinates in the application-owned background, never in the native editor.
#[derive(Clone, Copy, PartialEq)]
pub struct Lens {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub strength: f32,
}
impl Lens {
    #[inline]
    pub fn sample(self, u: f32, v: f32) -> [f32; 4] {
        let Lens {
            width,
            height,
            radius,
            strength,
        } = self;
        let x = u * width;
        let y = v * height;
        let r = radius.min(width * 0.5).min(height * 0.5).max(1.);
        let dx = r - x.min(width - x);
        let dy = r - y.min(height - y);
        let (a, b) = (dx.max(0.), dy.max(0.));
        let len = (a * a + b * b).sqrt();
        let edge = r - len - dx.max(dy).min(0.);
        let bevel = (1. - (edge / (r * 0.85).min(height * 0.23).min(16.)).clamp(0., 1.)).powi(2);
        let (nx, ny) = if len > 0. {
            (a / len, b / len)
        } else if dx >= dy {
            (1., 0.)
        } else {
            (0., 1.)
        };
        // The displacement texture stores unsigned bytes centred on 128.
        let bend = 118. * bevel;
        let scale = 22. * strength / 255.;
        let tx = u + scale * (bend * nx).round_ties_even() * (0.5 - u).signum() / width;
        let ty = v + scale * (bend * ny).round_ties_even() * (0.5 - v).signum() / height;
        [tx, ty, edge, bevel]
    }
}

// A resize may reuse the previous displacement until geometry settles.
// The cache is bounded by both entry count and total sample storage.
#[derive(Default)]
pub struct LensMap {
    current: usize,
    maps: Vec<(Lens, u32, u32, Vec<[f32; 4]>)>,
}
/// Interpolate displacement rather than texture coordinates to keep flat glass neutral.
#[inline]
pub fn offset(map: &[[f32; 4]], w: u32, h: u32, u: f32, v: f32) -> [f32; 4] {
    let (fw, fh) = (w as f32, h as f32);
    let x = (u * fw - 0.5).clamp(0., fw - 1.);
    let y = (v * fh - 0.5).clamp(0., fh - 1.);
    let i = (x as u32).min(w - 2);
    let j = (y as u32).min(h - 2);
    let k = (j * w + i) as usize;
    let (fx, fy) = (x - i as f32, y - j as f32);
    let mix =
        |a: usize| std::array::from_fn::<_, 4, _>(|q| map[a][q] + (map[a + 1][q] - map[a][q]) * fx);
    let a = mix(k);
    let b = mix(k + w as usize);
    let mut p = std::array::from_fn(|q| a[q] + (b[q] - a[q]) * fy);
    p[0] -= (x + 0.5) / fw;
    p[1] -= (y + 0.5) / fh;
    p
}
impl LensMap {
    pub fn cached(&self, lens: Lens, w: u32, h: u32) -> bool {
        self.maps.iter().any(|m| (m.0, m.1, m.2) == (lens, w, h))
    }
    pub fn last(&self) -> Option<(u32, u32, &[[f32; 4]])> {
        self.maps
            .get(self.current)
            .map(|m| (m.1, m.2, m.3.as_slice()))
    }
    pub fn prepare(&mut self, lens: Lens, w: u32, h: u32) -> &[[f32; 4]] {
        if let Some(i) = self
            .maps
            .iter()
            .position(|m| (m.0, m.1, m.2) == (lens, w, h))
        {
            // A hit selects the resize fallback without changing insertion order.
            self.current = i;
        } else {
            let count = w as usize * h as usize;
            while !self.maps.is_empty()
                && (self.maps.len() >= 4
                    || count + self.maps.iter().map(|m| m.3.len()).sum::<usize>() > 1_048_576)
            {
                self.maps.remove(0);
            }
            let mut samples = Vec::with_capacity(count);
            for y in 0..h {
                let v = (y as f32 + 0.5) / h as f32;
                samples.extend((0..w).map(|x| lens.sample((x as f32 + 0.5) / w as f32, v)));
            }
            self.current = self.maps.len();
            self.maps.push((lens, w, h, samples));
        }
        &self.maps[self.current].3
    }
}
#[test]
fn cache_matches_direct_sampling() {
    let mut map = LensMap::default();
    for strength in [0.58, 0.58, 0., 1.] {
        let lens = Lens {
            width: 60.,
            height: 30.,
            radius: 10.,
            strength,
        };
        let a = map.prepare(lens, 30, 15);
        for (i, v) in a.iter().enumerate() {
            assert_eq!(
                *v,
                lens.sample(((i % 30) as f32 + 0.5) / 30., ((i / 30) as f32 + 0.5) / 15.)
            );
        }
    }
}

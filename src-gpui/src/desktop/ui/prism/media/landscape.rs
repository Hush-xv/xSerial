//! Deterministic raster port of Codex Prism scenes.js (GPL-3.0-only,
//! efe7aea66f3d4eac7a3a852a3ac86e72e010ecc1). Logical canvas: 1600 by 900.
//! The small and full plates consume the same random sequence.
use super::{mix, unpack};
use image::RgbaImage;
type Color = [f32; 3];
const COLORS: [[u32; 7]; 6] = [
    [
        0x050e24, 0x123556, 0x60d7bb, 0xb3ead0, 0x273355, 0x102239, 0x071124,
    ],
    [
        0x221c48, 0x935579, 0xf3a378, 0xffe4ac, 0x754157, 0x44223f, 0x1c192f,
    ],
    [
        0x090a22, 0x302f68, 0x887ac8, 0xd8c8fa, 0x494777, 0x252652, 0x0d1331,
    ],
    [
        0x92afbe, 0xd1dddf, 0xffedcf, 0xfffae8, 0x98a5a2, 0x587679, 0x29434e,
    ],
    [
        0xb4c4df, 0xf3cebc, 0xffe6bb, 0xfffcde, 0xde996e, 0xbd6e50, 0x7d3b42,
    ],
    [
        0x09314e, 0x127f94, 0x9ddccb, 0xf5fada, 0x387581, 0x114b61, 0x072b43,
    ],
];

struct Canvas {
    image: RgbaImage,
    scale: f32,
}
impl Canvas {
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: Color, a: f32) {
        let k = self.scale;
        let hi = ((y + h) * k).ceil().min(self.image.height() as f32) as u32;
        let right = ((x + w) * k).ceil().min(self.image.width() as f32) as u32;
        for row in (y * k) as u32..hi {
            let v = coverage(row, y * k, (y + h) * k) * a;
            for col in (x * k) as u32..right {
                let weight = coverage(col, x * k, (x + w) * k) * v;
                let pixel = self.image.get_pixel_mut(col, row);
                for i in 0..3 {
                    pixel[i] = (pixel[i] as f32 + (c[i] - pixel[i] as f32) * weight).round() as u8;
                }
            }
        }
    }
    fn dot(&mut self, x: f32, y: f32, r: f32, c: Color, a: f32) {
        let k = self.scale;
        let step = 1. / k;
        for j in 0..(r * 2. * k).ceil() as u32 {
            let dy = (j as f32 + 0.5) * step - r;
            let dx = (r * r - dy * dy).max(0.).sqrt();
            self.rect(x - dx, y + dy - step * 0.5, dx * 2., step, c, a);
        }
    }
}
fn coverage(i: u32, l: f32, r: f32) -> f32 {
    (r.min(i as f32 + 1.) - l.max(i as f32)).clamp(0., 1.)
}
pub(super) fn render(id: usize, width: u32) -> RgbaImage {
    let c = COLORS[id - 1].map(unpack);
    let mut seed = 901 + (id as u32 - 1) * 303;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f32 / 4294967296.
    };
    let night = id <= 3;
    let lake = matches!(id, 1 | 3 | 6);
    let k = width as f32 / 1600.;
    let sx = if (2..=4).contains(&id) { 1160. } else { 492. };
    let sy = match id {
        3 => 229.,
        2 => 474.,
        _ => 322.,
    };
    let mut g = Canvas {
        image: RgbaImage::from_fn(width, width * 9 / 16, |i, j| {
            let x = (i as f32 + 0.5) / k;
            let y = (j as f32 + 0.5) / k;
            let t = y / 630.;
            let mut color = if t < 0.54 {
                mix(c[0], c[1], t / 0.54)
            } else if t < 0.92 {
                mix(c[1], c[2], (t - 0.54) / 0.38)
            } else {
                mix(c[2], c[3], ((t - 0.92) / 0.08).min(1.))
            };
            if id != 1 {
                let d = ((x - sx).powi(2) + (y - sy).powi(2)).sqrt();
                for (r, a) in [(418., 136.), (128., 132.)] {
                    color = mix(color, c[3], (1. - d / r).max(0.) * a / 255.);
                }
                color = mix(
                    color,
                    c[3],
                    ((if id == 3 { 71. } else { 54. } - d) * k + 0.5).clamp(0., 1.),
                );
            }
            image::Rgba([color[0] as u8, color[1] as u8, color[2] as u8, 255])
        }),
        scale: k,
    };
    if night {
        for _ in 0..430 {
            let (x, y) = (rand() * 1600., rand() * 513.);
            let alpha = (1. - y / 516.) * rand();
            g.dot(x, y, rand().powi(4) * 1.7 + 0.5, unpack(0xf6f3fa), alpha);
        }
    }
    if id == 1 {
        for (layer, ink) in [0x25e1b2, 0x8184ff].into_iter().enumerate() {
            let a = layer as f32;
            let rgb = unpack(ink);
            for i in 0..800 {
                let t = i as f32 / 800.;
                let b = 420. - 220. * t
                    + 98. * (6. * t + 1. + a).sin()
                    + 54. * (10. * t + a).sin()
                    + 60. * a;
                let h = 136. + 186. * (7. * t + 1.).sin().powi(2) + 34. * rand();
                let alpha = (0.65 + 0.35 * rand()) * if layer == 0 { 0.86 } else { 0.45 };
                for j in ((b - h) * k) as u32..((b + 60.) * k) as u32 {
                    let p = ((j as f32 + 0.5) / k - b + h) / (h + 60.);
                    let m = (p / 0.8).min((1. - p) / 0.2).max(0.) * alpha * 187. / 255.;
                    for col in (t * width as f32) as u32..((i + 1) as f32 * 2. * k) as u32 {
                        let pixel = g.image.get_pixel_mut(col, j);
                        for ch in 0..3 {
                            let v = pixel[ch] as f32;
                            pixel[ch] = (v + (255. - v) * m * rgb[ch] / 255.) as u8;
                        }
                    }
                }
            }
        }
    }
    for (layer, y) in [
        520.,
        584.,
        643.,
        if lake { 879. } else { 722. },
        if lake { 958. } else { 835. },
    ]
    .into_iter()
    .enumerate()
    {
        if layer == 3 && lake {
            for row in (624. * k) as u32..g.image.height() {
                let t = ((row as f32 / k - 625.) / 275.).clamp(0., 1.);
                let col = if t < 0.5 {
                    mix(c[2], c[1], t * 2.)
                } else {
                    mix(c[1], c[0], t * 2. - 1.)
                };
                g.rect(0., row as f32 / k, 1600., 1. / k, col, 1.);
            }
            for _ in 0..1650 {
                let (t, x) = (rand(), rand() * 1600.);
                let lit = (sx - x).abs() < (30. + 240. * t) * rand();
                let a = rand() * if lit { 0.77 } else { 0.2 };
                g.rect(
                    x,
                    625. + 275. * t,
                    3. + rand() * 110. * t,
                    1. + 2. * t,
                    c[if lit { 3 } else { 5 }],
                    a,
                );
            }
        }
        let phase = rand() * 12.;
        let mut ridge = [0f32; 1601];
        for octave in 1..=9 {
            let freq = (1 << octave) as f32;
            let gain = 255. / freq.powf(0.78);
            let _ = rand();
            let mut b = rand() - 0.5;
            let mut a = 0.;
            let mut prev = -1;
            for (i, v) in ridge.iter_mut().enumerate() {
                let t = i as f32 * freq / 1600.;
                if t as i32 != prev {
                    a = b;
                    b = rand() - 0.5;
                    prev = t as i32;
                }
                *v += (a + (b - a) * t.fract()) * gain;
            }
        }
        let col = c[[4, 4, 5, 5, 6][layer]];
        for (i, v) in ridge.iter_mut().enumerate() {
            let u = i as f32 / 1600.;
            *v = y + if id == 5 {
                82. * (6. * u + phase).sin() + 14. * (phase + 9. * u).sin()
            } else {
                *v + 53. * (phase + 8. * u).sin() - 160. * ((u - 0.5) * 2.).abs().powi(3)
            };
        }
        for i in 0..width {
            let x = i as f32 / k;
            let j = x as usize;
            let top = ridge[j] + (ridge[j + 1] - ridge[j]) * x.fract();
            g.rect(
                x,
                top,
                1. / k,
                900. - top,
                col,
                if layer == 0 { 0.467 } else { 1. },
            );
            if id == 5 {
                g.rect(
                    x,
                    top + (x * 0.004 + phase).sin().max(0.) * 150.,
                    1. / k,
                    900.,
                    unpack(0x361233),
                    0.188,
                );
            }
        }
        if layer >= 3 && !matches!(id, 5 | 6) {
            for x in (0..1600).step_by(2) {
                let h = (rand().powi(3) + 0.12) * if layer == 4 { 68. } else { 27. };
                for n in [0., 1., 2.] {
                    let r = h * (0.08 + 0.029 * n);
                    let base = ridge[x] + 6. - (2. - n) * h * 0.23;
                    for i in 0..(h * 0.61 * k).ceil() as u32 {
                        let offset = i as f32 / k;
                        let w = r * (1. - offset / (0.61 * h));
                        g.rect(x as f32 - w, base - offset, 2. * w, 1. / k, col, 1.);
                    }
                }
            }
        }
    }
    if !night {
        for _ in 0..7 {
            let (x, y, len) = (
                1030. + rand() * 262.,
                252. + rand() * 135.,
                6. + rand() * 10.,
            );
            for i in -12..=12 {
                let t = i as f32 / 12.;
                let dy = if t < 0. {
                    t * (0.7 + 0.4 * t)
                } else {
                    t * (0.32 * t - 1.)
                };
                g.rect(x + t * len, y + dy * len, 1.6, 2., c[6], 1.);
            }
        }
    }
    if width > 336 {
        for pixel in g.image.pixels_mut() {
            let d = 7. * (rand() - 0.5);
            for c in &mut pixel.0[..3] {
                *c = (*c as f32 + d).round() as u8;
            }
        }
    }
    g.image
}

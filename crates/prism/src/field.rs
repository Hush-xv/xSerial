//! Both render paths use the same source clock, click envelope and glyph bank.
use crate::alphabet::FONT;
use image::RgbaImage;
use std::time::Instant;
// Bound simultaneous impulses, not the input rate. Both paths stop on the first empty slot.
pub const MAX_SOURCES: usize = 24;
// The glyph field has its own cyclic RGB ramps. Wallpaper tint affects the horizon and rim.
pub fn glyph_colors(dark: bool, warm: bool, tone: usize) -> [u32; 5] {
    const RAMPS: [[[u32; 4]; 6]; 2] = [
        [
            [0x4285f4, 0x9b72cb, 0xea4335, 0xfbbc04],
            [0x944a34, 0xd97757, 0xee9b7a, 0xf6bd60],
            [0x1b49b2, 0x3186ff, 0x5cc6fc, 0x8ce0ff],
            [0x5b21b6, 0x8b5cf6, 0xa58af8, 0xddd6fe],
            [0x92400e, 0xd97706, 0xf2b84b, 0xfde68a],
            [0x64748b, 0x94a3b8, 0xcbd5e1, 0xf1f5f9],
        ],
        [
            [0x2563eb, 0x7c3aed, 0xea4335, 0xd97706],
            [0x9a3412, 0xc25934, 0xd97757, 0xd97706],
            [0x1d4ed8, 0x2563eb, 0x0284c7, 0x38bdf8],
            [0x4c1d95, 0x6d28d9, 0x7c3aed, 0x9333ea],
            [0x78350f, 0xb45309, 0xd97706, 0xea580c],
            [0x1e293b, 0x334155, 0x475569, 0x64748b],
        ],
    ];
    let index = if tone == 0 {
        usize::from(warm)
    } else {
        tone + 1
    };
    let [a, b, c, d] = RAMPS[usize::from(!dark)][index];
    [
        if dark {
            0x909ab1
        } else if index == 0 || index == 2 {
            0x51627c
        } else {
            0x617389
        },
        a,
        b,
        c,
        d,
    ]
}

#[derive(Default)]
pub struct Sources {
    drops: Vec<DropWave>,
    serial: u32,
    load: f32,
    remainder: f32,
    last: Option<Instant>,
    moving: bool,
    tail: f32,
    pub decay: f32,
    pub burst: f32,
}
struct DropWave {
    x: f32,
    y: f32,
    radius: f32,
    amplitude: f32,
    elapsed: f32,
    duration: f32,
    frequency: f32,
}
impl Sources {
    fn gain(&self) -> f32 {
        let n = self.load + 1.;
        (0.8 * n).tanh() / (0.8_f32.tanh() * n)
    }
    pub fn press(&mut self, x: f32, y: f32) {
        if self.drops.len() == MAX_SOURCES {
            self.drops.remove(0);
        }
        self.serial = self.serial.wrapping_add(1);
        let n = self.serial.wrapping_mul(2654435761);
        self.drops.push(DropWave {
            x: (x / 7.).floor() * 7.,
            y: (y / 15.).floor() * 15.,
            radius: 36. * (0.78 + 0.92 * (n & 1023) as f32 / 1023.),
            amplitude: (0.78 + 0.72 * ((n >> 10) & 1023) as f32 / 1023.) * self.gain(),
            frequency: 6.,
            duration: if n & 0x100000 == 0 { 2. / 6. } else { 0.5 },
            elapsed: 0.,
        });
        self.load = (self.load + 1.).min(4.);
        self.moving = true;
    }
    pub fn launch(&mut self, x: f32, y: f32) {
        self.serial = self.serial.wrapping_add(1);
        self.burst = 1.;
        for (radius, amplitude, duration, frequency, elapsed) in
            [(1.45, 1.55, 0.42, 6.4, 0.), (2.35, 1.28, 0.56, 4.5, -0.035)]
        {
            if self.drops.len() == MAX_SOURCES {
                self.drops.remove(0);
            }
            self.drops.push(DropWave {
                x,
                y: if elapsed < 0. { (y - 15.).max(0.) } else { y },
                radius: 36. * radius,
                amplitude: amplitude * self.gain(),
                duration,
                frequency,
                elapsed,
            });
            self.load = (self.load + 0.22).min(4.);
        }
        self.moving = true;
    }
    pub fn undriven(&self) -> bool {
        self.drops.is_empty() && !self.settled()
    }
    pub fn generation(&self) -> u32 {
        self.serial
    }
    pub fn rest(&mut self) {
        if self.undriven() {
            self.moving = false;
            self.tail = 1.2 * 100_f32.ln();
            self.load = 0.;
            self.remainder = 0.;
        }
    }
    pub fn settled(&self) -> bool {
        !self.moving
    }
    pub fn steps(&mut self, now: Instant, running: bool) -> usize {
        let dt = self
            .last
            .replace(now)
            .map_or(0., |last| now.saturating_duration_since(last).as_secs_f32());
        if !running {
            return 0;
        }
        self.decay = (-dt / 1.2).exp();
        self.burst *= (-dt.min(0.05) / 0.38).exp();
        if self.burst < 0.015 {
            self.burst = 0.;
        }
        if !self.moving {
            if self.tail <= 0. {
                return 0;
            }
            self.tail -= dt;
            return 1;
        }
        self.remainder = (self.remainder + dt.min(0.05) * 600.).min(60.);
        let n = self.remainder.floor().min(12.);
        self.remainder -= n;
        n as usize
    }
    pub fn tick(&mut self) -> [[f32; 4]; MAX_SOURCES] {
        let mut result = [[0.; 4]; MAX_SOURCES];
        self.load *= (-1f32 / 540.).exp();
        let mut packets = result.iter_mut();
        for src in &mut self.drops {
            src.elapsed += 1. / 600.;
            if src.elapsed <= 0. {
                continue;
            }
            let Some(packet) = packets.next() else {
                break;
            };
            let phase = std::f32::consts::PI * src.elapsed;
            let force = 1.4
                * src.amplitude
                * (phase / src.duration).sin()
                * (2. * src.frequency * phase).cos()
                * std::f32::consts::TAU
                * src.frequency
                / 600.;
            *packet = [src.x, src.y, 0.5 / src.radius.powi(2), force];
        }
        self.drops.retain(|s| s.elapsed < s.duration);
        result
    }
}

pub fn noise(x: f32, y: f32) -> f32 {
    let hash = |i: i32, j: i32| {
        let n = (i as u32)
            .wrapping_mul(374761393)
            .wrapping_add((j as u32).wrapping_mul(668265263));
        let m = (n ^ (n >> 13)).wrapping_mul(1274126177);
        (m ^ (m >> 16)) as f32 / 4294967296.
    };
    let (i, j) = (x.floor() as i32, y.floor() as i32);
    let smooth = |t: f32| t * t * (3. - 2. * t);
    let u = smooth(x - i as f32);
    let v = smooth(y - j as f32);
    let row = |j| hash(i, j) * (1. - u) + hash(i + 1, j) * u;
    row(j) * (1. - v) + row(j + 1) * v
}
pub fn fbm(x: f32, y: f32) -> f32 {
    noise(x, y) * 0.57 + noise(2. * x, 2. * y) * 0.29 + noise(4. * x, 4. * y) * 0.14
}
#[derive(Default)]
pub struct Waves {
    drive: Vec<f32>,
    cells: Vec<f32>,
    velocity: Vec<f32>,
    speed: Vec<f32>,
    glow: Vec<f32>,
    turbulence: Vec<f32>,
    dims: (usize, usize),
    sources: Sources,
}
impl Waves {
    pub fn press(&mut self, x: f32, y: f32) {
        self.sources.press(x, y)
    }
    fn advance(&mut self, now: Instant, running: bool) {
        let (w, h) = self.dims;
        let steps = self.sources.steps(now, running);
        if steps > 0 && self.sources.undriven() && self.cells.iter().all(|z| z.abs() <= 0.003) {
            self.sources.rest();
        }
        if steps > 0 && self.sources.settled() {
            self.cells.fill(0.);
            self.velocity.fill(0.);
            self.speed.fill(80.);
            for g in &mut self.glow {
                *g *= self.sources.decay;
                if *g < 0.01 {
                    *g = 0.;
                }
            }
            return;
        }
        for step in 0..steps {
            let packets = self.sources.tick();
            for j in 0..h {
                for i in 0..w {
                    let k = j * w + i;
                    let mut force = 0.;
                    for [sx, sy, r, a] in packets {
                        if r == 0. {
                            break;
                        }
                        let d = (7. * i as f32 - sx).powi(2) + (15. * j as f32 - sy).powi(2);
                        force += a * (-d * r).exp();
                        self.speed[k] = self.speed[k].max(80. + 1020. * (-d.sqrt() / 240.).exp());
                    }
                    let z = &self.cells;
                    let dx = z[k - i.min(1)] + z[k + (w - 1 - i).min(1)] - 2. * z[k];
                    let dy = z[k - j.min(1) * w] + z[k + (h - 1 - j).min(1) * w] - 2. * z[k];
                    let border = (1. - i.min(w - i - 1).min(j.min(h - j - 1)) as f32 / 6.).max(0.);
                    let v = self.velocity[k];
                    self.velocity[k] = v
                        + ((self.speed[k] * self.turbulence[k]).powi(2) * (dx / 49. + dy / 225.)
                            - (1. + 12. * border * border) * v)
                            / 600.;
                    self.drive[k] = force;
                }
            }
            for (k, ((z, v), g)) in self
                .cells
                .iter_mut()
                .zip(&self.velocity)
                .zip(&mut self.glow)
                .enumerate()
            {
                *z = (*z + v / 600.) * (1. - 0.35 / 600.) + self.drive[k];
                if z.abs() > 0.9 {
                    *z = z.signum() * (0.9 + 0.7 * ((z.abs() - 0.9) / 0.7).tanh());
                }
                if step + 1 == steps {
                    *g = (*g * self.sources.decay).max((z.abs() * 3.5).tanh());
                }
            }
        }
    }
    pub fn draw(
        &mut self,
        colors: [u32; 5],
        tone: usize,
        rows: &GlyphRows,
        dpi: f32,
        launch: bool,
        width: f32,
        height: f32,
        t: f32,
        pointer: Option<(f32, f32)>,
        age: f32,
        alpha: f32,
        intensity: f32,
        nebula_lift: f32,
        bank: usize,
        now: Instant,
        active: bool,
        dark: bool,
    ) -> RgbaImage {
        let (w, h) = (
            ((width / 7.).ceil() as usize).clamp(3, 380),
            ((height / 15.).ceil() as usize).clamp(3, 140),
        );
        if self.dims != (w, h) {
            *self = Self {
                dims: (w, h),
                drive: vec![0.; w * h],
                cells: vec![0.; w * h],
                velocity: vec![0.; w * h],
                speed: vec![80.; w * h],
                glow: vec![0.; w * h],
                turbulence: (0..w * h)
                    .map(|k| {
                        (1. + 1.44
                            * (noise((k % w) as f32 * 7. / 180., (k / w) as f32 * 15. / 180.)
                                - 0.5))
                            .clamp(0.3, 1.4)
                    })
                    .collect(),
                ..Default::default()
            };
        }
        if launch {
            self.sources.launch(width * 0.5, height * 0.62);
        }
        self.advance(now, active);
        let mut out = RgbaImage::new(
            (width * dpi).round().clamp(2., 2560.) as u32,
            (height * dpi).round().clamp(2., 1600.) as u32,
        );
        let sx = out.width() as f32 / width;
        let sy = out.height() as f32 / height;
        let palette = colors.map(|c| {
            [
                c as u8 as f32,
                (c >> 8) as u8 as f32,
                (c >> 16) as u8 as f32,
            ]
        });
        let spectrum = |phase: f32| {
            let p = phase.rem_euclid(1.) * 4.;
            let i = p as usize % 4;
            let t = p.fract();
            std::array::from_fn::<_, 3, _>(|k| {
                let a = palette[1 + i][k];
                let b = palette[1 + (i + 1) % 4][k];
                a + (b - a) * t
            })
        };
        let mono = tone == 4;
        let fog_gain =
            intensity * (0.35 + 0.65 * nebula_lift) * if mono { 0.58 * 0.45 } else { 0.58 };
        let aura_gain = if mono { 0.48 * 0.55 } else { 0.48 };
        let burst = self.sources.burst;
        let gain = intensity.powi(2);
        let gain = if burst > 0. {
            (gain.max(0.96) + 0.34 * burst).min(1.35)
        } else {
            gain
        };
        let knee = 0.2 * (1. - 0.38 * burst);
        let (lobes, hues) = nebula(t, width, height, !active);
        for j in 1..h - 1 {
            for i in 1..w - 1 {
                let k = j * w + i;
                let (x, y) = (i as f32 * 7., j as f32 * 15.);
                let (u, v) = (x / width, y / height);
                let mask = (v / 0.2).min(1.)
                    * ((1. - v) / 0.18).min(1.)
                    * smooth(u.min(1. - u) * 20.)
                    * smooth(v.min(1. - v) * 20.)
                    * (((u - 0.5) * 4.2).powi(2) + ((v - 0.5) * 6.).powi(2)).min(1.);
                let (local_aura, angle) =
                    pointer.filter(|_| age < 0.72).map_or((0., 0.), |(px, py)| {
                        let d = (x - px).hypot(y - py) / 198.;
                        let edge = smooth(1. - d);
                        (
                            edge * (0.35 + 0.65 * edge),
                            turns(x - px, y - py) + 0.5 - 0.45 * d + t * 0.6,
                        )
                    });
                let aura = local_aura * intensity.powi(2) * (1. - age / 0.72).max(0.);
                let wave = (self.cells[k].abs() * 3.5).tanh();
                let glow = self.glow[k];
                let seed = (k as u32).wrapping_mul(2654435761);
                let cloud = fbm((x + 8. * t) / 100., y / 100.);
                let breath = 0.88
                    - 0.12 * (t * 0.5984 - 10.681415 * fbm(x / 280. + 53., y / 280. + 71.)).cos();
                let idle = if dark { 0.13 } else { 0.172 }
                    * (0.22 + 0.78 * smooth((cloud - 0.595) * 5.))
                    * breath;
                let mut fog = 0.;
                let mut scatter = [0.; 3];
                let mut energy = spectrum(angle).map(|v| v * aura * aura_gain);
                let mut crest = 0.;
                for ([cx, cy, r, amp], base) in lobes.into_iter().zip(hues) {
                    let d = (x - cx).hypot(y - cy) / r;
                    let edge = smooth(1. - d);
                    let q = intensity * amp * edge * (0.3 + 0.7 * edge);
                    fog += q;
                    if q > 0. {
                        let tint = spectrum(base + 0.22 * turns(x - cx, y - cy) - 0.26 * d);
                        for k in 0..3 {
                            scatter[k] += tint[k] * q;
                        }
                    }
                }
                let mut pulse = 0.;
                if glow >= 0.01 {
                    let patch =
                        0.3 + 0.7 * smooth((fbm(x / 60. + 31., y / 60. + 17.) - 0.35) / 0.3);
                    pulse = 0.7 * (patch * (wave * 0.85 + glow * 0.3) / 0.7).tanh();
                    let gx = (self.cells[k + 1] - self.cells[k - 1]) / 14.;
                    let gy = (self.cells[k + w] - self.cells[k - w]) / 30.;
                    let level = (smooth(
                        ((wave * (0.78 + 0.34 * burst)).max(60. * gx.hypot(gy)) - knee)
                            / (1. - knee),
                    ) * 7.)
                        .round();
                    crest = level / 7.
                        * gain
                        * 0.68
                        * if mono { 0.45 } else { 1. }
                        * (0.88 + 0.12 * local_aura);
                    let hue =
                        (3. * turns(gx, gy) + 0.3 * (self.cells[k] * 2.4).tanh()).rem_euclid(1.);
                    let tint = spectrum((hue * 32.).floor() / 32.);

                    for c in 0..3 {
                        energy[c] += tint[c] * crest;
                    }
                }
                let lift = if dark {
                    0.624 * intensity * aura + intensity * nebula_lift * 1.08 * fog.min(1.)
                } else {
                    (0.72 + 0.624 * intensity) * aura
                        + intensity * nebula_lift * 0.7128 * fog.min(1.)
                        + 0.62 * crest
                };
                let l =
                    ((idle + pulse) * (1. + lift) * alpha * mask).min(if dark { 1. } else { 0.88 });
                if l < 0.01 {
                    continue;
                }
                let phase = (t * 2.) as usize;
                let id = match bank {
                    0 => glyph_index(i as u32, j as u32, phase as u32) as usize,
                    1 => match ((seed >> 10) as usize + phase) % 16 {
                        n @ 10.. => n + 26,
                        n => n,
                    },
                    _ => ((seed >> 10) as usize + phase) % 2,
                };
                let amount = fog_gain * fog.min(1.) + aura_gain * aura + crest;
                let tint = (amount.min(0.74) * if dark { 1. } else { 1.36 }).min(0.96);
                let wave_mix = (1.15 * wave).max(0.42 * glow).min(1.);
                let rgb = std::array::from_fn::<_, 3, _>(|c| {
                    let wave_color = if dark {
                        [242., 219., 198.]
                    } else {
                        if tone <= 1 {
                            [212., 106., 47.]
                        } else {
                            [196., 112., 55.]
                        }
                    };
                    let ink = palette[0][c] * (1. - wave_mix) + wave_color[c] * wave_mix;
                    let light =
                        (energy[c] + fog_gain * scatter[c] / fog.max(1.)) / amount.max(0.0001);
                    (ink + (light - ink) * tint) as u8
                });
                let left = (x * sx).round() as u32;
                let top = (y * sy).round() as u32;
                let cw = (((x + 7.) * sx).round() as u32).saturating_sub(left);
                let ch = (((y + 15.) * sy).round() as u32).saturating_sub(top);
                for row in 0..ch {
                    let off = 4 + id * 60 + (row * rows[1] / ch) as usize * 2;
                    for col in 0..cw {
                        let col_src = col * rows[0] / cw;
                        let bits = rows[off + (col_src / 8) as usize] >> (4 * (col_src % 8));
                        let a = l * (bits & 15) as f32 / 15.;
                        if a >= 0.01
                            && let Some(dst) = out.get_pixel_mut_checked(left + col, top + row)
                        {
                            *dst = image::Rgba([rgb[0], rgb[1], rgb[2], (a * 255.).round() as u8]);
                        }
                    }
                }
            }
        }
        out
    }
}
fn smooth(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn turns(x: f32, y: f32) -> f32 {
    y.atan2(x + 1e-6) / std::f32::consts::TAU
}

// Centers and radii use logical pixels so resizing never stretches the light.
pub fn nebula(time: f32, width: f32, height: f32, still: bool) -> ([[f32; 4]; 3], [f32; 3]) {
    let t = if still { 2.4 } else { time };
    let diagonal = width.hypot(height);
    let hues =
        std::array::from_fn(|i| [0.04, 0.54, 0.8][i] + 0.14 * (t * 0.09 + 2.1 * i as f32).sin());
    let lobes = std::array::from_fn(|i| {
        let phase = std::f32::consts::TAU * t / [8.4, 10.8, 12.8][i] + [0.35, 2.45, 4.55][i];
        let gain = if still {
            0.28
        } else {
            0.04 + 0.96 * smooth(0.5 + 0.5 * phase.sin()).powf(1.3)
        };
        let angle = [2.85, 0.52, 4.62][i]
            + t * [0.045, -0.051, 0.057][i]
            + 0.52 * (t * [0.13, 0.153, 0.176][i] + 1.7 * i as f32).sin();
        let radius = 0.34 + 0.045 * (t * [0.11, 0.129, 0.148][i] + 1.1 * i as f32).cos();
        [
            width * (0.5 + 1.06 * radius * angle.cos()),
            height * (0.5 + 0.92 * radius * angle.sin()),
            diagonal * (0.29 + 0.06 * gain),
            gain,
        ]
    });
    (lobes, hues)
}
// One register of dimensions, then 62 glyphs up to 14 x 30, two words per row.
pub type GlyphRows = [u32; 3724];
pub fn fallback_rows() -> GlyphRows {
    let mut rows = [0; 3724];
    rows[..2].copy_from_slice(&[7, 15]);
    for (i, glyph) in FONT.iter().enumerate() {
        for (x, bits) in glyph.iter().enumerate() {
            for y in 0..7 {
                if bits & (1 << y) != 0 {
                    rows[4 + i * 60 + (y + 4) * 2] |= 15 << (4 * (x + 1));
                }
            }
        }
    }
    rows
}

pub fn glyph_index(column: u32, row: u32, tick: u32) -> u32 {
    fn hash(x: u32, y: u32) -> f64 {
        let a = x
            .wrapping_mul(374761393)
            .wrapping_add(y.wrapping_mul(668265263));
        let b = (a ^ (a >> 13)).wrapping_mul(1274126177);
        (b ^ (b >> 16)) as f64 / 4294967296.
    }
    let digit = hash(
        column.wrapping_mul(7).wrapping_add(tick.wrapping_mul(13)),
        row.wrapping_mul(11).wrapping_add(tick.wrapping_mul(3)),
    ) < 0.3;
    let v = hash(
        column.wrapping_mul(131).wrapping_add(tick),
        row.wrapping_mul(197).wrapping_add(tick.wrapping_mul(7)),
    );
    if digit {
        (v * 10.) as u32
    } else {
        10 + (v * 52.) as u32
    }
}

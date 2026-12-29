use super::{Act, Pet, sprite::CHROMA};
#[derive(Default)]
pub(super) struct Sparks {
    items: std::collections::VecDeque<Particle>,
    last: [Option<(Act, usize)>; 4],
    trail: Option<usize>,
}
struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    color: [u8; 4],
    size: i32,
    born: usize,
    gentle: bool,
}
impl Pet {
    pub(super) fn paint_sparks(
        &mut self,
        out: &mut image::RgbaImage,
        kind: usize,
        x: u32,
        y: u32,
        act: Act,
        t: usize,
        state: usize,
    ) {
        let last = self.sparks.last[kind - 1].replace((act, state));
        let changed = last != Some((act, state));
        let trail = kind == 1
            && self.rainbow_coat
            && (self.flights[0].is_some()
                || self.drag.as_ref().is_some_and(|d| d.id == 1 && d.moved)
                || self.encounter.is_some_and(|(start, a, _, _)| {
                    self.last_team[a] == 1 && t as f32 / 10. - start < 1.
                }));
        let gentle = act == Act::Chroma && !self.rainbow_coat || trail && !changed;
        if t > 0
            && self.inspect.tick.is_none()
            && (changed && (matches!(act, Act::Chroma | Act::Boost) || state == 2)
                || trail && self.sparks.trail != Some(t))
        {
            if trail {
                self.sparks.trail = Some(t)
            }
            let count = if gentle { 6 } else { 12 };
            for i in 0..count {
                let mut rand = || self.roll() as f32 / 16777216.;
                let angle = if gentle {
                    -std::f32::consts::PI * (0.25 + rand() * 0.5)
                } else {
                    std::f32::consts::TAU * i as f32 / count as f32 + (rand() - 0.5) * 0.18
                };
                let speed = if gentle {
                    0.6 + rand() * 0.9
                } else {
                    2.2 + (i % 2) as f32 * 1.15 + rand() * 0.6
                };
                let p = Particle {
                    x: x as f32 + if gentle { (rand() - 0.5) * 14. } else { 0. },
                    y: y as f32 - if gentle { 20. + rand() * 8. } else { 18. },
                    vx: angle.cos() * speed,
                    vy: angle.sin() * speed - if gentle { 0.8 } else { 1.1 },
                    size: if !gentle && i % 3 == 0 { 4 } else { 3 },
                    born: t,
                    color: CHROMA[i % 5],
                    gentle,
                };
                if self.sparks.items.len() == 48 {
                    self.sparks.items.pop_front();
                }
                self.sparks.items.push_back(p);
            }
        }
        if self.last_team.iter().rev().find(|&&v| v != 0) != Some(&kind) {
            return;
        }
        self.sparks.items.retain(|p| {
            if t < p.born {
                return false;
            }
            let n = t - p.born + 1;
            if n > if p.gentle { 6 } else { 11 } {
                return false;
            }
            let color = if n % 3 == 1 { [255; 4] } else { p.color };
            let n = n as f32;
            let x = 3 * ((p.x + n * p.vx) / 3.).round() as i32;
            let y = 3 * ((p.y + n * p.vy + 0.14 * n * (n - 1.)) / 3.).round() as i32;
            for i in x..x + p.size {
                for j in y..y + p.size {
                    if let Some(px) = out.get_pixel_mut_checked(i as u32, j as u32) {
                        *px = image::Rgba(color)
                    }
                }
            }
            true
        });
        self.settling |= !self.sparks.items.is_empty();
    }
}

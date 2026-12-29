//! Interaction and stage geometry. Main actors are 1..=4, mini crabs 5..=7.
//! Positions are normalized only for storage. Tests for contact use stage pixels.
use super::{Act, Drag, Event, Pet};
use std::time::Instant;

#[derive(Clone, Copy)]
pub struct Lighting {
    pub rim: Option<(f32, f32)>,
    pub color: [u8; 3],
    pub accent: [u8; 3],
    pub dark: bool,
}

#[derive(Default, Clone, Copy)]
pub(super) struct Light {
    rim: ([u8; 3], f32, f32),
    prop: ([u8; 3], f32, f32),
}
impl Lighting {
    pub(super) fn at(self, x: f32, lift: f32, prop: Option<(usize, f32)>, t: f32) -> Light {
        let (source, strength) = self.rim.unwrap_or((x, 0.));
        let dx = source - x;
        let level =
            (strength * (1. - dx.abs() / 240.).max(0.) * (1. - lift.abs() / 48.).max(0.) * 5.)
                .round()
                / 5.;
        let rim = (
            self.color,
            level * if self.dark { 0.62 } else { 0.4 },
            (dx / 75.).round().clamp(-2., 2.) * 0.5,
        );
        let (kind, origin) = prop.unwrap_or((0, x));
        let (rgb, gain) = match kind {
            2 | 3 => ([255, 193, 103], 0.55),
            4 | 5 => ([255, 153, 77], 0.48 + 0.09 * (t * 7.).sin()),
            6 | 7 => (self.accent, 0.55 + 0.08 * (t * 2.).sin()),
            _ => ([0; 3], 0.),
        };
        let dist = (1. - (x - origin).abs() / 240.).max(0.);
        let k = dist
            * (0.45 + 0.55 * dist)
            * (1. - lift.abs() / 56.).max(0.)
            * if self.dark { 1. } else { 0.55 };
        Light {
            rim,
            prop: (
                rgb,
                (10. * gain * k).round() / 10.,
                if (origin - x).abs() <= 24. {
                    0.
                } else {
                    ((origin - x) / 42.).round().clamp(-2., 2.) * 0.5
                },
            ),
        }
    }
}
impl Light {
    pub(super) fn shade(self, mut ink: [u8; 4], x: i32, y: i32) -> [u8; 4] {
        for (rgb, level, dir) in [self.rim, self.prop] {
            if level <= 0. {
                continue;
            }
            let edge = (((x as f32 - 5.5) * dir).max(0.) / 5.5).powi(2);
            let amount = level * (edge * 0.78 + 0.68 * (1. - y as f32 / 12.).max(0.)).min(1.);
            for (ch, src) in ink[..3].iter_mut().zip(rgb.into_iter().rev()) {
                *ch = (*ch as f32 + (src as f32 - *ch as f32) * amount).round() as u8;
            }
        }
        ink
    }
}

pub(super) struct Flight {
    start: Instant,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    hit: f32,
    angry: bool,
}
impl Flight {
    fn launch(pos: (f32, f32), vx: f32, vy: f32, floor: f32, h: f32) -> Self {
        let gravity = 1944. / h;
        let hit = (-vy + (vy * vy + 2. * gravity * (floor - pos.1).max(0.)).sqrt()) / gravity;
        Self {
            start: Instant::now(),
            x: pos.0,
            y: pos.1,
            vx,
            vy,
            hit,
            angry: false,
        }
    }
}

impl Pet {
    pub fn participants(&self, id: usize, event: Event) -> [usize; 4] {
        match event {
            Event::Mini | Event::Done => self.last_team,
            Event::Theater | Event::Handoff => [self.worker(), 0, 0, 0],
            Event::Stack => self.last_team.map(|k| {
                if k > 0 && self.root(k).0 == self.root(id).0 {
                    k
                } else {
                    0
                }
            }),
            Event::Meet => [id, self.partner, 0, 0],
            _ => [id, 0, 0, 0],
        }
    }
    pub fn take_encounter(&mut self) -> Option<[usize; 4]> {
        self.encounter_reward.take()
    }
    fn pick(&self, x: f32, y: f32, w: f32, h: f32) -> Option<usize> {
        let inside = |(u, v, r): (f32, f32, f32)| (x - u * w).abs().max((y - v * h).abs()) < r * w;
        self.mini
            .iter()
            .position(|hit| hit.is_some_and(inside))
            .map(|j| j + 5)
            .or_else(|| {
                self.hit
                    .iter()
                    .rev()
                    .flatten()
                    .find(|&&(u, v, r, _)| inside((u, v, r)))
                    .map(|v| v.3)
            })
    }
    pub fn feed(&mut self, x: f32, y: f32, w: f32, h: f32, event: Event) -> Option<usize> {
        let id = self.pick(x, y, w, h).filter(|&id| id <= 4)?;
        self.perform(id, event);
        Some(id)
    }
    fn center(&self, id: usize) -> Option<(f32, f32)> {
        if id > 4 {
            self.mini[id - 5].map(|(x, y, _)| (x, y))
        } else {
            self.hit
                .iter()
                .flatten()
                .find(|p| p.3 == id)
                .map(|p| (p.0, p.1))
        }
    }
    pub(super) fn kick(&mut self, id: usize, vx: f32, vy: f32, anticipate: bool) {
        let Some(pos) = self.center(id) else { return };
        let (w, h, side) = self.size;
        let radius = if id > 4 { 6. } else { side * 0.5 };
        let floor = 1. - (6. + radius) / h;
        let mut f = Flight::launch(pos, vx * 60. / w, vy * 60. / h, floor, h);
        if anticipate {
            f.start += std::time::Duration::from_millis(200);
        }
        self.flights[id - 1] = Some(f);
    }
    pub(super) fn dismount(&mut self, id: usize) {
        let base = std::mem::take(&mut self.holders[id - 1]);
        if let Some(i) = self.holders.iter().position(|&k| k == id) {
            self.holders[i] = base;
            // Keep the entire upper chain together while its foot falls through the gap.
            self.falls[i] = Some((
                Instant::now(),
                if id > 4 { 12. } else { self.size.2 },
                self.center(i + 1).map(|v| v.0),
            ));
        }
        self.falls[id - 1] = None;
        self.taps = [None; 3];
    }
    pub(super) fn tower_position(
        &mut self,
        id: usize,
        w: u32,
        h: u32,
        side: u32,
        edge: u32,
    ) -> Option<(u32, u32)> {
        let (root, _) = self.root(id);
        if id == root && self.falls[id - 1].is_none() && !self.holders.contains(&id) {
            return None;
        }
        let mut cx = if root > 4 {
            edge.saturating_sub(9 + (root as u32 - 5) * 19)
        } else {
            let slot = self.last_team.iter().position(|&k| k == root)? as u32;
            w.saturating_sub(self.inset + side / 2 + slot * (side + 5))
        } as f32;
        let dim = |k| if k > 4 { 12 } else { side };
        let mut rise = 0.;
        let mut k = id;
        for _ in 0..7 {
            if let Some((start, dist, x)) = self.falls[k - 1] {
                let d = start.elapsed().as_secs_f32();
                let remain = (dist - 39. * d - 972. * d * d).max(0.);
                rise += remain;
                if let Some(u) = x {
                    cx += (u * w as f32 - cx) * (1. - d / 0.25).max(0.);
                }
                if d >= 0.25 {
                    self.falls[k - 1] = None;
                }
            }
            let b = self.holders[k - 1];
            if b == 0 {
                break;
            }
            rise += self.step(b, k);
            k = b;
        }
        let sz = dim(id);
        Some((
            (cx - sz as f32 * 0.5).round().clamp(0., (w - sz) as f32) as u32,
            (h - 6 - sz).saturating_sub(rise as u32),
        ))
    }
    fn step(&self, holder: usize, rider: usize) -> f32 {
        // Match the original foot spacing, scaled with the selected body.
        if holder > 4 {
            16.
        } else {
            let nominal = match (holder == 3, rider > 4) {
                (true, true) => 13.,
                (false, true) => 16.,
                (true, false) => 22.,
                _ => 25.,
            };
            // The mini mask ends at its feet. The original canvas has 11 px below them.
            (nominal + if rider > 4 { 11. } else { 0. }) * self.size.2 / 36.
        }
    }
    pub(super) fn mount(&mut self, id: usize, k: usize) -> bool {
        if !(1..=7).contains(&id)
            || !(1..=7).contains(&k)
            || (k <= 4
                && matches!(
                    self.actors[k - 1].frame(Instant::now()).0,
                    Act::Fire | Act::Siren | Act::Spin
                ))
            || id == k
            || self.root(id).0 == self.root(k).0
            || self.holders.contains(&k)
            || self.flights[k - 1].is_some()
        {
            return false;
        }
        let mut height = 0.;
        for i in 1..=7 {
            let root = self.root(i).0;
            if root == self.root(k).0 || root == id {
                let holder = if i == id { k } else { self.holders[i - 1] };
                if holder != 0 {
                    height += self.step(holder, i);
                }
                if !self.holders.contains(&i) && i != k {
                    height += if i > 4 { 12. } else { self.size.2 };
                }
            }
        }
        if height + 6. > self.size.1 {
            return false;
        }
        self.holders[id - 1] = k;
        self.flights[id - 1] = None;
        self.falls[id - 1] = None;
        self.taps = [None; 3];
        if id <= 4 {
            self.play(id, Act::Happy, 950);
        }
        true
    }
    pub fn touch(&mut self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let Some(id) = self.pick(x, y, w, h) else {
            return false;
        };
        let now = Instant::now();
        let Some(pos) = self.center(id) else {
            return false;
        };
        self.flights[id - 1] = None;
        self.nap = false;
        self.mini_show = None;
        self.drag = Some(Drag {
            id,
            start: now,
            at: now,
            start_pos: (x / w, y / h),
            pos,
            offset: (pos.0 - x / w, pos.1 - y / h),
            velocity: (0., 0.),
            bounds: (w, h),
            moved: false,
            held: false,
            wake: id <= 4 && self.actors[id - 1].sleeping,
        });
        true
    }
    pub fn hold(&mut self) -> Option<usize> {
        let d = self.drag.as_mut()?;
        if d.moved || d.held || d.id > 4 || d.start.elapsed().as_millis() < 360 {
            return None;
        }
        d.held = true;
        let id = d.id;
        self.perform(id, Event::Pet);
        Some(id)
    }
    pub fn move_to(&mut self, x: f32, y: f32) {
        let Some(mut d) = self.drag.take() else {
            return;
        };
        let (w, h) = d.bounds;
        let id = d.id;
        let mini = id > 4;
        if !d.moved {
            if ((x - d.start_pos.0) * w).hypot((y - d.start_pos.1) * h)
                < if mini { 2.5 } else { 7. }
            {
                self.drag = Some(d);
                return;
            }
            d.moved = true;
            self.dismount(id);
            if !mini {
                self.actors[id - 1].clip = None;
            }
        }
        let now = Instant::now();
        let dt = d.at.elapsed().as_secs_f32().max(0.004);
        let r = if mini { 6. } else { self.size.2 * 0.5 };
        let next = (
            (x + d.offset.0).clamp(r / w, 1. - r / w),
            (y + d.offset.1).clamp((1. - (186. + r) / h).max(r / h), 1. - (6. + r) / h),
        );
        let prev = d.pos;
        if next != prev {
            d.velocity = (
                d.velocity.0 * 0.4 + (next.0 - prev.0) * 0.0096 * w / dt,
                d.velocity.1 * 0.4 + (next.1 - prev.1) * 0.0096 * h / dt,
            );
            d.at = now;
            d.pos = next;
        }
        let altitude = (1. - next.1) * h - 6. - r;
        if !mini && altitude < 22. {
            let v = d.velocity.0;
            let fast = v.abs() >= 2.;
            let idx = usize::from(fast);
            let close = |u: f32, dist: f32| {
                (u - u.clamp(prev.0.min(next.0), prev.0.max(next.0))).abs() * w < dist
            };
            if self.collision[idx]
                .is_none_or(|t| t.elapsed().as_millis() >= if fast { 750 } else { 1400 })
            {
                for (u, cy, _, k) in self.hit.into_iter().flatten() {
                    if !(1..=7).contains(&id)
                        || !(1..=7).contains(&k)
                        || (k <= 4
                            && matches!(
                                self.actors[k - 1].frame(Instant::now()).0,
                                Act::Fire | Act::Siren | Act::Spin
                            ))
                        || id == k
                        || self.holders[k - 1] != 0
                        || self.flights[k - 1].is_some()
                        || (1. - cy) * h > r + 12.
                        || !close(u, 38.)
                    {
                        continue;
                    }
                    self.collision[idx] = Some(now);
                    self.actors[k - 1].dir = if next.0 < u { -1 } else { 1 };
                    self.play(k, if fast { Act::Bump } else { Act::Wave }, 750);
                    self.kick(
                        k,
                        if fast {
                            (v * 0.58).clamp(-5.2, 5.2)
                        } else {
                            0.
                        },
                        -2.5,
                        false,
                    );
                    self.encounter_reward = Some([id, k, 0, 0]);
                    break;
                }
            }
            if altitude < 16.
                && v.abs() > 1.4
                && self.collision[2].is_none_or(|t| t.elapsed().as_millis() >= 800)
            {
                for (i, m) in self.mini.into_iter().enumerate() {
                    if let Some((u, _, _)) = m
                        && self.holders[i + 4] == 0
                        && close(u, 32.)
                    {
                        self.collision[2] = Some(now);
                        self.kick(i + 5, if u < next.0 { -4. } else { 4. }, -3., false);
                    }
                }
            }
        }
        self.drag = Some(d);
    }
    pub fn release(&mut self) -> Option<(usize, Event)> {
        let d = self.drag.take()?;
        let id = d.id;
        if !d.moved {
            if d.held {
                return None;
            }
            if id > 4 {
                self.mini_jump[id - 5] = Some(Instant::now());
                return Some((id, Event::Mini));
            }
            if d.start.elapsed().as_millis() >= 360 {
                self.perform(id, Event::Pet);
                return Some((id, Event::Pet));
            }
            return Some((id, self.poke(id, d.wake, true)));
        }
        let (w, h) = d.bounds;
        let (x, y) = d.pos;
        let (vx, vy) = if d.at.elapsed().as_millis() > 35 {
            (0., 0.)
        } else {
            d.velocity
        };
        let mini = id > 4;
        let radius = if mini { 6. } else { self.size.2 / 2. };
        if vx.hypot(vy) < 4.5 {
            let target = self
                .hit
                .into_iter()
                .flatten()
                .chain(
                    self.mini
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, v)| v.map(|(x, y, r)| (x, y, r, i + 5))),
                )
                .filter(|&(u, v, _, k)| {
                    let foot = (y - v) * h + radius + self.step(k, id)
                        - if k > 4 { 6. } else { self.size.2 / 2. };
                    k != id
                        && !self.holders.contains(&k)
                        && self.flights[k - 1].is_none()
                        && (x - u).abs() * w <= 28.
                        && (-24.0..=20.).contains(&foot)
                        && (v - y) * h > radius * 0.55
                })
                .min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs()));
            if let Some((_, _, _, k)) = target
                && self.mount(id, k)
            {
                return Some((id, Event::Stack));
            }
        }
        let mul = if mini { 0.78 } else { 0.85 };
        let floor = 1. - (radius + 6.) / h;
        self.flights[id - 1] = Some(Flight::launch(
            d.pos,
            vx.clamp(-14., 14.) * 60. * mul / w,
            vy.clamp(-14., 14.) * 60. * mul / h,
            floor,
            h,
        ));
        if mini {
            return None;
        }
        let angry = self.count_throw(id, Instant::now());
        if let Some(f) = &mut self.flights[id - 1] {
            f.angry = angry;
        }
        None
    }
    pub(super) fn airborne(
        &mut self,
        id: usize,
        w: u32,
        h: u32,
        side: u32,
        left: &mut u32,
        top: &mut u32,
    ) -> i32 {
        let Some(f) = self.flights[id - 1].as_mut() else {
            return 0;
        };
        if f.start > Instant::now() {
            return -2;
        }
        let dt = f.start.elapsed().as_secs_f32();
        let g = 972. / h as f32;
        let floor = (h - side - 6) as f32;
        let after = dt - f.hit;
        if after >= 0. && f.angry {
            self.toss_reward = Some(id);
            f.angry = false;
            self.angry[id - 1] = Some(Instant::now());
        }
        if after > 0.75 {
            self.flights[id - 1] = None;
            return 0;
        }
        let mut lift = floor + side as f32 * 0.5 - (f.y + f.vy * dt + g * dt * dt) * h as f32;
        if after >= 0. {
            let mut v = (f.vy + 2. * g * f.hit) * 0.38;
            let mut t = after;
            lift = 0.;
            for _ in 0..3 {
                let duration = v / g;
                if t <= duration {
                    lift = t * (v - g * t) * h as f32;
                    break;
                }
                t -= duration;
                v *= 0.38;
            }
        }
        let span = (w - side) as f32;
        let pos = ((f.x + f.vx * dt.min(f.hit + 0.23)) * w as f32 - side as f32 * 0.5)
            .rem_euclid(2. * span);
        let recover = ((after - 0.24) / 0.51).clamp(0., 1.);
        *left =
            ((span - (span - pos).abs()) * (1. - recover) + *left as f32 * recover).round() as u32;
        *top = (floor - lift.max(0.) * (1. - recover)).max(0.) as u32;
        if (0.0..0.11).contains(&after) {
            -3
        } else if (0.11..0.22).contains(&after) {
            2
        } else if (0.22..0.32).contains(&after) {
            1
        } else {
            0
        }
    }
    pub fn take_toss(&mut self) -> Option<usize> {
        self.toss_reward.take()
    }
}

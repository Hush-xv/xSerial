//! Decorative companions never take keyboard focus or pointer capture.
use std::time::Instant;
mod acts;
mod atlas;
mod layers;
mod seams;
mod sparks;
mod sprite;
pub use acts::Act;
pub use sprite::Inspector;
mod stage;
pub use stage::Lighting;
use stage::{Flight, Light};
#[derive(Default)]
pub struct Pet {
    drag: Option<Drag>,
    flights: [Option<Flight>; 7],
    falls: [Option<(Instant, f32, Option<f32>)>; 7],
    collision: [Option<Instant>; 3],
    size: (f32, f32, f32),
    actors: [acts::Actor; 4],
    duty: usize,
    inspect: Inspector,
    preview_id: usize,
    sparks: sparks::Sparks,
    job: Option<(usize, Instant)>,
    inset: u32,
    ride_reward: bool,
    cursor: usize,
    next_show: f32,
    seed: u32,
    nap: bool,
    mini_show: Option<(Instant, u8)>,
    perch: Option<(usize, usize, Instant)>,
    partner: usize,
    encounter_reward: Option<[usize; 4]>,
    toss_reward: Option<usize>,
    last_throw: [Option<Instant>; 4],
    wake: Option<Instant>,
    dozing: bool,
    met: bool,
    settling: bool,
    asleep: bool,
    gaze: Option<(Instant, f32)>,
    writing: Option<(Instant, Option<char>)>,
    eyes: [Eyes; 7],
    flakes: Vec<(Instant, f32, f32, f32)>,
    rest_t: Option<f32>,
    mini: [Option<(f32, f32, f32)>; 3],
    mini_jump: [Option<Instant>; 3],
    // The holder of each rider, indexed by species. Zero denotes the ground.
    holders: [usize; 7],
    last_team: [usize; 4],
    encounter: Option<(f32, usize, usize, u32)>,

    pub rainbow_coat: bool,
    hit: [Option<(f32, f32, f32, usize)>; 4],
    reaction: Option<(Instant, usize)>,
    taps: [Option<Instant>; 3],
    throws: [u8; 4],
    angry: [Option<Instant>; 4],
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Tap,
    Pet,
    Donut,
    Coffee,
    Wake,
    Stack,
    Toss,
    Rainbow,
    Punct,
    Start,
    Theater,
    Handoff,
    Copy,
    Wave,
    Done,
    Wallpaper,
    Meet,
    Mini,
    Plan,
    Nap,
}
impl Event {
    pub const ALL: [Self; 18] = [
        Self::Tap,
        Self::Pet,
        Self::Donut,
        Self::Coffee,
        Self::Wake,
        Self::Stack,
        Self::Toss,
        Self::Rainbow,
        Self::Punct,
        Self::Start,
        Self::Theater,
        Self::Handoff,
        Self::Copy,
        Self::Wave,
        Self::Done,
        Self::Wallpaper,
        Self::Meet,
        Self::Mini,
    ];
    pub fn info(self) -> (&'static str, u32, u64) {
        [
            ("轻触", 4, 2500),
            ("抚摸", 6, 4000),
            ("甜甜圈", 12, 8000),
            ("咖啡", 12, 8000),
            ("唤醒", 5, 5000),
            ("叠叠乐", 10, 12000),
            ("抛接", 3, 10000),
            ("彩虹猫", 15, 30000),
            ("标点", 3, 8000),
            ("敬礼", 4, 5000),
            ("小剧场", 8, 10000),
            ("换班", 4, 6000),
            ("复制", 5, 8000),
            ("水波", 3, 12000),
            ("完成任务", 8, 15000),
            ("导入壁纸", 5, 12000),
            ("碰面", 6, 15000),
            ("迷你蟹", 10, 30000),
            ("做计划", 0, 0),
            ("打个盹", 0, 0),
        ][self as usize]
    }
}
struct Drag {
    id: usize,
    start: Instant,
    moved: bool,
    held: bool,
    wake: bool,
    bounds: (f32, f32),
    offset: (f32, f32),
    start_pos: (f32, f32),
    pos: (f32, f32),
    velocity: (f32, f32),
    at: Instant,
}
// Each actor keeps its own clock. Stage time stops when idle saving is active.
#[derive(Default)]
struct Eyes {
    next: [usize; 5],
    blink: Option<usize>,
    double: bool,
    glance: i32,
    second: bool,
    breath_until: usize,
    twitch_until: usize,
    ear: i32,
    snap: Option<(usize, i32)>,
    seed: u32,
}
impl Eyes {
    fn sample(&mut self, t: f32, index: usize, idle: bool) -> (bool, bool, i32) {
        if t <= 0. {
            return (false, false, 0);
        }
        let n = (t * 10.).round() as usize;
        if self.seed == 0 {
            self.seed = t.to_bits().wrapping_add(index as u32).max(1)
        }
        let mut range = |lo: usize, hi: usize| {
            self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
            lo + (self.seed >> 8) as usize % (hi - lo + 1)
        };
        if self.next[0] == 0 {
            let phase = index * 2;
            self.next = [
                range(24, 60),
                range(28, 42),
                range(60, 100),
                range(80, 120),
                range(30, 70),
            ]
            .map(|d| n + d + phase);
        }
        if n >= self.next[0] {
            self.blink = Some(n);
            self.double = range(0, 99) < 15;
            self.next[0] = n + range(24, 60) + if self.double { 5 } else { 3 };
        }
        if !idle {
            for i in 1..5 {
                if n >= self.next[i] {
                    self.next[i] = n + if i == 1 { range(8, 18) } else { range(15, 40) }
                }
            }
            self.glance = 0;
            self.second = false;
        } else {
            if n >= self.next[1] {
                self.breath_until = n + 2;
                self.next[1] = n + range(28, 42)
            }
            if n >= self.next[2] {
                self.ear = if range(0, 1) == 0 { -1 } else { 1 };
                self.twitch_until = n + range(1, 2);
                self.next[2] = n + range(60, 100)
            }
            if n >= self.next[3] {
                self.snap = Some((n, if range(0, 1) == 0 { -1 } else { 1 }));
                self.next[3] = n + range(80, 120)
            }
            if n >= self.next[4] {
                if self.glance == 0 {
                    self.glance = if range(0, 1) == 0 { -1 } else { 1 };
                    self.next[4] = n + range(6, 18);
                    self.second = range(0, 99) < 30;
                } else if self.second {
                    self.glance *= -1;
                    self.second = false;
                    self.next[4] = n + range(5, 14);
                } else {
                    self.glance = 0;
                    self.next[4] = n + range(40, 90)
                }
            }
        }
        let frame = self.blink.map_or(usize::MAX, |at| n.saturating_sub(at));
        (
            frame == 1 || self.double && frame == 3,
            frame == 0 || frame == 2 || self.double && frame == 4,
            self.glance,
        )
    }
}

#[derive(Default)]
struct Expression {
    act: Act,
    tick: i32,
    flip: bool,
    lean: i32,
    half: bool,
    mark: Option<char>,
    nod_at: Option<usize>,
    up: bool,
    symbol: &'static str,
    breath: bool,
    top_occupied: bool,
    look: i32,
    twitch: bool,
    ear: i32,
    snap: i32,
    late: bool,
    offset: usize,
    stretch: i32,

    pulse: Option<bool>,
}

impl Pet {
    pub fn on_input(&mut self, mark: Option<char>, priority: bool) -> bool {
        if mark.is_none()
            && self
                .writing
                .is_some_and(|(at, _)| at.elapsed().as_millis() < if priority { 108 } else { 54 })
        {
            return false;
        }
        self.nap = false;
        self.writing = Some((Instant::now(), mark));
        true
    }
    pub fn gaze(&mut self, x: f32) {
        self.gaze = Some((Instant::now(), x));
    }
    pub fn snow(&mut self, anchor: f32, width: f32) {
        let now = Instant::now();
        if self.flakes.len() >= 24 {
            return;
        }
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos();
        let mut rand = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16777216.
        };
        for _ in 0..3 {
            self.flakes.push((
                now,
                (anchor + 34. * rand() - 17.) / width.max(1.),
                (32. * rand() - 16.) / width.max(1.),
                0.46 + rand() * 0.45,
            ));
        }
    }
    pub fn perform(&mut self, id: usize, event: Event) -> bool {
        if !(1..=4).contains(&id) || self.last_team[0] == 0 {
            return false;
        }
        self.inspect = Inspector::default();
        self.nap = false;
        self.encounter = None;
        match event {
            Event::Tap => {
                self.poke(id, self.actors[id - 1].sleeping, false);
            }
            Event::Pet => self.play(id, Act::Petting, 1100),
            Event::Coffee | Event::Donut => {
                self.actors[id - 1].hits = 0;
                self.angry[id - 1] = None;
                self.play(
                    id,
                    if event == Event::Coffee {
                        Act::Coffee
                    } else {
                        Act::Donut
                    },
                    2200,
                );
            }
            Event::Stack => {
                let partner = self.last_team[1];
                if partner == 0 {
                    return false;
                }
                self.dismount(partner);
                return self.mount(partner, id);
            }
            Event::Toss => {
                self.dismount(id);
                self.kick(id, -3.5, -7.8, false);
                return false;
            }
            Event::Nap => {
                self.nap = true;
                self.writing = None;
                self.reaction = None;
                for a in &mut self.actors {
                    a.clip = None;
                    a.awake_until = None;
                }
                return false;
            }
            Event::Theater => {
                self.duet();
                return false;
            }
            Event::Plan => {
                self.play(self.worker(), Act::Plan, 2600);
                self.support(self.worker(), Act::Plan);
            }
            Event::Handoff => {
                let old = self.worker();
                self.duty = (self.duty + 1) % self.last_team.iter().filter(|&&v| v != 0).count();
                self.play(old, Act::Nod, 1300);
                self.actors[old - 1].nod_at = Some(2);
                self.play(self.worker(), Act::Salute, 1500);
            }
            Event::Rainbow => {
                self.actors[0].hits = 0;
                self.play(1, Act::Chroma, 1200)
            }
            _ => return false,
        }
        true
    }
    fn count_throw(&mut self, id: usize, now: Instant) -> bool {
        let i = id - 1;
        if self.last_throw[i].is_none_or(|t| now.duration_since(t).as_secs_f32() > 8.) {
            self.throws[i] = 0;
        }
        self.last_throw[i] = Some(now);
        self.throws[i] = (self.throws[i] + 1) % 3;
        self.throws[i] == 0
    }
    fn root(&self, mut id: usize) -> (usize, usize) {
        let mut height = 0;
        while self.holders[id - 1] != 0 && height < 6 {
            id = self.holders[id - 1];
            height += 1;
        }
        (id, height)
    }
    pub fn rainbow(&mut self, id: usize) -> bool {
        if id != 1 || (self.holders[0] == 0 && !self.holders.contains(&1)) {
            return false;
        }
        let now = Instant::now();
        if self.taps[0].is_some_and(|t| now.duration_since(t).as_millis() <= 2600) {
            self.taps = [None; 3];
            return self.perform(id, Event::Rainbow);
        }
        self.actors[0].hits = 0;
        self.play(1, Act::Happy, 550);
        self.taps.rotate_left(1);
        self.taps[2] = Some(now);
        false
    }
    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }
    pub fn is_asleep(&self) -> bool {
        self.asleep
    }
    pub fn settling(&self) -> bool {
        self.settling
            || self.flights.iter().any(Option::is_some)
            || self.falls.iter().any(Option::is_some)
            || (self.dozing && !self.asleep)
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn take_ride(&mut self) -> bool {
        std::mem::take(&mut self.ride_reward)
    }
    pub fn set_worker(&mut self, id: usize) {
        self.duty = self.last_team.iter().position(|&k| k == id).unwrap_or(0);
    }
    pub fn react(&mut self, state: usize) {
        self.encounter = None;
        for actor in &mut self.actors {
            actor.clip = None;
        }
        self.inspect = Inspector::default();
        if state == 0 {
            self.job = None;
        }
        self.reaction = Some((Instant::now(), state));
    }

    pub fn draw(
        &mut self,
        out: &mut image::RgbaImage,
        opts: crate::config::Optics,
        t: f32,
        age: f32,
        dark: bool,
        light: Lighting,
        job: Option<usize>,
        late: bool,
        pulses: [Option<(Instant, bool)>; 4],
        logical_width: f32,
    ) {
        let was_asleep = self.asleep;
        self.asleep = false;
        self.settling = false;
        self.dozing &= opts.pet_sleep;
        let now = Instant::now();
        self.mini = [None; 3];
        self.hit = [None; 4];
        let (w, h) = out.dimensions();
        let scale = opts.pet_size as u32 + 2;
        let side = 12 * scale;
        if w < side + 20 || h < side + 24 {
            return;
        }
        self.size = (w as f32, h as f32, side as f32);
        if self.job.map(|j| j.0) != job {
            self.job = job.map(|id| (id, now));
        }
        let busy = job.is_some();
        if busy {
            self.inspect = Inspector::default();
            self.nap = false;
        }
        if let Some((id, k, until)) = self.perch
            && now >= until
        {
            if self.holders[id - 1] == k {
                self.dismount(id);
                self.falls[id - 1] = Some((now, side as f32, None));
            }
            self.perch = None;
        }
        let state = match job {
            // Keep every host task independent of the sprite pose numbering.
            Some(index) if opts.pet_workbench => match index {
                0 => 5, // file transfer
                1 => 7, // export
                2 => 6, // Trice
                3 => 8, // recording
                4 => 9, // periodic send
                _ => usize::from(opts.pet_react),
            },
            Some(_) => usize::from(opts.pet_react),
            None => self
                .reaction
                .filter(|(at, v)| {
                    let duration = match v {
                        4 => 840,
                        1 | 5..=9 => 2600,
                        _ => 2200,
                    };
                    (if *v >= 5 {
                        opts.pet_workbench
                    } else {
                        opts.pet_react
                    }) && at.elapsed().as_millis() < duration
                })
                .map_or(0, |(_, state)| state),
        };
        // Show a terminal reaction even while another host task continues.
        let state = if busy && opts.pet_react {
            self.reaction
                .filter(|(at, result)| {
                    matches!(result, 2 | 3)
                        && at.elapsed().as_millis() < if *result == 3 { 2200 } else { 900 }
                })
                .map_or(state, |(_, v)| v)
        } else {
            state
        };
        let sleepy_at = if late { 30. } else { 45. };
        let dozing = (self.nap || opts.pet_sleep && age >= sleepy_at)
            && !busy
            && state == 0
            && self.drag.is_none();
        if self.dozing && !dozing && !busy {
            self.wake = Some(Instant::now());
        }
        self.dozing = dozing;
        let waking = self
            .wake
            .map(|at| at.elapsed().as_secs_f32())
            .filter(|dt| *dt < 1.85);
        let resting = opts.on_demand
            && age >= 4.8
            && !busy
            && state == 0
            && self.drag.is_none()
            && self.flights.iter().all(Option::is_none)
            && !dozing
            && !self.actors.iter().any(|a| a.active(now))
            && self.encounter.is_none_or(|(at, _, _, _)| t - at > 10.)
            && self.perch.is_none();
        if !resting {
            self.rest_t = None
        }
        let t = if resting {
            *self.rest_t.get_or_insert(t)
        } else {
            t
        };

        let team = opts.team();
        let t = if was_asleep && dozing {
            (t * 2.5).floor() * 0.4
        } else {
            t
        };
        if team != self.last_team {
            self.last_team = team;
            self.inspect = Inspector::default();
            self.sparks = Default::default();
            self.flights = Default::default();
            self.actors = Default::default();
            self.falls = Default::default();
            self.perch = None;
            self.duty = 0;
            self.nap = false;
            self.writing = None;
            self.met = false;
            self.holders = [0; 7];
            self.taps = [None; 3];
            self.encounter = None;
            self.drag = None;
        }
        if !opts.minis {
            self.holders[4..].fill(0);
            self.flights[4..].fill_with(|| None);
            self.falls[4..].fill(None);
            for v in &mut self.holders {
                if *v > 4 {
                    *v = 0
                }
            }
            self.mini_show = None;
            if self.drag.as_ref().is_some_and(|d| d.id > 4) {
                self.drag = None;
            }
        }
        let count = team
            .iter()
            .take_while(|&&v| v != 0)
            .count()
            .min(((w - 9) / (side + 5)) as usize);
        if count == 0 {
            self.asleep = dozing;
        }
        let writing = self
            .writing
            .map(|(at, mark)| (at.elapsed().as_millis(), mark))
            .filter(|(ms, mark)| {
                t > 0.
                    && !busy
                    && state == 0
                    && self.drag.is_none()
                    && *ms
                        < match mark {
                            Some('?' | '？') => 750,
                            Some(_) => 700,
                            None => 1200,
                        }
            });
        let writer = team[..count].iter().position(|&k| k == 2).unwrap_or(0);
        let idle = self.inspect.tick.is_none()
            && t > 0.
            && !busy
            && writing.is_none()
            && waking.is_none()
            && self.flights.iter().all(Option::is_none)
            && state == 0
            && self.drag.is_none()
            && !self.holders.iter().any(|&v| v != 0)
            && !self.actors.iter().any(|a| a.active(now))
            && !dozing;
        if idle
            && !resting
            && self
                .mini_show
                .is_none_or(|(at, _)| at.elapsed().as_secs_f32() > 7.8)
        {
            self.daily(t, late, count, opts.minis);
        }
        if !idle
            || count < 2
            || self
                .mini_show
                .is_some_and(|(at, _)| at.elapsed().as_secs_f32() < 7.8)
            || self.actors.iter().any(|a| a.active(now))
        {
            self.encounter = None;
        } else if !resting
            && self
                .encounter
                .is_none_or(|(at, _, _, seed)| t - at > 12. + (seed % 6) as f32)
        {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos()
                .wrapping_mul(0x9e3779b9);

            let first = seed as usize % (count - 1);
            self.encounter = Some((t, first, first + 1, seed));
            self.met = false;
        }
        self.inset = if opts.ornament != 0 && w >= count as u32 * (side + 5) + 130 {
            60
        } else {
            10
        };
        let free = (w - self.inset).saturating_sub(count as u32 * (side + 5));
        let props = if opts.minis { 60 } else { 0 } + if opts.ornament > 1 { 16 } else { 0 };
        let travel = free.saturating_sub(props).min(90);
        // Reserve a separate strip for the small crabs so a roaming pet
        // cannot cover their hit targets.
        let stroll = if idle
            && self
                .mini_show
                .is_none_or(|(at, _)| at.elapsed().as_secs_f32() > 7.8)
        {
            (0.5 * travel as f32 * (1. - (t * 0.68).cos())) as u32
        } else {
            0
        };
        let ornament =
            if self.actors.iter().any(|a| a.frame(now).0 == Act::Plan) && opts.ornament != 0 {
                9
            } else {
                opts.ornament
            };
        let edge0 = (w - self.inset).saturating_sub(count as u32 * (side + 5) + travel);
        let unit = logical_width / w as f32;
        let prop_x = if self.inset > 10 {
            w - 40
        } else {
            edge0.saturating_sub(8)
        };
        let prop = (ornament > 1 && edge0 >= 14).then(|| (ornament, prop_x as f32 * unit));
        // Approach until the gap closes. The left group makes room for a real landing.
        let contact = self.encounter.and_then(|(at, a, b, seed)| {
            let dt = t - at;
            if dt < 0. || b >= count {
                return None;
            }
            let gap = 5.;
            let approach = (dt * 5.).min(gap);
            if approach < gap {
                return Some((a, b, approach, 0., 0., false, false));
            }
            let time = dt - 1.;
            let room = travel >= side + 12 && h >= side * 2 + 32;
            let tower = h >= side * 2 + scale * 3 + 8 && self.root(team[b]).1 < 3;
            let roll = (seed >> 9) % 100;
            let leap = room && roll < if tower { 42 } else { 58 };
            let perch = tower && !leap && roll < if room { 74 } else { 52 };
            let duration = if perch {
                8.6
            } else if leap {
                2.1
            } else {
                1.7
            };
            if time > duration {
                return None;
            }
            if !self.met {
                self.met = true;
                self.encounter_reward = Some([team[a], team[b], 0, 0]);
            }
            let u = (time.min(duration - time) / if leap { 0.5 } else { 0.46 }).clamp(0., 1.);
            let arc = 4. * u * (1. - u);
            let rise = if leap {
                arc * (side + 26) as f32
            } else if perch {
                u * (side + 2) as f32 + arc * 16.
            } else {
                0.
            };
            let shift = if leap {
                2. * (side + 5) as f32 * u
            } else if perch {
                (side + 5) as f32 * u
            } else {
                0.
            };
            let approach = gap * (1. - u) * (1. - time / duration);
            Some((a, b, shift + approach, rise, u, leap, perch))
        });
        // Finish the landing before on-demand rendering parks the stage.
        if let Some((a, b, _, _, u, _, true)) = contact
            && u >= 0.99
            && self.mount(team[a], team[b])
        {
            self.perch = Some((
                team[a],
                team[b],
                now + std::time::Duration::from_millis(7600),
            ));
            self.encounter = None;
        }
        if dozing || busy || self.drag.is_some() {
            self.mini_show = None
        }
        let show = self.mini_show.and_then(|(at, k)| {
            let f = at.elapsed().as_secs_f32();
            (f < if k == 2 {
                7.8
            } else if k == 1 {
                6.8
            } else {
                2.
            })
            .then_some((k, f))
        });
        let carrier = if team.contains(&2) { 2 } else { team[0] };
        let chaser = if team.contains(&1) { 1 } else { team[0] };
        let crab_x = edge0.saturating_sub(23);
        let host_x = |id| {
            w.saturating_sub(
                self.inset
                    + side / 2
                    + team.iter().position(|&k| k == id).unwrap_or(0) as u32 * (side + 5),
            )
        };
        let target = host_x(chaser).saturating_sub(side / 2 + 13);
        let approach = ((target.abs_diff(crab_x) as f32 / 7.).round().clamp(3., 36.) + 1.) / 10.;
        let ride_at = ((host_x(carrier).saturating_sub(36).abs_diff(crab_x) as f32 / 7.)
            .round()
            .clamp(1., 23.)
            + 1.)
            / 10.;
        let mut ride_host = None;
        self.settling = contact.is_some()
            || self.perch.is_some()
            || show.is_some()
            || self.actors.iter().any(|a| a.active(now));
        let clearance = contact
            .filter(|c| c.5)
            .map_or(0, |c| ((side + 6) as f32 * c.4) as u32);
        // Travel in either direction. Reflect at the available boundary and retrace
        // the outbound steps, including any reflections, after the turnaround.
        let room_limit = travel.saturating_sub(clearance);
        let walking = team[..count].iter().find_map(|&k| {
            let a = self.actors[k - 1];
            let (act, dt) = a.frame(now);
            if act != Act::Walk || self.holders.contains(&k) {
                return None;
            }
            let time = if self.preview_id == k {
                self.inspect.tick.map_or(dt, |n| n as f32 / 10.)
            } else {
                dt
            };
            let distance = (time.min(3.6) - (time - 3.7).clamp(0., 3.6)).max(0.) * 14.;
            let limit = room_limit.max(1) as f32;
            let phase = distance % (2. * limit);
            let step = phase.min(2. * limit - phase).round() as i32;
            let sign = if a.dir > 0 { 1 } else { -1 };
            let facing = if (phase >= limit) ^ (time >= 3.7) {
                -sign
            } else {
                sign
            };
            Some((k, step * sign, facing, sign))
        });
        let stroll = if let Some((_, _, _, sign)) = walking {
            if sign > 0 { room_limit.min(51) } else { 0 }
        } else {
            stroll.min(room_limit)
        };
        let mut edge = w - self.inset;
        // Reserve space for the previous actor before placing the next one.
        // Keep the mini crabs' strip free even on a narrow settings stage.
        let mut room = travel.saturating_sub(stroll + clearance);
        let mut ride = None;
        for (slot, kind) in team.into_iter().enumerate() {
            if slot >= count || kind == 0 || edge < side + 4 {
                break;
            }
            let left = edge - side;
            edge = left.saturating_sub(5);
            let phase = t + slot as f32 * 0.63;
            let actor = self.actors[kind - 1];
            let (mut act, mut dt) = actor.frame(now);
            if let Some(n) = self.inspect.tick
                && kind == self.preview_id
                && let Some((_, clip, _)) = actor.clip
            {
                act = clip;
                dt = n as f32 / 10.;
            }
            if let Some((code, at)) = show
                && act == Act::Idle
            {
                if code == 1 && kind == chaser && at >= approach {
                    dt = at - approach;
                    act = if dt < 0.5 {
                        Act::Wow
                    } else if dt < 1.75 {
                        Act::Walk
                    } else if dt < 2.65 {
                        Act::Tilt
                    } else {
                        Act::Idle
                    };
                    self.actors[kind - 1].dir = -1;
                } else if code == 2 && kind == carrier && at >= ride_at + 0.4 {
                    dt = at - ride_at - 0.4;
                    act = if dt < 2.2 {
                        Act::Carry
                    } else if (2.6..3.3).contains(&dt) {
                        Act::Happy
                    } else {
                        Act::Idle
                    };
                }
            }
            let mut state = if (slot != self.duty.min(count.saturating_sub(1)) && state != 2)
                || act != Act::Idle
            {
                0
            } else {
                state
            };
            let angry = self.angry[kind - 1].filter(|at| at.elapsed().as_secs_f32() < 1.4);
            if act == Act::Idle
                && let Some(at) = angry
            {
                act = Act::Angry;
                dt = at.elapsed().as_secs_f32();
            }
            let awake = self.actors[kind - 1]
                .awake_until
                .is_some_and(|until| until > now);
            let pre_sleep = dozing
                && !self.nap
                && age - sleepy_at < (if late { 1.8 } else { 1.2 }) + slot as f32 * 0.4;
            let wake = waking.is_some_and(|dt| {
                (0.0..if kind == 3 { 1.2 } else { 1.1 }).contains(&(dt - slot as f32 * 0.2))
            });
            let off_duty = busy && state != 2 && slot != self.duty && !awake && opts.pet_react;
            let sleep = act == Act::Sleep
                || (dozing && !pre_sleep || off_duty && !matches!(kind, 1 | 3))
                    && act == Act::Idle
                    && self.flights[kind - 1].is_none();
            self.actors[kind - 1].sleeping = sleep;
            if slot + 1 == count {
                self.asleep = dozing && team[..count].iter().all(|k| self.actors[k - 1].sleeping);
            }
            let look = self
                .gaze
                .filter(|(at, _)| !sleep && at.elapsed().as_millis() < 700);
            let loose = idle && !sleep && contact.is_none();
            let (closed, half, glance) =
                self.eyes[kind - 1].sample(t, kind, loose && act == Act::Idle && look.is_none());
            let mut pose = Expression {
                half: half && !sleep,
                mark: None,
                nod_at: self.actors[kind - 1].nod_at,
                symbol: self.actors[kind - 1].symbol,
                up: false,
                breath: false,
                ear: 0,
                snap: 0,
                late,
                offset: slot * 4 + [0, 4, 0, 10, 7][kind],
                look: look.map_or(0, |(_, x)| {
                    if x * (w as f32) < left as f32 + side as f32 * 0.5 {
                        -1
                    } else {
                        1
                    }
                }),
                twitch: look.is_some_and(|(at, _)| at.elapsed().as_millis() < 300),
                stretch: 0,

                act: Act::Idle,
                tick: 0,
                flip: false,
                lean: 0,
                top_occupied: false,
                pulse: pulses[kind - 1]
                    .filter(|(at, _)| at.elapsed().as_millis() < 1100)
                    .map(|(_, level)| level),
            };
            if loose && look.is_none() {
                pose.look = glance;
            }
            let loaf = act == Act::Loaf
                || matches!(kind, 1 | 3)
                    && !awake
                    && act == Act::Idle
                    && (off_duty || loose && slot != self.duty && (t / 9.) as usize % 2 == 1);

            self.actors[kind - 1].sleeping |= loaf;
            let mut nod = false;
            if let Some((ms, mark)) = writing
                && act == Act::Idle
                && !sleep
                && self.holders[kind - 1] == 0
            {
                if let Some(c) = mark
                    && slot == self.duty
                {
                    pose.mark = Some(c);
                    pose.top_occupied = true;
                    pose.look = if matches!(c, '?' | '？') { -1 } else { 0 };
                } else if mark.is_none() {
                    if slot == writer {
                        act = Act::Write;
                        dt = ms as f32 / 1000.;
                    }
                    nod = slot == self.duty && ms < 140;
                    if slot == self.duty && (450..950).contains(&ms) {
                        pose.look = if (t * 12.) as usize % 2 == 0 { 1 } else { -1 };
                    }
                }
            }
            if pre_sleep && age - sleepy_at >= slot as f32 * 0.4 && act == Act::Idle {
                dt = age - sleepy_at - slot as f32 * 0.4;
                act = if late { Act::NightSip } else { Act::Yawn };
            }
            if act == Act::Idle && !sleep && !loaf {
                act = match state {
                    1 => Act::TaskKeys,
                    3 => Act::TaskOops,
                    5 => Act::TaskDesk,
                    6 => Act::TaskLab,
                    7 => Act::TaskPermit,
                    _ => Act::Idle,
                };
                if act != Act::Idle {
                    dt = if busy {
                        self.job
                            .map_or(t, |(_, at)| now.duration_since(at).as_secs_f32())
                    } else {
                        self.reaction
                            .map_or(0., |(at, _)| at.elapsed().as_secs_f32())
                    };
                }
            }
            state = match act {
                Act::TaskKeys => 1,
                Act::TaskOops => 3,
                Act::TaskDesk => 5,
                Act::TaskLab => 6,
                Act::TaskPermit => 7,
                _ => state,
            };
            if act == Act::Idle {
                act = if sleep {
                    Act::Sleep
                } else if loaf {
                    Act::Loaf
                } else if wake {
                    if kind == 3 { Act::Spout } else { Act::Stretch }
                } else if state == 2 {
                    Act::Happy
                } else if state == 4 {
                    Act::Nod
                } else if let Some(c) = pose.mark {
                    if matches!(c, '?' | '？') {
                        Act::Tilt
                    } else {
                        Act::Wow
                    }
                } else if look.is_some() {
                    Act::Gaze
                } else {
                    Act::Idle
                };
                if state == 4 {
                    pose.nod_at = Some(1);
                    dt = self
                        .reaction
                        .map_or(0., |(at, _)| at.elapsed().as_secs_f32());
                }
                if state == 2 {
                    pose.symbol = "spark";
                }
                if let Some(level) = pose.pulse {
                    pose.symbol = if level { "heart" } else { "spark" }
                }
            }
            if actor.frame(now).0 == Act::Idle
                && !(self.inspect.tick.is_some() && kind == self.preview_id)
            {
                pose.nod_at = if state == 4 { Some(1) } else { None };
                if state != 2 && pose.pulse.is_none() {
                    pose.symbol = ""
                }
            }
            let dir = if actor.dir == 0 { -1 } else { actor.dir };
            let (mut dx, dy) = act.pose(&mut pose, dt, dir, kind);
            if actor.active(now) {
                pose.flip ^= actor.mirror;
                if actor.follow && act == Act::Nod {
                    pose.symbol = ""
                }
            }
            if act == Act::Write {
                pose.symbol = "note"
            }
            if act == Act::Idle {
                let eye = &self.eyes[kind - 1];
                let tick = (t * 10.).round() as usize;
                pose.breath = tick < eye.breath_until;
                if tick < eye.twitch_until {
                    pose.twitch = true;
                    pose.ear = eye.ear
                }
                if let Some((at, side)) = eye.snap
                    && matches!(tick.checked_sub(at), Some(0 | 2))
                {
                    pose.snap = side
                }
            }
            if act == Act::Gaze && look.is_some() {
                pose.look = if look.unwrap().1 * (w as f32) < left as f32 + side as f32 / 2. {
                    -1
                } else {
                    1
                }
            }
            if act == Act::Idle && self.holders.contains(&kind) {
                pose.act = Act::Squash
            }
            if act == Act::Flame {
                pose.flip = true;
            }
            if matches!(
                act,
                Act::Walk | Act::Flame | Act::TaskDesk | Act::TaskPermit | Act::TaskLab
            ) && !self.holders.iter().any(|&v| v != 0)
            {
                let gap = match act {
                    Act::Walk => {
                        if let Some((id, step, facing, _)) = walking
                            && kind == id
                        {
                            pose.look = facing;
                            dx = step;
                        }
                        dx = dx.max(-(room as i32));
                        (-dx).max(0) as u32
                    }
                    Act::TaskDesk | Act::Flame => (6 * scale).min(room),
                    _ => 0,
                };
                edge = edge.saturating_sub(gap);
                room -= gap;
            }
            let blink = closed;
            let lift = if sleep || self.inspect.tick.is_some() {
                0.
            } else {
                1. + (phase * 2.8).sin()
                    + match state {
                        1 => 2. * (phase * 6.).sin().abs(),
                        2 => 6. * (phase * 7.).sin().abs(),
                        _ => 0.,
                    }
            };
            let ground = h - side - 6;
            let mut top = ground.saturating_sub((lift + dy as f32) as u32);
            if nod {
                top += scale;
            }
            if slot == self.duty
                && act == Act::Idle
                && let Some((elapsed, Some('!' | '！'))) = writing
                && !sleep
                && self.holders[kind - 1] == 0
            {
                top = top.saturating_sub(
                    (5. * (elapsed as f32 / 700. * std::f32::consts::PI).sin()) as u32,
                );
            }

            if let Some((id, step, _, _)) = walking
                && step > 0
                && team[slot + 1..].contains(&id)
            {
                dx += step;
            }
            let mut left = left
                .saturating_sub(stroll)
                .saturating_add_signed(dx)
                .min(w - side);
            if act == Act::Rub
                && let Some(i) = team.iter().position(|&id| id == self.partner)
            {
                let walk = slot.abs_diff(i).saturating_sub(1) as f32 * 0.65;
                let f = if walk > 0. {
                    (dt.min(1.8 + walk * 2. - dt) / walk).clamp(0., 1.)
                } else {
                    1.
                };
                let dir = if i > slot { -1 } else { 1 };
                pose.act = if dt < walk || dt > walk + 1.7 {
                    Act::Walk
                } else {
                    Act::Groom
                };
                pose.look = if dt > walk + 1.7 { -dir } else { dir };
                pose.flip = pose.act == Act::Groom && dir < 0;
                left = left
                    .saturating_add_signed(
                        dir * ((slot.abs_diff(i).saturating_sub(1) as u32 * (side + 5) + 6) as f32
                            * f) as i32,
                    )
                    .min(w - side);
            }
            if let Some((a, b, dx, rise, u, leap, perch)) = contact {
                if slot > b {
                    left = left.saturating_sub(clearance);
                }
                if slot == a {
                    left = left.saturating_sub(dx as u32);
                    top = top.saturating_sub(rise as u32);
                    pose.look = if leap && u > 0.5 { 1 } else { -1 };
                    pose.act = if leap {
                        Act::Dangle
                    } else if perch {
                        Act::Balance
                    } else {
                        Act::Wave
                    };
                } else if slot == b {
                    pose.top_occupied = perch && u > 0.4;
                    pose.look = if leap && u > 0.5 { -1 } else { 1 };
                    pose.act = if leap {
                        Act::Wow
                    } else if perch {
                        Act::Squash
                    } else {
                        Act::Tilt
                    };
                }
            }
            if let Some((x, y)) = self.tower_position(
                kind,
                w,
                h,
                side,
                edge0.saturating_sub(if prop.is_some() { 14 } else { 0 }),
            ) {
                left = x;
                top = y;
                if self.holders[kind - 1] != 0 {
                    if pose.act == Act::Idle {
                        pose.act = Act::Balance
                    }
                    pose.lean = (phase * 3.).sin().round() as i32;
                }
            }
            let squash = self.airborne(kind, w, h, side, &mut left, &mut top);
            if self.flights[kind - 1].is_some() {
                pose.act = match squash {
                    -2 => Act::Squash,
                    -3 => Act::Flat,
                    2 | 1 => Act::Idle,
                    _ if act == Act::Idle && top < ground => Act::Dangle,
                    _ => pose.act,
                };
            }
            if self.drag.as_ref().is_some_and(|d| d.moved && d.id == kind) {
                pose.stretch = 2;
                pose.lean = self.drag.as_ref().map_or(0, |d| {
                    (-d.velocity.0 * 0.7)
                        .clamp(-14., 14.)
                        .to_radians()
                        .mul_add(12., 0.)
                        .round() as i32
                });
                pose.act = Act::Dangle;
            }
            if let Some(d) = &self.drag
                && d.moved
                && (d.id == kind || self.root(kind).0 == d.id)
            {
                left = ((d.pos.0 * w as f32) as u32)
                    .saturating_sub(side / 2)
                    .min(w - side);
                let level = if d.id == kind {
                    0
                } else {
                    self.root(kind).1 as u32
                };
                top = ((d.pos.1 * h as f32) as u32)
                    .saturating_sub(side / 2 + level * side)
                    .min(h - side);
            }
            self.hit[slot] = Some((
                (left + side / 2) as f32 / w as f32,
                (top + side / 2) as f32 / h as f32,
                (side / 2 + 3) as f32 / w as f32,
                kind,
            ));
            if kind == carrier
                && let Some((2, elapsed)) = show
                && opts.minis
                && top >= 18
                && self.holders[4] == 0
                && !self.holders.contains(&5)
            {
                let at = elapsed - ride_at;
                let progress = (at.min(3. - at) / 0.4).clamp(0., 1.);
                let approach = ((at + ride_at).min(3. + ride_at - at) / ride_at).clamp(0., 1.);
                ride = Some((left + side / 2 - 6, top - 13, progress, approach));
                if progress > 0. {
                    ride_host = Some(kind);
                }
            }
            pose.top_occupied |=
                ride_host == Some(kind) || self.holders.contains(&kind) || pose.pulse.is_some();
            let mut inspect = if self.inspect.tick.is_some() && self.preview_id == kind {
                self.inspect
            } else {
                Inspector::default()
            };
            if inspect.tick.is_none()
                && matches!(act, Act::Boost | Act::Chroma | Act::Bump)
                && !(act == Act::Chroma && !self.rainbow_coat)
            {
                let seq = if act == Act::Bump {
                    &[(2, -1, 0), (-1, 1, 2), (-1, 1, 2), (1, -1, 0)][..]
                } else {
                    &[
                        (2, -1, 0),
                        (-1, 1, 2),
                        (0, 0, 4),
                        (0, 0, 4),
                        (0, 0, 2),
                        (2, -1, 0),
                    ][..]
                };
                let frame = pose.tick as usize;
                if let Some(&(dw, dh, dy)) = seq.get(frame) {
                    inspect.width = dw;
                    inspect.height = dh;
                    if frame == 0 {
                        pose.act = Act::Squash
                    } else if frame + 1 == seq.len() {
                        pose.act = Act::Idle
                    }
                    top = top.saturating_sub(dy * scale);
                }
            }
            if inspect.tick.is_none() && squash != 0 {
                (inspect.width, inspect.height) = match squash {
                    -3 => (2, 0),
                    2 => (-2, 1),
                    _ => (2, -1),
                };
            }
            if inspect.tick.is_none() && self.holders.contains(&kind) && pose.act == Act::Squash {
                inspect.height = -1;
            }
            let tick = inspect.tick.unwrap_or_else(|| {
                if self.asleep {
                    (t * 2.5).round() as usize
                } else {
                    (t * 10.).round() as usize
                }
            });
            if let Some(n) = inspect.tick {
                pose.act = actor.clip.map_or(pose.act, |c| c.1);
                pose.flip = false;
                pose.half = false;
                pose.twitch = false;
                pose.snap = 0;
                pose.ear = 0;
                pose.breath = false;
                if pose.act == Act::Idle {
                    pose.look = 0
                }
                pose.tick = n as i32;
                pose.symbol =
                    ["", "heart", "spark", "note", "sweat", "bang", "q"][inspect.symbol % 7];
            }
            if pose.act == Act::Chroma {
                pose.act = if self.rainbow_coat {
                    Act::Spin
                } else {
                    Act::Groom
                };
                pose.symbol = if self.rainbow_coat { "spark" } else { "note" };
            }
            if self.inspect.tick.is_none() {
                self.paint_sparks(out, kind, left + side / 2, top + side, act, tick, state);
            }
            sprite::Sprite {
                kind,
                scale,
                left,
                top,
                blink: blink && inspect.tick.is_none(),
                dark,
                light: light.at(
                    (left + side / 2) as f32 * unit,
                    ground.saturating_sub(top) as f32 * unit,
                    prop,
                    t,
                ),
                winter: opts.wears(kind),
                state,
                tick,
                chroma: kind == 1 && self.rainbow_coat,
                pose,
                inspect,
            }
            .draw(out);
        }
        edge = edge0;

        if ornament > 1 && edge >= 14 {
            if matches!(ornament, 2..=7) {
                Self::lamp(
                    out,
                    prop_x,
                    h - 11,
                    t,
                    if ornament >= 6 {
                        light.accent
                    } else {
                        [255, 181, 74]
                    },
                );
            }
            Self::icon(
                out,
                prop_x - 4,
                h - 15,
                ornament - 2,
                if dark {
                    [130, 211, 255, 255]
                } else {
                    [122, 82, 73, 255]
                },
            );
            edge -= 14;
        }
        if !opts.snow {
            self.flakes.clear();
        }
        self.flakes.retain(|&(at, x, drift, duration)| {
            let p = at.elapsed().as_secs_f32() / duration;
            if p >= 1. {
                return false;
            }
            let fade = (p / 0.3).min((1. - p) / 0.7);
            let a = (245. * fade) as u8;
            let x = ((x + drift * p * p) * w as f32).clamp(1., (w - 2) as f32) as u32;
            let y = h
                .saturating_sub(2 + ((1. - p * p) * 42. * w as f32 / logical_width.max(1.)) as u32);
            let color = if dark {
                [a, a, a, a]
            } else {
                [a, a - a / 4, a / 2, a]
            };
            for i in x - 1..=x + 1 {
                for j in y.saturating_sub(1)..=y + 1 {
                    if let Some(px) = out.get_pixel_mut_checked(i, j + 1) {
                        *px = image::Rgba([a / 4, a / 5, a / 6, a / 2]);
                    }
                }
            }
            for i in x - 1..=x + 1 {
                for j in y.saturating_sub(1)..=y + 1 {
                    out.put_pixel(i, j, image::Rgba(color));
                }
            }
            true
        });
        if opts.minis {
            for j in 0..3 {
                if edge < 20 {
                    break;
                }
                let jump = self.mini_jump[j].map_or(0., |at| {
                    (at.elapsed().as_secs_f32().min(0.5) * std::f32::consts::TAU)
                        .sin()
                        .max(0.)
                        * 8.
                });
                let cycle = (t * 1.15 + j as f32 * 2.3) % 9.;
                let (closed, half, look) = self.eyes[4 + j].sample(t, 5 + j, !dozing);
                let sit = (0.8..2.1).contains(&cycle);
                let wave = (2.1..3.1).contains(&cycle)
                    || show.is_some_and(|(k, t)| {
                        k == 0 && (0.0..1.5).contains(&(t - j as f32 * 0.25))
                    });
                let trick = (3.1..4.6).contains(&cycle);
                let bounce = if trick {
                    ((cycle - 3.1) * std::f32::consts::TAU).sin().abs() * 10.
                } else {
                    0.
                };
                let mut x = edge - 12 - ((t * 2. + j as f32).sin() * 3. + 3.) as u32;
                let mut y = (h - 17 - j as u32 * 2).saturating_sub((bounce + jump) as u32);
                if j == 0
                    && let Some((1, dt)) = show
                {
                    let flee = (target.abs_diff(crab_x) as f32 / 10.)
                        .round()
                        .clamp(4., 28.)
                        / 10.;
                    let back = ((dt - approach - 0.6) / flee).clamp(0., 1.);
                    let f = (dt / approach).min(1.) - back;
                    x = (x as f32 * (1. - f) + target.saturating_sub(6) as f32 * f) as u32;
                    y = y.saturating_sub((back * (1. - back) * 40.) as u32);
                }
                if j > 0
                    && let Some((px, py, _)) = self.mini[j - 1]
                {
                    let dx = px * w as f32 - (x + 6) as f32;
                    if dx.abs() < 15. && (py * h as f32 - (y + 6) as f32).abs() < 12. {
                        x = x.saturating_sub((15. - dx.abs()).ceil() as u32);
                        y = y.saturating_sub(4);
                    }
                }
                if j == 0
                    && let Some((to_x, to_y, f, approach)) = ride
                {
                    let near =
                        x as f32 * (1. - approach) + to_x.saturating_sub(36) as f32 * approach;
                    x = (near * (1. - f) + to_x as f32 * f).clamp(0., (w - 12) as f32) as u32;
                    y = (y as f32 * (1. - f) + to_y as f32 * f - 20. * f * (1. - f) - jump * f)
                        .max(3.) as u32;
                }
                let id = 5 + j;
                if let Some(d) = self.drag.as_ref().filter(|d| d.id == id && d.moved) {
                    x = (d.pos.0 * w as f32 - 6.).clamp(0., (w - 12) as f32) as u32;
                    y = (d.pos.1 * h as f32 - 6.).clamp(0., (h - 12) as f32) as u32;
                } else {
                    if let Some((tx, ty)) = self.tower_position(
                        id,
                        w,
                        h,
                        side,
                        edge0.saturating_sub(if prop.is_some() { 14 } else { 0 }),
                    ) {
                        x = tx;
                        y = ty.saturating_sub(jump as u32);
                    }
                    self.airborne(id, w, h, 12, &mut x, &mut y);
                }
                self.mini[j] = Some((
                    (x + 6) as f32 / w as f32,
                    (y + 6) as f32 / h as f32,
                    7. / w as f32,
                ));
                sprite::Sprite {
                    kind: 2,
                    scale: 1,
                    left: x,
                    top: y,
                    blink: closed,
                    dark,
                    light: light.at(
                        (x + 6) as f32 * unit,
                        (h - 12).saturating_sub(y) as f32 * unit,
                        prop,
                        t,
                    ),
                    winter: false,
                    state: 0,
                    tick: (t * 10.) as usize + j,
                    chroma: false,
                    pose: Expression {
                        half,
                        look,
                        act: if sit {
                            Act::Squash
                        } else if wave || trick {
                            Act::Wave
                        } else {
                            Act::Idle
                        },
                        tick: (t * 10.) as i32 % 12,
                        ..Default::default()
                    },
                    inspect: Inspector::default(),
                }
                .draw(out);
                for row in 0..4 {
                    let (bits, ink) = match j {
                        0 => ([0x1f8, 0x1f8, 0x3fc, 0xfff][row], [42, 108, 177, 255]),
                        1 => ([0, 0x7fe, 0x39c, 0x318][row], [54, 37, 34, 255]),
                        _ => ([0x040, 0x0e0, 0x1f0, 0x7fc][row], [241, 98, 151, 255]),
                    };
                    for col in 0..12 {
                        if bits & (1 << col) != 0 {
                            let yy = if j == 1 {
                                y + 3 + row as u32
                            } else {
                                y.saturating_sub(3) + row as u32
                            };
                            out.put_pixel(x + col, yy, image::Rgba(ink));
                        }
                    }
                }
                edge -= 19;
            }
        }
    }
    fn icon(out: &mut image::RgbaImage, x: u32, y: u32, id: usize, color: [u8; 4]) {
        const SHAPES: [[u8; 8]; 16] = [
            [0x18, 0x3c, 0x7e, 0x18, 0x10, 0x08, 0x04, 0x3c],
            [0x18, 0x7e, 0x5a, 0x5a, 0x5a, 0x7e, 0x18, 0x18],
            [0x08, 0x18, 0x08, 0x3c, 0x34, 0x34, 0x3c, 0x7e],
            [0x08, 0x0c, 0x2e, 0x7e, 0x5a, 0x3c, 0x42, 0xbd],
            [0x18, 0x3c, 0x5a, 0x5a, 0x5a, 0x3c, 0x18, 0x7e],
            [0x3c, 0x18, 0x3c, 0x42, 0x5a, 0x42, 0x42, 0x3c],
            [0x18, 0x58, 0x5a, 0x7a, 0x1e, 0x18, 0x3c, 0x3c],
            [0x7e, 0x42, 0x24, 0x18, 0x18, 0x24, 0x7e, 0x7e],
            [0x24, 0x12, 0x24, 0, 0x7e, 0x4a, 0x38, 0x7e],
            [0, 0x7e, 0x42, 0x7e, 0x3c, 0x7e, 0x42, 0x7e],
            [0x3c, 0x42, 0x99, 0xa5, 0xa5, 0x99, 0x42, 0x3c],
            [0x3c, 0x7e, 0xff, 0xe7, 0xe7, 0xff, 0x7e, 0x3c],
            [0, 0x66, 0xff, 0xff, 0x7e, 0x3c, 0x18, 0],
            [0x7e, 2, 4, 8, 16, 32, 0x7e, 0],
            [0x3c, 0x42, 0x5a, 0x42, 0x5a, 0x42, 0x7e, 0],
            [0x10, 0x18, 0x1c, 0x1e, 0x1c, 0x18, 0x10, 0],
        ];
        for (row, bits) in SHAPES[id].iter().enumerate() {
            for col in 0..8u32 {
                if bits & (128 >> col) != 0
                    && let Some(pixel) = out.get_pixel_mut_checked(x + col, y + row as u32)
                {
                    *pixel = image::Rgba(color);
                }
            }
        }
    }
    pub fn badge(kind: usize, winter: bool, dark: bool) -> image::RgbaImage {
        let mut out = image::RgbaImage::new(12, 12);
        sprite::Sprite {
            kind,
            scale: 1,
            left: 0,
            top: 0,
            blink: false,
            dark,
            light: Light::default(),
            winter,
            state: 0,
            tick: 0,
            chroma: false,
            pose: Expression::default(),
            inspect: Inspector::default(),
        }
        .draw(&mut out);
        out
    }
    fn lamp(out: &mut image::RgbaImage, x: u32, y: u32, t: f32, color: [u8; 3]) {
        let radius = 18. + (t * 2.8).sin() * 1.5;
        for dy in -20i32..=20 {
            for dx in -20i32..=20 {
                let a =
                    ((1. - (dx * dx + dy * dy) as f32 / (radius * radius)).max(0.)).powi(2) * 0.31;
                if a > 0.
                    && let Some(px) =
                        out.get_pixel_mut_checked((x as i32 + dx) as u32, (y as i32 + dy) as u32)
                {
                    for (c, v) in px.0.iter_mut().zip([
                        color[2] as f32,
                        color[1] as f32,
                        color[0] as f32,
                        255.,
                    ]) {
                        *c = (*c as f32 * (1. - a) + v * a) as u8;
                    }
                }
            }
        }
    }
}

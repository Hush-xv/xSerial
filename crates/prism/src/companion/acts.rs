//! Pose timers are local to each actor. No callbacks survive a scene or team change.
use super::{Event, Expression, Pet};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Act {
    #[default]
    Idle,
    Happy,
    Jiggle,
    Tilt,
    Wow,
    Sulk,
    Groom,
    Flame,
    Spout,
    Polish,
    Eat,
    Fish,
    Stretch,
    Spin,
    Wave,
    Yawn,
    ChaseDot,
    CatStretch,
    YawnStretch,
    Letter,
    Plant,
    Butterfly,
    Walk,
    Fire,
    Cheers,
    Dance,
    Siren,
    Chat,
    Nod,
    Rub,
    Read,
    Salute,
    Bump,
    Plan,
    Goal,
    Boost,
    Team,
    Browser,
    Compact,
    Schedule,
    Grill,
    LearnBook,
    LearnBulb,
    Petting,
    Donut,
    Coffee,
    Chroma,
    Worry,
    Carry,
    Peek,
    Flat,
    Gaze,
    Loaf,
    Sleep,
    NightSip,
    Dangle,
    Balance,
    Squash,
    Angry,
    TaskDesk,
    TaskLab,
    TaskPermit,
    TaskKeys,
    TaskOops,
    Write,
}
use Act::*;
#[derive(Default, Clone, Copy)]
pub(super) struct Actor {
    pub(super) sleeping: bool,
    pub(super) awake_until: Option<Instant>,
    pub(super) clip: Option<(Instant, Act, u64)>,
    pub(super) last: Option<Instant>,
    pub(super) hits: u8,
    pub(super) dir: i32,
    pub(super) nod_at: Option<usize>,
    pub(super) symbol: &'static str,
    pub(super) mirror: bool,
    pub(super) follow: bool,
}
impl Actor {
    pub(super) fn active(&self, now: Instant) -> bool {
        self.clip.is_some_and(|(at, _, ms)| {
            now.saturating_duration_since(at).as_millis()
                < if self.follow { 2550 } else { ms as u128 }
        })
    }
    pub(super) fn frame(&self, now: Instant) -> (Act, f32) {
        if let Some((start, act, ms)) = self.clip
            && let Some(elapsed) = now.checked_duration_since(start)
            && elapsed.as_millis() < if self.follow { 2550 } else { ms as u128 }
        {
            let ms = elapsed.as_millis();
            if self.follow && ms >= 1300 {
                return if ms < 1350 {
                    (Idle, 0.)
                } else {
                    (Nod, ((ms - 1350) / 100) as f32 / 10.)
                };
            }
            return (act, (ms / 100) as f32 / 10.);
        }
        (Idle, 0.)
    }
}
impl Pet {
    pub(super) fn roll(&mut self) -> u32 {
        if self.seed == 0 {
            self.seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos();
        }
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        self.seed >> 8
    }
    pub(super) fn play(&mut self, id: usize, act: Act, ms: u64) {
        if matches!(act, Fire | Siren | Spin) && self.holders.contains(&id) {
            self.dismount(id);
            self.perch = None;
        }
        let a = &mut self.actors[id - 1];
        a.nod_at = None;
        a.symbol = "";
        a.follow = false;
        a.mirror = (act == Compact && matches!(id, 1 | 3)) || (act == Browser && a.dir < 0);
        a.clip = Some((Instant::now(), act, ms));
    }
    pub(super) fn poke(&mut self, id: usize, woke: bool, pointer: bool) -> Event {
        self.nap = false;
        let now = Instant::now();
        let a = &mut self.actors[id - 1];
        if woke {
            a.awake_until = Some(now + Duration::from_secs(20));
            a.sleeping = false;
            if pointer {
                a.hits = 0;
                self.play(id, Sulk, 1100);
                return Event::Wake;
            }
        }
        if a.last
            .is_none_or(|t| now.duration_since(t).as_millis() > 4500)
        {
            a.hits = 0;
        }
        a.last = Some(now);
        a.hits = (a.hits + 1) % 5;
        let n = a.hits;
        let (act, ms) = match n {
            1 => match (id, self.roll() % 100) {
                (1, 0..45) => (Groom, 750),
                (3, 0..55) => (Spout, 1400),
                (4, 0..55) => (Flame, 1400),
                _ => (Happy, 750),
            },
            2 => (Jiggle, 950),
            3 => (Tilt, 1100),
            4 => (Wow, 950),
            _ => (Sulk, 3200),
        };
        if pointer && matches!(n, 1 | 4) && !self.holders.contains(&id) && self.holders[id - 1] == 0
        {
            self.kick(id, 0., if n == 1 { -4.4 } else { -3.2 }, true);
        }
        self.play(id, act, ms);
        Event::Tap
    }
    pub fn worker(&self) -> usize {
        self.last_team[self.duty]
    }
    pub fn wake_stage(&mut self) {
        self.nap = false;
    }
    pub(super) fn duet(&mut self) {
        let mut pick = self.roll() % 100;
        let team = self.last_team;
        if (65..85).contains(&pick) && team.contains(&1) && team[1] != 0 {
            let friend = if team.contains(&2) {
                2
            } else {
                team.iter().copied().find(|&k| k > 1).unwrap_or(1)
            };
            self.partner = friend;
            let dist = team
                .iter()
                .position(|&i| i == 1)
                .unwrap()
                .abs_diff(team.iter().position(|&i| i == friend).unwrap());
            let walk = ((dist - 1) as u64 * 650).min(1600);
            self.play(1, Rub, 1800 + 2 * walk);
            self.play(friend, Petting, 1300);
            self.actors[friend - 1].clip = Some((
                Instant::now() + Duration::from_millis(walk + 400),
                Petting,
                1300,
            ));
            return;
        }
        if (65..85).contains(&pick) {
            pick = 0;
        }
        for (i, id) in team.into_iter().take_while(|v| *v != 0).enumerate() {
            self.actors[id - 1].dir = if i % 2 == 0 { -1 } else { 1 };
            let (act, ms) = match pick {
                40..65 => (Nod, 2000),
                85..=99 => (Read, 1600),
                _ => match id {
                    3 => (Spout, 2200),
                    4 => (Flame, 2200),
                    _ => (Chat, 2400),
                },
            };
            self.play(id, act, ms);
            let a = &mut self.actors[id - 1];
            if act == Nod {
                a.nod_at = Some(if i % 2 == 0 { 5 } else { 9 })
            }
            a.symbol = match act {
                Read if i % 2 == 0 => "note",
                Chat if id == 1 => "note",
                Chat | Spout => "heart",
                Flame => "spark",
                _ => "",
            };
            a.mirror = act == Chat && id == 1;
        }
        if pick < 40 {
            self.mini_show = Some((Instant::now(), 0));
        }
    }
    pub(super) fn daily(&mut self, t: f32, late: bool, count: usize, minis: bool) {
        if self.next_show == 0. {
            self.next_show = t + 3.8;
        }
        if t < self.next_show {
            return;
        }
        self.next_show = t + 4.6 + (self.roll() % 2601) as f32 / 1000.;
        if count == 0 {
            if minis && self.roll() % 100 < 35 {
                self.mini_show = Some((Instant::now(), 0));
            }
            return;
        }
        if minis && self.roll() % 100 < 18 {
            let action = match self.roll() % 10 {
                0..4 => 1,
                4..8 => 2,
                _ => 0,
            };
            self.mini_show = Some((Instant::now(), action));
            if action == 2 {
                self.ride_reward = true;
            }
            return;
        }
        if self.roll() % 100 < 30 {
            self.duet();
            return;
        }
        let id = self.last_team[self.cursor % count];
        self.cursor += 1;
        if self.roll() % 100 < 6 {
            let egg = [Fire, Cheers, Dance, Siren][(self.roll() % 4) as usize];
            self.play(id, egg, 3800);
            self.support(id, egg);
            return;
        }
        let pool: &[Act] = match id {
            1 => &[Groom, Fish, ChaseDot, CatStretch, YawnStretch],
            2 => &[Polish, Eat, Stretch, Spin, Wave, Yawn],
            3 => &[Spout, Fish, Spin, Wave, Yawn],
            _ => &[Flame, Polish, Eat, Stretch, Spin, Wave, Yawn],
        };
        let options = pool.iter().copied().chain([Letter, Plant, Butterfly, Walk]);
        let weight = |a| {
            let base = match a {
                Wave => 13,
                Yawn => 6,
                YawnStretch => 11,
                Flame | Spout => 22,
                _ => 10,
            };
            if late && matches!(a, Yawn | YawnStretch | Stretch | CatStretch) {
                base * 3
            } else {
                base
            }
        };
        let mut roll = self.roll() % options.clone().map(weight).sum::<u32>();
        for a in options {
            if roll < weight(a) {
                let ms = match a {
                    Wave => 1500,
                    Yawn => 1300,
                    YawnStretch => 2200,
                    Flame | Spout => 2400,
                    Walk => 7400,
                    _ => 3600,
                };
                self.actors[id - 1].dir = if self.roll() % 2 == 0 { 1 } else { -1 };
                self.play(id, a, ms);
                break;
            }
            roll -= weight(a);
        }
    }
    pub fn preview(&mut self, act: Act) {
        self.nap = false;
        self.inspect = Default::default();
        self.dozing = false;
        self.wake = None;
        self.reaction = None;
        self.writing = None;
        self.encounter = None;
        self.mini_show = None;
        // Replaying a short clip must also stop the supporting cast of the last one.
        for actor in &mut self.actors {
            actor.clip = None;
        }
        let preferred = match act {
            Flame => 4,
            Spout => 3,
            Carry => 2,
            Groom | Loaf | ChaseDot | CatStretch | YawnStretch => 1,
            _ => self.worker(),
        };
        let id = if self.last_team.contains(&preferred) {
            preferred
        } else {
            self.worker()
        };
        if id == 0 {
            return;
        }
        let duration = match act {
            Fire | Cheers | Dance | Siren => 3800,
            Plant | Butterfly | Letter | Fish | Eat | Polish | ChaseDot | CatStretch => 3600,
            Walk => 7400,
            NightSip => 1800,
            Yawn => 1300,
            YawnStretch | TaskOops | Coffee | Donut => 2200,
            Wave => 1500,
            Team | Compact => 2800,
            _ => 2600,
        };
        self.actors[id - 1].dir = -1;
        self.preview_id = id;
        self.play(id, act, duration);
        self.support(id, act);
    }
    pub fn inspect(&mut self, act: Act, inspect: super::Inspector) {
        self.preview(act);
        self.inspect = inspect;
    }
    pub(super) fn support(&mut self, id: usize, act: Act) {
        for (index, k) in self
            .last_team
            .into_iter()
            .take_while(|v| *v != 0)
            .enumerate()
        {
            if k == id {
                continue;
            }
            self.actors[k - 1].dir =
                if index < self.last_team.iter().position(|&v| v == id).unwrap_or(0) {
                    -1
                } else {
                    1
                };
            let (clip, ms, sym) = match act {
                Plan => (Tilt, 1300, "q"),
                Goal => (Salute, 2400, "spark"),
                Team => (Salute, 2600, "spark"),
                Boost | Browser => (Wow, 2200, "spark"),
                Compact => (Compact, 2800, ""),
                Schedule => (Nod, 2200, ""),
                Grill => (Nod, 2400, ""),
                LearnBook | LearnBulb => (
                    if matches!(k, 1 | 4) {
                        LearnBook
                    } else {
                        LearnBulb
                    },
                    2600,
                    "",
                ),
                Cheers => (Cheers, 3600, "spark"),
                Fire | Dance => (Wow, 3600, "spark"),
                Siren => (Wow, 3600, "sweat"),
                _ => continue,
            };
            self.play(k, clip, ms);
            let a = &mut self.actors[k - 1];
            a.symbol = sym;
            a.nod_at = match act {
                Plan => Some(2),
                Schedule => Some(3),
                Grill => Some(4),
                _ => None,
            };
            a.follow = act == Plan;
        }
    }
}
impl Act {
    pub(super) fn pose(self, p: &mut Expression, dt: f32, dir: i32, kind: usize) -> (i32, i32) {
        p.act = self;
        p.tick = (dt * 10. + 0.0001) as i32;
        let n = p.tick;
        let mut lift = 0;
        let mut dx = 0;
        match self {
            Gaze => {
                p.look = dir;
                p.up = (10..17).contains(&n);
                p.twitch = n % 13 < 3 && matches!(kind, 1 | 4);
            }
            Dangle => {
                p.lean = (dt * 16.).sin().mul_add(2., 0.).round() as i32;
                lift = 15 + 2 * (n / 2 % 2);
            }
            Balance => p.lean = (2. * (dt * 5.).sin()).round() as i32,
            Angry => {
                dx = n / 2 % 2 * 2 - 1;
                p.symbol = "vein"
            }
            Jiggle => {
                dx = ((dt * 16.).sin() * 3.) as i32;
                p.lean = dx
            }
            Tilt => {
                p.lean = -2;
                p.symbol = "q"
            }
            Wow | Bump if p.symbol.is_empty() => p.symbol = "bang",
            Petting => p.symbol = "heart",
            Chroma => {
                p.symbol = "spark";
            }
            Spin => lift = ((dt * 16.).sin().abs() * 12.) as i32,
            Walk | Nod => p.look = dir,
            ChaseDot => {
                dx = (8. * (dt * 5.).sin()) as i32;
                lift = n / 2 % 2 * 3
            }

            _ => (),
        }
        (dx, lift)
    }
}

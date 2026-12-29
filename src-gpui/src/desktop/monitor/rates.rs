use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub(crate) const PERIOD: Duration = Duration::from_millis(100);
pub(crate) const WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub(crate) struct Interval {
    pub start: Instant,
    pub end: Instant,
    pub time: u64,
    pub rate: [usize; 2],
    pub boundary: bool,
}

// Presentation only. Never feed the 100 ms deltas back into alarm detection
// or the one-second history used for row attribution.
#[derive(Default)]
pub(crate) struct Rates {
    last: Option<(Instant, [usize; 2])>,
    boundary: bool,
    pub data: VecDeque<Interval>,
    pub rate: [usize; 2],
    pub scale: [f32; 2],
    active_until: Option<Instant>,
}

impl Rates {
    pub fn connect(&mut self, now: Instant, counts: [usize; 2]) {
        self.last = Some((now, counts));
        self.boundary = true;
        self.rate = [0; 2];
    }

    pub fn disconnect(&mut self, counts: [usize; 2]) {
        self.sample(Instant::now(), counts);
        self.last = None;
        self.rate = [0; 2];
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.active_until.is_some_and(|until| now < until)
    }

    pub fn sample(&mut self, now: Instant, counts: [usize; 2]) {
        let Some((start, old)) = self.last.replace((now, counts)) else {
            return;
        };
        let elapsed = now.saturating_duration_since(start);
        while self.data.len() >= 640
            || self
                .data
                .front()
                .is_some_and(|v| now.saturating_duration_since(v.end) >= WINDOW)
        {
            self.data.pop_front();
        }
        if elapsed > Duration::from_millis(2500) || elapsed.is_zero() {
            self.boundary = true;
            self.rate = [0; 2];
            return;
        }
        let dt = elapsed.as_secs_f64();
        self.rate = std::array::from_fn(|i| {
            (counts[i].saturating_sub(old[i]) as f64 / dt).round() as usize
        });
        if self.rate != [0; 2] {
            self.active_until = Some(now + WINDOW);
        }
        self.data.push_back(Interval {
            start,
            end: now,
            rate: self.rate,
            time: super::utc(),
            boundary: std::mem::take(&mut self.boundary),
        });
        for i in 0..2 {
            let peak = self.data.iter().map(|v| v.rate[i]).max().unwrap_or(0) as f32;
            let target = (peak * 1.1).max(1.);
            // Never clip a peak. Ease down only after it leaves the viewport.
            self.scale[i] = target + (self.scale[i] - target).max(0.) * (-dt as f32 / 1.4).exp();
        }
    }
}

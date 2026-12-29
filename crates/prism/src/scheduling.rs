//! Observe only requested frames. Estimate display cadence separately from
//! congestion so intentional frame divisors never count as dropped refreshes.
#[derive(Default)]
pub struct Pacer {
    tier: u8,
    good: u8,
    bad: u8,
    count: u32,
    late: u32,
    millis: f64,
    periods: [f64; 32],
    observed_hz: u16,
    display_hz: u16,
}
impl Pacer {
    // Use the fast fifth of recent frame intervals. GPUI already tells us
    // how many vblanks we requested, including when reducing background work.
    pub fn observe(&mut self, ms: f64, blanks: u8, native: f64) {
        let display = native.round() as u16;
        if display != self.display_hz || ms > 1500. {
            *self = Self {
                display_hz: display,
                ..Default::default()
            };
        }
        if blanks == 0 || !(3.0..=125.0).contains(&ms) {
            self.count = 0;
            self.late = 0;
            self.millis = 0.;
            return;
        }
        self.periods[self.count as usize] = ms / f64::from(blanks);
        if self.count + 1 >= 12 && self.millis + ms >= 92. {
            let batch = &mut self.periods[..=self.count as usize];
            batch.sort_unstable_by(f64::total_cmp);
            let fast = batch[batch.len() / 5];
            let rates = [60u16, 72, 75, 80, 90, 100, 120, 144, 165, 180, 200, 240];
            let distance = |hz: u16| (1000. / f64::from(hz) - fast).abs();
            let next = rates
                .into_iter()
                .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
                .unwrap();
            // A blocked renderer can deliver exactly half the display rate.
            // Do not misidentify that as a monitor change.
            if (native == 0. || (f64::from(next) - native).abs() <= native * 0.08)
                && (next >= self.observed_hz || batch[batch.len() - 1] - fast < 1.8)
            {
                self.observed_hz = next;
            }
        }
        self.sample(ms, 1000. * f64::from(blanks) / self.hz(native));
    }
    pub fn hz(&self, native: f64) -> f64 {
        if self.observed_hz != 0 {
            f64::from(self.observed_hz)
        } else if native > 0. {
            native
        } else {
            60.
        }
    }
    pub fn sample(&mut self, ms: f64, expected: f64) {
        if ms > 1500.0 {
            *self = Self::default();
        }
        if !(3.0..=125.0).contains(&ms) || expected <= 0.0 {
            self.count = 0;
            self.late = 0;
            self.millis = 0.0;
            return;
        }
        self.count += 1;
        self.millis += ms;
        self.late += u32::from(ms > 1.48 * expected);
        if self.count < 12 || self.millis < 92.0 {
            return;
        }
        let n = self.count as f64;
        if self.late as f64 >= 0.22 * n || self.millis / n > 22.0_f64.max(expected * 1.1) {
            self.good = 0;
            self.bad += 1;
            if self.bad == 2 {
                self.tier = (self.tier + 1).min(2);
                self.bad = 0;
            }
        } else {
            self.bad = 0;
            self.good += 1;
            if self.good == 5 {
                self.tier = self.tier.saturating_sub(1);
                self.good = 0;
            }
        }
        self.count = 0;
        self.millis = 0.0;
        self.late = 0;
    }
    pub fn blanks(&self, hz: f64, limit: u32, sky: bool, adaptive: bool) -> u8 {
        let step = if adaptive { self.tier } else { 0 };
        let period = |fps: f64| (hz / fps - 0.01).ceil().clamp(1.0, 60.0) as u8;
        let base = period(limit.max(1) as f64).max(if sky && hz >= 100.0 { 2 } else { 1 });
        (base + step)
            .max(period([240., 60., 30.][step as usize]))
            .min(60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upstream_divisors() {
        for row in include_str!("../reference.txt").lines() {
            let v: Vec<_> = row.split_whitespace().collect();
            let sky = v[2] == "sky";
            let p = Pacer {
                tier: v[4].parse().unwrap(),
                ..Default::default()
            };
            assert_eq!(
                p.blanks(v[3].parse().unwrap(), if sky { 90 } else { 240 }, sky, true),
                v[5].parse::<u8>().unwrap(),
                "{row}"
            );
        }
    }
    #[test]
    fn congestion_and_idle() {
        let mut p = Pacer::default();
        for _ in 0..24 {
            p.sample(20., 8.33);
        }
        assert_eq!(p.tier, 1);
        for _ in 0..60 {
            p.sample(16.67, 16.67);
        }
        assert_eq!(p.tier, 0);
        for _ in 0..100 {
            p.sample(33.333, 33.333);
        }
        assert_eq!(p.tier, 0);
    }
}

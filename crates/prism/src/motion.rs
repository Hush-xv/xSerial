//! CSS timing and underdamped unit-step response for decorative motion.
pub fn bezier(t: f32, [x1, y1, x2, y2]: [f32; 4]) -> f32 {
    if t <= 0. || t >= 1. {
        return t.clamp(0., 1.);
    }
    let cubic = |u: f32, a: f32, b: f32| u * (3. * (1. - u) * ((1. - u) * a + u * b) + u * u);
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..13 {
        let mid = (lo + hi) * 0.5;
        if cubic(mid, x1, x2) < t {
            lo = mid
        } else {
            hi = mid
        }
    }
    cubic((lo + hi) * 0.5, y1, y2)
}
pub enum Spring {
    Snappy,
    Bouncy,
    Default,
    Gentle,
    Micro,
    Indicator,
}
impl Spring {
    pub fn response(&self, t: f32) -> f32 {
        let (k, d, m): (f32, f32, f32) = match self {
            Self::Snappy => (420., 30., 0.9),
            Self::Bouncy => (380., 20., 1.),
            Self::Default => (380., 26., 1.),
            Self::Gentle => (260., 26., 1.05),
            Self::Micro => (440., 24., 0.85),
            Self::Indicator => (430., 32., 0.9),
        };
        let decay = d / (2. * m);
        let omega = (k / m - decay * decay).sqrt();
        let (s, c) = (omega * t).sin_cos();
        1. - (-decay * t).exp() * (c + decay * s / omega)
    }
}

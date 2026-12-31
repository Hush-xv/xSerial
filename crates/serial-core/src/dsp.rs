//! Pure Rust DSP: interval engineering metrics, on-demand Radix-2 FFT spectrum,
//! and lossless derived math / real-time filter channels. Zero external crates.
use crate::numeric::{INVALID, OVERFLOW, Sample, Series};
use std::{
    collections::VecDeque,
    f64::consts::PI,
    time::Instant,
};

/// Extended engineering metrics computed on raw, un-downsampled samples within a range.
#[derive(Clone, Copy, Debug)]
pub struct IntervalMetrics {
    pub count: usize,
    pub ac_rms: f64,
    pub p5: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub zero_cross_hz: Option<f64>,
    pub duty_cycle: Option<f64>,
    pub overshoot_pct: Option<f64>,
}

fn percentile_in_place(buf: &mut [f64], p: f64) -> f64 {
    let n = buf.len();
    if n == 0 {
        return 0.0;
    }
    let idx = ((n - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    let (_, val, _) = buf.select_nth_unstable_by(idx, |a, b| a.total_cmp(b));
    *val
}

fn sample_time_s(s: &Sample, base_dev: Option<u64>, base_host: Instant) -> f64 {
    match (base_dev, s.device_us) {
        (Some(t0), Some(t)) => t.saturating_sub(t0) as f64 * 1e-6,
        _ => s.hit.time.saturating_duration_since(base_host).as_secs_f64(),
    }
}

/// Compute extended engineering metrics (AC RMS, P5/P50/P95/P99, zero-crossing
/// frequency/duty cycle, and step overshoot) over raw samples in `range`.
pub fn analyze_interval(series: &Series, range: (Instant, Instant)) -> Option<IntervalMetrics> {
    let lo = series.points.partition_point(|p| p.hit.time < range.0);
    let hi = series.points.partition_point(|p| p.hit.time <= range.1);
    if lo >= hi {
        return None;
    }
    let mut vals = Vec::with_capacity(hi - lo);
    let mut samples = Vec::with_capacity(hi - lo);
    // Scaled Welford variance to avoid catastrophic cancellation on large DC offsets.
    let mut scale = 0.0f64;
    let mut mean = 0.0f64;
    let mut m2 = 0.0f64;
    let mut count = 0usize;
    for idx in lo..hi {
        let s = series.points[idx];
        if !s.value.is_finite() {
            continue;
        }
        count += 1;
        if s.value.abs() > scale {
            let ratio = scale / s.value.abs();
            mean *= ratio;
            m2 *= ratio * ratio;
            scale = s.value.abs();
        }
        let value = if scale == 0. { 0. } else { s.value / scale };
        let delta = value - mean;
        mean += delta / count as f64;
        m2 += delta * (value - mean);
        vals.push(s.value);
        samples.push(s);
    }
    if count == 0 {
        return None;
    }
    let ac_rms = scale * (m2 / count as f64).clamp(0.0, 1.0).sqrt();

    let mut scratch = vals.clone();
    let p5 = percentile_in_place(&mut scratch, 0.05);
    let p50 = percentile_in_place(&mut scratch, 0.50);
    let p95 = percentile_in_place(&mut scratch, 0.95);
    let p99 = percentile_in_place(&mut scratch, 0.99);

    // Check whether all samples share a monotonic device clock without gaps.
    let use_dev = samples.first().and_then(|s| s.device_us).is_some()
        && samples.iter().all(|s| s.device_us.is_some())
        && samples
            .windows(2)
            .all(|w| !w[1].gap && w[1].segment == w[0].segment && w[1].device_us >= w[0].device_us);
    let base_dev = use_dev.then(|| samples[0].device_us).flatten();
    let base_host = samples[0].hit.time;

    // Zero-crossing frequency & duty cycle around midpoint with 8% hysteresis.
    // Partition by contiguous non-gap segments so disconnects/drops never dilute frequency.
    let spread = p95 - p5;
    let (zero_cross_hz, duty_cycle) = if count >= 8 && spread > 1e-12 {
        let mid = 0.5 * p5 + 0.5 * p95;
        let hyst = p95 * 0.08 - p5 * 0.08;
        let hi_th = mid + hyst;
        let lo_th = mid - hyst;
        let mut high = vals[0] >= mid;
        let mut cur_risings: Vec<f64> = Vec::new();
        let mut cur_high_time = 0.0f64;
        let mut cur_total_time = 0.0f64;
        let mut best: (Vec<f64>, f64, f64) = (Vec::new(), 0.0, 0.0);
        let flush_seg = |best: &mut (Vec<f64>, f64, f64),
                         risings: &mut Vec<f64>,
                         hi_t: &mut f64,
                         tot_t: &mut f64| {
            let better = risings.len() > best.0.len()
                || (risings.len() == best.0.len() && *tot_t > best.2);
            if better {
                *best = (std::mem::take(risings), *hi_t, *tot_t);
            } else {
                risings.clear();
            }
            *hi_t = 0.0;
            *tot_t = 0.0;
        };
        for i in 1..samples.len() {
            if samples[i].gap || samples[i].segment != samples[i - 1].segment {
                flush_seg(
                    &mut best,
                    &mut cur_risings,
                    &mut cur_high_time,
                    &mut cur_total_time,
                );
                high = vals[i] >= mid;
                continue;
            }
            let t0 = sample_time_s(&samples[i - 1], base_dev, base_host);
            let t1 = sample_time_s(&samples[i], base_dev, base_host);
            let dt = (t1 - t0).max(0.0);
            cur_total_time += dt;
            if high {
                cur_high_time += dt;
            }
            if !high && vals[i] >= hi_th {
                high = true;
                // Linearly interpolate threshold crossing inside (t0, t1).
                let dv = vals[i] - vals[i - 1];
                let frac = if dv.abs() > 1e-15 {
                    ((mid - vals[i - 1]) / dv).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                cur_risings.push(t0 + frac * dt);
            } else if high && vals[i] <= lo_th {
                high = false;
            }
        }
        flush_seg(
            &mut best,
            &mut cur_risings,
            &mut cur_high_time,
            &mut cur_total_time,
        );
        let (rising_times, high_time, total_time) = best;
        let hz = if rising_times.len() >= 2 {
            let span = rising_times.last().unwrap() - rising_times[0];
            if span > 1e-9 {
                Some((rising_times.len() - 1) as f64 / span)
            } else {
                None
            }
        } else {
            None
        };
        let duty = if hz.is_some() && total_time > 1e-9 {
            Some((high_time / total_time).clamp(0.0, 1.0))
        } else {
            None
        };
        (hz, duty)
    } else {
        (None, None)
    };

    // Step overshoot (%): requires clear steady start/end plateau difference and
    // actual overshoot >= 0.5% so slow monotonic ramps do not report spurious 0.0%.
    let overshoot_pct = if count >= 12 {
        let edge = (count / 7).max(2);
        let mut head = vals[..edge].to_vec();
        let mut tail = vals[count - edge..].to_vec();
        let y0 = percentile_in_place(&mut head, 0.5);
        let y1 = percentile_in_place(&mut tail, 0.5);
        let step = y1 - y0;
        let step_abs = step.abs();
        let head_span = head.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - head.iter().copied().fold(f64::INFINITY, f64::min);
        let tail_span = tail.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - tail.iter().copied().fold(f64::INFINITY, f64::min);
        if step_abs > 1e-9
            && head_span <= step_abs * 0.2
            && tail_span <= step_abs * 0.2
        {
            let excess = if step > 0.0 {
                let peak = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                (peak - y1).max(0.0)
            } else {
                let trough = vals.iter().copied().fold(f64::INFINITY, f64::min);
                (y1 - trough).max(0.0)
            };
            let pct = (excess / step_abs) * 100.0;
            (pct >= 0.5).then_some(pct)
        } else {
            None
        }
    } else {
        None
    };

    Some(IntervalMetrics {
        count,
        ac_rms,
        p5,
        p50,
        p95,
        p99,
        zero_cross_hz,
        duty_cycle,
        overshoot_pct,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowKind {
    #[default]
    Hann,
    FlatTop,
}

impl WindowKind {
    pub const NAMES: [&'static str; 2] = ["Hann", "Flat-top"];
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimeBasis {
    DeviceClock { fs_hz: f64, jitter_cv: f64 },
    HostEstimated { fs_hz: f64, jitter_cv: f64 },
}

impl TimeBasis {
    pub fn fs_hz(self) -> f64 {
        match self {
            Self::DeviceClock { fs_hz, .. } | Self::HostEstimated { fs_hz, .. } => fs_hz,
        }
    }
    pub fn is_device(self) -> bool {
        matches!(self, Self::DeviceClock { .. })
    }
    pub fn jitter_cv(self) -> f64 {
        match self {
            Self::DeviceClock { jitter_cv, .. } | Self::HostEstimated { jitter_cv, .. } => jitter_cv,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SpectrumPeak {
    pub freq_hz: f64,
    pub amplitude: f64,
    pub db: f64,
}

#[derive(Clone, Debug)]
pub struct Spectrum {
    pub n: usize,
    pub window: WindowKind,
    pub basis: TimeBasis,
    pub df_hz: f64,
    /// Single-sided linear amplitude spectrum of length `n / 2 + 1`.
    pub amplitudes: Vec<f64>,
    /// Single-sided magnitude in dB (`20 * log10(max(amp, 1e-12))`), length `n / 2 + 1`.
    pub db: Vec<f64>,
    /// Top-3 distinct non-DC spectral peaks with parabolic frequency refinement.
    pub peaks: Vec<SpectrumPeak>,
}

fn fft_radix2(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    // Iterative Cooley-Tukey butterflies.
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let angle = -2.0 * PI / len as f64;
        let wlen_re = angle.cos();
        let wlen_im = angle.sin();
        let mut start = 0usize;
        while start < n {
            let mut w_re = 1.0f64;
            let mut w_im = 0.0f64;
            for k in 0..half {
                let u_re = re[start + k];
                let u_im = im[start + k];
                let v_re = re[start + k + half] * w_re - im[start + k + half] * w_im;
                let v_im = re[start + k + half] * w_im + im[start + k + half] * w_re;
                re[start + k] = u_re + v_re;
                im[start + k] = u_im + v_im;
                re[start + k + half] = u_re - v_re;
                im[start + k + half] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
            start += len;
        }
        len <<= 1;
    }
}

fn window_weight(kind: WindowKind, k: usize, n: usize) -> f64 {
    let denom = (n - 1).max(1) as f64;
    let theta = 2.0 * PI * k as f64 / denom;
    match kind {
        WindowKind::Hann => 0.5 * (1.0 - theta.cos()),
        WindowKind::FlatTop => {
            0.215_578_95 - 0.416_631_58 * theta.cos() + 0.277_263_158 * (2.0 * theta).cos()
                - 0.083_578_947 * (3.0 * theta).cos()
                + 0.006_947_368 * (4.0 * theta).cos()
        }
    }
}

fn jitter_cv(dts: &[f64]) -> f64 {
    if dts.len() < 2 {
        return 0.0;
    }
    let mean = dts.iter().sum::<f64>() / dts.len() as f64;
    if mean <= 1e-12 {
        return 0.0;
    }
    let var = dts.iter().map(|&x| (x - mean) * (x - mean)).sum::<f64>() / dts.len() as f64;
    var.sqrt() / mean
}

/// Compute single-sided Radix-2 FFT spectrum over raw samples inside `range`.
/// Uses the largest power-of-two block in `64..=16384`. Returns `None` if fewer
/// than 64 valid samples or zero elapsed time.
pub fn compute_fft(
    series: &Series,
    range: (Instant, Instant),
    window: WindowKind,
) -> Option<Spectrum> {
    let lo = series.points.partition_point(|p| p.hit.time < range.0);
    let hi = series.points.partition_point(|p| p.hit.time <= range.1);
    if hi.saturating_sub(lo) < 64 {
        return None;
    }
    let mut raw = Vec::with_capacity((hi - lo).min(16384));
    for idx in lo..hi {
        let s = series.points[idx];
        if s.value.is_finite() {
            raw.push(s);
        }
    }
    if raw.len() < 64 {
        return None;
    }
    let max_pow2 = (1usize << (usize::BITS - 1 - raw.len().leading_zeros())).min(16384);
    let n = max_pow2.max(64);
    if raw.len() < n {
        return None;
    }
    let slice = &raw[raw.len() - n..];

    // Determine time basis: prefer contiguous device hardware clock if available.
    let dev_ok = slice.iter().all(|s| s.device_us.is_some())
        && slice.windows(2).all(|w| {
            !w[1].gap && w[1].segment == w[0].segment && w[1].device_us > w[0].device_us
        });
    let basis = if dev_ok {
        let mut dts = Vec::with_capacity(n - 1);
        for w in slice.windows(2) {
            let dt = (w[1].device_us.unwrap() - w[0].device_us.unwrap()) as f64 * 1e-6;
            dts.push(dt);
        }
        let span: f64 = dts.iter().sum();
        if span <= 1e-9 {
            return None;
        }
        let fs_hz = (n - 1) as f64 / span;
        TimeBasis::DeviceClock {
            fs_hz,
            jitter_cv: jitter_cv(&dts),
        }
    } else {
        let span = slice[n - 1]
            .hit
            .time
            .saturating_duration_since(slice[0].hit.time)
            .as_secs_f64();
        if span <= 1e-9 {
            return None;
        }
        let mut dts = Vec::with_capacity(n - 1);
        for w in slice.windows(2) {
            dts.push(
                w[1].hit
                    .time
                    .saturating_duration_since(w[0].hit.time)
                    .as_secs_f64(),
            );
        }
        let fs_hz = (n - 1) as f64 / span;
        TimeBasis::HostEstimated {
            fs_hz,
            jitter_cv: jitter_cv(&dts),
        }
    };

    let fs = basis.fs_hz();
    if !fs.is_finite() || fs <= 0.0 {
        return None;
    }

    let mean = slice.iter().map(|s| s.value).sum::<f64>() / n as f64;
    let mut re = Vec::with_capacity(n);
    let mut im = vec![0.0f64; n];
    let mut cg = 0.0f64;
    for (k, s) in slice.iter().enumerate() {
        let w = window_weight(window, k, n);
        cg += w;
        re.push((s.value - mean) * w);
    }
    cg /= n as f64;
    if cg <= 1e-12 {
        return None;
    }

    fft_radix2(&mut re, &mut im);

    let bins = n / 2 + 1;
    let scale = 1.0 / (n as f64 * cg);
    let mut amplitudes = Vec::with_capacity(bins);
    let mut db = Vec::with_capacity(bins);
    for k in 0..bins {
        let mag = re[k].hypot(im[k]) * scale;
        let single = if k == 0 || k == n / 2 {
            mag
        } else {
            2.0 * mag
        };
        amplitudes.push(single);
        db.push(20.0 * single.max(1e-12).log10());
    }

    // Pick Top-3 distinct non-DC local peaks with parabolic log-magnitude refinement.
    let df_hz = fs / n as f64;
    let min_sep = if window == WindowKind::FlatTop { 4 } else { 2 };
    let mut candidates: Vec<usize> = (1..bins.saturating_sub(1))
        .filter(|&k| amplitudes[k] >= amplitudes[k - 1] && amplitudes[k] >= amplitudes[k + 1] && amplitudes[k] > 1e-11)
        .collect();
    candidates.sort_by(|&a, &b| amplitudes[b].total_cmp(&amplitudes[a]));

    let mut peaks = Vec::with_capacity(3);
    let mut chosen: Vec<usize> = Vec::with_capacity(3);
    for k in candidates {
        if chosen.iter().any(|&c| c.abs_diff(k) < min_sep) {
            continue;
        }
        chosen.push(k);
        let a_l = db[k - 1];
        let a_c = db[k];
        let a_r = db[k + 1];
        let denom = a_l - 2.0 * a_c + a_r;
        let delta = if denom.abs() > 1e-12 {
            (0.5 * (a_l - a_r) / denom).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        let freq_hz = ((k as f64) + delta).max(0.0) * df_hz;
        // Compensate Hann scalloping loss (up to -1.42 dB at half-bin) using the
        // exact analytical Hann mainlobe kernel W(δ) = sin(πδ) / (πδ(1 - δ²));
        // Flat-top already has < 0.1% scalloping error.
        let (amp, peak_db) = if window == WindowKind::Hann && delta.abs() > 1e-6 {
            let x = PI * delta;
            let w_hann = x.sin() / (x * (1.0 - delta * delta));
            let compensated = amplitudes[k] / w_hann.clamp(0.8, 1.0);
            (compensated, 20.0 * compensated.max(1e-12).log10())
        } else {
            (amplitudes[k], a_c)
        };
        peaks.push(SpectrumPeak {
            freq_hz,
            amplitude: amp,
            db: peak_db,
        });
        if peaks.len() == 3 {
            break;
        }
    }

    Some(Spectrum {
        n,
        window,
        basis,
        df_hz,
        amplitudes,
        db,
        peaks,
    })
}

/// Whitelisted zero-parser operators for lossless derived & filtered channels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DerivedOp {
    Add,
    Sub,
    Mul,
    Div,
    Abs,
    Diff,
    Median3,
    Median5,
    Ema { alpha: f64 },
    MovingAvg { window: usize },
}

impl DerivedOp {
    pub const NAMES: [&'static str; 10] = [
        "A + B",
        "A - B（差分）",
        "A × B（功率/乘积）",
        "A ÷ B（比值）",
        "|A|（绝对值）",
        "ΔA（一阶差分）",
        "3 点中值滤波",
        "5 点中值滤波",
        "EMA 低通滤波",
        "滑动均值滤波",
    ];

    pub fn is_binary(self) -> bool {
        matches!(self, Self::Add | Self::Sub | Self::Mul | Self::Div)
    }

    pub fn from_index(idx: usize, param: f64) -> Self {
        match idx {
            0 => Self::Add,
            1 => Self::Sub,
            2 => Self::Mul,
            3 => Self::Div,
            4 => Self::Abs,
            5 => Self::Diff,
            6 => Self::Median3,
            7 => Self::Median5,
            8 => Self::Ema {
                alpha: if param.is_finite() {
                    param.clamp(0.01, 0.99)
                } else {
                    0.2
                },
            },
            _ => Self::MovingAvg {
                window: if param.is_finite() {
                    (param.round() as usize).clamp(2, 64)
                } else {
                    8
                },
            },
        }
    }

    pub fn short_tag(self) -> String {
        match self {
            Self::Add => "+".into(),
            Self::Sub => "-".into(),
            Self::Mul => "×".into(),
            Self::Div => "÷".into(),
            Self::Abs => "abs".into(),
            Self::Diff => "Δ".into(),
            Self::Median3 => "中值3".into(),
            Self::Median5 => "中值5".into(),
            Self::Ema { alpha } => format!("EMA{alpha:.2}"),
            Self::MovingAvg { window } => format!("均值{window}"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DerivedSpec {
    pub id: u64,
    pub op: DerivedOp,
    pub src_a: u64,
    pub src_b: Option<u64>,
    pub name: String,
    pub unit: String,
}

impl DerivedSpec {
    pub fn depends_on(&self, channel_id: u64) -> bool {
        self.src_a == channel_id || self.src_b == Some(channel_id)
    }
}

/// Lossless derived/filtered channel running incrementally on the watch worker.
/// Never modifies any source channel's raw samples.
pub struct DerivedChannel {
    pub spec: DerivedSpec,
    pub series: Series,
    median_buf: [f64; 5],
    median_len: usize,
    median_pos: usize,
    ema: Option<f64>,
    ma_buf: VecDeque<f64>,
    prev_val: Option<f64>,
    last_b: Option<Sample>,
}

impl DerivedChannel {
    pub fn new(spec: DerivedSpec, limit: usize) -> Self {
        let series = Series {
            limit,
            ..Default::default()
        };
        Self {
            spec,
            series,
            median_buf: [0.0; 5],
            median_len: 0,
            median_pos: 0,
            ema: None,
            ma_buf: VecDeque::new(),
            prev_val: None,
            last_b: None,
        }
    }

    pub fn set_limit(&mut self, limit: usize) {
        self.series.limit = limit;
    }

    fn reset_filter_state(&mut self) {
        self.median_len = 0;
        self.median_pos = 0;
        self.ema = None;
        self.ma_buf.clear();
        self.prev_val = None;
        self.last_b = None;
    }

    pub fn on_boundary(&mut self, reason: u8) {
        self.reset_filter_state();
        if !self.series.points.is_empty() || reason != crate::numeric::CONNECT {
            self.series.pending |= reason;
        }
    }

    pub fn on_interrupt(&mut self, missed: u64) {
        if missed > 0 {
            self.reset_filter_state();
            self.series.pending |= OVERFLOW;
            self.series.missed += missed;
        }
    }

    fn eval_unary(&mut self, a: Sample) -> Option<f64> {
        if a.gap {
            self.reset_filter_state();
            self.series.pending |= a.reasons;
        }
        let v = a.value;
        if !v.is_finite() {
            return None;
        }
        match self.spec.op {
            DerivedOp::Abs => Some(v.abs()),
            DerivedOp::Diff => {
                let out = self.prev_val.map(|p| v - p);
                self.prev_val = Some(v);
                out
            }
            DerivedOp::Median3 | DerivedOp::Median5 => {
                let cap = if matches!(self.spec.op, DerivedOp::Median3) { 3 } else { 5 };
                self.median_buf[self.median_pos] = v;
                self.median_pos = (self.median_pos + 1) % cap;
                self.median_len = (self.median_len + 1).min(cap);
                let mut tmp = [0.0f64; 5];
                tmp[..self.median_len].copy_from_slice(&self.median_buf[..self.median_len]);
                let slice = &mut tmp[..self.median_len];
                slice.sort_by(|x, y| x.total_cmp(y));
                Some(slice[self.median_len / 2])
            }
            DerivedOp::Ema { alpha } => {
                let next = match self.ema {
                    Some(prev) => alpha * v + (1.0 - alpha) * prev,
                    None => v,
                };
                self.ema = Some(next);
                Some(next)
            }
            DerivedOp::MovingAvg { window } => {
                let w = window.clamp(2, 64);
                self.ma_buf.push_back(v);
                while self.ma_buf.len() > w {
                    self.ma_buf.pop_front();
                }
                // Direct sum over <= 64 samples avoids cumulative IEEE-754 drift after spikes.
                let avg = self.ma_buf.iter().sum::<f64>() / self.ma_buf.len() as f64;
                avg.is_finite().then_some(avg)
            }
            DerivedOp::Add | DerivedOp::Sub | DerivedOp::Mul | DerivedOp::Div => None,
        }
    }

    fn eval_binary(&mut self, a: Sample, b: Sample) -> Option<f64> {
        if a.segment != b.segment {
            return None;
        }
        if a.gap || b.gap {
            self.series.pending |= a.reasons | b.reasons;
        }
        let out = match self.spec.op {
            DerivedOp::Add => a.value + b.value,
            DerivedOp::Sub => a.value - b.value,
            DerivedOp::Mul => a.value * b.value,
            DerivedOp::Div => {
                if b.value.abs() < 1e-12 {
                    self.series.invalid += 1;
                    self.series.pending |= INVALID;
                    return None;
                }
                a.value / b.value
            }
            _ => return None,
        };
        if !out.is_finite() {
            self.series.invalid += 1;
            self.series.pending |= INVALID;
            return None;
        }
        Some(out)
    }

    fn emit(&mut self, anchor: Sample, value: f64) {
        self.series.push(Sample {
            document_end: anchor.document_end,
            split_source: true,
            record: anchor.record,
            value,
            hit: anchor.hit,
            device_us: anchor.device_us,
            len: anchor.len,
            gap: false,
            segment: anchor.segment,
            reasons: 0,
        });
    }

    /// Push a slice of newly appended samples from `src_a` (and optional `src_b`
    /// from the same batch). Binary operators pair by exact `record` first so
    /// multi-field frames align 1:1 without stale cross-frame products.
    pub fn push_batch(&mut self, new_a: &[Sample], new_b: &[Sample]) {
        if !self.spec.op.is_binary() {
            for &a in new_a {
                if let Some(v) = self.eval_unary(a) {
                    self.emit(a, v);
                }
            }
            return;
        }
        let mut bi = 0usize;
        for &a in new_a {
            // Advance `new_b` pointer up to `a.record` so same-frame samples pair 1:1.
            while bi < new_b.len() && new_b[bi].record <= a.record {
                self.last_b = Some(new_b[bi]);
                bi += 1;
            }
            if let Some(b) = self.last_b
                && let Some(v) = self.eval_binary(a, b)
            {
                self.emit(a, v);
            }
        }
        while bi < new_b.len() {
            self.last_b = Some(new_b[bi]);
            bi += 1;
        }
    }

    /// One-shot backfill from existing raw source series when a derived channel
    /// is added mid-session.
    pub fn backfill(&mut self, src_a: &Series, src_b: Option<&Series>) {
        self.reset_filter_state();
        let a_pts = &src_a.points;
        let a_len = a_pts.len();
        let take = self.series.limit.max(1).min(a_len);
        let a_start = a_len - take;

        if !self.spec.op.is_binary() {
            for i in a_start..a_len {
                let a = a_pts[i];
                if let Some(v) = self.eval_unary(a) {
                    self.emit(a, v);
                }
            }
            return;
        }
        let Some(sb) = src_b else {
            return;
        };
        let b_pts = &sb.points;
        let mut bi = if a_start < a_len {
            let first_rec = a_pts[a_start].record;
            b_pts
                .partition_point(|p| p.record < first_rec)
                .saturating_sub(1)
        } else {
            0
        };
        for i in a_start..a_len {
            let a = a_pts[i];
            while bi < b_pts.len() && b_pts[bi].record <= a.record {
                self.last_b = Some(b_pts[bi]);
                bi += 1;
            }
            if let Some(b) = self.last_b
                && let Some(v) = self.eval_binary(a, b)
            {
                self.emit(a, v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::Hit;
    use std::time::Duration;

    fn make_series(vals: &[f64], fs_hz: f64, device_clock: bool) -> (Series, Instant) {
        let mut s = Series::default();
        s.limit = 65536;
        let t0 = Instant::now();
        let dt_us = 1_000_000.0 / fs_hz;
        for (i, &v) in vals.iter().enumerate() {
            let us = (i as f64 * dt_us).round() as u64;
            s.push(Sample {
                document_end: (i as u64 + 1) * 8,
                split_source: false,
                record: i as u64 * 8,
                value: v,
                hit: Hit {
                    time: t0 + Duration::from_micros(us),
                    ms: us / 1000,
                    end: (i as u64 + 1) * 8,
                    tx: false,
                    delta: None,
                    same: false,
                },
                device_us: device_clock.then_some(us),
                len: 4,
                gap: false,
                segment: 1,
                reasons: 0,
            });
        }
        (s, t0)
    }

    #[test]
    fn fft_recovers_frequency_and_amplitude_under_dc_offset_with_hann_and_flattop() {
        // 1000 Hz device clock, 1024 samples: 5.0 V DC + 0.8 V @ 50 Hz + 0.25 V @ 123.5 Hz.
        let fs = 1000.0;
        let n = 1024usize;
        let vals: Vec<f64> = (0..n)
            .map(|k| {
                let t = k as f64 / fs;
                5.0 + 0.8 * (2.0 * PI * 50.0 * t).sin() + 0.25 * (2.0 * PI * 123.5 * t).sin()
            })
            .collect();
        let (s, t0) = make_series(&vals, fs, true);
        let range = (t0, t0 + Duration::from_secs(2));

        let sp_hann = compute_fft(&s, range, WindowKind::Hann).expect("hann spectrum");
        assert_eq!(sp_hann.n, 1024);
        assert!(sp_hann.basis.is_device());
        assert!(sp_hann.peaks.len() >= 2);
        assert!(
            (sp_hann.peaks[0].freq_hz - 50.0).abs() < 0.5,
            "got {:.3} Hz",
            sp_hann.peaks[0].freq_hz
        );
        assert!(
            (sp_hann.peaks[1].freq_hz - 123.5).abs() < 0.5,
            "got {:.3} Hz",
            sp_hann.peaks[1].freq_hz
        );
        // Parabolic log-magnitude vertex reduces off-bin Hann scalloping error to < 2%.
        assert!(
            (sp_hann.peaks[1].amplitude - 0.25).abs() < 0.005,
            "hann interpolated amp got {:.4}",
            sp_hann.peaks[1].amplitude
        );

        let sp_ft = compute_fft(&s, range, WindowKind::FlatTop).expect("flattop spectrum");
        // Flat-top window delivers < 1% amplitude error even for off-bin 123.5 Hz tones.
        assert!(
            (sp_ft.peaks[0].amplitude - 0.8).abs() < 0.01,
            "got {:.4}",
            sp_ft.peaks[0].amplitude
        );
        assert!(
            (sp_ft.peaks[1].amplitude - 0.25).abs() < 0.01,
            "got {:.4}",
            sp_ft.peaks[1].amplitude
        );
    }

    #[test]
    fn interval_ac_rms_is_finite_at_extreme_input_scales() {
        for scale in [1e308, f64::MAX, 1e-300] {
            let (s, t0) = make_series(&[scale, -scale, scale, -scale], 1000., true);
            let m = analyze_interval(&s, (t0, t0 + Duration::from_secs(1))).unwrap();
            assert!((m.ac_rms / scale - 1.).abs() < 1e-12, "{}", m.ac_rms);
        }
    }

    #[test]
    fn interval_metrics_computes_ac_rms_percentiles_frequency_and_step_overshoot() {
        // 1) Sine with large DC offset (100 V DC + 1 V peak @ 25 Hz, fs = 1000 Hz)
        let fs = 1000.0;
        let vals: Vec<f64> = (0..400)
            .map(|k| 100.0 + (2.0 * PI * 25.0 * (k as f64 / fs)).sin())
            .collect();
        let (s, t0) = make_series(&vals, fs, true);
        let m = analyze_interval(&s, (t0, t0 + Duration::from_secs(2))).unwrap();
        assert_eq!(m.count, 400);
        // AC RMS of unit sine is 1/sqrt(2) ≈ 0.7071 despite 100 V DC offset.
        assert!((m.ac_rms - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.01);
        assert!((m.p50 - 100.0).abs() < 0.05);
        assert!(m.p95 > 100.9 && m.p5 < 99.1);
        let hz = m.zero_cross_hz.expect("expected 25 Hz zero-crossing");
        assert!((hz - 25.0).abs() < 0.5, "got {hz}");
        let duty = m.duty_cycle.expect("expected 50% duty");
        assert!((duty - 0.5).abs() < 0.05, "got {duty}");

        // 2) Step response 0 -> 10 with 20% overshoot (peak 12.0)
        let mut step = vec![0.0; 10];
        step.extend_from_slice(&[5.0, 11.0, 12.0, 10.5, 10.1]);
        step.extend(std::iter::repeat_n(10.0, 15));
        let (s2, t1) = make_series(&step, 100.0, true);
        let m2 = analyze_interval(&s2, (t1, t1 + Duration::from_secs(2))).unwrap();
        let os = m2.overshoot_pct.expect("expected overshoot");
        assert!((os - 20.0).abs() < 0.5, "got {os}%");
    }

    #[test]
    fn derived_channels_keep_raw_lossless_handle_div_zero_and_filter_spikes() {
        let (sv, _) = make_series(&[12.0, 12.0, 12.0, 12.0, 12.0], 100.0, true);
        let (si, _) = make_series(&[2.0, 0.0, 3.0, 1.5, 2.5], 100.0, true);

        // Power P = V * I
        let mut power = DerivedChannel::new(
            DerivedSpec {
                id: 100,
                op: DerivedOp::Mul,
                src_a: 1,
                src_b: Some(2),
                name: "V×I".into(),
                unit: "W".into(),
            },
            1024,
        );
        power.backfill(&sv, Some(&si));
        assert_eq!(power.series.points.len(), 5);
        assert!((power.series.points[0].value - 24.0).abs() < 1e-9);
        assert!((power.series.points[2].value - 36.0).abs() < 1e-9);

        // Ratio V / I skips divide-by-zero cleanly and marks invalid counter.
        let mut ratio = DerivedChannel::new(
            DerivedSpec {
                id: 101,
                op: DerivedOp::Div,
                src_a: 1,
                src_b: Some(2),
                name: "V÷I".into(),
                unit: "Ω".into(),
            },
            1024,
        );
        ratio.backfill(&sv, Some(&si));
        assert_eq!(ratio.series.points.len(), 4);
        assert_eq!(ratio.series.invalid, 1);
        assert!(ratio.series.points[1].gap);

        // Median-3 removes single-sample ADC spike without altering raw series.
        let (noisy, _) = make_series(&[1.0, 1.0, 99.0, 1.0, 1.0], 100.0, true);
        let mut med = DerivedChannel::new(
            DerivedSpec {
                id: 102,
                op: DerivedOp::Median3,
                src_a: 3,
                src_b: None,
                name: "ADC · 中值3".into(),
                unit: "V".into(),
            },
            1024,
        );
        med.backfill(&noisy, None);
        assert_eq!(med.series.points.len(), 5);
        assert!(med.series.points.iter().all(|p| (p.value - 1.0).abs() < 1e-9));
        assert!((noisy.points[2].value - 99.0).abs() < 1e-9);

        // MovingAvg has zero cumulative IEEE-754 drift after a 1e12 spike exits the window.
        let (spiked, _) = make_series(&[1e12, 1.0, 1.0, 1.0, 1.0, 1.0], 100.0, true);
        let mut ma = DerivedChannel::new(
            DerivedSpec {
                id: 103,
                op: DerivedOp::MovingAvg { window: 4 },
                src_a: 4,
                src_b: None,
                name: "MA4".into(),
                unit: "V".into(),
            },
            1024,
        );
        ma.backfill(&spiked, None);
        let tail_val = ma.series.points.back().unwrap().value;
        assert!((tail_val - 1.0).abs() < 1e-12, "residual drift: {tail_val}");
    }

    #[test]
    fn interval_frequency_ignores_disconnect_gaps_and_monotonic_ramp_has_no_overshoot() {
        // Two 25 Hz bursts separated by a 2-second disconnect gap (segment 1 -> segment 2).
        let fs = 1000.0;
        let t0 = Instant::now();
        let mut s = Series {
            limit: 65536,
            ..Default::default()
        };
        for seg in 0..2usize {
            if seg == 1 {
                s.pending |= crate::numeric::DISCONNECT;
            }
            let base_us = seg as u64 * 2_500_000;
            for k in 0..200usize {
                let us = base_us + k as u64 * 1000;
                let v = (2.0 * PI * 25.0 * (k as f64 / fs)).sin();
                s.push(Sample {
                    document_end: (seg * 200 + k + 1) as u64 * 4,
                    split_source: false,
                    record: (seg * 200 + k) as u64 * 4,
                    value: v,
                    hit: Hit {
                        time: t0 + Duration::from_micros(us),
                        ms: us / 1000,
                        end: (seg * 200 + k + 1) as u64 * 4,
                        tx: false,
                        delta: None,
                        same: false,
                    },
                    device_us: Some(us),
                    len: 4,
                    gap: false,
                    segment: seg + 1,
                    reasons: 0,
                });
            }
        }
        let m = analyze_interval(&s, (t0, t0 + Duration::from_secs(5))).unwrap();
        let hz = m.zero_cross_hz.expect("expected 25 Hz from contiguous segment");
        assert!((hz - 25.0).abs() < 0.6, "gap corrupted frequency: {hz:.2} Hz");

        // Monotonic step without overshoot must NOT report 0.0% overshoot.
        let mut ramp = vec![0.0; 8];
        ramp.extend_from_slice(&[2.0, 4.0, 6.0, 8.0]);
        ramp.extend(std::iter::repeat_n(10.0, 8));
        let (sr, t1) = make_series(&ramp, 100.0, true);
        let mr = analyze_interval(&sr, (t1, t1 + Duration::from_secs(2))).unwrap();
        assert!(mr.overshoot_pct.is_none());
    }
}

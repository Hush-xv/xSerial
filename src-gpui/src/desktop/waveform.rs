//! Raw channel samples, discontinuity-aware measurement, and per-column
//! min/max extrema preservation, ported from Reasonix-Desktop `waveform.rs`
//! and `frontend/charts/geometry.rs` (`a70b709b`).
//!
//! Raw samples remain in nondecreasing, finite acquisition time. A missing
//! (`None`) or non-finite value breaks the trace into separate runs.
use std::borrow::Cow;
use std::ops::Range;

/// One raw channel observation: `(time, value)`. `None` or non-finite marks a gap.
#[cfg(test)]
pub type Sample = argus_gpui_logic::waveform::Sample;

/// Nearest actual sample inside a continuous run. Ties prefer the earlier
/// time. At equal timestamps the last observation wins, including a gap.
#[cfg(test)]
pub fn nearest(samples: &[Sample], at: f64) -> Option<(f64, f64)> {
    argus_gpui_logic::waveform::nearest(samples, at)
}

/// Raw-sample statistics over an inclusive time interval `[a, b]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measurement {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub valid: usize,
    /// Explicit invalid/missing observations only. Never infers a sampling rate.
    pub missing: usize,
}

/// Inclusive cursor interval, in either drag direction. Never interpolates
/// across missing data. Returns `None` when there are no valid observations.
#[cfg(test)]
pub fn measure(samples: &[Sample], a: f64, b: f64) -> Option<Measurement> {
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let first = samples.partition_point(|p| p.0 < a.min(b));
    let end = samples.partition_point(|p| p.0 <= a.max(b));
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    let mut mean = 0.0;
    let mut valid = 0usize;
    let mut missing = 0usize;
    for &(_, value) in &samples[first..end] {
        if let Some(v) = value.filter(|x| x.is_finite()) {
            min = min.min(v);
            max = max.max(v);
            valid += 1;
            mean += (v - mean) / valid as f64;
        } else {
            missing += 1;
        }
    }
    (valid > 0).then_some(Measurement {
        min,
        max,
        mean,
        valid,
        missing,
    })
}

/// Splits a raw sample sequence into continuous finite runs separated by gaps.
#[cfg(test)]
pub fn split_runs(samples: &[Sample]) -> Vec<Vec<(f64, f64)>> {
    let mut runs = Vec::new();
    let mut current = Vec::new();
    for &(t, v) in samples {
        if t.is_finite()
            && let Some(val) = v.filter(|x| x.is_finite())
        {
            current.push((t, val));
        } else if !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        runs.push(current);
    }
    runs
}

/// Samples touching `[start, end]`, including both outside endpoints of crossing segments.
pub fn visible_samples(run: &[(f64, f64)], (start, end): (f64, f64)) -> Range<usize> {
    let first = run.partition_point(|p| p.0 < start).saturating_sub(1);
    let last = (run.partition_point(|p| p.0 <= end) + 1).min(run.len());
    first..last
}

/// Clips `run` to `time` and reduces dense columns to at most 4 points per pixel
/// column (`first`, chronological `min`/`max`, `last`), preserving every spike
/// and trough while keeping outside edge neighbours in separate buckets.
pub fn reduce_run<'a>(
    run: &'a [(f64, f64)],
    time: (f64, f64),
    origin: f64,
    span: f64,
    pixels: f64,
    parallel: Option<(&rayon::ThreadPool, usize)>,
) -> Cow<'a, [(f64, f64)]> {
    let visible = &run[visible_samples(run, time)];
    if visible.len() <= 4 || !(span > 0. && pixels > 0. && span.is_finite() && pixels.is_finite()) {
        return Cow::Borrowed(visible);
    }
    let scale = pixels / span;
    let col = |t: f64| ((t - origin) * scale).floor();
    let columns = (col(visible.last().unwrap().0.min(time.1))
        - col(visible[0].0.max(time.0))
        + 1.)
        .max(1.);
    if visible.len() as f64 <= 4. * columns {
        return Cow::Borrowed(visible);
    }
    let mut out = Vec::with_capacity(visible.len().min((4. * columns) as usize + 16));
    // The clipped slice contains at most one neighbour on each side.
    // Keep those separate even when rounding puts them in a visible column.
    let i = usize::from(visible[0].0 < time.0);
    let end = visible.len() - usize::from(visible.last().unwrap().0 > time.1);
    out.extend_from_slice(&visible[..i]);
    let samples = &visible[i..end];
    // Split only dense runs, at complete column boundaries. Never split ties
    // or include a clipped neighbour in the extrema of a visible column.
    let jobs = parallel.map_or(1, |(_, limit)| limit.min(samples.len() / 32_768));
    if jobs > 1 && let Some((pool, _)) = parallel {
        let mut others = (1..jobs)
            .map(|_| Vec::with_capacity(out.capacity() / jobs))
            .collect::<Vec<_>>();
        pool.in_place_scope(|scope| {
            let mut right = samples.len();
            for (j, part) in others.iter_mut().enumerate().rev() {
                let mid = samples.len() / jobs * (j + 1);
                let boundary = col(samples[mid].0);
                let left = samples[..right].partition_point(|p| col(p.0) < boundary);
                if left == right {
                    continue;
                }
                let section = &samples[left..right];
                right = left;
                scope.spawn(move |_| reduce_columns(section, col, part));
            }
            reduce_columns(&samples[..right], col, &mut out);
        });
        for part in others {
            out.extend_from_slice(&part);
        }
    } else {
        reduce_columns(samples, col, &mut out);
    }
    out.extend_from_slice(&visible[end..]);
    Cow::Owned(out)
}

fn reduce_columns(
    visible: &[(f64, f64)],
    col: impl Fn(f64) -> f64,
    out: &mut Vec<(f64, f64)>,
) {
    let mut i = 0;
    let end = visible.len();
    while i < end {
        let first = i;
        let column = col(visible[i].0);
        i += 1;
        // Separate the sorted time scan from the value scan. A single endpoint
        // test covers a group, and extrema stay in registers with first-tie wins.
        while i + 16 <= end && col(visible[i + 15].0) == column {
            i += 16;
        }
        while i < end && col(visible[i].0) == column {
            i += 1;
        }
        let (mut low, mut high) = (first, first);
        let (mut min, mut max) = (visible[first].1, visible[first].1);
        for (offset, &(_, value)) in visible[first + 1..i].iter().enumerate() {
            if value < min {
                min = value;
                low = first + 1 + offset;
            }
            if value > max {
                max = value;
                high = first + 1 + offset;
            }
        }
        out.push(visible[first]);
        for idx in [low.min(high), low.max(high)] {
            if idx > first && idx < i - 1 {
                out.push(visible[idx]);
            }
        }
        if i > first + 1 {
            out.push(visible[i - 1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_original_readings_and_discontinuities() {
        let raw = [
            (0., Some(4.)),
            (1., Some(9.)),
            (1., Some(3.)),
            (2., None),
            (3., Some(5.)),
            (4., Some(f64::NAN)),
            (5., Some(7.)),
        ];
        assert_eq!(nearest(&raw, 1.), Some((1., 3.)));
        assert_eq!(nearest(&raw, 0.25), Some((0., 4.)));
        assert_eq!(nearest(&raw, 1.5), None);
        assert_eq!(nearest(&raw, 2.5), None);
        assert_eq!(nearest(&raw, 3.), Some((3., 5.)));
        assert_eq!(nearest(&raw, 5.1), None);
        let m = measure(&raw, 5., 1.).unwrap();
        assert_eq!(m.min, 3.);
        assert_eq!(m.max, 9.);
        assert_eq!(m.valid, 4);
        assert_eq!(m.missing, 2);
        assert!((m.mean - 6.0).abs() < 1e-12);
        assert_eq!(measure(&raw, 2., 2.), None);
        assert_eq!(measure(&raw[4..], 3., 5.).unwrap().missing, 1);
    }

    #[test]
    fn waveform_columns_keep_order_and_extrema() {
        let mut run = vec![(10., 40.); 1000];
        run[260].1 = 99.;
        run[430].1 = 1.;
        run[888].1 = 56.;
        run.push((11., 23.));
        let reduced = reduce_run(&run, (0., 100.), 0., 100., 400., None);
        assert_eq!(
            reduced.as_ref(),
            &[(10., 40.), (10., 99.), (10., 1.), (10., 40.), (11., 23.)]
        );
    }

    #[test]
    fn dense_262k_preserves_adjacent_peaks_and_bounds_vertices() {
        let count = 262_144usize;
        let raw: Vec<Sample> = (0..count)
            .map(|i| {
                let t = i as f64 * 100. / count as f64;
                let v = match i {
                    n if n == count / 2 => None,
                    n if n == count / 4 => Some(97.),
                    n if n == count / 4 + 1 => Some(2.),
                    _ => Some(50. + 20. * (t * 1.5).sin()),
                };
                (t, v)
            })
            .collect();
        let runs = split_runs(&raw);
        assert_eq!(runs.len(), 2);
        let r0 = reduce_run(&runs[0], (0., 100.), 0., 100., 1024., None);
        let r1 = reduce_run(&runs[1], (0., 100.), 0., 100., 1024., None);
        assert!(r0.windows(2).any(|w| w[0].1 == 97. && w[1].1 == 2.));
        assert!(r0.len() + r1.len() <= 4 * (1024 + 4));
    }
}

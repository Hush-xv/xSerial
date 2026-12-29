//! Raw channel samples in nondecreasing, finite acquisition time. A missing
//! value breaks the trace. Display time and viewport eviction never add gaps.
pub type Sample = (f64, Option<f64>);

/// Nearest actual sample inside a continuous run. Ties prefer the earlier
/// time. At equal timestamps the last observation wins, including a gap.
/// A cursor before that timestamp cannot reach the last reading across a
/// missing observation, even when the break has the same timestamp.
pub fn nearest(samples: &[Sample], at: f64) -> Option<(f64, f64)> {
    if !at.is_finite() {
        return None;
    }
    let known = |&(t, v): &Sample| v.filter(|x| x.is_finite()).map(|x| (t, x));
    let split = samples.partition_point(|p| p.0 <= at);
    let a = known(samples.get(split.checked_sub(1)?)?)?;
    if a.0 == at {
        return Some(a);
    }
    let (next, rest) = samples.get(split..)?.split_first()?;
    let b = known(next)?;
    if at - a.0 <= b.0 - at {
        return Some(a);
    }
    // The left sample is already the last of its timestamp. Only follow
    // duplicates for a winning right endpoint, stopping at any gap.
    let mut last = b;
    for sample in rest {
        if sample.0 != b.0 {
            break;
        }
        last = known(sample)?;
    }
    Some(last)
}

#[derive(Debug, PartialEq)]
pub struct Measurement {
    pub min: f64,
    pub max: f64,
    pub valid: usize,
    /// Explicit invalid observations only. No inferred sampling frequency.
    pub missing: usize,
}

/// Inclusive cursor interval, in either drag direction. Never interpolate
/// across missing data. Returns None when there are no valid observations.
pub fn measure(samples: &[Sample], a: f64, b: f64) -> Option<Measurement> {
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    let first = samples.partition_point(|p| p.0 < a.min(b));
    let end = samples.partition_point(|p| p.0 <= a.max(b));
    let mut result = Measurement {
        min: f64::INFINITY,
        max: f64::NEG_INFINITY,
        valid: 0,
        missing: 0,
    };
    for &(_, value) in &samples[first..end] {
        if let Some(v) = value.filter(|x| x.is_finite()) {
            result.min = result.min.min(v);
            result.max = result.max.max(v);
            result.valid += 1;
        } else {
            result.missing += 1;
        }
    }
    (result.valid > 0).then_some(result)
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
        assert_eq!(
            measure(&raw, 5., 1.),
            Some(Measurement {
                min: 3.,
                max: 9.,
                valid: 4,
                missing: 2
            })
        );
        assert_eq!(measure(&raw, 2., 2.), None);
        assert_eq!(measure(&raw[4..], 3., 5.).unwrap().missing, 1);
    }

    #[test]
    fn duplicate_cursor_uses_last_reading_from_either_side() {
        let samples = [
            (0., Some(1.)),
            (2., Some(3.)),
            (2., Some(5.)),
            (2., Some(7.)),
            (4., Some(9.)),
        ];
        for at in [1.5, 2., 2.5, 3.] {
            assert_eq!(nearest(&samples, at), Some((2., 7.)));
        }
        assert_eq!(nearest(&samples, 1.), Some((0., 1.)));
        assert_eq!(nearest(&samples[..4], 1.5), Some((2., 7.)));
        assert_eq!(nearest(&samples[1..4], 2.), Some((2., 7.)));
        assert_eq!(nearest(&samples, -1.), None);
        assert_eq!(nearest(&samples, f64::NAN), None);
        assert_eq!(nearest(&[], 0.), None);
    }

    #[test]
    fn duplicate_cursor_cannot_cross_a_break_to_read_the_last_observation() {
        for gap in [None, Some(f64::NAN), Some(f64::INFINITY)] {
            let samples = [
                (0., Some(1.)),
                (2., Some(3.)),
                (2., gap),
                (2., Some(7.)),
                (4., Some(9.)),
            ];
            assert_eq!(nearest(&samples, 1.5), None);
            assert_eq!(nearest(&samples[..3], 1.5), None);
            assert_eq!(nearest(&samples[..3], 2.), None);
            assert_eq!(nearest(&samples, 2.), Some((2., 7.)));
            assert_eq!(nearest(&samples, 2.5), Some((2., 7.)));
            assert_eq!(
                measure(&samples, 2., 2.),
                Some(Measurement {
                    min: 3.,
                    max: 7.,
                    valid: 2,
                    missing: 1
                })
            );
        }
    }
}

//! Reasonix-Desktop frontend/appearance.rs adapted for xSerial.
//!
//! Range validation, parsing, and Chromium-like stepping for UI scale and font sizes.
use std::ops::RangeInclusive;

/// `uiScale`: percent of the display scale.
pub static SCALE: Setting = Setting {
    range: 80..=150,
    default: 100,
};

/// `body`: base UI font size in pixels before scaling.
pub static UI_BODY: Setting = Setting {
    range: 12..=15,
    default: 13,
};

/// `log`: monospace log font size in pixels before scaling.
pub static LOG_SIZE: Setting = Setting {
    range: 12..=18,
    default: 15,
};

pub struct Setting {
    pub range: RangeInclusive<u32>,
    pub default: u32,
}

fn parse_decimal(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let value: f64 = trimmed.parse().ok()?;
    value.is_finite().then_some(value)
}

impl Setting {
    pub fn contains(&self, value: u8) -> bool {
        self.range.contains(&u32::from(value))
    }

    #[cfg(test)]
    pub fn valid(&self, value: &serde_json::Value) -> Option<u32> {
        let value = value.as_f64()?;
        (value.fract() == 0.
            && value >= f64::from(*self.range.start())
            && value <= f64::from(*self.range.end()))
        .then_some(value as u32)
    }

    /// What typed text commits as: a number is rounded into the range,
    /// anything else gives the default.
    pub fn parse(&self, text: &str) -> u32 {
        match parse_decimal(text) {
            Some(value) => value
                .clamp(f64::from(*self.range.start()), f64::from(*self.range.end()))
                .round() as u32,
            None => self.default,
        }
    }

    /// One step up or down matching Chromium's numeric spin behavior.
    pub fn spin(&self, text: &str, up: bool) -> Option<u32> {
        let (min, max) = (*self.range.start(), *self.range.end());
        let Some(value) = parse_decimal(text) else {
            return Some(min);
        };
        let (low, high) = (f64::from(min), f64::from(max));
        let next = if up {
            if value < low {
                return Some(min);
            }
            if value >= high {
                return None;
            }
            if value.fract() == 0. {
                value + 1.
            } else {
                value.ceil()
            }
        } else {
            if value > high {
                return Some(max);
            }
            if value <= low {
                return None;
            }
            if value.fract() == 0. {
                value - 1.
            } else {
                value.floor()
            }
        };
        Some(next.clamp(low, high) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stored_values_are_integers_in_range() {
        assert_eq!(SCALE.valid(&json!(125)), Some(125));
        assert_eq!(SCALE.valid(&json!(125.0)), Some(125));
        assert_eq!(SCALE.valid(&json!(125.5)), None);
        assert_eq!(SCALE.valid(&json!(999)), None);
        assert_eq!(SCALE.valid(&json!("125")), None);
        assert_eq!(UI_BODY.valid(&json!(13)), Some(13));
        assert_eq!(UI_BODY.valid(&json!(21)), None);
        assert_eq!(LOG_SIZE.valid(&json!(18)), Some(18));
    }

    #[test]
    fn typed_values_round_into_range() {
        assert_eq!(SCALE.parse("125"), 125);
        assert_eq!(SCALE.parse(" 124.6 "), 125);
        assert_eq!(SCALE.parse("10"), 80);
        assert_eq!(SCALE.parse("1e3"), 150);
        assert_eq!(SCALE.parse(""), 100);
        assert_eq!(SCALE.parse("abc"), 100);
        assert_eq!(LOG_SIZE.parse("19.5"), 18);
        assert_eq!(UI_BODY.parse("-4"), 12);
    }

    #[test]
    fn spinning_steps_text_like_chromium() {
        let spin = |text, up| LOG_SIZE.spin(text, up);
        assert_eq!(spin("15", true), Some(16));
        assert_eq!(spin("15", false), Some(14));
        assert_eq!(spin("18", true), None);
        assert_eq!(spin("12", false), None);
        assert_eq!(spin("", true), Some(12));
        assert_eq!(spin("", false), Some(12));
        assert_eq!(spin("25", false), Some(18));
        assert_eq!(spin("25", true), None);
        assert_eq!(spin("5", true), Some(12));
        assert_eq!(spin("5", false), None);
        assert_eq!(spin("-3", true), Some(12));
        assert_eq!(spin("1e1", true), Some(12));
        assert_eq!(spin("12.5", true), Some(13));
        assert_eq!(spin("12.2", true), Some(13));
        assert_eq!(spin("12.5", false), Some(12));
        assert_eq!(spin("12.2", false), Some(12));
        assert_eq!(SCALE.spin("150", true), None);
        assert_eq!(SCALE.spin("abc", false), Some(80));
    }
}

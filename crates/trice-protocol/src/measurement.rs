//! Optional projections. Neither host arrival time nor display precision changes wire values.
use crate::Event;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    Signed(i64),
    Unsigned(u64),
    Float(f64),
}

impl Number {
    pub fn as_f64(self) -> f64 {
        match self {
            Self::Signed(v) => v as f64,
            Self::Unsigned(v) => v as f64,
            Self::Float(v) => v,
        }
    }

    /// Subtract before rounding, e.g. consecutive u64 counters above 2^53.
    pub fn relative_to(self, origin: Self) -> Option<f64> {
        Some(match (self, origin) {
            (Self::Signed(v), Self::Signed(origin)) => (i128::from(v) - i128::from(origin)) as f64,
            (Self::Unsigned(v), Self::Unsigned(origin)) => {
                (i128::from(v) - i128::from(origin)) as f64
            }
            (Self::Float(v), Self::Float(origin)) => v - origin,
            _ => return None,
        })
    }
}

/// One per visible projection, after filtering. Restart at connection boundaries.
#[derive(Default)]
pub struct StampDeltas {
    short: Option<u16>,
    long: Option<u32>,
}

impl StampDeltas {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn observe(&mut self, event: &Event) -> Option<(&'static str, u32)> {
        if event.level == "BUILD" {
            self.reset();
            return None;
        }
        if let Some(ts) = event.extra.get("ts16") {
            let ts = u16::try_from(ts.as_u64()?).ok()?;
            Some(("ts16Delta", ts.wrapping_sub(self.short.replace(ts)?) as u32))
        } else {
            let ts = u32::try_from(event.extra.get("ts32")?.as_u64()?).ok()?;
            Some(("ts32Delta", ts.wrapping_sub(self.long.replace(ts)?)))
        }
    }
}

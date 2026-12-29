//! FLIP reordering (First, Last, Invert, Play): an item laid out at a new
//! place is drawn back where it was and glides to where it now is. Layout and
//! hit testing stay at the new place; only the drawing moves.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a moved item takes to glide into its place.
pub(super) const GLIDE: Duration = Duration::from_millis(220);

#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    started: Instant,
}

impl Glide {
    fn offset(&self, now: Instant) -> f32 {
        let t = now.saturating_duration_since(self.started).as_secs_f32() / GLIDE.as_secs_f32();
        // Exactly where it was at the start and in place at the end: the
        // curve itself lands a hair off either.
        if t <= 0. {
            self.from
        } else if t >= 1. {
            0.
        } else {
            self.from * (1. - super::theme::ease_out(t))
        }
    }
}

/// Items gliding to new places along one axis, by key.
#[derive(Default)]
pub(super) struct Flips {
    glides: RefCell<HashMap<String, Glide>>,
    /// Where each item was last laid out, for `place`.
    places: RefCell<HashMap<String, f32>>,
}

impl Flips {
    /// `key` was laid out `by` further along: it is drawn back where it was
    /// (where an earlier glide had taken it so far) and glides from there.
    pub(super) fn moved(&self, key: &str, by: f32, now: Instant) {
        let mut glides = self.glides.borrow_mut();
        let left = glides.get(key).map_or(0., |glide| glide.offset(now));
        glides.insert(
            key.to_owned(),
            Glide {
                from: left - by,
                started: now,
            },
        );
    }

    /// Notes where `key` is laid out, gliding it from its last place if that differs.
    pub(super) fn place(&self, key: &str, place: f32, now: Instant) {
        let previous = self.places.borrow_mut().insert(key.to_owned(), place);
        if let Some(previous) = previous
            && previous != place
        {
            self.moved(key, place - previous, now);
        }
    }

    /// Notes where `key` is laid out without gliding it there (it is under
    /// the pointer, or motion is reduced).
    pub(super) fn quiet(&self, key: &str, place: f32) {
        self.places.borrow_mut().insert(key.to_owned(), place);
        self.glides.borrow_mut().remove(key);
    }

    /// How far from its layout `key` is drawn now.
    pub(super) fn offset(&self, key: &str, now: Instant) -> f32 {
        self.glides
            .borrow()
            .get(key)
            .map_or(0., |glide| glide.offset(now))
    }

    /// Whether anything still glides; finished glides are dropped.
    pub(super) fn active(&self, now: Instant) -> bool {
        let mut glides = self.glides.borrow_mut();
        glides.retain(|_, glide| now < glide.started + GLIDE);
        !glides.is_empty()
    }

    /// Forgets every place and glide (the items were laid out anew).
    pub(super) fn clear(&self) {
        self.glides.borrow_mut().clear();
        self.places.borrow_mut().clear();
    }
}

// Layout can move on scroll, resize, or zoom without a reorder. Only
// compare positions across a slot change; always remember the latest one.
#[derive(Default)]
pub(super) struct Placement {
    slot: Option<usize>,
    flips: Flips,
}
impl Placement {
    pub(super) fn offset(&mut self, slot: usize, pos: f32, enabled: bool) -> (f32, bool) {
        let now = Instant::now();
        if !enabled {
            self.flips.clear();
        }
        if self.slot.replace(slot) == Some(slot) {
            if self.flips.places.borrow().get("").copied() != Some(pos) {
                self.flips.quiet("", pos)
            }
        } else {
            self.flips.place("", pos, now)
        }
        (self.flips.offset("", now), self.flips.active(now))
    }
}

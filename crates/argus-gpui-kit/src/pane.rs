//! Crossfade a pane and its content over a stable layout.
use crate::{
    foundation as theme,
    motion::{self as shift, LiveMotions},
};
use gpui_kit::*;
use std::cell::{Cell, RefCell};

use std::rc::Rc;
use std::time::Duration;

/// How long the pane takes to go, on `ease_leave`.
pub const LEAVE: Duration = Duration::from_millis(280);

/// Begins gently, so that the second press of a quick double click, which
/// brings the pane back, finds it little changed, and spreads
/// the rest evenly: a large part of the window does not change at once. It
/// ends without a tail too faint to see.
pub fn ease_leave(t: f32) -> f32 {
    theme::bezier(0.5, 0., 0.7, 0.9, t)
}

/// The opacity of one part of the window, set or fading.
struct Fade {
    /// Names its animation (`LiveMotions::start`).
    key: &'static str,
    transform: LiveTransform,
    /// As opaque as `transform` is not: for what shows through this part.
    under: LiveTransform,
}

impl Fade {
    fn new(key: &'static str) -> Self {
        Self {
            key,
            transform: LiveTransform::default(),
            under: LiveTransform::new(faded(0.)),
        }
    }

    fn opacity(&self) -> f32 {
        self.transform.get().opacity
    }

    fn running(&self, motions: &LiveMotions) -> bool {
        motions.elapsed(self.key).is_some()
    }

    /// Draws at `opacity` from now on; a fade under way ends.
    fn set(&self, opacity: f32, motions: &LiveMotions) {
        motions.stop(self.key);
        self.transform.set(faded(opacity));
        self.under.set(faded(1. - opacity));
    }

    /// Fades between the opacities `from` and `to`; `done` runs once after
    /// the last frame.
    fn start(
        &self,
        (from, to): (f32, f32),
        duration: Duration,
        curve: fn(f32) -> f32,
        motions: &LiveMotions,
        done: impl FnOnce(&mut App) + 'static,
    ) {
        let (transform, under) = (self.transform.clone(), self.under.clone());
        motions.start(
            self.key,
            duration,
            move |elapsed| {
                let opacity = if elapsed >= duration {
                    to
                } else {
                    from + (to - from) * curve(elapsed.as_secs_f32() / duration.as_secs_f32())
                };
                transform.set(faded(opacity));
                under.set(faded(1. - opacity));
            },
            done,
        );
    }

    /// `child` at this opacity. At rest it is drawn as it is.
    fn draw(&self, child: impl IntoElement, motions: &LiveMotions) -> AnyElement {
        if self.running(motions) {
            shift::live(
                child,
                self.transform.clone(),
                shift::Anchor::TopLeft,
                Rc::default(),
            )
            .into_any_element()
        } else {
            child.into_any_element()
        }
    }
}

fn faded(opacity: f32) -> LiveTransformValue {
    LiveTransformValue {
        opacity,
        ..LiveTransformValue::default()
    }
}

/// Use distinct motion keys for panes sharing one scheduler.
pub struct PaneTransition<T> {
    duration: fn() -> Duration,
    identity: fn(&T) -> &str,
    pane: Fade,
    content: Fade,
    /// Whether the pane took its place in the page when it was last rendered,
    /// and whether it gave the place up in that render, faded out.
    placed: Cell<bool>,
    gave_way: Cell<bool>,
    /// Whether the pane was last to show. `None` while another page shows:
    /// the pane then comes back with its page rather than fading in.
    shown: Cell<Option<bool>>,
    /// What it last showed, which it keeps showing while it fades out.
    subject: RefCell<Option<T>>,
}
impl<T: Clone> PaneTransition<T> {
    pub fn new(
        pane: &'static str,
        content: &'static str,
        duration: fn() -> Duration,
        identity: fn(&T) -> &str,
    ) -> Self {
        Self {
            duration,
            identity,
            pane: Fade::new(pane),
            content: Fade::new(content),
            placed: Cell::new(false),
            gave_way: Cell::new(false),
            shown: Cell::new(None),
            subject: RefCell::default(),
        }
    }
    /// The opacity of what the pane shows, for overlays.
    pub fn opacity(&self) -> f32 {
        self.pane.opacity() * self.content.opacity()
    }

    /// The pane's own opacity.
    pub fn pane_opacity(&self) -> f32 {
        self.pane.opacity()
    }

    pub fn subject(&self) -> Option<T> {
        self.subject.borrow().clone()
    }

    /// Whether the pane takes its place in the page (`show`).
    pub fn placed(&self) -> bool {
        self.placed.get()
    }

    /// Whether the render under way is the one that takes the pane out of the
    /// page once it has faded out: the list's columns then ease into its room.
    pub fn gave_way(&self) -> bool {
        self.gave_way.get()
    }

    /// Whether the pane is fading in or out, with the list under it.
    pub fn crossing(&self, motions: &LiveMotions) -> bool {
        self.pane.running(motions)
    }

    /// Whether the list ends at the pane rather than at the card's edge.
    pub fn beside(&self, motions: &LiveMotions) -> bool {
        self.placed() && !self.crossing(motions)
    }

    /// The opacity of what lies under the pane.
    pub fn under(&self) -> LiveTransform {
        self.pane.under.clone()
    }

    /// Another page shows.
    pub fn leave(&self, motions: &LiveMotions) {
        if self.shown.take().is_some() {
            self.pane.set(1., motions);
            self.content.set(1., motions);
            self.placed.set(false);
            self.gave_way.set(false);
            self.subject.take();
        }
    }

    /// Shows or hides the pane, fading it when that changed and `animate`
    /// allows. Returns whether it takes its place in the page, which it gives
    /// up once it has faded out; `done` renders the page after either fade,
    /// with the list no longer under the pane.
    pub fn show(
        &self,
        shown: bool,
        animate: bool,
        motions: &LiveMotions,
        done: impl FnOnce(&mut App) + 'static,
    ) -> bool {
        let before = self.shown.replace(Some(shown));
        let to = f32::from(shown);
        if !animate || before.is_none() {
            self.pane.set(to, motions);
        } else if before != Some(shown) {
            let from = self.pane.opacity();
            if from <= 0. {
                // A pane that was gone brings its content along.
                self.content.set(1., motions);
                self.subject.take();
            }
            let (duration, curve): (_, fn(f32) -> f32) = if shown {
                ((self.duration)(), theme::ease_enter)
            } else {
                (LEAVE, ease_leave)
            };
            // Turned back halfway, it has only that far to go.
            let duration = duration.mul_f32((to - from).abs());
            self.pane.start((from, to), duration, curve, motions, done);
        }
        let placed = shown || self.pane.opacity() > 0.;
        let before = self.placed.replace(placed);
        self.gave_way.set(animate && before && !placed);
        placed
    }

    /// The pane shows `subject`, which fades in when it is another one;
    /// `done` renders the pane after that.
    pub fn show_subject(
        &self,
        subject: T,
        animate: bool,
        motions: &LiveMotions,
        done: impl FnOnce(&mut App) + 'static,
    ) {
        let before = self.subject.replace(Some(subject));
        let subject = self.subject.borrow();
        let same = before.as_ref().map(self.identity) == subject.as_ref().map(self.identity);
        if !animate || before.is_none() {
            self.content.set(1., motions);
        } else if !same {
            // Rows selected in quick succession: the fade goes on from where
            // it is, so that the pane does not blink at each of them.
            let from = if self.content.running(motions) {
                self.content.opacity()
            } else {
                0.
            };
            self.content.start(
                (from, 1.),
                (self.duration)(),
                theme::ease_enter,
                motions,
                done,
            );
        }
    }

    pub fn draw_pane(&self, pane: impl IntoElement, motions: &LiveMotions) -> AnyElement {
        self.pane.draw(pane, motions)
    }

    /// A part of the list that lies under the pane while it fades.
    pub fn draw_under(&self, part: impl IntoElement) -> AnyElement {
        shift::live(part, self.under(), shift::Anchor::TopLeft, Rc::default()).into_any_element()
    }

    pub fn draw_content(&self, content: impl IntoElement, motions: &LiveMotions) -> AnyElement {
        self.content.draw(content, motions)
    }
}

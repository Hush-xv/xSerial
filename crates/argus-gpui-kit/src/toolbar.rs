//! Adaptive toolbar with progressive compaction and per-layout width memory.
use gpui_kit::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
pub const OWN_ROW: u8 = 3;
/// The host assigns meaning to the two intermediate levels.
#[derive(Default)]
pub struct ToolbarFit {
    /// Cache identity supplied by the host.
    key: String,
    level: u8,
    need: [Pixels; 4],
    /// The level the bar was last drawn at: its regions measure that one.
    drawn: Option<u8>,
    /// What the other keys' levels needed, kept for when they come back: a
    /// page seen before draws at its level from its first frame.
    learned: HashMap<String, [Pixels; 4]>,
}
pub type Regions = Rc<RefCell<[Bounds<Pixels>; 3]>>;
pub struct ToolbarLayout<'a> {
    pub key: String,
    pub room: Pixels,
    pub regions: [Bounds<Pixels>; 3],
    pub inset: Pixels,
    pub settling: &'a Cell<bool>,
}
impl ToolbarFit {
    pub fn level(&self) -> u8 {
        self.level
    }
    /// Record which layout the next bounds belong to.
    pub fn mark_drawn(&mut self) -> u8 {
        self.drawn = Some(self.level);
        self.level
    }
    /// Returns the level and whether its next frame must be measured.
    pub fn fit(&mut self, layout: ToolbarLayout<'_>, draws: impl Fn(u8) -> bool) -> (u8, bool) {
        let ToolbarLayout {
            key,
            room,
            regions,
            inset,
            settling,
        } = layout;
        let state = self;
        if state.key != key {
            let mut learned = std::mem::take(&mut state.learned);
            let previous = std::mem::take(&mut state.key);
            if !previous.is_empty() {
                learned.insert(previous, state.need);
            }
            let need = learned.get(&key).copied().unwrap_or_default();
            // The first level this room does not rule out (an unknown need fits).
            let mut level = 0;
            while level < OWN_ROW
                && need[level as usize] > px(0.)
                && room + px(0.5) < need[level as usize]
            {
                level += 1;
            }
            *state = ToolbarFit {
                key,
                level,
                need,
                drawn: None,
                learned,
            };
            settling.set(true);
        }
        let before = state.level;
        while state.level > 0 && room + px(0.5) >= state.need[state.level as usize - 1] {
            state.level -= 1;
        }
        // The regions measure the level last drawn: once the current one is
        // drawn, see whether it fits.
        if state.drawn == Some(state.level)
            && regions[0].size.width > px(0.)
            && regions[1].size.width > px(0.)
        {
            let overflow = trailing_overflow(regions[0], regions[1], inset);
            if overflow > px(0.5) && state.level < OWN_ROW {
                let need = room + overflow;
                let mut level = state.level;
                state.need[level as usize] = need;
                level += 1;
                // A level that would draw the same bar needs the same room.
                while level < OWN_ROW && !draws(level) {
                    state.need[level as usize] = need;
                    level += 1;
                }
                state.level = level;
            } else {
                settling.set(false);
            }
        }
        let level = state.level;
        (level, level != before)
    }
}
/// How far the page bar's end controls `trailing` reach past the bar's end
/// inset: past its right edge, or its left edge in a right-to-left
/// interface, where they end the row on the left.
fn trailing_overflow(trailing: Bounds<Pixels>, bar: Bounds<Pixels>, inset: Pixels) -> Pixels {
    if gpui_kit::gpui::is_right_to_left_interface() {
        bar.left() + inset - trailing.left()
    } else {
        trailing.right() - (bar.right() - inset)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Trailing,
    Bar,
    Stretch,
}
pub struct ToolbarProbe {
    pub regions: Regions,
    pub settling: Rc<Cell<bool>>,
    pub level: u8,
    pub inset: Pixels,
    pub changed: fn(Bounds<Pixels>, Bounds<Pixels>, f32) -> bool,
}
impl ToolbarProbe {
    pub fn track<H: 'static>(
        self,
        region: Region,
        owner: WeakEntity<H>,
        measure: fn(&H, &mut Window, &mut Context<H>) -> u8,
    ) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
        let index = region as usize;
        let Self {
            regions,
            settling,
            level,
            inset,
            changed,
        } = self;
        move |bounds, window, cx| {
            let scale = window.scale_factor();
            if !changed(regions.borrow()[index], bounds, scale) {
                return;
            }
            regions.borrow_mut()[index] = bounds;
            if region == Region::Stretch {
                return;
            }
            if settling.get() && level < OWN_ROW {
                let [trailing, bar, _] = *regions.borrow();
                if trailing.size.width > px(0.)
                    && bar.size.width > px(0.)
                    && trailing_overflow(trailing, bar, inset) > px(0.5)
                {
                    window.defer_presentation_until_layout();
                }
            }
            let owner = owner.clone();
            window.defer(cx, move |window, cx| {
                let _ = owner.update(cx, |this, cx| {
                    measure(this, window, cx);
                });
            });
        }
    }
}

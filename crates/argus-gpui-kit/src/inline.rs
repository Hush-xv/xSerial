//! Text with elements set in its lines, as the interface's inline boxes: the
//! panel button in the overview tip and keycaps inside sentences.
//!
//! GPUI text has no inline boxes. An invisible word as wide as an element and
//! its margins holds the element's place, so the element moves to the next
//! line whole, at the same break opportunities as an inline box between
//! spaces, and is drawn over the word wherever the text put it.
use gpui_kit::*;
use std::ops::Range;
use std::{cell::RefCell, collections::HashMap};

/// How an element sits on the line it was laid out in.
#[derive(Clone, Copy)]
pub enum Align {
    /// Centred in its line; lines are at least as tall as the element.
    Middle,
    /// Its baseline, `baseline` below its top, sits `drop` below the text's
    /// (`vertical-align: -drop`). A CSS line box grows to hold an element
    /// reaching below it; GPUI lines are all equally tall, so the text keeps
    /// that room below its last line, and on an earlier line the element
    /// stays inside its own.
    Baseline { baseline: Pixels, drop: Pixels },
}

pub struct Part {
    marker: char,
    element: AnyElement,
    margin: Pixels,
    align: Align,
}

/// `element` in place of `marker`, with `margin` on either side.
pub fn part(marker: char, element: impl IntoElement, margin: Pixels, align: Align) -> Part {
    Part {
        marker,
        element: element.into_any_element(),
        margin,
        align,
    }
}

/// `text` in the inherited text style, each part's marker replaced by its element.
pub fn inline_text(text: impl Into<SharedString>, parts: Vec<Part>) -> InlineText {
    InlineText {
        text: text.into(),
        parts,
        body: None,
        layout: TextLayout::default(),
        slots: Vec::new(),
    }
}

pub struct InlineText {
    text: SharedString,
    parts: Vec<Part>,
    body: Option<AnyElement>,
    layout: TextLayout,
    /// Where each part's word lies in the laid out text, and the part's size.
    slots: Vec<(Range<usize>, Size<Pixels>)>,
}

impl Element for InlineText {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let font = style.font();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let mut line_height = window.pixel_snap(
            style
                .line_height
                .to_pixels(font_size.into(), window.rem_size()),
        );
        let sizes: Vec<Size<Pixels>> = self
            .parts
            .iter_mut()
            .map(|part| {
                part.element
                    .layout_as_root(AvailableSpace::min_size(), window, cx)
            })
            .collect();
        for (part, size) in self.parts.iter().zip(&sizes) {
            if matches!(part.align, Align::Middle) {
                line_height = line_height.max(window.pixel_snap(size.height));
            }
        }
        // The text with a word in place of each marker.
        let mut text = String::with_capacity(self.text.len());
        let mut slots = vec![None; self.parts.len()];
        for c in self.text.chars() {
            match self
                .parts
                .iter()
                .enumerate()
                .position(|(index, part)| part.marker == c && slots[index].is_none())
            {
                Some(index) => {
                    let width = sizes[index].width + self.parts[index].margin * 2.;
                    let word = room_word(width, font_size, &font, window);
                    slots[index] = Some(text.len()..text.len() + word.len());
                    text.push_str(&word);
                }
                None => text.push(c),
            }
        }
        // Parts whose marker the text lacks are not drawn.
        let text = SharedString::from(text);
        // Room below the last line for an element reaching below it.
        let mut overhang = px(0.);
        if slots.iter().enumerate().any(|(index, slot)| {
            slot.is_some() && matches!(self.parts[index].align, Align::Baseline { .. })
        }) {
            let shaped = window.text_system().shape_line(
                text.clone(),
                font_size,
                &[style.to_run(text.len())],
                None,
            );
            let text_baseline = (line_height - shaped.ascent - shaped.descent) / 2. + shaped.ascent;
            for (index, slot) in slots.iter().enumerate() {
                if slot.is_some()
                    && let Align::Baseline { baseline, drop } = self.parts[index].align
                {
                    overhang = overhang
                        .max(text_baseline + drop - baseline + sizes[index].height - line_height);
                }
            }
        }
        let highlights: Vec<(Range<usize>, HighlightStyle)> = slots
            .iter()
            .flatten()
            .cloned()
            .map(|range| {
                (
                    range,
                    HighlightStyle {
                        fade_out: Some(1.),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let sentence = StyledText::new(text).with_highlights(highlights);
        self.layout = sentence.layout().clone();
        self.slots = slots
            .into_iter()
            .zip(sizes)
            .map(|(slot, size)| (slot.unwrap_or(0..0), size))
            .collect();
        let mut body = div()
            .line_height(line_height)
            .pb(overhang)
            .child(sentence)
            .into_any_element();
        let id = body.request_layout(window, cx);
        self.body = Some(body);
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let Some(body) = self.body.as_mut() else {
            return;
        };
        // The sentence holds a placeholder word for each part, which
        // assistive technology must not read: it gets the text instead.
        window.with_a11y_text_hidden(true, |window| body.prepaint(window, cx));
        if !window.is_a11y_active() {
            for index in 0..self.parts.len() {
                self.prepaint_part(index, window, cx);
            }
            return;
        }
        // In the text's order: what comes before each part, then the part,
        // which reports its own text. Markers go to parts as they do when
        // the sentence is laid out.
        let mut taken = vec![false; self.parts.len()];
        let mut segment = String::new();
        for c in self.text.clone().chars() {
            match (0..self.parts.len())
                .find(|&index| self.parts[index].marker == c && !taken[index])
            {
                Some(index) => {
                    taken[index] = true;
                    window.report_a11y_text(&segment, bounds);
                    segment.clear();
                    self.prepaint_part(index, window, cx);
                }
                None => segment.push(c),
            }
        }
        window.report_a11y_text(&segment, bounds);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(body) = self.body.as_mut() {
            body.paint(window, cx);
        }
        for (part, (range, _)) in self.parts.iter_mut().zip(&self.slots) {
            if !range.is_empty() {
                part.element.paint(window, cx);
            }
        }
    }
}

impl InlineText {
    /// Prepaints part `index` over its word, if the text has its marker.
    fn prepaint_part(&mut self, index: usize, window: &mut Window, cx: &mut App) {
        let (range, size) = &self.slots[index];
        if range.is_empty() {
            return;
        }
        let layout = &self.layout;
        let line_height = layout.line_height();
        let last = layout.position_for_index(layout.len());
        let right_to_left = gpui::is_right_to_left_paragraph(&self.text);
        // Left to right, the word's end lies on the line holding the word,
        // even where a line starts after it. Right to left, the word's first
        // letter is its left edge: the word is Latin.
        let (Some(at), Some(line)) = (
            layout.position_for_index(if right_to_left {
                range.start
            } else {
                range.end
            }),
            layout.line_layout_for_index(range.start),
        ) else {
            return;
        };
        let part = &mut self.parts[index];
        let line = &line.unwrapped_layout;
        // In right-to-left text the glyph after the word sits left of it:
        // the word is about as wide as it was made to be.
        let room = if right_to_left {
            size.width + part.margin * 2.
        } else {
            line.x_for_index(range.end) - line.x_for_index(range.start)
        };
        let top = match part.align {
            Align::Middle => at.y + (line_height - size.height) / 2.,
            Align::Baseline { baseline, drop } => {
                let text_baseline =
                    at.y + (line_height - line.ascent - line.descent) / 2. + line.ascent;
                let top = text_baseline + drop - baseline;
                if last.is_some_and(|last| last.y > at.y) {
                    top.min(at.y + line_height - size.height)
                } else {
                    top
                }
            }
        };
        let middle = if right_to_left {
            at.x + room / 2.
        } else {
            at.x - room / 2.
        };
        let left = middle - size.width / 2.;
        part.element
            .prepaint_at(window.pixel_snap_point(point(left, top)), window, cx);
    }
}

const MAX_ROOM_WORDS: usize = 256;

/// Builds a Latin placeholder word close to `width` using measured glyph `advances`.
fn choose_room_word(width: f32, advances: &[(char, f32)]) -> String {
    if !width.is_finite() || width <= 0. || advances.is_empty() {
        return String::new();
    }
    // The widest letter repeated takes the bulk of a wide element; a few
    // letters of the others make up the rest.
    let (widest, widest_width) = advances.iter().copied().fold((' ', 0.), |best, letter| {
        if letter.1.is_finite() && letter.1 > best.1 {
            letter
        } else {
            best
        }
    });
    if widest_width <= 0. {
        return String::new();
    }
    let bulk = ((width - 2. * widest_width) / widest_width).floor().max(0.) as usize;
    let target = width - bulk as f32 * widest_width;
    let mut best_error = f32::INFINITY;
    let mut best_chars = [' '; 4];
    let mut best_len = 0usize;
    let mut consider = |letters: &[usize]| {
        let total: f32 = letters.iter().map(|&i| advances[i].1).sum();
        let error = (total - target).abs();
        if error + 0.01 < best_error {
            best_error = error;
            best_len = letters.len();
            for (slot, &i) in best_chars.iter_mut().zip(letters) {
                *slot = advances[i].0;
            }
        }
    };
    let count = advances.len();
    for a in 0..count {
        consider(&[a]);
        for b in a..count {
            consider(&[a, b]);
            for c in b..count {
                consider(&[a, b, c]);
                for d in c..count {
                    consider(&[a, b, c, d]);
                }
            }
        }
    }
    let mut word = String::with_capacity(bulk + best_len);
    word.extend(std::iter::repeat_n(widest, bulk));
    word.extend(best_chars[..best_len].iter().copied());
    word
}

/// A word of Latin letters about `width` wide in `font` at `size`: a line
/// never breaks inside it, as it never does inside an inline box.
fn room_word(width: Pixels, size: Pixels, font: &Font, window: &Window) -> String {
    thread_local! {
        static WORDS: RefCell<HashMap<(Font, u32, u32), String>> = RefCell::default();
    }
    let key = (
        font.clone(),
        f32::from(width).to_bits(),
        f32::from(size).to_bits(),
    );
    if let Some(word) = WORDS.with_borrow(|words| words.get(&key).cloned()) {
        return word;
    }
    // Letters of many widths, so that a few of them add up close to any width.
    const LETTERS: &str = "MWmwHNnhoeuaszrtfjil";
    let advances: Vec<(char, f32)> = LETTERS
        .chars()
        .map(|c| {
            let run = TextRun {
                len: c.len_utf8(),
                font: font.clone(),
                color: Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let width = window
                .text_system()
                .layout_line(c.to_string(), size, &[run], None)
                .width;
            (c, f32::from(width))
        })
        .collect();
    let word = choose_room_word(f32::from(width), &advances);
    WORDS.with_borrow_mut(|words| {
        if words.len() >= MAX_ROOM_WORDS {
            words.clear();
        }
        words.insert(key, word.clone());
    });
    word
}

#[cfg(test)]
mod tests {
    use super::choose_room_word;

    const SAMPLE_ADVANCES: &[(char, f32)] = &[
        ('M', 12.0),
        ('W', 11.0),
        ('n', 7.5),
        ('e', 6.5),
        ('r', 4.5),
        ('i', 3.0),
    ];

    fn measured_width(word: &str) -> f32 {
        word.chars()
            .map(|c| {
                SAMPLE_ADVANCES
                    .iter()
                    .find_map(|&(ch, w)| (ch == c).then_some(w))
                    .unwrap_or(0.0)
            })
            .sum()
    }

    #[test]
    fn choose_room_word_handles_non_positive_and_zero_width_glyphs_safely() {
        assert_eq!(choose_room_word(0.0, SAMPLE_ADVANCES), "");
        assert_eq!(choose_room_word(-10.0, SAMPLE_ADVANCES), "");
        assert_eq!(choose_room_word(f32::NAN, SAMPLE_ADVANCES), "");
        assert_eq!(choose_room_word(f32::INFINITY, SAMPLE_ADVANCES), "");
        assert_eq!(choose_room_word(40.0, &[]), "");
        assert_eq!(choose_room_word(40.0, &[('M', 0.0), ('i', 0.0)]), "");
    }

    #[test]
    fn choose_room_word_approximates_narrow_and_wide_targets() {
        for target in [6.5_f32, 15.0, 23.0, 64.0, 128.5] {
            let word = choose_room_word(target, SAMPLE_ADVANCES);
            assert!(!word.is_empty(), "target {target}");
            let got = measured_width(&word);
            assert!(
                (got - target).abs() <= 1.5,
                "target {target}: word {word:?} measured {got}"
            );
        }
    }
}

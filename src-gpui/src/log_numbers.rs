//! Share GPUI measurement across short telemetry rows whose digits change,
//! and fast-path printable ASCII monospace rows without per-row DirectWrite or Taffy subtrees.
use super::*;
use gpui_kit::gpui::*;
use std::cell::RefCell;

pub(crate) type Marks = Vec<(std::ops::Range<usize>, HighlightStyle)>;

const ASCII_95: &str = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";

#[derive(Clone)]
pub(crate) enum AsciiLines {
    Single(std::ops::Range<usize>),
    Multi(Vec<std::ops::Range<usize>>),
}

impl AsciiLines {
    pub(crate) fn as_slice(&self) -> &[std::ops::Range<usize>] {
        match self {
            Self::Single(r) => std::slice::from_ref(r),
            Self::Multi(v) => v.as_slice(),
        }
    }
    pub(crate) fn len(&self) -> usize {
        self.as_slice().len()
    }
}

#[derive(Clone)]
pub(crate) struct AsciiMono {
    pub(crate) line: Arc<LineLayout>,
    pub(crate) cell_w: f32,
}

#[derive(Clone, PartialEq, Eq)]
struct MonoKey {
    family: SharedString,
    size_bits: u32,
    rem_bits: u32,
    scale_bits: u32,
    weight: FontWeight,
    style: FontStyle,
}

thread_local! {
    static MONO_CACHE: RefCell<Vec<(MonoKey, Option<AsciiMono>)>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn can_fast_ascii(text: &str, marks: &Marks) -> bool {
    text.len() <= 256
        && text.bytes().all(|b| (0x20..=0x7E).contains(&b))
        && marks.iter().all(|(_, m)| {
            m.underline.is_none()
                && m.strikethrough.is_none()
                && m.font_weight.is_none()
                && m.font_style.is_none()
        })
}

pub(crate) fn wrap_ascii_ranges(text: &str, cols: usize) -> AsciiLines {
    let cols = cols.max(1);
    if text.len() <= cols {
        return AsciiLines::Single(0..text.len());
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len().div_ceil(cols));
    let mut start = 0usize;
    while start < bytes.len() {
        let rem = bytes.len() - start;
        if rem <= cols {
            out.push(start..bytes.len());
            break;
        }
        let limit = start + cols;
        let end = bytes[start..limit]
            .iter()
            .rposition(|&b| b == b' ')
            .filter(|&sp| sp > 0)
            .map_or(limit, |sp| start + sp + 1);
        out.push(start..end);
        start = end;
    }
    AsciiLines::Multi(out)
}

pub(crate) fn ascii_mono(w: &Window, style: &TextStyle) -> Option<AsciiMono> {
    if w.is_a11y_active()
        || w.audits_text()
        || is_right_to_left_interface()
        || style.underline.is_some()
        || style.strikethrough.is_some()
        || style.background_color.is_some()
    {
        return None;
    }
    let size = style.font_size.to_pixels(w.rem_size());
    let key = MonoKey {
        family: style.font_family.clone(),
        size_bits: f32::from(size).to_bits(),
        rem_bits: f32::from(w.rem_size()).to_bits(),
        scale_bits: w.scale_factor().to_bits(),
        weight: style.font_weight,
        style: style.font_style,
    };
    if let Some(hit) = MONO_CACHE.with_borrow(|cache| {
        cache
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    }) {
        return hit;
    }
    let line = w
        .text_system()
        .layout_line(ASCII_95, size, &[style.to_run(ASCII_95.len())], None);
    let computed = (|| {
        let [run] = line.runs.as_slice() else {
            return None;
        };
        if run.glyphs.len() != ASCII_95.len() {
            return None;
        }
        let cell_w = f32::from(line.width) / ASCII_95.len() as f32;
        if cell_w <= 0. {
            return None;
        }
        if run.glyphs.iter().enumerate().any(|(i, g)| {
            g.index != i
                || g.is_emoji
                || g.position.y != px(0.)
                || (f32::from(g.position.x) - cell_w * i as f32).abs() > 0.05
        }) {
            return None;
        }
        Some(AsciiMono { line, cell_w })
    })();
    MONO_CACHE.with_borrow_mut(|cache| {
        if cache.len() >= 4 {
            cache.remove(0);
        }
        cache.push((key, computed.clone()));
    });
    computed
}

pub(crate) fn paint_fast_ascii_lines(
    mono: &AsciiMono,
    text: &str,
    lines: &[std::ops::Range<usize>],
    marks: &Marks,
    origin: Point<Pixels>,
    row_h: Pixels,
    max_width: Pixels,
    style: &TextStyle,
    w: &mut Window,
    cx: &mut App,
) {
    if lines.len() <= 1 {
        let slice = lines
            .first()
            .map_or(text, |r| &text[r.clone()]);
        paint_fast_ascii(mono, slice, marks, origin, row_h, max_width, style, w, cx);
        return;
    }
    let mut sub_marks = Vec::new();
    for (idx, range) in lines.iter().enumerate() {
        sub_marks.clear();
        for (m_range, m_style) in marks {
            if m_range.end <= range.start || m_range.start >= range.end {
                continue;
            }
            let lo = m_range.start.max(range.start) - range.start;
            let hi = m_range.end.min(range.end) - range.start;
            if hi > lo {
                sub_marks.push((lo..hi, *m_style));
            }
        }
        let line_origin = origin + point(px(0.), row_h * idx as f32);
        paint_fast_ascii(
            mono,
            &text[range.clone()],
            &sub_marks,
            line_origin,
            row_h,
            max_width,
            style,
            w,
            cx,
        );
    }
}

pub(crate) fn paint_fast_ascii(
    mono: &AsciiMono,
    text: &str,
    marks: &Marks,
    origin: Point<Pixels>,
    height: Pixels,
    max_width: Pixels,
    style: &TextStyle,
    w: &mut Window,
    cx: &mut App,
) {
    for (range, mark) in marks {
        if let Some(bg) = mark.background_color {
            let lo = range.start.min(text.len());
            let hi = range.end.min(text.len());
            if hi > lo {
                let quad_bounds = Bounds::new(
                    origin + point(px(lo as f32 * mono.cell_w), px(0.)),
                    size(px((hi - lo) as f32 * mono.cell_w), height),
                );
                w.paint_quad(fill(quad_bounds, bg));
            }
        }
    }
    if text.is_empty() {
        return;
    }
    let base = &mono.line;
    let table = &base.runs[0];
    let glyphs = text
        .bytes()
        .enumerate()
        .map(|(i, b)| {
            let idx = (b - 0x20) as usize;
            let mut g = table.glyphs[idx].clone();
            g.index = i;
            g.position = point(px(i as f32 * mono.cell_w), px(0.));
            g
        })
        .collect();
    let rendered = LineLayout {
        font_size: base.font_size,
        width: px(text.len() as f32 * mono.cell_w),
        ascent: base.ascent,
        descent: base.descent,
        len: text.len(),
        runs: vec![ShapedRun {
            font_id: table.font_id,
            glyphs,
        }],
    };
    let mut colors = Vec::with_capacity(marks.len() * 2 + 1);
    let mut start = 0usize;
    for (range, mark) in marks {
        let lo = range.start.clamp(start, text.len());
        let hi = range.end.clamp(lo, text.len());
        if lo > start {
            colors.push(DecorationRun {
                len: (lo - start) as u32,
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        if hi > lo {
            colors.push(DecorationRun {
                len: (hi - lo) as u32,
                color: mark.color.unwrap_or(style.color),
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        start = hi;
    }
    if start < text.len() {
        colors.push(DecorationRun {
            len: (text.len() - start) as u32,
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    let _ = rendered.paint(
        origin,
        height,
        TextAlign::Left,
        Some(max_width),
        &colors,
        w,
        cx,
    );
}

pub(super) fn row_text(
    text: SharedString,
    marks: Marks,
    numeric: bool,
) -> (AnyElement, Rc<RefCell<TextLayout>>) {
    let plain = numeric
        && text.len() <= 256
        && text.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        && text.bytes().any(|b| b.is_ascii_digit())
        && marks.iter().all(|(_, m)| {
            *m == HighlightStyle {
                color: m.color,
                ..Default::default()
            }
        });
    if !plain {
        let el = StyledText::new(text).with_highlights(marks);
        let layout = Rc::new(RefCell::new(el.layout().clone()));
        return (el.into_any_element(), layout);
    }
    let hit = Rc::new(RefCell::new(TextLayout::default()));
    (
        Numbers {
            text,
            marks,
            hit: hit.clone(),
        }
        .into_any_element(),
        hit,
    )
}

struct Numbers {
    text: SharedString,
    marks: Marks,
    hit: Rc<RefCell<TextLayout>>,
}

fn digits(w: &Window, style: &TextStyle) -> Option<Arc<LineLayout>> {
    if w.is_a11y_active()
        || w.audits_text()
        || is_right_to_left_interface()
        || !matches!(style.font_family.as_ref(), "Cascadia Mono" | "Consolas")
        || style.underline.is_some()
        || style.strikethrough.is_some()
        || style.background_color.is_some()
    {
        return None;
    }
    let size = style.font_size.to_pixels(w.rem_size());
    let line = w
        .text_system()
        .layout_line("0123456789", size, &[style.to_run(10)], None);
    let [run] = line.runs.as_slice() else {
        return None;
    };
    if run.glyphs.len() != 10
        || run.glyphs.iter().enumerate().any(|(i, g)| {
            g.index != i
                || g.is_emoji
                || g.position.y != px(0.)
                || (f32::from(g.position.x) - f32::from(line.width) * i as f32 / 10.).abs() > 0.01
        })
    {
        return None;
    }
    Some(line)
}

impl Element for Numbers {
    type RequestLayoutState = (StyledText, Option<Arc<LineLayout>>);
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let digits = digits(w, &w.text_style());
        let mut el = if digits.is_some() {
            let mask: String = self
                .text
                .chars()
                .map(|c| if c.is_ascii_digit() { '0' } else { c })
                .collect();
            StyledText::new(mask)
        } else {
            StyledText::new(self.text.clone()).with_highlights(std::mem::take(&mut self.marks))
        };
        *self.hit.borrow_mut() = el.layout().clone();
        let (layout, ()) = el.request_layout(id, inspector, w, cx);
        (layout, (el, digits))
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        w: &mut Window,
        cx: &mut App,
    ) {
        state.0.prepaint(id, inspector, bounds, &mut (), w, cx);
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        let (el, digits) = state;
        let Some(digits) = digits else {
            return el.paint(id, inspector, bounds, &mut (), &mut (), w, cx);
        };
        let Some(line) = el.layout().line_layout_for_index(0) else {
            return;
        };
        let style = w.text_style();
        let mut runs = Vec::new();
        let mut start = 0;
        for (range, mark) in &self.marks {
            if range.start > start {
                runs.push(style.to_run(range.start - start));
            }
            runs.push(style.clone().highlight(*mark).to_run(range.len()));
            start = range.end;
        }
        if start < self.text.len() {
            runs.push(style.to_run(self.text.len() - start));
        }
        let height = el.layout().line_height();
        let align = w.text_align();
        let origin = bounds.origin;
        let base = &line.unwrapped_layout;
        let table = &digits.runs[0];
        if line.wrap_boundaries.is_empty()
            && base.runs.len() == 1
            && base.runs[0].font_id == table.font_id
            && base.runs[0].glyphs.len() == self.text.len()
            && base.runs[0]
                .glyphs
                .iter()
                .enumerate()
                .all(|(i, g)| i == g.index)
        {
            // Never mutate the layout shared by GPUI or expose its placeholder digits.
            let glyphs = base.runs[0]
                .glyphs
                .iter()
                .cloned()
                .zip(self.text.bytes())
                .map(|(mut g, b)| {
                    if b.is_ascii_digit() {
                        g.id = table.glyphs[(b - b'0') as usize].id;
                    }
                    g
                })
                .collect();
            let rendered = LineLayout {
                font_size: base.font_size,
                width: base.width,
                ascent: base.ascent,
                descent: base.descent,
                len: base.len,
                runs: vec![ShapedRun {
                    font_id: table.font_id,
                    glyphs,
                }],
            };
            let colors = runs
                .iter()
                .map(|r| DecorationRun {
                    len: r.len as u32,
                    color: r.color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                })
                .collect::<Vec<_>>();
            let _ = rendered.paint(
                origin,
                height,
                align,
                Some(bounds.size.width),
                &colors,
                w,
                cx,
            );
        } else if let Ok(lines) = w.text_system().shape_text(
            self.text.clone(),
            base.font_size,
            &runs,
            line.wrap_width,
            None,
        ) {
            for line in lines {
                let _ = line.paint(origin, height, align, Some(bounds), w, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::wrap_ascii_ranges;

    #[test]
    fn wrap_ascii_splits_long_tokens_and_word_boundaries() {
        assert_eq!(wrap_ascii_ranges("", 10).as_slice(), &[0..0]);
        assert_eq!(wrap_ascii_ranges("hello", 10).as_slice(), &[0..5]);
        assert_eq!(
            wrap_ascii_ranges("00001234AAAAAAAAAA", 8).as_slice(),
            &[0..8, 8..16, 16..18]
        );
        assert_eq!(
            wrap_ascii_ranges("hello world foo", 11).as_slice(),
            &[0..6, 6..15]
        );
    }
}

//! Share GPUI measurement across short telemetry rows whose digits change.
use super::*;
use gpui_kit::gpui::*;
use std::cell::RefCell;

type Marks = Vec<(std::ops::Range<usize>, HighlightStyle)>;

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

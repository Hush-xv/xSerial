//! Single-element desktop log row inspired by Argus-GPUI `tables/body.rs`:
//! one Taffy node per visible row, direct CellText metadata placement sharing
//! `ShapePool`, fast ASCII monospace content painting, and zero per-row tip canvases.
use super::*;
use crate::log_numbers::{self, AsciiLines, AsciiMono, Marks};
use argus_gpui_kit::cell_text::{CellPaint, Placed, cell_text};
use gpui_kit::gpui::{
    AvailableSpace, Bounds, ContentMask, CursorStyle, DispatchPhase, Element, ElementId, EntityId,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement, LayoutId, LineLayout,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, SharedString, Size, Style,
    StyledText, TextAlign, TextLayout, TextStyle, TextStyleRefinement, WeakEntity, Window, fill,
    point, px, quad, relative, size,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};

const BOOKMARK_RESERVE: f32 = 72.;
const LATENCY_RESERVE: f32 = 74.;

fn format_latency(ms: u64) -> String {
    if ms < 1000 {
        format!("+{ms} ms")
    } else if ms < 10_000 {
        format!("+{:.2}s", ms as f64 / 1000.0)
    } else if ms < 100_000 {
        format!("+{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("+{}s", ms / 1000)
    }
}

pub(super) struct RowSpec {
    pub(super) view: WeakEntity<Lab>,
    pub(super) view_id: EntityId,
    pub(super) row_index: usize,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) first: bool,
    pub(super) mode: Mode,
    pub(super) widths: [f32; 5],
    pub(super) order: [usize; 5],
    pub(super) row_h: f32,
    pub(super) meta_size: Pixels,
    pub(super) dir_size: Pixels,
    pub(super) family: SharedString,
    pub(super) pan_shift: f32,
    pub(super) pan_width: f32,
    pub(super) warning: bool,
    pub(super) selected: bool,
    pub(super) range_selected: bool,
    pub(super) bookmark: bool,
    pub(super) bookmark_compact: bool,
    pub(super) tx_latency: Option<simulation::TxLatency>,
    pub(super) colors: bool,
    pub(super) stamp: Option<(u64, bool)>,
    pub(super) delta: Option<u64>,
    pub(super) byte_len: usize,
    pub(super) palette: Palette,
    pub(super) text: SharedString,
    pub(super) marks: Marks,
    pub(super) map: Arc<codec::Map>,
}

impl RowSpec {
    pub(super) fn into_element(self) -> AnyElement {
        LogRow { spec: self }.into_any_element()
    }
    fn sep_offset(&self) -> f32 {
        16. + self.widths.iter().sum::<f32>()
    }
    fn content_offset(&self) -> f32 {
        // 16 px left inset + metadata columns + 1 px divider + 16 px content left padding.
        self.sep_offset() + 17.
    }
    fn bookmark_reserve(&self) -> f32 {
        (if self.bookmark { BOOKMARK_RESERVE } else { 0. })
            + (if self.tx_latency.is_some() { LATENCY_RESERVE } else { 0. })
    }
    fn content_text_style(&self, base: &TextStyle) -> TextStyle {
        let mut s = base.clone();
        if self.warning {
            s.color = self.palette.tx;
        }
        s
    }
}

struct LogRow {
    spec: RowSpec,
}

enum MeasuredContent {
    None,
    FastAscii {
        mono: AsciiMono,
        lines: AsciiLines,
        content_w: f32,
    },
}

#[derive(Clone)]
enum RowHit {
    Ascii {
        origin_x: f32,
        origin_y: f32,
        row_h: f32,
        cell_w: f32,
        lines: AsciiLines,
    },
    Layout(TextLayout),
}

impl RowHit {
    fn byte_at(
        &self,
        mut pos: Point<Pixels>,
        dragging_origin: Option<usize>,
        mode: Mode,
        start: usize,
        end: usize,
        map: &codec::Map,
    ) -> usize {
        let index = match self {
            RowHit::Ascii {
                origin_x,
                origin_y,
                row_h,
                cell_w,
                lines,
            } => {
                let slice = lines.as_slice();
                let row_ix = if slice.len() <= 1 || *row_h <= 0. {
                    0
                } else {
                    (((f32::from(pos.y) - *origin_y) / *row_h).floor() as isize)
                        .clamp(0, (slice.len() - 1) as isize) as usize
                };
                let range = &slice[row_ix];
                let x = f32::from(pos.x);
                if x < *origin_x {
                    if row_ix == 0 {
                        return match dragging_origin {
                            Some(origin) if origin < start => end,
                            _ => start,
                        };
                    }
                    range.start
                } else {
                    let col = (((x - *origin_x) / *cell_w).round() as isize)
                        .clamp(0, range.len() as isize) as usize;
                    range.start + col
                }
            }
            RowHit::Layout(layout) => {
                let bounds = layout.bounds();
                if mode != Mode::Flow {
                    pos.y = bounds.center().y;
                }
                if pos.x < bounds.left() {
                    return match dragging_origin {
                        Some(origin) if origin < start => end,
                        _ => start,
                    };
                }
                layout.index_for_position(pos).unwrap_or_else(|i| i)
            }
        };
        (start
            + if dragging_origin.is_some_and(|origin| origin < start + map.raw_end(index)) {
                map.raw_end(index)
            } else {
                map.raw(index)
            })
        .min(end)
    }
}

struct PlacedCell {
    paint: CellPaint,
    bounds: Bounds<Pixels>,
    placed: Option<Placed>,
}

struct PlacedDirection {
    bounds: Bounds<Pixels>,
    tx: bool,
    line: Arc<LineLayout>,
    line_height: Pixels,
    text_origin: Point<Pixels>,
    text_color: Hsla,
}

enum DrawnContent {
    FastAscii {
        mono: AsciiMono,
        lines: AsciiLines,
        origin: Point<Pixels>,
        style: TextStyle,
    },
    Element(AnyElement),
}

struct LatencyBadge {
    bg: Hsla,
    bounds: Bounds<Pixels>,
    cell: PlacedCell,
}

struct LogRowPrepaint {
    hitbox: Hitbox,
    live_token: Rc<()>,
    cells: Vec<PlacedCell>,
    direction: Option<PlacedDirection>,
    bookmark: Option<PlacedCell>,
    latency: Option<LatencyBadge>,
    content_bounds: Bounds<Pixels>,
    content: DrawnContent,
    hit: RowHit,
}

fn layout_styled_text(
    text: SharedString,
    marks: Marks,
    width: Pixels,
    warning: bool,
    warning_color: Hsla,
    w: &mut Window,
    cx: &mut App,
) -> (AnyElement, TextLayout, Size<Pixels>) {
    let el = StyledText::new(text).with_highlights(marks);
    let layout = el.layout().clone();
    let mut any = el.into_any_element();
    let refine = warning.then(|| TextStyleRefinement {
        color: Some(warning_color),
        ..Default::default()
    });
    let measured = w.with_text_style(refine, |w| {
        any.layout_as_root(
            size(AvailableSpace::Definite(width), AvailableSpace::MinContent),
            w,
            cx,
        )
    });
    (any, layout, measured)
}

impl Element for LogRow {
    type RequestLayoutState = Rc<RefCell<MeasuredContent>>;
    type PrepaintState = LogRowPrepaint;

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
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let state = Rc::new(RefCell::new(MeasuredContent::None));
        if self.spec.mode != Mode::Flow {
            let mut style = Style::default();
            style.size.width = relative(1.).into();
            style.size.height = px(self.spec.row_h).into();
            return (w.request_layout(style, None, cx), state);
        }
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let content_offset = self.spec.content_offset();
        let bookmark_reserve = self.spec.bookmark_reserve();
        let fallback_w = self.spec.pan_width;
        let row_h = self.spec.row_h;
        let warning = self.spec.warning;
        let warning_color = self.spec.palette.tx;
        let text = self.spec.text.clone();
        let marks = self.spec.marks.clone();
        let can_fast = log_numbers::can_fast_ascii(&text, &marks);
        let shared = state.clone();
        let layout_id = w.request_measured_layout(style, move |known, avail, w, _cx| {
            let row_w = known
                .width
                .or_else(|| match avail.width {
                    AvailableSpace::Definite(v) => Some(v),
                    _ => None,
                })
                .unwrap_or(px(fallback_w));
            let content_w = (f32::from(row_w) - content_offset - bookmark_reserve).max(1.);
            let mut ts = w.text_style();
            if warning {
                ts.color = warning_color;
            }
            if can_fast
                && let Some(mono) = log_numbers::ascii_mono(w, &ts)
            {
                let cols = (content_w / mono.cell_w).floor().max(1.) as usize;
                let lines = log_numbers::wrap_ascii_ranges(&text, cols);
                let height = px(lines.len().max(1) as f32 * row_h);
                *shared.borrow_mut() = MeasuredContent::FastAscii {
                    mono,
                    lines,
                    content_w,
                };
                return size(row_w, height);
            }
            // Never call layout_as_root inside request_measured_layout: GPUI holds
            // layout_engine off Window during Taffy compute_layout. Shape directly instead.
            let font_size = ts.font_size.to_pixels(w.rem_size());
            let mut runs = Vec::with_capacity(marks.len() * 2 + 1);
            let mut pos = 0usize;
            for (range, mark) in &marks {
                let lo = range.start.clamp(pos, text.len());
                let hi = range.end.clamp(lo, text.len());
                if lo > pos {
                    runs.push(ts.to_run(lo - pos));
                }
                if hi > lo {
                    runs.push(ts.clone().highlight(*mark).to_run(hi - lo));
                }
                pos = hi;
            }
            if pos < text.len() || runs.is_empty() {
                runs.push(ts.to_run(text.len().saturating_sub(pos)));
            }
            let height = w
                .text_system()
                .shape_text(text.clone(), font_size, &runs, Some(px(content_w)), None)
                .map(|lines| {
                    lines
                        .iter()
                        .map(|line| line.size(px(row_h)).height)
                        .sum::<Pixels>()
                })
                .unwrap_or(px(row_h))
                .max(px(row_h));
            *shared.borrow_mut() = MeasuredContent::None;
            size(row_w, height)
        });
        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        w: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let s = &self.spec;
        let p = s.palette;
        let pool = ui::cell_pool(s.row_h);
        let mut cells = Vec::with_capacity(4);
        let mut direction = None;
        let mut x = f32::from(bounds.origin.x) + 16.;
        let y = bounds.origin.y;
        let row_h = px(s.row_h);
        let selected_badge = s.selected || s.range_selected;

        for &col in &s.order {
            let w_col = s.widths[col];
            if w_col <= 0. {
                continue;
            }
            let col_bounds = Bounds::new(point(px(x), y), size(px(w_col), row_h));
            match col {
                0 if s.first => {
                    let mut c = cell_text(
                        (s.row_index + 1).to_string().into(),
                        s.meta_size,
                        px(10.),
                        pool.clone(),
                    )
                    .font_family(s.family.clone())
                    .color(p.sub)
                    .end(true);
                    let placed = c.settle(col_bounds, 0., w, cx);
                    cells.push(PlacedCell {
                        paint: c.paint,
                        bounds: col_bounds,
                        placed,
                    });
                }
                1 if s.first => {
                    if let Some((ms, _)) = s.stamp {
                        let mut c = cell_text(
                            simulation::clock_text(ms).into(),
                            s.meta_size,
                            px(0.),
                            pool.clone(),
                        )
                        .font_family(s.family.clone())
                        .color(if s.colors { p.rx } else { p.sub });
                        let placed = c.settle(col_bounds, 0., w, cx);
                        cells.push(PlacedCell {
                            paint: c.paint,
                            bounds: col_bounds,
                            placed,
                        });
                    }
                }
                2 => {
                    if let Some(delta) = s.delta {
                        let mut c = cell_text(
                            format!("+{delta}.0").into(),
                            s.meta_size,
                            px(10.),
                            pool.clone(),
                        )
                        .font_family(s.family.clone())
                        .color(p.sub)
                        .end(true);
                        let placed = c.settle(col_bounds, 0., w, cx);
                        cells.push(PlacedCell {
                            paint: c.paint,
                            bounds: col_bounds,
                            placed,
                        });
                    }
                }
                3 if s.first => {
                    if let Some((_, tx)) = s.stamp {
                        let pill_w = 48.0f32.min((w_col - 3.).max(0.));
                        let pill_h = (s.row_h - 4.).max(1.);
                        if pill_w > 0. {
                            let pill_bounds = Bounds::new(
                                point(px(x + 3.), y + px(2.)),
                                size(px(pill_w), px(pill_h)),
                            );
                            let tone = if tx { p.tx } else { p.rx };
                            let tint = p.tint(tone);
                            let text_color = if selected_badge { tint.ink } else { tone };
                            let label = if tx { "↑ TX" } else { "↓ RX" };
                            let mut ts = w.text_style();
                            ts.color = text_color;
                            ts.font_size = s.dir_size.into();
                            let line = w.text_system().layout_line(
                                label,
                                s.dir_size,
                                &[ts.to_run(label.len())],
                                None,
                            );
                            let tx_x = pill_bounds.origin.x
                                + ((pill_bounds.size.width - line.width) * 0.5).max(px(0.));
                            direction = Some(PlacedDirection {
                                bounds: pill_bounds,
                                tx,
                                line,
                                line_height: px(pill_h),
                                text_origin: point(tx_x, pill_bounds.origin.y),
                                text_color,
                            });
                        }
                    }
                }
                4 if s.first => {
                    let mut c = cell_text(
                        s.byte_len.to_string().into(),
                        s.meta_size,
                        px(10.),
                        pool.clone(),
                    )
                    .font_family(s.family.clone())
                    .color(p.sub)
                    .end(true);
                    let placed = c.settle(col_bounds, 0., w, cx);
                    cells.push(PlacedCell {
                        paint: c.paint,
                        bounds: col_bounds,
                        placed,
                    });
                }
                _ => {}
            }
            x += w_col;
        }

        let bookmark = s.bookmark.then(|| {
            let b_bounds = Bounds::new(
                point(bounds.right() - px(BOOKMARK_RESERVE), y),
                size(px(BOOKMARK_RESERVE), row_h),
            );
            let mut c = cell_text(
                SharedString::new_static("⚑  书签"),
                s.meta_size,
                px(16.),
                pool.clone(),
            )
            .font_family(s.family.clone())
            .color(p.accent)
            .end(true);
            let placed = c.settle(b_bounds, 0., w, cx);
            PlacedCell {
                paint: c.paint,
                bounds: b_bounds,
                placed,
            }
        });

        let latency = s.tx_latency.map(|lat| {
            let (label, tone) = match lat {
                simulation::TxLatency::ReplyMs(ms) => (format_latency(ms), p.rx),
                simulation::TxLatency::LateReplyMs(ms) => (format_latency(ms), p.tx),
                simulation::TxLatency::NoReply => ("无响应".to_owned(), p.bad),
            };
            let tint = p.tint(tone);
            let badge_w = 64.;
            let badge_h = (s.row_h - 4.).clamp(16., 20.);
            let right_pad = 12. + if s.bookmark { BOOKMARK_RESERVE } else { 0. };
            let bx = bounds.right() - px(right_pad + badge_w);
            let by = bounds.origin.y + px((s.row_h - badge_h).max(0.) * 0.5);
            let l_bounds = Bounds::new(point(bx, by), size(px(badge_w), px(badge_h)));
            let mut c = cell_text(
                SharedString::from(label),
                px(11.),
                px(badge_h),
                pool.clone(),
            )
            .font_family(s.family.clone())
            .color(tint.ink)
            .end(false);
            let text_bounds = Bounds::new(point(bx + px(6.), by), size(px(badge_w - 12.), px(badge_h)));
            let placed = c.settle(text_bounds, 0., w, cx);
            LatencyBadge {
                bg: tint.base,
                bounds: l_bounds,
                cell: PlacedCell {
                    paint: c.paint,
                    bounds: text_bounds,
                    placed,
                },
            }
        });

        let content_x = bounds.origin.x + px(s.content_offset());
        let content_w = (f32::from(bounds.size.width) - s.content_offset() - s.bookmark_reserve())
            .max(1.);
        let content_bounds = Bounds::new(
            point(content_x, bounds.origin.y),
            size(px(content_w), bounds.size.height),
        );
        let text_origin = if s.mode == Mode::B {
            point(content_x - px(s.pan_shift), bounds.origin.y)
        } else {
            content_bounds.origin
        };

        let text_style = s.content_text_style(&w.text_style());
        let measured = std::mem::replace(&mut *state.borrow_mut(), MeasuredContent::None);
        let (content, hit) = match measured {
            MeasuredContent::FastAscii {
                mono,
                lines,
                content_w: measured_w,
            } if s.mode == Mode::Flow => {
                let lines = if (measured_w - content_w).abs() < 0.5 {
                    lines
                } else {
                    let cols = (content_w / mono.cell_w).floor().max(1.) as usize;
                    log_numbers::wrap_ascii_ranges(&s.text, cols)
                };
                let hit = RowHit::Ascii {
                    origin_x: f32::from(text_origin.x),
                    origin_y: f32::from(text_origin.y),
                    row_h: s.row_h,
                    cell_w: mono.cell_w,
                    lines: lines.clone(),
                };
                (
                    DrawnContent::FastAscii {
                        mono,
                        lines,
                        origin: text_origin,
                        style: text_style,
                    },
                    hit,
                )
            }
            _ => {
                let fast = s.mode == Mode::B && log_numbers::can_fast_ascii(&s.text, &s.marks);
                let fast_mono = fast
                    .then(|| log_numbers::ascii_mono(w, &text_style))
                    .flatten();
                if let Some(mono) = fast_mono {
                    let lines = AsciiLines::Single(0..s.text.len());
                    let hit = RowHit::Ascii {
                        origin_x: f32::from(text_origin.x),
                        origin_y: f32::from(text_origin.y),
                        row_h: s.row_h,
                        cell_w: mono.cell_w,
                        lines: lines.clone(),
                    };
                    (
                        DrawnContent::FastAscii {
                            mono,
                            lines,
                            origin: text_origin,
                            style: text_style,
                        },
                        hit,
                    )
                } else {
                    let layout_w = if s.mode == Mode::B {
                        px(s.pan_width + s.pan_shift)
                    } else {
                        px(content_w)
                    };
                    let (mut element, layout, _) = layout_styled_text(
                        s.text.clone(),
                        s.marks.clone(),
                        layout_w,
                        s.warning,
                        p.tx,
                        w,
                        cx,
                    );
                    w.with_content_mask(Some(ContentMask { bounds: content_bounds }), |w| {
                        element.prepaint_at(text_origin, w, cx);
                    });
                    (DrawnContent::Element(element), RowHit::Layout(layout))
                }
            }
        };

        let hitbox = w.insert_hitbox(bounds, HitboxBehavior::Normal);
        let live_token = Rc::new(());
        if bounds.contains(&w.mouse_position())
            && let Some((ms, _)) = s.stamp
        {
            ui::tips::keep_alive(
                w,
                ui::tips::id((s.view_id, s.row_index, ms)),
                Rc::downgrade(&live_token),
            );
        }

        LogRowPrepaint {
            hitbox,
            live_token,
            cells,
            direction,
            bookmark,
            latency,
            content_bounds,
            content,
            hit,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        w: &mut Window,
        cx: &mut App,
    ) {
        let s = &self.spec;
        let p = s.palette;
        w.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);

        if s.selected {
            w.paint_quad(fill(bounds, p.log_selection()));
            w.paint_quad(fill(
                Bounds::new(bounds.origin, size(px(2.), bounds.size.height)),
                p.blue,
            ));
        } else if s.range_selected {
            w.paint_quad(fill(bounds, p.log_selection()));
        } else if s.warning {
            w.paint_quad(fill(bounds, p.tx.opacity(0.1)));
        }
        if s.bookmark_compact {
            w.paint_quad(fill(
                Bounds::new(bounds.origin, size(px(3.), bounds.size.height)),
                p.blue,
            ));
        }

        for cell in &prepaint.cells {
            cell.paint.draw(cell.bounds, cell.placed.as_ref(), w, cx);
        }

        let hovered = prepaint.hitbox.is_hovered(w);
        if let Some(dir) = &prepaint.direction {
            let tone = if dir.tx { p.tx } else { p.rx };
            let tint = p.tint(tone);
            let selected_badge = s.selected || s.range_selected;
            let bg = if selected_badge {
                tint.selected
            } else if hovered {
                tint.hover
            } else {
                tint.base
            };
            let border_w = if selected_badge { px(1.) } else { px(0.) };
            let border_c = if selected_badge {
                tint.edge
            } else {
                bg.opacity(0.)
            };
            w.paint_quad(quad(
                dir.bounds,
                px(4.),
                bg,
                border_w,
                border_c,
                gpui_kit::gpui::BorderStyle::default(),
            ));
            let color_run = [gpui_kit::gpui::DecorationRun {
                len: dir.line.len as u32,
                color: dir.text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
            w.with_content_mask(Some(ContentMask { bounds: dir.bounds }), |w| {
                let _ = dir.line.paint(
                    dir.text_origin,
                    dir.line_height,
                    TextAlign::Left,
                    Some(dir.bounds.size.width),
                    &color_run,
                    w,
                    cx,
                );
            });
        }

        w.paint_quad(fill(
            Bounds::new(
                point(bounds.origin.x + px(s.sep_offset()), bounds.origin.y),
                size(px(1.), bounds.size.height),
            ),
            p.edge.opacity(0.6),
        ));

        let content_bounds = prepaint.content_bounds;
        w.with_content_mask(Some(ContentMask { bounds: content_bounds }), |w| {
            match &mut prepaint.content {
                DrawnContent::FastAscii {
                    mono,
                    lines,
                    origin,
                    style,
                } => {
                    log_numbers::paint_fast_ascii_lines(
                        mono,
                        &s.text,
                        lines.as_slice(),
                        &s.marks,
                        *origin,
                        px(s.row_h),
                        content_bounds.size.width,
                        style,
                        w,
                        cx,
                    );
                }
                DrawnContent::Element(el) => el.paint(w, cx),
            }
        });

        if let Some(lat) = &prepaint.latency {
            w.paint_quad(quad(
                lat.bounds,
                px(4.),
                lat.bg,
                px(0.),
                lat.bg.opacity(0.),
                gpui_kit::gpui::BorderStyle::default(),
            ));
            lat.cell
                .paint
                .draw(lat.cell.bounds, lat.cell.placed.as_ref(), w, cx);
        }

        if let Some(bm) = &prepaint.bookmark {
            bm.paint.draw(bm.bounds, bm.placed.as_ref(), w, cx);
        }

        let hitbox = prepaint.hitbox.clone();
        let hit_down = prepaint.hit.clone();
        let hit_drag = prepaint.hit.clone();
        let map_down = s.map.clone();
        let map_drag = s.map.clone();
        let begin = s.view.clone();
        let drag = s.view.clone();
        let tip_handle = s.view.clone();
        let live_token = prepaint.live_token.clone();
        let mode = s.mode;
        let row_index = s.row_index;
        let start = s.start;
        let end = s.end;
        let stamp = s.stamp;
        let view_id = s.view_id;
        let dir_hover = prepaint.direction.is_some() && !s.selected && !s.range_selected;
        let was_hovered = hovered;
        let current_view = w.current_view();

        w.on_mouse_event({
            let hitbox = hitbox.clone();
            move |e: &MouseDownEvent, phase, w, cx| {
                if phase != DispatchPhase::Bubble
                    || e.button != MouseButton::Left
                    || !hitbox.is_hovered(w)
                {
                    return;
                }
                let _ = begin.update(cx, |this, cx| {
                    this.focus.focus(w, cx);
                    let pos = hit_down.byte_at(e.position, None, mode, start, end, &map_down);
                    this.selection.start(pos, e.modifiers.shift);
                    if this.simulation.is_some() {
                        this.link(row_index, false, cx)
                    }
                    this.status.clear();
                    if e.click_count == 2 && this.simulation.is_some() {
                        let r = this.doc.row_range(row_index);
                        this.selection.start(r.start, false);
                        this.selection.end = r.end;
                        this.stop_drag();
                        this.copy_selection(cx);
                    }
                    cx.notify();
                });
                cx.stop_propagation();
            }
        });

        w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
            let now_hovered = hitbox.is_hovered(w);
            if phase == DispatchPhase::Capture {
                if dir_hover && now_hovered != was_hovered && e.pressed_button.is_none() {
                    w.request_isolated_view_redraw(current_view);
                }
                return;
            }
            if phase != DispatchPhase::Bubble || !now_hovered {
                return;
            }
            if e.pressed_button == Some(MouseButton::Left) {
                let mut handled = false;
                let _ = drag.update(cx, |this, cx| {
                    if this.selection.dragging {
                        handled = true;
                        this.drag_edge(e.position.y, cx);
                        let idx = hit_drag.byte_at(
                            e.position,
                            Some(this.selection.origin),
                            mode,
                            start,
                            end,
                            &map_drag,
                        );
                        if idx != this.selection.end {
                            this.selection.end = idx;
                            cx.notify();
                        }
                    }
                });
                if handled {
                    cx.stop_propagation();
                }
            } else if e.pressed_button.is_none()
                && let Some((ms, tx)) = stamp
            {
                let key = ui::tips::id((view_id, row_index, ms));
                let handle = tip_handle.clone();
                ui::tips::hover_row(w, cx, key, e.position, &live_token, move |cx| {
                    let entity = handle.upgrade()?;
                    let lab = entity.read(cx);
                    let sim = lab.simulation.as_ref()?;
                    let actual = sim.row_stamp_checked(row_index)?;
                    if actual != (ms, tx) || lab.selection.dragging {
                        return None;
                    }
                    let range = lab.doc.row_range(row_index);
                    let raw = lab.doc.slice(range.start..range.end.min(range.start + 512));
                    let (text, _) = codec::Map::log(
                        &raw,
                        sim.codec,
                        sim.controls || sim.codec == 3,
                        sim.text_index().map(Arc::as_ref),
                        range.start,
                        true,
                    );
                    let gap = row_index
                        .checked_sub(1)
                        .and_then(|j| sim.row_stamp_checked(j))
                        .map_or(String::new(), |(prev, _)| {
                            format!(" · Δ {} ms", ms.saturating_sub(prev))
                        });
                    Some(format!(
                        "{} · {} · {} B{}\n{}{}",
                        simulation::clock_text(ms),
                        if tx { "TX" } else { "RX" },
                        range.len(),
                        gap,
                        text,
                        if range.len() > 512 { "…" } else { "" }
                    ))
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{AsciiLines, Mode, RowHit, codec, point, px};

    #[test]
    fn ascii_hit_testing_maps_positions_and_left_edge() {
        let map = codec::Map::default();
        let hit = RowHit::Ascii {
            origin_x: 100.,
            origin_y: 20.,
            row_h: 20.,
            cell_w: 8.,
            lines: AsciiLines::Single(0..5),
        };
        assert_eq!(hit.byte_at(point(px(90.), px(25.)), None, Mode::Flow, 10, 15, &map), 10);
        assert_eq!(hit.byte_at(point(px(90.), px(25.)), Some(5), Mode::Flow, 10, 15, &map), 15);
        assert_eq!(hit.byte_at(point(px(100.), px(25.)), None, Mode::Flow, 10, 15, &map), 10);
        assert_eq!(hit.byte_at(point(px(105.), px(25.)), None, Mode::Flow, 10, 15, &map), 11);
        assert_eq!(hit.byte_at(point(px(140.), px(25.)), None, Mode::Flow, 10, 15, &map), 15);
        assert_eq!(hit.byte_at(point(px(999.), px(25.)), None, Mode::Flow, 10, 15, &map), 15);

        let wrapped = RowHit::Ascii {
            origin_x: 100.,
            origin_y: 20.,
            row_h: 20.,
            cell_w: 8.,
            lines: AsciiLines::Multi(vec![0..5, 5..9]),
        };
        assert_eq!(wrapped.byte_at(point(px(108.), px(45.)), None, Mode::Flow, 10, 19, &map), 16);
        assert_eq!(wrapped.byte_at(point(px(90.), px(45.)), None, Mode::Flow, 10, 19, &map), 15);
    }
}

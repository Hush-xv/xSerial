//! Compact data card. The caller supplies already formatted labels and normalized samples.
use crate::{controls::Controls, foundation::tabular};
use gpui_kit::{prelude::FluentBuilder as _, *};
/// The curve's size, logical pixels.
const CURVE_WIDTH: f32 = 150.;
const CURVE_HEIGHT: f32 = 44.;
pub struct MetricCard<'a> {
    pub title: SharedString,
    pub subtitle: &'a str,
    pub figure: &'a str,
    pub unit: &'a str,
    pub note: &'a str,
    pub second: &'a str,
    pub curves: Vec<Vec<f32>>,
    pub stats: &'a [(String, String, bool)],
    pub color: Hsla,
}
impl MetricCard<'_> {
    pub fn render(
        self,
        style: Controls,
        glyph: impl IntoElement,
        footer: Option<AnyElement>,
        split: fn(&str) -> (&str, &str),
    ) -> Div {
        let p = style.colors;
        let detail = self;
        let color = detail.color;
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(glyph)
            .child(
                div()
                    .flex_shrink_0()
                    .text_size((style.font)(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(detail.title),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .truncate()
                    .text_size((style.font)(12.))
                    .text_color(p.faint)
                    .child(detail.subtitle.to_owned()),
            );
        let figure = div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(3.))
                    .whitespace_nowrap()
                    .child(
                        div()
                            .text_size((style.font)(30.))
                            .line_height(px(38.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_features(tabular())
                            .child(detail.figure.to_owned()),
                    )
                    .child(
                        div()
                            .text_size((style.font)(14.))
                            .text_color(p.muted)
                            .child(detail.unit.to_owned()),
                    )
                    .when(!detail.note.is_empty(), |line| {
                        line.child(
                            div()
                                .ml(px(4.))
                                .text_size((style.font)(12.))
                                .text_color(p.faint)
                                .child(detail.note.to_owned()),
                        )
                    }),
            )
            .child(
                div()
                    .h(px(18.))
                    .whitespace_nowrap()
                    .text_size((style.font)(12.5))
                    .text_color(p.muted)
                    .font_features(tabular())
                    .child(detail.second.to_owned()),
            );
        let stats = detail.stats.iter().map(|(name, value, quiet)| {
            // Why there is no value: whole, and as quiet as a unit.
            let (number, unit) = if *quiet {
                (value.as_str(), "")
            } else {
                split(value)
            };
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .text_size((style.font)(12.))
                        .text_color(p.faint)
                        .child(name.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(3.))
                        .min_w_0()
                        .whitespace_nowrap()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size((style.font)(13.5))
                                .font_weight(if *quiet {
                                    FontWeight::NORMAL
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .when(*quiet, |d| d.text_color(p.muted))
                                .font_features(tabular())
                                .child(number.to_owned()),
                        )
                        .when(!unit.is_empty(), |line| {
                            line.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size((style.font)(11.5))
                                    .text_color(p.muted)
                                    .child(unit.to_owned()),
                            )
                        }),
                )
        });
        div()
            .text_size((style.font)(13.))
            .pb(px(14.))
            .px(px(16.))
            .pt(px(14.))
            .child(header)
            .child(
                div()
                    .mt(px(6.))
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap(px(12.))
                    .child(figure)
                    .child(curve(detail.curves, color).mb(px(4.))),
            )
            .child(
                div()
                    .mt(px(8.))
                    .grid()
                    .grid_cols(3)
                    .gap(px(8.))
                    .children(stats),
            )
            .children(footer)
    }
}
fn curve_point(bounds: Bounds<Pixels>, index: usize, count: usize, value: f32) -> Point<Pixels> {
    let height = f32::from(bounds.size.height);
    let width = f32::from(bounds.size.width);
    let clamped = if value.is_finite() {
        value.clamp(0., 1.)
    } else {
        0.
    };
    point(
        bounds.origin.x + px(width * index as f32 / (count.max(2) - 1) as f32),
        bounds.origin.y + px(height - 1. - (height - 2.) * clamped),
    )
}

/// The main value's recent curve: an area under a line in the device's
/// colour, and a pair's second rate as a fainter line.
pub fn curve(curves: Vec<Vec<f32>>, color: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .w(px(CURVE_WIDTH))
        .h(px(CURVE_HEIGHT))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let line = |values: &[f32]| {
                        let mut stroke = PathBuilder::stroke(px(1.5));
                        for (index, value) in values.iter().enumerate() {
                            let pt = curve_point(bounds, index, values.len(), *value);
                            if index == 0 {
                                stroke.move_to(pt);
                            } else {
                                stroke.line_to(pt);
                            }
                        }
                        stroke.build().ok()
                    };
                    // The second of a pair under the first, fainter.
                    if let Some(second) = curves.get(1).filter(|values| values.len() > 1)
                        && let Some(path) = line(second)
                    {
                        window.paint_path(path, color.opacity(0.45));
                    }
                    let Some(first) = curves.first().filter(|values| values.len() > 1) else {
                        return;
                    };
                    let mut fill = PathBuilder::fill();
                    fill.move_to(point(bounds.origin.x, bounds.bottom()));
                    for (index, value) in first.iter().enumerate() {
                        fill.line_to(curve_point(bounds, index, first.len(), *value));
                    }
                    fill.line_to(point(bounds.right(), bounds.bottom()));
                    fill.close();
                    if let Ok(path) = fill.build() {
                        window.paint_path(path, color.opacity(0.16));
                    }
                    if let Some(path) = line(first) {
                        window.paint_path(path, color);
                    }
                },
            )
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::curve_point;
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn curve_point_maps_endpoints_and_clamps_out_of_range_and_non_finite_samples() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(100.), px(42.)));
        assert_eq!(curve_point(bounds, 0, 3, 0.0), point(px(10.), px(61.)));
        assert_eq!(curve_point(bounds, 1, 3, 0.5), point(px(60.), px(41.)));
        assert_eq!(curve_point(bounds, 2, 3, 1.0), point(px(110.), px(21.)));
        assert_eq!(curve_point(bounds, 0, 1, -0.5), point(px(10.), px(61.)));
        assert_eq!(curve_point(bounds, 2, 3, 2.5), point(px(110.), px(21.)));
        assert_eq!(curve_point(bounds, 0, 3, f32::NAN), point(px(10.), px(61.)));
    }
}

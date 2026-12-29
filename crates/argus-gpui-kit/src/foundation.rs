//! Semantic control colors, text metrics and transitions shared by standalone views.
use gpui_kit::{component::ActiveTheme, *};

#[derive(Clone, Copy)]
pub struct Colors {
    pub ink: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub background: Hsla,
    pub layer: Hsla,
    pub stroke: Hsla,
    pub stroke_strong: Hsla,
    pub control_face: Hsla,
    pub control_edge: Hsla,
    pub control_hover: Hsla,
    pub control_checked: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub hover: Hsla,
    pub press: Hsla,
    pub danger: Hsla,
    pub on_danger: Hsla,
    pub flyout: Hsla,
    pub dark: bool,
}

/// Emphasis for names, headings and navigation. Segoe UI Variable supplies
/// this weight. Requesting 600 selects YaHei UI Bold for Chinese text.
pub const LABEL_WEIGHT: FontWeight = FontWeight::MEDIUM;
pub const SELECTED_TINT: f32 = 0.15;
/// What, laid over `under`, gives `over` in its place: both are the same
/// colour at different strengths (the strokes are white or black).
pub fn remainder(under: Hsla, over: Hsla) -> Hsla {
    Hsla {
        a: 1. - (1. - over.a) / (1. - under.a),
        ..over
    }
}

pub fn text_run(text: &str, weight: FontWeight, fallbacks: FontFallbacks, cx: &App) -> TextRun {
    let mut font = gpui_kit::font(cx.theme().font_family.clone());
    font.fallbacks = Some(fallbacks);
    font.features = tabular();
    font.weight = weight;
    TextRun {
        len: text.len(),
        font,
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}
/// Equal-width digits shared by rendered text and its width measurements.
pub fn tabular() -> FontFeatures {
    static FEATURES: std::sync::OnceLock<FontFeatures> = std::sync::OnceLock::new();
    FEATURES
        .get_or_init(|| FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])))
        .clone()
}

pub fn transition_slow(cx: &App) -> gpui_kit::base::motion::Transition {
    gpui_kit::base::motion::Transition::new(if cx.reduce_motion() {
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_millis(250)
    })
    .ease(gpui_kit::base::animation::cubic_bezier(0.33, 0., 0.1, 1.))
}
/// A CSS cubic-bezier timing function sampled at `t`.
pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    // Solve x(s) = t by bisection; the curves used here are monotonic in x.
    let (mut low, mut high) = (0f32, 1f32);
    for _ in 0..24 {
        let mid = (low + high) / 2.;
        if curve(x1, x2, mid) < t {
            low = mid;
        } else {
            high = mid;
        }
    }
    curve(y1, y2, (low + high) / 2.)
}
/// `from` moved toward `to` by `t`, the way CSS animates and `color-mix`es
/// colours: premultiplied sRGB, alpha included. (`Hsla::blend` keeps the
/// first colour's alpha, so it cannot bring a translucent stroke to the accent.)
pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let t = t.clamp(0., 1.);
    let alpha = a.a + (b.a - a.a) * t;
    if alpha <= 0. {
        return Hsla::transparent_black();
    }
    let channel = |x: f32, y: f32| (x * a.a + (y * b.a - x * a.a) * t) / alpha;
    Rgba {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha,
    }
    .into()
}
/// Fluent's decelerating entrance curve.
pub fn ease_out(t: f32) -> f32 {
    bezier(0.1, 0.9, 0.2, 1., t)
}
/// The page's entrance, which slides in without fading: an ease-out cubic.
/// Fluent's entrance curve leaves the move to a fade and front-loads it: a
/// page drawn in place at once jumped most of the way in its first frames,
/// then crept the last pixels.
pub fn ease_enter(t: f32) -> f32 {
    bezier(0.33, 1., 0.68, 1., t)
}
/// Fluent's accelerating exit curve.
pub fn ease_in(t: f32) -> f32 {
    bezier(0.7, 0., 1., 0.5, t)
}
/// Fluent's curve for things moving between two places.
pub fn ease_move(t: f32) -> f32 {
    bezier(0.33, 0., 0.1, 1., t)
}
/// A transition of `ms` milliseconds on one of the curves above.
pub fn fluent(ms: u64, curve: fn(f32) -> f32) -> gpui_kit::base::motion::Transition {
    gpui_kit::base::motion::Transition::new(std::time::Duration::from_millis(ms)).ease(curve)
}

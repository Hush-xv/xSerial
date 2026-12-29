//! The companion grid fits the existing stage bounds and never changes the log viewport.
use super::{Act, Expression, Light, atlas, layers};
pub(super) const CHROMA: [[u8; 4]; 5] = [
    [244, 133, 66, 255],
    [203, 114, 155, 255],
    [53, 67, 234, 255],
    [4, 188, 251, 255],
    [252, 198, 92, 255],
];

#[derive(Clone, Copy, Default)]
pub struct Inspector {
    pub tick: Option<usize>,
    pub mirror: bool,
    pub ruler: bool,
    pub width: i8,
    pub height: i8,
    pub symbol: usize,
}

pub(super) struct Sprite {
    pub kind: usize,
    pub scale: u32,
    pub left: u32,
    pub top: u32,
    pub blink: bool,
    pub dark: bool,
    pub light: Light,
    pub winter: bool,
    pub state: usize,
    pub tick: usize,
    pub chroma: bool,
    pub pose: Expression,
    pub inspect: Inspector,
}
impl Sprite {
    pub(super) fn draw(&self, out: &mut image::RgbaImage) {
        let Self {
            kind,
            scale,
            left,
            top,
            blink,
            dark,
            light,
            winter,
            state,
            tick,
            chroma,
            ref pose,
            inspect,
        } = *self;
        let s = layers::layers(pose, kind, tick, blink);
        let color = [
            [231, 160, 187, 255],
            [98, 116, 247, 255],
            [219, 155, 66, 255],
            [146, 180, 67, 255],
        ][kind - 1];
        let snow = [246, 242, 252, 255];
        let gold = [72, 198, 255, 255];
        let sky = [252, 208, 112, 255];
        let ink = [50, 36, 29, 255];
        let cell = scale as f32 * 0.75;
        let cx = left as i32 + 6 * scale as i32;
        let foot = top as i32 + 12 * scale as i32;
        let mut draw = |x: i32, y: i32, c: [u8; 4]| {
            let x = if pose.flip ^ inspect.mirror {
                15 - x
            } else {
                x
            };
            let x = x + (10 - y) * pose.lean / 12;
            let dx = cell;
            let dy = cell * (1. + pose.stretch as f32 / 12.);
            let px = |k: i32| cx + ((k - 8) as f32 * dx).round() as i32;
            let py = |k: i32| foot + ((k - 10) as f32 * dy).round() as i32;
            let c = light.shade(c, x - 2, y + 1);
            for j in py(y)..py(y + 1).max(py(y) + 1) {
                for i in px(x)..px(x + 1).max(px(x) + 1) {
                    if let Some(v) = out.get_pixel_mut_checked(i as u32, j as u32) {
                        *v = image::Rgba(c)
                    }
                }
            }
        };
        let tint = |ch: u8, x: i32, y: i32| {
            if chroma && matches!(ch, b'#' | b's') {
                let u =
                    ((x + y) as f32 * 0.068 - ((tick / 3) % 12) as f32 / 12.).rem_euclid(1.) * 5.;
                let i = u as usize % 5;
                let t = u.fract();
                let mix = t * t * (3. - 2. * t);
                let mut c = [255; 4];
                for j in 0..3 {
                    let v = CHROMA[i][j] as f32 * (1. - mix) + CHROMA[(i + 1) % 5][j] as f32 * mix;
                    c[j] = (if ch == b's' {
                        v * [0.72, 0.68, 0.68][j] + [40., 22., 18.][j] * 0.14
                    } else {
                        v
                    })
                    .round() as u8;
                }
                return c;
            }
            let base = color;
            match ch {
                b'#' | b'O' => base,
                b's' | b'X' => [
                    base[0].saturating_sub(32),
                    base[1].saturating_sub(32),
                    base[2].saturating_sub(32),
                    255,
                ],
                b'q' | b'T' => [192, 162, 211, 255],
                b'Q' | b'U' => snow,
                b'o' => ink,
                _ => atlas::ink(ch),
            }
        };
        paint_frame(&mut draw, &tint, "p", s.back, 0, 0);
        paint_frame(&mut draw, &tint, "c.shadow", s.shadow, 0, 0);
        let mut body =
            (inspect.width != 0 || inspect.height != 0).then(super::seams::Body::default);
        let mut dot = |x, y, c| {
            if let Some(b) = body.as_mut() {
                b.put(x, y, c)
            } else {
                draw(x, y, c)
            }
        };
        let mut layer = |g: &str, n: &str, x, y| paint_frame(&mut dot, &tint, g, n, x, y);
        let sink = s.sink;
        if kind != 2 {
            layer(
                ["", "k.tail", "", "w.tail", "d.tail"][kind],
                s.tail,
                0,
                sink,
            )
        }
        if kind != 3 {
            layer(if kind == 4 { "d.legs" } else { "c.legs" }, s.legs, 0, 0)
        }
        // xSerial's rounded animal silhouettes share the prop anchors and foot line.
        let (head, end, wide) = match s.body {
            "flat" => (7, 10, 1),
            "loaf" => (3, 10, 1),
            "squash2" => (4, 9, 1),
            "squash" => (2, 9, 1),
            "stretch" | "tall" => (-1, 8, 0),
            _ => (if kind == 2 { 0 } else { 1 }, 8, 0),
        };
        let end = if kind == 3 { 10 } else { end };
        for y in head..end {
            let turn = match s.body {
                "turnL" => -1,
                "turnR" => 1,
                "leanL" => -((end - y) / 3),
                "leanR" => (end - y) / 3,
                _ => 0,
            };
            let edge = (y - head).min(end - y - 1);
            let inset = if edge == 0 {
                2
            } else if edge == 1 {
                1
            } else {
                0
            };
            let inset = match kind {
                1 if edge == 0 => 1,
                2 if edge == 0 => 1,
                2 => 0,
                3 if edge == 0 => 3,
                4 if edge == 0 => 1,
                _ => inset,
            };
            for i in (2 - wide + inset)..(14 + wide - inset) {
                let x = i + if y == end - 1 { 0 } else { turn };
                let ch = if y >= end - 2 && (5..11).contains(&i) && kind != 2 {
                    if dark { b'U' } else { b'Q' }
                } else if y == end - 1 {
                    b's'
                } else {
                    b'#'
                };
                dot(x, y + sink, tint(ch, x, y));
            }
        }
        if kind == 2 && s.body != "flat" {
            for (x, key) in [(1, s.left), (14, s.right)] {
                if key == "up" {
                    for y in head..head + 4 {
                        dot(x, y + sink, color)
                    }
                }
                if key == "stub" {
                    for u in x - 1..=x + 1 {
                        dot(u, 5 + sink, color)
                    }
                }
            }
        }
        if kind == 4 && head <= 2 {
            for x in [5, 8, 11] {
                dot(x, head + sink, gold)
            }
        }
        if kind == 1 && head <= 2 {
            for x in [3, 12] {
                dot(x, head + sink, [198, 151, 247, 255])
            }
        }
        if !matches!(s.body, "flat" | "loaf" | "squash2") {
            for x in [3, 12] {
                dot(x, 5 + sink, [175, 166, 247, 255])
            }
            if kind == 1 && s.mouth.is_empty() {
                dot(7, 5 + sink, ink);
                dot(8, 5 + sink, ink)
            }
        }
        let mut layer = |group: &str, name: &str, dx: i32, dy: i32| {
            paint_frame(&mut dot, &tint, group, name, dx, dy)
        };
        if matches!(kind, 1 | 4) {
            layer(if kind == 1 { "k.ears" } else { "d.ears" }, s.ears, 0, sink);
        }
        layer("c.mouth", s.mouth, 0, sink);
        let loaf = s.eyes.starts_with("loaf");
        let eye_y = if loaf {
            if kind == 3 { -1 } else { 0 }
        } else if kind == 2 || matches!(s.eyes, "flatEyes" | "peekOpen") {
            0
        } else {
            1
        };
        layer(
            if loaf { "k.eyes" } else { "c.eyes" },
            s.eyes,
            s.eye_dx,
            sink + s.eye_dy + eye_y,
        );
        if kind == 2 {
            for (g, k) in [("c.clawL", s.left), ("c.clawR", s.right)] {
                layer(
                    g,
                    k,
                    0,
                    sink + if k == "up" && s.body == "squash" {
                        2
                    } else {
                        0
                    },
                );
            }
        } else {
            layer(
                ["", "k.paws", "", "w.paws", "d.paws"][kind],
                s.paws,
                0,
                sink,
            )
        }
        if winter {
            let y = end - 1 + sink;
            for x in 3..13 {
                dot(x, y, [68, 94, 218, 255]);
            }
            dot(11, y, gold);
            dot(12, y + 1, [68, 94, 218, 255]);
            dot(13, y + 1 + (tick / 2 % 2) as i32, snow);
            if !pose.top_occupied
                && !matches!(
                    pose.act,
                    Act::Fire | Act::Siren | Act::Goal | Act::Dangle | Act::Flat
                )
                && [s.first, s.second]
                    .iter()
                    .all(|k| k.is_empty() || atlas::frame("p", k).1 >= head)
            {
                let y = head + sink - 1;
                for x in 3..13 {
                    dot(x, y, snow);
                    if (4..12).contains(&x) {
                        dot(x, y - 1, [68, 94, 218, 255]);
                    }
                }
                for x in 6..11 {
                    dot(x, y - 2, [68, 94, 218, 255])
                }
                dot(11, y - 3, snow);
            }
        }
        let axes = body.map(|b| {
            b.paint(
                color,
                inspect.width as i32,
                inspect.height as i32,
                &mut draw,
            )
        });
        let mut dot = draw;
        for (group, name) in [
            ("p", s.first),
            ("p", s.second),
            (if s.symbol == "smoke" { "p" } else { "s" }, s.symbol),
        ] {
            if name.is_empty() {
                continue;
            }
            let mut dx = 0;
            let mut dy = if kind == 2 && pose.act == Act::TaskLab && name == s.first {
                -1
            } else {
                0
            };
            if let Some([xs, ys]) = &axes {
                let (x, y, rows) = atlas::frame(group, name);
                let last = x + rows.iter().map(|r| r.len()).max().unwrap_or(1) as i32 - 1;
                dx = (xs.shift(x) + xs.shift(last) + 1).div_euclid(2);
                dy += ys.shift(y + rows.len() as i32 - 1);
            }
            paint_frame(&mut dot, &tint, group, name, dx, dy);
        }
        if chroma && (tick / 2) % 5 < 3 {
            let x = if tick / 2 % 10 < 5 { 2 } else { 13 };
            dot(x, -3, snow);
            if tick / 2 % 5 == 1 {
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    dot(x + dx, dy - 3, gold)
                }
            }
        }
        if inspect.ruler {
            for x in 0..16 {
                dot(x, 11, if x % 4 == 0 { gold } else { sky })
            }
            for y in 0..10 {
                dot(-1, y, if y % 4 == 0 { gold } else { sky })
            }
        }
        let mut dot = |x, y, c| dot(x + 2, y - 2, c);
        let ink_dark = ink;
        let paper = snow;
        let sway = tick % 4 / 2;
        if state == 8 {
            // Recording light and a scrolling strip of samples.
            for x in 0..11 {
                for y in 8..12 {
                    dot(x, y, ink_dark);
                }
                if x >= 4 {
                    let height = [1, 2, 1, 3, 2, 1][(tick + x as usize) % 6];
                    for y in 0..height {
                        dot(x, 10 - y, sky);
                    }
                }
            }
            for x in 1..3 {
                for y in 9..11 {
                    dot(
                        x,
                        y,
                        if sway == 0 {
                            [73, 81, 251, 255]
                        } else {
                            [107, 133, 255, 255]
                        },
                    );
                }
            }
        } else if state == 9 {
            // Clock hand and an outgoing packet, independent of the serial timer.
            let face = [
                (2, 7),
                (3, 7),
                (4, 8),
                (4, 9),
                (3, 10),
                (2, 10),
                (1, 9),
                (1, 8),
            ];
            for (i, (x, y)) in face.into_iter().enumerate() {
                dot(x, y, if i == tick % 8 { gold } else { ink_dark });
            }
            dot(2, 9, paper);
            let x = 6 + (tick % 4) as i32;
            for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                dot(x + dx, 9 + dy, gold);
            }
        }
    }
}

fn paint_frame(
    dot: &mut impl FnMut(i32, i32, [u8; 4]),
    tint: &impl Fn(u8, i32, i32) -> [u8; 4],
    group: &str,
    name: &str,
    dx: i32,
    dy: i32,
) {
    if name.is_empty() {
        return;
    }
    let (x, y, rows) = atlas::frame(group, name);
    for (j, row) in rows.iter().enumerate() {
        for (i, &ch) in row.iter().enumerate() {
            if ch != b'.' && ch != b' ' {
                let (u, v) = (x + dx + i as i32, y + dy + j as i32);
                dot(u, v, tint(ch, u, v));
            }
        }
    }
}

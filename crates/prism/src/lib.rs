mod alphabet;
pub mod companion;
pub mod config;
pub mod field;
pub mod motion;
pub mod glass;
pub mod scheduling;

#[test]
fn upstream_optics() {
    for line in include_str!("../optics.txt").lines() {
        let p: Vec<u32> = line
            .split_whitespace()
            .skip(1)
            .map(|v| v.parse().unwrap())
            .collect();
        if line.starts_with("glyph ") {
            assert_eq!(field::glyph_index(p[0], p[1], p[2]), p[3], "{line}");
        } else {
            let l = glass::Lens {
                width: p[0] as f32,
                height: p[1] as f32,
                radius: p[2] as f32,
                strength: 1.,
            };
            let [tx, ty, _, _] = l.sample(
                (p[5] as f32 + 0.5) / p[3] as f32,
                (p[6] as f32 + 0.5) / p[4] as f32,
            );
            for (i, v) in [tx, ty].into_iter().enumerate() {
                let u = (p[5 + i] as f32 + 0.5) / p[3 + i] as f32;
                let channel = (v - u) * p[i] as f32 * 255. / 22. + 128.;
                assert!((channel - p[7 + i] as f32).abs() < 0.51, "{line} {channel}");
            }
        }
    }
}

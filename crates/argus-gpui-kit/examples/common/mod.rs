use argus_gpui_kit::{controls::Controls, foundation::Colors};
use gpui_kit::*;
pub fn style() -> Controls {
    let color = |hex| Hsla::from(rgb(hex));
    let colors = Colors {
        ink: color(0xe6e8eb),
        muted: color(0xb9c2cc),
        faint: color(0xaab4c0),
        flyout: color(0x2d3238),
        layer: color(0x23282e),
        accent: color(0xffeb68),
        control_face: color(0x272b31),
        control_checked: color(0x40454b),
        stroke: color(0x3a4149),
        stroke_strong: color(0x505962),
        hover: hsla(0., 0., 1., 0.08),
        dark: true,
        background: color(0x181c21),
        control_edge: color(0x505962),
        control_hover: color(0x353b43),
        on_accent: color(0x17191c),
        press: color(0x373e47),
        danger: color(0xd74c55),
        on_danger: color(0xffffff),
    };
    Controls { colors, font: px }
}

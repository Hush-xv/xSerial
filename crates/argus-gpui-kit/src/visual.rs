use super::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Copy)]
pub struct Palette {
    pub muted: Hsla,
    pub ink: Hsla,
    pub faint: Hsla,
    pub hover: Hsla,
    pub accent: Hsla,
    pub layer: Hsla,
    pub stroke: Hsla,
    pub stroke_strong: Hsla,
    pub control_face: Hsla,
    pub control_checked: Hsla,
    pub flyout: Hsla,
    pub dark: bool,
    pub font: fn(f32) -> Pixels,
    pub text_run: fn(&str, FontWeight, &App) -> TextRun,
    pub icon: fn(&str, Hsla, f32) -> AnyElement,
    pub tooltip: fn(String, &mut Window, &mut App) -> AnyView,
    pub scrollbar: fn(&ScrollHandle, bool) -> AnyElement,
}
pub fn solid(color: Hsla) -> Hsla {
    Hsla { a: 1., ..color }
}
pub fn segment_face(p: Palette) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(px(4.))
        .border_1()
        .border_color(p.stroke)
        .child(div().size_full().rounded(px(3.)).bg(p.control_checked))
        .when(p.control_checked.a >= 1., |face| {
            face.shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.08),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            }])
        })
}

/// The space the panel's content keeps from its sides.
pub const PANEL_PAD: f32 = 14.;
/// The narrowest the column of the kinds' names gets (`Names`), and the
/// space between it and the options.
pub const KIND_COLUMN: f32 = 60.;
pub const KIND_GAP: f32 = 8.;
/// The dot in a kind's device's colour before its name, and the gap
/// between them.
pub const KIND_DOT: f32 = 7.;
pub const KIND_DOT_GAP: f32 = 7.;
/// A reading's chip: the space before its box, the box, the gap after it
/// (and before the tag of one the host has marked), and the space
/// after its name.
pub const CHIP_START: f32 = 7.;
pub const CHIP_BOX: f32 = 14.;
pub const CHIP_INNER_GAP: f32 = 5.;
pub const CHIP_END: f32 = 9.;
/// A style card's preview, logical pixels: half the panel's content less
/// the gap, the card's padding and its border.
pub const PREVIEW: [f32; 2] = [163., 44.];
/// The space a kind's row reaches past the options on either side and
/// keeps above and below them, for its tint while dragged; and the space
/// between rows, which with it makes 10.
pub const ROW_BLEED: f32 = 6.;
pub const ROW_PAD: f32 = 3.;
pub const ROW_GAP: f32 = 4.;
pub const CHIP_GAP: f32 = 6.;
#[derive(Clone, Copy)]
pub struct Names {
    pub column: Pixels,
    above: bool,
}

impl Names {
    pub fn of(model: &ConfigFlyoutModel, p: Palette, window: &Window, cx: &App) -> Self {
        let kinds = &model.groups;
        let options = || {
            kinds
                .iter()
                .flat_map(|kind| &kind.tabs)
                .flat_map(|device| &device.options)
        };
        // The names take the panel's text size; the others follow it.
        let size = (p.font)(13.);
        use gpui_kit::component::ActiveTheme as _;
        use std::{
            cell::Cell,
            hash::{Hash, Hasher},
        };
        let mut key = std::hash::DefaultHasher::new();
        model.logical_width().to_bits().hash(&mut key);
        model.badge.hash(&mut key);
        for g in kinds {
            g.title.hash(&mut key);
        }
        f32::from(size).to_bits().hash(&mut key);
        cx.theme().font_family.hash(&mut key);
        for option in options() {
            (&option.text, option.marked).hash(&mut key);
        }
        let key = key.finish();
        thread_local! {
            static PANEL_NAMES: Cell<Option<(u64, Names)>> = const { Cell::new(None) };
        }
        if let Some((measured, names)) = PANEL_NAMES.get()
            && measured == key
        {
            return names;
        }
        let width = |text: &str, size: Pixels, weight: FontWeight| {
            let run = (p.text_run)(text, weight, cx);
            window
                .text_system()
                .layout_line(text, size, &[run], None)
                .width
        };
        let longest = kinds
            .iter()
            .map(|group| width(&group.title, size, FontWeight::SEMIBOLD))
            .fold(px(0.), Pixels::max);
        // A pixel more, as the layout rounds the column to device pixels.
        let column = (longest + px(KIND_DOT + KIND_DOT_GAP + 1.))
            .ceil()
            .max(px(KIND_COLUMN));
        let tag = width(&model.badge, (p.font)(11.), FontWeight::NORMAL) + px(CHIP_INNER_GAP);
        let widest = options()
            .map(|option| {
                let text = width(&option.text, (p.font)(12.5), FontWeight::NORMAL);
                if option.marked { text + tag } else { text }
            })
            .fold(px(0.), Pixels::max)
            + px(1. + CHIP_START + CHIP_BOX + CHIP_INNER_GAP + CHIP_END + 1.);
        let room = px(model.logical_width() - 2. * PANEL_PAD) - column - px(KIND_GAP);
        let names = Names {
            column,
            above: widest > room,
        };
        PANEL_NAMES.set(Some((key, names)));
        names
    }

    /// A kind's `name` and the `rest` of its row: beside it in the names'
    /// column, or below it, in line with the name's text.
    pub fn place(self, name: impl IntoElement, rest: Div) -> Div {
        if self.above {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(name)
                .child(rest.pl(px(KIND_DOT + KIND_DOT_GAP)))
        } else {
            div()
                .flex()
                .gap(px(KIND_GAP))
                .child(name)
                .child(rest.flex_1().min_w_0())
        }
    }
}

/// A kind's name, its device's colour beside it, in the names' `column`.
pub fn kind_name<E: Styled + ParentElement>(base: E, kind: &Group, column: Pixels) -> E {
    base.w(column)
        .flex_shrink_0()
        .h(px(28.))
        .flex()
        .items_center()
        .gap(px(KIND_DOT_GAP))
        .child(
            div()
                .size(px(KIND_DOT))
                .flex_shrink_0()
                .rounded_full()
                .bg(kind.tone),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(kind.title.clone()),
        )
}

/// A reading's chip as it looks: a box checked in its device's colour, and
/// its name. One chosen that the host has no room for is dashed and
/// quieter, and says so.
pub fn chip_face<E: Styled + ParentElement + IntoElement>(
    base: E,
    option: &Chip,
    tone: Hsla,
    p: Palette,
    badge: &str,
) -> E {
    let (on, cut) = (option.on, option.marked);
    let check = div()
        .size(px(CHIP_BOX))
        .flex_shrink_0()
        .rounded(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .map(|check| {
            if on {
                check
                    .bg(if cut { tone.opacity(0.55) } else { tone })
                    .child((p.icon)("CheckIcon", solid(p.flyout), 11.))
            } else {
                check.border_1().border_color(p.stroke_strong)
            }
        });
    let tag = cut.then(|| {
        div()
            .text_size((p.font)(11.))
            .text_color(p.faint)
            .child(badge.to_owned())
    });
    // `Names` measures the widest chip from these.
    base.h(px(28.))
        .pl(px(CHIP_START))
        .pr(px(CHIP_END))
        .rounded(px(6.))
        .border_1()
        .when(cut, |chip| chip.border_dashed())
        .border_color(if cut {
            tone.opacity(0.8)
        } else if on {
            tone.opacity(0.5)
        } else {
            p.stroke_strong
        })
        .when(on && !cut, |chip| chip.bg(tone.opacity(0.15)))
        .when(!on, |chip| chip.bg(p.control_face))
        .when(cut, |chip| chip.text_color(p.muted))
        .flex()
        .items_center()
        .gap(px(CHIP_INNER_GAP))
        .text_size((p.font)(12.5))
        .child(check)
        .child(option.text.clone())
        .children(tag)
}

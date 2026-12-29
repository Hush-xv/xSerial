//! Reasonix-Desktop frontend.rs adapted for xSerial logical placement.
//! Product exit, idle frame cap and data protection remain unchanged.
use super::*;
pub(super) fn options(saved: Layout, cx: &mut App) -> WindowOptions {
    let display = cx
        .displays()
        .into_iter()
        .find(|d| {
            saved
                .origin
                .is_some_and(|[x, y]| d.visible_bounds().contains(&point(px(x), px(y))))
        })
        .or_else(|| cx.primary_display());
    let minimum = size(px(960.), px(600.));
    // Keep the minimum within the work area on small or high-DPI displays.
    let minimum = display.as_ref().map_or(minimum, |display| {
        minimum.min(&display.visible_bounds().size)
    });
    let mut size = size(
        px(saved.width.clamp(960., 16384.)),
        px(saved.height.clamp(600., 16384.)),
    );
    if let Some(screen) = &display {
        size = size.min(&screen.visible_bounds().size);
    }
    let mut bounds = display.as_ref().map_or_else(
        || Bounds::centered(None, size, cx),
        |screen| {
            let area = screen.visible_bounds();
            Bounds::new(
                area.origin
                    + point(
                        (area.size.width - size.width) / 2.,
                        (area.size.height - size.height) / 2.,
                    ),
                size,
            )
        },
    );
    if let Some([x, y]) = saved.origin {
        let origin = point(px(x), px(y));
        if cx.displays().iter().any(|d| {
            let screen = d.visible_bounds();
            screen.contains(&origin)
                && screen.contains(&point(origin.x + size.width - px(1.), origin.y + px(40.)))
        }) {
            bounds.origin = origin;
        }
    }
    WindowOptions {
        window_bounds: Some(if saved.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }),
        focus: true,
        show: true,
        app_id: Some("Reasonix.xSerial".into()),
        window_min_size: Some(minimum),
        ..TitleBar::window_options()
    }
}

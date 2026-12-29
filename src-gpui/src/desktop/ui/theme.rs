//! Reasonix-Desktop frontend/theme.rs curves, active preset state, and palette cache key.
use gpui_kit::Hsla;
use gpui_kit::component::ThemeMode;
use std::cell::Cell;

thread_local! {
    static ACTIVE: Cell<&'static str> = const { Cell::new("system") };
}

pub(super) fn set_active(id: &'static str) {
    ACTIVE.set(id);
}

pub(super) fn active() -> &'static str {
    ACTIVE.get()
}

pub(super) fn optical_preset(dark:bool)->&'static str{
    match active(){
        id @ ("crystal"|"alabaster"|"obsidian"|"warm")=>id,
        _ if dark=>"host-dark",
        _=>"host-light",
    }
}

pub(super) fn prism_enabled() -> bool {
    matches!(active(), "crystal" | "alabaster" | "obsidian" | "warm") || super::settings::host_effects()
}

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

/// Fluent's decelerating entrance curve.
pub fn ease_out(t: f32) -> f32 {
    bezier(0.1, 0.9, 0.2, 1., t)
}

/// Ease-out cubic entrance curve.
pub fn ease_enter(t: f32) -> f32 {
    bezier(0.33, 1., 0.68, 1., t)
}

/// Fluent's curve for elements moving between two places.
pub fn ease_move(t: f32) -> f32 {
    bezier(0.33, 0., 0.1, 1., t)
}

/// What a cached palette depends on: the preset ID, theme mode, accent, and base colors.
pub(super) type PaletteKey = (&'static str, ThemeMode, Hsla, Hsla, Hsla);

/// Per-key single-entry cache for palettes built on every frame.
pub(super) fn cached<T: Copy>(
    slot: &Cell<Option<(PaletteKey, T)>>,
    key: PaletteKey,
    build: impl FnOnce() -> T,
) -> T {
    if let Some((cached, value)) = slot.get()
        && cached == key
    {
        return value;
    }
    let value = build();
    slot.set(Some((key, value)));
    value
}

#[cfg(test)]
mod tests {
    use super::{PaletteKey, active, cached, ease_out, prism_enabled, set_active};
    use gpui_kit::component::ThemeMode;
    use gpui_kit::hsla;
    use std::cell::Cell;

    #[test]
    fn palette_cache_reuses_same_key_and_invalidates_on_preset_or_mode_change() {
        let slot: Cell<Option<(PaletteKey, u32)>> = Cell::new(None);
        let light = (
            "light",
            ThemeMode::Light,
            hsla(0.58, 0.9, 0.45, 1.),
            hsla(0., 0., 0.1, 1.),
            hsla(0., 0., 1., 1.),
        );
        let crystal = (
            "crystal",
            ThemeMode::Light,
            hsla(0.58, 0.9, 0.45, 1.),
            hsla(0., 0., 0.1, 1.),
            hsla(0., 0., 1., 1.),
        );
        let dark = (
            "obsidian",
            ThemeMode::Dark,
            hsla(0.58, 0.9, 0.65, 1.),
            hsla(0., 0., 0.95, 1.),
            hsla(0., 0., 0.08, 1.),
        );
        let mut builds = 0u32;
        assert_eq!(cached(&slot, light, || { builds += 1; builds }), 1);
        assert_eq!(cached(&slot, light, || { builds += 1; builds }), 1);
        assert_eq!(cached(&slot, crystal, || { builds += 1; builds }), 2);
        assert_eq!(cached(&slot, dark, || { builds += 1; builds }), 3);
        assert_eq!(cached(&slot, dark, || { builds += 1; builds }), 3);
    }

    #[test]
    fn prism_flag_tracks_active_preset() {
        for id in ["system", "light", "dark"] {
            set_active(id);
            assert_eq!(active(), id);
            assert!(!prism_enabled());
        }
        for id in ["crystal", "alabaster", "obsidian", "warm"] {
            set_active(id);
            assert_eq!(active(), id);
            assert!(prism_enabled());
        }
        set_active("system");
    }

    #[test]
    fn ease_out_endpoints_and_monotonicity() {
        assert!((ease_out(0.) - 0.).abs() < 1e-4);
        assert!((ease_out(1.) - 1.).abs() < 1e-4);
        assert!(ease_out(0.5) > 0.5);
    }
}

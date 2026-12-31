//! High-performance multi-threaded waveform raster engine & GPU texture cache,
//! ported from Reasonix-Desktop `frontend/charts`.
mod cache;
pub(crate) mod raster;

pub(crate) use cache::{paint_prepared, prepare_cached};
pub(crate) use raster::{RasterInput, RasterLane};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Divide the tint budget within a track, including the first trace.
pub(super) fn waveform_fill(dark: bool, traces: usize) -> f32 {
    let peak = if dark { 0.18 } else { 0.14 };
    peak / traces.max(1) as f32
}

pub(crate) fn hash_id(tag: &str, id: u64) -> u64 {
    let mut h = DefaultHasher::new();
    tag.hash(&mut h);
    id.hash(&mut h);
    h.finish()
}

pub(crate) fn raster_density(window: &gpui_kit::Window, width: f32, height: f32) -> f32 {
    let scale = window.scale_factor().max(1.0);
    // Keep crisp supersampling for small sparklines; use native device scale for large viewports.
    if width * height * scale * scale >= 512. * 512. {
        scale
    } else {
        (scale * 1.5).min(2.0)
    }
}

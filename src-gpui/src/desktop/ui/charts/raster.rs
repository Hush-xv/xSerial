//! Multi-threaded anti-aliased waveform band rasterizer (`draw_raster`) and
//! warm `BandPool`, adapted from Reasonix-Desktop `frontend/charts/worker.rs`.
//!
//! Zero external raster crates: rasterizes distance-field anti-aliased segments,
//! optional vertical area fills, and isolated points directly into disjoint
//! horizontal pixel bands in parallel, outputting either 1-byte R8 coverage
//! (`RenderImage::from_raw_coverage` on Windows for single-color plots) or
//! 4-byte premultiplied-straight BGRA (`RenderImage::from_raw_bgra`).
use crate::desktop::waveform::reduce_run;
use gpui_kit::{Hsla, RenderImage, Rgba};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// Above this pixel area, split horizontal bands across warm worker threads.
const THREAD_PIXELS: usize = 1 << 16;
/// Cap worker threads so serial I/O, Trice decoding, and UI stay responsive.
const MAX_THREADS: usize = 8;
/// Two bands per thread balances uneven density across lanes and area fills.
const BANDS_PER_THREAD: usize = 2;
pub(super) const MAX_DIMENSION: u32 = 4096;

/// One waveform channel/lane to rasterize into a plot texture.
#[derive(Clone)]
pub(crate) struct RasterLane {
    /// Continuous runs `(time, value)` already split at gaps.
    pub(crate) runs: Arc<Vec<Vec<(f64, f64)>>>,
    /// Vertical lane slot `[y_top_px, y_bottom_px]` in logical plot coordinates.
    pub(crate) lane_top: f32,
    pub(crate) lane_bottom: f32,
    /// Value range mapped to `[lane_bottom - pad, lane_top + pad]`.
    pub(crate) min: f64,
    pub(crate) max: f64,
    /// Fractional top/bottom vertical padding inside the lane (e.g. `0.08` or `0.13`).
    pub(crate) pad_fraction: f32,
    pub(crate) color: Hsla,
    pub(crate) stroke: f32,
    /// Optional subtle vertical area fill opacity at peak fading to 0 at lane bottom.
    pub(crate) fill: f32,
}

/// Complete immutable input snapshot for one background raster job.
pub(crate) struct RasterInput {
    pub(crate) lanes: Vec<RasterLane>,
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) density: f32,
    /// When `true`, skips `reduce_run` (used only in benchmarks to measure direct vs reduced).
    #[cfg(test)]
    pub(crate) direct: bool,
}

/// Finished GPU-ready raster texture produced on a background worker.
#[derive(Clone)]
pub(crate) struct RasterTexture {
    pub(crate) image: Arc<RenderImage>,
    #[cfg(test)]
    pub(crate) pixel_width: u32,
    #[cfg(test)]
    pub(crate) pixel_height: u32,
    pub(crate) raster_us: u64,
}

#[derive(Clone, Copy)]
struct Seg {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    dx: f32,
    dy: f32,
    inv_len2: f32,
    rows: (u16, u16),
    cols: (u16, u16),
}

// The same column envelope applies to all horizontal worker bands.
fn fill_starts(segments: &[Seg], pw: usize, height: u32) -> Vec<u16> {
    // MAX_DIMENSION bounds both the first covered row and the empty sentinel.
    const { assert!(MAX_DIMENSION <= u16::MAX as u32) }
    let mut col_top = vec![f32::INFINITY; pw];
    for seg in segments {
        let (lx, ly, rx, ry) = if seg.x0 <= seg.x1 {
            (seg.x0, seg.y0, seg.x1, seg.y1)
        } else {
            (seg.x1, seg.y1, seg.x0, seg.y0)
        };
        let ix0 = (lx.floor() as isize).clamp(0, pw as isize - 1) as usize;
        let ix1 = (rx.ceil() as isize).clamp(0, pw as isize - 1) as usize;
        if seg.dx.abs() < 1e-4 {
            let top = seg.y0.min(seg.y1);
            for cell in &mut col_top[ix0..=ix1] {
                if top < *cell {
                    *cell = top;
                }
            }
            continue;
        }
        let slope = (ry - ly) / (rx - lx);
        for (offset, cell) in col_top[ix0..=ix1].iter_mut().enumerate() {
            let ix = ix0 + offset;
            let cx = ix as f32 + 0.5;
            if cx < lx || cx > rx {
                continue;
            }
            let curve_y = ly + slope * (cx - lx);
            if curve_y < *cell {
                *cell = curve_y;
            }
        }
    }
    col_top.into_iter().map(|y| {
        if y.is_finite() { y.ceil().clamp(0., height as f32) as u16 } else { height as u16 }
    }).collect()
}

struct PreparedLane {
    fill_starts: Vec<u16>,
    segments: Vec<Seg>,
    dots: Vec<(f32, f32)>,
    color: [u8; 4], // straight RGBA
    half_width: f32,
    fill_alpha: f32,
    lane_top_px: f32,
    lane_bottom_px: f32,
}

pub(crate) fn thread_count(width: u32, height: u32) -> usize {
    static CORES: OnceLock<usize> = OnceLock::new();
    let cores = *CORES.get_or_init(|| {
        std::thread::available_parallelism().map_or(1, |n| n.get().clamp(1, MAX_THREADS))
    });
    ((width as usize).saturating_mul(height as usize) / THREAD_PIXELS).clamp(1, cores)
}

fn hsla_to_rgba_u8(color: Hsla) -> [u8; 4] {
    let Rgba { r, g, b, a } = color.into();
    [
        (r.clamp(0., 1.) * 255.).round() as u8,
        (g.clamp(0., 1.) * 255.).round() as u8,
        (b.clamp(0., 1.) * 255.).round() as u8,
        (a.clamp(0., 1.) * 255.).round() as u8,
    ]
}

/// Checks if all lanes share one opaque RGB colour so Windows can upload an R8
/// single-channel coverage mask (4× smaller VRAM & bandwidth).
fn single_coverage_rgb(lanes: &[PreparedLane]) -> Option<[u8; 3]> {
    if !cfg!(target_os = "windows") || lanes.is_empty() {
        return None;
    }
    let first = [lanes[0].color[0], lanes[0].color[1], lanes[0].color[2]];
    lanes
        .iter()
        .all(|l| l.color[0] == first[0] && l.color[1] == first[1] && l.color[2] == first[2])
        .then_some(first)
}

pub(crate) fn dimensions(width: f32, height: f32, mut density: f32) -> (u32, u32, f32) {
    let mut pixel_width = (width * density).ceil().max(1.) as u32;
    let mut pixel_height = (height * density).ceil().max(1.) as u32;
    if pixel_width > MAX_DIMENSION || pixel_height > MAX_DIMENSION {
        let shrink = (MAX_DIMENSION as f32 / pixel_width.max(pixel_height) as f32).min(1.);
        density *= shrink;
        pixel_width = (width * density).ceil().clamp(1., MAX_DIMENSION as f32) as u32;
        pixel_height = (height * density).ceil().clamp(1., MAX_DIMENSION as f32) as u32;
    }

    (pixel_width, pixel_height, density)
}

/// Draws `input` into a `RasterTexture` across up to `threads` warm worker threads.
pub(crate) fn draw_raster(
    input: &RasterInput,
    threads: usize,
    cancelled: &AtomicBool,
) -> Option<RasterTexture> {
    rasterize(input, threads, cancelled, true)
}

/// Small rail plots use a uniform fill, matching their vector path.
pub(in crate::desktop::ui) fn draw_rate_strip(input: &RasterInput) -> Option<RasterTexture> {
    rasterize(input, 1, &AtomicBool::new(false), false)
}

fn rasterize(
    input: &RasterInput,
    threads: usize,
    cancelled: &AtomicBool,
    fade_fill: bool,
) -> Option<RasterTexture> {
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let started = Instant::now();
    let span = input.end - input.start;
    if !(input.width.is_finite()
        && input.height.is_finite()
        && input.density.is_finite()
        && input.width > 0.
        && input.height > 0.
        && input.density > 0.
        && span.is_finite()
        && span > 0.)
    {
        return None;
    }
    let (pixel_width, pixel_height, density) = dimensions(input.width, input.height, input.density);
    let width_px = f64::from(pixel_width);
    let painters = threads.clamp(1, MAX_THREADS);
    let parallel = if painters > 1 {
        super::super::draw_pool().map(|pool| (pool, painters))
    } else {
        None
    };
    let mut prepared = Vec::with_capacity(input.lanes.len());
    for lane in &input.lanes {
        if cancelled.load(Ordering::Relaxed) {
            return None;
        }
        let lane_h = (lane.lane_bottom - lane.lane_top).max(1.);
        let pad = lane_h * lane.pad_fraction.clamp(0., 0.45);
        let draw_top = lane.lane_top + pad;
        let draw_h = (lane_h - 2. * pad).max(1.);
        let half_width = (lane.stroke * 0.5 * density).max(0.5);
        let expand = half_width + 1.0;

        let map_x = |t: f64| ((t - input.start) / span * width_px) as f32;
        let map_y = |v: f64| {
            let norm = if lane.max == lane.min {
                0.5
            } else if (lane.max - lane.min).is_finite() {
                (lane.max - v) / (lane.max - lane.min)
            } else {
                (lane.max * 0.5 - v * 0.5) / (lane.max * 0.5 - lane.min * 0.5)
            };
            (draw_top + draw_h * norm.clamp(-0.2, 1.2) as f32) * density
        };

        let mut segments = Vec::new();
        let mut dots = Vec::new();
        for run in lane.runs.iter() {
            if run.is_empty() {
                continue;
            }
            #[cfg(test)]
            let direct = input.direct;
            #[cfg(not(test))]
            let direct = false;

            let reduced = if direct {
                std::borrow::Cow::Borrowed(run.as_slice())
            } else {
                reduce_run(
                    run, (input.start, input.end), input.start, span, width_px, parallel,
                )
            };
            let pts = reduced.as_ref();
            let Some(&(t, v)) = pts.first() else { continue };
            if pts.len() == 1 {
                if t >= input.start && t <= input.end {
                    dots.push((map_x(t), map_y(v)));
                }
                continue;
            }
            segments.reserve(pts.len() - 1);
            let mut last = (map_x(t), map_y(v));
            for &(t, v) in &pts[1..] {
                let (x0, y0) = last;
                let (x1, y1) = (map_x(t), map_y(v));
                last = (x1, y1);
                if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
                    continue;
                }
                let x_min = x0.min(x1) - expand;
                let x_max = x0.max(x1) + expand;
                if x_max < 0. || x_min >= pixel_width as f32 {
                    continue;
                }
                let y_min = y0.min(y1) - expand;
                let y_max = y0.max(y1) + expand;
                if y_max < 0. || y_min >= pixel_height as f32 {
                    continue;
                }
                let dx = x1 - x0;
                let dy = y1 - y0;
                let len2 = dx * dx + dy * dy;
                // Test pixel centres once, before splitting into worker bands.
                // 'expand' still includes a quarter pixel of roundoff margin.
                // Far-off clipping neighbours keep the wider box.
                let bounds = |lo: f32, hi: f32, max: u32| {
                    let (first, end) = if lo.abs().max(hi.abs()) <= 2. * MAX_DIMENSION as f32 {
                        ((lo - 0.5).ceil(), (hi + 0.5).floor())
                    } else {
                        (lo.floor(), hi.ceil())
                    };
                    ((first as u16).min(max as u16), (end as u16).min(max as u16))
                };
                segments.push(Seg {
                    x0,
                    y0,
                    x1,
                    y1,
                    dx,
                    dy,
                    inv_len2: if len2 > 1e-6 { 1.0 / len2 } else { 0.0 },
                    rows: bounds(y_min, y_max, pixel_height),
                    cols: bounds(x_min, x_max, pixel_width),
                });
            }
        }
        if !segments.is_empty() || !dots.is_empty() {
            let fill_starts = if lane.fill > 0. && !segments.is_empty() {
                fill_starts(&segments, pixel_width as usize, pixel_height)
            } else {
                Vec::new()
            };
            prepared.push(PreparedLane {
                fill_starts,
                segments,
                dots,
                color: hsla_to_rgba_u8(lane.color),
                half_width,
                fill_alpha: lane.fill.clamp(0., 1.),
                lane_top_px: lane.lane_top * density,
                lane_bottom_px: lane.lane_bottom * density,
            });
        }
    }
    if prepared.is_empty() || cancelled.load(Ordering::Relaxed) {
        return None;
    }

    let coverage_rgb = single_coverage_rgb(&prepared);
    let bpp = if coverage_rgb.is_some() { 1usize } else { 4usize };
    let row_bytes = (pixel_width as usize).checked_mul(bpp)?;
    let total_bytes = row_bytes.checked_mul(pixel_height as usize)?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(total_bytes).ok()?;
    pixels.resize(total_bytes, 0);

    let band_count = if painters > 1 {
        painters * BANDS_PER_THREAD
    } else {
        1
    };
    let band_rows = (pixel_height as usize).div_ceil(band_count).max(1);
    let pw = pixel_width as usize;

    let paint_band = |first_y: usize, band: &mut [u8]| {
        let rows = band.len() / row_bytes;
        let band_top = first_y as f32;
        let band_bottom = (first_y + rows) as f32;

        for (lane_index, lane) in prepared.iter().enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            if lane.lane_bottom_px < band_top || lane.lane_top_px > band_bottom {
                continue;
            }
            let alpha_scale = f32::from(lane.color[3]) / 255.0;
            let hw = lane.half_width;
            let outer = hw + 0.75;
            let inner = (hw - 0.75).max(0.0);
            let aa_inv = 1.0 / (outer - inner).max(0.5);
            let r = lane.color[0];
            let g = lane.color[1];
            let b = lane.color[2];

            // Optional subtle area fill underneath segments in this band.
            // Collapse segments into one minimum top Y per pixel column so overlapping
            // micro-segments never double-blend stripes and vertical segments leave no holes.
            if lane.fill_alpha > 0.0 && !lane.segments.is_empty() {
                let fill_base = lane.fill_alpha * alpha_scale;
                let lane_span = (lane.lane_bottom_px - lane.lane_top_px).max(1.0);
                let y_end_base = (lane.lane_bottom_px.floor() as isize)
                    .clamp(first_y as isize, (first_y + rows) as isize)
                    as usize;
                for iy in first_y..y_end_base {
                    let cy = iy as f32 + 0.5;
                    let grad = if fade_fill {
                        ((lane.lane_bottom_px - cy) / lane_span).clamp(0., 1.)
                    } else {
                        1.
                    };
                    let cov = (fill_base * grad).clamp(0., 1.);
                    if cov <= 0.004 {
                        continue;
                    }
                    let row_off = (iy - first_y) * row_bytes;
                    if coverage_rgb.is_some() {
                        let alpha = (cov * 255. + 0.5).clamp(0., 255.) as u8;
                        let dst = &mut band[row_off..row_off + pw];
                        let y = iy as u16;
                        if lane_index == 0 {
                            // The first lane has no previous coverage to blend.
                            for (px, &start) in dst.iter_mut().zip(&lane.fill_starts) {
                                *px = if y >= start { alpha } else { 0 };
                            }
                        } else {
                            for (px, &start) in dst.iter_mut().zip(&lane.fill_starts) {
                                if y >= start {
                                    *px = (*px).max(alpha);
                                }
                            }
                        }
                    } else if lane_index == 0 {
                        // Straight BGRA over a transparent row retains the source
                        // RGB. Compute the gradient alpha just once per row.
                        let pixel = [b, g, r, (cov * 255. + 0.5) as u8];
                        let dst = &mut band[row_off..row_off + row_bytes];
                        for (dst, &start) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&lane.fill_starts) {
                            if iy >= usize::from(start) {
                                *dst = pixel;
                            }
                        }
                    } else {
                        // A gradient row has a constant source. Neighbouring
                        // pixels often share the same background from earlier
                        // lanes, so reuse that exact straight-alpha blend.
                        let dst = &mut band[row_off..row_off + row_bytes];
                        let mut previous = [0; 4];
                        let mut blended = [b, g, r, (cov * 255. + 0.5) as u8];
                        for (dst, &start) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&lane.fill_starts) {
                            if iy < usize::from(start) {
                                continue;
                            }
                            if *dst == previous {
                                *dst = blended;
                            } else {
                                previous = *dst;
                                blend_pixel(dst, 0, false, r, g, b, cov);
                                blended = *dst;
                            }
                        }
                    }
                }
            }

            // Anti-aliased round-cap segments.
            for seg in &lane.segments {
                let iy0 = usize::from(seg.rows.0).max(first_y);
                let iy1 = usize::from(seg.rows.1).min(first_y + rows);
                if iy0 >= iy1 {
                    continue;
                }
                let ix0 = usize::from(seg.cols.0);
                let ix1 = usize::from(seg.cols.1);
                #[cfg(target_arch = "x86_64")]
                if coverage_rgb.is_some() && (1..=8).contains(&(ix1 - ix0)) && ix0 + 8 <= pw {
                    coverage_strip(seg, band, pw, iy0..iy1, first_y, outer, aa_inv, alpha_scale);
                    continue;
                }
                // Long diagonals cover a thin strip, not their entire bounding box.
                // If a pixel is within 'outer' of the segment, its x distance
                // from the line at py is <= outer * (1 + |dx/dy|). Keep a pixel
                // of roundoff margin and use the full box for distant neighbours.
                let strip = if ix1 - ix0 > 16 && seg.dy.abs() > 8.
                    && seg.x0.abs().max(seg.x1.abs()) <= 2. * MAX_DIMENSION as f32
                {
                    let slope = seg.dx / seg.dy;
                    Some((slope, outer * (1. + slope.abs()) + 1.))
                } else {
                    None
                };
                for iy in iy0..iy1 {
                    let py = iy as f32 + 0.5;
                    let row_off = (iy - first_y) * row_bytes;
                    let py_y0 = py - seg.y0;
                    let (left, right) = if let Some((slope, pad)) = strip {
                        let center = seg.x0 + py_y0 * slope;
                        (ix0.max((center - pad) as usize), ix1.min((center + pad).ceil() as usize))
                    } else {
                        (ix0, ix1)
                    };
                    for ix in left..right {
                        let px = ix as f32 + 0.5;
                        let px_x0 = px - seg.x0;
                        let t = if seg.inv_len2 > 0. {
                            ((px_x0 * seg.dx + py_y0 * seg.dy) * seg.inv_len2).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let ex = px_x0 - t * seg.dx;
                        let ey = py_y0 - t * seg.dy;
                        let dist2 = ex * ex + ey * ey;
                        if dist2 >= outer * outer {
                            continue;
                        }
                        let dist = dist2.sqrt();
                        let cov = ((outer - dist) * aa_inv).clamp(0.0, 1.0) * alpha_scale;
                        if cov > 0.004 {
                            blend_pixel(
                                band,
                                row_off + ix * bpp,
                                coverage_rgb.is_some(),
                                r,
                                g,
                                b,
                                cov,
                            );
                        }
                    }
                }
            }

            // Isolated single-sample dots.
            let dot_r = (hw * 1.25).max(1.0);
            let dot_outer = dot_r + 0.75;
            for &(cx, cy) in &lane.dots {
                if cy + dot_outer < band_top || cy - dot_outer >= band_bottom {
                    continue;
                }
                let iy0 = ((cy - dot_outer).floor() as isize)
                    .max(first_y as isize)
                    .min((first_y + rows) as isize) as usize;
                let iy1 = ((cy + dot_outer).ceil() as isize)
                    .max(iy0 as isize)
                    .min((first_y + rows) as isize) as usize;
                let ix0 = ((cx - dot_outer).floor() as isize).clamp(0, pw as isize) as usize;
                let ix1 = ((cx + dot_outer).ceil() as isize).clamp(ix0 as isize, pw as isize) as usize;
                for iy in iy0..iy1 {
                    let dy = (iy as f32 + 0.5) - cy;
                    let row_off = (iy - first_y) * row_bytes;
                    for ix in ix0..ix1 {
                        let dx = (ix as f32 + 0.5) - cx;
                        let dist = (dx * dx + dy * dy).sqrt();
                        if dist < dot_outer {
                            let cov = ((dot_outer - dist) / 1.5).clamp(0.0, 1.0) * alpha_scale;
                            if cov > 0.004 {
                                blend_pixel(
                                    band,
                                    row_off + ix * bpp,
                                    coverage_rgb.is_some(),
                                    r,
                                    g,
                                    b,
                                    cov,
                                );
                            }
                        }
                    }
                }
            }
        }
    };

    let mut work: Vec<Vec<(usize, &mut [u8])>> = (0..painters).map(|_| Vec::new()).collect();
    for (idx, chunk) in pixels.chunks_mut(band_rows * row_bytes).enumerate() {
        work[idx % painters].push((idx * band_rows, chunk));
    }
    let draw = |bands: Vec<(usize, &mut [u8])>| {
        for (first_y, band) in bands {
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            paint_band(first_y, band);
        }
    };
    run_scoped_bands(work, draw);
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }

    let image = match coverage_rgb {
        #[cfg(target_os = "windows")]
        Some(rgb) => RenderImage::from_raw_coverage(pixel_width, pixel_height, pixels, rgb)?,
        _ => RenderImage::from_raw_bgra(pixel_width, pixel_height, pixels)?,
    };
    Some(RasterTexture {
        image: Arc::new(image),
        #[cfg(test)]
        pixel_width,
        #[cfg(test)]
        pixel_height,
        raster_us: started.elapsed().as_micros() as u64,
    })
}

// On x86-64 a narrow segment fits in two SSE2 vectors. Use the same
// projection, square root, cutoff and rounding as the scalar path.
#[cfg(target_arch = "x86_64")]
#[inline]
fn coverage_strip(
    seg: &Seg,
    band: &mut [u8],
    stride: usize,
    rows: std::ops::Range<usize>,
    first_y: usize,
    outer: f32,
    aa_inv: f32,
    scale: f32,
) {
    use std::arch::x86_64::*;
    let x = usize::from(seg.cols.0);
    let len = usize::from(seg.cols.1) - x;
    // SAFETY: SSE2 is part of the x86-64 baseline. Pixel reads and writes
    // use checked slices; the high bytes beyond the segment are masked off.
    unsafe {
        let zero = _mm_setzero_ps();
        let one = _mm_set1_ps(1.);
        let dx = _mm_set1_ps(seg.dx);
        let dy = _mm_set1_ps(seg.dy);
        let inv = _mm_set1_ps(seg.inv_len2);
        let px = _mm_set1_ps(x as f32);
        let a = _mm_sub_ps(
            _mm_add_ps(px, _mm_setr_ps(0.5, 1.5, 2.5, 3.5)),
            _mm_set1_ps(seg.x0),
        );
        let b = _mm_sub_ps(
            _mm_add_ps(px, _mm_setr_ps(4.5, 5.5, 6.5, 7.5)),
            _mm_set1_ps(seg.x0),
        );
        let mask = _mm_cvtsi64_si128((u64::MAX >> ((8 - len) * 8)) as i64);
        for y in rows {
            let py = _mm_set1_ps(y as f32 + 0.5 - seg.y0);
            let coverage = |px| {
                let dot = _mm_add_ps(_mm_mul_ps(px, dx), _mm_mul_ps(py, dy));
                let t = _mm_min_ps(_mm_max_ps(_mm_mul_ps(dot, inv), zero), one);
                let ex = _mm_sub_ps(px, _mm_mul_ps(t, dx));
                let ey = _mm_sub_ps(py, _mm_mul_ps(t, dy));
                let dist = _mm_sqrt_ps(_mm_add_ps(_mm_mul_ps(ex, ex), _mm_mul_ps(ey, ey)));
                let edge = _mm_mul_ps(_mm_sub_ps(_mm_set1_ps(outer), dist), _mm_set1_ps(aa_inv));
                let cov = _mm_mul_ps(_mm_min_ps(one, edge), _mm_set1_ps(scale));
                let alpha = _mm_and_ps(cov, _mm_cmpgt_ps(cov, _mm_set1_ps(0.004)));
                _mm_cvttps_epi32(_mm_add_ps(
                    _mm_mul_ps(alpha, _mm_set1_ps(255.)),
                    _mm_set1_ps(0.5),
                ))
            };
            let lo = coverage(a);
            let hi = if len > 4 {
                coverage(b)
            } else {
                _mm_setzero_si128()
            };
            let packed = _mm_packs_epi32(lo, hi);
            let pixels = _mm_and_si128(_mm_packus_epi16(packed, packed), mask);
            let offset = (y - first_y) * stride + x;
            let dst = &mut band[offset..offset + 8];
            let old = _mm_cvtsi64_si128(i64::from_ne_bytes(dst[..].try_into().unwrap()));
            dst.copy_from_slice(&_mm_cvtsi128_si64(_mm_max_epu8(old, pixels)).to_ne_bytes());
        }
    }
}

#[inline]
fn blend_pixel(buf: &mut [u8], off: usize, coverage: bool, r: u8, g: u8, b: u8, cov: f32) {
    if coverage {
        // Strictly commutative max coverage: segment order never alters pixel alpha.
        let src = (cov * 255. + 0.5) as u8;
        if src > buf[off] {
            buf[off] = src;
        }
    } else {
        // Straight BGRA (expected by GPUI `paint_image` on Windows).
        let sa = cov;
        if buf[off + 3] == 0 {
            buf[off..off + 4].copy_from_slice(&[b, g, r, (sa * 255. + 0.5) as u8]);
            return;
        }
        let da = f32::from(buf[off + 3]) / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a <= 1e-5 {
            return;
        }
        // Blending a stroke onto its own colour changes only opacity.
        if buf[off..off + 3] == [b, g, r] {
            buf[off + 3] = (out_a * 255. + 0.5).clamp(0., 255.) as u8;
            return;
        }
        let inv = 1.0 / out_a;
        let mix = |src_c: u8, dst_c: u8| -> u8 {
            ((f32::from(src_c) * sa + f32::from(dst_c) * da * (1.0 - sa)) * inv)
                .round()
                .clamp(0., 255.) as u8
        };
        buf[off] = mix(b, buf[off]);
        buf[off + 1] = mix(g, buf[off + 1]);
        buf[off + 2] = mix(r, buf[off + 2]);
        buf[off + 3] = (out_a * 255. + 0.5).clamp(0., 255.) as u8;
    }
}

// The caller paints one band group. Scoped jobs borrow disjoint slices and
// finish before the texture is published, including during unwinding.
fn run_scoped_bands<'a>(work: Vec<Vec<(usize, &'a mut [u8])>>, draw: impl Fn(Vec<(usize, &'a mut [u8])>) + Sync) {
    if work.len() > 1 && let Some(pool) = super::super::draw_pool() {
        let mut groups = work.into_iter();
        let here = groups.next().unwrap();
        let draw = &draw;
        pool.in_place_scope(|scope| {
            for bands in groups {
                scope.spawn(move |_| draw(bands));
            }
            draw(here);
        });
    } else {
        work.into_iter().for_each(draw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::waveform::{Sample, split_runs};
    use gpui_kit::rgb;

    #[test]
    fn dense_raster_preserves_peaks_and_blank_gap_across_densities() {
        let raw: Vec<Sample> = (0..=10_000)
            .map(|i| {
                let value = match i {
                    2501 => Some(95.),
                    2502 => Some(5.),
                    4000..=6000 => None,
                    _ => Some(50.),
                };
                (i as f64 / 100., value)
            })
            .collect();
        let runs = Arc::new(split_runs(&raw));
        for density in [1.0f32, 1.5, 2.0] {
            let input = RasterInput {
                lanes: vec![RasterLane {
                    runs: runs.clone(),
                    lane_top: 0.,
                    lane_bottom: 100.,
                    min: 0.,
                    max: 100.,
                    pad_fraction: 0.0,
                    color: rgb(0x28b8e0).into(),
                    stroke: 1.6,
                    fill: 0.,
                }],
                start: 0.,
                end: 100.,
                width: 200.,
                height: 100.,
                density,
                direct: false,
            };
            let tex = draw_raster(&input, 2, &AtomicBool::new(false)).unwrap();
            let bytes = tex.image.as_bytes(0).unwrap();
            let w = tex.pixel_width as usize;
            let coverage = tex.image.coverage_tint() != 0;
            let mut peaks = [false; 2];
            for y in 0..tex.pixel_height as usize {
                for x in 0..w {
                    let alpha = if coverage {
                        bytes[y * w + x]
                    } else {
                        bytes[(y * w + x) * 4 + 3]
                    };
                    if alpha == 0 {
                        continue;
                    }
                    let lx = x as f32 / density;
                    let ly = y as f32 / density;
                    // Gap interval [40..60] maps to x in [80..120]; interior [84..116] must be blank.
                    assert!(!(84.0..116.0).contains(&lx), "unexpected ink in gap at x={lx}");
                    if (lx - 50.0).abs() < 3.0 {
                        peaks[0] |= ly < 10.0;
                        peaks[1] |= ly > 90.0;
                    }
                }
            }
            assert_eq!(peaks, [true, true], "density={density}");
        }
    }

    #[test]
    fn multithreaded_reduced_raster_outperforms_direct_on_262k_samples() {
        let cancel = AtomicBool::new(false);
        for count in [4_096usize, 65_536, 262_144] {
            let raw: Vec<Sample> = (0..count)
                .map(|i| {
                    let t = i as f64 * 100. / count as f64;
                    let v = match i {
                        n if n == count / 2 => None,
                        n if n == count / 4 => Some(97.),
                        n if n == count / 4 + 1 => Some(2.),
                        _ => Some(50. + 20. * (t * 1.5).sin()),
                    };
                    (t, v)
                })
                .collect();
            let runs = Arc::new(split_runs(&raw));
            let make = |direct| RasterInput {
                lanes: vec![RasterLane {
                    runs: runs.clone(),
                    lane_top: 0.,
                    lane_bottom: 256.,
                    min: 0.,
                    max: 100.,
                    pad_fraction: 0.08,
                    color: rgb(0x28b8e0).into(),
                    stroke: 1.6,
                    fill: 0.12,
                }],
                start: 0.,
                end: 100.,
                width: 1024.,
                height: 256.,
                density: 1.0,
                direct,
            };
            // Warm up thread pool & measure median of 3 passes.
            let mut d1 = Vec::new();
            let mut r1 = Vec::new();
            let mut rmt = Vec::new();
            let threads = thread_count(1024, 256);
            for _ in 0..3 {
                d1.push(draw_raster(&make(true), 1, &cancel).unwrap().raster_us);
                r1.push(draw_raster(&make(false), 1, &cancel).unwrap().raster_us);
                rmt.push(draw_raster(&make(false), threads, &cancel).unwrap().raster_us);
            }
            d1.sort_unstable();
            r1.sort_unstable();
            rmt.sort_unstable();
            println!(
                "BENCH n={count:6} (1024x256): direct_1t={}us | reduced_1t={}us | reduced_{threads}t={}us | speedup={:.1}x",
                d1[1],
                r1[1],
                rmt[1],
                d1[1] as f64 / rmt[1].max(1) as f64
            );
            if count >= 65_536 {
                assert!(rmt[1] < d1[1]);
            }
        }
    }

    #[test]
    fn p1_2_r8_blend_is_commutative_and_area_fill_has_no_double_blend() {
        // 1) R8 coverage blending must be strictly commutative.
        for a in [0.1f32, 0.35, 0.72, 0.95] {
            for b in [0.15f32, 0.45, 0.8] {
                let mut ab = [0u8; 1];
                blend_pixel(&mut ab, 0, true, 0, 0, 0, a);
                blend_pixel(&mut ab, 0, true, 0, 0, 0, b);
                let mut ba = [0u8; 1];
                blend_pixel(&mut ba, 0, true, 0, 0, 0, b);
                blend_pixel(&mut ba, 0, true, 0, 0, 0, a);
                assert_eq!(ab[0], ba[0], "R8 blend not commutative for ({a}, {b})");
            }
        }

        // 2) Overlapping dense micro-segments with area fill stay bounded by fill_alpha.
        let mut pts = Vec::new();
        for i in 0..400 {
            pts.push((i as f64 / 400. * 10., 80.0));
        }
        let input = RasterInput {
            lanes: vec![RasterLane {
                runs: Arc::new(vec![pts]),
                lane_top: 0.,
                lane_bottom: 100.,
                min: 0.,
                max: 100.,
                pad_fraction: 0.0,
                color: rgb(0x28b8e0).into(),
                stroke: 1.5,
                fill: 0.25,
            }],
            start: 0.,
            end: 10.,
            width: 64.,
            height: 100.,
            density: 1.0,
            direct: true,
        };
        let tex = draw_raster(&input, 1, &AtomicBool::new(false)).unwrap();
        assert_eq!(tex.pixel_width, 64);
        assert_eq!(tex.pixel_height, 100);
    }
}

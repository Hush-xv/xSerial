//! Static chrome masks and independent optical surfaces for the four Prism themes.
//! Log text and selection always paint above a dedicated reading surface.
use super::{Palette, theme};
use gpui_kit::gpui::{
    Image, ImageFormat, IntoElement, ObjectFit, ParentElement, Pixels, Styled, StyledImage, div,
    hsla, img,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

mod optics;
pub(super) mod bond;
pub(super) mod feedback;
pub(super) mod caret;
use prism_core::field;
mod media;
use prism_core::companion;
pub(super) use optics::{Optics, Scene, Zone, Task, surface, accent, frost,preview_colors};

/// Tint only container fills. Keep semantic colors, controls and popups opaque.
pub(super) fn scene_tile(index:usize)->Arc<gpui_kit::gpui::RenderImage>{
 use gpui_kit::gpui::RenderImage;
 thread_local! {static TILES:[std::cell::OnceCell<Arc<RenderImage>>;6]=[const{std::cell::OnceCell::new()};6];}
 TILES.with(|tiles|tiles[index-1].get_or_init(||{
 let mut pixels=(*thumbnail(index,0).expect("built-in scene")).clone();
 for p in pixels.pixels_mut(){p.0.swap(0,2);}
 Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
 }).clone())
}

pub(super) fn popup_radius(base:f32)->Pixels{
    let o=super::settings::optics();
    gpui_kit::gpui::px(if theme::prism_enabled() && o.mode!=0 {base*[0.72,1.,1.25][o.corner]}else{base})
}
pub(super) fn panel(color: gpui_kit::Hsla, opacity: f32) -> gpui_kit::Hsla {
    if !theme::prism_enabled() { return color; }
    let o=effective(super::settings::optics());
    if o.mode == 0 || o.material == 2 { return color; }
    let opacity = if o.panel >= 56 {
        opacity + (1. - opacity) * (o.panel - 56) as f32 / 44.
    } else {
        opacity * o.panel as f32 / 56.
    };
    color.opacity(if o.material == 1 { opacity + (1. - opacity) * 0.48 } else { opacity })
}
pub(super) use media::{load_spectrum,WALLS, keep_local, import, register, contains, thumbnail};

fn beams(id: &str) -> (u32, u32) {
    match id {
        "obsidian" => (0x3999eb, 0x966cf6),
        "warm" => (0xd68942, 0xe85a51),
        "crystal" => (0x66d2ed, 0x9d8beb),
        "alabaster" => (0xf5bc71, 0xe8917a),
        _ => (0x66d2ed, 0x9d8beb),
    }
}

/// Encodes an RGBA8 pixel buffer into a valid uncompressed PNG (zero extra crates).
fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let stride = (width as usize) * 4;
    let raw_len = (stride + 1) * (height as usize);
    let mut raw = Vec::with_capacity(raw_len);
    for row in rgba.chunks_exact(stride) {
        raw.push(0); // filter type 0 (None)
        raw.extend_from_slice(row);
    }

    // Wrap raw scanlines in valid zlib stream with stored (non-compressed) deflate blocks.
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.push(0x78); // CMF: deflate, 32K window
    zlib.push(0x01); // FLG: no preset dict, FCHECK valid for 0x7801
    let mut offset = 0usize;
    while offset < raw.len() {
        let remain = raw.len() - offset;
        let len = remain.min(65535);
        let is_final = offset + len == raw.len();
        zlib.push(u8::from(is_final));
        let l16 = len as u16;
        zlib.extend_from_slice(&l16.to_le_bytes());
        zlib.extend_from_slice(&(!l16).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + len]);
        offset += len;
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in &raw {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    let adler = (s2 << 16) | s1;
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let write_chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32fast::hash(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    };
    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // RGBA
    write_chunk(&mut png, b"IHDR", &ihdr);
    write_chunk(&mut png, b"IDAT", &zlib);
    write_chunk(&mut png, b"IEND", &[]);
    png
}

fn generate_light_png(preset: &str, workspace: bool) -> Vec<u8> {
    let (beam, reflex) = beams(preset);
    let width = 192u32;
    let height = if workspace { 112u32 } else { 32u32 };
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let v = (2. * y as f32 + 0.5) / (2 * height - 1) as f32;
        for x in 0..width {
            let u = (2. * x as f32 + 0.5) / 383.;
            let bloom = |cx: f32, cy: f32, rx: f32, ry: f32| {
                let dx = (u - cx) / rx;
                let dy = (v - cy) / ry;
                (1. - dx * dx - dy * dy).max(0.).powi(3)
            };
            let (a, b) = if workspace {
                (
                    0.43 * bloom(0.35, 0.105, 0.54, 0.36) + 0.19 * bloom(0.05, 1., 0.5, 0.65),
                    0.36 * bloom(0.82, 0.11, 0.46, 0.38) + 0.22 * bloom(0.94, 0.92, 0.55, 0.66),
                )
            } else {
                (
                    0.34 * bloom(0.32, 0., 0.55, 1.6),
                    0.29 * bloom(0.88, 0.1, 0.51, 1.55),
                )
            };
            let sum = (a + b).max(0.00001);
            let channel = |shift: u32| {
                let c = |rgb: u32| ((rgb >> shift) & 255) as f32;
                ((c(beam) * a + c(reflex) * b) / sum).round().clamp(0., 255.) as u8
            };
            let alpha = ((a + b).clamp(0., 1.) * 255.).round() as u8;
            // PNG uses straight RGBA byte order.
            rgba.extend_from_slice(&[channel(16), channel(8), channel(0), alpha]);
        }
    }
    encode_rgba_png(width, height, &rgba)
}

// Two small cached masks per preset, independent of window size and sample rate.
fn light(preset: &'static str, workspace: bool) -> Arc<Image> {
    thread_local! {
        static LIGHTS: RefCell<HashMap<(&'static str, bool), Arc<Image>>> = RefCell::new(HashMap::new());
    }
    LIGHTS.with_borrow_mut(|cache| {
        cache
            .entry((preset, workspace))
            .or_insert_with(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    generate_light_png(preset, workspace),
                ))
            })
            .clone()
    })
}

impl Palette {

    pub(super) fn prism_edge(&self, radius: Pixels, strength: f32) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .child(
                img(light(theme::active(), false))
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .rounded(radius)
                    .opacity(strength),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .border_t_1()
                    .border_color(hsla(0., 0., 1., if self.dark { 0.15 } else { 0.85 })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prism_light_generates_valid_png_and_caches_per_preset() {
        for preset in ["crystal", "alabaster", "obsidian", "warm"] {
            let sky_bytes = generate_light_png(preset, true);
            assert_eq!(&sky_bytes[..8], b"\x89PNG\r\n\x1a\n");
            assert_eq!(&sky_bytes[12..16], b"IHDR");
            assert_eq!(u32::from_be_bytes(sky_bytes[16..20].try_into().unwrap()), 192);
            assert_eq!(u32::from_be_bytes(sky_bytes[20..24].try_into().unwrap()), 112);
            assert_eq!(&sky_bytes[sky_bytes.len() - 8..sky_bytes.len() - 4], b"IEND");

            let a = light(preset, true);
            let b = light(preset, true);
            assert!(Arc::ptr_eq(&a, &b));

            let edge = light(preset, false);
            assert!(!Arc::ptr_eq(&a, &edge));
        }
    }
}

// Keep the saved glass preset intact when Windows disables translucent surfaces.
pub(super) fn effective(mut o:Optics)->Optics {
    if !o.wall_enabled || o.mode==0 { o.wallpaper=0; }
    if !o.liquid_glass || o.mode==1 { o.glass=0; }
    if o.tone!=0 { o.tint=false; }
    #[cfg(windows)]
    if o.mode!=0 && o.system_transparency && reduced_transparency() {o.material=2;}
    o
}
#[cfg(windows)]
fn reduced_transparency()->bool{
    use windows::{Win32::System::Registry::*,core::w};
    use std::time::{Instant,Duration};
    thread_local!{static LAST:std::cell::Cell<Option<(Instant,bool)>>=const{std::cell::Cell::new(None)};}
    LAST.with(|last|{
        if let Some((at,result))=last.get() && at.elapsed()<Duration::from_secs(2){return result;}
        let mut value=1u32;
        let mut bytes=4u32;
        // SAFETY: read one DWORD into a live, correctly aligned four-byte buffer.
        let result=unsafe{RegGetValueW(HKEY_CURRENT_USER,w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),RRF_RT_REG_DWORD,None,Some((&mut value as *mut u32).cast()),Some(&mut bytes))}.is_ok() && value==0;
        last.set(Some((Instant::now(),result)));
        result
    })
}

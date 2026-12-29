//! Decode selected local files off the UI thread. Playback uses a bounded queue and suspends when the consumer stops.
use super::optics::mix;
use image::{AnimationDecoder, RgbaImage};
use std::{cell::RefCell, io::Cursor, path::Path, sync::Arc, time::Instant};
#[cfg(windows)]
mod video;

pub use prism_core::config::{LOCAL, WALLS};
mod landscape;
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering},
};
static TILES: [OnceLock<Film>; 6] = [const { OnceLock::new() }; 6];
fn tile(index: usize) -> &'static Film {
    TILES[index - 1].get_or_init(|| {
        let poster = Arc::new(landscape::render(index, 336));
        Film {
            palette: palette(&poster),
            poster,
            stream: None,
        }
    })
}
pub(in crate::desktop::ui) fn thumbnail(index: usize, key: u64) -> Option<Arc<RgbaImage>> {
    match index {
        1..=6 => Some(tile(index).poster.clone()),
        7 => spectrum_film().map(|f| f.poster.clone()),
        LOCAL => film(key).map(|f| f.poster.clone()),
        _ => None,
    }
}
pub(in crate::desktop::ui) struct Film {
    poster: Arc<RgbaImage>,
    stream: Option<Stream>,
    palette: [[u32; 4]; 2],
}
impl Film {
    pub(in crate::desktop::ui) fn small_poster(&self) -> RgbaImage {
        image::imageops::thumbnail(&*self.poster, 136, 76)
    }
}
thread_local! {
    static CACHE:RefCell<Vec<(u64,Arc<Film>)>>=const{RefCell::new(Vec::new())};
    static REV:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};
}
pub(super) fn revision() -> u64 {
    REV.get()
}
pub(in crate::desktop::ui) fn contains(key: u64) -> bool {
    CACHE.with_borrow(|a| a.iter().any(|(k, _)| *k == key))
}
pub(in crate::desktop::ui) fn register(key: u64, film: Film) {
    let active = super::super::settings::current().optics.media_key;
    CACHE.with_borrow_mut(|a| {
        a.retain(|(k, _)| *k != key);
        a.push((key, Arc::new(film)));
        while a.len() > 2 {
            a.remove(usize::from(a[0].0 == active));
        }
    });
    REV.set(REV.get().wrapping_add(1));
}
fn film(key: u64) -> Option<Arc<Film>> {
    CACHE.with_borrow(|a| a.iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone()))
}
fn palette(img: &RgbaImage) -> [[u32; 4]; 2] {
    let sample = image::imageops::thumbnail(img, 40, 28);
    let mut bins = [0f32; 36];
    let mut total = 0.;
    let mut count = 0.;
    for pixel in sample.pixels() {
        let [r, g, b, a] = pixel.0.map(|x| x as f32 / 255.);
        let high = r.max(g).max(b);
        let low = r.min(g).min(b);
        if a < 0.5 || high < 0.055 || low > 0.96 {
            continue;
        }
        count += 1.;
        let span = high - low;
        if span < 0.043 {
            continue;
        }
        let h = if high == r {
            (g - b) / span
        } else if high == g {
            2. + (b - r) / span
        } else {
            4. + (r - g) / span
        };
        let index = (6. * h + 36.).round().rem_euclid(36.) as usize;
        let weight = span * (0.35 + 0.65 * high);
        total += weight;
        for (j, w) in [1., 2., 3., 2., 1.].into_iter().enumerate() {
            bins[(index + 34 + j) % 36] += weight * w;
        }
    }
    let peak = (0..36)
        .rev()
        .max_by(|&i, &j| bins[i].total_cmp(&bins[j]))
        .unwrap_or(0);
    let avg = total / f32::max(count, 1.);
    let neutral = avg < 0.021;
    let h = if neutral { 218. } else { peak as f32 * 10. };
    let other = (0usize..36)
        .rev()
        .filter(|i| (5..=31).contains(&i.abs_diff(peak)) && bins[*i] >= bins[peak] * 0.16)
        .max_by(|&i, &j| bins[i].total_cmp(&bins[j]))
        .map_or(h + if h < 70. { -32. } else { 38. }, |i| i as f32 * 10.);
    let sat = if neutral {
        0.09
    } else {
        (0.57 + avg * 0.64).min(0.79)
    };
    [false, true].map(|dark| spectrum(h, other, sat, dark))
}

fn spectrum(h: f32, second: f32, sat: f32, dark: bool) -> [u32; 4] {
    let rgb = |h: f32, s: f32, l: f32| {
        [0., 8., 4.].map(|n| {
            let k = (n + h / 30.).rem_euclid(12.);
            (255. * (l - s * l.min(1. - l) * (k - 3.).min(9. - k).clamp(-1., 1.))).round() as u32
        })
    };
    let pack = |[r, g, b]: [u32; 3]| (r << 16) | (g << 8) | b;
    let readable = |h| {
        let mut l = if dark { 0.69 } else { 0.42 };
        for _ in 0..18 {
            let channels = rgb(h, sat, l);
            let [r, g, b] = channels.map(|c| {
                let x = c as f32 / 255.;
                if x <= 0.04045 {
                    x / 12.92
                } else {
                    ((x + 0.055) / 1.055).powf(2.4)
                }
            });
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            if if dark { y >= 0.405 } else { y <= 0.139 } {
                return pack(channels);
            }
            l += if dark { 0.017 } else { -0.018 };
        }
        if dark { 0xb6d5ed } else { 0x31506c }
    };
    [
        pack(rgb(h - 9., sat * 0.69, if dark { 0.86 } else { 0.63 })),
        readable(h),
        readable(second),
        pack(rgb(
            second + 16.,
            sat * 0.86,
            if dark { 0.65 } else { 0.42 },
        )),
    ]
}
fn unpack(v: u32) -> [f32; 3] {
    [(v >> 16) as f32, ((v >> 8) & 255) as f32, (v & 255) as f32]
}
pub(super) fn tones(index: usize, key: u64, dark: bool, native: bool) -> Option<[u32; 4]> {
    if index == LOCAL {
        return Some(film(key)?.palette[dark as usize]);
    }
    match index {
        1..=6 => Some(tile(index).palette[dark as usize]),
        7 if !native => Some(spectrum(195., 265., 0.73, dark)),
        7 => Some(spectrum_film().map_or_else(
            || spectrum(195., 265., 0.73, dark),
            |f| f.palette[dark as usize],
        )),
        _ => None,
    }
}
const BAD: &str = "无法解码壁纸，请检查格式或文件是否损坏";
// A new import gets a content-addressed, private copy. Restoring a
// preference or selecting an existing item never creates another copy.
pub(in crate::desktop::ui) fn keep_local(
    path: &Path,
) -> Result<(std::path::PathBuf, u64, Film), &'static str> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    let (key, mut film) = import(path)?;
    let root = super::super::preference_file()
        .map_err(|_| BAD)?
        .with_file_name("xserial-wallpapers");
    let mut bytes = vec![];
    std::fs::File::open(path)
        .map_err(|_| BAD)?
        .take(50 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    let digest = Sha256::digest(&bytes);
    if bytes.len() > 50 * 1024 * 1024
        || u64::from_le_bytes(digest[..8].try_into().unwrap()).max(1) != key
    {
        return Err(BAD);
    }
    let dir = root.join(
        digest
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>(),
    );
    if std::fs::symlink_metadata(&root).is_ok_and(|m| !m.is_dir())
        || std::fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir())
    {
        return Err(BAD);
    }
    std::fs::create_dir_all(&dir).map_err(|_| "无法创建本地壁纸目录")?;
    let dest = dir.join(path.file_name().ok_or(BAD)?);
    if !std::fs::symlink_metadata(&dest).is_ok_and(|m| m.is_file()) {
        let mut f = std::fs::File::create_new(&dest).map_err(|_| "无法保存本地壁纸")?;
        f.write_all(&bytes)
            .and_then(|_| f.sync_all())
            .map_err(|_| "壁纸未能完整保存")?;
    } else {
        let mut copy = vec![];
        std::fs::File::open(&dest)
            .map_err(|_| BAD)?
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut copy)
            .map_err(|_| BAD)?;
        if bytes != copy {
            return Err("本地副本内容已变化");
        }
    }
    #[cfg(windows)]
    if let Some(Stream::Video(p, _)) = &mut film.stream {
        *p = dest.clone();
    }
    Ok((dest, key, film))
}
#[cfg(windows)]
fn avif(bytes: &[u8]) -> Option<RgbaImage> {
    use windows::Win32::{Graphics::Imaging::*, System::Com::*};
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    // WIC keeps the input borrowed. All interfaces drop before the buffer.
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _guard = init.is_ok().then(|| Com);
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 24_000_000 {
            return None;
        }
        let src = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &frame).ok()?;
        let mut image = RgbaImage::new(w, h);
        src.CopyPixels(std::ptr::null(), w * 4, image.as_mut())
            .ok()?;
        Some(resize(image))
    }
}
pub(in crate::desktop::ui) fn import(path: &Path) -> Result<(u64, Film), &'static str> {
    use std::io::Read;
    if !path.is_absolute() || path.to_string_lossy().starts_with(r"\\") {
        return Err("请使用本机文件");
    }
    let movie = matches!(
        path.extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "mp4" | "webm"
    );
    let meta = std::fs::metadata(path).map_err(|_| "找不到壁纸，请重新选择")?;
    if !meta.is_file() || meta.len() > 50 * 1024 * 1024 || (!movie && meta.len() > 25 * 1024 * 1024)
    {
        return Err("图片最大 25 MiB，视频最大 50 MiB");
    }
    let mut data = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| BAD)?
        .take(meta.len() + 1)
        .read_to_end(&mut data)
        .map_err(|_| BAD)?;
    if data.len() != meta.len() as usize {
        return Err(BAD);
    }
    use sha2::{Digest, Sha256};
    let key = u64::from_le_bytes(Sha256::digest(&data)[..8].try_into().map_err(|_| BAD)?).max(1);
    let mut stream = None;
    let poster;
    if movie {
        if !(data.get(4..8) == Some(b"ftyp") || data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])) {
            return Err(BAD);
        }
        #[cfg(windows)]
        {
            let mut first = None;
            video::decode(path, |_, frame| {
                first = Some(frame);
                false
            })
            .map_err(|_| BAD)?;
            poster = first.ok_or(BAD)?;
            stream = Some(Stream::Video(path.to_owned(), key));
        }
        #[cfg(not(windows))]
        return Err("此平台不支持视频，请选择 GIF");
    } else if data.get(4..8) == Some(b"ftyp") && matches!(data.get(8..12), Some(b"avif" | b"avis"))
    {
        #[cfg(windows)]
        {
            poster = avif(&data).ok_or("无法读取 AVIF，请检查系统解码器及图像尺寸")?;
        }
        #[cfg(not(windows))]
        return Err(BAD);
    } else {
        let format = image::guess_format(&data).map_err(|_| BAD)?;
        let (w, h) = image::ImageReader::with_format(Cursor::new(&data), format)
            .into_dimensions()
            .map_err(|_| BAD)?;
        if w == 0 || h == 0 || w as u64 * h as u64 > 24_000_000 {
            return Err("图片尺寸过大，请使用 2400 万像素以内的图片");
        }
        if format == image::ImageFormat::WebP
            && image::codecs::webp::WebPDecoder::new(Cursor::new(&data))
                .map_err(|_| BAD)?
                .has_animation()
        {
            if w as u64 * h as u64 > 4_000_000 {
                return Err("动图分辨率过大");
            }
            let decoder =
                image::codecs::webp::WebPDecoder::new(Cursor::new(&data)).map_err(|_| BAD)?;
            poster = resize(
                decoder
                    .into_frames()
                    .next()
                    .ok_or(BAD)?
                    .map_err(|_| BAD)?
                    .into_buffer(),
            );
            stream = Some(Stream::WebP(data));
        } else if format == image::ImageFormat::Gif {
            if w as u64 * h as u64 > 4_000_000 {
                return Err("动图分辨率过大");
            }
            let gif = image::codecs::gif::GifDecoder::new(Cursor::new(&data)).map_err(|_| BAD)?;
            let mut iter = gif.into_frames();
            poster = resize(iter.next().ok_or(BAD)?.map_err(|_| BAD)?.into_buffer());
            let animated = iter.next().transpose().map_err(|_| BAD)?.is_some();
            drop(iter);
            if animated {
                stream = Some(Stream::Gif(data));
            }
        } else {
            let mut reader = image::ImageReader::with_format(Cursor::new(&data), format);
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(160 * 1024 * 1024);
            reader.limits(limits);
            poster = reader
                .decode()
                .map_err(|_| BAD)?
                .thumbnail(1920, 1080)
                .into_rgba8();
        }
    }
    let palette = palette(&poster);
    Ok((
        key,
        Film {
            poster: Arc::new(poster),
            stream,
            palette,
        },
    ))
}

fn resize(frame: RgbaImage) -> RgbaImage {
    if frame.width() <= 1920 && frame.height() <= 1080 {
        return frame;
    }
    image::DynamicImage::ImageRgba8(frame)
        .thumbnail(1920, 1080)
        .into_rgba8()
}

// The portable bundle owns its media. Development builds can use the checkout.
static SPECTRUM: OnceLock<Option<Arc<Film>>> = OnceLock::new();
pub(super) fn spectrum_ready() -> bool {
    SPECTRUM.get().is_some()
}
fn spectrum_film() -> Option<&'static Arc<Film>> {
    SPECTRUM.get()?.as_ref()
}
pub(in crate::desktop::ui) fn load_spectrum() -> bool {
    SPECTRUM
        .get_or_init(|| {
            #[cfg(windows)]
            {
                let portable = std::env::current_exe()
                    .ok()
                    .and_then(|p| Some(p.parent()?.join("assets/spectrum")));
                let checkout = portable.as_ref().and_then(|path| {
                    let target = path.ancestors().find(|p| p.ends_with("target"))?;
                    let root = target.parent()?;
                    root.join("src-gpui/Cargo.toml").is_file()
                        .then(|| root.join("resources/assets/spectrum"))
                });
                portable.into_iter().chain(checkout).find_map(|dir| {
                    if !dir.is_absolute() || dir.to_string_lossy().starts_with(r"\\") {
                        return None;
                    }
                    let tracks = [
                        dir.join("Prism-Spectrum.mp4"),
                        dir.join("Prism-Spectrum-30.mp4"),
                    ];
                    let jpg = verified(
                        &dir.join("preview.jpg"),
                        32806,
                        "02b1f457c5e76219c0f106254b3cecd1f839e764537e8b442146746863f172e9",
                    )?;
                    let poster = Arc::new(
                        image::load_from_memory_with_format(&jpg, image::ImageFormat::Jpeg)
                            .ok()?
                            .into_rgba8(),
                    );
                    let tracks = [verify_track(&tracks[0], 0)?, verify_track(&tracks[1], 1)?];
                    let mut first = None;
                    if let Ok(mut reader) = video::Reader::open(Path::new(""), Some(&tracks[0])) {
                        let _ = reader.play(0, 60, 1920, None, |_, img| {
                            first = Some(Arc::new(img));
                            false
                        });
                    }
                    let poster = first.unwrap_or(poster);
                    Some(Arc::new(Film {
                        palette: palette(&poster),
                        poster,
                        stream: Some(Stream::Spectrum(tracks)),
                    }))
                })
            }
            #[cfg(not(windows))]
            {
                None
            }
        })
        .is_some()
}
#[cfg(windows)]
fn verified(path: &Path, size: u64, expected: &str) -> Option<Vec<u8>> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() != size {
        return None;
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(size + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() == size as usize
        && Sha256::digest(&bytes)
            .iter()
            .zip(expected.as_bytes().chunks_exact(2))
            .all(|(b, pair)| format!("{b:02x}").as_bytes() == pair))
    .then_some(bytes)
}
#[cfg(windows)]
fn verify_track(path: &Path, i: usize) -> Option<Vec<u8>> {
    let (size, hash) = [
        (
            18212767,
            "61d31dab0499f51a05169fd84bb27cba286f0810ab0cd128e5d8ffaeb1178d64",
        ),
        (
            8203795,
            "f2eaf74f0e34afe1d37d2a88d52cb87ce1cfb29ab0b7f0ba9051e8f655a90f54",
        ),
    ][i];
    verified(path, size, hash)
}

enum Stream {
    #[cfg(windows)]
    Spectrum([Vec<u8>; 2]),
    Gif(Vec<u8>),
    WebP(Vec<u8>),
    #[cfg(windows)]
    Video(std::path::PathBuf, u64),
}
type Packet = (u64, Arc<RgbaImage>);
impl Stream {
    fn play_once(
        &self,
        _reading: &std::sync::atomic::AtomicBool,
        width: u32,
        mut emit: impl FnMut(u64, RgbaImage) -> bool,
    ) -> Result<(), ()> {
        match self {
            #[cfg(windows)]
            Stream::Spectrum(_) => unreachable!("dual-track player"),
            Stream::Gif(bytes) | Stream::WebP(bytes) => {
                let frames = if matches!(self, Stream::Gif(_)) {
                    image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
                        .map_err(|_| ())?
                        .into_frames()
                } else {
                    image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
                        .map_err(|_| ())?
                        .into_frames()
                };
                for frame in frames {
                    let frame = frame.map_err(|_| ())?;
                    let (n, d) = frame.delay().numer_denom_ms();
                    let frame = frame.into_buffer();
                    let factor = (width as f32 / frame.width() as f32)
                        .min(width as f32 * 0.5625 / frame.height() as f32);
                    let frame = if factor < 1. {
                        image::imageops::thumbnail(
                            &frame,
                            (frame.width() as f32 * factor).max(1.) as u32,
                            (frame.height() as f32 * factor).max(1.) as u32,
                        )
                    } else {
                        frame
                    };
                    if !emit((n / d.max(1)).max(17) as u64, frame) {
                        break;
                    }
                }
                Ok(())
            }
            #[cfg(windows)]
            Stream::Video(path, key) => {
                use sha2::{Digest, Sha256};
                use std::io::Read;
                // A loop reopens the local source. Refuse a replaced file.
                let mut hash = Sha256::new();
                let mut file = std::fs::File::open(path)
                    .map_err(|_| ())?
                    .take(50 * 1024 * 1024 + 1);
                let mut n = 0;
                let mut buf = [0u8; 16384];
                loop {
                    let count = file.read(&mut buf).map_err(|_| ())?;
                    if count == 0 {
                        break;
                    }
                    hash.update(&buf[..count]);
                    n += count;
                }
                if n > 50 * 1024 * 1024
                    || u64::from_le_bytes(hash.finalize()[..8].try_into().map_err(|_| ())?).max(1)
                        != *key
                {
                    return Err(());
                }
                video::Reader::open(path, None)
                    .and_then(|mut r| r.play(0, 60, width, Some(_reading), emit))
                    .map_err(|_| ())
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Player {
    source: Option<Arc<Film>>,
    key: u64,
    queue: Option<std::sync::mpsc::Receiver<Packet>>,
    current: Option<Arc<RgbaImage>>,
    time_ms: f64,
    due: u64,
    clock: Arc<AtomicU64>,
    reading: Arc<std::sync::atomic::AtomicBool>,
    plate: Option<(usize, Arc<RgbaImage>)>,
    last: Option<Instant>,
    motion: bool,
    ended: bool,
    layout: [f32; 4],
}
impl Player {
    pub fn native_loaded(&self) -> bool {
        self.source.is_some() && !self.ended
    }
    pub fn animated(&self) -> bool {
        self.motion
    }
    // Resolve thread-local media before handing the player to the raster worker.
    pub fn bind(&mut self, index: usize, key: u64) {
        if index == 7 {
            return;
        }
        if index != LOCAL {
            if self.source.is_some() {
                *self = Self::default();
            }
        } else if self.key != key || self.source.is_none() {
            *self = Self {
                source: film(key),
                key,
                ..Self::default()
            };
        }
    }
    pub fn pause(&mut self) {
        self.last = None;
    }
    pub fn prepare(
        &mut self,
        index: usize,
        native: bool,
        reading: bool,
        fit: usize,
        position: usize,
        ratio: f32,
        preview: bool,
        viewport: u32,
        active: bool,
        now: Instant,
    ) {
        self.motion = index == 7;
        if index == 7 && native && self.source.is_none() && load_spectrum() {
            self.source = spectrum_film().cloned();
        }
        self.reading.store(reading, Ordering::Relaxed);
        if index == 0 || (index == 7 && (self.source.is_none() || self.ended)) {
            if index == 7 {
                if active && let Some(last) = self.last {
                    self.time_ms += now.saturating_duration_since(last).as_secs_f64() * 1000.;
                }
                self.last = active.then_some(now);
            }
            self.layout = layout(1600., 900., ratio, fit, position);
            return;
        }
        if index == LOCAL || index == 7 {
            let Some(f) = &self.source else { return };
            self.motion = f.stream.is_some() && !self.ended;
        } else {
            if self.plate.as_ref().map(|(id, _)| *id) != Some(index) {
                let img = if preview {
                    tile(index).poster.clone()
                } else {
                    Arc::new(landscape::render(index, 1920))
                };
                self.plate = Some((index, img));
            }
        }
        if active && self.motion {
            if self.queue.is_none() {
                let width = if preview {
                    336
                } else {
                    viewport.clamp(768, 1920)
                };
                let (tx, rx) = std::sync::mpsc::sync_channel(2);
                let source = self.source.as_ref().unwrap().clone();
                let clock = self.clock.clone();
                let slow = self.reading.clone();
                // Each producer owns its decoder. A full queue blocks only this
                // thread. Dropping the player wakes it even while paused.
                let worker = std::thread::Builder::new()
                    .name("prism-media".into())
                    .spawn(move || {
                        let Some(stream) = &source.stream else { return };
                        #[cfg(windows)]
                        if let Stream::Spectrum(tracks) = stream {
                            // Both encodings contain 12 seconds with aligned one-second keyframes.
                            let mut at = 0u64;
                            let mut delivered = None;
                            // Retire the MF decoder before switching track. The presentation
                            // clock and the two queued frames survive the IDR handoff.
                            let mut decoder: Option<(usize, video::Reader)> = None;
                            loop {
                                let track = usize::from(slow.load(Ordering::Relaxed));
                                if decoder.as_ref().is_none_or(|(old, _)| *old != track) {
                                    drop(decoder.take());
                                    let Ok(reader) =
                                        video::Reader::open(Path::new(""), Some(&tracks[track]))
                                    else {
                                        return;
                                    };
                                    decoder = Some((track, reader));
                                }
                                let Some((_, reader)) = decoder.as_mut() else {
                                    return;
                                };
                                at = at.max(clock.load(Ordering::Relaxed) / 1000 * 1000);
                                let from = at;
                                let boundary = ((at / 12000) + 1) * 12000;
                                let mut swap = false;
                                let mut closed = false;
                                let result = reader.play(
                                    from % 12000,
                                    if track == 0 { 60 } else { 30 },
                                    width,
                                    None,
                                    |delay, frame| {
                                        let next = (at + delay).min(boundary);
                                        // Commit to a complete second before changing tracks.
                                        // Presentation time and queued packets survive the handoff.
                                        swap = next.is_multiple_of(1000)
                                            && usize::from(slow.load(Ordering::Relaxed)) != track;
                                        at = next;
                                        // While catching up, offer a fresh frame at least once per
                                        // presentation. Dropping all late frames can starve the view.
                                        let now = clock.load(Ordering::Relaxed);
                                        if at > now || delivered != Some(now) {
                                            closed = tx.send((at, Arc::new(frame))).is_err();
                                            delivered = Some(now);
                                        }
                                        !closed && !swap && at < boundary && now < at + 1000
                                    },
                                );
                                if closed || result.is_err() || at == from {
                                    return;
                                }
                                if !swap && at + 1000 > clock.load(Ordering::Relaxed) {
                                    at = boundary;
                                }
                            }
                        }
                        let mut end = 0u64;
                        let mut delivered = None;
                        loop {
                            let mut playing = false;
                            let result = stream.play_once(&slow, width, |delay, frame| {
                                end = end.saturating_add(delay);
                                let now = clock.load(Ordering::Relaxed);
                                playing = if end > now || delivered != Some(now) {
                                    delivered = Some(now);
                                    tx.send((end, Arc::new(frame))).is_ok()
                                } else {
                                    true
                                };
                                playing
                            });
                            if result.is_err() || !playing {
                                break;
                            }
                        }
                    });
                if worker.is_ok() {
                    self.queue = Some(rx);
                } else {
                    self.ended = true;
                }
            }
            if let Some(last) = self.last {
                self.time_ms += now.saturating_duration_since(last).as_secs_f64() * 1000.;
                if index != 7 && self.due != 0 {
                    // Bound catch-up work after a pause, a slow seek or a late imported frame.
                    self.time_ms = self.time_ms.min(self.due as f64 + 1000. / 12.);
                }
            }
            self.clock.store(self.time_ms as u64, Ordering::Relaxed);
            if let Some(q) = &self.queue {
                for _ in 0..3 {
                    if self.due > self.time_ms as u64 {
                        break;
                    }
                    match q.try_recv() {
                        Ok((end, frame)) => {
                            self.current = Some(frame);
                            self.due = end;
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            break;
                        }
                        Err(_) => {
                            self.ended = true;
                            self.motion = index == 7;
                            if index == 7 {
                                self.layout = layout(1600., 900., ratio, fit, position);
                                return;
                            }
                            break;
                        }
                    }
                }
            }
        }
        self.last = active.then_some(now);
        let Some(img) = self.frame() else { return };
        self.layout = layout(
            img.width() as f32,
            img.height() as f32,
            ratio,
            fit,
            position,
        );
    }
    fn frame(&self) -> Option<&RgbaImage> {
        self.current
            .as_deref()
            .or_else(|| self.plate.as_ref().map(|(_, p)| p.as_ref()))
            .or_else(|| self.source.as_ref().map(|f| f.poster.as_ref()))
    }
    pub fn sampler(&self) -> Sampler<'_> {
        Sampler {
            frame: self.frame(),
            layout: self.layout,
            time_ms: self.time_ms,
            native: self.source.is_some() && !self.ended,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Sampler<'a> {
    frame: Option<&'a RgbaImage>,
    layout: [f32; 4],
    time_ms: f64,
    native: bool,
}
impl<'a> Sampler<'a> {
    pub(super) fn poster(
        frame: Option<&'a RgbaImage>,
        ratio: f32,
        fit: usize,
        position: usize,
    ) -> Self {
        let (width, height) = frame.map_or((1600, 900), RgbaImage::dimensions);
        Self {
            frame,
            layout: layout(width as f32, height as f32, ratio, fit, position),
            time_ms: 0.,
            native: frame.is_some(),
        }
    }
    pub fn sample(&self, x: f32, y: f32, _t: f32, index: usize, base: [f32; 3]) -> [f32; 3] {
        if index != 7 || self.native {
            let Some(img) = self.frame else { return base };
            let [x0, y0, w, h] = self.layout;
            let iw = img.width();
            let ih = img.height();
            let (i, j) = (x0 + x * w, y0 + y * h);
            if i < 0. || j < 0. || i >= iw as f32 || j >= ih as f32 {
                return base;
            }
            let x = (i - 0.5).max(0.);
            let y = (j - 0.5).max(0.);
            let xi = x as u32;
            let yi = y as u32;
            let x0i = xi.min(iw - 1) as usize;
            let x1i = (xi + 1).min(iw - 1) as usize;
            let y0i = yi.min(ih - 1) as usize;
            let y1i = (yi + 1).min(ih - 1) as usize;
            let fx = x - xi as f32;
            let fy = y - yi as f32;
            let raw = img.as_raw();
            let stride = iw as usize * 4;
            let fetch = |row_off: usize, col: usize| -> [f32; 3] {
                let off = row_off + col * 4;
                let a = raw[off + 3];
                let rgb = [raw[off] as f32, raw[off + 1] as f32, raw[off + 2] as f32];
                if a == 255 {
                    rgb
                } else {
                    mix(base, rgb, a as f32 * (1. / 255.))
                }
            };
            let r0 = y0i * stride;
            let r1 = y1i * stride;
            let c00 = fetch(r0, x0i);
            let c10 = fetch(r0, x1i);
            let c01 = fetch(r1, x0i);
            let c11 = fetch(r1, x1i);
            let top = [
                c00[0] + (c10[0] - c00[0]) * fx,
                c00[1] + (c10[1] - c00[1]) * fx,
                c00[2] + (c10[2] - c00[2]) * fx,
            ];
            let bot = [
                c01[0] + (c11[0] - c01[0]) * fx,
                c01[1] + (c11[1] - c01[1]) * fx,
                c01[2] + (c11[2] - c01[2]) * fx,
            ];
            return [
                top[0] + (bot[0] - top[0]) * fy,
                top[1] + (bot[1] - top[1]) * fy,
                top[2] + (bot[2] - top[2]) * fy,
            ];
        }
        let [x0, y0, w, h] = self.layout;
        let (x, y) = ((x0 + w * x) / 1600., (y0 + h * y) / 900.);
        if !(0.0..=1.).contains(&x) || !(0.0..=1.).contains(&y) {
            return base;
        }
        let (a, b) = (0x30c1f0, 0xaf90e8);
        let phase = (self.time_ms % 12000.) as f32 * std::f32::consts::TAU / 12000.;
        let curve = (x * 6. + phase).sin() * 0.13 + (x * 12. - phase * 2.).cos() * 0.06;
        let depth = (1. - (y - 0.5 - curve).abs() * 2.).max(0.);
        let sky = mix(unpack(a), unpack(b), x + 0.18 * (phase + y * 4.).cos());
        let gain = 0.29 + depth * depth * 0.51;
        mix(base, sky, gain)
    }
}
fn layout(w: f32, h: f32, ratio: f32, fit: usize, position: usize) -> [f32; 4] {
    let (a, b) = if (ratio > w / h) == (fit == 0) {
        (w, w / ratio)
    } else {
        (h * ratio, h)
    };
    let x = match position {
        1 => 0.,
        2 => 1.,
        _ => 0.5,
    };
    let y = match position {
        3 => 0.,
        4 => 1.,
        _ => 0.5,
    };
    [(w - a) * x, (h - b) * y, a, b]
}

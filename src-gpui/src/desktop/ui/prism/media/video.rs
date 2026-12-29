//! Stream silent local frames on a worker. The decoder and COM locks never reach paint.
use image::RgbaImage;
use windows::{
    Win32::{Media::MediaFoundation::*, System::Com::*},
    core::{Error, HSTRING, Result},
};
struct Runtime(bool);
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            if self.0 {
                let _ = MFShutdown();
            }
            CoUninitialize();
        }
    }
}
pub(super) fn decode(
    path: &std::path::Path,
    emit: impl FnMut(u64, RgbaImage) -> bool,
) -> Result<()> {
    Reader::open(path, None)?.play(0, 30, 1920, None, emit)
}
// A reader remains on the decoder thread that initialized its COM apartment.
// Drop the COM object before releasing the runtime. Only one track reads at a time.
pub(super) struct Reader {
    reader: IMFSourceReader,
    spectrum: bool,
    alpha: bool,
    used: bool,
    _runtime: Runtime,
}
impl Reader {
    pub(super) fn open(path: &std::path::Path, track: Option<&[u8]>) -> Result<Self> {
        let spectrum = track.is_some();
        // SAFETY: this thread owns one successful COM and MF startup pair. COM handles
        // are dropped before shutdown and pointers are read only while locked.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let mut runtime = Runtime(false);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            runtime.0 = true;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.ok_or_else(Error::empty)?;
            // The two verified H.264 tracks can be sampled directly from the decoder.
            // Converting the full 1080p picture to RGB before shrinking it is expensive.
            let subtype = if spectrum {
                MFVideoFormat_NV12
            } else {
                attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
                MFVideoFormat_RGB32
            };
            let reader = if let Some(bytes) = track {
                // SHCreateMemStream owns its copy. MF may keep reading after open returns.
                let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(bytes))
                    .ok_or_else(Error::empty)?;
                let source = MFCreateMFByteStreamOnStream(&stream)?;
                MFCreateSourceReaderFromByteStream(&source, &attrs)?
            } else {
                MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs)?
            };
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let ty = MFCreateMediaType()?;
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            ty.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            // Ask for a defined alpha channel only on WebM. RGB32 padding is not alpha.
            let mut alpha = false;
            if !spectrum
                && path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("webm"))
            {
                ty.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)?;
                alpha = reader.SetCurrentMediaType(stream, None, &ty).is_ok();
            }
            if !alpha {
                ty.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
                reader.SetCurrentMediaType(stream, None, &ty)?;
            }
            Ok(Self {
                alpha,
                reader,
                spectrum,
                used: false,
                _runtime: runtime,
            })
        }
    }
    pub(super) fn play(
        &mut self,
        from_ms: u64,
        fps: u64,
        max_width: u32,
        reading: Option<&std::sync::atomic::AtomicBool>,
        mut emit: impl FnMut(u64, RgbaImage) -> bool,
    ) -> Result<()> {
        let reader = &self.reader;
        let spectrum = self.spectrum;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let subtype = if spectrum {
            MFVideoFormat_NV12
        } else if self.alpha {
            MFVideoFormat_ARGB32
        } else {
            MFVideoFormat_RGB32
        };
        // SAFETY: read negotiated layouts on the owning thread, validate storage before sampling.
        unsafe {
            // H.264 may report aligned storage (e.g. 544 rows for a 540-row
            // picture) with the first sample. Validate every negotiated layout.
            let layout = || -> Result<_> {
                let fmt = reader.GetCurrentMediaType(stream)?;
                if fmt.GetGUID(&MF_MT_SUBTYPE)? != subtype {
                    return Err(Error::empty());
                }
                let size = fmt.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let (w, h) = ((size >> 32) as u32, size as u32);
                if w == 0 || h == 0 || w > 4096 || h > 4096 {
                    return Err(Error::empty());
                }
                let row_bytes = if spectrum { w } else { w * 4 };
                let pitch = fmt.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(row_bytes) as i32;
                if spectrum && (pitch <= 0 || w % 2 != 0 || h % 2 != 0) {
                    return Err(Error::empty());
                }
                let stride = pitch.unsigned_abs() as usize;
                if stride < row_bytes as usize || stride > 65536 {
                    return Err(Error::empty());
                }
                let mut visible = None;
                for attr in [MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_GEOMETRIC_APERTURE] {
                    let mut bytes = [0u8; std::mem::size_of::<MFVideoArea>()];
                    let mut n = 0;
                    if fmt.GetBlob(&attr, &mut bytes, Some(&mut n)).is_ok()
                        && n as usize == bytes.len()
                    {
                        // MFVideoArea consists only of integer fields. The blob may be unaligned.
                        let rect = std::ptr::read_unaligned(bytes.as_ptr().cast::<MFVideoArea>());
                        let (x, y) = (rect.OffsetX.value as u32, rect.OffsetY.value as u32);
                        let (a, b) = (rect.Area.cx as u32, rect.Area.cy as u32);
                        if x < w && y < h && a > 0 && b > 0 && a <= w - x && b <= h - y {
                            visible = Some((x, y, a, b));
                            break;
                        }
                    }
                }
                Ok((w, h, pitch, stride, visible))
            };
            let mut format = layout()?;
            let (first_w, first_h) = (format.0, format.1);
            if from_ms != 0 || self.used {
                let pos = StructuredStorage::PROPVARIANT::from((from_ms * 10_000) as i64);
                reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &pos)?;
            }
            self.used = true;
            let mut next_ms = from_ms as i64;
            let mut previous = -1;
            // The verified spectrum tracks share an absolute 12 s timeline.
            // Keep their PTS origin on every seek, including a loop to zero.
            let mut start = (spectrum || from_ms != 0).then_some(0);
            let mut samples = 0;
            let mut high_rate = false;
            loop {
                let (mut flags, mut ts, mut sample) = (0, 0i64, None);
                reader.ReadSample(
                    stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut ts),
                    Some(&mut sample),
                )?;
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err(Error::empty());
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    format = layout()?;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
                let Some(sample) = sample else { continue };
                let ms = ts.saturating_sub(*start.get_or_insert(ts)) / 10000;
                // Estimate the source cadence before dropping any frames. A 30 Hz
                // source with timestamp jitter must not accidentally play at 15 Hz.
                if reading.is_some() && samples < 10 {
                    samples += 1;
                    high_rate = samples == 10 && ms * 38 <= 9000;
                }
                if ms < next_ms {
                    continue;
                }
                let limit = if high_rate
                    && reading.is_some_and(|r| r.load(std::sync::atomic::Ordering::Relaxed))
                {
                    fps.min(30)
                } else {
                    fps
                };
                let interval = (1000 / limit) as i64;
                next_ms = if high_rate && limit == 30 {
                    if ms.saturating_sub(next_ms) > 120 {
                        ms
                    } else {
                        next_ms
                    }
                    .saturating_add(interval)
                    .max(ms.saturating_add(1))
                } else {
                    ms.saturating_add(interval)
                };
                let delay = if spectrum {
                    // End the sample on its nominal presentation boundary.
                    // Rounded 100 ns PTS avoids accumulating 16/33 ms truncation.
                    let slot = (ts.max(0) as u64 * fps + 5_000_000) / 10_000_000;
                    let end = ((slot + 1) * 1000 + fps / 2) / fps;
                    let prev_end = if previous < 0 {
                        from_ms
                    } else {
                        previous as u64
                    };
                    if end <= prev_end {
                        continue;
                    }
                    previous = end as i64;
                    (end - prev_end) as i64
                } else if previous < 0 {
                    interval
                } else {
                    ms - previous
                };
                if !spectrum {
                    previous = ms;
                }
                let (storage_w, storage_h, pitch, stride, visible) = format;
                let (left, top, w, h) = visible.unwrap_or_else(|| {
                    if first_w.next_multiple_of(16) == storage_w
                        && first_h.next_multiple_of(16) == storage_h
                    {
                        (0, 0, first_w, first_h)
                    } else {
                        (0, 0, storage_w, storage_h)
                    }
                });
                let ratio = (max_width as f32 / w as f32)
                    .min(max_width as f32 * 0.5625 / h as f32)
                    .min(1.);
                let (nw, nh) = (
                    ((w as f32 * ratio) as u32).max(1),
                    ((h as f32 * ratio) as u32).max(1),
                );
                let buf = sample.ConvertToContiguousBuffer()?;
                let mut ptr = std::ptr::null_mut();
                let mut len = 0;
                let mut out = RgbaImage::new(nw, nh);
                buf.Lock(&mut ptr, None, Some(&mut len))?;
                let luma = stride * storage_h as usize;
                let required = if spectrum { luma + luma / 2 } else { luma };
                if ptr.is_null() || (len as usize) < required {
                    buf.Unlock()?;
                    return Err(Error::empty());
                }
                let bytes = std::slice::from_raw_parts(ptr, required);
                for (x, y, p) in out.enumerate_pixels_mut() {
                    let row = top + y * h / nh;
                    let row = if pitch < 0 { storage_h - 1 - row } else { row };
                    let col = (left + x * w / nw) as usize;
                    let row = row as usize;
                    if spectrum {
                        let uv = luma + row / 2 * stride + (col & !1);
                        let y = 298 * (bytes[row * stride + col] as i32 - 16);
                        let u = bytes[uv] as i32 - 128;
                        let v = bytes[uv + 1] as i32 - 128;
                        let channel = |c: i32| ((y + c + 128) >> 8).clamp(0, 255) as u8;
                        *p = image::Rgba([
                            channel(409 * v),
                            channel(-100 * u - 208 * v),
                            channel(516 * u),
                            255,
                        ]);
                    } else {
                        let i = row * stride + col * 4;
                        *p = image::Rgba([
                            bytes[i + 2],
                            bytes[i + 1],
                            bytes[i],
                            if self.alpha { bytes[i + 3] } else { 255 },
                        ]);
                    }
                }
                buf.Unlock()?;
                if !emit(delay as u64, out) {
                    break;
                }
            }
            Ok(())
        }
    }
}

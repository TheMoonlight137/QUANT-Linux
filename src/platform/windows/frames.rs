//! Render decoded frames in the same surface as the timeline. MFPlay owns
//! the playback clock and audio. No video window is put above the canvas.
use super::*;
use windows::Win32::System::Com::COINIT_MULTITHREADED;
use windows::core::{GUID, Interface};
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

struct Decoder {
    source: IMFSourceReader,
    native: Option<u64>,
    last: i64,
    until: i64,
    eof: bool,
}
impl Decoder {
    fn new(path: &Path) -> Result<Self> {
        unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1).map_err(err)?;
            let attrs = attrs.unwrap();
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(err)?;
            let source = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs)
                .map_err(err)?;
            source
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .map_err(err)?;
            source.SetStreamSelection(VIDEO, true).map_err(err)?;
            let native = source
                .GetNativeMediaType(VIDEO, 0)
                .and_then(|m| m.GetUINT64(&MF_MT_FRAME_SIZE))
                .ok();
            let mt = MFCreateMediaType().map_err(err)?;
            mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(err)?;
            mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(err)?;
            source.SetCurrentMediaType(VIDEO, None, &mt).map_err(err)?;
            Ok(Self {
                source,
                native,
                last: -1,
                until: 0,
                eof: false,
            })
        }
    }
    fn read(&mut self, at: i64) -> Result<Option<ColorImage>> {
        unsafe {
            if at < self.last - 10000 || at > self.until + 10_000_000 {
                self.source
                    .SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(at))
                    .map_err(err)?;
                self.last = -1;
                self.until = 0;
                self.eof = false;
            }
            if self.eof || at < self.until {
                return Ok(None);
            }
            let mut candidate = None;
            for _ in 0..600 {
                let (mut flags, mut time, mut sample) = (0, 0, None);
                self.source
                    .ReadSample(
                        VIDEO,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut time),
                        Some(&mut sample),
                    )
                    .map_err(err)?;
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.eof = true;
                    break;
                }
                if let Some(frame) = sample {
                    let span = frame.GetSampleDuration().unwrap_or(333333).max(1);
                    self.last = time;
                    self.until = time + span;
                    candidate = Some(frame);
                    if self.until > at {
                        break;
                    }
                }
            }
            let Some(frame) = candidate else {
                return if self.last < 0 {
                    Err("No video frames".into())
                } else {
                    Ok(None)
                };
            };
            let mt = self.source.GetCurrentMediaType(VIDEO).map_err(err)?;
            let dims = mt.GetUINT64(&MF_MT_FRAME_SIZE).map_err(err)?;
            let (w, h) = ((dims >> 32) as usize, dims as u32 as usize);
            if w == 0 || h == 0 || w > 8192 || h > 8192 || w * h > 33554432 {
                return Err("Video dimensions".into());
            }
            let buf = frame.ConvertToContiguousBuffer().map_err(err)?;
            // H.264 frames may be padded to a macroblock boundary. Respect
            // the display aperture while retaining the decoder's row pitch.
            let (mut width, mut height) = self
                .native
                .map(|n| ((n >> 32) as usize, n as u32 as usize))
                .filter(|&(x, y)| x > 0 && y > 0 && x <= w && y <= h && w - x < 32 && h - y < 32)
                .unwrap_or((w, h));
            let (mut left, mut top) = (0, 0);
            for attr in [MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_GEOMETRIC_APERTURE] {
                let mut raw = [0_u8; 16];
                let mut len = 0;
                if mt.GetBlob(&attr, &mut raw, Some(&mut len)).is_ok() && len == 16 {
                    let x = u16::from_le_bytes([raw[2], raw[3]]) as usize;
                    let y = u16::from_le_bytes([raw[6], raw[7]]) as usize;
                    let dx = u32::from_le_bytes(raw[8..12].try_into().unwrap()) as usize;
                    let dy = u32::from_le_bytes(raw[12..].try_into().unwrap()) as usize;
                    if dx > 0 && dy > 0 && x + dx <= w && y + dy <= h && (dx < w || dy < h) {
                        (left, top, width, height) = (x, y, dx, dy);
                        break;
                    }
                }
            }
            let mut pixels = vec![Color32::BLACK; width * height];
            let mut copy = |ptr: *const u8, stride: i32| {
                for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
                    let line = std::slice::from_raw_parts(
                        ptr.offset((y + top) as isize * stride as isize)
                            .add(left * 4),
                        width * 4,
                    );
                    for (dst, src) in row.iter_mut().zip(line.chunks_exact(4)) {
                        *dst = Color32::from_rgb(src[2], src[1], src[0]);
                    }
                }
            };
            let mut ptr = std::ptr::null_mut();
            if let Ok(two) = buf.cast::<IMF2DBuffer>() {
                let mut pitch = 0;
                two.Lock2D(&mut ptr, &mut pitch).map_err(err)?;
                if ptr.is_null() || (pitch.unsigned_abs() as usize) < w * 4 {
                    let _ = two.Unlock2D();
                    return Err("Invalid frame stride".into());
                }
                copy(ptr, pitch);
                two.Unlock2D().map_err(err)?;
            } else {
                let stride = mt
                    .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                    .unwrap_or((w * 4) as u32) as i32;
                let pitch = stride.unsigned_abs() as usize;
                let mut len = 0;
                buf.Lock(&mut ptr, None, Some(&mut len)).map_err(err)?;
                if ptr.is_null() || pitch < w * 4 || pitch * h > len as usize {
                    let _ = buf.Unlock();
                    return Err("Invalid video buffer".into());
                }
                if stride < 0 {
                    ptr = ptr.add((h - 1) * pitch);
                }
                copy(ptr, stride);
                buf.Unlock().map_err(err)?;
            }
            Ok(Some(ColorImage {
                size: [width, height],
                pixels,
            }))
        }
    }
}
pub(super) struct Frames {
    request: Option<mpsc::Sender<i64>>,
    output: mpsc::Receiver<Result<ColorImage>>,
    worker: Option<std::thread::JoinHandle<()>>,
    texture: Option<TextureHandle>,
    last: i64,
    failed: bool,
}
impl Drop for Frames {
    fn drop(&mut self) {
        self.request.take();
        self.output = mpsc::channel().1;
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }
}
impl Frames {
    pub(super) fn start(path: PathBuf, ctx: Context) -> Self {
        let (request, input) = mpsc::channel::<i64>();
        let (tx, output) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || unsafe {
            let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let run = || -> Result<()> {
                let mut decoder = Decoder::new(&path)?;
                while let Ok(mut at) = input.recv() {
                    while let Ok(newest) = input.try_recv() {
                        at = newest;
                    }
                    if let Some(frame) = decoder.read(at)? {
                        if tx.send(Ok(frame)).is_ok() {
                            ctx.request_repaint();
                        }
                    }
                }
                Ok(())
            };
            if let Err(e) = run() {
                let _ = tx.send(Err(e));
                ctx.request_repaint();
            }
            if com {
                CoUninitialize()
            }
        });
        Self {
            request: Some(request),
            output,
            worker: Some(worker),
            texture: None,
            last: -1,
            failed: false,
        }
    }
    pub(super) fn paint(&mut self, ui: &mut Ui, r: Rect, seconds: f64) -> bool {
        let at = (seconds * 1e7) as i64;
        if self.last != at {
            self.last = at;
            let _ = self.request.as_ref().unwrap().send(at);
        }
        match self.output.try_recv() {
            Ok(Ok(img)) => {
                if let Some(tex) = &mut self.texture {
                    tex.set(img, TextureOptions::LINEAR)
                } else {
                    self.texture =
                        Some(ui.ctx().load_texture("movie", img, TextureOptions::LINEAR));
                }
            }
            Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => self.failed = true,
            _ => {}
        }
        if self.failed {
            return false;
        }
        if let Some(tex) = &self.texture {
            let d = tex.size_vec2();
            let size = d * (r.width() / d.x).min(r.height() / d.y);
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(r.center(), size),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        } else {
            controls::place(
                ui,
                Rect::from_center_size(r.center(), Vec2::splat(22.)),
                Spinner::new(),
            );
        }
        true
    }
}

#[cfg(test)]
pub(super) fn check_clip(path: &Path) {
    let mut decoder = Decoder::new(path).unwrap();
    let first = decoder.read(0).unwrap().unwrap();
    assert_eq!(first.size, [640, 360]);
    let second = decoder.read(24_000_000).unwrap().unwrap();
    assert!(first.pixels[0].g() > 70 && second.pixels[0].g() > 70);
    assert_ne!(first.pixels[0], second.pixels[0]);
}

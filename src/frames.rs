//! Decode preview frames for the timeline with ffmpeg and draw them in the canvas.
#[cfg(windows)]
include!("platform/windows/frames.rs");

#[cfg(not(windows))]
use super::*;
#[cfg(not(windows))]
use std::path::PathBuf;

#[cfg(not(windows))]
struct Decoder {
    path: PathBuf,
    width: u32,
    height: u32,
}
#[cfg(not(windows))]
impl Decoder {
    fn new(path: &Path) -> Result<Self> {
        let probe = quant::engine::hidden(std::process::Command::new(quant::engine::tool("ffprobe.exe")))
            .args([
                "-v", "error", "-select_streams", "v:0", "-show_entries",
                "stream=width,height", "-of", "csv=p=0:s=x",
            ])
            .arg(path)
            .output()
            .map_err(err)?;
        if !probe.status.success() {
            return Err("Unsupported video".into());
        }
        let text = String::from_utf8_lossy(&probe.stdout);
        let line = text.lines().find(|l| !l.trim().is_empty()).ok_or("No video frames")?;
        let mut parts = line.trim().split('x');
        let (w, h) = (
            parts.next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0),
            parts.next().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0),
        );
        if w < 1.0 || h < 1.0 || w > 8192.0 || h > 8192.0 {
            return Err("Video dimensions".into());
        }
        // Keep preview memory and decoding bounded for 4K sources.
        let scale = (1280.0 / w).min(1.0);
        let width = ((w * scale).round() as u32).max(1);
        let height = ((h * scale).round() as u32).max(1);
        Ok(Self { path: path.to_owned(), width, height })
    }
    /// Returns a frame at `at` in 100 ns units, or None when no frame is available.
    fn read(&mut self, at: i64) -> Result<Option<ColorImage>> {
        let secs = (at.max(0) as f64 / 1e7).max(0.0);
        let size = format!("{}x{}", self.width, self.height);
        let out = quant::engine::hidden(std::process::Command::new(quant::engine::tool("ffmpeg.exe")))
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-ss", &format!("{secs:.3}")])
            .arg("-i").arg(&self.path)
            .args(["-frames:v", "1", "-vf", &format!("scale={size}"), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
            .output()
            .map_err(err)?;
        if !out.status.success() || out.stdout.len() < (self.width * self.height * 3) as usize {
            return Ok(None);
        }
        let mut pixels = Vec::with_capacity((self.width * self.height) as usize);
        for p in out.stdout.chunks_exact(3) {
            pixels.push(Color32::from_rgb(p[0], p[1], p[2]));
        }
        Ok(Some(ColorImage {
            size: [self.width as usize, self.height as usize],
            pixels,
        }))
    }
}

#[cfg(not(windows))]
pub(super) struct Frames {
    request: Option<mpsc::Sender<i64>>,
    output: mpsc::Receiver<Result<ColorImage>>,
    worker: Option<std::thread::JoinHandle<()>>,
    texture: Option<TextureHandle>,
    last: i64,
    failed: bool,
}
#[cfg(not(windows))]
impl Drop for Frames {
    fn drop(&mut self) {
        self.request.take();
        self.output = mpsc::channel().1;
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }
}
#[cfg(not(windows))]
impl Frames {
    pub(super) fn start(path: PathBuf, ctx: Context) -> Self {
        let (request, input) = mpsc::channel::<i64>();
        let (tx, output) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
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

#[cfg(all(test, not(windows)))]
pub(super) fn check_clip(path: &Path) {
    let mut decoder = Decoder::new(path).unwrap();
    let first = decoder.read(0).unwrap().unwrap();
    assert_eq!(first.size, [640, 360]);
    let second = decoder.read(24_000_000).unwrap().unwrap();
    assert!(first.pixels[0].g() > 70 && second.pixels[0].g() > 70);
    assert_ne!(first.pixels[0], second.pixels[0]);
}

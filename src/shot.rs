//! Screenshot and screen colour picker. The region is chosen with the desktop's
//! native region picker and captured with grim (Wayland) or ffmpeg X11 grab.
use super::*;
use layout::{MUTED, green, tr};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub copy: bool,
    pub save: bool,
    pub delay: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            copy: true,
            save: true,
            delay: 0,
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Pick,
    Screen,
}
#[derive(Default)]
pub struct Panel {
    path: Option<PathBuf>,
    preview: Option<TextureHandle>,
    color: Option<[u8; 3]>,
}
/// The shortcut works while the main window is hidden and its UI is asleep.
static LIVE: Mutex<Option<(Settings, bool)>> = Mutex::new(None);
static THUMB: Mutex<Option<image::RgbImage>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
pub fn configure(s: &Settings, sounds: bool) {
    *LIVE.lock().unwrap() = Some((s.clone(), sounds));
}

fn contains(r: &RECT, p: crate::POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn cursor_pos() -> crate::POINT {
    if let Ok(out) = std::process::Command::new("hyprctl").arg("cursorpos").output()
        && out.status.success()
        && let Some((x, y)) = String::from_utf8_lossy(&out.stdout).trim().split_once(',')
        && let (Ok(x), Ok(y)) = (x.trim().parse::<i32>(), y.trim().parse::<i32>())
    {
        return crate::POINT { x, y };
    }
    if let Ok(out) = std::process::Command::new("xdotool").args(["getmouselocation", "--shell"]).output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        let val = |name: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(name)?.trim().parse::<i32>().ok())
        };
        if let (Some(x), Some(y)) = (val("X="), val("Y=")) {
            return crate::POINT { x, y };
        }
    }
    crate::POINT { x: 0, y: 0 }
}
fn monitor_at(p: crate::POINT) -> RECT {
    let all = monitors();
    all.iter()
        .find(|r| contains(r, p))
        .or(all.first())
        .copied()
        .unwrap_or(RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        })
}
fn capture_region(r: RECT) -> Result<image::RgbImage> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w < 1 || h < 1 {
        return Err("timeout".into());
    }
    let geometry = format!("{},{} {}x{}", r.left, r.top, w, h);
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        if let Ok(out) = std::process::Command::new("grim")
            .args(["-g", &geometry, "-t", "png", "-"])
            .output()
            && out.status.success()
            && !out.stdout.is_empty()
            && let Ok(img) = image::load_from_memory(&out.stdout)
        {
            return Ok(img.to_rgb8());
        }
    }
    let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
    let input = format!("{display}+{},{}", r.left, r.top);
    let size = format!("{w}x{h}");
    let out = engine::hidden(std::process::Command::new(engine::tool("ffmpeg.exe")))
        .args([
            "-hide_banner", "-loglevel", "error", "-nostdin", "-f", "x11grab", "-video_size",
            &size, "-i", &input, "-frames:v", "1", "-f", "image2pipe", "-vcodec", "png", "-",
        ])
        .output()
        .map_err(err)?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err("timeout".into());
    }
    Ok(image::load_from_memory(&out.stdout).map_err(err)?.to_rgb8())
}
fn pick_region() -> Result<Option<RECT>> {
    let out = std::process::Command::new("slurp")
        .args(["-f", "%x %y %w %h"])
        .output()
        .map_err(|_| "slurp unavailable".to_string())?;
    if !out.status.success() {
        // Escape cancels slurp with a non-zero status.
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let vals: Vec<i32> = text.split_whitespace().filter_map(|s| s.parse().ok()).collect();
    if vals.len() != 4 {
        return Ok(None);
    }
    let (x, y, w, h) = (vals[0], vals[1], vals[2], vals[3]);
    if w < 1 || h < 1 {
        return Ok(None);
    }
    Ok(Some(RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }))
}
fn pick_color() -> Result<Option<[u8; 3]>> {
    // hyprpicker waits for a click and prints the picked colour.
    let out = std::process::Command::new("hyprpicker")
        .arg("-a")
        .output()
        .map_err(|_| "hyprpicker unavailable".to_string())?;
    if !out.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let hex = text.trim().trim_start_matches('#');
    if hex.len() < 6 {
        return Ok(None);
    }
    let parse = |s: &str| u8::from_str_radix(s, 16).ok();
    match (parse(&hex[0..2]), parse(&hex[2..4]), parse(&hex[4..6])) {
        (Some(r), Some(g), Some(b)) => Ok(Some([r, g, b])),
        _ => Ok(None),
    }
}
fn save(img: &image::RgbImage, folder: &Path) -> Result<PathBuf> {
    let dir = folder.join("Images");
    fs::create_dir_all(&dir).map_err(err)?;
    let tmp = tempfile::Builder::new()
        .prefix(".quant-")
        .tempdir_in(&dir)
        .map_err(err)?;
    let target = tmp
        .path()
        .join(format!("QUANT Screenshot {}.png", capture::stamp()));
    img.save(&target).map_err(err)?;
    engine::publish(&target, &dir)
}
fn take(app: &AppHandle, mode: Mode, s: &Settings) -> Result<Option<V>> {
    let r = match mode {
        Mode::Pick => {
            match pick_region()? {
                Some(r) => r,
                None => return Ok(None),
            }
        }
        Mode::Screen => monitor_at(cursor_pos()),
    };
    let img = capture_region(r)?;
    // Save first: a busy clipboard must not lose the picture.
    let path = if s.save {
        Some(save(&img, &folder(app.clone())?)?)
    } else {
        None
    };
    *THUMB.lock().unwrap() = Some(if img.width().max(img.height()) > 720 {
        image::DynamicImage::ImageRgb8(img.clone())
            .thumbnail(720, 720)
            .to_rgb8()
    } else {
        img.clone()
    });
    if s.copy || !s.save {
        let (width, height) = (img.width() as usize, img.height() as usize);
        let bytes = image::DynamicImage::ImageRgb8(img).into_rgba8().into_raw();
        arboard::Clipboard::new()
            .and_then(|mut b| {
                b.set_image(arboard::ImageData {
                    width,
                    height,
                    bytes: bytes.into(),
                })
            })
            .map_err(|_| "clipboard")?;
    }
    Ok(Some(json!({ "path": path })))
}
/// `from_window` hides QUANT first and brings it back afterwards.
pub fn start(app: &AppHandle, mode: Mode, from_window: bool) {
    if BUSY.swap(true, SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let (s, sounds) = LIVE.lock().unwrap().clone().unwrap_or_default();
        if from_window {
            app.visible(false);
            std::thread::sleep(Duration::from_millis(220) + Duration::from_secs(s.delay as u64));
        }
        let result = take(&app, mode, &s);
        BUSY.store(false, SeqCst);
        if from_window {
            app.visible(true);
        }
        match result {
            Ok(Some(v)) => {
                if sounds {
                    cues::play(cues::Cue::Saved);
                }
                let _ = app.emit("shot", v);
            }
            Ok(None) => {}
            Err(e) => {
                let _ = app.emit("capture-warning", e);
            }
        }
    });
}
impl App {
    pub fn shot_event(&mut self, v: V) {
        self.shot.path = serde_json::from_value(v["path"].clone()).unwrap_or_default();
        self.shot.color = serde_json::from_value(v["color"].clone()).ok();
        let en = self.p.en;
        if let Some([r, g, b]) = self.shot.color {
            self.success(&format!(
                "#{r:02X}{g:02X}{b:02X} · {}",
                tr(en, "Zkopírováno", "Copied")
            ));
            return;
        }
        self.shot.preview = THUMB.lock().unwrap().take().map(|img| {
            self.a.ctx.load_texture(
                "screenshot",
                ColorImage::from_rgb([img.width() as _, img.height() as _], &img),
                TextureOptions::LINEAR,
            )
        });
        self.files.dirty = true;
        self.success(if self.shot.path.is_some() {
            tr(en, "Snímek uložen", "Screenshot saved")
        } else {
            tr(en, "Snímek zkopírován", "Screenshot copied")
        });
    }
    pub fn shot_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        if layout::primary(ui, t("Vybrat oblast", "Select area")) {
            start(&self.a, Mode::Pick, true);
        }
        if layout::action_cell(ui, t("Celá obrazovka", "Whole screen"), false) {
            start(&self.a, Mode::Screen, true);
        }
        controls::hint(
            ui,
            t(
                "Táhni pro oblast, klikni na okno, Enter vezme celou obrazovku. C zkopíruje barvu pod kurzorem, Esc výběr zruší.",
                "Drag an area, click a window, or press Enter for the whole screen. C copies the colour under the cursor. Esc cancels.",
            ),
        );
        let s = &mut self.p.shot;
        controls::switch(
            ui,
            &mut s.copy,
            t("Zkopírovat do schránky", "Copy to clipboard"),
        );
        controls::switch(ui, &mut s.save, t("Uložit do knihovny", "Save to library"));
        controls::number(ui, t("Odpočet (s)", "Delay (s)"), &mut s.delay, 0, 10);
        self.key_row(ui, t("Zkratka", "Shortcut"), 4);
        if let Some([r, g, b]) = self.shot.color {
            let area = ui.allocate_space(vec2(ui.available_width(), 44.)).1;
            let swatch =
                Rect::from_center_size(area.left_center() + vec2(17., 0.), Vec2::splat(30.));
            ui.painter()
                .rect_filled(swatch, 8, Color32::from_rgb(r, g, b));
            ui.painter().text(
                swatch.right_center() + vec2(12., 0.),
                Align2::LEFT_CENTER,
                format!("#{r:02X}{g:02X}{b:02X}   ·   RGB {r}, {g}, {b}"),
                controls::font(14., true),
                layout::TEXT,
            );
        } else if let Some(tex) = &self.shot.preview {
            ui.add_space(6.);
            let size = tex.size_vec2();
            let scale = (ui.available_width() / size.x)
                .min(if controls::compact(ui) { 90. } else { 240. } / size.y)
                .min(1.);
            ui.add(Image::new((tex.id(), size * scale)).corner_radius(8));
            if let Some(path) = self.shot.path.clone() {
                ui.colored_label(
                    MUTED,
                    path.file_name().unwrap_or_default().to_string_lossy(),
                );
                if layout::action_cell(ui, t("Ukázat ve složce", "Show in folder"), false)
                    && let Err(e) = system::explore(&path, true)
                {
                    self.notice = record::message(en, &e);
                }
            }
        }
        let _ = pick_color;
    }
}

#[cfg(all(test, not(windows)))]
mod linux_tests {
    use super::*;
    #[test]
    #[ignore = "Captures the real screen"]
    fn screen_capture_saves_png() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = mpsc::channel();
        let a = AppHandle {
            ctx: Context::default(),
            hwnd: 1,
            hub: Default::default(),
            tx,
            quit: Default::default(),
            folder: Arc::new(Mutex::new(dir.path().to_owned())),
            intent: Arc::new(Mutex::new([false; 2])),
        };
        let result = take(
            &a,
            Mode::Screen,
            &Settings {
                copy: false,
                save: true,
                delay: 0,
            },
        )
        .unwrap()
        .expect("screenshot");
        let path: PathBuf = serde_json::from_value(result["path"].clone()).unwrap();
        let img = image::open(&path).unwrap();
        assert!(img.width() >= 640 && img.height() >= 480, "{}x{}", img.width(), img.height());
    }
}

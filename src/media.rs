use super::*;
use layout::*;
#[cfg(windows)]
use windows::Win32::{
    Foundation::HWND,
    Media::MediaFoundation::*,
    System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT,
    },
};
#[cfg(windows)]
use windows::core::HSTRING;
#[path = "frames.rs"]
mod frames;
// The last chosen playback volume, kept while QUANT runs.
static VOLUME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

#[cfg(windows)]
type PositionKind = windows::core::GUID;
#[cfg(not(windows))]
type PositionKind = i32;
#[cfg(windows)]
type PositionValue = PROPVARIANT;
#[cfg(not(windows))]
#[derive(Clone, Copy, Debug)]
struct PositionValue(i64);
#[cfg(not(windows))]
#[derive(Clone, Copy, Debug)]
struct BoolValue(bool);
#[cfg(not(windows))]
impl BoolValue {
    fn as_bool(self) -> bool {
        self.0
    }
}
#[cfg(windows)]
type PositionResult = windows::core::Result<PROPVARIANT>;
#[cfg(not(windows))]
type PositionResult = std::result::Result<PositionValue, String>;
#[cfg(windows)]
use windows::Win32::Media::MediaFoundation::MFP_POSITIONTYPE_100NS;
#[cfg(not(windows))]
const MFP_POSITIONTYPE_100NS: i32 = 0;
#[cfg(not(windows))]
const MFP_MEDIAPLAYER_STATE_PLAYING: i32 = 1;
#[cfg(not(windows))]
const MFP_MEDIAPLAYER_STATE_PAUSED: i32 = 2;
#[cfg(not(windows))]
impl TryFrom<&PositionValue> for i64 {
    type Error = ();
    fn try_from(v: &PositionValue) -> std::result::Result<i64, ()> {
        Ok(v.0)
    }
}
#[cfg(windows)]
fn position_value(ticks: i64) -> PositionValue {
    PROPVARIANT::from(ticks)
}
#[cfg(not(windows))]
fn position_value(ticks: i64) -> PositionValue {
    PositionValue(ticks)
}

#[cfg(windows)]
struct Video {
    child: isize,
    frames: Option<frames::Frames>,
    player: Option<IMFPMediaPlayer>,
    com: bool,
    mf: bool,
    last: Option<Rect>,
}
#[cfg(windows)]
impl Drop for Video {
    fn drop(&mut self) {
        self.frames = None;
        unsafe {
            if let Some(player) = self.player.take() {
                let _ = player.Shutdown();
                drop(player);
            }
            if self.child != 0 {
                DestroyWindow(self.child as _);
            }
            if self.mf {
                let _ = MFShutdown();
            }
            if self.com {
                CoUninitialize()
            }
        }
    }
}
#[cfg(windows)]
impl Video {
    fn load(hwnd: isize, path: &Path) -> Result<Self> {
        unsafe {
            let mut v = Self {
                child: 0,
                frames: None,
                player: None,
                com: CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok(),
                mf: false,
                last: None,
            };
            MFStartup(MF_VERSION, 0).map_err(err)?;
            v.mf = true;
            let class: Vec<u16> = "STATIC".encode_utf16().chain([0]).collect();
            let child = CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                hwnd as _,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if child.is_null() {
                return Err(err(std::io::Error::last_os_error()));
            }
            v.child = child as isize;
            MFPCreateMediaPlayer(
                &HSTRING::from(path.as_os_str()),
                true,
                MFP_OPTION_NONE,
                None,
                Some(HWND(child)),
                Some(&mut v.player),
            )
            .map_err(err)?;
            let Some(player) = &v.player else {
                return Err("Media Foundation".into());
            };
            let _ = player.SetVolume(f32::from_bits(VOLUME.load(SeqCst)));
            Ok(v)
        }
    }
    fn paint(&mut self, ui: &mut Ui, r: Rect, path: &Path, seconds: f64, large: bool) {
        if large {
            let frames = self
                .frames
                .get_or_insert_with(|| frames::Frames::start(path.to_owned(), ui.ctx().clone()));
            if frames.paint(ui, r, seconds) {
                if self.last.take().is_some() {
                    unsafe {
                        ShowWindow(self.child as _, SW_HIDE);
                    }
                }
                return;
            }
        } else {
            self.frames = None;
        }
        let scale = ui.ctx().pixels_per_point();
        let rect = Rect::from_min_size((r.min.to_vec2() * scale).to_pos2(), r.size() * scale);
        if self.last != Some(rect) {
            unsafe {
                SetWindowPos(
                    self.child as _,
                    HWND_TOP,
                    rect.left() as _,
                    rect.top() as _,
                    rect.width() as _,
                    rect.height() as _,
                    SWP_SHOWWINDOW | SWP_NOACTIVATE,
                );
                let _ = self.player.as_ref().unwrap().UpdateVideo();
            }
            self.last = Some(rect);
        }
    }
}
#[cfg(not(windows))]
#[derive(Clone)]
struct Player {
    state: Arc<Mutex<PlayerState>>,
    path: PathBuf,
    child: Arc<Mutex<Option<std::process::Child>>>,
}
#[cfg(not(windows))]
struct PlayerState {
    playing: bool,
    base: i64,
    since: Instant,
    duration: i64,
    muted: bool,
    volume: f32,
}
#[cfg(not(windows))]
impl PositionValue {
    fn secs(&self) -> f64 {
        (self.0.max(0) as f64) / 1e7
    }
}
#[cfg(not(windows))]
#[allow(non_snake_case)]
impl Player {
    fn new(path: &Path) -> Result<Self> {
        let probe = engine::hidden(std::process::Command::new(engine::tool("ffprobe.exe")))
            .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"])
            .arg(path)
            .output()
            .map_err(err)?;
        let duration = String::from_utf8_lossy(&probe.stdout)
            .trim()
            .parse::<f64>()
            .unwrap_or(0.0)
            .max(0.0);
        Ok(Self {
            state: Arc::new(Mutex::new(PlayerState {
                playing: false,
                base: 0,
                since: Instant::now(),
                duration: (duration * 1e7) as i64,
                muted: false,
                volume: f32::from_bits(VOLUME.load(SeqCst)),
            })),
            path: path.to_owned(),
            child: Arc::new(Mutex::new(None)),
        })
    }
    fn current(&self) -> PlayerState {
        let s = self.state.lock().unwrap();
        PlayerState {
            playing: s.playing,
            base: s.base,
            since: s.since,
            duration: s.duration,
            muted: s.muted,
            volume: s.volume,
        }
    }
    fn stop_child(&self) {
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    fn spawn_audio(&self, from_ticks: i64) {
        self.stop_child();
        let s = self.current();
        let mut cmd = std::process::Command::new("ffplay");
        cmd.args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-ss"])
            .arg(format!("{:.3}", from_ticks.max(0) as f64 / 1e7))
            .arg("-volume")
            .arg(format!("{}", (s.volume.max(0.0).min(1.0) * 100.0).round() as i32))
            .arg(&self.path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if s.muted {
            cmd.arg("-an");
        }
        if let Ok(child) = cmd.spawn() {
            *self.child.lock().unwrap() = Some(child);
        }
    }
    fn GetState(&self) -> std::result::Result<i32, String> {
        let s = self.current();
        Ok(if s.playing { MFP_MEDIAPLAYER_STATE_PLAYING } else { MFP_MEDIAPLAYER_STATE_PAUSED })
    }
    fn GetPosition(&self, _kind: &PositionKind) -> PositionResult {
        let s = self.current();
        let pos = if s.playing {
            s.base + s.since.elapsed().as_nanos() as i64 / 100
        } else {
            s.base
        };
        Ok(PositionValue(pos.min(s.duration.max(0))))
    }
    fn GetDuration(&self, _kind: &PositionKind) -> PositionResult {
        Ok(PositionValue(self.current().duration))
    }
    fn GetMute(&self) -> std::result::Result<BoolValue, String> {
        Ok(BoolValue(self.current().muted))
    }
    fn GetVolume(&self) -> std::result::Result<f32, String> {
        Ok(self.current().volume)
    }
    fn SetPosition(&self, _kind: &PositionKind, value: &PositionValue) -> std::result::Result<(), String> {
        let mut s = self.state.lock().unwrap();
        s.base = value.0.clamp(0, s.duration.max(0));
        s.since = Instant::now();
        let playing = s.playing;
        drop(s);
        if playing {
            self.spawn_audio(value.0);
        }
        Ok(())
    }
    fn Play(&self) -> std::result::Result<(), String> {
        let mut s = self.state.lock().unwrap();
        if s.playing {
            return Ok(());
        }
        if s.base >= s.duration.max(0) {
            s.base = 0;
        }
        s.playing = true;
        s.since = Instant::now();
        let at = s.base;
        drop(s);
        self.spawn_audio(at);
        Ok(())
    }
    fn Pause(&self) -> std::result::Result<(), String> {
        let mut s = self.state.lock().unwrap();
        if s.playing {
            let pos = s.base + s.since.elapsed().as_nanos() as i64 / 100;
            s.base = pos.min(s.duration.max(0));
            s.playing = false;
        }
        drop(s);
        self.stop_child();
        Ok(())
    }
    fn SetMute(&self, muted: bool) -> std::result::Result<(), String> {
        let mut s = self.state.lock().unwrap();
        s.muted = muted;
        let playing = s.playing;
        let at = if playing { s.base + s.since.elapsed().as_nanos() as i64 / 100 } else { s.base };
        drop(s);
        if playing {
            self.spawn_audio(at.min(self.current().duration));
        }
        Ok(())
    }
    fn SetVolume(&self, volume: f32) -> std::result::Result<(), String> {
        let mut s = self.state.lock().unwrap();
        s.volume = volume.clamp(0.0, 1.0);
        let playing = s.playing;
        let at = if playing { s.base + s.since.elapsed().as_nanos() as i64 / 100 } else { s.base };
        drop(s);
        if playing {
            self.spawn_audio(at.min(self.current().duration));
        }
        Ok(())
    }
    fn UpdateVideo(&self) -> std::result::Result<(), String> {
        Ok(())
    }
    fn Shutdown(&self) -> std::result::Result<(), String> {
        self.Pause()
    }
}
#[cfg(not(windows))]
impl Drop for Player {
    fn drop(&mut self) {
        self.stop_child();
    }
}
#[cfg(not(windows))]
struct Video {
    frames: Option<frames::Frames>,
    player: Option<Player>,
}
#[cfg(not(windows))]
impl Video {
    fn load(_hwnd: isize, path: &Path) -> Result<Self> {
        let player = Player::new(path)?;
        Ok(Self { frames: None, player: Some(player) })
    }
    fn paint(&mut self, ui: &mut Ui, r: Rect, path: &Path, seconds: f64, _large: bool) {
        let frames = self
            .frames
            .get_or_insert_with(|| frames::Frames::start(path.to_owned(), ui.ctx().clone()));
        frames.paint(ui, r, seconds);
    }
}

pub struct Preview {
    path: PathBuf,
    image: Option<TextureHandle>,
    video: Option<Video>,
    start: f64,
    end: f64,
    audio: bool,
    fullscreen: bool,
    trim: bool,
}
impl Preview {
    #[cfg(test)]
    pub fn demo() -> Self {
        Self {
            path: "QUANT Clip 2026-12-13 11-18-11.mp4".into(),
            image: None,
            video: None,
            start: 0.,
            end: 30.,
            audio: false,
            fullscreen: false,
            trim: false,
        }
    }
    fn new(a: &AppHandle, e: &engine::Entry) -> Result<Self> {
        let mut view = Preview {
            path: e.path.clone(),
            image: None,
            video: None,
            start: 0.,
            end: 0.,
            audio: matches!(e.kind, "audio" | "voice"),
            fullscreen: false,
            trim: false,
        };
        if e.kind == "image" {
            let img = image::open(&e.path)
                .map_err(err)?
                .thumbnail(1500, 1000)
                .into_rgba8();
            view.image = Some(a.ctx.load_texture(
                "preview",
                ColorImage::from_rgba_unmultiplied([img.width() as _, img.height() as _], &img),
                Default::default(),
            ));
        } else {
            view.video = Some(Video::load(a.hwnd, &e.path)?)
        }
        Ok(view)
    }
}
#[derive(Default)]
pub struct FileUI {
    pub filter: String,
    pub query: String,
    sort: String,
    searching: bool,
    thumbs: HashMap<ThumbKey, Option<TextureHandle>>,
    loading: Option<mpsc::Receiver<(ThumbKey, Option<ColorImage>)>>,
    pub rename: Option<(usize, String)>,
    pub feedback: Option<(String, Instant)>,
    pub pending: bool,
    pub dirty: bool,
    focus: bool,
}
type ThumbKey = (PathBuf, u64, u64);
impl FileUI {
    fn thumb(&mut self, ctx: &Context, e: &engine::Entry, live: bool) -> Option<TextureHandle> {
        if matches!(e.kind, "audio" | "voice") {
            return None;
        }
        let key = (e.path.clone(), e.modified, e.size);
        if let Some(t) = self.thumbs.get(&key) {
            return t.clone();
        }
        if live && self.loading.is_none() {
            let (tx, rx) = mpsc::channel();
            self.loading = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let img = engine::thumbnail(&key.0, &dir().join("thumbs"))
                    .ok()
                    .and_then(|path| image::open(path).ok())
                    .map(|img| {
                        let rgb = img.thumbnail(360, 204).to_rgb8();
                        ColorImage::from_rgb([rgb.width() as _, rgb.height() as _], &rgb)
                    });
                let _ = tx.send((key, img));
                ctx.request_repaint();
            });
        }
        None
    }
    #[cfg(test)]
    pub(super) fn sample_video(&mut self, ctx: &Context, entries: &[engine::Entry]) {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("sample.mp4");
        let ok = engine::hidden(std::process::Command::new(engine::tool("ffmpeg.exe")))
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=480x270:rate=10:duration=2",
                "-c:v",
                "libx264",
            ])
            .arg(&file)
            .status()
            .unwrap();
        assert!(ok.success());
        let img = image::open(engine::thumbnail(&file, tmp.path()).unwrap())
            .unwrap()
            .to_rgb8();
        let tex = ctx.load_texture(
            "offline-thumbnail",
            ColorImage::from_rgb([img.width() as _, img.height() as _], &img),
            TextureOptions::LINEAR,
        );
        for entry in entries {
            self.thumbs.insert(
                (entry.path.clone(), entry.modified, entry.size),
                Some(tex.clone()),
            );
        }
    }
    fn receive_thumbnail(&mut self, ctx: &Context) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok((id, img)) => {
                    if self.thumbs.len() >= 96 {
                        self.thumbs.clear()
                    }
                    self.thumbs.insert(
                        id,
                        img.map(|c| ctx.load_texture("thumbnail", c, TextureOptions::LINEAR)),
                    );
                    self.loading = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.loading = None,
                _ => {}
            }
        }
    }
}
fn icon_button(
    ui: &mut Ui,
    icons: &HashMap<String, TextureHandle>,
    rect: Rect,
    key: &str,
    hint: &str,
    accent: Color32,
) -> bool {
    let resp = ui
        .interact(rect, ui.id().with(("icon", key, hint)), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    controls::tooltip(&resp, hint);
    let hover = ui.ctx().animate_bool(resp.id.with("hover"), resp.hovered());
    ui.painter().rect_filled(
        rect,
        7,
        accent.gamma_multiply(if resp.is_pointer_button_down_on() {
            0.18
        } else {
            0.10 * hover
        }),
    );
    if let Some(texture) = icons.get(key) {
        ui.painter().image(
            texture.id(),
            Rect::from_center_size(
                rect.center(),
                Vec2::splat(if matches!(key, "rename" | "trash") {
                    if controls::compact(ui) { 19. } else { 23. }
                } else if controls::compact(ui) {
                    16.
                } else {
                    19.
                }),
            ),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            MUTED.lerp_to_gamma(accent, hover),
        );
    }
    resp.clicked()
}
impl App {
    pub fn success(&mut self, label: &str) {
        self.notice.clear();
        self.files.feedback = Some((label.into(), Instant::now()));
        self.a.ctx.request_repaint();
    }
    pub fn cancel_file_edit(&mut self) {
        self.files.rename = None;
        self.delete = None;
        self.files.focus = false;
    }
    pub fn open_output(&mut self) {
        if let Err(e) = system::explore(&self.p.folder, false) {
            self.notice = record::message(self.p.en, &e)
        }
    }
    fn copy_media(&mut self, path: &Path) {
        match system::copy_file(self.a.hwnd, path) {
            Ok(()) => self.success(tr(
                self.p.en,
                "Zkopírováno · vlož přes Ctrl+V",
                "File copied · paste with Ctrl+V",
            )),
            Err(msg) => self.notice = record::message(self.p.en, &msg),
        }
    }
    pub fn feedback_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let error = !self.notice.is_empty();
        let working = self.files.pending || self.busy;
        let (msg, color) = if working {
            (
                if self.files.pending {
                    tr(en, "Přesouvám do koše…", "Moving to Recycle Bin…")
                } else {
                    tr(en, "Zpracovávám…", "Working…")
                },
                TEXT,
            )
        } else if error {
            self.files.feedback = None;
            (self.notice.as_str(), RED)
        } else if let Some((msg, time)) = &self.files.feedback {
            let left = Duration::from_secs(3).saturating_sub(time.elapsed());
            if left.is_zero() {
                self.files.feedback = None;
                return;
            }
            ui.ctx().request_repaint_after(left);
            (msg.as_str(), green())
        } else {
            return;
        };
        let small = controls::compact(ui);
        // The notice slides open and pushes the page down.
        let shown = controls::enter(ui.ctx(), Id::new("feedback"), Id::new(msg).value());
        let r = ui
            .allocate_space(vec2(
                ui.available_width(),
                if small { 34. } else { 40. } * (0.4 + 0.6 * shown),
            ))
            .1;
        ui.painter().rect(
            r,
            8,
            PANEL.lerp_to_gamma(color, if working { 0.025 } else { 0.055 }),
            Stroke::new(1.0_f32, LINE.lerp_to_gamma(color, 0.12)),
            StrokeKind::Inside,
        );
        let pos = r.left_center() + vec2(18., 0.);
        if working {
            ui.put(
                Rect::from_center_size(pos, Vec2::splat(16.)),
                Spinner::new().size(14.),
            );
        } else if error {
            ui.painter()
                .circle_stroke(pos, 7., Stroke::new(1.35_f32, color));
            ui.painter().text(
                pos,
                Align2::CENTER_CENTER,
                "!",
                controls::font(12., true),
                color,
            );
        } else {
            self.icon(ui.painter(), "check", pos, 16., green())
        }
        let right = if self.busy { 86. } else { 38. };
        let g = controls::single_line(
            ui,
            msg,
            controls::font(if small { 12. } else { 13. }, false),
            TEXT,
            r.width() - 33. - right,
        );
        if g.elided {
            ui.interact(
                r.shrink2(vec2(right, 0.)),
                ui.id().with("msg"),
                Sense::hover(),
            )
            .on_hover_text(msg);
        }
        ui.painter()
            .galley(r.left_center() + vec2(33., -g.size().y * 0.5), g, TEXT);
        if self.busy {
            if ui
                .put(
                    Rect::from_center_size(r.right_center() - vec2(42., 0.), vec2(74., 25.)),
                    Button::new(tr(en, "Zrušit", "Cancel")),
                )
                .clicked()
            {
                self.cancel.store(true, SeqCst)
            }
        } else if !working
            && icon_button(
                ui,
                &self.icons,
                Rect::from_center_size(r.right_center() - vec2(18., 0.), Vec2::splat(26.)),
                "hide",
                tr(en, "Zavřít", "Dismiss"),
                TEXT,
            )
        {
            self.files.feedback = None;
            self.notice.clear();
        }
    }
    fn file_dialog(&mut self, ui: &mut Ui, i: usize) {
        let en = self.p.en;
        let trash = self.delete.is_some();
        let Some(e) = self.lib.get(i).cloned() else {
            self.cancel_file_edit();
            return;
        };
        let small = controls::compact(ui);
        let mut accept = false;
        let mut cancel = false;
        let width = ui.available_width().min(620.);
        let inset = (ui.available_width() - width) / 2.;
        ui.add_space(if small { 3. } else { 46. });
        let rect = ui.available_rect_before_wrap().shrink2(vec2(inset, 0.));
        ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
            Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1.0_f32, LINE))
                .corner_radius(12)
                .inner_margin(if small { 17 } else { 30 })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.spacing_mut().item_spacing =
                        if small { vec2(9., 10.) } else { vec2(14., 16.) };
                    let head = ui
                        .allocate_space(vec2(ui.available_width(), if small { 30. } else { 40. }))
                        .1;
                    self.icon(
                        ui.painter(),
                        if trash { "trash" } else { "rename" },
                        head.left_center() + vec2(14., 0.),
                        if small { 22. } else { 27. },
                        if trash { RED } else { TEXT },
                    );
                    ui.painter().text(
                        head.left_center() + vec2(if small { 34. } else { 42. }, 0.),
                        Align2::LEFT_CENTER,
                        if trash {
                            tr(en, "Přesunout do koše?", "Move to Recycle Bin?")
                        } else {
                            tr(en, "Přejmenovat soubor", "Rename file")
                        },
                        controls::font(if small { 18. } else { 23. }, true),
                        TEXT,
                    );
                    ui.add_space(2.);
                    if let Some((_, name)) = &mut self.files.rename {
                        let ext = e.path.extension().and_then(|v| v.to_str()).unwrap_or("mp4");
                        ui.horizontal(|ui| {
                            let field = ui.add(
                                TextEdit::singleline(name)
                                    .desired_width(
                                        ui.available_width() - if small { 76. } else { 94. },
                                    )
                                    .font(controls::font(if small { 16. } else { 19. }, false))
                                    .margin(Margin::symmetric(11, 12)),
                            );
                            if self.files.focus {
                                self.files.focus = false;
                                field.request_focus();
                                use eframe::egui::text::{CCursor, CCursorRange};
                                if let Some(mut state) = TextEdit::load_state(ui.ctx(), field.id) {
                                    state.cursor.set_char_range(Some(CCursorRange::two(
                                        CCursor::new(0),
                                        CCursor::new(name.chars().count()),
                                    )));
                                    state.store(ui.ctx(), field.id);
                                }
                            }
                            accept = field.lost_focus() && ui.input(|k| k.key_pressed(Key::Enter));
                            ui.colored_label(MUTED, format!(".{ext}"));
                        });
                    } else {
                        ui.add(
                            Label::new(
                                RichText::new(&e.name)
                                    .font(controls::font(if small { 16. } else { 19. }, true))
                                    .color(TEXT),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&e.name);
                        ui.colored_label(
                            MUTED,
                            tr(
                                en,
                                "Soubor můžeš obnovit z koše.",
                                "You can restore this file from the Recycle Bin.",
                            ),
                        );
                    }
                    ui.add_space(if small { 8. } else { 16. });
                    ui.columns(2, |cols| {
                        let button = |u: &mut Ui, label: &str, fill: Color32, fg: Color32| {
                            let w = u.available_width();
                            u.add_sized(
                                vec2(w, if small { 44. } else { 53. }),
                                Button::new(
                                    RichText::new(label)
                                        .font(controls::font(if small { 15. } else { 17. }, true))
                                        .color(fg),
                                )
                                .fill(fill)
                                .corner_radius(9),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        };
                        cancel = button(&mut cols[0], tr(en, "Zrušit", "Cancel"), LINE, TEXT);
                        accept |= button(
                            &mut cols[1],
                            if trash {
                                tr(en, "Do koše", "Move to bin")
                            } else {
                                tr(en, "Uložit", "Save")
                            },
                            if trash { RED } else { TEXT },
                            BG,
                        );
                    });
                });
        });
        if cancel {
            self.cancel_file_edit();
            self.notice.clear()
        } else if accept {
            if trash {
                self.cancel_file_edit();
                self.files.pending = true;
                let folder = self.p.folder.clone();
                let a = self.a.clone();
                std::thread::spawn(move || {
                    let res = engine::trash_entry(
                        &folder,
                        &e.path,
                        e.size,
                        e.modified,
                        &dir().join("thumbs"),
                    );
                    let _ = a.emit("trash-done", res.err());
                });
            } else if let Some((_, name)) = &self.files.rename {
                match engine::rename_entry(&self.p.folder, &e, name, &dir().join("thumbs")) {
                    Ok(_) => {
                        self.library_load();
                        self.success(tr(en, "Soubor přejmenován", "File renamed"))
                    }
                    Err(e) => self.notice = record::message(en, &e),
                }
            }
        }
    }
    pub fn library_load(&mut self) {
        self.cancel_file_edit();
        self.files.dirty = false;
        self.lib = engine::library(&self.p.folder);
    }
    pub fn library_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        if self.files.pending {
            return;
        }
        if let Some(i) = self
            .delete
            .or_else(|| self.files.rename.as_ref().map(|(i, _)| *i))
        {
            self.file_dialog(ui, i);
            return;
        }
        let small = controls::compact(ui);
        let r = ui
            .allocate_space(vec2(ui.available_width(), if small { 29. } else { 36. }))
            .1;
        let t = |cs, en_| tr(en, cs, en_);
        let w = (r.width() - 102.) * 0.5;
        let kinds = [
            ("", t("Vše", "All")),
            ("clip", t("Klipy", "Clips")),
            ("recording", t("Záznamy", "Recordings")),
            ("voice", t("Hlas", "Voice")),
            ("video", t("Videa", "Videos")),
            ("image", t("Obrázky", "Images")),
            ("audio", t("Zvuk", "Audio")),
        ]
        .map(|(k, n)| (k.to_owned(), n.to_owned()));
        let sorts = [
            ("", t("Nejnovější", "Newest")),
            ("old", t("Nejstarší", "Oldest")),
            ("name", t("Název", "Name")),
            ("size", t("Velikost", "Size")),
        ]
        .map(|(k, n)| (k.to_owned(), n.to_owned()));
        let r1 = r.with_max_x(r.left() + w);
        controls::combo(ui, r1, "kind", "", &mut self.files.filter, &kinds);
        controls::combo(
            ui,
            r1.translate(vec2(w + 6., 0.)),
            "sort",
            "",
            &mut self.files.sort,
            &sorts,
        );
        for (i, key, hint) in [
            (0, "folder", t("Otevřít složku", "Open folder")),
            (1, "refresh", t("Obnovit", "Refresh")),
            (2, "glass", t("Hledat", "Search")),
        ] {
            let area = Rect::from_center_size(
                r.right_center() - vec2(15. + i as f32 * 32., 0.),
                vec2(30., r.height()),
            );
            if icon_button(
                ui,
                &self.icons,
                area,
                key,
                hint,
                if i == 2 && self.files.searching {
                    green()
                } else {
                    TEXT
                },
            ) {
                match i {
                    0 => self.open_output(),
                    1 => {
                        self.files.thumbs.clear();
                        self.library_load()
                    }
                    _ => {
                        self.files.searching = !self.files.searching;
                        self.files.query.clear();
                        if self.files.searching {
                            ui.memory_mut(|m| m.request_focus(Id::new("library-search")))
                        }
                    }
                }
            }
        }
        if self.files.searching {
            ui.add(
                TextEdit::singleline(&mut self.files.query)
                    .id(Id::new("library-search"))
                    .desired_width(f32::INFINITY)
                    .hint_text(t("Název souboru", "Search by filename")),
            );
        }
        let q = self.files.query.trim().to_lowercase();
        let mut order: Vec<usize> = (0..self.lib.len())
            .filter(|&i| {
                let e = &self.lib[i];
                (self.files.filter.is_empty() || self.files.filter == e.kind)
                    && e.name.to_lowercase().contains(&q)
            })
            .collect();
        match self.files.sort.as_str() {
            "old" => order.reverse(),
            "size" => order.sort_by_key(|&i| std::cmp::Reverse(self.lib[i].size)),
            "name" => order.sort_by_cached_key(|&i| self.lib[i].name.to_lowercase()),
            _ => {}
        }
        if order.is_empty() {
            ui.add_space(12.);
            ui.colored_label(
                MUTED,
                if self.lib.is_empty() {
                    t(
                        "Zde uvidíš uložené klipy a další média.",
                        "Saved clips and media will appear here.",
                    )
                } else {
                    t("Žádné výsledky.", "No matching files.")
                },
            );
        }
        self.files.receive_thumbnail(ui.ctx());
        let mut action = None;
        for i in order {
            let e = &self.lib[i];
            ui.push_id(i, |ui| {
                let r = ui
                    .allocate_space(vec2(ui.available_width(), if small { 94. } else { 100. }))
                    .1;
                if !ui.is_rect_visible(r) {
                    return;
                }
                let side = if small { 31. } else { 38. };
                let bin = Rect::from_center_size(
                    r.right_center() - vec2(side * 0.5 + 7., if small { -25. } else { 0. }),
                    Vec2::splat(side),
                );
                let step = vec2(-side - 5., 0.);
                let folder = bin.translate(step);
                let share = folder.translate(step);
                let rename = share.translate(step);
                let body = if small {
                    r.with_max_y(rename.top() - 1.)
                } else {
                    r.with_max_x(rename.left() - 4.)
                };
                let area = Rect::from_min_size(
                    r.min + vec2(7., 7.),
                    vec2(if small { 105. } else { 152. }, r.height() - 14.),
                );
                let mut open = ui.interact(body, ui.id().with("open-file"), Sense::click());
                if small {
                    open = open.union(ui.interact(
                        area.with_min_y(body.bottom()),
                        ui.id().with("open-thumb"),
                        Sense::click(),
                    ));
                }
                let open = open.on_hover_cursor(CursorIcon::PointingHand);
                let hover = ui.ctx().animate_bool(open.id.with("hover"), open.hovered());
                let bg = PANEL.lerp_to_gamma(Color32::from_rgb(33, 33, 38), hover);
                ui.painter()
                    .rect(r, 9, bg, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
                ui.painter().rect_filled(area, 6, Color32::from_gray(8));
                if let Some(tex) = self.files.thumb(ui.ctx(), e, self.a.hwnd != 0) {
                    let size = tex.size_vec2();
                    let factor = (area.width() / size.x).min(area.height() / size.y);
                    ui.painter().image(
                        tex.id(),
                        Rect::from_center_size(area.center(), size * factor),
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        Color32::WHITE,
                    );
                } else {
                    if let Some(icon) = self.icons.get(match e.kind {
                        "audio" | "voice" => "audio",
                        "image" => "image",
                        _ => "play",
                    }) {
                        ui.painter().image(
                            icon.id(),
                            Rect::from_center_size(area.center(), Vec2::splat(22.)),
                            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                            MUTED,
                        );
                    }
                }
                // Kind label in the top left corner, coloured like the rest of QUANT.
                let (kind, dot) = match e.kind {
                    "clip" => (t("Klip", "Clip"), green()),
                    "recording" => (t("Záznam", "Recording"), Color32::from_rgb(255, 92, 108)),
                    "voice" => (t("Hlas", "Voice"), Color32::from_rgb(196, 140, 255)),
                    "video" => (t("Video", "Video"), Color32::from_rgb(125, 194, 255)),
                    "audio" => (t("Zvuk", "Audio"), Color32::from_rgb(255, 196, 90)),
                    _ => (t("Obrázek", "Image"), Color32::from_rgb(110, 220, 210)),
                };
                let label = ui.painter().layout_no_wrap(
                    kind.to_owned(),
                    controls::font(if small { 10.5 } else { 11. }, true),
                    TEXT,
                );
                let badge = Rect::from_min_size(
                    area.left_top() + vec2(5., 5.),
                    vec2(label.size().x + 23., if small { 17. } else { 19. }),
                );
                ui.painter().rect(
                    badge,
                    badge.height() / 2.,
                    Color32::from_rgba_unmultiplied(14, 14, 17, 225),
                    Stroke::new(1.0_f32, Color32::from_white_alpha(28)),
                    StrokeKind::Inside,
                );
                ui.painter()
                    .circle_filled(badge.left_center() + vec2(9., 0.), 3., dot);
                ui.painter().galley(
                    pos2(badge.left() + 16., badge.center().y - label.size().y / 2.),
                    label,
                    TEXT,
                );
                let x = area.right() + 10.;
                let title = controls::single_line(
                    ui,
                    &e.name,
                    controls::font(if small { 13. } else { 15. }, true),
                    TEXT,
                    body.right() - x - 7.,
                );
                if title.elided {
                    controls::tooltip(&open, &e.name);
                }
                ui.painter()
                    .galley(pos2(x, body.center().y - 18.), title, TEXT);
                let stamp = chrono::DateTime::from_timestamp_millis(e.modified as i64)
                    .map(|d| {
                        d.with_timezone(&chrono::Local)
                            .format("%d.%m.%y  %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                let meta = controls::single_line(
                    ui,
                    &format!("{}  ·  {}", stamp, share::bytes(e.size)),
                    controls::font(12., false),
                    MUTED,
                    body.right() - x - 5.,
                );
                ui.painter()
                    .galley(pos2(x, body.center().y + 4.), meta, MUTED);
                if open.clicked() {
                    action = Some((i, "preview"))
                }
                for (bounds, icon, hint, fg) in [
                    (rename, "rename", tr(en, "Přejmenovat", "Rename"), TEXT),
                    (
                        share,
                        "share",
                        tr(en, "Sdílet · kopírovat soubor", "Share · copy file"),
                        TEXT,
                    ),
                    (
                        folder,
                        "folder",
                        tr(en, "Zobrazit ve složce", "Show in folder"),
                        TEXT,
                    ),
                    (
                        bin,
                        "trash",
                        tr(en, "Přesunout do koše", "Move to recycle bin"),
                        RED,
                    ),
                ] {
                    if icon_button(ui, &self.icons, bounds, icon, hint, fg) {
                        action = Some((i, icon))
                    }
                }
            });
        }
        if let Some((i, what)) = action {
            self.notice.clear();
            self.files.feedback = None;
            let e = &self.lib[i];
            match what {
                "trash" => self.delete = Some(i),
                "rename" => {
                    self.files.rename = Some((
                        i,
                        e.path
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into(),
                    ));
                    self.files.focus = true
                }
                "share" => self.copy_media(&e.path.clone()),
                "folder" => {
                    if let Err(msg) = system::explore(&e.path, true) {
                        self.notice = record::message(en, &msg)
                    }
                }
                _ => match Preview::new(&self.a, e) {
                    Ok(v) => self.preview = Some(v),
                    Err(msg) => {
                        self.notice = format!(
                            "{} · {msg}",
                            tr(en, "Soubor se nepodařilo otevřít", "Can't open file")
                        )
                    }
                },
            }
        }
    }
    pub fn close_preview(&mut self) {
        if let Some(v) = self.preview.take()
            && v.fullscreen
        {
            self.a
                .ctx
                .send_viewport_cmd(ViewportCommand::Fullscreen(false));
        }
    }
    pub fn preview_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let small = controls::compact(ui);
        let v = self.preview.as_mut().unwrap();
        let bounds = ui.available_rect_before_wrap();
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        let full = v.fullscreen;
        let mut close = escape && !full && !v.trim;
        if escape && !full {
            v.trim = false
        }
        let mut toggle = ui.input(|i| i.key_pressed(Key::F11)) || (escape && full);
        let mut copy = false;
        let mut cut = false;
        let d = if small { 30. } else { 36. };
        let pad = if small { 10. } else { 22. };
        let top = if full {
            0.
        } else if small {
            39.
        } else {
            54.
        };
        let bottom = if small { 43. } else { 56. };
        let trim = if v.trim {
            if small { 42. } else { 50. }
        } else {
            0.
        };
        let rect = |x, y| Rect::from_center_size(pos2(x, y), Vec2::splat(d));
        let icon = |ui: &mut Ui, key: &str, x, y, hint: &str| {
            icon_button(ui, &self.icons, rect(x, y), key, hint, TEXT)
        };
        let left = bounds.left() + pad + d / 2.;
        let right = bounds.right() - pad - d / 2.;
        let mut flash = false;
        let mut message = None;
        if !self.notice.is_empty() {
            message = Some((self.notice.as_str(), RED))
        } else if let Some((s, t)) = &self.files.feedback {
            let left = Duration::from_secs(3).saturating_sub(t.elapsed());
            if !left.is_zero() {
                message = Some((s.as_str(), green()));
                ui.ctx().request_repaint_after(left);
            }
        }
        if !full {
            let y = bounds.top() + top / 2.;
            close |= icon(
                ui,
                "back",
                left,
                y,
                tr(en, "Zpět do knihovny", "Back to library"),
            );
            copy = icon(
                ui,
                "share",
                right - d - 3.,
                y,
                tr(en, "Sdílet · kopírovat soubor", "Share · copy file"),
            );
            close |= icon_button(
                ui,
                &self.icons,
                rect(right, y),
                "hide",
                tr(en, "Zavřít", "Close"),
                RED,
            );
            let name = v.path.file_name().unwrap_or_default().to_string_lossy();
            let (title, color) = message.unwrap_or((&name, TEXT));
            let x = left + d / 2. + 7.;
            let space = right - 1.5 * d - x - 9.;
            let drag = ui.interact(
                Rect::from_min_size(pos2(x, bounds.top()), vec2(space, top)),
                ui.id().with("drag-player"),
                Sense::drag(),
            );
            if drag.drag_started() {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag)
            }
            let g = controls::single_line(
                ui,
                title,
                controls::font(if small { 13. } else { 15. }, true),
                color,
                space,
            );
            if g.elided {
                controls::tooltip(&drag, title)
            }
            ui.painter().galley(pos2(x, y - g.size().y / 2.), g, color);
            flash = message.is_some();
        }
        let stage = bounds
            .with_min_y(bounds.top() + top)
            .with_max_y(bounds.bottom() - bottom - trim);
        let margin = if full {
            0.
        } else if small {
            20.
        } else {
            46.
        };
        let r = stage.shrink2(vec2(margin, 0.));
        close |= !full
            && ui.input(|i| {
                i.pointer.primary_clicked()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| stage.contains(p) && !r.contains(p))
            });
        ui.painter().rect_filled(stage, 0, Color32::BLACK);
        let y = bounds.bottom() - bottom / 2.;
        toggle |= icon(
            ui,
            if full { "exitfull" } else { "expand" },
            right,
            y,
            if full {
                tr(en, "Zpět do okna · Esc", "Exit fullscreen · Esc")
            } else {
                tr(en, "Celá obrazovka · F11", "Fullscreen · F11")
            },
        );
        if let Some(tex) = &v.image {
            let size = tex.size_vec2();
            let fit = size * (r.width() / size.x).min(r.height() / size.y);
            ui.painter().image(
                tex.id(),
                Rect::from_center_size(r.center(), fit),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
            close |= !full
                && ui.input(|i| {
                    i.pointer.primary_clicked()
                        && i.pointer.interact_pos().is_some_and(|p| {
                            r.contains(p) && !Rect::from_center_size(r.center(), fit).contains(p)
                        })
                });
            if !full {
                ui.painter().text(
                    pos2(left - d / 2. + 6., y),
                    Align2::LEFT_CENTER,
                    tr(en, "Náhled", "Preview"),
                    controls::font(13., false),
                    MUTED,
                );
            }
        } else {
            if v.audio {
                if let Some(tex) = self.icons.get("audio") {
                    ui.painter().image(
                        tex.id(),
                        Rect::from_center_size(r.center(), Vec2::splat(52.)),
                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                        TEXT,
                    );
                }
            }
            let player = v.video.as_ref().and_then(|video| video.player.as_ref());
            let (playing, mut pos, duration, muted, volume) = if let Some(p) = player {
                unsafe {
                    let secs = |v: PositionResult| {
                        v.ok()
                            .and_then(|n| i64::try_from(&n).ok())
                            .unwrap_or_default()
                            .max(0) as f64
                            / 1e7
                    };
                    (
                        p.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_PLAYING),
                        secs(p.GetPosition(&MFP_POSITIONTYPE_100NS)),
                        secs(p.GetDuration(&MFP_POSITIONTYPE_100NS)),
                        p.GetMute().is_ok_and(|b| b.as_bool()),
                        p.GetVolume().unwrap_or(1.),
                    )
                }
            } else {
                (true, 9., 30., false, 0.8)
            };
            if v.end == 0. {
                v.end = duration
            }
            let play = icon(
                ui,
                if playing { "pause" } else { "play" },
                left,
                y,
                if playing {
                    tr(en, "Pozastavit", "Pause")
                } else {
                    tr(en, "Přehrát", "Play")
                },
            ) || (!ui.ctx().wants_keyboard_input()
                && ui.input(|i| i.key_pressed(Key::Space)));
            let mute = icon(
                ui,
                if muted { "mute" } else { "volume" },
                right - d - 3.,
                y,
                if muted {
                    tr(en, "Zapnout zvuk", "Unmute")
                } else {
                    tr(en, "Ztlumit", "Mute")
                },
            );
            // Order from the right: mute, volume, trim, then the time and seek bar.
            let show_cut = !v.audio && !full;
            let level_w = if small { 46. } else { 64. };
            let level_right = right - d - 3. - d / 2. - 4.;
            let level_left = level_right - level_w;
            let cut_x = level_left - 8. - d / 2.;
            if show_cut && icon(ui, "cut", cut_x, y, tr(en, "Střih", "Trim")) {
                v.trim = !v.trim
            }
            let w = if duration >= 3600. { 65. } else { 46. };
            let start = left + d / 2. + w + 6.;
            let end = if show_cut { cut_x - d / 2. } else { level_left - 4. } - w - 6.;
            let rail = Rect::from_min_max(pos2(start, y - 13.), pos2(end, y + 13.));
            // Volume: drag or scroll. Silence also mutes, any level unmutes.
            let level_rail = Rect::from_min_max(pos2(level_left, y - 13.), pos2(level_right, y + 13.));
            let level = ui
                .interact(level_rail, ui.id().with("volume"), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::PointingHand);
            controls::tooltip(&level, tr(en, "Hlasitost", "Volume"));
            let mut new_volume = None;
            if (level.clicked() || level.dragged())
                && let Some(p) = level.interact_pointer_pos()
            {
                new_volume = Some(((p.x - level_rail.left()) / level_rail.width()).clamp(0., 1.));
            }
            if level.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll != 0. {
                    new_volume = Some((volume + scroll / 500.).clamp(0., 1.));
                }
            }
            let shown = if muted { 0. } else { new_volume.unwrap_or(volume) };
            let level_bar = Rect::from_center_size(level_rail.center(), vec2(level_w, 4.));
            ui.painter()
                .rect_filled(level_bar, 2, Color32::from_rgb(59, 59, 65));
            ui.painter().rect_filled(
                level_bar.with_max_x(level_bar.left() + level_w * shown),
                2,
                TEXT,
            );
            ui.painter().circle_filled(
                pos2(level_bar.left() + level_w * shown, y),
                if level.hovered() || level.dragged() { 5.5 } else { 4. },
                TEXT,
            );
            let seek = ui
                .interact(rail, ui.id().with("seek"), Sense::click_and_drag())
                .on_hover_cursor(CursorIcon::PointingHand);
            let mut change = false;
            if (seek.clicked() || seek.dragged())
                && let Some(p) = seek.interact_pointer_pos()
            {
                pos = ((p.x - start) / rail.width()).clamp(0., 1.) as f64 * duration;
                change = true;
            }
            if !ui.ctx().wants_keyboard_input()
                && ui.input(|k| k.key_pressed(Key::ArrowLeft) || k.key_pressed(Key::ArrowRight))
            {
                pos = (pos
                    + if ui.input(|k| k.key_pressed(Key::ArrowRight)) {
                        5.
                    } else {
                        -5.
                    })
                .clamp(0., duration);
                change = true;
            }
            if let Some(p) = player {
                unsafe {
                    if play && !playing && pos >= duration - 0.03 {
                        pos = 0.;
                        change = true
                    }
                    if change && duration > 0. {
                        let _ = p.SetPosition(
                            &MFP_POSITIONTYPE_100NS,
                            &position_value((pos * 1e7) as i64),
                        );
                    }
                    if play {
                        let _ = if playing { p.Pause() } else { p.Play() };
                    }
                    if mute {
                        let _ = p.SetMute(!muted);
                    }
                    if let Some(v) = new_volume {
                        VOLUME.store(v.max(0.05).to_bits(), SeqCst);
                        let _ = p.SetVolume(v);
                        let _ = p.SetMute(v <= 0.001);
                    }
                }
            }
            if !v.audio
                && let Some(video) = &mut v.video
            {
                video.paint(ui, r, &v.path, pos, full || !small);
            }
            let time = |t: f64| {
                let s = t as u64;
                if duration >= 3600. {
                    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
                } else {
                    format!("{:02}:{:02}", s / 60, s % 60)
                }
            };
            for (x, t, c) in [
                (start - w / 2. - 3., pos, TEXT),
                (end + w / 2. + 3., duration, MUTED),
            ] {
                ui.painter().text(
                    pos2(x, y),
                    Align2::CENTER_CENTER,
                    time(t),
                    controls::font(if small { 12. } else { 13. }, false),
                    c,
                );
            }
            let bar = Rect::from_center_size(rail.center(), vec2(rail.width(), 4.));
            let x = start + rail.width() * (pos / duration.max(0.01)).clamp(0., 1.) as f32;
            ui.painter()
                .rect_filled(bar, 2, Color32::from_rgb(59, 59, 65));
            ui.painter().rect_filled(bar.with_max_x(x), 2, TEXT);
            ui.painter().circle_filled(
                pos2(x, y),
                if seek.hovered() || seek.dragged() {
                    6.
                } else {
                    4.5
                },
                TEXT,
            );
            if playing || change || play || duration == 0. || mute || new_volume.is_some() {
                ui.ctx()
                    .request_repaint_after(Duration::from_millis(if full || !small {
                        25
                    } else {
                        95
                    }));
            }
            if trim > 0. {
                let area = Rect::from_center_size(
                    pos2(bounds.center().x, stage.bottom() + trim / 2.),
                    vec2(bounds.width().min(470.) - 2. * pad, trim),
                );
                ui.scope_builder(
                    UiBuilder::new()
                        .max_rect(area)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 7.;
                        ui.colored_label(MUTED, tr(en, "Od", "From"));
                        ui.add(
                            DragValue::new(&mut v.start)
                                .range(0.0..=duration)
                                .speed(0.1)
                                .suffix(" s"),
                        );
                        ui.colored_label(MUTED, tr(en, "Do", "To"));
                        ui.add(
                            DragValue::new(&mut v.end)
                                .range(0.0..=duration)
                                .speed(0.1)
                                .suffix(" s"),
                        );
                        cut = ui
                            .add_enabled(
                                !self.busy && v.end > v.start,
                                Button::new(tr(en, "Uložit výřez", "Save trim")),
                            )
                            .clicked();
                    },
                );
            }
        }
        if toggle {
            v.fullscreen = !full;
            ui.ctx().request_repaint();
            v.trim = false;
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Fullscreen(v.fullscreen));
        }
        let file = v.path.clone();
        let (start, end) = (v.start, v.end);
        if copy {
            self.copy_media(&file)
        }
        if cut || close {
            self.close_preview();
            if flash {
                self.notice.clear();
                self.files.feedback = None;
            }
            if cut {
                self.work(move |_| match engine::trim(&file, start, end) {
                    Ok(p) => (vec![p], String::new()),
                    Err(e) => (vec![], e),
                })
            }
        }
    }
}

#[cfg(windows)]
#[test]
#[ignore = "Requires Windows Media Foundation and bundled ffmpeg"]
fn hidden_playback_and_release() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("Test přehrávání.mp4");
    assert!(
        engine::hidden(std::process::Command::new(engine::tool("ffmpeg.exe")))
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:size=320x240:rate=25:duration=4,drawbox=y=120:w=320:h=120:c=blue:t=fill,drawbox=y=0:w=320:h=120:c=blue:t=fill:enable='gte(t,1)',drawbox=y=120:w=320:h=120:c=red:t=fill:enable='gte(t,1)'",
                "-an",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    unsafe {
        let cls: Vec<u16> = "STATIC".encode_utf16().chain([0]).collect();
        let host = CreateWindowExW(
            0,
            cls.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            320,
            240,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!host.is_null());
        let v = Video::load(host as isize, &path).unwrap();

        let p = v.player.as_ref().unwrap().clone();
        let wait = |check: &dyn Fn() -> bool| {
            let t = Instant::now();
            let mut msg = MSG::default();
            while !check() {
                assert!(
                    t.elapsed() < Duration::from_secs(5),
                    "media player state {:?}",
                    p.GetState()
                );
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&|| p.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_PLAYING));
        assert_eq!(
            i64::try_from(&p.GetDuration(&MFP_POSITIONTYPE_100NS).unwrap()).unwrap(),
            40_000_000
        );
        p.Pause().unwrap();
        wait(&|| p.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_PAUSED));
        p.SetPosition(&MFP_POSITIONTYPE_100NS, &PROPVARIANT::from(20_000_000_i64))
            .unwrap();
        wait(&|| {
            p.GetPosition(&MFP_POSITIONTYPE_100NS)
                .ok()
                .and_then(|v| i64::try_from(&v).ok())
                .is_some_and(|t| (t - 20_000_000).abs() < 2_000_000)
        });
        wait(&|| p.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_PAUSED));
        let mut a = super::headless::mock();
        let ctx = a.a.ctx.clone();
        let mut view = Preview::demo();
        view.path = path.clone();
        view.video = Some(v);
        view.end = 4.;
        a.preview = Some(view);
        let mut textures = HashMap::new();
        for (index, (full, size, seek)) in [
            (false, vec2(960., 600.), 2.),
            (true, vec2(1280., 720.), 2.),
            (true, vec2(1280., 720.), 0.4),
            (false, vec2(960., 600.), 0.4),
            (true, vec2(1280., 720.), 2.),
        ]
        .into_iter()
        .enumerate()
        {
            if index == 2 {
                p.SetPosition(&MFP_POSITIONTYPE_100NS, &PROPVARIANT::from(4_000_000_i64))
                    .unwrap();
                wait(&|| {
                    p.GetPosition(&MFP_POSITIONTYPE_100NS)
                        .ok()
                        .and_then(|v| i64::try_from(&v).ok())
                        .is_some_and(|t| (t - 4_000_000).abs() < 2_000_000)
                });
            }
            if index == 4 {
                // Start in compact mode, then keep the clock running through fullscreen.
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(476., 300.))),
                        ..Default::default()
                    },
                    |ctx| a.draw(ctx),
                );
                let _ = super::headless::raster(&ctx, out, vec2(476., 300.), &mut textures);
                p.Play().unwrap();
                wait(&|| p.GetState().ok() == Some(MFP_MEDIAPLAYER_STATE_PLAYING));
            }
            a.preview.as_mut().unwrap().fullscreen = full;
            let begin = Instant::now();
            loop {
                let out = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ctx| a.draw(ctx),
                );
                let img = super::headless::raster(&ctx, out, size, &mut textures);
                let top = img.get_pixel(img.width() / 2, img.height() / 4).0;
                let bottom = img.get_pixel(img.width() / 2, img.height() * 3 / 4).0;
                if let Ok(folder) = std::env::var("VECTRA_TEST_RENDER") {
                    img.save(Path::new(&folder).join(format!("playback-{index}.png")))
                        .unwrap();
                }
                let red = |[r, g, b]: [u8; 3]| r > 180 && g < 70 && b < 70;
                let blue = |[r, g, b]: [u8; 3]| b > 180 && g < 70 && r < 70;
                if if seek > 1. {
                    blue(top) && red(bottom)
                } else {
                    red(top) && blue(bottom)
                } {
                    break;
                }
                assert!(
                    begin.elapsed() < Duration::from_secs(4),
                    "frame {index}: {top:?} {bottom:?}"
                );
                let start = Instant::now();
                wait(&|| start.elapsed() > Duration::from_millis(25));
            }
        }
        assert_eq!(p.GetState().unwrap(), MFP_MEDIAPLAYER_STATE_PLAYING);
        drop(p);
        drop(a);

        DestroyWindow(host);
    }
    let entry = engine::library(tmp.path()).pop().unwrap();
    let target = engine::rename_entry(tmp.path(), &entry, "Po přehrání", tmp.path()).unwrap();
    assert!(target.is_file());
    engine::trash_entry(tmp.path(), &target, entry.size, entry.modified, tmp.path()).unwrap();
    assert!(!target.exists());
}

#[cfg(all(test, windows))]
pub(crate) fn check_clip_frame(path: &Path) {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        MFStartup(MF_VERSION, 0).unwrap();
        frames::check_clip(path);
        MFShutdown().unwrap();
        if com {
            CoUninitialize()
        }
    }
}

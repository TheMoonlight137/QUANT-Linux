//! Screenshot and screen colour picker. The desktop is frozen first, then a
//! borderless native window lets the user pick an area, a window or a pixel.
use super::*;
use layout::{MUTED, green, tr};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::Input::KeyboardAndMouse::*,
};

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

/// A frozen copy of the whole virtual desktop, 32-bit BGRA, top row first.
struct Frozen {
    area: RECT,
    pixels: Vec<u8>,
}
fn freeze() -> Result<Frozen> {
    unsafe {
        let (x, y) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        );
        let (w, h) = (
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        );
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut bits = null_mut();
        let bitmap = dib(dc, w, h, &mut bits);
        let mut pixels = vec![];
        if !bitmap.is_null() {
            let old = SelectObject(dc, bitmap);
            if BitBlt(dc, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT) != 0 {
                GdiFlush();
                pixels =
                    std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize).to_vec();
            }
            SelectObject(dc, old);
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        if pixels.is_empty() {
            return Err("timeout".into());
        }
        Ok(Frozen {
            area: RECT {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            pixels,
        })
    }
}
unsafe fn dib(dc: HDC, w: i32, h: i32, bits: &mut *mut std::ffi::c_void) -> HBITMAP {
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as _;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    unsafe { CreateDIBSection(dc, &info, DIB_RGB_COLORS, bits, null_mut(), 0) }
}
fn intersect(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    }
}
fn contains(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
/// The dragged rectangle includes the pixels under both ends.
fn between(a: POINT, b: POINT) -> RECT {
    RECT {
        left: a.x.min(b.x),
        top: a.y.min(b.y),
        right: a.x.max(b.x) + 1,
        bottom: a.y.max(b.y) + 1,
    }
}
impl Frozen {
    fn width(&self) -> i32 {
        self.area.right - self.area.left
    }
    fn pixel(&self, p: POINT) -> [u8; 3] {
        let x = (p.x - self.area.left).clamp(0, self.width() - 1);
        let y = (p.y - self.area.top).clamp(0, self.area.bottom - self.area.top - 1);
        let i = ((y * self.width() + x) * 4) as usize;
        [self.pixels[i + 2], self.pixels[i + 1], self.pixels[i]]
    }
    fn crop(&self, r: RECT) -> Option<image::RgbImage> {
        let r = intersect(r, self.area);
        (r.left < r.right && r.top < r.bottom).then(|| {
            image::RgbImage::from_fn((r.right - r.left) as _, (r.bottom - r.top) as _, |x, y| {
                image::Rgb(self.pixel(POINT {
                    x: r.left + x as i32,
                    y: r.top + y as i32,
                }))
            })
        })
    }
}

enum Picked {
    Area(RECT),
    Color([u8; 3]),
}
struct Overlay {
    frozen: Frozen,
    windows: Vec<RECT>,
    // Bright and dimmed copies of the desktop and the frame being composed.
    layers: [(HDC, HBITMAP); 3],
    from: Option<POINT>,
    at: POINT,
    accent: u32,
    done: Option<Option<Picked>>,
}
impl Overlay {
    fn target(&self) -> RECT {
        if let Some(from) = self.from {
            let r = between(from, self.at);
            if r.right - r.left > 4 || r.bottom - r.top > 4 {
                return r;
            }
        }
        self.windows
            .iter()
            .copied()
            .find(|r| contains(r, self.at))
            .unwrap_or_else(|| monitor_at(self.at))
    }
    unsafe fn paint(&self, target: HDC) {
        let a = self.frozen.area;
        let (w, h) = (a.right - a.left, a.bottom - a.top);
        let [(bright, _), (dim, _), (out, _)] = self.layers;
        unsafe {
            BitBlt(out, 0, 0, w, h, dim, 0, 0, SRCCOPY);
            let s = intersect(self.target(), a);
            let r = RECT {
                left: s.left - a.left,
                top: s.top - a.top,
                right: s.right - a.left,
                bottom: s.bottom - a.top,
            };
            let (rw, rh) = (r.right - r.left, r.bottom - r.top);
            BitBlt(out, r.left, r.top, rw, rh, bright, r.left, r.top, SRCCOPY);
            let line = CreateSolidBrush(self.accent);
            for inset in 0..2 {
                let edge = RECT {
                    left: r.left - inset,
                    top: r.top - inset,
                    right: r.right + inset,
                    bottom: r.bottom + inset,
                };
                FrameRect(out, &edge, line);
            }
            // A magnifier next to the cursor, kept on the same screen.
            let screen = monitor_at(self.at);
            const LENS: i32 = 135;
            const CELL: i32 = 9;
            const CARD: i32 = LENS + 48;
            let mut x = self.at.x + 22;
            let mut y = self.at.y + 22;
            if x + LENS > screen.right - 8 {
                x = self.at.x - 22 - LENS;
            }
            if y + CARD > screen.bottom - 8 {
                y = self.at.y - 22 - CARD;
            }
            let (x, y) = (x - a.left, y - a.top);
            let (cx, cy) = (self.at.x - a.left, self.at.y - a.top);
            let card = RECT {
                left: x - 1,
                top: y - 1,
                right: x + LENS + 1,
                bottom: y + CARD + 1,
            };
            let back = CreateSolidBrush(0x161313);
            FillRect(out, &card, back);
            let half = LENS / CELL / 2;
            SetStretchBltMode(out, COLORONCOLOR);
            let n = LENS / CELL;
            StretchBlt(
                out,
                x,
                y,
                LENS,
                LENS,
                bright,
                cx - half,
                cy - half,
                n,
                n,
                SRCCOPY,
            );
            let centre = RECT {
                left: x + half * CELL - 1,
                top: y + half * CELL - 1,
                right: x + (half + 1) * CELL + 1,
                bottom: y + (half + 1) * CELL + 1,
            };
            FrameRect(out, &centre, line);
            FrameRect(out, &card, line);
            let [red, green, blue] = self.frozen.pixel(self.at);
            let font = CreateFontW(
                -14,
                0,
                0,
                0,
                FW_SEMIBOLD as _,
                0,
                0,
                0,
                DEFAULT_CHARSET as _,
                0,
                0,
                CLEARTYPE_QUALITY as _,
                0,
                windows_sys::w!("Segoe UI"),
            );
            let old = SelectObject(out, font);
            SetBkMode(out, TRANSPARENT as _);
            SetTextColor(out, 0xfaf7f7);
            for (row, line) in [
                format!("{rw} × {rh}"),
                format!("#{red:02X}{green:02X}{blue:02X}  ·  C"),
            ]
            .iter()
            .enumerate()
            {
                let text: Vec<u16> = line.encode_utf16().collect();
                let top = y + LENS + 4 + row as i32 * 20;
                let mut area = RECT {
                    left: x + 6,
                    top,
                    right: x + LENS - 6,
                    bottom: top + 20,
                };
                DrawTextW(
                    out,
                    text.as_ptr(),
                    text.len() as _,
                    &mut area,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
                );
            }
            SelectObject(out, old);
            DeleteObject(font);
            DeleteObject(back);
            DeleteObject(line);
            BitBlt(target, 0, 0, w, h, out, 0, 0, SRCCOPY);
        }
    }
    fn key(&mut self, key: u16) {
        let step = match key {
            VK_ESCAPE => {
                self.done = Some(None);
                return;
            }
            VK_RETURN => {
                self.done = Some(Some(Picked::Area(monitor_at(self.at))));
                return;
            }
            0x43 => {
                self.done = Some(Some(Picked::Color(self.frozen.pixel(self.at))));
                return;
            }
            VK_LEFT => (-1, 0),
            VK_RIGHT => (1, 0),
            VK_UP => (0, -1),
            VK_DOWN => (0, 1),
            _ => return,
        };
        // Arrow keys move by one pixel for exact edges.
        unsafe { SetCursorPos(self.at.x + step.0, self.at.y + step.1) };
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        for (dc, bitmap) in self.layers {
            unsafe {
                DeleteDC(dc);
                DeleteObject(bitmap);
            }
        }
    }
}
fn monitor_at(p: POINT) -> RECT {
    let all = monitors();
    all.iter()
        .find(|r| contains(r, p))
        .or(all.first())
        .copied()
        .unwrap_or_default()
}
unsafe extern "system" fn list_window(h: HWND, out: isize) -> i32 {
    unsafe {
        let mut cloaked = 0u32;
        let mut r = RECT::default();
        DwmGetWindowAttribute(
            h,
            DWMWA_CLOAKED as _,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as _,
        );
        if IsWindowVisible(h) != 0
            && IsIconic(h) == 0
            && cloaked == 0
            && GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_TRANSPARENT as i32 == 0
            && h != GetShellWindow()
            && DwmGetWindowAttribute(
                h,
                DWMWA_EXTENDED_FRAME_BOUNDS as _,
                (&mut r as *mut RECT).cast(),
                size_of::<RECT>() as _,
            ) == 0
            && r.right - r.left > 40
            && r.bottom - r.top > 24
        {
            (*(out as *mut Vec<RECT>)).push(r);
        }
    }
    1
}
unsafe extern "system" fn overlay_proc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        let state = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Overlay;
        if state.is_null() {
            return DefWindowProcW(h, msg, w, l);
        }
        match msg {
            WM_ERASEBKGND => return 1,
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
                return 1;
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                (*state).paint(dc);
                EndPaint(h, &ps);
                return 0;
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                GetCursorPos(&mut (*state).at);
                if msg == WM_LBUTTONDOWN {
                    (*state).from = Some((*state).at);
                    SetCapture(h);
                } else if msg == WM_LBUTTONUP && (*state).from.is_some() {
                    ReleaseCapture();
                    (*state).done = Some(Some(Picked::Area((*state).target())));
                }
                InvalidateRect(h, null(), 0);
                return 0;
            }
            WM_RBUTTONUP | WM_CLOSE => {
                (*state).done = Some(None);
                return 0;
            }
            WM_KEYDOWN => {
                (*state).key(w as u16);
                return 0;
            }
            // Windows may refuse focus to a background app. Escape still works.
            WM_TIMER => {
                if GetForegroundWindow() != h && GetAsyncKeyState(VK_ESCAPE as _) < 0 {
                    (*state).done = Some(None);
                }
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(h, msg, w, l)
    }
}
impl Overlay {
    fn new(frozen: Frozen, accent: Color32) -> Result<Self> {
        unsafe {
            let (w, h) = (
                frozen.area.right - frozen.area.left,
                frozen.area.bottom - frozen.area.top,
            );
            let mut windows = Vec::<RECT>::new();
            EnumWindows(Some(list_window), &mut windows as *mut _ as isize);
            let screen = GetDC(null_mut());
            let layer = |level: Option<u32>| {
                let dc = CreateCompatibleDC(screen);
                let mut bits = null_mut();
                let bitmap = dib(dc, w, h, &mut bits);
                if !bitmap.is_null() {
                    SelectObject(dc, bitmap);
                    if let Some(level) = level {
                        let out =
                            std::slice::from_raw_parts_mut(bits.cast::<u8>(), frozen.pixels.len());
                        for (o, &v) in out.iter_mut().zip(&frozen.pixels) {
                            *o = (v as u32 * level / 256) as u8;
                        }
                    }
                }
                (dc, bitmap)
            };
            let layers = [layer(Some(256)), layer(Some(112)), layer(None)];
            ReleaseDC(null_mut(), screen);
            let mut at = POINT::default();
            GetCursorPos(&mut at);
            let [r, g, b, _] = accent.to_array();
            let overlay = Self {
                frozen,
                windows,
                layers,
                from: None,
                at,
                accent: u32::from_le_bytes([r, g, b, 0]),
                done: None,
            };
            if layers.iter().any(|(_, bitmap)| bitmap.is_null()) {
                return Err("timeout".into());
            }
            Ok(overlay)
        }
    }
}
/// Blocks its own thread until the user picks something. None is a cancel.
fn pick(frozen: Frozen, accent: Color32) -> Result<(Frozen, Option<Picked>)> {
    unsafe {
        let a = frozen.area;
        let (w, h) = (a.right - a.left, a.bottom - a.top);
        let mut state = Box::new(Overlay::new(frozen, accent)?);
        let class = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: windows_sys::w!("QUANTShot"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.lpszClassName,
            null(),
            WS_POPUP,
            a.left,
            a.top,
            w,
            h,
            null_mut(),
            null_mut(),
            class.hInstance,
            null(),
        );
        if window.is_null() {
            return Err("timeout".into());
        }
        SetWindowLongPtrW(window, GWLP_USERDATA, &mut *state as *mut Overlay as isize);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        SetFocus(window);
        SetTimer(window, 1, 40, None);
        let mut msg = MSG::default();
        while state.done.is_none() && GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(window, GWLP_USERDATA, 0);
        DestroyWindow(window);
        let picked = state.done.take().flatten();
        let frozen = std::mem::replace(
            &mut state.frozen,
            Frozen {
                area: RECT::default(),
                pixels: vec![],
            },
        );
        Ok((frozen, picked))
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
    let frozen = freeze()?;
    let (frozen, picked) = match mode {
        Mode::Pick => pick(frozen, green())?,
        Mode::Screen => {
            let mut at = POINT::default();
            unsafe { GetCursorPos(&mut at) };
            (frozen, Some(Picked::Area(monitor_at(at))))
        }
    };
    match picked {
        None => Ok(None),
        Some(Picked::Color(c)) => {
            let hex = format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
            arboard::Clipboard::new()
                .and_then(|mut b| b.set_text(hex))
                .map_err(|_| "clipboard")?;
            Ok(Some(json!({ "color": c })))
        }
        Some(Picked::Area(r)) => {
            let img = frozen.crop(r).ok_or("timeout")?;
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
    }
}
/// `from_window` hides QUANT first and brings it back afterwards.
pub fn start(app: &AppHandle, mode: Mode, from_window: bool) {
    if app.hwnd == 0 || BUSY.swap(true, SeqCst) {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Writes the composed picker to a PNG. No window, focus or input.
    #[test]
    #[ignore = "Reads the real screen"]
    fn picker_preview() {
        let Ok(path) = std::env::var("QUANT_TEST_SHOT") else {
            return;
        };
        let start = Instant::now();
        let mut o = Overlay::new(freeze().unwrap(), layout::green()).unwrap();
        println!("frozen in {:?}", start.elapsed());
        o.from = Some(POINT { x: 500, y: 300 });
        o.at = POINT { x: 1100, y: 700 };
        let start = Instant::now();
        unsafe { o.paint(o.layers[2].0) };
        println!("painted in {:?}", start.elapsed());
        unsafe { GdiFlush() };
        let a = o.frozen.area;
        let (w, h) = (a.right - a.left, a.bottom - a.top);
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as _;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let (dc, bitmap) = o.layers[2];
        unsafe {
            GetDIBits(
                dc,
                bitmap,
                0,
                h as _,
                o.frozen.pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        o.frozen.crop(a).unwrap().save(path).unwrap();
    }
    /// Opens the real picker for a moment and answers it with messages.
    #[test]
    #[ignore = "Covers the real screen for a moment"]
    fn picker_answers_the_keyboard() {
        for (key, takes) in [(VK_RETURN, true), (VK_ESCAPE, false)] {
            let answer = std::thread::spawn(move || {
                for _ in 0..200 {
                    std::thread::sleep(Duration::from_millis(10));
                    let class = windows_sys::w!("QUANTShot");
                    let h = unsafe { FindWindowW(class, null()) };
                    if !h.is_null() {
                        std::thread::sleep(Duration::from_millis(60));
                        unsafe { PostMessageW(h, WM_KEYDOWN, key as _, 0) };
                        return;
                    }
                }
            });
            let (frozen, picked) = pick(freeze().unwrap(), layout::green()).unwrap();
            answer.join().unwrap();
            assert_eq!(picked.is_some(), takes);
            if let Some(Picked::Area(r)) = picked {
                let tmp = tempfile::tempdir().unwrap();
                let img = frozen.crop(r).unwrap();
                let path = save(&img, tmp.path()).unwrap();
                assert_eq!(image::open(path).unwrap().to_rgb8(), img);
            }
        }
    }
    #[test]
    fn crop_keeps_edges_and_colour_order() {
        // 4 × 2 desktop starting left of the primary screen.
        let mut pixels = vec![0u8; 4 * 2 * 4];
        pixels[(4 + 3) * 4..][..4].copy_from_slice(&[30, 20, 10, 0]);
        let f = Frozen {
            area: RECT {
                left: -2,
                top: 5,
                right: 2,
                bottom: 7,
            },
            pixels,
        };
        assert_eq!(f.pixel(POINT { x: 1, y: 6 }), [10, 20, 30]);
        let r = between(POINT { x: 1, y: 6 }, POINT { x: 0, y: 5 });
        let img = f.crop(r).unwrap();
        assert_eq!(img.dimensions(), (2, 2));
        assert_eq!(img.get_pixel(1, 1).0, [10, 20, 30]);
        // Dragging outside the desktop is cut to it. Nothing left is no picture.
        let wide = between(POINT { x: -50, y: 0 }, POINT { x: 50, y: 50 });
        assert_eq!(f.crop(wide).unwrap().dimensions(), (4, 2));
        let off = between(POINT { x: 10, y: 10 }, POINT { x: 12, y: 12 });
        assert!(f.crop(off).is_none());
    }
}

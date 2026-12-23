#![windows_subsystem = "windows"]
mod capture;
mod clicker;
mod connect;
mod controls;
mod cues;
mod deck;
mod display;
mod layout;
mod look;
mod limiter;
mod media;
mod mixer;
mod narration;
mod overlay;
mod phone;
mod point_hud;
mod popup;
mod record;
mod rescue;
mod share;
mod shot;
mod sorter;
mod sound;
mod storage;
mod streamdock;
mod suite;
mod tools;
mod updates;
mod vision;
mod voice;
mod welcome;
mod window_layouts;
use eframe::egui::*;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, hotkey::HotKey};
use quant::{
    engine::{self, Result, err},
    system,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant},
};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::RECT, Graphics::Gdi::EnumDisplayMonitors, UI::WindowsAndMessaging::*,
};
#[cfg(not(windows))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
#[cfg(not(windows))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}
#[cfg(windows)]
fn monitors() -> Vec<RECT> {
    unsafe extern "system" fn add(
        _: *mut std::ffi::c_void,
        _: *mut std::ffi::c_void,
        r: *mut RECT,
        p: isize,
    ) -> i32 {
        unsafe { (*(p as *mut Vec<RECT>)).push(*r) };
        1
    }
    let mut ms = Vec::<RECT>::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(add),
            &mut ms as *mut _ as isize,
        )
    };
    ms
}
/// Monitor rectangles in the desktop's logical coordinate space.
#[cfg(not(windows))]
fn monitors() -> Vec<RECT> {
    // Hyprland reports every output with its logical position and size.
    if let Ok(out) = std::process::Command::new("hyprctl").args(["monitors", "-j"]).output()
        && out.status.success()
        && let Ok(list) = serde_json::from_slice::<Vec<V>>(&out.stdout)
    {
        let ms: Vec<RECT> = list
            .iter()
            .filter_map(|m| {
                let x = m["x"].as_i64()? as i32;
                let y = m["y"].as_i64()? as i32;
                let w = m["width"].as_i64()? as i32;
                let h = m["height"].as_i64()? as i32;
                // Prefer the transformed (logical) size when a monitor is rotated.
                Some(RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                })
            })
            .collect();
        if !ms.is_empty() {
            return ms;
        }
    }
    // X11 / XWayland outputs.
    if let Ok(out) = std::process::Command::new("xrandr").arg("--query").output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        let mut ms = Vec::new();
        for line in text.lines() {
            if !line.contains(" connected") {
                continue;
            }
            let Some(pos) = line.find(" connected ") else { continue };
            for word in line[pos + 11..].split_whitespace() {
                let mut it = word.split('x');
                let (Some(w), Some(h_part)) = (it.next(), it.next()) else { continue };
                let (Some(w), Some(h)) = (w.parse::<i32>().ok(), h_part
                    .split('+')
                    .next()
                    .and_then(|v| v.parse::<i32>().ok())) else { continue };
                if w <= 0 || h <= 0 {
                    continue;
                }
                let mut xy = word.split('+').skip(1);
                let x = xy.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                let y = xy.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                ms.push(RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                });
                break;
            }
        }
        if !ms.is_empty() {
            return ms;
        }
    }
    vec![RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    }]
}
type Event = (&'static str, V);
#[derive(Clone)]
struct AppHandle {
    ctx: Context,
    hwnd: isize,
    hub: capture::Hub,
    tx: mpsc::Sender<Event>,
    quit: Arc<AtomicBool>,
    folder: Arc<Mutex<PathBuf>>,
    intent: Arc<Mutex<[bool; 2]>>,
}
impl AppHandle {
    fn emit(&self, id: &'static str, v: impl Serialize) -> Result<()> {
        self.tx.send((id, json!(v))).map_err(err)?;
        self.ctx.request_repaint();
        Ok(())
    }
    fn visible(&self, on: bool) {
        #[cfg(windows)]
        unsafe {
            let h = self.hwnd as _;
            ShowWindowAsync(h, if on { SW_RESTORE } else { SW_HIDE });
            if on {
                SetForegroundWindow(h);
            }
        }
        #[cfg(not(windows))]
        {
            use eframe::egui::ViewportCommand;
            // Wayland has no client-side hide/unhide; on Hyprland QUANT uses a
            // private special workspace for minimize/restore.
            let handled = if on {
                layout::linux_show_window()
            } else {
                layout::linux_hide_window()
            };
            if !handled {
                self.ctx.send_viewport_cmd(ViewportCommand::Visible(on));
                if on {
                    self.ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    self.ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
            }
        }
        self.ctx.request_repaint()
    }
}
fn folder(app: AppHandle) -> Result<PathBuf> {
    Ok(app.folder.lock().unwrap().clone())
}
fn save_intent(app: &AppHandle, action: &str, on: bool) {
    let mut flags = app.intent.lock().unwrap();
    let slot = usize::from(action != "record");
    if flags[slot] == on {
        return;
    }
    flags[slot] = on;
    let _ = write("intent", &*flags);
}
#[cfg(windows)]
fn user_folder(desktop: bool) -> PathBuf {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_Desktop, FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    };
    let id = if desktop {
        FOLDERID_Desktop
    } else {
        FOLDERID_Downloads
    };
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) {
            let path = p.to_string().ok();
            CoTaskMemFree(Some(p.0.cast()));
            if let Some(path) = path {
                return PathBuf::from(path);
            }
        }
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(if desktop {
        "Desktop"
    } else {
        "Downloads"
    })
}
#[cfg(not(windows))]
fn user_folder(desktop: bool) -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let tool = if desktop { "DESKTOP" } else { "DOWNLOAD" };
    if let Ok(out) = std::process::Command::new("xdg-user-dir").arg(tool).output()
        && out.status.success()
    {
        let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        if p.is_absolute() && p != home {
            return p;
        }
    }
    let legacy = home.join(if desktop { "Desktop" } else { "Downloads" });
    if legacy.is_dir() || !desktop {
        legacy
    } else {
        home
    }
}
#[cfg(windows)]
fn dir() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("QUANT")
}
#[cfg(not(windows))]
fn dir() -> PathBuf {
    if let Some(base) = std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(base).join("quant")
    } else {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".config")
            .join("quant")
    }
}
fn write(name: &str, value: &impl Serialize) -> Result<()> {
    write_to(&dir(), name, value)
}
fn write_to(d: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    fs::create_dir_all(d).map_err(err)?;
    let tmp = d.join(format!("{name}.new"));
    fs::write(&tmp, serde_json::to_vec_pretty(value).map_err(err)?).map_err(err)?;
    fs::rename(tmp, d.join(format!("{name}.json"))).map_err(err)
}
// One-time import for existing installations. Never overwrite an existing profile.
fn import_legacy() {
    let root = dir();
    let old = root.with_file_name("Quiver");
    if root.join("preferences.json").exists() || !old.join("preferences.json").is_file() {
        return;
    }
    if fs::create_dir_all(&root).is_err() {
        return;
    }
    for name in [
        "sorter-history.json",
        "intent.json",
        "mobile-cert.pem",
        "mobile-key.pem",
        "preferences.json",
    ] {
        let target = root.join(name);
        if !target.exists() && old.join(name).is_file() {
            let _ = fs::copy(old.join(name), target);
        }
    }
}
fn read<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    let path = dir().join(format!("{name}.json"));
    let path = if path.exists() {
        path
    } else {
        dir()
            .with_file_name("cz.vectra.native")
            .join(format!("{name}.json"))
    };
    fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
struct Keys;
thread_local! {static REG:std::cell::RefCell<(Option<GlobalHotKeyManager>,Vec<HotKey>)>=std::cell::RefCell::new((GlobalHotKeyManager::new().ok(),vec![]));}
impl Keys {
    fn register(&self, k: HotKey) -> Result<()> {
        REG.with(|r| {
            let (m, keys) = &mut *r.borrow_mut();
            m.as_ref().ok_or("Hotkey")?.register(k).map_err(err)?;
            keys.push(k);
            Ok(())
        })
    }
    fn unregister_all(&self) -> Result<()> {
        REG.with(|r| {
            let (m, keys) = &mut *r.borrow_mut();
            if let Some(m) = m {
                for k in keys.drain(..) {
                    let _ = m.unregister(k);
                }
            }
            Ok(())
        })
    }
}
fn tray_menu(en: bool) -> Result<Menu> {
    let labels = if en {
        ["Open", "Save clip", "Screenshot", "Switch size", "Output", "Quit"]
    } else {
        [
            "Otevřít",
            "Uložit klip",
            "Snímek obrazovky",
            "Přepnout velikost",
            "Výsledky",
            "Ukončit",
        ]
    };
    let menu = Menu::new();
    for (key, label) in ["show", "clip", "shot", "mode", "folder", "quit"]
        .into_iter()
        .zip(labels)
    {
        menu.append(&MenuItem::with_id(key, label, true, None))
            .map_err(err)?;
    }
    Ok(menu)
}
fn tray(a: &AppHandle, en: bool) -> Result<tray_icon::TrayIcon> {
    let menu = tray_menu(en)?;
    let app = a.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| match e.id.0.as_str() {
        "clip" => {
            if let Err(e) = capture::dispatch(&app, "clip") {
                let _ = app.emit("capture-warning", e);
                app.visible(true);
            }
        }
        "shot" => shot::start(&app, shot::Mode::Pick, false),
        "folder" => {
            if let Ok(p) = folder(app.clone()) {
                if let Err(e) = system::explore(&p, false) {
                    let _ = app.emit("capture-warning", e);
                    app.visible(true)
                }
            }
        }
        "quit" => {
            app.quit.store(true, SeqCst);
            app.visible(true);
            app.ctx.send_viewport_cmd(ViewportCommand::Close)
        }
        "mode" => {
            app.visible(true);
            let _ = app.emit("mode", true);
        }
        _ => app.visible(true),
    })));
    let app = a.clone();
    TrayIconEvent::set_event_handler(Some(move |e| {
        if matches!(
            e,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            app.visible(true)
        }
    }));
    let icon = logo();
    TrayIconBuilder::new()
        .with_tooltip("QUANT")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_icon(tray_icon::Icon::from_rgba(icon.rgba, icon.width, icon.height).map_err(err)?)
        .build()
        .map_err(err)
}
fn logo() -> IconData {
    let img = image::load_from_memory(include_bytes!("../tray.png"))
        .unwrap()
        .into_rgba8();
    IconData {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
    }
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Prefs {
    en: bool,
    compact: bool,
    pinned: bool,
    toured: bool,
    greeting: bool,
    check_updates: bool,
    show_record: bool,
    show_clips: bool,
    favs: HashSet<String>,
    notes: HashMap<String, String>,
    options: HashMap<String, String>,
    folder: PathBuf,
    record: capture::Options,
    resume: [bool; 2],
    reveal_result: bool,
    positions: [Option<[f32; 2]>; 2],
    size: [f32; 2],
    plan: clicker::Plan,
    category: usize,
    group: usize,
    display: display::Settings,
    sorter: sorter::Config,
    mobile: connect::Settings,
    suite: suite::Settings,
    mic_trim: HashMap<String, mixer::Trim>,
    mic_extra: HashMap<String, f32>,
    narration: narration::Settings,
    limit: limiter::Settings,
    look: look::Settings,
    shot: shot::Settings,
    /// The version that last ran, to say once that QUANT was updated.
    seen: String,
}
impl Default for Prefs {
    fn default() -> Self {
        let original = dir()
            .parent()
            .unwrap()
            .join("cz.vectra.desktop/folder.json");
        let folder = fs::read(original)
            .ok()
            .and_then(|b| serde_json::from_slice::<PathBuf>(&b).ok())
            .filter(|p| p.is_absolute() && p.is_dir())
            .unwrap_or_else(|| user_folder(false).join("QUANT"));
        Self {
            en: false,
            compact: true,
            check_updates: true,
            pinned: false,
            toured: true,
            greeting: true,
            show_record: true,
            show_clips: false,
            folder,
            favs: Default::default(),
            notes: Default::default(),
            options: Default::default(),
            record: Default::default(),
            resume: [false, true],
            reveal_result: false,
            positions: [None, None],
            size: [980., 660.],
            plan: clicker::Plan {
                points: vec![],
                button: "left".into(),
                interval: 100,
                cycles: 0,
                countdown: 3,
                double: false,
            },
            category: 0,
            group: 0,
            display: Default::default(),
            sorter: Default::default(),
            mobile: Default::default(),
            suite: Default::default(),
            mic_trim: Default::default(),
            mic_extra: Default::default(),
            narration: Default::default(),
            limit: Default::default(),
            look: Default::default(),
            shot: Default::default(),
            seen: String::new(),
        }
    }
}
fn catalog(en: bool) -> Vec<V> {
    serde_json::from_str::<Vec<V>>(if en {
        include_str!("../ui/en.json")
    } else {
        include_str!("../ui/cs.json")
    })
    .unwrap()
    .into_iter()
    .filter(|item| item["disabled"] != true)
    .collect()
}
struct App {
    a: AppHandle,
    rx: mpsc::Receiver<Event>,
    tray: Option<tray_icon::TrayIcon>,
    p: Prefs,
    last: Prefs,
    page: String,
    selected: usize,
    search: String,
    searching: bool,
    items: Vec<V>,
    icons: HashMap<String, TextureHandle>,
    deps: std::collections::BTreeMap<&'static str, Vec<&'static str>>,
    notice: String,
    tool: tools::Form,
    rescue: rescue::Files,
    limiter: limiter::Panel,
    busy: bool,
    cancel: Arc<AtomicBool>,
    paths: Vec<PathBuf>,
    record: record::Panel,
    preview: Option<media::Preview>,
    lib: Vec<engine::Entry>,
    delete: Option<usize>,
    files: media::FileUI,
    auto: bool,
    updates: updates::Panel,
    guide: welcome::Guide,
    hello: bool,
    first: bool,
    sync_visible: bool,
    clocks: [tools::Clock; 2],
    display: display::Panel,
    click_session: clicker::Session,
    mixer: mixer::Panel,
    phone: phone::Panel,
    suite: suite::Panel,
    vision: vision::Panel,
    storage: storage::Panel,
    indicators: Arc<Mutex<overlay::Badge>>,
    voice: voice::Panel,
    narration: narration::Panel,
    connect: connect::Panel,
    sorter: sorter::Panel,
    share: share::Panel,
    shot: shot::Panel,
    streamdock: streamdock::Panel,
    window_layouts: window_layouts::Panel,
    animate: Option<(Instant, Vec2, Vec2)>,
    win_synced: bool,
    win_sync_tries: u8,
}
impl App {
    fn new(cc: &eframe::CreationContext, p: Prefs) -> Self {
        #[cfg(windows)]
        let hwnd = match cc.window_handle().unwrap().as_raw() {
            RawWindowHandle::Win32(h) => h.hwnd.get(),
            _ => unreachable!(),
        };
        #[cfg(not(windows))]
        let hwnd = 1isize;
        let (tx, rx) = mpsc::channel();
        #[cfg(windows)]
        unsafe {
            // Unsupported DWM preferences are ignored on older Windows versions.
            use windows_sys::Win32::Graphics::Dwm::*;
            for (attr, value) in [
                (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND),
                (DWMWA_BORDER_COLOR, 0x302b2b),
            ] {
                let _ = DwmSetWindowAttribute(
                    hwnd as _,
                    attr as _,
                    std::ptr::addr_of!(value).cast(),
                    std::mem::size_of_val(&value) as u32,
                );
            }
            // winit subscribes to raw mouse input, which wakes the UI thread at
            // the mouse polling rate. Window messages still carry the cursor.
            use windows_sys::Win32::UI::Input::*;
            let mouse = RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: 2,
                dwFlags: RIDEV_REMOVE,
                hwndTarget: std::ptr::null_mut(),
            };
            RegisterRawInputDevices(&mouse, 1, size_of::<RAWINPUTDEVICE>() as u32);
        }
        let a = AppHandle {
            ctx: cc.egui_ctx.clone(),
            hwnd,
            tx,
            hub: Default::default(),
            folder: Arc::new(Mutex::new(p.folder.clone())),
            quit: Default::default(),
            intent: Arc::new(Mutex::new(read("intent"))),
        };
        let icons = if autostart_launch() {
            HashMap::new()
        } else {
            layout::theme(&a.ctx)
        };
        look::apply(&a.ctx, &p.look);
        let tray = tray(&a, p.en).ok();
        let h = a.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |ev| capture::shortcut(&h, ev)));
        let folder = p.folder.clone();
        std::thread::spawn(move || engine::tidy(&folder));
        let mut app = Self {
            items: catalog(p.en),
            last: p.clone(),
            p,
            rx,
            a,
            tray,
            icons,
            selected: 0,
            page: String::new(),
            search: String::new(),
            searching: false,
            notice: String::new(),
            tool: Default::default(),
            rescue: Default::default(),
            limiter: Default::default(),
            busy: false,
            cancel: Default::default(),
            paths: vec![],
            preview: None,
            lib: vec![],
            delete: None,
            files: Default::default(),
            updates: Default::default(),
            guide: Default::default(),
            hello: false,
            auto: claim_autostart(),
            record: Default::default(),
            deps: engine::dependencies(),
            first: true,
            sync_visible: autostart_launch(),
            clocks: Default::default(),
            display: Default::default(),
            click_session: Default::default(),
            mixer: Default::default(),
            phone: Default::default(),
            suite: Default::default(),
            vision: Default::default(),
            storage: Default::default(),
            indicators: Default::default(),
            voice: Default::default(),
            narration: Default::default(),
            connect: Default::default(),
            sorter: Default::default(),
            share: Default::default(),
            shot: Default::default(),
            streamdock: Default::default(),
            window_layouts: Default::default(),
            animate: None,
            win_synced: false,
            win_sync_tries: 0,
        };
        app.page = "tools".into();
        if app.p.look.start != "tools" && ["favorites", "library", "clipping", "capture"].contains(&app.p.look.start.as_str()) {
            let start = app.p.look.start.clone();
            app.go(&start);
        }
        app.a.hub.set_mic_extra(&app.p.mic_extra);
        app.suite.init(&app.p.suite);
        app.suite.sync(&app.a, &mut app.p, String::new(), None);
        app.setup();
        display::start(&app.p.display);
        if !app.p.toured {
            app.guide.start();
        }
        app.hello = hello_launch(&app.p) && !app.guide.open;
        let version = env!("CARGO_PKG_VERSION");
        if app.p.toured && !app.guide.open && app.p.seen != version {
            app.updates.updated = true;
        }
        app.p.seen = version.into();
        app.configure_indicators();
        overlay::watch(app.a.clone(), app.indicators.clone());
        if app.tray.is_none() {
            app.notice = layout::tr(
                app.p.en,
                "Ikona v liště není dostupná. Křížek aplikaci ukončí.",
                "Tray unavailable. Closing the window quits the app.",
            )
            .into()
        }
        if autostart_launch() && !app.notice.is_empty() {
            app.a.visible(true)
        }
        #[cfg(not(windows))]
        start_ipc(app.a.clone());
        app
    }
    fn events(&mut self) {
        while let Ok((id, v)) = self.rx.try_recv() {
            match id {
                "mode" if self.preview.is_none() => self.toggle(),
                "suite" => self.suite_event(v.as_str().unwrap_or_default()),
                "suite-error" => self.notice = v.as_str().unwrap_or_default().into(),
                "shot" => self.shot_event(v),
                "deck-pulse" => self.suite.snapshot(),
                "click-point" => self.p.plan.points.push(clicker::Point {
                    x: v[0].as_i64().unwrap() as _,
                    y: v[1].as_i64().unwrap() as _,
                    delay: self.p.plan.interval,
                }),
                "click-count" => self.click_session.countdown = v.as_u64().unwrap_or(0),
                "click-progress" => self.click_session.done = v.as_u64().unwrap_or(0),
                "click-end" => {
                    let s = &mut self.click_session;
                    let en = self.p.en;
                    s.status = if s.picking {
                        format!(
                            "{} · {}/100",
                            layout::tr(en, "Výběr dokončen", "Selection finished"),
                            self.p.plan.points.len()
                        )
                    } else {
                        format!(
                            "{} · {}",
                            layout::tr(en, "Hotové kroky", "Steps completed"),
                            s.done
                        )
                    };
                    s.running = false;
                    s.picking = false;
                    s.countdown = 0;
                    if let Some(msg) = v.as_str().filter(|s| !s.is_empty()) {
                        self.notice = record::message(en, msg);
                    }
                }
                "capture-warning" => {
                    self.notice = record::message(self.p.en, v.as_str().unwrap_or(""))
                }
                "capture-saved" => {
                    if self.delete.is_none()
                        && self.files.rename.is_none()
                        && self.notice.is_empty()
                    {
                        self.success(layout::tr(
                            self.p.en,
                            "Uloženo do knihovny",
                            "Saved to library",
                        ));
                    }
                    self.files.dirty = true;
                }
                "trash-done" => {
                    self.files.pending = false;
                    self.files.dirty = true;
                    if let Some(msg) = v.as_str() {
                        self.notice = record::message(self.p.en, msg)
                    } else {
                        self.success(layout::tr(
                            self.p.en,
                            "Přesunuto do koše",
                            "Moved to Recycle Bin",
                        ))
                    }
                }
                "result" => {
                    self.busy = false;
                    self.paths = serde_json::from_value(v[0].clone()).unwrap_or_default();
                    self.notice = v[1].as_str().unwrap_or("").into();
                    if self.notice.is_empty() && !self.paths.is_empty() {
                        self.success(layout::tr(self.p.en, "Hotovo", "Done"))
                    }
                    if self.p.reveal_result
                        && let Some(file) = self.paths.last()
                        && let Err(e) = system::explore(file, true)
                    {
                        self.notice = record::message(self.p.en, &e);
                    }
                    self.files.dirty = true;
                }
                "sources" => self.record.sources = serde_json::from_value(v).ok(),
                "bind-side" => self.side(v),
                _ => {}
            }
        }
    }
    fn configure_indicators(&self) {
        *self.indicators.lock().unwrap() = (
            self.p.show_record,
            self.p.show_clips,
            self.p.en,
            self.p.record.monitor,
            self.p.look.corner,
            self.p.look.badge_alpha(),
        );
        shot::configure(&self.p.shot, self.p.record.sounds);
    }
    fn persist(&mut self) {
        self.suite.persist_paths(&mut self.p.suite);
        if self.p != self.last {
            self.configure_indicators();
            if self.p.en != self.last.en
                && let Some(tray) = &self.tray
                && let Ok(menu) = tray_menu(self.p.en)
            {
                tray.set_menu(Some(Box::new(menu)));
            }
            match write("preferences", &self.p) {
                Ok(_) => self.last = self.p.clone(),
                Err(e) => self.notice = e,
            }
        }
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        eframe::SMOOTH.store(false, SeqCst);
        self.events();
        self.share.poll(ctx);
        self.sorter.poll(ctx);
        self.storage.poll(self.p.en);
        self.phone.expire(self.p.en);
        if !self.connect.active() && self.suite.portal.sharing() {
            self.suite.portal.stop();
        }
        let activity = if self.suite.portal.sharing() {
            self.suite.portal.activity(self.p.en)
        } else if self.phone.sharing() {
            self.phone.activity(self.p.en)
        } else if self.busy || self.suite.working() {
            layout::tr(self.p.en, "Zpracovávám…", "Processing…").into()
        } else {
            String::new()
        };
        let progress = self
            .suite
            .portal
            .progress()
            .or_else(|| self.phone.progress());
        self.suite.sync(&self.a, &mut self.p, activity, progress);
        self.mixer
            .receive(&mut self.p.mic_trim, &mut self.p.mic_extra, &self.a.hub);
        if ctx.input(|i| i.viewport().close_requested()) {
            self.limiter.leave();
            self.phone.stop();
            self.voice.stop();
            self.connect.stop();
            self.vision.pause();
            self.mixer.stop_listening();
            self.close_preview();
            self.cancel_bind();
            #[cfg(windows)]
            let hide_to_tray = self.tray.is_some() && !self.a.quit.load(SeqCst);
            // On Linux (especially Hyprland where no StatusNotifier icon may be
            // visible) the close button quits instead of hiding with no way back.
            #[cfg(not(windows))]
            let hide_to_tray = false;
            if hide_to_tray {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.a.visible(false)
            } else {
                return;
            }
        }
        #[cfg(windows)]
        let hidden = unsafe { IsWindowVisible(self.a.hwnd as _) == 0 || IsIconic(self.a.hwnd as _) != 0 };
        #[cfg(not(windows))]
        let hidden = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if (!self.first || autostart_launch()) && !self.a.quit.load(SeqCst) && hidden {
            self.first = false;
            self.mixer.stop_listening();
            if self.phone.sharing() {
                #[cfg(windows)]
                let gone = unsafe { IsWindowVisible(self.a.hwnd as _) == 0 };
                #[cfg(not(windows))]
                let gone = hidden;
                if gone {
                    self.phone.stop();
                } else {
                    self.phone.leave();
                }
            }
            capture::typing(false);
            self.narration.idle();
            self.persist();
            return;
        }
        if self.icons.is_empty() {
            self.icons = layout::theme(ctx);
            look::apply(ctx, &self.p.look);
            ctx.request_repaint();
            return;
        }
        // A second launch may have restored this HWND outside winit.
        if self.sync_visible && !self.a.quit.load(SeqCst) {
            self.sync_visible = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        }
        self.draw(ctx);
        if !self.guide.open && !self.hello {
            let capture = self.a.hub.view();
            let busy = self.busy
                || capture.recording
                || capture.saving > 0
                || self.share.active()
                || self.phone.sharing()
                || self.suite.working()
                || self.storage.scanning()
                || self.storage.recycling()
                || self.connect.active()
                || self.narration.recording()
                || self.sorter.working();
            self.updates
                .tick(ctx, self.p.en, self.p.check_updates, busy);
            if self.updates.installing {
                self.a.quit.store(true, SeqCst);
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        capture::typing(ctx.wants_keyboard_input() && ctx.input(|i| i.focused));
        self.narration.idle();
        self.persist();
        self.first = false;
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.voice.stop();
        self.narration.stop();
        self.connect.stop();
        self.phone.stop();
        self.mixer.stop_listening();
        self.a.quit.store(true, SeqCst);
        clicker::click_stop();
        self.cancel.store(true, SeqCst);
        capture::shutdown(&self.a.hub);
        let _ = Keys.unregister_all();
        #[cfg(not(windows))]
        let _ = fs::remove_file(ipc_path());
        self.persist()
    }
}
fn autostart_launch() -> bool {
    std::env::args_os().any(|a| a == "--autostart")
}
// Windows starts QUANT with a visible welcome window unless it was turned off.
fn hello_launch(p: &Prefs) -> bool {
    autostart_launch() && p.greeting && !std::env::args_os().any(|a| a == "--updated")
}
// An older copy, such as a portable or build folder, may own the startup
// entry. The installed QUANT takes it over so Windows starts the current version.
#[cfg(windows)]
fn claim_autostart() -> bool {
    let Some(command) = system::autostart("QUANT") else {
        return false;
    };
    let (Ok(exe), Some(local)) = (std::env::current_exe(), std::env::var_os("LOCALAPPDATA")) else {
        return true;
    };
    let installed = PathBuf::from(local).join(r"Programs\QUANT\QUANT.exe");
    let own = exe.to_string_lossy().to_lowercase();
    if own == installed.to_string_lossy().to_lowercase() && !command.to_lowercase().contains(&own) {
        let _ = system::set_autostart("QUANT", Some(&format!(r#""{}" --autostart"#, exe.display())));
    }
    true
}
#[cfg(not(windows))]
fn claim_autostart() -> bool {
    let Some(command) = system::autostart("QUANT") else {
        return false;
    };
    if let Ok(exe) = std::env::current_exe() {
        let own = exe.to_string_lossy();
        if !command.contains(&*own) {
            let _ = system::set_autostart(
                "QUANT",
                Some(&format!(r#""{}" --autostart"#, exe.display())),
            );
        }
    }
    true
}
// A non-interactive package check for copied releases. Run before the
// single-instance check and preference loading, without starting capture.
fn check_bundle() -> bool {
    let tools = engine::tools();
    if catalog(true).len() != catalog(false).len() {
        return false;
    }
    for (name, args) in [
        ("ffmpeg.exe", &["-version"][..]),
        ("ffprobe.exe", &["-version"][..]),
        ("node.exe", &["--version"][..]),
        ("yt-dlp.exe", &["--ignore-config", "--version"][..]),
    ] {
        let path = engine::tool(name);
        if !path.is_absolute() && tools.join(name).exists() {
            // A bundled Windows-style name is still executable through PATH lookup only.
        }
        let mut cmd = engine::hidden(std::process::Command::new(&path));
        if !cmd
            .args(args)
            .output()
            .is_ok_and(|out| out.status.success())
        {
            return false;
        }
    }
    #[cfg(not(windows))]
    {
        let ort = tools.join("libonnxruntime.so").is_file()
            || std::env::var_os("ORT_DYLIB_PATH").is_some_and(|p| Path::new(&p).is_file())
            || ["/usr/lib/libonnxruntime.so", "/usr/local/lib/libonnxruntime.so"]
                .iter()
                .any(|p| Path::new(p).is_file());
        ort && tools.join("u2netp.onnx").is_file()
    }
    #[cfg(windows)]
    {
        if !tools.is_dir() || !tools.join("u2netp.onnx").is_file() {
            return false;
        }
        use std::os::windows::ffi::OsStrExt;
        let dll = tools.join("onnxruntime.dll");
        let wide: Vec<_> = dll.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            use windows_sys::Win32::System::LibraryLoader::{
                LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LoadLibraryExW,
            };
            let lib = LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DEFAULT_DIRS | LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            );
            if lib.is_null() {
                return false;
            }
            windows_sys::Win32::Foundation::FreeLibrary(lib);
        }
        true
    }
}


/// Local control socket used by stream-dock buttons (`QUANT --clip`, ...).
#[cfg(not(windows))]
fn ipc_path() -> PathBuf {
    dir().join("quant.sock")
}
#[cfg(not(windows))]
fn start_ipc(a: AppHandle) {
    use std::io::{BufRead, Write};
    let path = ipc_path();
    let _ = fs::create_dir_all(dir());
    let _ = fs::remove_file(&path);
    let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) else {
        return;
    };
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut line = String::new();
            let Ok(clone) = stream.try_clone() else { continue };
            let mut reader = std::io::BufReader::new(clone);
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let a = a.clone();
            let result = match line.trim() {
                "clip" => capture::dispatch(&a, "clip"),
                "record" => capture::dispatch(&a, "record"),
                "replay" => capture::dispatch(&a, "replay"),
                "screenshot" => {
                    shot::start(&a, shot::Mode::Screen, true);
                    Ok(())
                }
                "show" => {
                    a.visible(true);
                    Ok(())
                }
                "quit" => {
                    a.quit.store(true, SeqCst);
                    a.ctx.send_viewport_cmd(ViewportCommand::Close);
                    Ok(())
                }
                _ => Err("unknown".to_string()),
            };
            let reply = match result {
                Ok(()) => "ok".to_string(),
                Err(e) => format!("error: {e}"),
            };
            let _ = writeln!(stream, "{reply}");
        }
    });
}
#[cfg(not(windows))]
fn cli_trigger() -> Option<i32> {
    use std::io::{Read, Write};
    let flag = std::env::args_os().skip(1).find_map(|arg| {
        let s = arg.to_str()?;
        match s {
            "--clip" | "--record" | "--replay" | "--screenshot" | "--show" | "--quit" => {
                Some(s.trim_start_matches('-').to_owned())
            }
            _ => None,
        }
    })?;
    let path = ipc_path();
    let Ok(mut stream) = std::os::unix::net::UnixStream::connect(&path) else {
        eprintln!("QUANT is not running ({} not found)", path.display());
        return Some(1);
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
    if writeln!(stream, "{flag}").is_err() {
        return Some(1);
    }
    let mut reply = String::new();
    let _ = stream.read_to_string(&mut reply);
    if reply.trim() == "ok" {
        Some(0)
    } else {
        eprintln!("{}", reply.trim());
        Some(1)
    }
}
#[cfg(windows)]
fn cli_trigger() -> Option<i32> {
    None
}

/// Returns true when another QUANT instance already owns the session lock.
/// `--updated` replaces a stale older process, mirroring the Windows updater.
#[cfg(not(windows))]
fn single_instance(replace: bool) -> bool {
    let lock = dir().join("quant.pid");
    if let Ok(text) = fs::read_to_string(&lock)
        && let Ok(pid) = text.trim().parse::<i32>()
        && pid != std::process::id() as i32
        && Path::new(&format!("/proc/{pid}")).exists()
    {
        if replace {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status();
            std::thread::sleep(Duration::from_millis(400));
            if Path::new(&format!("/proc/{pid}")).exists() {
                let _ = std::process::Command::new("kill")
                    .args(["-KILL", &pid.to_string()])
                    .status();
            }
        } else {
            return true;
        }
    }
    let _ = fs::create_dir_all(dir());
    let _ = fs::write(&lock, std::process::id().to_string());
    false
}

fn main() -> eframe::Result {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--limiter")) {
        std::process::exit(limiter::worker());
    }
    if std::env::args_os().any(|a| a == "--check-package") {
        std::process::exit(if check_bundle() { 0 } else { 2 });
    }
    if let Some(code) = cli_trigger() {
        std::process::exit(code);
    }
    let title = "QUANT";
    #[cfg(windows)]
    {
        let wide: Vec<_> = title.encode_utf16().chain([0]).collect();
        unsafe {
            let mut h = FindWindowW(std::ptr::null(), wide.as_ptr());
            // The installer starts the new version with --updated. A copy that
            // still runs from before the update is closed, so the new one opens.
            if !h.is_null() && std::env::args_os().any(|a| a == "--updated") {
                use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
                let mut pid = 0;
                GetWindowThreadProcessId(h, &mut pid);
                let old = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
                if !old.is_null() {
                    TerminateProcess(old, 0);
                    WaitForSingleObject(old, 5000);
                    CloseHandle(old);
                }
                h = FindWindowW(std::ptr::null(), wide.as_ptr());
            }
            if !h.is_null() {
                if autostart_launch() {
                    return Ok(());
                }
                ShowWindowAsync(h, SW_RESTORE);
                SetForegroundWindow(h);
                return Ok(());
            }
        }
    }
    #[cfg(not(windows))]
    {
        if single_instance(std::env::args_os().any(|a| a == "--updated")) {
            return Ok(());
        }
    }
    import_legacy();
    updates::clear_staged();
    let mut p: Prefs = read("preferences");
    #[cfg(not(windows))]
    {
        let loaded = p.record.keys.clone();
        p.record.keys = capture::migrate_linux_keys(loaded.clone());
        if p.record.keys != loaded {
            // Persist the safe Linux shortcuts so older profiles stop using
            // Ctrl+Alt+F1..F12 virtual terminal switches.
            let _ = write("preferences", &p);
        }
    }
    if !dir().join("preferences.json").exists() || std::env::args_os().any(|a| a == "--first-run") {
        p.toured = false;
    }
    p.folder = system::shell_path(&p.folder);
    // winit's Wayland backend keeps the old max-size hint after a
    // non-resizable window becomes resizable, locking it forever. Keep the
    // Wayland window resizable and size it through the compositor instead.
    let wayland = cfg!(not(windows)) && std::env::var_os("WAYLAND_DISPLAY").is_some();
    let mut viewport = ViewportBuilder::default()
        .with_title(title)
        .with_visible(!autostart_launch() || hello_launch(&p))
        .with_icon(logo())
        .with_decorations(false)
        .with_resizable(!p.compact || wayland)
        .with_min_inner_size([476., 300.])
        .with_inner_size(if p.compact { [476., 300.] } else { p.size });
    if p.pinned {
        viewport = viewport.with_always_on_top()
    }
    if let Some(pos) = p.positions[p.compact as usize] {
        let displays = monitors();
        if displays.iter().any(|d| {
            pos[0] + 120.0 > d.left as f32
                && pos[0] < d.right as f32 - 36.0
                && pos[1] >= d.top as f32 - 8.0
                && pos[1] < d.bottom as f32 - 36.0
        }) {
            viewport = viewport.with_position(pos)
        }
    }
    eframe::run_native(
        title,
        eframe::NativeOptions {
            viewport,
            multisampling: 0,
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(App::new(cc, p)))),
    )
}

#[cfg(all(test, windows))]
mod headless;

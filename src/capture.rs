#[path = "native/mod.rs"]
mod native;
use super::AppHandle;
use super::cues::{self, Cue};
use global_hotkey::{HotKeyState as ShortcutState, hotkey::HotKey as Shortcut};
use quant::engine::{Result, err};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, SYSTEMTIME, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetLocalTime},
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_MENU, VK_SHIFT},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub native_replay: bool,
    pub eco_replay: bool,
    /// Clip frame rate while no game or fullscreen app is in front. 0 = same.
    pub idle_fps: u32,
    /// Adds the name of the app in front to clip and recording file names.
    pub name_app: bool,
    pub cue_volume: u8,
    pub fullscreen_only: bool,
    pub games_only: bool,
    pub limit_minutes: u32,
    pub fps: u32,
    pub height: u32,
    pub bitrate: u32,
    pub encoder: String,
    pub preset: String,
    // Instant replay has its own quality. The fields above are for recordings.
    pub clip_fps: u32,
    pub clip_height: u32,
    pub clip_bitrate: u32,
    pub clip_preset: String,
    /// Recordings in 4:4:4: colour for every pixel, like the screen. Needs NVENC.
    pub full_color: bool,
    pub constant_fps: bool,
    pub exclude_quant: bool,
    pub format: String,
    pub monitor: u32,
    pub window: usize,
    pub cursor: bool,
    pub seconds: usize,
    pub memory: usize,
    pub system: bool,
    pub mic: bool,
    pub output_device: String,
    pub mic_device: String,
    pub system_volume: u16,
    pub mic_volume: u16,
    pub audio_rate: u16,
    pub hide: bool,
    pub sounds: bool,
    // Recording, replay, save clip, open QUANT, screenshot. Older settings have fewer.
    #[serde(deserialize_with = "saved_keys")]
    pub keys: [String; KEYS],
}
pub const KEYS: usize = 5;
fn saved_keys<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<[String; KEYS], D::Error> {
    let mut keys = Options::default().keys;
    for (key, saved) in keys.iter_mut().zip(Vec::<String>::deserialize(d)?) {
        *key = saved;
    }
    Ok(keys)
}
impl Default for Options {
    fn default() -> Self {
        Self {
            native_replay: true,
            eco_replay: true,
            idle_fps: 0,
            name_app: false,
            cue_volume: 100,
            fullscreen_only: false,
            games_only: false,
            limit_minutes: 0,
            fps: 60,
            height: 0,
            bitrate: 16,
            encoder: "auto".into(),
            preset: "balanced".into(),
            clip_fps: 60,
            clip_height: 1080,
            clip_bitrate: 12,
            clip_preset: "balanced".into(),
            full_color: false,
            constant_fps: false,
            exclude_quant: true,
            format: "mp4".into(),
            monitor: 0,
            window: 0,
            cursor: true,
            seconds: 30,
            memory: 256,
            system: true,
            mic: false,
            output_device: String::new(),
            mic_device: String::new(),
            system_volume: 100,
            mic_volume: 90,
            audio_rate: 192,
            hide: false,
            sounds: true,
            keys: {
                #[cfg(windows)]
                {
                    [
                        "Ctrl+Alt+F9".into(),
                        "Ctrl+Alt+F8".into(),
                        "Ctrl+Alt+F10".into(),
                        String::new(),
                        String::new(),
                    ]
                }
                // Ctrl+Alt+F1..F12 are VT switches handled by the kernel, so the
                // Linux defaults add Shift and never collide with them.
                #[cfg(not(windows))]
                {
                    [
                        "Ctrl+Alt+Shift+F9".into(),
                        "Ctrl+Alt+Shift+F8".into(),
                        "Ctrl+Alt+Shift+F10".into(),
                        String::new(),
                        String::new(),
                    ]
                }
            },
        }
    }
}
impl Options {
    // RGB conversion can occupy the 3D engine even when NVENC has headroom.
    // Keep it an explicit opt-in with Detailed, including on upgrade.
    pub fn normalize_color(&mut self) {
        if self.preset != "quality" {
            self.full_color = false;
        }
    }

    fn validate(&self) -> Result<()> {
        if self.limit_minutes > 720
            || !(10..=240).contains(&self.fps)
            || !(10..=240).contains(&self.clip_fps)
            || !(self.idle_fps == 0 || (5..=240).contains(&self.idle_fps))
            || self.cue_volume > 100
            || ![0, 360, 480, 720, 900, 1080, 1440, 2160].contains(&self.height)
            || ![0, 360, 480, 720, 900, 1080, 1440, 2160].contains(&self.clip_height)
            || !(1..=150).contains(&self.bitrate)
            || !(1..=150).contains(&self.clip_bitrate)
            || !["fast", "balanced", "quality"].contains(&self.clip_preset.as_str())
            || !["auto", "nvenc", "hevc", "amf", "qsv", "cpu"].contains(&self.encoder.as_str())
            || !["fast", "balanced", "quality"].contains(&self.preset.as_str())
            || !["mp4", "mkv"].contains(&self.format.as_str())
            || self.monitor > 15
            || !(5..=600).contains(&self.seconds)
            || !(64..=4096).contains(&self.memory)
            || self.system_volume > 200
            || self.mic_volume > 200
            || ![96, 128, 160, 192, 256, 320].contains(&self.audio_rate)
        {
            return Err("invalid".into());
        }
        Ok(())
    }
}
#[derive(Default, Clone)]
pub struct Hub(Arc<Mutex<Inner>>);
#[derive(Default)]
struct Inner {
    hwnd: isize,
    updates: Option<(mpsc::Sender<super::Event>, eframe::egui::Context)>,
    revision: u64,
    active_revision: u64,
    cfg: Options,
    mic_extra: std::collections::HashMap<String, f32>,
    folder: PathBuf,
    running: bool,
    replay: bool,
    recording: bool,
    pending_start: bool,
    native_buffer: Option<(usize, usize)>,
    // Nothing worth the full clip frame rate is in front.
    calm: bool,
    // The encoder runs below the recording quality (replay or eco settings).
    reduced: bool,
    stopping: bool,
    ready: bool,
    recovering: bool,
    sleeping: bool,
    clip: bool,
    saving: usize,
    saved: Option<PathBuf>,
    error: String,
    deadline: Option<Instant>,
    since: Option<Instant>,
    keys: Vec<(u32, usize)>,
    owner_pid: u32,
    frames: u64,
}
#[derive(Clone, Serialize)]
pub struct View {
    pub running: bool,
    pub replay: bool,
    pub recording: bool,
    pub ready: bool,
    pub recovering: bool,
    pub sleeping: bool,
    pub stopping: bool,
    pub native: bool,
    pub buffered: usize,
    pub ram: usize,
    pub saving: usize,

    pub error: String,
    pub elapsed: u64,
}
impl Hub {
    #[cfg(test)]
    pub(crate) fn recording_for_preview(&self) {
        self.ready_for_preview();
        self.0.lock().unwrap().recording = true;
    }
    #[cfg(test)]
    pub(crate) fn ready_for_preview(&self) {
        let mut s = self.0.lock().unwrap();
        s.running = true;
        s.ready = true;
        s.replay = true;
        s.native_buffer = Some((30, 0));
    }
    pub fn set_mic_extra(&self, levels: &std::collections::HashMap<String, f32>) {
        self.0.lock().unwrap().mic_extra.clone_from(levels);
    }
    pub fn mic_gain(&self, gain: u16) {
        self.0.lock().unwrap().cfg.mic_volume = gain.min(200);
    }
    pub fn clip_length(&self, seconds: usize) {
        self.0.lock().unwrap().cfg.seconds = seconds.clamp(5, 600);
    }
    pub fn change_folder(&self, folder: &Path) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        if s.recording || s.stopping || s.clip || s.saving != 0 {
            return Err("running".into());
        }
        s.folder = folder.to_owned();
        Ok(())
    }
    #[cfg(test)]
    pub fn active(&self) -> bool {
        let s = self.0.lock().unwrap();
        s.running || s.saving != 0
    }
    pub fn view(&self) -> View {
        let s = self.0.lock().unwrap();
        View {
            running: s.running,
            replay: s.replay,
            recording: s.recording,
            ready: s.ready && (!s.replay || s.native_buffer.is_some_and(|(secs, _)| secs > 0)),
            recovering: s.recovering,
            sleeping: s.sleeping,
            stopping: s.stopping,
            native: s.native_buffer.is_some(),
            buffered: s.native_buffer.map_or(0, |v| v.0),
            ram: s.native_buffer.map_or(0, |v| v.1).div_ceil(1024 * 1024),
            saving: s.saving + usize::from(s.clip),

            error: s.error.clone(),
            elapsed: s.since.map_or(0, |t| t.elapsed().as_secs()),
        }
    }
    fn fail(&self, msg: String) {
        let mut s = self.0.lock().unwrap();
        s.error = msg;
        s.stopping = true;
    }
    fn switch(&self, action: &str, folder: PathBuf) -> Result<bool> {
        let mut s = self.0.lock().unwrap();
        if s.stopping {
            return Err("stopping".into());
        }
        if action == "record" && s.running && !s.sleeping && s.active_revision != s.revision {
            return Err("warming".into());
        }
        if action == "clip" {
            if s.sleeping {
                return Err("asleep".into());
            }
            if !s.replay {
                return Err("replayOff".into());
            }
            if s.active_revision != s.revision {
                return Err("warming".into());
            }
            if s.native_buffer.is_none_or(|v| v.0 == 0) {
                return Err("warming".into());
            }
            if s.clip || s.saving > 0 {
                return Err("saving".into());
            }
            s.error.clear();
            s.clip = true;
            return Ok(false);
        }
        if action != "record" && action != "replay" {
            return Err("invalid".into());
        }
        let start = !s.running;
        if start {
            s.cfg.validate()?;
            if s.cfg.window != 0 && (owner(s.cfg.window) == 0 || owner(s.cfg.window) != s.owner_pid)
            {
                return Err("windowGone".into());
            }
            fs::create_dir_all(&folder).map_err(err)?;
            s.folder = folder;
            s.frames = 0;
            s.ready = false;
            s.running = true;
        }
        s.error.clear();
        if action == "record" {
            s.recording = !s.recording;
            s.deadline = (s.recording && s.cfg.limit_minutes > 0)
                .then(|| Instant::now() + Duration::from_secs(s.cfg.limit_minutes as u64 * 60));
            s.pending_start = s.recording && (!s.ready || s.reduced);
            if s.recording {
                s.since = Some(Instant::now())
            }
        } else {
            s.replay = !s.replay;
        }
        if !s.replay && !s.recording {
            s.stopping = true;
        }
        Ok(start)
    }
    fn expire(&self, now: Instant) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.stopping || !s.recording || !s.deadline.is_some_and(|end| now >= end) {
            return false;
        }
        s.recording = false;
        s.pending_start = false;
        s.deadline = None;
        s.stopping = !s.replay;
        if s.cfg.sounds {
            cues::play(Cue::Stop);
        }
        true
    }
    fn finish(&self) {
        let mut s = self.0.lock().unwrap();
        s.running = false;
        s.native_buffer = None;
        s.sleeping = false;
        s.reduced = false;
        s.pending_start = false;
        s.recovering = false;
        s.replay = false;
        s.recording = false;
        s.stopping = false;
        s.ready = false;
        s.clip = false;
        s.since = None;
    }
}
#[cfg(windows)]
pub(super) fn stamp() -> String {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}
#[cfg(not(windows))]
pub(super) fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d %H-%M-%S").to_string()
}
// The manual recording uses the recording settings, replay uses the clip
// settings. Never run two encoders: switching restarts the one encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Profile {
    Idle,
    Eco,
    Normal,
    Record,
}
fn profile(cfg: &Options, recording: bool, fullscreen: bool, game: bool) -> Profile {
    if recording {
        Profile::Record
    } else if (cfg.fullscreen_only && !fullscreen) || (cfg.games_only && !game) {
        Profile::Idle
    } else if cfg.eco_replay {
        Profile::Eco
    } else {
        Profile::Normal
    }
}
fn effective(mut cfg: Options, mode: Profile) -> Options {
    if mode == Profile::Record {
        cfg.normalize_color();
    } else {
        cfg.fps = cfg.clip_fps;
        cfg.height = cfg.clip_height;
        cfg.bitrate = cfg.clip_bitrate;
        cfg.preset.clone_from(&cfg.clip_preset);
        cfg.full_color = false;
    }
    if mode == Profile::Eco {
        cfg.fps = cfg.fps.min(15);
        cfg.bitrate = cfg.bitrate.min(5);
        cfg.preset = "fast".into();
    }
    cfg
}
// Compare the active encoder with the latest settings when switching modes.
// A sleeping replay must release the encoder even at identical quality.
fn change_profile(active: &Options, current: &Options, next: Profile) -> bool {
    if next == Profile::Idle {
        return true;
    }
    let next = effective(current.clone(), next);
    active.fps != next.fps
        || active.height != next.height
        || active.bitrate != next.bitrate
        || active.preset != next.preset
        || active.full_color != next.full_color
}

// Scoped to the live monitor session. A window source already excludes QUANT.
#[cfg(windows)]
struct ExcludedWindow(isize);
#[cfg(windows)]
impl ExcludedWindow {
    fn apply(hwnd: isize, cfg: &Options) -> Result<Option<Self>> {
        if cfg.window != 0 || !cfg.exclude_quant || hwnd == 0 {
            return Ok(None);
        }
        unsafe {
            if SetWindowDisplayAffinity(hwnd as _, WDA_EXCLUDEFROMCAPTURE) == 0 {
                return Err("excludeFailed".into());
            }
            let guard = Self(hwnd);
            // Wait for composition before acquiring the first desktop frame.
            if windows_sys::Win32::Graphics::Dwm::DwmFlush() < 0 {
                return Err("excludeFailed".into());
            }
            Ok(Some(guard))
        }
    }
}
#[cfg(windows)]
impl Drop for ExcludedWindow {
    fn drop(&mut self) {
        unsafe { SetWindowDisplayAffinity(self.0 as _, WDA_NONE) };
    }
}
#[cfg(not(windows))]
struct ExcludedWindow;
#[cfg(not(windows))]
impl ExcludedWindow {
    fn apply(_hwnd: isize, _cfg: &Options) -> Result<Option<Self>> {
        Ok(None)
    }
}

fn covers(rect: [i32; 4], monitor: [i32; 4]) -> bool {
    rect.iter().zip(monitor).all(|(&x, y)| x.abs_diff(y) <= 2)
}
#[cfg(not(windows))]
fn hypr_active() -> Option<serde_json::Value> {
    std::process::Command::new("hyprctl")
        .args(["activewindow", "-j"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
}
#[cfg(not(windows))]
fn foreground_fullscreen(window: usize, monitor: u32, _app: &AppHandle) -> bool {
    let Some(win) = hypr_active() else { return false };
    if win["fullscreen"].as_i64().unwrap_or(0) <= 0 {
        return false;
    }
    let rect = match super::monitors().get(monitor as usize) {
        Some(r) => *r,
        None => return false,
    };
    let w = win["size"][0].as_i64().unwrap_or(0) as i32;
    let h = win["size"][1].as_i64().unwrap_or(0) as i32;
    let _ = window;
    w >= rect.right - rect.left && h >= rect.bottom - rect.top
}
#[cfg(windows)]
fn foreground_fullscreen(window: usize, monitor: u32, _app: &AppHandle) -> bool {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
    };
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null()
            || fg == GetShellWindow()
            || fg == GetDesktopWindow()
            || IsIconic(fg) != 0
            || (window != 0 && fg as usize != window)
        {
            return false;
        }
        let mut r = RECT::default();
        let mut m = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetWindowRect(fg, &mut r) == 0
            || GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONULL), &mut m) == 0
        {
            return false;
        }
        let a = m.rcMonitor;
        if !covers(
            [r.left, r.top, r.right, r.bottom],
            [a.left, a.top, a.right, a.bottom],
        ) {
            return false;
        }
        if window != 0 {
            return true;
        }
        super::monitors()
            .get(monitor as usize)
            .is_some_and(|r| r.left == a.left && r.top == a.top)
    }
}
// Launchers, editors and tools that sit next to games or in a game library.
const NOT_GAMES: [&str; 21] = [
    "robloxstudiobeta.exe",
    "leagueclientux.exe",
    "leagueclient.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "epicgameslauncher.exe",
    "wallpaper32.exe",
    "wallpaper64.exe",
    "lutris",
    "heroic",
    "bottles",
    "prismlauncher",
    "quant",
    "steam",
    "steamwebhelper",
    "twintaillauncher",
    "protonplus",
    "moonlight",
    "sober-capped",
];
fn game_path(path: &str, names: &std::collections::HashSet<String>) -> bool {
    let norm = path.replace('\\', "/");
    let file_raw = norm.rsplit('/').next().unwrap_or(&norm);
    let file = file_raw.to_lowercase();
    let norm_lower = norm.to_lowercase();
    !NOT_GAMES.contains(&file.as_str())
        && (names.contains(&file)
            || names.contains(file_raw)
            || file == "robloxplayerbeta.exe"
            || [
                "/steamapps/common/",
                "/steam/steamapps/",
                "/steamlibrary/steamapps/",
                "/riot games/",
                "/epic games/",
                "/xboxgames/",
                "/gog galaxy/games/",
                "/lutris/",
                "/heroic/",
            ]
            .iter()
            .any(|dir| norm_lower.contains(dir)))
}
/// Text describing a process and its ancestors: executable path, command line,
/// working directory and Steam/Proton markers from the environment.
#[cfg(not(windows))]
fn process_tree_text(pid: u32) -> String {
    let mut text = String::new();
    let mut cur = pid;
    for _ in 0..6 {
        if cur <= 1 {
            break;
        }
        if let Ok(exe) = fs::read_link(format!("/proc/{cur}/exe")) {
            text.push_str(&exe.to_string_lossy());
            text.push(' ');
        }
        if let Ok(cmd) = fs::read(format!("/proc/{cur}/cmdline")) {
            for part in cmd.split(|&b| b == 0) {
                if !part.is_empty() {
                    text.push_str(&String::from_utf8_lossy(part));
                    text.push(' ');
                }
            }
        }
        if let Ok(cwd) = fs::read_link(format!("/proc/{cur}/cwd")) {
            text.push_str(&cwd.to_string_lossy());
            text.push(' ');
        }
        if let Ok(env) = fs::read(format!("/proc/{cur}/environ")) {
            for part in env.split(|&b| b == 0) {
                let var = String::from_utf8_lossy(part);
                if let Some(v) = var
                    .strip_prefix("SteamAppId=")
                    .or_else(|| var.strip_prefix("SteamGameId="))
                    .or_else(|| var.strip_prefix("STEAM_COMPAT_APP_ID="))
                {
                    if v.trim().parse::<u64>().is_ok_and(|n| n > 0) {
                        // Mark as a Steam game without relying on the path layout.
                        text.push_str(" /steamapps/common/ ");
                    }
                }
            }
        }
        let Ok(stat) = fs::read_to_string(format!("/proc/{cur}/stat")) else {
            break;
        };
        let Some(close) = stat.rfind(')') else { break };
        let ppid = stat[close + 1..]
            .split_whitespace()
            .nth(1)
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);
        if ppid == cur {
            break;
        }
        cur = ppid;
    }
    text
}
#[cfg(not(windows))]
fn window_is_game(pid: u64, class: &str, names: &std::collections::HashSet<String>) -> bool {
    let class = class.trim();
    if class.is_empty() {
        return false;
    }
    if class.to_lowercase().starts_with("steam_app_") {
        return true;
    }
    if game_path(class, names) {
        return true;
    }
    if pid > 0 {
        let text = process_tree_text(pid as u32);
        if game_path(&text, names) {
            return true;
        }
        // Windows games under Proton often report the .exe name as the class.
        let lower = class.to_lowercase();
        if (lower.ends_with(".exe")
            || text.to_lowercase().contains("/drive_c/")
            || text.to_lowercase().contains("wine"))
            && names.contains(lower.trim_end_matches(".exe"))
        {
            return true;
        }
    }
    false
}
pub(super) fn image(pid: u32) -> Option<String> {
    image_path(pid).map(|p| p.to_lowercase())
}
#[cfg(windows)]
fn image_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}
#[cfg(not(windows))]
fn image_path(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}
/// "Game " for the app in front, ready to go into a file name. Empty for the
/// desktop and for QUANT itself.
#[cfg(windows)]
fn front_app() -> String {
    let pid = owner(unsafe { GetForegroundWindow() } as usize);
    if pid == 0 || pid == std::process::id() {
        return String::new();
    }
    image_path(pid).map_or(String::new(), |p| app_label(&p))
}
#[cfg(not(windows))]
fn front_app() -> String {
    let Some(win) = hypr_active() else { return String::new() };
    let class = win["class"]
        .as_str()
        .or_else(|| win["initialClass"].as_str())
        .unwrap_or_default();
    if class.is_empty() || class.eq_ignore_ascii_case("quant") {
        return String::new();
    }
    app_label(class)
}
fn app_label(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let file = norm.rsplit('/').next().unwrap_or(&norm);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    if stem.eq_ignore_ascii_case("explorer") {
        return String::new();
    }
    let stem = stem
        .trim_end_matches("-Win64-Shipping")
        .trim_end_matches("PlayerBeta");
    let mut name: String = stem.chars().take(40).collect();
    if let Some(first) = name.get(..1) {
        name = first.to_uppercase() + &name[1..];
    }
    let name = name.trim();
    if name.is_empty() {
        String::new()
    } else {
        format!("{name} ")
    }
}
/// A game is running while any visible window belongs to a process that the
/// Windows Game Bar lists as a game or that is installed in a game library.
/// Switching away from the game keeps the replay.
#[derive(Default)]
struct Games {
    names: std::collections::HashSet<String>,
    loaded: Option<Instant>,
    seen: std::collections::HashMap<u32, bool>,
}
impl Games {
    fn load(&mut self) {
        if self
            .loaded
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
        {
            self.names = super::system::known_games()
                .iter()
                .map(|p| {
                    p.rsplit(['\\', '/'])
                        .next()
                        .unwrap_or(p)
                        .to_lowercase()
                })
                .collect();
            self.loaded = Some(Instant::now());
            self.seen.clear();
        }
    }
    /// The window in front belongs to a game.
    #[cfg(windows)]
    fn front(&mut self) -> bool {
        self.load();
        let pid = owner(unsafe { GetForegroundWindow() } as usize);
        let names = &self.names;
        pid != 0
            && *self
                .seen
                .entry(pid)
                .or_insert_with(|| image(pid).is_some_and(|p| game_path(&p, names)))
    }
    #[cfg(not(windows))]
    fn front(&mut self) -> bool {
        self.load();
        let Some(win) = hypr_active() else { return false };
        let class = win["class"]
            .as_str()
            .or_else(|| win["initialClass"].as_str())
            .unwrap_or_default();
        let pid = win["pid"].as_u64().unwrap_or(0);
        window_is_game(pid, class, &self.names)
    }
    #[cfg(windows)]
    fn running(&mut self) -> bool {
        self.load();
        unsafe extern "system" fn collect(
            hwnd: windows_sys::Win32::Foundation::HWND,
            ptr: LPARAM,
        ) -> i32 {
            unsafe {
                if IsWindowVisible(hwnd) != 0 {
                    let mut pid = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    (*(ptr as *mut Vec<u32>)).push(pid);
                }
            }
            1
        }
        let mut pids = Vec::<u32>::new();
        unsafe { EnumWindows(Some(collect), &mut pids as *mut _ as isize) };
        self.seen.retain(|pid, _| pids.contains(pid));
        let names = &self.names;
        pids.iter().any(|&pid| {
            *self
                .seen
                .entry(pid)
                .or_insert_with(|| image(pid).is_some_and(|p| game_path(&p, names)))
        })
    }
    #[cfg(not(windows))]
    fn running(&mut self) -> bool {
        self.load();
        let Ok(out) = std::process::Command::new("hyprctl")
            .args(["clients", "-j"])
            .output()
        else {
            return false;
        };
        let Ok(list) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) else {
            return false;
        };
        list.iter().any(|c| {
            let class = c["class"]
                .as_str()
                .or_else(|| c["initialClass"].as_str())
                .unwrap_or_default();
            let pid = c["pid"].as_u64().unwrap_or(0);
            window_is_game(pid, class, &self.names)
        })
    }
}
fn session(h: &Hub, app: &AppHandle) -> Result<()> {
    let mut last_fg = 0isize;
    let mut last_check = None::<Instant>;
    let mut fullscreen = false;
    let mut calm = false;
    let mut games = Games::default();
    let mut last_game = None::<Instant>;
    let mut game = false;
    let mut desired = || {
        // The limit may be set while clips already run, so it is checked here.
        if h.expire(Instant::now()) {
            super::save_intent(app, "record", false);
            notify(app);
        }
        let (window, monitor, gate, game_gate, slow) = {
            let s = h.0.lock().unwrap();
            (
                s.cfg.window,
                s.cfg.monitor,
                s.cfg.fullscreen_only && !s.recording,
                s.cfg.games_only && !s.recording,
                s.cfg.idle_fps > 0 && !s.recording,
            )
        };
        if game_gate {
            if last_game.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
                game = games.running();
                last_game = Some(Instant::now());
            }
        } else {
            last_game = None;
        }
        if gate || slow {
            #[cfg(windows)]
            let fg = unsafe { GetForegroundWindow() } as isize;
            #[cfg(not(windows))]
            let fg = 0isize;
            if fg != last_fg || last_check.is_none_or(|t| t.elapsed() >= Duration::from_millis(500))
            {
                fullscreen = foreground_fullscreen(window, monitor, app);
                calm = slow && !fullscreen && !games.front();
                last_check = Some(Instant::now());
                last_fg = fg;
            }
        } else {
            last_check = None;
            calm = false;
        }
        let mut s = h.0.lock().unwrap();
        s.calm = calm;
        profile(&s.cfg, s.recording, fullscreen, game)
    };
    cycle(h, &mut desired, || notify(app), 0)
}
/// `test` > 0 captures generated frames of that width with a generated tone.
fn cycle(
    h: &Hub,
    desired: &mut impl FnMut() -> Profile,
    notify_state: impl Fn(),
    test: u32,
) -> Result<()> {
    supervise(h, || {
        loop {
            let mode = desired();
            let (hwnd, cfg, revision) = {
                let mut s = h.0.lock().unwrap();
                if s.stopping {
                    return Ok(());
                }
                let changed = s.sleeping != (mode == Profile::Idle);
                s.sleeping = mode == Profile::Idle;
                if changed {
                    drop(s);
                    notify_state();
                    continue;
                }
                if s.sleeping {
                    drop(s);
                    thread::sleep(Duration::from_millis(250));
                    continue;
                }
                let cfg = effective(s.cfg.clone(), mode);
                s.reduced = cfg != effective(s.cfg.clone(), Profile::Record);
                s.frames = 0;
                s.ready = false;
                s.active_revision = s.revision;
                (s.hwnd, cfg, s.revision)
            };
            let excluded = ExcludedWindow::apply(hwnd, &cfg)?;
            let mut changing = false;
            let mut current = mode;
            // Equal settings keep the encoder and the clip history running.
            let mut change = || {
                let next = desired();
                let s = h.0.lock().unwrap();
                changing = s.revision != revision
                    || (next != current && change_profile(&cfg, &s.cfg, next));
                current = next;
                changing
            };
            native::run(h, &cfg, test, &mut change)?;
            drop(excluded);
            let mut s = h.0.lock().unwrap();
            if !changing || s.stopping {
                return Ok(());
            }
            // Timestamps and keyframe cadence restart with each encoder.
            s.clip = false;
            s.ready = false;
            s.reduced = false;
            if !s.recording {
                s.since = None;
            }
        }
    })
}

fn supervise(h: &Hub, mut attempt: impl FnMut() -> Result<()>) -> Result<()> {
    let mut delay = 200;
    loop {
        if h.0.lock().unwrap().stopping {
            return Ok(());
        }
        let Err(error) = attempt() else {
            return Ok(());
        };
        {
            let mut s = h.0.lock().unwrap();
            if s.stopping {
                return Ok(());
            }
            let msg = error.to_ascii_lowercase();
            let lost = matches!(msg.as_str(), "displaystalled" | "desktopdenied");
            let unavailable = s.recovering && msg.starts_with("encoder 0x887a");
            if s.cfg.window != 0 || !(lost || unavailable) {
                return Err(error);
            }
            // The new display may have a different size. The native loop
            // already saved a requested clip and closed the recording.
            s.clip = false;
            if s.frames > 0 {
                delay = 200;
            }
            s.frames = 0;
            s.ready = false;
            s.recovering = true;
            s.since = None;
            if let Some((_, ctx)) = &s.updates {
                ctx.request_repaint();
            }
        }
        for _ in 0..delay / 50 {
            thread::sleep(Duration::from_millis(50));
            if h.0.lock().unwrap().stopping {
                return Ok(());
            }
        }
        delay = (delay * 2).min(4000);
        let mut s = h.0.lock().unwrap();
        if s.recording {
            s.since = Some(Instant::now());
        }
    }
}
fn report_save(h: &Hub, result: &Result<PathBuf>) {
    let updates = h.0.lock().unwrap().updates.clone();
    if let Some((tx, ctx)) = updates {
        let _ = tx.send(match result {
            Ok(path) => ("capture-saved", serde_json::json!(path)),
            Err(msg) => ("capture-warning", serde_json::json!(msg)),
        });
        ctx.request_repaint();
    }
}
fn notify(app: &AppHandle) {
    app.ctx.request_repaint();
}
pub fn dispatch(app: &AppHandle, action: &str) -> Result<()> {
    let h = app.hub.clone();
    let start = h.switch(action, super::folder(app.clone())?)?;
    if matches!(action, "record" | "replay") {
        let v = h.view();
        super::save_intent(
            app,
            action,
            if action == "record" {
                v.recording
            } else {
                v.replay
            },
        );
    }
    notify(app);
    let hide = {
        let state = h.0.lock().unwrap();
        action == "record" && state.recording && state.cfg.hide
    };
    if hide {
        app.visible(false);
    }
    let signal = {
        let state = h.0.lock().unwrap();
        match action {
            _ if !state.cfg.sounds || state.pending_start => None,
            "record" => Some(if state.recording {
                Cue::Start
            } else {
                Cue::Stop
            }),
            _ => None,
        }
    };
    if let Some(cue) = signal {
        cues::play(cue)
    }
    if start {
        let a = app.clone();
        thread::spawn(move || {
            if let Err(e) = session(&h, &a) {
                h.fail(e);
            }
            h.finish();
            notify(&a);
            let error = h.view().error;
            if !error.is_empty() && !a.quit.load(Ordering::SeqCst) {
                let _ = a.emit("capture-warning", error);
                a.visible(true)
            }
        });
    }
    Ok(())
}
pub fn shutdown(h: &Hub) {
    {
        let mut s = h.0.lock().unwrap();
        if s.running {
            s.stopping = true;
        }
    }
    for _ in 0..200 {
        let s = h.view();
        if !s.running && s.saving == 0 {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}
pub fn shortcut(app: &AppHandle, event: global_hotkey::GlobalHotKeyEvent) {
    if event.state != ShortcutState::Pressed || PAUSED.load(Ordering::Relaxed) {
        return;
    }
    let h = &app.hub;
    let idx =
        h.0.lock()
            .unwrap()
            .keys
            .iter()
            .find(|(id, _)| *id == event.id)
            .map(|(_, i)| *i);
    if let Some(i) = idx {
        fire(app, i)
    }
}
fn fire(app: &AppHandle, i: usize) {
    if super::clicker::ACTIVE.load(Ordering::SeqCst) && (down(0x75) || down(0x76) || down(0x1b)) {
        return;
    }
    if i == 3 {
        app.visible(true);
        return;
    }
    if i == 4 {
        super::shot::start(app, super::shot::Mode::Pick, false);
        return;
    }
    let a = app.clone();
    thread::spawn(move || {
        if let Err(e) = dispatch(&a, ["record", "replay", "clip"][i]) {
            let _ = a.emit("capture-warning", &e);
        }
    });
}

#[derive(Debug, PartialEq)]
pub enum Binding {
    Key(Shortcut),
    Chord(u8, Vec<u16>),
    Mouse(u8, u8, Vec<u16>),
}
fn vk(name: &str) -> Result<u16> {
    if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
        return Ok(name.as_bytes()[0].to_ascii_uppercase() as u16);
    }
    if let Some(n) = name
        .strip_prefix('F')
        .and_then(|a| a.parse::<u16>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Ok(111 + n);
    }
    if let Some(n) = name
        .strip_prefix("VK")
        .and_then(|s| s.split(':').next()?.parse::<u16>().ok())
        .filter(|n| (8..=254).contains(n))
    {
        return Ok(n);
    }
    Ok(match name {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" | "NumpadEnter" => 13,
        "Pause" => 19,
        "CapsLock" => 20,
        "Escape" => 27,
        "Space" => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "PrintScreen" => 44,
        "Insert" => 45,
        "Delete" => 46,
        "ContextMenu" => 93,
        "NumLock" => 144,
        "ScrollLock" => 145,
        "NumpadMultiply" => 106,
        "NumpadAdd" => 107,
        "NumpadSubtract" => 109,
        "NumpadDecimal" => 110,
        "NumpadDivide" => 111,
        "Semicolon" | ";" => {
            #[cfg(windows)]
            {
                let code = unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW(b';' as u16)
                };
                if (1..=255).contains(&code) {
                    code as u16
                } else {
                    186
                }
            }
            #[cfg(not(windows))]
            {
                186
            }
        }
        "Equal" => 187,
        "Comma" => 188,
        "Minus" => 189,
        "Period" => 190,
        "Slash" => 191,
        "Backquote" => 192,
        "BracketLeft" => 219,
        "Backslash" => 220,
        "BracketRight" => 221,
        "Quote" => 222,
        "IntlBackslash" => 226,
        _ => {
            return name
                .strip_prefix("Numpad")
                .and_then(|a| a.parse::<u16>().ok())
                .filter(|n| *n < 10)
                .map(|n| 96 + n)
                .ok_or("invalidKey".into());
        }
    })
}
/// Older Linux profiles used Ctrl+Alt+F8/F9/F10, which the kernel treats as
/// virtual terminal switches. Move those exact defaults to the Shift variants.
#[cfg(not(windows))]
pub fn migrate_linux_keys(keys: [String; KEYS]) -> [String; KEYS] {
    let mut keys = keys;
    for key in keys.iter_mut() {
        if let Some(n) = key
            .strip_prefix("Ctrl+Alt+F")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|n| (1..=12).contains(n))
        {
            *key = format!("Ctrl+Alt+Shift+F{n}");
        }
    }
    keys
}
pub fn binding(text: &str) -> Result<Binding> {
    parse_binding(text, true)
}
// Keep the clip trigger and all shortcuts sharing its function key on the
// same listener so the most specific combination wins even while sprinting.
fn configured_binding(text: &str, texts: &[String]) -> Result<Binding> {
    let parsed = parse_binding(text, false)?;
    if let Binding::Chord(_, keys) = &parsed
        && keys.len() == 1
        && (112..=135).contains(&keys[0])
        && let Some(clip) = texts.get(2)
        && let Ok(Binding::Chord(_, other)) = parse_binding(clip, false)
        && *keys == other
    {
        return Ok(parsed);
    }
    binding(text)
}
fn parse_binding(text: &str, function_shortcuts: bool) -> Result<Binding> {
    let mut mods = 0;
    let mut keys = Vec::new();
    let mut button = 0;
    for name in text.split('+') {
        match name {
            "Ctrl" => mods |= 1,
            "Alt" => mods |= 2,
            "Shift" => mods |= 4,
            "Win" => mods |= 8,
            "MouseLeft" => button = 2,
            "MouseRight" => button = 3,
            "MouseMiddle" => button = 1,
            "Mouse4" => button = 4,
            "Mouse5" => button = 5,
            "WheelUp" => button = 6,
            "WheelDown" => button = 7,
            _ => keys.push(vk(name)?),
        }
    }
    keys.sort_unstable();
    keys.dedup();
    if button != 0 {
        return Ok(Binding::Mouse(mods, button, keys));
    }
    #[cfg(not(windows))]
    if mods & 3 == 3
        && mods & 4 == 0
        && keys.len() == 1
        && (112..=123).contains(&keys[0])
    {
        // Ctrl+Alt+F1..F12 switch Linux virtual terminals in the kernel;
        // QUANT must never register or forward them as shortcuts.
        return Err("invalidKey".into());
    }
    // Standard function shortcuts remain event driven. Plain typing keys must pass through to games.
    #[cfg(windows)]
    if function_shortcuts
        && keys.len() == 1
        && (112..=135).contains(&keys[0])
        && let Ok(k) = text.parse::<Shortcut>()
    {
        return Ok(Binding::Key(k));
    }
    let _ = function_shortcuts;
    Ok(Binding::Chord(mods, keys))
}
#[cfg(windows)]
fn down(k: u16) -> bool {
    unsafe { GetAsyncKeyState(k as i32) as u16 & 0x8000 != 0 }
}
#[cfg(not(windows))]
fn down(k: u16) -> bool {
    linux_input::down(k)
}
#[cfg(windows)]
fn modifiers() -> u8 {
    down(VK_CONTROL) as u8
        | (down(VK_MENU) as u8) << 1
        | (down(VK_SHIFT) as u8) << 2
        | ((down(91) || down(92)) as u8) << 3
}
#[cfg(not(windows))]
fn modifiers() -> u8 {
    down(0x11) as u8
        | (down(0x12) as u8) << 1
        | (down(0x10) as u8) << 2
        | ((down(91) || down(92)) as u8) << 3
}
type Chord = (u8, Vec<u16>, usize);
static CHORDS: Mutex<Vec<Chord>> = Mutex::new(Vec::new());
static TYPING: AtomicBool = AtomicBool::new(false);
pub fn typing(active: bool) {
    TYPING.store(active, Ordering::Relaxed)
}
// Match only configured shortcuts. Do not consume the game's input.
fn allows(action: usize, required: u8, actual: u8) -> bool {
    actual == required
        || (action == 2 && (actual & required) == required && (actual & !required & !5) == 0)
}
#[cfg(windows)]
fn input_blocked(app: &AppHandle) -> bool {
    PAUSED.load(Ordering::Relaxed)
        || (TYPING.load(Ordering::Relaxed) && unsafe { GetForegroundWindow() as isize == app.hwnd })
}
#[cfg(not(windows))]
fn input_blocked(_app: &AppHandle) -> bool {
    PAUSED.load(Ordering::Relaxed) || TYPING.load(Ordering::Relaxed)
}
fn hit(
    chords: &[Chord],
    vk: u16,
    up: bool,
    held: &mut [bool; KEYS],
    mods: u8,
    blocked: bool,
) -> Option<usize> {
    let mut best = None;
    let mut score = 0;
    for (m, keys, action) in chords {
        if !keys.contains(&vk) {
            continue;
        }
        if up {
            held[*action] = false;
            continue;
        }
        if held[*action] || !keys.iter().all(|k| *k == vk || down(*k)) {
            continue;
        }
        held[*action] = true;
        let rank = keys.len() * 8 + m.count_ones() as usize + 1;
        if !blocked && allows(*action, *m, mods) && rank > score {
            best = Some(*action);
            score = rank;
        }
    }
    best
}
// A Windows message-only window wakes for keyboard events, including short
// taps between game frames. No injection or input suppression.
static RAW: OnceLock<bool> = OnceLock::new();
#[cfg(windows)]
fn watch_keys(app: AppHandle) -> bool {
    *RAW.get_or_init(|| {
        let (ready, rx) = mpsc::sync_channel(1);
        thread::spawn(move || unsafe {
            use windows_sys::Win32::UI::Input::*;
            let cls: Vec<u16> = "STATIC".encode_utf16().chain([0]).collect();
            let window = CreateWindowExW(
                0,
                cls.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if window.is_null() {
                return;
            }
            let dev = RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: 6,
                dwFlags: RIDEV_INPUTSINK,
                hwndTarget: window,
            };
            if RegisterRawInputDevices(&dev, 1, size_of::<RAWINPUTDEVICE>() as u32) == 0 {
                DestroyWindow(window);
                return;
            }
            let _ = ready.send(true);
            let mut msg = MSG::default();
            let mut held = [false; KEYS];
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_INPUT {
                    let mut raw = RAWINPUT::default();
                    let mut len = size_of::<RAWINPUT>() as u32;
                    if GetRawInputData(
                        msg.lParam as _,
                        RID_INPUT,
                        (&mut raw as *mut RAWINPUT).cast(),
                        &mut len,
                        size_of::<RAWINPUTHEADER>() as u32,
                    ) != u32::MAX
                        && raw.header.dwType == RIM_TYPEKEYBOARD
                    {
                        let key = raw.data.keyboard;
                        let chords = CHORDS.lock().unwrap();
                        if chords.iter().any(|(_, keys, _)| keys.contains(&key.VKey)) {
                            let action = hit(
                                &chords,
                                key.VKey,
                                key.Flags & 1 != 0,
                                &mut held,
                                modifiers(),
                                input_blocked(&app),
                            );
                            drop(chords);
                            if let Some(i) = action {
                                fire(&app, i);
                            }
                        }
                    }
                }
                DispatchMessageW(&msg);
            }
        });
        rx.recv().unwrap_or(false)
    })
}

#[cfg(not(windows))]
fn watch_keys(_app: AppHandle) -> bool {
    false
}
/// Global keyboard and mouse state from Linux evdev. Reading /dev/input works
/// for native Wayland and X11 windows without grabbing or suppressing input.
#[cfg(not(windows))]
mod linux_input {
    use super::*;
    use std::sync::atomic::AtomicBool;
    static DOWN: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];
    static STARTED: OnceLock<()> = OnceLock::new();
    pub fn down(k: u16) -> bool {
        (k as usize) < DOWN.len() && DOWN[k as usize].load(Ordering::Relaxed)
    }
    fn set(vk: u16, on: bool) {
        if (vk as usize) < DOWN.len() {
            DOWN[vk as usize].store(on, Ordering::Relaxed);
        }
    }
    fn vk_from_code(code: u16) -> Option<u16> {
        Some(match code {
            1 => 0x1b,                                             // Esc
            2..=10 => 0x30 + (code - 1),                           // 1..9
            11 => 0x30,                                            // 0
            12 => 189, 13 => 187, 14 => 8, 15 => 9,
            16..=25 => b'Q' as u16 + (code - 16),                  // QWERTYUIOP
            26 => 219, 27 => 221, 28 => 13, 29 => 0x11,
            30..=38 => b'A' as u16 + (code - 30),                  // ASDFGHJKL
            39 => 186, 40 => 222, 41 => 192, 42 => 0x10, 43 => 220,
            44..=50 => b'Z' as u16 + (code - 44),                  // ZXCVBNM
            51 => 188, 52 => 190, 53 => 191, 54 => 0x10, 55 => 106,
            56 => 0x12, 57 => 32, 58 => 20,
            59..=68 => 112 + (code - 59),                          // F1..F10
            69 => 144, 70 => 145,
            71 => 103, 72 => 104, 73 => 105, 74 => 109, 75 => 106,
            76 => 107, 77 => 101, 78 => 102, 79 => 99, 80 => 98,
            81 => 97, 82 => 96, 83 => 110,
            87 => 122, 88 => 123,
            96 => 13, 97 => 0x11, 98 => 111, 99 => 44, 100 => 0x12,
            102 => 36, 103 => 38, 104 => 33, 105 => 37, 106 => 39,
            107 => 35, 108 => 40, 109 => 34, 110 => 45, 111 => 46,
            113 => 173, 114 => 174, 115 => 175, 119 => 19,
            125 => 91, 126 => 92, 127 => 93,
            163 => 176, 164 => 179, 165 => 177,
            183..=194 => 124 + (code - 183),                       // F13..F24
            _ => return None,
        })
    }
    fn mouse_button(code: u16) -> Option<u8> {
        Some(match code {
            272 => 2, // BTN_LEFT
            273 => 3, // BTN_RIGHT
            274 => 1, // BTN_MIDDLE
            275 => 4,
            276 => 5,
            _ => return None,
        })
    }
    pub fn ensure_started(app: &AppHandle) {
        let _ = STARTED.get_or_init(|| {
            let roots = [app.clone()];
            let _ = roots;
            let Ok(entries) = std::fs::read_dir("/dev/input") else {
                return;
            };
            for e in entries.flatten() {
                let name = e.file_name();
                if !name.to_string_lossy().starts_with("event") {
                    continue;
                }
                let path = e.path();
                let app = app.clone();
                thread::spawn(move || {
                    let Ok(mut file) = fs::File::open(&path) else { return };
                    let mut raw = [0u8; 24 * 16];
                    loop {
                        use std::io::Read;
                        let n = match file.read(&mut raw) {
                            Ok(0) => break,
                            Ok(n) => n,
                            Err(_) => break,
                        };
                        for ev in raw[..n].chunks_exact(24) {
                            let kind = u16::from_le_bytes([ev[16], ev[17]]);
                            let code = u16::from_le_bytes([ev[18], ev[19]]);
                            let value = i32::from_le_bytes([ev[20], ev[21], ev[22], ev[23]]);
                            match kind {
                                1 => {
                                    if let Some(b) = mouse_button(code) {
                                        if value == 1 {
                                            mouse_press(&app, b);
                                        }
                                        continue;
                                    }
                                    if let Some(vk) = vk_from_code(code) {
                                        set(vk, value != 0);
                                    }
                                }
                                2 if code == 8 && value != 0 => {
                                    // REL_WHEEL: positive is up.
                                    mouse_press(&app, if value > 0 { 6 } else { 7 });
                                }
                                _ => {}
                            }
                        }
                    }
                });
            }
        });
    }
    fn mouse_press(app: &AppHandle, button: u8) {
        let mods = modifiers();
        if PAUSED.load(Ordering::Relaxed) {
            if (4..=5).contains(&button) {
                let _ = app.emit("bind-side", (mods, button));
            }
            return;
        }
        let hit = MOUSE
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, b, keys, i)| {
                *b == button && allows(*i, *m, mods) && keys.iter().all(|k| down(*k))
            })
            .max_by_key(|(m, _, keys, _)| keys.len() * 8 + m.count_ones() as usize)
            .map(|t| t.3);
        if let Some(i) = hit {
            fire(app, i);
        }
    }
}

static LISTENER: OnceLock<thread::Thread> = OnceLock::new();
fn watch_chords(app: AppHandle) {
    LISTENER.get_or_init(|| {
        thread::spawn(move || {
            let mut held = [false; KEYS];
            let mut armed = false;
            loop {
                thread::sleep(Duration::from_millis(if armed { 9 } else { 40 }));
                let chords = CHORDS.lock().unwrap();
                if chords.is_empty()
                    || (RAW.get() == Some(&true) && chords.iter().all(|(_, k, _)| !k.is_empty()))
                {
                    drop(chords);
                    armed = false;
                    thread::park();
                    continue;
                }
                if input_blocked(&app) {
                    armed = false;
                    held = [false; KEYS];
                    continue;
                }
                for (m, keys, i) in chords.iter() {
                    if !keys.is_empty() && RAW.get() == Some(&true) {
                        continue;
                    }
                    // Read modifiers only on a candidate press, not on every idle tick.
                    let pressed = if keys.is_empty() {
                        *m == modifiers()
                    } else {
                        keys.iter().all(|k| down(*k))
                    };
                    if armed
                        && pressed
                        && !held[*i]
                        && (keys.is_empty() || allows(*i, *m, modifiers()))
                    {
                        fire(&app, *i)
                    }
                    held[*i] = pressed;
                }
                armed = true;
            }
        })
        .thread()
        .clone()
    });
}
static MOUSE: Mutex<Vec<(u8, u8, Vec<u16>, usize)>> = Mutex::new(Vec::new());
static PAUSED: AtomicBool = AtomicBool::new(false);
static HOOK_APP: OnceLock<AppHandle> = OnceLock::new();
#[cfg(windows)]
fn mouse_hook(app: &AppHandle) {
    if HOOK_APP.set(app.clone()).is_err() {
        return;
    }
    thread::spawn(|| unsafe {
        if SetWindowsHookExW(
            WH_MOUSE_LL,
            Some(on_mouse),
            GetModuleHandleW(std::ptr::null()),
            0,
        )
        .is_null()
        {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
    });
}
#[cfg(not(windows))]
fn mouse_hook(app: &AppHandle) {
    linux_input::ensure_started(app);
}
// Only consume side buttons during explicit rebinding in QUANT.
#[cfg(windows)]
thread_local! { static LAST_WHEEL: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) }; }
#[cfg(windows)]
unsafe extern "system" fn on_mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 && w as u32 != WM_MOUSEMOVE {
            if (*(l as *const MSLLHOOKSTRUCT)).flags & 1 != 0 {
                return CallNextHookEx(std::ptr::null_mut(), code, w, l);
            }
            let data = (*(l as *const MSLLHOOKSTRUCT)).mouseData >> 16;
            let button = match w as u32 {
                WM_MBUTTONDOWN => 1,
                WM_LBUTTONDOWN => 2,
                WM_RBUTTONDOWN => 3,
                WM_MOUSEWHEEL if data as i16 > 0 => 6,
                WM_MOUSEWHEEL => 7,
                WM_XBUTTONDOWN if data == 1 => 4,
                WM_XBUTTONDOWN => 5,
                _ => 0,
            };
            if button > 0 {
                let mods = modifiers();
                if PAUSED.load(Ordering::Relaxed) {
                    if (4..=5).contains(&button)
                        && owner(GetForegroundWindow() as usize) == std::process::id()
                    {
                        if let Some(app) = HOOK_APP.get() {
                            let _ = app.emit("bind-side", (mods, button));
                        }
                        return 1;
                    }
                    return CallNextHookEx(std::ptr::null_mut(), code, w, l);
                }
                let hit = MOUSE
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(m, b, keys, i)| {
                        *b == button && allows(*i, *m, mods) && keys.iter().all(|k| down(*k))
                    })
                    .max_by_key(|(m, _, keys, _)| keys.len() * 8 + m.count_ones() as usize)
                    .map(|t| t.3);
                if let (Some(i), Some(app)) = (hit, HOOK_APP.get()) {
                    let pt = (*(l as *const MSLLHOOKSTRUCT)).pt;
                    if !matches!(button, 2 | 3 | 6 | 7)
                        || owner(GetAncestor(WindowFromPoint(pt), GA_ROOT) as usize)
                            != std::process::id()
                    {
                        let repeat = button >= 6
                            && LAST_WHEEL.with(|last| {
                                last.replace(Some(Instant::now()))
                                    .is_some_and(|t| t.elapsed() < Duration::from_millis(220))
                            });
                        if !repeat {
                            fire(app, i)
                        }
                    }
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, w, l)
    }
}
#[cfg(windows)]
fn register(_app: &AppHandle, texts: &[String]) -> Result<()> {
    let manager = super::Keys;
    let _ = manager.unregister_all();
    for text in texts {
        if let Ok(Binding::Key(key)) = configured_binding(text, texts)
            && manager.register(key).is_err()
        {
            let _ = manager.unregister_all();
            return Err(format!("conflict:{text}"));
        }
    }
    Ok(())
}
#[cfg(not(windows))]
fn register(_app: &AppHandle, _texts: &[String]) -> Result<()> {
    // Linux shortcuts are matched by the evdev listener, including combinations
    // that cannot be registered with the X11-only global-hotkey backend.
    let _ = super::Keys.unregister_all();
    Ok(())
}
/// Release every shortcut while the user records a new one, so the old combination reaches the window.
pub fn keys_pause(app: AppHandle, pause: bool) -> Result<()> {
    PAUSED.store(pause, Ordering::Relaxed);
    if pause {
        mouse_hook(&app);
        let _ = super::Keys.unregister_all();
        Ok(())
    } else {
        let keys = app.hub.0.lock().unwrap().cfg.keys.clone();
        register(&app, &keys)
    }
}
#[cfg(windows)]
fn owner(handle: usize) -> u32 {
    let mut pid = 0;
    if handle != 0 {
        unsafe {
            GetWindowThreadProcessId(handle as _, &mut pid);
        }
    }
    pid
}
#[cfg(not(windows))]
fn owner(_handle: usize) -> u32 {
    0
}
// Changes that cannot be applied to a live encoder start a new replay
// segment. Never interrupt a manual recording or an in-progress clip.
fn restart_needed(old: &Options, cfg: &Options, recording: bool) -> bool {
    let mut live = old.clone();
    // Only the quality in use matters. The other one applies at the next switch.
    if recording {
        live.clip_fps = cfg.clip_fps;
        live.clip_height = cfg.clip_height;
        live.clip_bitrate = cfg.clip_bitrate;
        live.clip_preset.clone_from(&cfg.clip_preset);
    } else {
        live.fps = cfg.fps;
        live.height = cfg.height;
        live.bitrate = cfg.bitrate;
        live.preset.clone_from(&cfg.preset);
        live.full_color = cfg.full_color;
        live.constant_fps = cfg.constant_fps;
        live.limit_minutes = cfg.limit_minutes;
        live.hide = cfg.hide;
    }
    live.native_replay = cfg.native_replay;
    live.eco_replay = cfg.eco_replay;
    live.fullscreen_only = cfg.fullscreen_only;
    live.games_only = cfg.games_only;
    live.keys.clone_from(&cfg.keys);
    live.idle_fps = cfg.idle_fps;
    live.name_app = cfg.name_app;
    live.cue_volume = cfg.cue_volume;
    live.sounds = cfg.sounds;
    live.seconds = cfg.seconds;
    live.memory = cfg.memory;
    live.mic_volume = cfg.mic_volume;
    live.system_volume = cfg.system_volume;
    if (live.mic || live.system) && (cfg.mic || cfg.system) {
        live.mic = cfg.mic;
        live.system = cfg.system;
    }
    live != *cfg
}
pub fn capture_setup(app: AppHandle, cfg: Options) -> Result<()> {
    cfg.validate()?;
    let hub = &app.hub;
    {
        let s = hub.0.lock().unwrap();
        let restart = s.running && restart_needed(&s.cfg, &cfg, s.recording);
        if restart && (s.recording || s.stopping || s.clip || s.saving > 0) {
            return Err("running".into());
        }
    }
    let mut ids = Vec::new();
    let mut mouse = Vec::new();
    let mut chords = Vec::new();
    for (i, text) in cfg.keys.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        match configured_binding(text, &cfg.keys)? {
            Binding::Key(key) if ids.iter().any(|(id, _)| *id == key.id()) => {
                return Err("duplicate".into());
            }
            Binding::Key(key) => ids.push((key.id(), i)),
            Binding::Mouse(m, b, keys) => {
                if mouse
                    .iter()
                    .any(|(a, c, k, _)| *a == m && *c == b && k == &keys)
                {
                    return Err("duplicate".into());
                }
                mouse.push((m, b, keys, i));
            }
            Binding::Chord(m, keys) => {
                if chords.iter().any(|(a, k, _)| *a == m && k == &keys) {
                    return Err("duplicate".into());
                }
                chords.push((m, keys, i));
            }
        }
    }
    let owner_pid = owner(cfg.window);
    let old_keys = {
        let s = hub.0.lock().unwrap();
        if cfg.window != 0
            && (owner_pid == 0 || (s.cfg.window == cfg.window && owner_pid != s.owner_pid))
        {
            return Err("windowGone".into());
        }
        s.cfg.keys.clone()
    };
    PAUSED.store(false, Ordering::Relaxed);
    #[cfg(not(windows))]
    linux_input::ensure_started(&app);
    if let Err(e) = register(&app, &cfg.keys) {
        let _ = register(&app, &old_keys);
        return Err(e);
    }
    let mut s = hub.0.lock().unwrap();
    if s.running && restart_needed(&s.cfg, &cfg, s.recording) {
        if s.recording || s.stopping || s.clip || s.saving > 0 {
            drop(s);
            let _ = register(&app, &old_keys);
            return Err("running".into());
        }
        s.revision = s.revision.wrapping_add(1);
        s.ready = false;
    }
    if !mouse.is_empty() {
        mouse_hook(&app);
    }
    let raw = chords.iter().any(|(_, k, _)| !k.is_empty()) && watch_keys(app.clone());
    if !chords.is_empty() && (!raw || chords.iter().any(|(_, k, _)| k.is_empty())) {
        watch_chords(app.clone());
    }
    *CHORDS.lock().unwrap() = chords;
    if let Some(t) = LISTENER.get() {
        t.unpark();
    }
    *MOUSE.lock().unwrap() = mouse;
    s.hwnd = app.hwnd;
    s.updates = Some((app.tx.clone(), app.ctx.clone()));
    s.owner_pid = owner_pid;
    cues::volume(cfg.cue_volume);
    s.cfg = cfg;
    s.keys = ids;
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub struct Sources {
    pub audio: Vec<(String, String, bool)>,
    pub windows: Vec<(usize, String)>,
    pub monitors: Vec<String>,
}
#[cfg(not(windows))]
pub fn capture_sources() -> Sources {
    let monitors = super::monitors()
        .iter()
        .map(|r| format!("{} × {}", r.right - r.left, r.bottom - r.top))
        .collect();
    let mut windows: Vec<(usize, String)> = Vec::new();
    if let Ok(out) = std::process::Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        && out.status.success()
        && let Ok(list) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout)
    {
        for c in list {
            let mapped = c["mapped"].as_bool().unwrap_or(true);
            if !mapped {
                continue;
            }
            let addr = c["address"]
                .as_str()
                .and_then(|s| usize::from_str_radix(s.trim_start_matches("0x"), 16).ok())
                .unwrap_or(0);
            let title = c["title"].as_str().unwrap_or_default();
            let class = c["class"].as_str().unwrap_or_default();
            let label = if title.is_empty() { class } else { title };
            if addr != 0 && !label.is_empty() && !label.eq_ignore_ascii_case("quant") {
                windows.push((addr, label.to_owned()));
            }
        }
    }
    let audio = thread::spawn(super::sound::devices)
        .join()
        .unwrap_or_default();
    Sources {
        audio,
        windows,
        monitors,
    }
}
#[cfg(windows)]
pub fn capture_sources() -> Sources {
    let monitors = super::monitors()
        .iter()
        .map(|r| format!("{} × {}", r.right - r.left, r.bottom - r.top))
        .collect();
    let mut windows: Vec<(usize, String)> = Vec::new();
    unsafe extern "system" fn collect(hwnd: *mut std::ffi::c_void, ptr: isize) -> i32 {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == std::process::id()
                || IsWindowVisible(hwnd) == 0
                || GetWindowLongW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as i32 != 0
            {
                return 1;
            }
            let mut title = [0u16; 256];
            let n = GetWindowTextW(hwnd, title.as_mut_ptr(), 256);
            if n > 0 {
                let name = String::from_utf16_lossy(&title[..n as usize]);
                if name != "Program Manager" {
                    (*(ptr as *mut Vec<(usize, String)>)).push((hwnd as usize, name))
                }
            }
            1
        }
    }
    unsafe {
        EnumWindows(Some(collect), &mut windows as *mut _ as isize);
    }
    let audio = thread::spawn(super::sound::devices)
        .join()
        .unwrap_or_default();
    Sources {
        audio,
        windows,
        monitors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    fn probe(path: &Path) -> serde_json::Value {
        let p = quant::engine::hidden(Command::new(quant::engine::tool("ffprobe.exe")))
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration:stream=codec_name,codec_type,width,duration,r_frame_rate",
                "-of",
                "json",
            ])
            .arg(path)
            .output()
            .unwrap();
        serde_json::from_slice(&p.stdout).unwrap()
    }
    fn decodes(path: &Path) {
        let verify = quant::engine::hidden(Command::new(quant::engine::tool("ffmpeg.exe")))
            .args(["-v", "error", "-xerror", "-i"])
            .arg(path)
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        assert!(
            verify.status.success(),
            "{}",
            String::from_utf8_lossy(&verify.stderr)
        );
    }
    fn wait(h: &Hub, check: impl Fn(&Inner) -> bool) {
        let start = Instant::now();
        while !check(&h.0.lock().unwrap()) {
            if start.elapsed() > Duration::from_secs(10) {
                panic!("capture transition timed out");
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    /// Files in the output folder and its subfolders.
    fn files(dir: &Path) -> Vec<PathBuf> {
        let mut v: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|f| f.path())
            .flat_map(|p| {
                if p.is_dir() {
                    fs::read_dir(&p).unwrap().flatten().map(|f| f.path()).collect()
                } else {
                    vec![p]
                }
            })
            .collect();
        v.sort();
        v
    }
    #[test]
    #[ignore = "Uses the GPU video processor and the Media Foundation or NVENC encoders"]
    fn synth_record_and_clip() {
        for (enc, audio) in [("cpu", false), ("auto", true)] {
            let dir = tempfile::tempdir().unwrap();
            let h = Hub::default();
            h.0.lock().unwrap().cfg = Options {
                encoder: enc.into(),
                fps: 30,
                bitrate: 3,
                clip_fps: 30,
                clip_bitrate: 3,
                seconds: 5,
                system: audio,
                ..Default::default()
            };
            assert!(h.switch("replay", dir.path().to_owned()).unwrap());
            let worker = h.clone();
            let t = thread::spawn(move || {
                let r = cycle(&worker, &mut || Profile::Normal, || {}, 480);
                worker.finish();
                r
            });
            wait(&h, |s| s.native_buffer.is_some_and(|v| v.0 >= 5));
            h.switch("record", dir.path().to_owned()).unwrap();
            h.switch("clip", PathBuf::new()).unwrap();
            thread::sleep(Duration::from_millis(3200));
            h.switch("record", dir.path().to_owned()).unwrap();
            wait(&h, |s| s.saving == 0 && !s.clip);
            h.switch("replay", dir.path().to_owned()).unwrap();
            t.join().unwrap().unwrap();
            shutdown(&h);
            assert_eq!(h.view().error, "");
            let files = files(dir.path());
            assert_eq!(files.len(), 2, "{files:?}");
            for f in files {
                let v = probe(&f);
                println!("{enc} {v}");
                let name = f.file_name().unwrap().to_string_lossy().into_owned();
                assert!(
                    name.starts_with("QUANT ") && name.ends_with(".mp4"),
                    "{name}"
                );
                let seconds: f64 = v["format"]["duration"].as_str().unwrap().parse().unwrap();
                if name.contains("Clip") {
                    assert!((4.95..6.1).contains(&seconds), "{name} {seconds}");
                } else {
                    assert!((seconds - 3.2).abs() < 0.4, "{name} {seconds}");
                }
                assert_eq!(v["streams"][0]["codec_name"], "h264");
                assert_eq!(v["streams"][0]["width"], 480);
                assert_eq!(v["streams"][0]["r_frame_rate"], "30/1");
                if audio {
                    assert_eq!(v["streams"][1]["codec_name"], "aac");
                    let a: f64 = v["streams"][1]["duration"]
                        .as_str()
                        .unwrap()
                        .parse()
                        .unwrap();
                    let b: f64 = v["streams"][0]["duration"]
                        .as_str()
                        .unwrap()
                        .parse()
                        .unwrap();
                    assert!((a - b).abs() < 0.3, "{a} {b}");
                }
                decodes(&f);
            }
        }
    }
    #[test]
    fn desktop_access_returns_after_unlock() {
        let h = Hub::default();
        let mut calls = 0;
        supervise(&h, || {
            calls += 1;
            if calls == 1 {
                return Err("desktopDenied".into());
            }
            assert!(h.view().recovering);
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert!(supervise(&h, || Err("captureDenied".into())).is_err());
        h.0.lock().unwrap().cfg.window = 1;
        assert!(supervise(&h, || Err("desktopDenied".into())).is_err());
    }
    #[test]
    fn display_loss_restarts_and_stop_cancels() {
        let h = Hub::default();
        let dir = tempfile::tempdir().unwrap();
        h.switch("replay", dir.path().into()).unwrap();
        h.switch("record", dir.path().into()).unwrap();
        let mut calls = 0;
        supervise(&h, || {
            calls += 1;
            let mut s = h.0.lock().unwrap();
            match calls {
                1 => {
                    s.frames = 24;
                    s.ready = true;
                    Err("displayStalled".into())
                }
                2 => {
                    assert!(s.recovering && s.replay && s.recording && !s.ready);
                    assert!(s.since.is_some());
                    Err("Encoder 0x887a0004".into())
                }
                3 => {
                    s.stopping = true;
                    Err("displayStalled".into())
                }
                _ => panic!(),
            }
        })
        .unwrap();
        assert_eq!(calls, 3);
        h.finish();
        assert!(!h.view().recovering);
        assert!(supervise(&h, || Err("Encoder 0x80004005".into())).is_err());
    }
    #[test]
    #[ignore = "Uses the GPU video processor and the Windows software encoder"]
    fn display_change_splits_playable_recordings() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hub::default();
        let cfg = Options {
            encoder: "cpu".into(),
            fps: 30,
            bitrate: 2,
            system: true,
            ..Default::default()
        };
        h.0.lock().unwrap().cfg = cfg.clone();
        h.switch("record", dir.path().into()).unwrap();
        h.switch("replay", dir.path().into()).unwrap();
        let mut widths = [320, 640].into_iter();
        supervise(&h, || {
            let width = widths.next().unwrap();
            let start = Instant::now();
            native::run(&h, &cfg, width, || {
                start.elapsed() > Duration::from_millis(1500)
            })?;
            assert!(!h.view().recovering);
            if width == 320 {
                Err("displayStalled".into())
            } else {
                Ok(())
            }
        })
        .unwrap();
        h.finish();
        shutdown(&h);
        assert!(h.view().error.is_empty(), "{}", h.view().error);
        let mut sizes = Vec::new();
        for f in files(dir.path()) {
            let v = probe(&f);
            assert_eq!(v["streams"][1]["codec_type"], "audio");
            sizes.push(v["streams"][0]["width"].as_u64().unwrap());
            decodes(&f);
        }
        sizes.sort();
        assert_eq!(sizes, vec![320, 640]);
    }
    #[test]
    fn recording_limit_leaves_replay_running() {
        let h = Hub::default();
        let d = tempfile::tempdir().unwrap();
        h.0.lock().unwrap().cfg.limit_minutes = 5;
        h.switch("replay", d.path().into()).unwrap();
        h.switch("record", d.path().into()).unwrap();
        assert!(!h.expire(Instant::now()));
        assert!(h.expire(Instant::now() + Duration::from_secs(301)));
        assert!(h.view().replay && !h.view().recording && !h.view().stopping);
        h.switch("replay", d.path().into()).unwrap();
        h.finish();
        h.switch("record", d.path().into()).unwrap();
        assert!(h.expire(Instant::now() + Duration::from_secs(301)));
        assert!(h.view().stopping);
    }
    #[test]
    fn retiring_frames_do_not_leak_into_new_clip() {
        let h = Hub::default();
        h.ready_for_preview();
        {
            let mut s = h.0.lock().unwrap();
            s.revision += 1;
            s.ready = false;
        }
        assert_eq!(h.switch("clip", PathBuf::new()).unwrap_err(), "warming");
        assert!(!h.view().ready);
    }
    #[test]
    fn change_replay_settings_without_manual_stop() {
        let h = Hub::default();
        h.ready_for_preview();
        let d = tempfile::tempdir().unwrap();
        h.change_folder(d.path()).unwrap();
        assert_eq!(h.0.lock().unwrap().folder, d.path());
        assert!(h.view().replay);
        h.switch("clip", d.path().into()).unwrap();
        assert!(h.change_folder(d.path()).is_err());
        let a = Options::default();
        let mut b = a.clone();
        b.seconds = 120;
        b.keys[2] = "Semicolon".into();
        assert!(!restart_needed(&a, &b, false));
        b.monitor += 1;
        assert!(restart_needed(&a, &b, false));
        b = a.clone();
        b.output_device = "changed".into();
        assert!(restart_needed(&a, &b, false));
        b = a.clone();
        b.bitrate = 50;
        assert!(!restart_needed(&a, &b, false));
        assert!(restart_needed(&a, &b, true));
        b = a.clone();
        b.clip_fps = 30;
        assert!(restart_needed(&a, &b, false));
        assert!(!restart_needed(&a, &b, true));
    }
    #[test]
    fn replay_releases_encoder_and_uses_updated_record_settings() {
        let mut cfg = Options {
            height: 1080,
            bitrate: 12,
            ..Default::default()
        };
        let active = effective(cfg.clone(), Profile::Normal);
        assert!(change_profile(&active, &cfg, Profile::Idle));
        assert!(!change_profile(&active, &cfg, Profile::Record));
        cfg.full_color = true;
        assert!(!change_profile(&active, &cfg, Profile::Record));
        cfg.preset = "quality".into();
        assert!(!restart_needed(&active, &cfg, false));
        assert!(change_profile(&active, &cfg, Profile::Record));
        assert!(change_profile(&active, &cfg, Profile::Eco));
    }

    #[test]
    fn capture_settings_upgrade() {
        let mut cfg: Options = serde_json::from_str(r#"{"hide":true}"#).unwrap();
        assert!(cfg.hide && cfg.exclude_quant && !cfg.constant_fps);
        let mut light: Options = serde_json::from_str(
            r#"{"preset":"fast","fullColor":true,"height":720,"fps":30}"#,
        )
        .unwrap();
        assert!(!effective(light.clone(), Profile::Record).full_color);
        light.normalize_color();
        assert!(!light.full_color);
        assert_eq!((light.height, light.fps), (720, 30));
        let old_profile = Options {
            full_color: true,
            constant_fps: true,
            height: 1440,
            fps: 60,
            ..Default::default()
        };
        let balanced = effective(old_profile, Profile::Record);
        assert!(!balanced.full_color && balanced.constant_fps);
        assert_eq!((balanced.height, balanced.fps), (1440, 60));
        let old = cfg.clone();
        cfg.constant_fps = true;
        assert!(!restart_needed(&old, &cfg, false));
        assert!(restart_needed(&old, &cfg, true));
        cfg.exclude_quant = false;
        assert!(restart_needed(&old, &cfg, false));
        let saved = serde_json::to_string(&cfg).unwrap();
        assert_eq!(cfg, serde_json::from_str(&saved).unwrap());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Requires Windows desktop composition and capture exclusion"]
    fn exclusion_restored_on_error() {
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                windows_sys::w!("STATIC"),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            assert!(!hwnd.is_null());
            let affinity = || {
                let mut value = 0;
                assert_ne!(GetWindowDisplayAffinity(hwnd, &mut value), 0);
                value
            };
            let mut cfg = Options::default();
            let fail = || -> Result<()> {
                let _guard = ExcludedWindow::apply(hwnd as isize, &cfg)?;
                assert_eq!(affinity(), WDA_EXCLUDEFROMCAPTURE);
                Err("encoder failed".into())
            };
            assert_eq!(fail().unwrap_err(), "encoder failed");
            assert_eq!(affinity(), WDA_NONE);
            cfg.window = 1;
            assert!(ExcludedWindow::apply(hwnd as isize, &cfg).unwrap().is_none());
            cfg.window = 0;
            cfg.exclude_quant = false;
            assert!(ExcludedWindow::apply(hwnd as isize, &cfg).unwrap().is_none());
            DestroyWindow(hwnd);
        }
    }

    #[test]
    fn replay_power_profiles() {
        let mut cfg = Options::default();
        assert_eq!(profile(&cfg, false, false, true), Profile::Eco);
        let eco = effective(cfg.clone(), Profile::Eco);
        assert_eq!((eco.fps, eco.bitrate), (15, 5));
        assert_eq!(eco.preset, "fast");
        cfg.fullscreen_only = true;
        assert_eq!(profile(&cfg, false, false, true), Profile::Idle);
        assert_eq!(profile(&cfg, false, true, true), Profile::Eco);
        assert_eq!(profile(&cfg, true, false, true), Profile::Record);
        cfg.full_color = true;
        cfg.preset = "quality".into();
        assert_eq!(effective(cfg.clone(), Profile::Record), cfg);
        let clip = effective(cfg.clone(), Profile::Normal);
        assert_eq!((clip.fps, clip.height, clip.bitrate), (60, 1080, 12));
        // 4:4:4 is for recordings only, replay stays light.
        assert!(!clip.full_color);
        assert_eq!(clip.preset, "balanced");
        cfg.eco_replay = false;
        assert_eq!(profile(&cfg, false, true, true), Profile::Normal);
        assert!(covers([-1920, 0, 0, 1080], [-1920, 0, 0, 1080]));
        assert!(!covers([0, 0, 1920, 1040], [0, 0, 1920, 1080]));
        cfg.clip_fps = 10;
        cfg.clip_bitrate = 2;
        let low = effective(cfg, Profile::Eco);
        assert_eq!((low.fps, low.bitrate), (10, 2));
        let games = Options {
            games_only: true,
            ..Default::default()
        };
        assert_eq!(profile(&games, false, true, false), Profile::Idle);
        assert_eq!(profile(&games, false, false, true), Profile::Eco);
        assert_eq!(profile(&games, true, false, false), Profile::Record);
        let names = ["cs2.exe".to_owned(), "robloxstudiobeta.exe".to_owned()].into();
        for (path, game) in [
            (r"c:\games\cs2\cs2.exe", true),
            (
                r"c:\program files (x86)\steam\steamapps\common\rematch\client.exe",
                true,
            ),
            (
                r"c:\users\a\appdata\local\roblox\versions\v-2\robloxplayerbeta.exe",
                true,
            ),
            (
                r"c:\users\a\appdata\local\roblox\versions\v-2\robloxstudiobeta.exe",
                false,
            ),
            (r"c:\riot games\riot client\riotclientservices.exe", false),
            (r"c:\windows\explorer.exe", false),
        ] {
            assert_eq!(game_path(path, &names), game, "{path}");
        }
        Games::default().running();
    }
    #[test]
    #[ignore = "Uses the GPU video processor and the Windows software encoder"]
    fn eco_clip_and_manual_recording_switch() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hub::default();
        {
            let mut s = h.0.lock().unwrap();
            s.cfg.encoder = "cpu".into();
            s.cfg.clip_fps = 12;
            s.cfg.fullscreen_only = true;
        }
        h.switch("replay", dir.path().into()).unwrap();
        let worker = h.clone();
        let fg = Arc::new(AtomicBool::new(false));
        let full = fg.clone();
        let thread = thread::spawn(move || {
            let result = cycle(
                &worker,
                &mut || {
                    let s = worker.0.lock().unwrap();
                    profile(&s.cfg, s.recording, full.load(Ordering::Relaxed), true)
                },
                || {},
                480,
            );
            worker.finish();
            result
        });
        let buffered = |s: &Inner| s.native_buffer.is_some_and(|v| v.0 >= 2);
        wait(&h, |s| s.sleeping);
        assert!(h.switch("clip", PathBuf::new()).is_err());
        fg.store(true, Ordering::Relaxed);
        wait(&h, |s| s.reduced && buffered(s));
        h.switch("clip", PathBuf::new()).unwrap();
        wait(&h, |s| s.saved.is_some() && s.saving == 0);
        let first_clip = h.0.lock().unwrap().saved.take().unwrap();
        // Non-eco replay and Idle have identical video settings. Leaving
        // fullscreen must still release the device and throw out old frames.
        h.0.lock().unwrap().cfg.eco_replay = false;
        wait(&h, |s| s.ready && s.native_buffer.is_some());
        fg.store(false, Ordering::Relaxed);
        wait(&h, |s| s.sleeping && s.native_buffer.is_none());
        assert_eq!(h.switch("clip", PathBuf::new()).unwrap_err(), "asleep");
        // Increase the configured rate without manually pausing replay.
        // Eco must now use 15 fps, and manual recording the full 30 fps.
        {
            let mut s = h.0.lock().unwrap();
            s.revision += 1;
            s.cfg.fps = 30;
            s.cfg.clip_fps = 30;
            s.cfg.eco_replay = true;
            s.ready = false;
        }
        fg.store(true, Ordering::Relaxed);
        wait(&h, |s| {
            s.revision == s.active_revision && s.reduced && s.ready && buffered(s)
        });
        h.switch("clip", PathBuf::new()).unwrap();
        wait(&h, |s| s.saved.is_some() && s.saving == 0);
        h.switch("record", dir.path().into()).unwrap();
        fg.store(false, Ordering::Relaxed);
        wait(&h, |s| !s.reduced && !s.pending_start && s.frames >= 65);
        h.switch("record", PathBuf::new()).unwrap();
        wait(&h, |s| s.sleeping && s.saving == 0);
        h.switch("replay", PathBuf::new()).unwrap();
        thread.join().unwrap().unwrap();
        let files = files(dir.path());
        assert_eq!(files.len(), 3, "{files:?}");
        for f in files {
            let json = probe(&f);
            println!("{json}");
            assert_eq!(
                json["streams"][0]["r_frame_rate"],
                if f == first_clip {
                    "12/1"
                } else if f.file_name().unwrap().to_string_lossy().contains("Clip") {
                    "15/1"
                } else {
                    "30/1"
                }
            );
            assert_eq!(json["streams"][1]["codec_type"], "audio");
            decodes(&f);
        }
    }
    #[test]
    fn custom_values_and_encoders() {
        let ok = Options {
            fps: 75,
            seconds: 600,
            memory: 2048,
            ..Default::default()
        };
        ok.validate().unwrap();
        for bad in [
            Options {
                fps: 5,
                ..Default::default()
            },
            Options {
                seconds: 601,
                ..Default::default()
            },
            Options {
                memory: 8192,
                ..Default::default()
            },
        ] {
            assert!(bad.validate().is_err());
        }
        for (enc, codec) in [
            ("auto", 0),
            ("nvenc", 1),
            ("hevc", 2),
            ("amf", 3),
            ("qsv", 3),
            ("cpu", 4),
        ] {
            assert_eq!(native::codec_id(enc), codec);
        }
    }
    #[test]
    fn game_shortcuts() {
        #[cfg(windows)]
        let keys = vec!["Ctrl+Alt+F9".into(), "Ctrl+F10".into(), "F10".into()];
        #[cfg(not(windows))]
        let keys = vec![
            "Ctrl+Alt+Shift+F9".into(),
            "Ctrl+F10".into(),
            "F10".into(),
        ];
        assert_eq!(
            configured_binding("F10", &keys).unwrap(),
            Binding::Chord(0, vec![121])
        );
        assert_eq!(
            configured_binding("Ctrl+F10", &keys).unwrap(),
            Binding::Chord(1, vec![121])
        );
        #[cfg(windows)]
        assert!(matches!(
            configured_binding("Ctrl+Alt+F9", &keys).unwrap(),
            Binding::Key(_)
        ));
        #[cfg(not(windows))]
        assert_eq!(
            configured_binding("Ctrl+Alt+Shift+F9", &keys).unwrap(),
            Binding::Chord(7, vec![120])
        );

        let mut held = [false; KEYS];
        let keys = vec![(0, vec![186], 2), (1, vec![186], 0)];
        assert_eq!(hit(&keys, 186, false, &mut held, 4, false), Some(2));
        assert_eq!(hit(&keys, 186, false, &mut held, 4, false), None);
        hit(&keys, 186, true, &mut held, 0, false);
        assert_eq!(hit(&keys, 186, false, &mut held, 1, false), Some(0));
        hit(&keys, 186, true, &mut held, 1, false);
        assert_eq!(hit(&keys, 186, false, &mut held, 0, true), None);
        assert!(allows(2, 0, 5) && !allows(1, 0, 4) && !allows(2, 1, 0));
    }
    #[test]
    fn keyboard_and_mouse_bindings() {
        assert_eq!(
            binding("Ctrl+Mouse4").unwrap(),
            Binding::Mouse(1, 4, vec![])
        );
        assert_eq!(binding("Mouse5").unwrap(), Binding::Mouse(0, 5, vec![]));
        assert_eq!(
            binding("Alt+Shift+MouseMiddle").unwrap(),
            Binding::Mouse(6, 1, vec![])
        );
        #[cfg(windows)]
        {
            assert!(matches!(binding("Ctrl+Alt+F9").unwrap(), Binding::Key(_)));
            assert!(matches!(binding("F7").unwrap(), Binding::Key(_)));
        }
        #[cfg(not(windows))]
        {
            assert!(binding("Ctrl+Alt+F9").is_err());
            assert_eq!(
                binding("Ctrl+Alt+Shift+F9").unwrap(),
                Binding::Chord(7, vec![120])
            );
            assert_eq!(binding("F7").unwrap(), Binding::Chord(0, vec![118]));
        }
        assert!(matches!(
            binding("Ctrl+Shift+K").unwrap(),
            Binding::Chord(5, _)
        ));
        assert_eq!(binding("E").unwrap(), Binding::Chord(0, vec![69]));
        assert_eq!(binding("E+Q").unwrap(), binding("Q+E").unwrap());
        assert_eq!(
            binding("Shift+E+MouseRight").unwrap(),
            Binding::Mouse(4, 3, vec![69])
        );
        assert_eq!(binding("WheelUp").unwrap(), Binding::Mouse(0, 6, vec![]));
        for key in [
            "Delete",
            "Backspace",
            "Escape",
            "Ctrl",
            "Win+Numpad7",
            "VK179:MediaPlayPause",
            "MouseLeft",
        ] {
            binding(key).unwrap();
        }
        assert!(binding("Ctrl+Mouse9").is_err());
    }
    #[cfg(not(windows))]
    #[test]
    fn flatpak_desktop_process_is_not_a_game() {
        let names: std::collections::HashSet<String> =
            ["steam", "multitode", "tetr.io"].into_iter().map(String::from).collect();
        // VS Code is a Flatpak app; its cwd/cmdline under ~/.var/app must not count as a game.
        assert!(!game_path(
            "/home/x/.var/app/com.visualstudio.code/data/vscode",
            &names
        ));
        assert!(!game_path("kitty", &names));
        // Steam libraries and known desktop entries are games.
        assert!(game_path(
            "/home/x/.local/share/Steam/steamapps/common/Game/game.exe",
            &names
        ));
        assert!(game_path("multitode", &names));
        assert!(window_is_game(0, "steam_app_322170", &names));
        assert!(!window_is_game(0, "com.visualstudio.code", &names));
    }
    #[test]
    fn linux_defaults_avoid_vt_switch_shortcuts() {
        let cfg = Options::default();
        #[cfg(not(windows))]
        {
            assert_eq!(cfg.keys[0], "Ctrl+Alt+Shift+F9");
            assert_eq!(cfg.keys[1], "Ctrl+Alt+Shift+F8");
            assert_eq!(cfg.keys[2], "Ctrl+Alt+Shift+F10");
            // Ctrl+Alt+F10 is a virtual terminal switch in the kernel.
            assert!(binding("Ctrl+Alt+F10").is_err());
            assert!(matches!(binding("Ctrl+Alt+Shift+F10").unwrap(), Binding::Chord(7, _)));
            let old = [
                "Ctrl+Alt+F9".into(),
                "Ctrl+Alt+F8".into(),
                "Ctrl+Alt+F10".into(),
                String::new(),
                String::new(),
            ];
            assert_eq!(
                migrate_linux_keys(old),
                [
                    "Ctrl+Alt+Shift+F9".into(),
                    "Ctrl+Alt+Shift+F8".into(),
                    "Ctrl+Alt+Shift+F10".into(),
                    String::new(),
                    String::new(),
                ]
            );
        }
        for key in cfg.keys.iter().filter(|k| !k.is_empty()) {
            binding(key).unwrap();
        }
    }
    #[test]
    fn validate_options() {
        let mut cfg = Options::default();
        cfg.validate().unwrap();
        for key in cfg.keys.iter().filter(|k| !k.is_empty()) {
            binding(key).unwrap();
        }
        cfg.fps = 0;
        assert!(cfg.validate().is_err());
    }
}

//! Stream Dock (OpenDeck) button assistant. Edits OpenDeck profile JSON files
//! and restarts OpenDeck so the device picks up the new assignments.
use super::extra_ui::{self, action_cell, choose, font, green, place, primary};
use super::{MUTED, RED, TEXT, tr};
use eframe::egui::{
    ColorImage, Image, Margin, Rect, RichText, TextEdit, TextureHandle, TextureOptions, Ui, vec2,
};
use image::imageops::FilterType;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::result::Result;
use std::time::{Duration, Instant};

const STARTER: &str = "com.amansprojects.starterpack.sdPlugin";
const RUN_UUID: &str = "com.amansprojects.starterpack.runcommand";
const URL_UUID: &str = "com.amansprojects.starterpack.openurl";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Key(usize),
    Encoder(usize),
}
impl Default for Target {
    fn default() -> Self {
        Target::Key(0)
    }
}
impl Target {
    fn index(self) -> usize {
        match self {
            Self::Key(i) | Self::Encoder(i) => i,
        }
    }
    fn array(self) -> &'static str {
        match self {
            Self::Key(_) => "keys",
            Self::Encoder(_) => "sliders",
        }
    }
    fn is_encoder(self) -> bool {
        matches!(self, Self::Encoder(_))
    }
    fn context(self) -> String {
        match self {
            Self::Key(i) => format!("Keypad.{i}.0"),
            Self::Encoder(i) => format!("Encoder.{i}.0"),
        }
    }
}

#[derive(Clone)]
struct ProfileRef {
    device: String,
    profile: String,
    path: PathBuf,
    selected: bool,
}

#[derive(Default)]
pub struct Panel {
    profiles: Vec<ProfileRef>,
    loaded: bool,
    index: usize,
    data: Value,
    selected: Target,
    kind: String,
    command: String,
    rotate: String,
    clockwise: String,
    anticlockwise: String,
    label: String,
    slot_loaded: Option<Target>,
    feedback: String,
    error: String,
    image_changed: bool,
    image_remove: bool,
    image_name: String,
    chosen: Option<image::RgbaImage>,
    preview_img: Option<image::RgbaImage>,
    preview_tex: Option<TextureHandle>,
    preview_dirty: bool,
    preview_version: u64,
    image_rx: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
}

fn opendeck_dir() -> PathBuf {
    if let Some(base) = std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(base).join("opendeck")
    } else {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".config")
            .join("opendeck")
    }
}

fn find_profiles() -> Vec<ProfileRef> {
    let root = opendeck_dir().join("profiles");
    let mut out = Vec::new();
    let Ok(devices) = std::fs::read_dir(&root) else {
        return out;
    };
    for d in devices.flatten() {
        if !d.path().is_dir() {
            continue;
        }
        let device = d.file_name().to_string_lossy().into_owned();
        let selected_profile = std::fs::read_to_string(root.join(format!("{device}.json")))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["selected_profile"].as_str().map(String::from))
            .unwrap_or_default();
        let Ok(files) = std::fs::read_dir(d.path()) else {
            continue;
        };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json")
                || p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".quant.tmp") || n.ends_with(".bak"))
            {
                continue;
            }
            let profile = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_owned();
            out.push(ProfileRef {
                selected: profile == selected_profile,
                device: device.clone(),
                profile,
                path: p,
            });
        }
    }
    out.sort_by(|a, b| {
        (!a.selected, &a.device, &a.profile).cmp(&(!b.selected, &b.device, &b.profile))
    });
    out
}

fn quant_exe() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "QUANT".into())
}

fn preset_command(kind: &str) -> Option<(String, &'static str)> {
    let action = match kind {
        "clip" => "clip",
        "record" => "record",
        "replay" => "replay",
        "screenshot" => "screenshot",
        _ => return None,
    };
    Some((
        format!("\"{}\" --trigger {action}", quant_exe()),
        match kind {
            "clip" => "Clip",
            "record" => "REC",
            "replay" => "Replay",
            _ => "Shot",
        },
    ))
}

fn state_json(icon: &str, label: &str) -> Value {
    json!({
        "alignment": "middle",
        "background_colour": "#000000",
        "colour": "#FFFFFF",
        "family": "Liberation Sans",
        "image": icon,
        "image_override": null,
        "image_scale": 100,
        "name": "",
        "show": true,
        "size": 16,
        "stroke_colour": "#000000",
        "stroke_size": 3,
        "style": "Regular",
        "text": "",
        "text_override": if label.is_empty() { Value::Null } else { Value::String(label.to_owned()) },
        "underline": false
    })
}

fn action_json(url: bool, state: &Value) -> Value {
    let (uuid, name, tooltip, icon, pi) = if url {
        (
            URL_UUID,
            "Open URL",
            "Open a URL",
            format!("plugins/{STARTER}/icons/openUrl.png"),
            format!("plugins/{STARTER}/propertyInspector/openUrl.html"),
        )
    } else {
        (
            RUN_UUID,
            "Run Command",
            "Run a command",
            format!("plugins/{STARTER}/icons/runCommand.png"),
            format!("plugins/{STARTER}/propertyInspector/runCommand.html"),
        )
    };
    json!({
        "controllers": ["Keypad", "Encoder"],
        "disable_automatic_states": false,
        "encoder": null,
        "icon": icon,
        "name": name,
        "plugin": STARTER,
        "property_inspector": pi,
        "states": [state.clone()],
        "supported_in_multi_actions": true,
        "tooltip": tooltip,
        "uuid": uuid,
        "visible_in_action_list": true
    })
}

struct Draft<'a> {
    target: Target,
    kind: &'a str,
    command: &'a str,
    rotate: &'a str,
    clockwise: &'a str,
    anticlockwise: &'a str,
    label: &'a str,
}

fn make_instance(d: &Draft) -> Result<Option<Value>, String> {
    let (is_url, cmd, default_label) = match d.kind {
        "clear" => return Ok(None),
        "run" => (false, d.command.trim().to_owned(), ""),
        "url" => (true, d.command.trim().to_owned(), ""),
        other => {
            let Some((cmd, label)) = preset_command(other) else {
                return Err("unknown".into());
            };
            (false, cmd, label)
        }
    };
    if cmd.is_empty() {
        return Err("empty".into());
    }
    if is_url && !(cmd.starts_with("http://") || cmd.starts_with("https://")) {
        return Err("url".into());
    }
    let label = if d.label.trim().is_empty() {
        default_label.to_owned()
    } else {
        d.label.trim().to_owned()
    };
    let icon = if is_url {
        format!("plugins/{STARTER}/icons/openUrl.png")
    } else {
        format!("plugins/{STARTER}/icons/runCommand.png")
    };
    let state = state_json(&icon, &label);
    let action = action_json(is_url, &state);
    let settings = if is_url {
        json!({
            "anticlockwise": d.anticlockwise.trim(),
            "clockwise": d.clockwise.trim(),
            "down": cmd,
            "up": ""
        })
    } else {
        json!({
            "down": cmd,
            "file": "",
            "rotate": d.rotate.trim(),
            "show": false,
            "up": ""
        })
    };
    Ok(Some(json!({
        "action": action,
        "children": null,
        "context": d.target.context(),
        "current_state": 0,
        "settings": settings,
        "states": [state]
    })))
}

fn opendeck_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return pids;
    };
    for e in entries.flatten() {
        let Some(name) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else {
            continue;
        };
        // Skip zombies left behind while a previous instance exits.
        let zombie = stat
            .rfind(')')
            .and_then(|i| stat[i + 1..].trim_start().chars().next())
            .is_some_and(|state| state == 'Z');
        if zombie {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(e.path().join("comm"))
            && comm.trim() == "opendeck"
        {
            pids.push(name);
        }
    }
    pids
}

fn stop_opendeck() -> Option<PathBuf> {
    let pids = opendeck_pids();
    if pids.is_empty() {
        return None;
    }
    let exe = pids
        .iter()
        .find_map(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok());
    for pid in &pids {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) && !opendeck_pids().is_empty() {
        std::thread::sleep(Duration::from_millis(40));
    }
    for pid in opendeck_pids() {
        let _ = Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    // Let the plugin children notice their socket closed.
    std::thread::sleep(Duration::from_millis(180));
    Some(exe.unwrap_or_else(|| PathBuf::from("opendeck")))
}

fn start_opendeck(exe: &Path) -> Result<(), String> {
    let mut cmd = if Path::new("/usr/bin/setsid").is_file() {
        let mut c = Command::new("/usr/bin/setsid");
        // -f detaches OpenDeck completely, so QUANT does not collect zombies
        // each time the profile is applied. --hide keeps it in the background.
        c.arg("-f").arg(exe).arg("--hide");
        c
    } else {
        let mut c = Command::new(exe);
        c.arg("--hide");
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn apply_profile(path: &Path, data: &Value) -> Result<bool, String> {
    let was_running = !opendeck_pids().is_empty();
    let exe = if was_running {
        stop_opendeck()
    } else {
        None
    };
    let result = (|| -> Result<(), String> {
        if path.is_file() {
            let backup = path.with_extension("json.quant.bak");
            let _ = std::fs::copy(path, backup);
        }
        let tmp = path.with_extension("json.quant.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    })();
    if let Some(exe) = exe {
        let _ = start_opendeck(&exe);
    }
    result.map(|_| was_running)
}

fn square_image(img: image::DynamicImage) -> image::RgbaImage {
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    let side = w.min(h).max(1);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let cropped = image::imageops::crop_imm(&rgba, x, y, side, side).to_image();
    if side == 288 {
        cropped
    } else {
        image::imageops::resize(&cropped, 288, 288, FilterType::Lanczos3)
    }
}

fn slot_title(data: &Value, target: Target, en: bool) -> String {
    let idx = target.index();
    let prefix = if target.is_encoder() { "K" } else { "" };
    let Some(inst) = data.get(target.array()).and_then(|k| k.get(idx)) else {
        return format!("{prefix}{} · {}", idx + 1, tr(en, "volné", "empty"));
    };
    if inst.is_null() {
        return format!("{prefix}{} · {}", idx + 1, tr(en, "volné", "empty"));
    }
    let action = inst["action"]["name"].as_str().unwrap_or("?");
    let label = inst["states"][0]["text_override"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(action);
    let short: String = label.chars().take(11).collect();
    if target.is_encoder() {
        format!("K{} · {short}", idx + 1)
    } else {
        format!("{} · {short}", idx + 1)
    }
}

impl Panel {
    fn reload(&mut self) {
        self.profiles = find_profiles();
        self.loaded = true;
        self.index = 0;
        self.selected = Target::Key(0);
        self.slot_loaded = None;
        self.feedback.clear();
        self.error.clear();
        if !self.profiles.is_empty() {
            self.load_file();
        }
    }

    fn load_file(&mut self) {
        let Some(p) = self.profiles.get(self.index) else {
            self.data = Value::Null;
            return;
        };
        self.data = std::fs::read(&p.path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .unwrap_or_else(|| json!({"infobars": [], "keys": [], "sliders": []}));
        for field in ["keys", "sliders"] {
            if !self.data[field].is_array() {
                self.data[field] = json!([]);
            }
        }
        let keys_len = self.data["keys"].as_array().map_or(0, |a| a.len());
        self.selected = if keys_len > 0 {
            Target::Key(self.selected.index().min(keys_len - 1))
        } else {
            Target::Key(0)
        };
        self.slot_loaded = None;
        self.feedback.clear();
        self.error.clear();
        self.image_changed = false;
        self.image_remove = false;
        self.chosen = None;
        self.load_slot();
    }

    fn image_dir(&self, target: Target) -> Option<PathBuf> {
        let p = self.profiles.get(self.index)?;
        Some(
            opendeck_dir()
                .join("images")
                .join(&p.device)
                .join(&p.profile)
                .join(target.context()),
        )
    }

    fn reset_image(&mut self) {
        self.image_changed = false;
        self.image_remove = false;
        self.chosen = None;
        self.image_rx = None;
        self.image_name.clear();
        self.preview_img = None;
        self.preview_tex = None;
        self.preview_version = self.preview_version.wrapping_add(1);
        self.preview_dirty = true;
    }

    fn adopt_image(&mut self, path: PathBuf, en: bool) {
        match image::open(&path) {
            Ok(img) => {
                let square = square_image(img);
                self.image_name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.chosen = Some(square.clone());
                self.preview_img = Some(square);
                self.image_changed = true;
                self.image_remove = false;
                self.bump_preview();
                self.error.clear();
            }
            Err(e) => {
                self.error = format!(
                    "{}: {e}",
                    tr(en, "Obrázek se nepodařilo načíst", "Could not read the image")
                );
            }
        }
    }

    fn bump_preview(&mut self) {
        self.preview_version = self.preview_version.wrapping_add(1);
        self.preview_dirty = true;
    }

    fn slot(&self, target: Target) -> Value {
        self.data
            .get(target.array())
            .and_then(|k| k.get(target.index()))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn load_slot(&mut self) {
        self.slot_loaded = Some(self.selected);
        self.error.clear();
        self.rotate.clear();
        self.clockwise.clear();
        self.anticlockwise.clear();
        self.reset_image();
        let inst = self.slot(self.selected);
        if inst.is_null() {
            self.kind = "run".into();
            self.command.clear();
            self.label.clear();
            return;
        }
        if let Some(ov) = inst["states"][0]["image_override"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            let path = if ov.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                self.image_dir(self.selected).map(|d| d.join(ov))
            } else {
                Some(opendeck_dir().join(ov))
            };
            if let Some(path) = path
                && let Ok(img) = image::open(&path)
            {
                self.preview_img = Some(img.into_rgba8());
                self.image_name = ov.to_owned();
                self.bump_preview();
            }
        }
        let uuid = inst["action"]["uuid"].as_str().unwrap_or_default();
        self.label = inst["states"][0]["text_override"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let down = inst["settings"]["down"].as_str().unwrap_or_default().to_owned();
        if uuid == RUN_UUID {
            self.command = down.clone();
            self.rotate = inst["settings"]["rotate"].as_str().unwrap_or_default().to_owned();
            self.kind = "run".into();
            for kind in ["clip", "record", "replay", "screenshot"] {
                if let Some((cmd, _)) = preset_command(kind)
                    && cmd == down
                {
                    self.kind = kind.into();
                    break;
                }
            }
        } else if uuid == URL_UUID {
            self.kind = "url".into();
            self.command = down;
            self.clockwise = inst["settings"]["clockwise"].as_str().unwrap_or_default().to_owned();
            self.anticlockwise = inst["settings"]["anticlockwise"].as_str().unwrap_or_default().to_owned();
        } else {
            self.kind = "keep".into();
            self.command.clear();
        }
    }

    fn save_slot(&mut self, en: bool, clear: bool) {
        if self.profiles.is_empty() {
            return;
        }
        if self.kind == "keep" && !clear {
            self.error = tr(
                en,
                "Tlačítko používá jinou akci OpenDeck. Můžeš ho jen vymazat.",
                "This control uses another OpenDeck action. You can only clear it.",
            )
            .into();
            return;
        }
        let kind = if clear { "clear" } else { self.kind.as_str() };
        let draft = Draft {
            target: self.selected,
            kind,
            command: &self.command,
            rotate: &self.rotate,
            clockwise: &self.clockwise,
            anticlockwise: &self.anticlockwise,
            label: &self.label,
        };
        let prev_override = self.slot(self.selected)["states"][0]["image_override"].clone();
        let mut inst = match make_instance(&draft) {
            Ok(v) => v,
            Err(e) => {
                self.error = match e.as_str() {
                    "empty" => tr(en, "Zadej příkaz nebo URL.", "Enter a command or URL."),
                    "url" => tr(en, "URL musí začínat http:// nebo https://.", "URL must start with http:// or https://."),
                    _ => tr(en, "Neplatná akce.", "Invalid action."),
                }
                .into();
                return;
            }
        };
        if let Some(v) = inst.as_mut() {
            if !self.image_changed {
                v["states"][0]["image_override"] = prev_override;
            } else if self.image_remove || self.chosen.is_none() {
                v["states"][0]["image_override"] = Value::Null;
            } else if let Some(img) = &self.chosen {
                if let Some(dir) = self.image_dir(self.selected) {
                    if std::fs::create_dir_all(&dir).is_ok() && img.save(dir.join("0-user.png")).is_ok() {
                        v["states"][0]["image_override"] = Value::String("0-user.png".into());
                    } else {
                        self.error = tr(en, "Obrázek se nepodařilo uložit.", "Could not save the image.").into();
                        return;
                    }
                }
            }
        }
        let arr = self.selected.array();
        if !self.data[arr].is_array() {
            self.data[arr] = json!([]);
        }
        let idx = self.selected.index();
        let Some(slots) = self.data.get_mut(arr).and_then(|k| k.as_array_mut()) else {
            self.error = tr(en, "Profil nemá pole ovládacích prvků.", "The profile has no control array.").into();
            return;
        };
        if idx >= slots.len() {
            slots.resize(idx + 1, Value::Null);
        }
        let previous = slots[idx].clone();
        slots[idx] = inst.unwrap_or(Value::Null);
        let path = self.profiles[self.index].path.clone();
        match apply_profile(&path, &self.data) {
            Ok(restarted) => {
                self.slot_loaded = None;
                self.load_slot();
                self.feedback = if restarted {
                    tr(en, "Uloženo · OpenDeck restartován", "Saved · OpenDeck restarted").into()
                } else {
                    tr(en, "Uloženo · OpenDeck není spuštěný", "Saved · OpenDeck is not running").into()
                };
                self.error.clear();
            }
            Err(e) => {
                // Restore the in-memory view if writing failed.
                if let Some(slots) = self.data.get_mut(arr).and_then(|k| k.as_array_mut())
                    && idx < slots.len()
                {
                    slots[idx] = previous;
                }
                self.error = format!("{}: {e}", tr(en, "Uložení selhalo", "Save failed"));
            }
        }
    }
}

fn text_field(ui: &mut Ui, value: &mut String, title: &str, hint: &str) {
    ui.label(RichText::new(title).font(font(12., true)).color(MUTED));
    let rect = ui.allocate_space(vec2(ui.available_width(), 30.)).1;
    place(
        ui,
        rect,
        TextEdit::singleline(value)
            .font(font(13., false))
            .margin(Margin::symmetric(8, 4))
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
}

impl Panel {
    pub fn ui(&mut self, ui: &mut Ui, en: bool) {
        if !self.loaded {
            self.reload();
        }
        if let Some(rx) = self.image_rx.take() {
            match rx.try_recv() {
                Ok(Some(path)) => self.adopt_image(path, en),
                Ok(None) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.image_rx = Some(rx);
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        if self.profiles.is_empty() {
            extra_ui::hint(
                ui,
                tr(
                    en,
                    "OpenDeck nebyl nalezen (~/.config/opendeck/profiles). Nainstaluj nebo spusť OpenDeck.",
                    "OpenDeck was not found (~/.config/opendeck/profiles). Install or start OpenDeck first.",
                ),
            );
            return;
        }
        // Profile selector
        let choices: Vec<(String, String)> = self
            .profiles
            .iter()
            .enumerate()
            .map(|(i, p)| (i.to_string(), format!("{} · {}", p.device, p.profile)))
            .collect();
        let mut selected_profile = self.index.to_string();
        choose(
            ui,
            "sd-profile",
            tr(en, "Profil OpenDeck", "OpenDeck profile"),
            &mut selected_profile,
            &choices,
        );
        if let Ok(i) = selected_profile.parse::<usize>()
            && i != self.index
            && i < self.profiles.len()
        {
            self.index = i;
            self.selected = Target::Key(0);
            self.load_file();
        }
        if !self.feedback.is_empty() {
            ui.colored_label(green(), &self.feedback);
        }
        if !self.error.is_empty() {
            ui.colored_label(RED, &self.error);
        }
        let gap = 6.0;
        let width = ui.available_width();
        let ch = if extra_ui::compact(ui) { 42. } else { 56. };
        // 3x3 (or inferred) button grid
        let key_count = self
            .data
            .get("keys")
            .and_then(|k| k.as_array())
            .map_or(0, |a| a.len());
        let n = key_count.max(1);
        let cols = match n {
            9 => 3,
            15 => 5,
            6 | 12 => 3,
            4 => 2,
            _ => (n as f64).sqrt().ceil() as usize,
        }
        .max(1);
        let rows = n.div_ceil(cols);
        let cell = ((width - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(40.);
        ui.add_space(3.);
        for row in 0..rows {
            let (_, r) = ui.allocate_space(vec2(width, ch));
            for col in 0..cols {
                let idx = row * cols + col;
                if idx >= key_count {
                    continue;
                }
                let rect = Rect::from_min_size(
                    r.min + vec2(col as f32 * (cell + gap), 0.),
                    vec2(cell, ch),
                );
                let label = slot_title(&self.data, Target::Key(idx), en);
                if extra_ui::choice(ui, rect, &label, self.selected == Target::Key(idx)).clicked() {
                    self.selected = Target::Key(idx);
                    self.load_slot();
                    self.feedback.clear();
                }
            }
        }
        // Rotary knobs / encoders
        let enc_count = self
            .data
            .get("sliders")
            .and_then(|k| k.as_array())
            .map_or(0, |a| a.len());
        if enc_count > 0 {
            ui.add_space(2.);
            ui.label(
                RichText::new(tr(en, "Otočné ovladače", "Rotary knobs"))
                    .font(font(12., true))
                    .color(MUTED),
            );
            let cols = enc_count.min(3).max(1);
            let rows = enc_count.div_ceil(cols);
            let cell = ((width - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(40.);
            let ch = if extra_ui::compact(ui) { 38. } else { 50. };
            for row in 0..rows {
                let (_, r) = ui.allocate_space(vec2(width, ch));
                for col in 0..cols {
                    let idx = row * cols + col;
                    if idx >= enc_count {
                        continue;
                    }
                    let rect = Rect::from_min_size(
                        r.min + vec2(col as f32 * (cell + gap), 0.),
                        vec2(cell, ch),
                    );
                    let label = slot_title(&self.data, Target::Encoder(idx), en);
                    if extra_ui::choice(ui, rect, &label, self.selected == Target::Encoder(idx))
                        .clicked()
                    {
                        self.selected = Target::Encoder(idx);
                        self.load_slot();
                        self.feedback.clear();
                    }
                }
            }
        }
        ui.add_space(4.);
        ui.separator();
        if self.slot_loaded != Some(self.selected) {
            self.load_slot();
        }
        let target_name = match self.selected {
            Target::Key(i) => format!("{} {}", tr(en, "Tlačítko", "Button"), i + 1),
            Target::Encoder(i) => {
                format!("{} {}", tr(en, "Otočný ovladač", "Rotary knob"), i + 1)
            }
        };
        let suffix = slot_title(&self.data, self.selected, en)
            .split_once(" · ")
            .map_or(String::new(), |(_, s)| s.to_owned());
        ui.label(
            RichText::new(format!("{target_name} · {suffix}"))
                .font(font(13., true))
                .color(TEXT),
        );
        let kinds: Vec<(String, String)> = [
            ("run", tr(en, "Spustit příkaz", "Run command")),
            ("url", tr(en, "Otevřít URL", "Open URL")),
            ("clip", tr(en, "Uložit klip QUANT", "Save QUANT clip")),
            ("record", tr(en, "Nahrávání QUANT", "Toggle QUANT recording")),
            ("replay", tr(en, "Klipování QUANT", "Toggle QUANT clipping")),
            ("screenshot", tr(en, "Snímek obrazovky", "Screenshot")),
            ("clear", tr(en, "Prázdné tlačítko", "Empty button")),
            ("keep", tr(en, "Ponechat původní", "Keep existing")),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
        let previous_kind = self.kind.clone();
        choose(
            ui,
            "sd-kind",
            tr(en, "Akce tlačítka", "Button action"),
            &mut self.kind,
            &kinds,
        );
        if self.kind != previous_kind && self.kind == "keep" {
            // Keep the existing action only; no other fields apply.
        }
        if self.kind == "keep" {
            extra_ui::hint(
                ui,
                tr(
                    en,
                    "Tento ovládací prvek používá jinou akci OpenDeck. Můžeš ho jen vymazat.",
                    "This control uses another OpenDeck action. You can only clear it.",
                ),
            );
        } else if self.kind == "clear" {
            extra_ui::hint(
                ui,
                tr(en, "Tlačítko bude prázdné.", "The button will be empty."),
            );
        } else {
            if self.kind == "run" || self.kind == "url" {
                let title = if self.kind == "url" {
                    tr(en, "URL", "URL")
                } else {
                    tr(en, "Příkaz", "Command")
                };
                let hint = if self.kind == "url" {
                    "https://example.com"
                } else {
                    "command --with args"
                };
                text_field(ui, &mut self.command, title, hint);
            } else {
                let desc = match self.kind.as_str() {
                    "clip" => tr(en, "Spustí QUANT a uloží poslední klip.", "Tells QUANT to save the latest clip."),
                    "record" => tr(en, "Přepne nahrávání QUANT.", "Toggles QUANT recording."),
                    "replay" => tr(en, "Přepne klipování QUANT.", "Toggles QUANT clipping."),
                    _ => tr(en, "Udělá snímek obrazovky.", "Takes a screenshot."),
                };
                extra_ui::hint(ui, desc);
            }
            if self.selected.is_encoder() && self.kind == "run" {
                text_field(
                    ui,
                    &mut self.rotate,
                    tr(en, "Příkaz při otáčení (%d = dílky)", "Rotate command (%d = ticks)"),
                    "command with %d",
                );
            } else if self.selected.is_encoder() && self.kind == "url" {
                text_field(
                    ui,
                    &mut self.clockwise,
                    tr(en, "URL po směru hodin", "Clockwise URL"),
                    "https://example.com",
                );
                text_field(
                    ui,
                    &mut self.anticlockwise,
                    tr(en, "URL proti směru hodin", "Anticlockwise URL"),
                    "https://example.com",
                );
            }
            text_field(
                ui,
                &mut self.label,
                tr(en, "Popisek na tlačítku", "Button label"),
                tr(en, "např. Clip", "e.g. Clip"),
            );
            // Custom key image override
            if self.preview_dirty {
                self.preview_tex = self.preview_img.as_ref().map(|img| {
                    let color = ColorImage::from_rgba_unmultiplied(
                        [img.width() as _, img.height() as _],
                        img.as_raw(),
                    );
                    ui.ctx().load_texture(
                        format!("sd-preview-{}", self.preview_version),
                        color,
                        TextureOptions::LINEAR,
                    )
                });
                self.preview_dirty = false;
            }
            ui.label(
                RichText::new(tr(en, "Obrázek tlačítka", "Button image"))
                    .font(font(12., true))
                    .color(MUTED),
            );
            if let (Some(tex), true) = (&self.preview_tex, self.preview_img.is_some()) {
                ui.horizontal(|ui| {
                    ui.add(Image::new((tex.id(), vec2(48., 48.))).corner_radius(6));
                    if !self.image_name.is_empty() {
                        ui.label(RichText::new(&self.image_name).color(MUTED));
                    }
                });
            }
            ui.columns(2, |cols| {
                let picker_busy = self.image_rx.is_some();
                let picker_label = if picker_busy {
                    tr(en, "Čekám na výběr…", "Waiting for picker…")
                } else {
                    tr(en, "Vybrat obrázek…", "Choose image…")
                };
                if action_cell(&mut cols[0], picker_label, false) && !picker_busy {
                    // Run the portal picker on its own thread so the UI keeps
                    // responding while the file chooser is open.
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let dialog = rfd::FileDialog::new()
                            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp", "gif"]);
                        let _ = tx.send(dialog.pick_file());
                    });
                    self.image_rx = Some(rx);
                }
                if self.preview_img.is_some()
                    && action_cell(
                        &mut cols[1],
                        tr(en, "Odebrat obrázek", "Remove image"),
                        false,
                    )
                {
                    self.chosen = None;
                    self.preview_img = None;
                    self.preview_tex = None;
                    self.image_name.clear();
                    self.image_changed = true;
                    self.image_remove = true;
                    self.bump_preview();
                    self.preview_tex = None;
                }
            });
        }
        ui.add_space(4.);
        if primary(
            ui,
            if self.kind == "clear" {
                tr(en, "Vymazat tlačítko", "Clear button")
            } else {
                tr(en, "Uložit a použít", "Save & apply")
            },
        ) {
            let clear = self.kind == "clear";
            self.save_slot(en, clear);
        }
        ui.columns(2, |cols| {
            if action_cell(
                &mut cols[0],
                tr(en, "Vymazat tlačítko", "Clear button"),
                false,
            ) {
                self.save_slot(en, true);
            }
            if action_cell(
                &mut cols[1],
                tr(en, "Načíst znovu", "Reload from disk"),
                false,
            ) {
                self.load_file();
                self.feedback = tr(en, "Načteno", "Reloaded").into();
            }
        });
        extra_ui::hint(
            ui,
            tr(
                en,
                "Změny se uloží do profilu OpenDeck. Pokud OpenDeck běží, automaticky se restartuje. Otočné ovladače můžeš také přiřadit; u příkazu při otáčení nahradí %d počet dílků.",
                "Changes are saved into the OpenDeck profile. If OpenDeck is running it is restarted automatically. Rotary knobs can be assigned too; %d in the rotate command is replaced by ticks.",
            ),
        );
    }
}

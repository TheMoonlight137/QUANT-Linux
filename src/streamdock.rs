//! Stream Dock (OpenDeck) button assistant. Edits OpenDeck profile JSON files
//! and restarts OpenDeck so the device picks up the new assignments.
use super::*;
use controls::{font, place};
use layout::{MUTED, RED, TEXT, action_cell, choose, green, primary, tr};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::result::Result;

const STARTER: &str = "com.amansprojects.starterpack.sdPlugin";
const RUN_UUID: &str = "com.amansprojects.starterpack.runcommand";
const URL_UUID: &str = "com.amansprojects.starterpack.openurl";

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
    selected: usize,
    kind: String,
    command: String,
    label: String,
    slot_loaded: Option<usize>,
    feedback: String,
    error: String,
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
    let flag = match kind {
        "clip" => "--clip",
        "record" => "--record",
        "replay" => "--replay",
        "screenshot" => "--screenshot",
        _ => return None,
    };
    Some((
        format!("\"{}\" {flag}", quant_exe()),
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

fn make_instance(slot: usize, kind: &str, command: &str, label: &str) -> Result<Option<Value>, String> {
    let (is_url, cmd, default_label) = match kind {
        "clear" => return Ok(None),
        "run" => (false, command.trim().to_owned(), ""),
        "url" => (true, command.trim().to_owned(), ""),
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
    let label = if label.trim().is_empty() {
        default_label.to_owned()
    } else {
        label.trim().to_owned()
    };
    let icon = if is_url {
        format!("plugins/{STARTER}/icons/openUrl.png")
    } else {
        format!("plugins/{STARTER}/icons/runCommand.png")
    };
    let state = state_json(&icon, &label);
    let action = action_json(is_url, &state);
    let settings = if is_url {
        json!({"anticlockwise": "", "clockwise": "", "down": cmd, "up": ""})
    } else {
        json!({"down": cmd, "file": "", "rotate": "", "show": false, "up": ""})
    };
    Ok(Some(json!({
        "action": action,
        "children": null,
        "context": format!("Keypad.{slot}.0"),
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
        // OpenDeck supports --hide; keep it in the background like before the edit.
        c.arg(exe).arg("--hide");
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

impl Panel {
    fn reload(&mut self) {
        self.profiles = find_profiles();
        self.loaded = true;
        self.index = 0;
        self.selected = 0;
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
        if !self.data["keys"].is_array() {
            self.data["keys"] = json!([]);
        }
        const MAX_SLOTS: usize = 25;
        let len = self.data["keys"].as_array().map_or(0, |a| a.len());
        self.selected = self.selected.min(len.saturating_sub(1));
        let _ = MAX_SLOTS;
        self.slot_loaded = None;
        self.feedback.clear();
        self.error.clear();
        self.load_slot();
    }

    fn load_slot(&mut self) {
        self.slot_loaded = Some(self.selected);
        self.error.clear();
        let inst = self
            .data
            .get("keys")
            .and_then(|k| k.get(self.selected))
            .cloned()
            .unwrap_or(Value::Null);
        if inst.is_null() {
            self.kind = "run".into();
            self.command.clear();
            self.label.clear();
            return;
        }
        let uuid = inst["action"]["uuid"].as_str().unwrap_or_default();
        self.label = inst["states"][0]["text_override"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let down = inst["settings"]["down"].as_str().unwrap_or_default().to_owned();
        if uuid == RUN_UUID {
            self.command = down.clone();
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
                "This button uses another OpenDeck action. You can only clear it.",
            )
            .into();
            return;
        }
        let kind = if clear { "clear" } else { self.kind.as_str() };
        let inst = match make_instance(self.selected, kind, &self.command, &self.label) {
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
        let Some(keys) = self.data.get_mut("keys").and_then(|k| k.as_array_mut()) else {
            self.error = tr(en, "Profil nemá pole tlačítek.", "The profile has no key array.").into();
            return;
        };
        if self.selected >= keys.len() {
            keys.resize(self.selected + 1, Value::Null);
        }
        let previous = keys[self.selected].clone();
        keys[self.selected] = inst.unwrap_or(Value::Null);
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
                if let Some(keys) = self.data.get_mut("keys").and_then(|k| k.as_array_mut())
                    && self.selected < keys.len()
                {
                    keys[self.selected] = previous;
                }
                self.error = format!("{}: {e}", tr(en, "Uložení selhalo", "Save failed"));
            }
        }
    }
}

fn slot_title(data: &Value, idx: usize, en: bool) -> String {
    let Some(inst) = data.get("keys").and_then(|k| k.get(idx)) else {
        return format!("{} · {}", idx + 1, tr(en, "volné", "empty"));
    };
    if inst.is_null() {
        return format!("{} · {}", idx + 1, tr(en, "volné", "empty"));
    }
    let action = inst["action"]["name"].as_str().unwrap_or("?");
    let label = inst["states"][0]["text_override"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(action);
    let short: String = label.chars().take(11).collect();
    format!("{} · {short}", idx + 1)
}

impl Panel {
    pub fn ui(&mut self, ui: &mut Ui, en: bool) {
        if !self.loaded {
            self.reload();
        }
        if self.profiles.is_empty() {
            controls::hint(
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
            self.selected = 0;
            self.load_file();
        }
        if !self.feedback.is_empty() {
            ui.colored_label(green(), &self.feedback);
        }
        if !self.error.is_empty() {
            ui.colored_label(RED, &self.error);
        }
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
        let gap = 6.0;
        let width = ui.available_width();
        let cell = ((width - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(40.);
        let ch = if controls::compact(ui) { 42. } else { 56. };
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
                let label = slot_title(&self.data, idx, en);
                if controls::choice(ui, rect, &label, self.selected == idx).clicked() {
                    self.selected = idx;
                    self.load_slot();
                    self.feedback.clear();
                }
            }
        }
        ui.add_space(4.);
        ui.separator();
        if self.slot_loaded != Some(self.selected) {
            self.load_slot();
        }
        ui.label(
            RichText::new(format!(
                "{} {} · {}",
                tr(en, "Tlačítko", "Button"),
                self.selected + 1,
                slot_title(&self.data, self.selected, en)
                    .split_once(" · ")
                    .map_or("", |(_, s)| s)
            ))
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
        choose(
            ui,
            "sd-kind",
            tr(en, "Akce tlačítka", "Button action"),
            &mut self.kind,
            &kinds,
        );
        if self.kind == "keep" {
            controls::hint(
                ui,
                tr(
                    en,
                    "Tlačítko používá jinou akci OpenDeck. Můžeš ho jen vymazat.",
                    "This button uses another OpenDeck action. You can only clear it.",
                ),
            );
        } else if self.kind == "clear" {
            controls::hint(
                ui,
                tr(en, "Tlačítko bude prázdné.", "The button will be empty."),
            );
        } else {
            if self.kind == "run" || self.kind == "url" {
                let label = if self.kind == "url" {
                    tr(en, "URL", "URL")
                } else {
                    tr(en, "Příkaz", "Command")
                };
                ui.label(RichText::new(label).font(font(12., true)).color(MUTED));
                let rect = ui.allocate_space(vec2(ui.available_width(), 30.)).1;
                place(
                    ui,
                    rect,
                    TextEdit::singleline(&mut self.command)
                        .font(font(13., false))
                        .margin(Margin::symmetric(8, 4))
                        .hint_text(if self.kind == "url" {
                            "https://example.com"
                        } else {
                            "command --with args"
                        })
                        .desired_width(f32::INFINITY),
                );
            } else {
                let desc = match self.kind.as_str() {
                    "clip" => tr(en, "Spustí QUANT a uloží poslední klip.", "Tells QUANT to save the latest clip."),
                    "record" => tr(en, "Přepne nahrávání QUANT.", "Toggles QUANT recording."),
                    "replay" => tr(en, "Přepne klipování QUANT.", "Toggles QUANT clipping."),
                    _ => tr(en, "Udělá snímek obrazovky.", "Takes a screenshot."),
                };
                controls::hint(ui, desc);
            }
            ui.label(
                RichText::new(tr(en, "Popisek na tlačítku", "Button label"))
                    .font(font(12., true))
                    .color(MUTED),
            );
            let rect = ui.allocate_space(vec2(ui.available_width(), 30.)).1;
            place(
                ui,
                rect,
                TextEdit::singleline(&mut self.label)
                    .font(font(13., false))
                    .margin(Margin::symmetric(8, 4))
                    .hint_text(tr(en, "např. Clip", "e.g. Clip"))
                    .desired_width(f32::INFINITY),
            );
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
        controls::hint(
            ui,
            tr(
                en,
                "Změny se uloží do profilu OpenDeck. Pokud OpenDeck běží, automaticky se restartuje. Posuvníky a otočné ovladače zůstanou nedotčené.",
                "Changes are saved into the OpenDeck profile. If OpenDeck is running it is restarted automatically. Sliders and encoders are left untouched.",
            ),
        );
    }
}

//! Saved Hyprland window layouts. Captures open windows with their workspaces
//! and geometry, and restores them later through `hyprctl`.
use super::extra_ui::{self, action_cell, font, green, place, primary};
use super::{LINE, MUTED, RED, TEXT, config_dir, tr};
use eframe::egui::{
    Align2, Color32, Margin, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, pos2, vec2,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const STORE: &str = "layouts.json";

fn load_store() -> Store {
    std::fs::read(config_dir().join(STORE))
        .ok()
        .and_then(|b| serde_json::from_slice::<Store>(&b).ok())
        .unwrap_or_default()
}

fn save_store(store: &Store) -> std::result::Result<(), String> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("layouts.new");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(store).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, dir.join(STORE)).map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SavedWindow {
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    pid: i64,
    #[serde(default)]
    workspace: String,
    #[serde(default)]
    at: [i32; 2],
    #[serde(default)]
    size: [i32; 2],
    #[serde(default)]
    floating: bool,
    #[serde(default)]
    fullscreen: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SavedLayout {
    #[serde(default)]
    name: String,
    #[serde(default)]
    windows: Vec<SavedWindow>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    layouts: Vec<SavedLayout>,
}

#[derive(Deserialize)]
struct HyprWorkspace {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct HyprClient {
    #[serde(default)]
    address: String,
    #[serde(default)]
    pid: i64,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    workspace: Option<HyprWorkspace>,
    #[serde(default)]
    at: Option<[i32; 2]>,
    #[serde(default)]
    size: Option<[i32; 2]>,
    #[serde(default)]
    floating: Option<bool>,
    #[serde(default)]
    fullscreen: Option<i64>,
    #[serde(default)]
    mapped: Option<bool>,
    #[serde(default)]
    hidden: Option<bool>,
}

#[derive(Clone, Debug)]
struct LiveWindow {
    address: String,
    pid: i64,
    class: String,
    title: String,
    workspace: String,
    at: [i32; 2],
    size: [i32; 2],
    floating: bool,
    fullscreen: i64,
}

impl From<LiveWindow> for SavedWindow {
    fn from(w: LiveWindow) -> Self {
        Self {
            class: w.class,
            title: w.title,
            pid: w.pid,
            workspace: w.workspace,
            at: w.at,
            size: w.size,
            floating: w.floating,
            fullscreen: w.fullscreen,
        }
    }
}

pub struct Panel {
    loaded: bool,
    store: Store,
    selected: usize,
    name: String,
    exact: bool,
    feedback: String,
    error: String,
    confirm_delete: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            loaded: false,
            store: Store::default(),
            selected: 0,
            name: String::new(),
            exact: true,
            feedback: String::new(),
            error: String::new(),
            confirm_delete: false,
        }
    }
}

fn hypr_available() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        && Command::new("hyprctl")
            .arg("version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

fn dispatch(expr: &str) -> bool {
    Command::new("hyprctl")
        .args(["dispatch", expr])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn live_windows() -> std::result::Result<Vec<LiveWindow>, String> {
    let out = Command::new("hyprctl")
        .args(["clients", "-j"])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(if msg.is_empty() {
            "hyprctl failed".into()
        } else {
            msg
        });
    }
    let list: Vec<HyprClient> = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let own_pid = std::process::id() as i64;
    Ok(list
        .into_iter()
        .filter_map(|c| {
            if c.pid == own_pid
                || pid_is_shell(c.pid)
                || c.mapped == Some(false)
                || c.hidden == Some(true)
            {
                return None;
            }
            let ws = c.workspace?;
            if ws.kind == "special" || ws.name.starts_with("special:") {
                return None;
            }
            let at = c.at?;
            let size = c.size?;
            Some(LiveWindow {
                address: c.address,
                pid: c.pid,
                class: c.class,
                title: c.title,
                workspace: if ws.name.is_empty() {
                    "1".into()
                } else {
                    ws.name
                },
                at,
                size,
                floating: c.floating.unwrap_or(false),
                fullscreen: c.fullscreen.unwrap_or(0),
            })
        })
        .collect())
}

#[derive(Clone)]
struct ShellProc {
    exe: PathBuf,
    args: Vec<String>,
}

#[cfg(not(windows))]
fn pid_is_shell(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|s| matches!(s.trim(), "qs" | "quickshell"))
        .unwrap_or(false)
}

#[cfg(windows)]
fn pid_is_shell(_: i64) -> bool {
    false
}

#[cfg(not(windows))]
fn running_shells() -> Vec<ShellProc> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return out;
    };
    for e in entries.flatten() {
        let Some(pid) = e
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(comm) = std::fs::read_to_string(e.path().join("comm")) else {
            continue;
        };
        let comm = comm.trim();
        let raw = std::fs::read(e.path().join("cmdline")).unwrap_or_default();
        let args: Vec<String> = raw
            .split(|b| *b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let first = args
            .first()
            .and_then(|a| Path::new(a).file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if !matches!(comm, "qs" | "quickshell") && !matches!(first, "qs" | "quickshell") {
            continue;
        }
        let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
            .unwrap_or_else(|_| PathBuf::from(args.first().cloned().unwrap_or_default()));
        out.push(ShellProc {
            exe,
            args: args.into_iter().skip(1).collect(),
        });
    }
    out
}

#[cfg(windows)]
fn running_shells() -> Vec<ShellProc> {
    Vec::new()
}

/// If applying a layout took the shell down, bring it back.
fn revive_shells(before: &[ShellProc]) -> bool {
    if before.is_empty() {
        return false;
    }
    std::thread::sleep(Duration::from_millis(450));
    if !running_shells().is_empty() {
        return false;
    }
    let mut revived = false;
    for shell in before {
        let mut cmd = if Path::new("/usr/bin/setsid").is_file() {
            let mut c = Command::new("/usr/bin/setsid");
            c.arg("-f").arg(&shell.exe);
            c
        } else {
            Command::new(&shell.exe)
        };
        cmd.args(&shell.args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if cmd.spawn().is_ok() {
            revived = true;
        }
    }
    if revived {
        std::thread::sleep(Duration::from_millis(450));
    }
    revived
}

fn workspace_target(workspace: &str) -> String {
    let ws = workspace.trim();
    if ws.is_empty() {
        return "1".into();
    }
    if ws.chars().all(|c| c.is_ascii_digit())
        || ws.starts_with("special:")
        || ws.starts_with("name:")
    {
        ws.to_owned()
    } else {
        format!("name:{ws}")
    }
}

fn escape_lua(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Pair saved windows with currently open ones one-to-one.
fn match_windows(saved: &[SavedWindow], live: &[LiveWindow]) -> Vec<Option<usize>> {
    let mut used = vec![false; live.len()];
    saved
        .iter()
        .map(|s| {
            let mut pick = None;
            if s.pid > 0 {
                pick = live.iter().enumerate().find_map(|(i, l)| {
                    (!used[i] && l.pid == s.pid && l.class == s.class).then_some(i)
                });
            }
            if pick.is_none() {
                pick = live.iter().enumerate().find_map(|(i, l)| {
                    (!used[i] && l.class == s.class && l.title == s.title).then_some(i)
                });
            }
            if pick.is_none() && !s.class.is_empty() {
                pick = live
                    .iter()
                    .enumerate()
                    .find_map(|(i, l)| (!used[i] && l.class == s.class).then_some(i));
            }
            if pick.is_none() && s.class.is_empty() && !s.title.is_empty() {
                pick = live
                    .iter()
                    .enumerate()
                    .find_map(|(i, l)| (!used[i] && l.title == s.title).then_some(i));
            }
            if let Some(i) = pick {
                used[i] = true;
            }
            pick
        })
        .collect()
}

fn overflow_target(workspace: &str, used: &HashSet<i64>) -> String {
    if let Ok(mut n) = workspace.parse::<i64>()
        && n > 0
    {
        loop {
            n += 1;
            if !used.contains(&n) {
                return n.to_string();
            }
        }
    }
    let mut n = used.iter().copied().max().unwrap_or(0).max(1);
    loop {
        n += 1;
        if !used.contains(&n) {
            return n.to_string();
        }
    }
}

/// Returns (applied, missing, failed, moved_to_next_workspace).
fn apply_layout(
    saved: &[SavedWindow],
    live: &[LiveWindow],
    exact: bool,
) -> (usize, usize, usize, usize) {
    let picks = match_windows(saved, live);
    let (mut applied, mut missing, mut failed) = (0, 0, 0);
    for (win, pick) in saved.iter().zip(&picks) {
        let Some(li) = *pick else {
            missing += 1;
            continue;
        };
        let current = &live[li];
        let win_arg = format!("window=\"address:{}\"", current.address);
        let ws = escape_lua(&workspace_target(&win.workspace));
        let restore_geometry = exact || win.floating;
        let mut ok = true;
        if restore_geometry {
            ok &= dispatch(&format!(
                "hl.dsp.window.fullscreen({{mode=\"fullscreen\",action=\"unset\",{win_arg}}})"
            ));
            ok &= dispatch(&format!(
                "hl.dsp.window.fullscreen({{mode=\"maximized\",action=\"unset\",{win_arg}}})"
            ));
            if !current.floating {
                ok &= dispatch(&format!(
                    "hl.dsp.window.float({{action=\"set\",{win_arg}}})"
                ));
            }
            ok &= dispatch(&format!(
                "hl.dsp.window.move({{workspace=\"{ws}\",follow=false,{win_arg}}})"
            ));
            ok &= dispatch(&format!(
                "hl.dsp.window.resize({{x={},y={},{win_arg}}})",
                win.size[0], win.size[1]
            ));
            ok &= dispatch(&format!(
                "hl.dsp.window.move({{x={},y={},{win_arg}}})",
                win.at[0], win.at[1]
            ));
            if win.fullscreen > 0 {
                let mode = if win.fullscreen >= 2 {
                    "fullscreen"
                } else {
                    "maximized"
                };
                ok &= dispatch(&format!(
                    "hl.dsp.window.fullscreen({{mode=\"{mode}\",action=\"set\",{win_arg}}})"
                ));
            }
        } else {
            // Keep tiled windows tiled: only move them to their saved workspace.
            if current.floating {
                ok &= dispatch(&format!(
                    "hl.dsp.window.float({{action=\"unset\",{win_arg}}})"
                ));
            }
            ok &= dispatch(&format!(
                "hl.dsp.window.fullscreen({{mode=\"fullscreen\",action=\"unset\",{win_arg}}})"
            ));
            ok &= dispatch(&format!(
                "hl.dsp.window.fullscreen({{mode=\"maximized\",action=\"unset\",{win_arg}}})"
            ));
            ok &= dispatch(&format!(
                "hl.dsp.window.move({{workspace=\"{ws}\",follow=false,{win_arg}}})"
            ));
            if win.fullscreen > 0 {
                let mode = if win.fullscreen >= 2 {
                    "fullscreen"
                } else {
                    "maximized"
                };
                ok &= dispatch(&format!(
                    "hl.dsp.window.fullscreen({{mode=\"{mode}\",action=\"set\",{win_arg}}})"
                ));
            }
        }
        if ok {
            applied += 1;
        } else {
            failed += 1;
        }
    }

    // Each layout workspace has a capacity equal to the number of windows the
    // layout stores there. Extra windows on that workspace are pushed to the
    // next workspace that is not part of the layout.
    let mut capacity: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for win in saved {
        *capacity
            .entry(workspace_target(&win.workspace))
            .or_default() += 1;
    }
    let used: HashSet<i64> = capacity
        .keys()
        .filter_map(|w| w.parse::<i64>().ok())
        .collect();
    let matched: HashSet<String> = picks
        .iter()
        .flatten()
        .map(|i| live[*i].address.clone())
        .collect();
    let after = live_windows().unwrap_or_else(|_| live.to_vec());
    let mut overflowed = 0;
    for (workspace, cap) in &capacity {
        let occupants: Vec<&LiveWindow> = after
            .iter()
            .filter(|w| workspace_target(&w.workspace) == *workspace)
            .collect();
        let fixed = occupants
            .iter()
            .filter(|w| matched.contains(&w.address))
            .count();
        let allowed = cap.saturating_sub(fixed);
        let extras: Vec<&LiveWindow> = occupants
            .iter()
            .copied()
            .filter(|w| !matched.contains(&w.address))
            .collect();
        if extras.len() <= allowed {
            continue;
        }
        let target = overflow_target(workspace, &used);
        for extra in &extras[allowed..] {
            let expr = format!(
                "hl.dsp.window.move({{workspace=\"{target}\",follow=false,window=\"address:{}\"}})",
                extra.address
            );
            if dispatch(&expr) {
                overflowed += 1;
            }
        }
    }
    (applied, missing, failed, overflowed)
}

fn truncate(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

fn workspace_colour(ws: &str, palette: &[Color32]) -> Color32 {
    let numeric = ws.parse::<usize>().ok();
    let idx = numeric.unwrap_or_else(|| {
        let mut h: u64 = 1469598103934665603;
        for b in ws.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(1099511628211);
        }
        h as usize
    });
    palette[idx % palette.len()]
}

fn text_field(ui: &mut Ui, value: &mut String, title: &str, hint: &str) {
    ui.label(
        RichText::new(title)
            .font(font(12., true))
            .color(MUTED),
    );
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
    fn load(&mut self) {
        self.store = load_store();
        self.loaded = true;
        if self.selected >= self.store.layouts.len() {
            self.selected = self.store.layouts.len().saturating_sub(1);
        }
        self.confirm_delete = false;
    }

    fn next_name(&self, en: bool) -> String {
        let base = tr(en, "Rozložení", "Layout");
        for n in 1..=999 {
            let name = format!("{base} {n}");
            if !self
                .store
                .layouts
                .iter()
                .any(|l| l.name.eq_ignore_ascii_case(&name))
            {
                return name;
            }
        }
        format!("{base} {}", self.store.layouts.len() + 1)
    }

    fn capture(&self, en: bool) -> std::result::Result<Vec<SavedWindow>, String> {
        let live = live_windows().map_err(|e| {
            format!(
                "{}: {e}",
                tr(en, "Hyprland není dostupný", "Hyprland is unavailable")
            )
        })?;
        if live.is_empty() {
            return Err(tr(en, "Žádná okna k uložení.", "No windows to capture.").into());
        }
        Ok(live.into_iter().map(SavedWindow::from).collect())
    }

    fn save_current(&mut self, en: bool, update: Option<usize>) {
        let windows = match self.capture(en) {
            Ok(w) => w,
            Err(e) => {
                self.error = e;
                self.feedback.clear();
                return;
            }
        };
        let mut store = self.store.clone();
        let idx = if let Some(i) = update {
            let Some(layout) = store.layouts.get_mut(i) else {
                return;
            };
            layout.windows = windows;
            i
        } else {
            let name = if self.name.trim().is_empty() {
                self.next_name(en)
            } else {
                self.name.trim().to_owned()
            };
            if let Some(i) = store
                .layouts
                .iter()
                .position(|l| l.name.eq_ignore_ascii_case(&name))
            {
                store.layouts[i].name = name;
                store.layouts[i].windows = windows;
                i
            } else {
                store.layouts.push(SavedLayout {
                    name,
                    windows,
                });
                store.layouts.len() - 1
            }
        };
        if let Err(e) = save_store(&store) {
            self.error = format!("{}: {e}", tr(en, "Uložení selhalo", "Save failed"));
            self.feedback.clear();
            return;
        }
        let count = store.layouts[idx].windows.len();
        self.store = store;
        self.selected = idx;
        self.confirm_delete = false;
        self.error.clear();
        let verb = if update.is_some() {
            tr(en, "Aktualizováno", "Updated")
        } else {
            tr(en, "Uloženo", "Saved")
        };
        self.feedback = format!("{verb} · {count} {}", tr(en, "oken", "windows"));
        if update.is_none() {
            self.name.clear();
        }
    }

    fn apply_selected(&mut self, en: bool) {
        self.confirm_delete = false;
        let Some(layout) = self.store.layouts.get(self.selected).cloned() else {
            return;
        };
        if layout.windows.is_empty() {
            self.error = tr(en, "Rozložení neobsahuje žádná okna.", "This layout has no windows.").into();
            self.feedback.clear();
            return;
        }
        let live = match live_windows() {
            Ok(l) => l,
            Err(e) => {
                self.error = format!(
                    "{}: {e}",
                    tr(en, "Hyprland není dostupný", "Hyprland is unavailable")
                );
                self.feedback.clear();
                return;
            }
        };
        if live.is_empty() {
            self.error = tr(en, "Nejsou otevřená žádná okna.", "No windows are open.").into();
            self.feedback.clear();
            return;
        }
        let shells = running_shells();
        let (applied, missing, failed, overflowed) =
            apply_layout(&layout.windows, &live, self.exact);
        let revived = revive_shells(&shells);
        if applied == 0 {
            self.error = tr(
                en,
                "Žádné okno z tohoto rozložení není otevřené.",
                "No window from this layout is currently open.",
            )
            .into();
            self.feedback.clear();
            return;
        }
        let mut parts = vec![format!(
            "{} {applied}",
            tr(en, "obnoveno", "restored")
        )];
        if missing > 0 {
            parts.push(format!("{} {missing}", tr(en, "chybí", "missing")));
        }
        if failed > 0 {
            parts.push(format!("{} {failed}", tr(en, "selhalo", "failed")));
        }
        if overflowed > 0 {
            parts.push(format!("{} {overflowed}", tr(en, "přesunuto", "moved")));
        }
        if revived {
            parts.push(tr(en, "quickshell obnoven", "quickshell restarted").into());
        }
        let msg = format!(
            "{} {} · {}",
            tr(en, "Použito", "Applied"),
            layout.name,
            parts.join(" · ")
        );
        if failed > 0 {
            self.error = msg;
            self.feedback.clear();
        } else {
            self.feedback = msg;
            self.error.clear();
        }
    }

    fn delete_selected(&mut self, en: bool) {
        if self.selected >= self.store.layouts.len() {
            return;
        }
        let mut store = self.store.clone();
        let removed = store.layouts.remove(self.selected).name;
        if let Err(e) = save_store(&store) {
            self.error = format!("{}: {e}", tr(en, "Smazání selhalo", "Delete failed"));
            self.feedback.clear();
            return;
        }
        self.store = store;
        if self.selected >= self.store.layouts.len() {
            self.selected = self.store.layouts.len().saturating_sub(1);
        }
        self.confirm_delete = false;
        self.error.clear();
        self.feedback = format!("{} {removed}", tr(en, "Smazáno", "Deleted"));
    }

    fn preview(&self, ui: &mut Ui, layout: &SavedLayout) {
        let height = if extra_ui::compact(ui) { 84. } else { 122. };
        let (rect, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), height),
            Sense::hover(),
        );
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 10, Color32::from_rgb(13, 13, 17));
        p.rect_stroke(
            rect,
            10,
            Stroke::new(1.0_f32, LINE),
            StrokeKind::Inside,
        );
        if layout.windows.is_empty() {
            return;
        }
        let minx = layout.windows.iter().map(|w| w.at[0]).min().unwrap_or(0);
        let miny = layout.windows.iter().map(|w| w.at[1]).min().unwrap_or(0);
        let maxx = layout
            .windows
            .iter()
            .map(|w| w.at[0].saturating_add(w.size[0]))
            .max()
            .unwrap_or(minx + 1);
        let maxy = layout
            .windows
            .iter()
            .map(|w| w.at[1].saturating_add(w.size[1]))
            .max()
            .unwrap_or(miny + 1);
        let bw = (maxx - minx).max(1) as f32;
        let bh = (maxy - miny).max(1) as f32;
        let pad = 10.;
        let inner = rect.shrink(pad);
        let scale = (inner.width() / bw).min(inner.height() / bh).max(0.0001);
        let origin = inner.center() - vec2(bw * scale / 2., bh * scale / 2.);
        let palette = [
            green(),
            Color32::from_rgb(133, 188, 255),
            Color32::from_rgb(240, 185, 119),
            Color32::from_rgb(218, 162, 241),
            Color32::from_rgb(114, 216, 224),
            Color32::from_rgb(252, 156, 165),
        ];
        for win in &layout.windows {
            let col = workspace_colour(&win.workspace, &palette);
            let r = Rect::from_min_size(
                pos2(
                    origin.x + (win.at[0] - minx) as f32 * scale,
                    origin.y + (win.at[1] - miny) as f32 * scale,
                ),
                vec2(
                    (win.size[0] as f32 * scale).max(4.),
                    (win.size[1] as f32 * scale).max(3.),
                ),
            );
            p.rect_filled(
                r,
                3.0,
                Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 55),
            );
            p.rect_stroke(r, 3.0, Stroke::new(1.0_f32, col), StrokeKind::Inside);
            if r.width() >= 38. && r.height() >= 18. {
                let raw = if !win.class.is_empty() {
                    win.class.as_str()
                } else {
                    win.title.as_str()
                };
                let maxc = ((r.width() / 6.5) as usize).max(3);
                let label = truncate(raw, maxc);
                p.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    label,
                    font(10., true),
                    col,
                );
            }
        }
    }
}

impl Panel {
    pub fn ui(&mut self, ui: &mut Ui, en: bool) {
        if !self.loaded {
            self.load();
        }
        if !hypr_available() {
            extra_ui::hint(
                ui,
                tr(
                    en,
                    "Rozložení oken vyžaduje Hyprland (hyprctl).",
                    "Window layouts require Hyprland (hyprctl).",
                ),
            );
            return;
        }
        if !self.feedback.is_empty() {
            ui.colored_label(green(), &self.feedback);
        }
        if !self.error.is_empty() {
            ui.colored_label(RED, &self.error);
        }
        let width = ui.available_width();
        let gap = 6.0;
        if self.store.layouts.is_empty() {
            extra_ui::hint(
                ui,
                tr(
                    en,
                    "Zatím nemáš uložené rozložení. Uspořádej okna a ulož je níže.",
                    "No saved layouts yet. Arrange your windows and save one below.",
                ),
            );
        } else {
            let cols: usize = if width >= 660. {
                3
            } else if width >= 330. {
                2
            } else {
                1
            };
            let ch = if extra_ui::compact(ui) { 36. } else { 46. };
            let cell = ((width - gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(80.);
            let rows = self.store.layouts.len().div_ceil(cols);
            let max = if cols > 2 { 18 } else { 14 };
            for row in 0..rows {
                let (_, r) = ui.allocate_space(vec2(width, ch));
                for col in 0..cols {
                    let idx = row * cols + col;
                    if idx >= self.store.layouts.len() {
                        continue;
                    }
                    let rect = Rect::from_min_size(
                        r.min + vec2(col as f32 * (cell + gap), 0.),
                        vec2(cell, ch),
                    );
                    let layout = &self.store.layouts[idx];
                    let label = format!("{} · {}", truncate(&layout.name, max), layout.windows.len());
                    if extra_ui::choice(ui, rect, &label, self.selected == idx).clicked()
                        && self.selected != idx
                    {
                        self.selected = idx;
                        self.confirm_delete = false;
                        self.feedback.clear();
                        self.error.clear();
                    }
                }
            }
        }
        let selected = self.store.layouts.get(self.selected).cloned();
        if let Some(layout) = selected {
            ui.add_space(4.);
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&layout.name)
                        .font(font(15., true))
                        .color(TEXT),
                );
                ui.label(
                    RichText::new(format!(
                        "{} {}",
                        layout.windows.len(),
                        tr(en, "oken", "windows")
                    ))
                    .font(font(12., false))
                    .color(MUTED),
                );
            });
            ui.add_space(3.);
            self.preview(ui, &layout);
            ui.add_space(3.);
            for win in &layout.windows {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("WS {}", win.workspace))
                            .font(font(11., true))
                            .color(MUTED),
                    );
                    let raw = if win.title.trim().is_empty() {
                        win.class.as_str()
                    } else {
                        win.title.as_str()
                    };
                    let max = if extra_ui::compact(ui) { 28 } else { 54 };
                    ui.label(
                        RichText::new(truncate(raw, max))
                            .font(font(12., false))
                            .color(TEXT),
                    );
                });
                ui.label(
                    RichText::new(format!(
                        "{}×{} @ {},{} · {}",
                        win.size[0],
                        win.size[1],
                        win.at[0],
                        win.at[1],
                        if win.floating {
                            tr(en, "plovoucí", "floating")
                        } else {
                            tr(en, "dlažděné", "tiled")
                        }
                    ))
                    .font(font(11., false))
                    .color(MUTED),
                );
            }
            ui.add_space(4.);
            extra_ui::switch(
                ui,
                &mut self.exact,
                tr(
                    en,
                    "Obnovit přesné pozice (okna přepnout na plovoucí)",
                    "Restore exact positions (float windows)",
                ),
            );
            extra_ui::hint(
                ui,
                tr(
                    en,
                    "Vypnuto: dlažděná okna zůstanou dlažděná a jen se přesunou na uloženou plochu. Okna navíc nad kapacitu rozložení se přesunou na další volnou pracovní plochu.",
                    "Off: tiled windows stay tiled and only move to their saved workspace. Extra windows beyond a workspace's layout capacity are pushed to the next free workspace.",
                ),
            );
            if primary(ui, tr(en, "Obnovit rozložení", "Apply layout")) {
                self.apply_selected(en);
            }
            let idx = self.selected;
            ui.columns(2, |cols| {
                if action_cell(
                    &mut cols[0],
                    tr(en, "Aktualizovat podle otevřených oken", "Update from open windows"),
                    false,
                ) {
                    self.save_current(en, Some(idx));
                }
                let label = if self.confirm_delete {
                    tr(en, "Opravdu smazat?", "Confirm delete")
                } else {
                    tr(en, "Smazat rozložení", "Delete layout")
                };
                if action_cell(&mut cols[1], label, false) {
                    if self.confirm_delete {
                        self.delete_selected(en);
                    } else {
                        self.confirm_delete = true;
                    }
                }
            });
        }
        ui.add_space(4.);
        ui.separator();
        let placeholder = self.next_name(en);
        text_field(
            ui,
            &mut self.name,
            tr(en, "Název rozložení", "Layout name"),
            &placeholder,
        );
        let typed = self.name.trim();
        if !typed.is_empty()
            && self
                .store
                .layouts
                .iter()
                .any(|l| l.name.eq_ignore_ascii_case(typed))
        {
            extra_ui::hint(
                ui,
                tr(
                    en,
                    "Existující rozložení se stejným názvem bude přepsáno.",
                    "An existing layout with this name will be overwritten.",
                ),
            );
        }
        if primary(ui, tr(en, "Uložit aktuální okna", "Save current windows")) {
            self.save_current(en, None);
        }
        extra_ui::hint(
            ui,
            tr(
                en,
                "Uloží všechna běžná okna Hyprlandu včetně pracovních ploch a geometrie. QUANT a speciální plochy se vynechají.",
                "Captures all normal Hyprland windows with workspaces and geometry. QUANT itself and special workspaces are skipped.",
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(pid: i64, class: &str, title: &str, workspace: &str) -> SavedWindow {
        SavedWindow {
            pid,
            class: class.into(),
            title: title.into(),
            workspace: workspace.into(),
            at: [10, 20],
            size: [300, 200],
            floating: false,
            fullscreen: 0,
        }
    }

    fn live(pid: i64, class: &str, title: &str) -> LiveWindow {
        LiveWindow {
            address: "0x1".into(),
            pid,
            class: class.into(),
            title: title.into(),
            workspace: "1".into(),
            at: [0, 0],
            size: [100, 100],
            floating: false,
            fullscreen: 0,
        }
    }

    #[test]
    fn matches_by_pid_title_and_class() {
        let saved = vec![
            saved(10, "kitty", "Terminal", "1"),
            saved(20, "chromium", "Docs", "2"),
            saved(30, "kitty", "Other", "3"),
            saved(40, "gone", "Gone", "4"),
        ];
        let live = vec![
            live(99, "chromium", "Docs"), // same title/class, different pid
            live(10, "kitty", "Changed title"), // same pid/class
            live(77, "kitty", "Other"), // same title/class
        ];
        let picks = match_windows(&saved, &live);
        assert_eq!(picks, vec![Some(1), Some(0), Some(2), None]);
    }

    #[test]
    fn workspace_target_formats() {
        assert_eq!(workspace_target("3"), "3");
        assert_eq!(workspace_target("web"), "name:web");
        assert_eq!(workspace_target("special:scratch"), "special:scratch");
        assert_eq!(workspace_target(""), "1");
    }

    #[test]
    fn overflow_goes_to_next_unused_workspace() {
        let used: HashSet<i64> = [1, 2].into_iter().collect();
        assert_eq!(overflow_target("1", &used), "3");
        assert_eq!(overflow_target("2", &used), "3");
        let used: HashSet<i64> = [1, 3].into_iter().collect();
        assert_eq!(overflow_target("1", &used), "2");
        assert_eq!(overflow_target("3", &used), "4");
        assert_eq!(overflow_target("name:web", &HashSet::new()), "2");
    }

    #[test]
    fn matches_duplicate_classes_one_to_one() {
        let saved = vec![saved(1, "kitty", "a", "1"), saved(2, "kitty", "b", "1")];
        let live = vec![live(5, "kitty", "x"), live(6, "kitty", "y")];
        let picks = match_windows(&saved, &live);
        assert_eq!(picks, vec![Some(0), Some(1)]);
    }
}

use super::*;
use eframe::egui;
use layout::{action_cell, choose, primary, tr};
use quant::workshop::{Scan, duplicates};

#[derive(Default)]
pub struct Files {
    root: Option<PathBuf>,
    mode: String,
    scan: Arc<Mutex<Option<Scan>>>,
    source: String,
    destination: String,
    filter: String,
}
#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn shell(target: &str, args: &str) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let status = ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(target).as_ptr(),
            wide(args).as_ptr(),
            std::ptr::null(),
            1,
        );
        return status as isize > 32;
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        let target = if target == "shell:RecycleBinFolder" {
            "trash:///"
        } else if target.starts_with("shell:") {
            return false;
        } else {
            target
        };
        std::process::Command::new("xdg-open")
            .arg(target)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
    }
}
/// Mounted writable filesystems offered to the recovery tool.
#[cfg(not(windows))]
fn linux_drives() -> Vec<(String, String)> {
    let Ok(text) = fs::read_to_string("/proc/mounts") else { return vec![] };
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(dev), Some(point), Some(kind)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if !dev.starts_with('/') || matches!(kind, "proc" | "sysfs" | "devtmpfs" | "tmpfs" | "devpts" | "cgroup2" | "overlay" | "squashfs" | "fuse.portal" | "autofs") {
            continue;
        }
        if point == "/" || point.starts_with("/media") || point.starts_with("/mnt") || point.starts_with("/run/media") || point.starts_with("/home") {
            if !out.iter().any(|(p, _)| p == point) {
                out.push((point.to_owned(), format!("{point} ({kind})")));
            }
        }
    }
    if out.is_empty() {
        out.push(("/".into(), "/ (root)".into()));
    }
    out
}
fn arguments(src: &str, dst: &str, filter: &str) -> Option<String> {
    let drive = |v: &str| matches!(v.as_bytes(), [b'A'..=b'Z', b':']);
    if !drive(src) || !drive(dst) || src == dst {
        return None;
    }
    let mut args = format!("{src} {dst} /extensive");
    let extensions: &[&str] = match filter {
        "images" => &["jpg", "jpeg", "png", "webp", "heic", "raw"],
        "video" => &["mp4", "mkv", "mov", "avi", "webm"],
        "documents" => &["pdf", "docx", "xlsx", "pptx", "txt", "zip"],
        "audio" => &["mp3", "wav", "flac", "m4a"],
        "all" => &[],
        _ => return None,
    };
    for ext in extensions {
        args.push_str(&format!(" /n *.{ext}"))
    }
    Some(args)
}
impl App {
    pub fn restore_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let s = &mut self.rescue;
        #[cfg(windows)]
        let drives: Vec<_> = {
            use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
            let mask = unsafe { GetLogicalDrives() };
            (0..26)
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| format!("{}:", (b'A' + i) as char))
                .filter(|v| {
                    matches!(
                        unsafe { GetDriveTypeW(wide(&format!("{v}\\")).as_ptr()) },
                        2 | 3
                    )
                })
                .map(|d| (d.clone(), d))
                .collect()
        };
        #[cfg(not(windows))]
        let drives = linux_drives();
        if !drives.iter().any(|(v, _)| v == &s.source) {
            s.source = drives.first().map(|d| d.0.clone()).unwrap_or_default()
        }
        ui.label(tr(
            en,
            "Na zdrojový disk nic neukládej. Přepsaná data už nelze obnovit.",
            "Stop writing to the source drive. Overwritten data cannot be recovered.",
        ));
        choose(
            ui,
            "from",
            tr(en, "Hledat na", "Search on"),
            &mut s.source,
            &drives,
        );
        let targets: Vec<_> = drives.into_iter().filter(|(v, _)| v != &s.source).collect();
        if !targets.iter().any(|(v, _)| v == &s.destination) {
            s.destination = targets.first().map(|d| d.0.clone()).unwrap_or_default()
        }
        if targets.is_empty() {
            ui.label(tr(
                en,
                "Připoj jinou jednotku pro obnovené soubory, třeba externí disk.",
                "Connect another drive for recovered files, such as a USB drive.",
            ));
        } else {
            choose(
                ui,
                "to",
                tr(en, "Obnovit na", "Recover to"),
                &mut s.destination,
                &targets,
            );
        }
        if s.filter.is_empty() {
            s.filter = "images".into()
        }
        let filters = [
            ("images", tr(en, "Fotky", "Photos")),
            ("video", "Video"),
            ("documents", tr(en, "Dokumenty", "Documents")),
            ("audio", "Audio"),
            ("all", tr(en, "Vše", "All")),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()));
        choose(
            ui,
            "filter",
            tr(en, "Typ souborů", "File types"),
            &mut s.filter,
            &filters,
        );
        #[cfg(windows)]
        let alias = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
            .join("Microsoft/WindowsApps/winfr.exe");
        #[cfg(not(windows))]
        let alias = PathBuf::from("/usr/bin/winfr");
        let installed = fs::symlink_metadata(&alias).is_ok();
        if !installed {
            ui.label(tr(en,"Je potřeba Windows File Recovery. Instalace na zdrojový disk může přepsat data.","Windows File Recovery is required. Installing it on the source drive may overwrite data."));
            if primary(
                ui,
                tr(en, "Otevřít Microsoft Store", "Open Microsoft Store"),
            ) {
                shell("https://apps.microsoft.com/detail/9n26s50ln705", "");
            }
        }
        if let Some(args) = arguments(&s.source, &s.destination, &s.filter) {
            ui.label(tr(en,"Hledání potvrdíš ve Windows File Recovery. Pokud se nespustí, vlož příkaz do Terminálu správce.","Confirm the scan in Windows File Recovery. If launch fails, paste the command in an administrator terminal."));
            ui.monospace(format!("winfr {args}"));
            if installed
                && primary(
                    ui,
                    tr(
                        en,
                        "Spustit Windows File Recovery",
                        "Start Windows File Recovery",
                    ),
                )
                && !shell(&alias.to_string_lossy(), &args)
            {
                self.notice = tr(
                    en,
                    "Spuštění se nezdařilo. Použij Terminál správce.",
                    "Launch failed. Use an administrator terminal.",
                )
                .into();
            }
            if action_cell(ui, tr(en, "Kopírovat příkaz", "Copy command"), false) {
                ui.ctx().copy_text(format!("winfr {args}"))
            }
        }
        if action_cell(ui, tr(en, "Otevřít koš", "Open Recycle Bin"), false) {
            shell("shell:RecycleBinFolder", "");
        }
    }
    pub fn duplicate_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let s = &mut self.rescue;
        let mut start = None;
        ui.add_enabled_ui(!self.busy, |ui| {
            if action_cell(ui, tr(en, "Vybrat složku", "Choose folder"), false)
                && let Some(root) = rfd::FileDialog::new().pick_folder()
            {
                s.root = Some(root);
                s.scan = Default::default();
            }
            if let Some(p) = &s.root {
                ui.add(egui::Label::new(p.display().to_string()).truncate())
                    .on_hover_text(p.display().to_string());
            }
            if s.mode.is_empty() {
                s.mode = "exact".into()
            }
            let choices = [
                ("exact", tr(en, "Přesné kopie", "Exact copies")),
                ("similar", tr(en, "I podobné", "Include similar")),
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()));
            let before = s.mode.clone();
            choose(ui, "comparison", "", &mut s.mode, &choices);
            if before != s.mode {
                s.scan = Default::default();
            }
            ui.label(tr(
 en,
 "Přesné kopie podle SHA-256. Podobnost fotek a videí je odhad. Nic se nemaže.",
 "Exact copies use SHA-256. Photo and video similarity is approximate. Nothing is deleted.",
 ));
            if let Some(root) = &s.root
                && primary(ui, tr(en, "Porovnat soubory", "Compare files"))
            {
                s.scan = Default::default();
                start = Some((root.clone(), s.mode == "similar", s.scan.clone()));
            }
        });
        if let Some((root, near, shared)) = start {
            self.work(move |cancel| match duplicates(&root, near, cancel) {
                Ok(report) => {
                    *shared.lock().unwrap() = Some(report);
                    (vec![], String::new())
                }
                Err(e) => (vec![], e),
            });
            return;
        }
        let report = s.scan.lock().unwrap();
        if let Some(r) = &*report {
            ui.label(format!(
                "{} {}   ·   {} {}   ·   {} {}",
                tr(en, "Souborů", "Files"),
                r.checked,
                tr(en, "Skupin", "Groups"),
                r.groups.len(),
                tr(en, "Přeskočeno", "Skipped"),
                r.skipped
            ));
            for (idx, (exact, paths)) in r.groups.iter().enumerate() {
                ui.separator();
                ui.strong(format!(
                    "{} {}  ·  {}",
                    if *exact {
                        tr(en, "Shoda", "Exact")
                    } else {
                        tr(en, "Podobné", "Similar")
                    },
                    idx + 1,
                    paths.len()
                ));
                for p in paths {
                    if ui
                        .add(
                            egui::Button::new(p.display().to_string())
                                .truncate()
                                .min_size(vec2(ui.available_width(), 30.)),
                        )
                        .on_hover_text(p.display().to_string())
                        .clicked()
                    {
                        if let Err(e) = system::explore(p, true) {
                            self.notice = e;
                        }
                    }
                }
            }
        }
    }
}
#[test]
fn recovery_arguments() {
    assert!(arguments("C:", "C:", "all").is_none());
    assert!(arguments("C:", "invalid", "all").is_none());
    assert!(
        arguments("C:", "E:", "video")
            .unwrap()
            .starts_with("C: E: /extensive /n *.mp4")
    );
}

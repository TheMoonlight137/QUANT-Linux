use super::*;
use layout::{green, PANEL, tr};
const VERSION: &str = env!("CARGO_PKG_VERSION");
#[derive(Default)]
pub struct Panel {
    task: Option<(mpsc::Receiver<String>, bool)>,
    last: Option<Instant>,
    message: Option<String>,
    dismissed: String,
    transfer: Option<mpsc::Receiver<Option<tempfile::TempDir>>>,
    progress: Arc<std::sync::atomic::AtomicUsize>,
    ready: Option<tempfile::TempDir>,
    failed: bool,
    pub installing: bool,
    /// Shows once after an update that this version is installed.
    pub updated: bool,
}
/// What changed in this version, shown once after the update.
const NEWS: [(&str, &str); 4] = [
    ("Klipování zatěžuje video enkodér grafiky NVIDIA asi o třetinu méně. FPS mimo hru ho sníží ještě víc.", "Clipping puts about a third less load on the NVIDIA video encoder. FPS outside games lowers it further."),
    ("Nový nástroj Snímek obrazovky: oblast, okno, celá obrazovka nebo barva pixelu.", "New Screenshot tool: an area, a window, the whole screen or a pixel colour."),
    ("Plynulejší animace. V Nastavení → Vzhled změníš jejich rychlost, barvu, pořadí nástrojů i úvodní stránku.", "Smoother animations. Settings → Look changes their speed, the colour, the tool order and the start page."),
    ("Pravým tlačítkem skryješ nástroje, které nepoužíváš.", "Right-click a tool to hide it."),
];
fn version(s: &str) -> Option<[u32; 3]> {
    let v = s.strip_prefix('v').unwrap_or(s);
    let mut parts = v.split('.');
    let mut a = [0; 3];
    for x in &mut a {
        let p = parts.next()?;
        if !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *x = p.parse().ok()?;
    }
    parts.next().is_none().then_some(a)
}
fn feed() -> std::process::Command {
    let mut cmd = engine::hidden(std::process::Command::new(engine::tool("node.exe")));
    cmd.args(["-e", include_str!("../ui/update.cjs")])
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_PATH");
    cmd
}
pub fn clear_staged() {
    let name: String = read("update-stage");
    if name.len() != 12
        || !name.starts_with("QUANT-")
        || !name[6..].bytes().all(|c| c.is_ascii_alphanumeric())
    {
        return;
    }
    let path = std::env::temp_dir().join(name);
    let staged = fs::symlink_metadata(&path).is_ok_and(|m| {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            m.is_dir() && m.file_attributes() & 0x400 == 0
        }
        #[cfg(not(windows))]
        {
            m.is_dir()
        }
    });
    if !staged {
        return;
    }
    for file in ["QUANT-Setup.exe", "QUANT-Setup.msi"] {
        let _ = fs::remove_file(path.join(file));
    }
    if fs::remove_dir(path).is_ok() {
        let _ = fs::remove_file(dir().join("update-stage.json"));
    }
}
impl Panel {
    pub fn status(&self, en: bool) -> &'static str {
        if self.task.is_some() {
            tr(en, "Kontroluji…", "Checking…")
        } else if version(&self.dismissed) > version(VERSION) {
            tr(en, "Aktualizace", "Update available")
        } else {
            tr(en, "Ověřit verzi", "Check now")
        }
    }
    fn download(&mut self, tag: String, ctx: Context) {
        let (tx, rx) = mpsc::channel();
        self.transfer = Some(rx);
        self.failed = false;
        self.progress.store(0, SeqCst);
        let progress = self.progress.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            let run = || -> Option<tempfile::TempDir> {
                let temp = tempfile::Builder::new().prefix("QUANT-").tempdir().ok()?;
                let mut child = feed()
                    .arg(tag)
                    .arg(temp.path())
                    .stdout(std::process::Stdio::piped())
                    .spawn()
                    .ok()?;
                for value in std::io::BufReader::new(child.stdout.take()?)
                    .lines()
                    .map_while(|line| line.ok())
                {
                    if let Ok(p) = value.parse::<usize>() {
                        progress.store(p.min(100), SeqCst);
                        ctx.request_repaint();
                    }
                }
                (child.wait().ok()?.success()
                    && temp.path().join("QUANT-Setup.exe").is_file()
                    && temp.path().join("QUANT-Setup.msi").is_file())
                .then_some(temp)
            };
            let _ = tx.send(run());
            ctx.request_repaint();
        });
    }
    pub fn check(&mut self, ctx: Context, manual: bool) {
        if let Some((_, m)) = &mut self.task {
            *m |= manual;
            return;
        }
        self.last = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.task = Some((rx, manual));
        std::thread::spawn(move || {
            let result = feed()
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_default();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub fn tick(&mut self, ctx: &Context, en: bool, auto: bool, busy: bool) {
        if self.installing {
            return;
        }
        if self.updated {
            let t = |a, b| tr(en, a, b);
            let modal = Modal::new(Id::new("quant-updated"))
                .frame(Frame::new().fill(PANEL).corner_radius(13).inner_margin(18))
                .show(ctx, |ui| {
                    let screen = ui.ctx().screen_rect().size();
                    ui.set_width(320_f32.min(screen.x - 70.));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("✔").color(green()).size(20.));
                        ui.heading(format!("{} {VERSION}", t("Aktualizováno na", "Updated to")));
                    });
                    ui.add_space(4.);
                    ui.label(t("QUANT je nainstalovaný a běží. Co je nového:", "QUANT is installed and running. What's new:"));
                    ui.add_space(6.);
                    ScrollArea::vertical().max_height(screen.y - 170.).show(ui, |ui| {
                        for (cs, en_) in NEWS {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("•").color(green()));
                                ui.label(if en { en_ } else { cs });
                            });
                        }
                    });
                    ui.add_space(10.);
                    ui.add(Button::new(RichText::new(t("Super", "Great")).color(Color32::BLACK)).fill(green()))
                        .clicked()
                });
            if modal.inner || modal.should_close() {
                self.updated = false;
            }
            return;
        }
        if let Some(rx) = &self.transfer {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                result => {
                    self.ready = result.ok().flatten();
                    self.failed = self.ready.is_none();
                    self.transfer = None;
                }
            }
        }
        if !busy && let Some(temp) = self.ready.take() {
            #[cfg(windows)]
            {
                let exe = temp.path().join("QUANT-Setup.exe");
                if std::process::Command::new(exe)
                    .current_dir(temp.path())
                    .args(["/passive", "/norestart"])
                    .spawn()
                    .is_ok()
                {
                    // Remember only the randomly named staging directory. Never
                    // remove arbitrary directories or files from the temp root.
                    let folder = temp.keep();
                    if let Some(name) = folder.file_name().and_then(|n| n.to_str()) {
                        let _ = write("update-stage", &name);
                    }
                    self.installing = true;
                    return;
                }
            }
            // The published installers are Windows packages; a Linux build
            // cannot execute them. Report the failed launch without running them.
            #[cfg(not(windows))]
            drop(temp);
            self.failed = true;
        }
        if auto && self.message.is_none() {
            let period = Duration::from_secs(86400);
            if self.last.is_none_or(|t| t.elapsed() >= period) {
                self.check(ctx.clone(), false)
            }
            if let Some(t) = self.last {
                ctx.request_repaint_after(period.saturating_sub(t.elapsed()));
            }
        }
        if let Some((rx, manual)) = &self.task
            && let Ok(tag) = rx.try_recv()
        {
            if *manual || (auto && version(&tag) > version(VERSION) && tag != self.dismissed) {
                self.message = Some(tag)
            }
            self.task = None;
        }
        let Some(tag) = self.message.clone() else {
            return;
        };
        if ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        let t = |a, b| tr(en, a, b);
        let newer = version(&tag) > version(VERSION);
        let error = version(&tag).is_none();
        let mut close = false;
        let modal = Modal::new(Id::new("quant-update"))
            .frame(Frame::new().fill(PANEL).corner_radius(13).inner_margin(16))
            .show(ctx, |ui| {
                ui.set_width(290.);
                ui.heading(if newer {
                    format!("QUANT {tag}")
                } else {
                    format!("QUANT {VERSION}")
                });
                ui.add_space(6.);
                if self.transfer.is_some(){
                    ui.label(t("Stahuji a ověřuji aktualizaci…","Downloading and verifying…"));
                    ui.add(ProgressBar::new(self.progress.load(SeqCst) as f32/100.).show_percentage());
                    return;
                }
                ui.label(if self.failed{
                    t("Stažení, ověření nebo spuštění selhalo. Zkus to znovu.","Download, verification or launch failed. Try again.")
                }else if newer && busy{
                    t("Nejdřív dokonči nahrávání nebo probíhající úlohu.","Finish recording or the active task first.")
                }else if newer {
                    t(
                        "QUANT stáhne a ověří instalátor, zavře se a nainstaluje novou verzi. Pak se sám znovu otevře a ukáže, co je nového. Neuložená historie klipů se vymaže.",
                        "QUANT will download and verify the installer, close and install the new version. Then it reopens on its own and shows what's new. Unsaved clip history will be lost.",
                    )
                } else if error {
                    t(
                        "Kontrola selhala. Ověř připojení a přístup k vydáním na GitHubu.",
                        "Check your connection and access to GitHub Releases.",
                    )
                } else {
                    t("Máš aktuální verzi.", "You're up to date.")
                });
                ui.add_space(10.);
                ui.horizontal_wrapped(|ui| {
                    if newer && !busy
                        && ui
                            .add(
                                Button::new(
                                    RichText::new(t("Aktualizovat", "Update now")).color(Color32::BLACK),
                                )
                                .fill(green()),
                            )
                            .clicked()
                    {
                        self.download(tag.clone(),ctx.clone());
                    }
                    if error || self.failed {
                        ui.hyperlink_to(
                            "GitHub Releases",
                            "https://github.com/noqter/QUANT/releases/latest",
                        );
                    }
                    close |= ui
                        .button(if newer { t("Později", "Later") } else { "OK" })
                        .clicked();
                });
            });
        if self.transfer.is_none() && (close || modal.should_close()) {
            self.ready = None;
            self.failed = false;
            self.dismissed = tag;
            self.message = None;
        }
    }
}
#[test]
fn stable_versions() {
    assert!(version("v1.10.0") > version("1.9.9"));
    for s in ["1.9.0-beta", "2.1", "v.3.4", "2.0.0.1"] {
        assert_eq!(version(s), None)
    }
}

#[test]
fn update_prompt_is_localized_and_blocks_busy_install() {
    for en in [true, false] {
        let ctx = Context::default();
        let mut p = Panel::default();
        p.message = Some("v99.0.0".into());
        for busy in [true, false] {
            let mut labels = String::new();
            for _ in 0..3 {
                let output = ctx.run(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(476., 300.))),
                        ..Default::default()
                    },
                    |ctx| p.tick(ctx, en, false, busy),
                );
                for s in output.shapes {
                    if let eframe::egui::Shape::Text(x) = s.shape {
                        labels.push_str(x.galley.text());
                        assert!(x.galley.size().x < 300.);
                    }
                }
            }
            assert!(labels.contains("99.0.0"));
            assert_eq!(
                labels.contains(if en { "Update now" } else { "Aktualizovat" }),
                !busy
            );
        }
    }
}

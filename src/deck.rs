use super::*;
use layout::{green, tr};
use suite::button;

const ACTIONS: [(&str, &str, &str, &str); 13] = [
    ("clip", "Uložit klip", "Save clip", "✂"),
    ("record", "Nahrávání", "Record", "●"),
    ("replay", "Klipy", "Clips", "↺"),
    ("mic", "Mikrofon", "Microphone", "●"),
    ("prev", "Předchozí", "Previous", "◀◀"),
    ("play", "Přehrát", "Play", "▶ II"),
    ("next", "Další", "Next", "▶▶"),
    ("less", "Tišeji", "Quieter", "−"),
    ("more", "Hlasitěji", "Louder", "+"),
    ("app-", "Aplikace −", "App volume −", "−"),
    ("app+", "Aplikace +", "App volume +", "+"),
    ("launch", "Spustit program", "Launch app", "↗"),
    ("pulse", "Snímek Pulse", "Pulse snapshot", "~"),
];
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct KeySpec {
    action: String,
    name: String,
    icon: String,
    target: String,
}
impl KeySpec {
    fn new(index: usize) -> Self {
        Self {
            action: ACTIONS[index].0.into(),
            name: String::new(),
            icon: ACTIONS[index].3.into(),
            target: String::new(),
        }
    }
    fn label(&self, en: bool) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        ACTIONS
            .iter()
            .find(|a| a.0 == self.action)
            .map(|a| tr(en, a.1, a.2))
            .unwrap_or("?")
            .into()
    }
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Page {
    name: String,
    trigger: String,
    keys: Vec<KeySpec>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pages: Vec<Page>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            pages: vec![Page {
                name: "QUANT".into(),
                trigger: String::new(),
                keys: [0, 1, 2, 7, 3, 8, 4, 5, 6].map(KeySpec::new).to_vec(),
            }],
        }
    }
}
#[derive(Default)]
pub struct Editor {
    page: usize,
    slot: usize,
}
impl Editor {
    pub fn edit(&mut self, ui: &mut Ui, en: bool, c: &mut Config) {
        let t = |a, b| tr(en, a, b);
        if c.pages.is_empty() {
            *c = Config::default()
        }
        self.page = self.page.min(c.pages.len() - 1);
        let mut current = self.page.to_string();
        let list = c
            .pages
            .iter()
            .enumerate()
            .map(|(i, p)| (i.to_string(), p.name.clone()))
            .collect::<Vec<_>>();
        let r = ui.allocate_space(vec2(ui.available_width(), 31.)).1;
        controls::combo(
            ui,
            r.with_max_x(r.right() - 100.),
            "deck-profile",
            "",
            &mut current,
            &list,
        );
        self.page = current.parse().unwrap_or_default();
        if controls::choice(
            ui,
            r.with_min_x(r.right() - 94.),
            t("+ Profil", "+ Profile"),
            false,
        )
        .clicked()
            && c.pages.len() < 12
        {
            let mut clone = c.pages[self.page].clone();
            clone.name = format!("{} {}", t("Profil", "Profile"), c.pages.len() + 1);
            clone.trigger.clear();
            self.page = c.pages.len();
            c.pages.push(clone);
        }
        let page = &mut c.pages[self.page];
        ui.add(
            TextEdit::singleline(&mut page.name)
                .char_limit(26)
                .hint_text(t("Název profilu", "Profile name"))
                .desired_width(f32::INFINITY),
        );
        if self.page > 0 {
            ui.label(t(
                "Automaticky při aktivní aplikaci",
                "Activate with foreground app",
            ));
            ui.add(
                TextEdit::singleline(&mut page.trigger)
                    .hint_text("game.exe")
                    .char_limit(120)
                    .desired_width(f32::INFINITY),
            );
        }
        if page.keys.is_empty() {
            page.keys.push(KeySpec::new(0))
        }
        self.slot = self.slot.min(page.keys.len() - 1);
        for (row, keys) in page.keys.chunks(3).enumerate() {
            ui.columns(3, |cols| {
                for (i, k) in keys.iter().enumerate() {
                    let id = row * 3 + i;
                    let col = &mut cols[i];
                    let w = col.available_width();
                    let (r, res) = col.allocate_exact_size(vec2(w, 64.), Sense::click());
                    let p = col.painter();
                    let active = self.slot == id;
                    let accent = match k.action.as_str() {
                        "record" => Color32::from_rgb(255, 132, 142),
                        "mic" | "more" | "less" | "app+" | "app-" => {
                            Color32::from_rgb(167, 177, 255)
                        }
                        _ => green(),
                    };
                    p.rect_filled(
                        r,
                        12,
                        if active {
                            layout::FIELD.lerp_to_gamma(accent, 0.12)
                        } else if res.hovered() {
                            layout::LINE
                        } else {
                            layout::FIELD
                        },
                    );
                    if active {
                        p.rect_stroke(r, 12, Stroke::new(1_f32, accent), StrokeKind::Inside);
                    }
                    p.text(
                        r.center() - vec2(0., 11.),
                        Align2::CENTER_CENTER,
                        &k.icon,
                        controls::font(17., true),
                        accent,
                    );
                    let name = k.label(en);
                    let g = controls::single_line(
                        col,
                        &name,
                        controls::font(12., true),
                        layout::TEXT,
                        w - 6.,
                    );
                    if g.elided {
                        controls::tooltip(&res, &name);
                    }
                    p.galley(r.center() + vec2(-g.size().x / 2., 5.), g, layout::TEXT);
                    if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.slot = id;
                    }
                }
            });
        }
        ui.columns(2, |cols| {
            if button(&mut cols[0], t("+ Tlačítko", "+ Button"), false) && page.keys.len() < 18 {
                self.slot = page.keys.len();
                page.keys.push(KeySpec::new(0));
            }
            if button(&mut cols[1], t("Odebrat", "Remove"), false) && page.keys.len() > 1 {
                page.keys.remove(self.slot);
                self.slot = self.slot.min(page.keys.len() - 1);
            }
        });
        ui.columns(2, |cols| {
            if button(&mut cols[0], t("← Posunout", "← Move"), false) && self.slot > 0 {
                page.keys.swap(self.slot, self.slot - 1);
                self.slot -= 1;
            }
            if button(&mut cols[1], t("Posunout →", "Move →"), false)
                && self.slot + 1 < page.keys.len()
            {
                page.keys.swap(self.slot, self.slot + 1);
                self.slot += 1;
            }
        });
        let k = &mut page.keys[self.slot];
        let choices = ACTIONS
            .iter()
            .map(|a| (a.0.to_owned(), tr(en, a.1, a.2).to_owned()))
            .collect::<Vec<_>>();
        let old = k.action.clone();
        let r = ui.allocate_space(vec2(ui.available_width(), 33.)).1;
        controls::combo(ui, r, "deck-action", "", &mut k.action, &choices);
        if old != k.action
            && let Some(i) = ACTIONS.iter().position(|a| a.0 == k.action)
        {
            *k = KeySpec::new(i);
        }
        ui.horizontal(|ui| {
            ui.add(
                TextEdit::singleline(&mut k.icon)
                    .char_limit(4)
                    .desired_width(46.),
            );
            ui.add(
                TextEdit::singleline(&mut k.name)
                    .char_limit(22)
                    .hint_text(t("Vlastní název", "Custom label"))
                    .desired_width(ui.available_width() - 12.),
            );
        });
        if k.action == "pulse" {
            controls::hint(
                ui,
                t(
                    "Nejdřív zapni měření v Pulse.",
                    "Enable monitoring in Pulse first.",
                ),
            );
        }
        if k.action == "launch" {
            if button(ui, t("Vybrat program (.exe)", "Choose app (.exe)"), false)
                && let Some(exe) = rfd::FileDialog::new()
                    .add_filter("Windows", &["exe"])
                    .pick_file()
            {
                k.target = exe.to_string_lossy().into();
                k.name = exe.file_stem().unwrap_or_default().to_string_lossy().into();
            }
            ui.add(Label::new(&k.target).truncate())
                .on_hover_text(&k.target);
        } else if matches!(k.action.as_str(), "app+" | "app-") {
            ui.add(
                TextEdit::singleline(&mut k.target)
                    .hint_text("Discord.exe")
                    .char_limit(120)
                    .desired_width(f32::INFINITY),
            );
        }
        if self.page > 0 && ui.button(t("Odstranit profil", "Remove profile")).clicked() {
            c.pages.remove(self.page);
            self.page = 0;
        }
        ui.colored_label(
            green(),
            t(
                "Rozložení se uloží na tomto PC.",
                "Layout saved on this PC.",
            ),
        );
    }
}
fn foreground() -> String {
    #[cfg(windows)]
    {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
        return capture::image(pid)
            .and_then(|path| {
                Path::new(&path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into())
            })
            .unwrap_or_default();
    }
    #[cfg(not(windows))]
    {
        let title = std::process::Command::new("hyprctl")
            .args(["activewindow", "-j"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
            .and_then(|v| {
                v["class"]
                    .as_str()
                    .or_else(|| v["initialClass"].as_str())
                    .map(|s| s.to_owned())
            })
            .unwrap_or_default();
        if !title.is_empty() && title != "quant" && title != "QUANT" {
            title
        } else {
            String::new()
        }
    }
}
impl Config {
    fn current(&self, exe: &str) -> usize {
        self.pages
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, p)| {
                !p.trigger.trim().is_empty() && p.trigger.trim().eq_ignore_ascii_case(exe)
            })
            .map(|(i, _)| i)
            .unwrap_or_default()
    }
    fn key(&self, request: &V, exe: &str) -> Option<&KeySpec> {
        let page = request["page"].as_u64()? as usize;
        if page != self.current(exe) {
            return None;
        }
        self.pages
            .get(page)?
            .keys
            .get(request["slot"].as_u64()? as usize)
    }
    fn snapshot(&self, app: &AppHandle, en: bool, exe: &str, feedback: &str) -> V {
        let i = self.current(exe);
        let Some(p) = self.pages.get(i) else {
            return V::Null;
        };
        let v = app.hub.view();
        let keys = p
            .keys
            .iter()
            .map(|k| {
                json!({"name":k.label(en),"icon":k.icon,
            "active":(k.action=="record"&&v.recording)||(k.action=="replay"&&v.replay)})
            })
            .collect::<Vec<_>>();
        json!({"page":i,"title":p.name,"keys":keys,"feedback":feedback})
    }
}
pub struct Session {
    pub config: Config,
    pub app: AppHandle,
    pub en: bool,
    pub events: mpsc::Receiver<V>,
    pub pulse: bool,
}
impl Session {
    pub fn run(self, live: Arc<AtomicBool>, tx: mpsc::SyncSender<V>) {
        let mut feedback = String::new();
        let mut last = V::Null;
        let mut press = None;
        while live.load(SeqCst) {
            let next = self
                .config
                .snapshot(&self.app, self.en, &foreground(), &feedback);
            if next != last && tx.try_send(json!({"deck":next})).is_ok() {
                last = next
            }
            match self.events.recv_timeout(Duration::from_millis(450)) {
                Ok(msg) if live.load(SeqCst) => {
                    let now = Instant::now();
                    if press.is_some_and(|at| now.duration_since(at) < Duration::from_millis(220)) {
                        continue;
                    }
                    press = Some(now);
                    feedback = match self.config.key(&msg, &foreground()) {
                        Some(k) if k.action == "pulse" && !self.pulse => {
                            tr(self.en, "Zapni Pulse", "Enable Pulse").into()
                        }
                        Some(k) => perform(&self.app, k).unwrap_or_else(|e| format!("× {e}")),
                        None => tr(self.en, "Profil se změnil", "Profile changed").into(),
                    };
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                _ => break,
            }
        }
    }
}
fn perform(app: &AppHandle, k: &KeySpec) -> Result<String> {
    match k.action.as_str() {
        "record" | "replay" | "clip" => capture::dispatch(app, &k.action)?,
        "mic" | "app+" | "app-" => {
            return mixer::deck_change(
                &k.target,
                match k.action.as_str() {
                    "app+" => 5,
                    "app-" => -5,
                    _ => 0,
                },
            )
            .map_err(err);
        }
        "play" | "more" | "less" | "next" | "prev" => connect::media(&k.action),
        "launch" => {
            let path = Path::new(&k.target);
            if !path.is_absolute()
                || !path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                || !path.is_file()
            {
                return Err("EXE".into());
            }
            std::process::Command::new(path).spawn().map_err(err)?;
        }
        "pulse" => app.emit("deck-pulse", true)?,
        _ => return Err("Action".into()),
    }
    Ok(format!("✓  {}", k.action))
}
#[test]
fn deck_only_resolves_local_keys_in_current_profile() {
    let mut c = Config::default();
    let mut page = c.pages[0].clone();
    page.trigger = "game.exe".into();
    c.pages.push(page);
    let req = json!({"page":0,"slot":0,"action":"launch","target":"not-an-app.exe"});
    assert_eq!(c.key(&req, "x.exe").unwrap().action, "clip");
    assert!(c.key(&req, "GAME.exe").is_none());
    assert!(c.key(&json!({"page":0,"slot":500}), "x.exe").is_none());
    #[cfg(windows)]
    assert!(
        !c.snapshot(&headless::mock().a, true, "x.exe", "")
            .to_string()
            .contains("target")
    );
}

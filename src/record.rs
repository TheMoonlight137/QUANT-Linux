use super::*;
use controls::{dropdown, font, hint, number, place, row, setting, switch, tabs};
use layout::*;
#[derive(Default)]
pub struct Panel {
    pub sources: Option<capture::Sources>,
    pub tab: usize,
    pub keys_page: bool,
    pub status_page: bool,
    pub look_page: bool,
    pub advanced: bool,
    pub clip_advanced: bool,
    pub(super) draft: capture::Options,
    listen: Option<usize>,
    note: String,
    reports: HashMap<String, String>,
    pub(super) private_note: bool,
    report: Option<usize>,
    needs_keys: bool,
    pub needs_source: bool,
}
const REPORTS: &str = "https://github.com/noqter/QUANT/issues";

// The public draft is deliberately separate from private notes and file paths.
fn issue_url(id: &str, title: &str, description: &str) -> Option<String> {
    let description = description.trim();
    if description.is_empty() {
        return None;
    }
    let mut url = url::Url::parse(&format!("{REPORTS}/new")).ok()?;
    let body = format!("QUANT {} · Windows x64 · `{id}`\n\n{description}", env!("CARGO_PKG_VERSION"));
    let summary: String = description.lines().next()?.chars().take(65).collect();
    url.query_pairs_mut()
        .append_pair("title", &format!("[QUANT] {title} — {summary}"))
        .append_pair("body", &body);
    (url.as_str().len() <= 1900).then(|| url.into())
}

#[test]
fn report_link_is_scoped_and_encoded() {
    let text = "Pád & chyba #4?\nPotíže + 100% &labels=admin";
    let link = issue_url("capture", "Nahrávání", text).unwrap();
    let url = url::Url::parse(&link).unwrap();
    assert_eq!(url.host_str(), Some("github.com"));
    assert_eq!(url.path(), "/noqter/QUANT/issues/new");
    let query: HashMap<_, _> = url.query_pairs().collect();
    assert_eq!(query.len(), 2);
    assert!(query["title"].starts_with("[QUANT] Nahrávání"));
    assert!(query["body"].ends_with(text));
    assert!(query["body"].contains(env!("CARGO_PKG_VERSION")));
    assert!(issue_url("x", "Test", "  ").is_none());
    assert!(issue_url("x", "Test", &"ž".repeat(900)).is_none());
}

/// Encoder and profile codes with readable names. Numbers stay as they are.
fn choice_name(en: bool, code: &str) -> &str {
    match code {
        "auto" => tr(en, "Automaticky", "Automatic"),
        "nvenc" => "NVIDIA H.264",
        "hevc" => "NVIDIA HEVC",
        "amf" => "AMD",
        "qsv" => "Intel",
        "cpu" => tr(en, "Procesor", "Processor"),
        "fast" => tr(en, "Nejmenší zátěž", "Lowest load"),
        "balanced" => tr(en, "Vyvážený", "Balanced"),
        "quality" => tr(en, "Nejlepší kvalita", "Best quality"),
        _ => code,
    }
}
fn pick(ui: &mut Ui, en: bool, name: &str, v: &mut String, choices: &str) {
    dropdown(
        ui,
        name,
        name,
        v,
        &choices
            .split_whitespace()
            .map(|s| (s.into(), choice_name(en, s).into()))
            .collect::<Vec<_>>(),
    )
}
fn keyname(m: u64, key: &str) -> String {
    let mut v = vec![];
    for (i, s) in ["Ctrl", "Alt", "Shift", "Win"].iter().enumerate() {
        if m & (1 << i) != 0 {
            v.push(*s)
        }
    }
    v.push(key);
    v.join("+")
}
fn launch_actions(resume: [bool; 2], was_active: [bool; 2]) -> [bool; 2] {
    [resume[0] && was_active[0], resume[1]]
}

pub(super) fn message(en: bool, code: &str) -> String {
    match code {
        "clean-unavailable" => tr(
            en,
            "Verze bez vodoznaku není dostupná. Zkus Nejlepší dostupné.",
            "No watermark-free version is available. Try Best available.",
        ),
        "cursor" => tr(
            en,
            "Pozici kurzoru nelze přečíst nebo změnit.",
            "Can't read or move the cursor.",
        ),
        "blocked" => tr(
            en,
            "Windows kliknutí zablokoval.",
            "Windows blocked the click.",
        ),
        "screen" => tr(
            en,
            "Bod je mimo dostupnou obrazovku.",
            "Point outside the available screen.",
        ),
        "self" => tr(
            en,
            "Bod míří na QUANT. Přesuň okno stranou.",
            "Point over QUANT. Move the window aside.",
        ),
        "active" => tr(
            en,
            "Autoclicker už běží.",
            "Auto clicker is already running.",
        ),
        "invalid" => tr(
            en,
            "Zkontroluj interval a počet bodů.",
            "Check the interval and point count.",
        ),
        "folder" => tr(
            en,
            "Složku nelze otevřít. Zkontroluj cestu v nastavení.",
            "Can't open folder. Check the output path in Settings.",
        ),
        "invalidName" => tr(
            en,
            "Zadej platný název souboru.",
            "Enter a valid file name.",
        ),
        "exists" => tr(
            en,
            "Tento název už existuje.",
            "This name is already taken.",
        ),
        "renameFailed" => tr(
            en,
            "Přejmenování selhalo. Zavři soubor a zkus to znovu.",
            "Couldn't rename. Close the file and try again.",
        ),
        "clipboard" => tr(
            en,
            "Schránka je obsazená. Zkus to znovu.",
            "Clipboard busy. Try again.",
        ),
        "missing" | "Soubor se změnil nebo už není v knihovně. Obnov seznam." => tr(
            en,
            "Soubor se změnil. Obnov knihovnu.",
            "File changed or missing. Refresh the library.",
        ),
        "Soubor se nepodařilo přesunout do koše." => tr(
            en,
            "Přesun do koše selhal. Zkus soubor zavřít.",
            "Can't recycle file. Close it and try again.",
        ),
        "writeFailed" => tr(
            en,
            "Zápis selhal. Zkontroluj místo na disku.",
            "Can't save. Check free disk space.",
        ),
        "excludeFailed" => tr(
            en,
            "Windows nedokázal skrýt QUANT v záznamu. Vyber konkrétní okno nebo vypni vynechání QUANT.",
            "Windows could not exclude QUANT. Select a window or disable QUANT exclusion.",
        ),
        "desktopDenied" => tr(
            en,
            "Plocha je zamčená nebo nedostupná. Po odemčení se snímání obnoví.",
            "Desktop unavailable. Capture will retry after unlock.",
        ),
        "captureDenied" | "Encoder 0x80070005" => tr(
            en,
            "Windows odmítl přístup (0x80070005). Zkontroluj zdroj a oprávnění snímání.",
            "Windows denied access (0x80070005). Check capture source and permissions.",
        ),
        "timeout" | "displayStalled" => tr(
            en,
            "Obraz není dostupný. Zkontroluj zdroj.",
            "Display unavailable. Check your capture source.",
        ),
        "windowGone" => tr(en, "Vyber okno znovu.", "Select the window again."),
        "warming" => tr(
            en,
            "Klip se připravuje. Zkus to za chvíli.",
            "Getting ready. Try again in a moment.",
        ),
        "replayOff" => tr(
            en,
            "Klipy jsou pozastavené. Obnov je v Nástroje → Klipování.",
            "Clips paused. Resume them in Tools → Clipping.",
        ),
        "asleep" => tr(
            en,
            "Klipy čekají na hru nebo celou obrazovku.",
            "Clips are waiting for a game or fullscreen.",
        ),
        "running" => tr(
            en,
            "Počkej na uložení klipu nebo ukonči nahrávání.",
            "Wait for the clip to save or stop recording.",
        ),
        "saving" => tr(en, "Ukládám předchozí klip.", "Saving the previous clip."),
        "stopping" => tr(en, "Dokončuji záznam.", "Finishing capture."),
        _ => return code.to_owned(),
    }
    .into()
}
impl App {
    pub fn setup(&mut self) {
        self.p.record.normalize_color();
        let mut cfg = self.p.record.clone();
        if cfg.window != 0 {
            self.record.needs_source = true;
            self.record.draft = cfg;
            self.record.draft.window = 0;
            self.notice = tr(
                self.p.en,
                "Znovu vyber okno před spuštěním.",
                "Select the window again before starting.",
            )
            .into();
            return;
        }
        if let Err(e) = capture::capture_setup(self.a.clone(), cfg.clone()) {
            self.record.draft = cfg.clone();
            self.record.needs_keys = true;
            // Keep the remaining shortcuts and the tray action usable if Windows
            // has assigned one of the hotkeys to another app.
            let mut issue = e;
            loop {
                let Some(conflict) = issue.strip_prefix("conflict:") else {
                    self.notice = issue;
                    return;
                };
                let Some(key) = cfg
                    .keys
                    .iter_mut()
                    .find(|k| k.as_str() == conflict && !k.is_empty())
                else {
                    self.notice = issue;
                    return;
                };
                key.clear();
                match capture::capture_setup(self.a.clone(), cfg.clone()) {
                    Ok(()) => break,
                    Err(err) => issue = err,
                }
            }
            if self.p.resume[1] {
                self.action("replay");
            }
            if self.notice.is_empty() {
                self.notice = tr(
                    self.p.en,
                    "Některá zkratka je obsazená. Změň ji v Nastavení → Zkratky.",
                    "Shortcut in use. Change it in Settings → Keybinds.",
                )
                .into();
            }
            return;
        }
        self.record.draft = self.p.record.clone();
        self.record.draft.window = cfg.window;
        let flags = launch_actions(self.p.resume, *self.a.intent.lock().unwrap());
        for (i, key) in ["replay", "record"].into_iter().enumerate() {
            if flags[1 - i] {
                self.action(key)
            }
        }
    }
    pub fn sources(&self) {
        let a = self.a.clone();
        std::thread::spawn(move || {
            let _ = a.emit("sources", capture::capture_sources());
        });
    }
    fn action(&mut self, key: &str) {
        self.notice = capture::dispatch(&self.a, key)
            .err()
            .map(|e| message(self.p.en, &e))
            .unwrap_or_default()
    }
    fn bind(&mut self, s: String) {
        if let Some(i) = self.record.listen.take() {
            self.record.draft.keys[i] = s;
            let _ = capture::keys_pause(self.a.clone(), false);
        }
    }
    pub fn side(&mut self, v: V) {
        self.bind(keyname(
            v[0].as_u64().unwrap_or(0),
            if v[1] == 4 { "Mouse4" } else { "Mouse5" },
        ))
    }
    pub fn cancel_bind(&mut self) {
        if self.record.listen.take().is_some() {
            let _ = capture::keys_pause(self.a.clone(), false);
        }
    }
    /// Shows a shortcut and opens Keybinds to record a new one.
    pub fn key_row(&mut self, ui: &mut Ui, label: &str, index: usize) {
        let width = if self.p.compact { 150. } else { 210. };
        let (_, area) = row(ui, label, "", width, false);
        let key = match self.record.draft.keys[index].as_str() {
            "" => tr(self.p.en, "Nastavit", "Bind").to_owned(),
            key => key.to_owned(),
        };
        if place(ui, area, Button::new(key).truncate()).clicked() {
            self.page = "settings".into();
            self.record.status_page = false;
            self.record.look_page = false;
            self.record.keys_page = true;
            self.record.tab = 4;
            self.record.listen = Some(index);
            let _ = capture::keys_pause(self.a.clone(), true);
            ui.ctx().request_repaint();
        }
    }
    pub fn record_tabs(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        if self.page == "settings" {
            let mut selected = if self.record.keys_page {
                1
            } else if self.record.status_page {
                2
            } else if self.record.look_page {
                3
            } else {
                0
            };
            if tabs(
                ui,
                "settings-tabs",
                &mut selected,
                &[
                    tr(en, "Obecné", "General"),
                    tr(en, "Zkratky", "Keybinds"),
                    tr(en, "Aktivita", "Activity"),
                    tr(en, "Vzhled", "Look"),
                ],
            ) {
                self.cancel_bind();
                self.record.keys_page = selected == 1;
                self.record.status_page = selected == 2;
                self.record.look_page = selected == 3;
            }
            self.record.tab = if self.record.keys_page { 4 } else { 0 };
        } else {
            let clips = self.page == "clipping";
            let labels = [
                "Start",
                "Video",
                tr(en, "Zvuk", "Audio"),
                tr(en, "Paměť", "Buffer"),
            ];
            self.record.tab = self.record.tab.min(if clips { 3 } else { 2 });
            if tabs(
                ui,
                "record",
                &mut self.record.tab,
                &labels[..if clips { 4 } else { 3 }],
            ) {
                self.cancel_bind()
            }
        }
        ui.add_space(if self.p.compact { 6. } else { 14. });
    }
    fn destination(&mut self, ui: &mut Ui, settings: bool) {
        let en = self.p.en;
        let button = if self.p.compact { 64. } else { 78. };
        let path = self.p.folder.display().to_string();
        let (r, area) = row(
            ui,
            if settings {
                tr(en, "Složka výsledků", "Output folder")
            } else {
                ""
            },
            if settings { "\u{00a0}" } else { "" },
            button,
            true,
        );
        let left = Rect::from_min_max(r.min, pos2(area.left() - 6., r.bottom()));
        let pos = if settings {
            left.left_center() + vec2(0., if self.p.compact { 9. } else { 11. })
        } else {
            left.left_center() + vec2(25., 0.)
        };
        let link = ui
            .interact(left, ui.id().with("folder-link"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let color = MUTED.lerp_to_gamma(
            TEXT,
            ui.ctx().animate_bool(link.id.with("hover"), link.hovered()),
        );
        if !settings {
            self.icon(
                ui.painter(),
                "folder",
                left.left_center() + vec2(11., 0.),
                16.,
                color,
            );
        }
        let line = controls::single_line(
            ui,
            &path,
            font(if self.p.compact { 12. } else { 13. }, false),
            color,
            left.right() - pos.x - 2.,
        );
        let at = pos - vec2(0., line.size().y * 0.5);
        if line.elided
            && link
                .ctx
                .pointer_hover_pos()
                .is_some_and(|p| Rect::from_min_size(at, line.size()).contains(p))
        {
            controls::tooltip(&link, &path);
        }
        ui.painter().galley(at, line, color);
        if link.clicked() {
            self.open_output()
        }
        if place(ui, area, Button::new(tr(en, "Změnit", "Change"))).clicked() {
            if self.a.hub.view().recording || self.busy {
                self.notice = tr(
                    en,
                    "Nejprve zastav záznam a aktivní úlohy.",
                    "Stop recording and active tasks first.",
                )
                .into()
            } else if let Some(p) = rfd::FileDialog::new()
                .set_directory(&self.p.folder)
                .pick_folder()
            {
                if let Err(e) = self.a.hub.change_folder(&p) {
                    self.notice = message(en, &e);
                    return;
                }
                self.p.folder = p.clone();
                *self.a.folder.lock().unwrap() = p;
            }
        }
    }
    fn action_button(
        &self,
        ui: &mut Ui,
        label: &str,
        key: &str,
        record: bool,
        enabled: bool,
    ) -> bool {
        let small = self.p.compact;
        let h = if small { 38. } else { 54. };
        let (r, res) = ui.allocate_exact_size(
            vec2(ui.available_width(), h),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let hover = ui
            .ctx()
            .animate_bool(res.id.with("hover"), enabled && res.hovered());
        let primary = !record && enabled;
        let bg = if primary {
            green().lerp_to_gamma(bright(), hover)
        } else {
            FIELD.lerp_to_gamma(LINE, hover)
        };
        let fg = if primary {
            BG
        } else if enabled {
            TEXT
        } else {
            Color32::from_gray(125)
        };
        ui.painter().rect(
            r,
            if small { 7 } else { 9 },
            bg,
            Stroke::new(1.0_f32, if primary { bg } else { LINE }),
            StrokeKind::Inside,
        );
        if record {
            ui.painter().circle_filled(
                r.left_center() + vec2(16., 0.),
                5.,
                Color32::from_rgb(255, 58, 77),
            );
        } else {
            self.icon(
                ui.painter(),
                "replay",
                r.left_center() + vec2(17., 0.),
                16.,
                fg,
            )
        }
        let title_rect = ui.painter().text(
            r.left_center() + vec2(29., 0.),
            Align2::LEFT_CENTER,
            label,
            font(if small { 13. } else { 15. }, true),
            fg,
        );
        let line = controls::single_line(
            ui,
            key,
            font(if small { 12. } else { 13. }, false),
            fg.gamma_multiply(0.8),
            r.right() - title_rect.right() - 20.,
        );
        let at = r.right_center() - vec2(line.size().x + 10., line.size().y * 0.5);
        if line.elided && res.hover_pos().is_some_and(|p| p.x >= at.x) {
            controls::tooltip(&res, key);
        }
        ui.painter().galley(at, line, fg);
        res.on_hover_cursor(if enabled {
            CursorIcon::PointingHand
        } else {
            CursorIcon::Default
        })
        .clicked()
    }
    pub fn record_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        let v = self.a.hub.view();
        if self.record.tab == 0
            && (v.recording
                || v.stopping
                || v.saving > 0
                || v.recovering
                || (v.replay && (!v.ready || v.sleeping)))
        {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(if v.saving > 0 {
                    250
                } else if v.sleeping {
                    1200
                } else {
                    600
                }));
        }

        if self.record.needs_keys {
            ui.colored_label(
                RED,
                t(
                    "Zkratky nejsou aktivní. Zkontroluj je v Nastavení → Zkratky.",
                    "Hotkeys inactive. Check Settings → Keybinds.",
                ),
            );
        }
        if self.record.needs_source {
            ui.colored_label(
                RED,
                t(
                    "Zvol zdroj na kartě Video a potvrď nastavení.",
                    "Select your source under Video and apply settings.",
                ),
            );
        }
        if self.record.tab == 0 {
            let cfg = &self.p.record;
            let source = if cfg.window != 0 {
                t("Okno", "Window").to_string()
            } else {
                format!("Monitor {}", cfg.monitor + 1)
            };
            let desc = format!(
                "{}{}{}",
                if cfg.system { "PC" } else { "" },
                if cfg.system && cfg.mic { " + " } else { "" },
                if cfg.mic { t("Mikrofon", "Mic") } else { "" }
            );
            let status = if v.recovering {
                t("Obnovuji…", "Recovering…").into()
            } else if v.recording {
                format!("REC · {:02}:{:02}", v.elapsed / 60, v.elapsed % 60)
            } else {
                format!(
                    "{source} · {}",
                    if desc.is_empty() {
                        t("Bez zvuku", "Muted")
                    } else {
                        &desc
                    }
                )
            };
            let (r, res) = ui.allocate_exact_size(
                vec2(ui.available_width(), if self.p.compact { 21. } else { 30. }),
                Sense::click(),
            );
            let glow = ui.ctx().animate_bool(res.id.with("hover"), res.hovered());
            let fg = MUTED.lerp_to_gamma(TEXT, glow);
            let line = controls::single_line(
                ui,
                &status,
                font(if self.p.compact { 12. } else { 14. }, false),
                if v.recording { RED } else { fg },
                r.width() - 32.,
            );
            if line.elided {
                controls::tooltip(&res, &status);
            }
            ui.painter()
                .galley(r.left_center() - vec2(0., line.size().y * 0.5), line, fg);
            self.icon(
                ui.painter(),
                "settings",
                r.right_center() - vec2(13., 0.),
                16.,
                fg,
            );
            if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.record.tab = 1
            }
            let active = !v.stopping && !self.record.needs_source;
            if self.page == "clipping" {
                let seconds = self.p.record.seconds;
                let state = if v.sleeping && self.p.record.games_only {
                    t("Čeká na hru", "Waiting for a game")
                } else if v.sleeping {
                    t("Čeká na celou obrazovku", "Waiting for fullscreen")
                } else if v.stopping {
                    t("Zastavuji…", "Stopping…")
                } else if !v.replay {
                    if self.p.resume[1] {
                        t("Pauza do dalšího spuštění", "Paused until next launch")
                    } else {
                        t("Vypnuto", "Off")
                    }
                } else if v.recovering {
                    t("Obnovuji obraz…", "Reconnecting…")
                } else if !v.ready {
                    t("Připravuji…", "Getting ready…")
                } else {
                    t("Připraveno", "Ready")
                };
                let mut replay = v.replay;
                if setting(
                    ui,
                    &mut replay,
                    t("Klipy", "Clips"),
                    &format!("{state} · {seconds} s"),
                    true,
                ) && active
                {
                    self.action("replay");
                }
                ui.add_space(if self.p.compact { 7. } else { 10. });
                let label = if v.saving > 0 {
                    t("Ukládám…", "Saving…").to_owned()
                } else if !v.replay {
                    t("Zapnout klipy", "Enable clips").to_owned()
                } else {
                    format!("{} {seconds} s", t("Uložit posledních", "Save last"))
                };
                let key = &self.p.record.keys[if v.replay { 2 } else { 1 }];
                if self.action_button(
                    ui,
                    &label,
                    key,
                    false,
                    active && (!v.replay || (v.ready && !v.sleeping && v.saving == 0)),
                ) {
                    self.action(if v.replay { "clip" } else { "replay" })
                }
            } else {
                if self.action_button(
                    ui,
                    if v.recording {
                        t("Zastavit záznam", "Stop recording")
                    } else {
                        t("Spustit záznam", "Start recording")
                    },
                    &self.p.record.keys[0],
                    true,
                    active,
                ) {
                    self.action("record")
                }
            }
            self.destination(ui, false);
            let clips = self.page == "clipping";
            let cfg = &self.p.record;
            let (height, fps, bitrate) = if clips {
                (cfg.clip_height, cfg.clip_fps, cfg.clip_bitrate)
            } else {
                (cfg.height, cfg.fps, cfg.bitrate)
            };
            let resolution = if height == 0 {
                t("Původní", "Native").to_owned()
            } else {
                format!("{height}p")
            };
            let eco = clips && cfg.eco_replay;
            let fr = if eco { fps.min(15) } else { fps };
            let rate = if eco { bitrate.min(5) } else { bitrate };
            let summary = format!("{} · {fr} FPS · {rate} Mb/s", resolution);
            let full = ui.available_width();
            let r = ui
                .allocate_space(vec2(full, if self.p.compact { 30. } else { 40. }))
                .1;
            if controls::choice(ui, r, &summary, false).clicked() {
                self.record.tab = 1;
            }
            if !self.p.compact {
                let title = if clips {
                    format!(
                        "{}  ·  {} s  ·  {} MB",
                        t("Paměť", "Buffer"),
                        cfg.seconds,
                        cfg.memory
                    )
                } else {
                    format!(
                        "{}  ·  {} MB/min",
                        cfg.format.to_uppercase(),
                        (cfg.bitrate as f32 * 7.5).round()
                    )
                };
                ui.colored_label(MUTED, title);
                ui.separator();
                ui.columns(2, |cols| {
                    if cols[0]
                        .add_sized(
                            [cols[0].available_width(), 35.],
                            Button::new(t("Knihovna", "Library")),
                        )
                        .clicked()
                    {
                        self.go("library");
                    }
                    if cols[1]
                        .add_sized(
                            [cols[1].available_width(), 35.],
                            Button::new(t("Zkratky", "Keybinds")),
                        )
                        .clicked()
                    {
                        self.go("settings");
                        self.record.keys_page = true;
                    }
                });
            }
        }
        let c = &mut self.record.draft;
        match self.record.tab {
            0 => {}
            3 => {
                let mut preset = [15, 30, 60, 120]
                    .iter()
                    .position(|v| *v == c.seconds)
                    .unwrap_or(4);
                let (_, area) = row(
                    ui,
                    t("Posledních", "Last"),
                    "",
                    if self.p.compact { 178. } else { 300. },
                    true,
                );
                let mut sub = ui.new_child(
                    UiBuilder::new()
                        .max_rect(area.expand2(vec2(0., if self.p.compact { 2. } else { 3. }))),
                );
                if tabs(
                    &mut sub,
                    "times",
                    &mut preset,
                    &["15 s", "30 s", "1 min", "2 min"],
                ) {
                    c.seconds = [15, 30, 60, 120][preset];
                    self.a.hub.clip_length(c.seconds);
                    self.p.record.seconds = c.seconds;
                }
                let rates = [30, 60, 120, 144];
                let mut rate = if c.eco_replay {
                    4
                } else {
                    rates.iter().position(|v| *v == c.clip_fps).unwrap_or(4)
                };
                let (_, area) = row(
                    ui,
                    "FPS",
                    "",
                    if self.p.compact { 178. } else { 300. },
                    true,
                );
                let mut sub = ui.new_child(
                    UiBuilder::new()
                        .max_rect(area.expand2(vec2(0., if self.p.compact { 2. } else { 3. }))),
                );
                if tabs(&mut sub, "rates", &mut rate, &["30", "60", "120", "144"]) {
                    c.clip_fps = rates[rate];
                    c.eco_replay = false;
                }
                let heights = [0, 1080, 720, 480, 360];
                let mut height = heights.iter().position(|v| *v == c.clip_height).unwrap_or(5);
                let (_, area) = row(
                    ui,
                    t("Rozlišení", "Resolution"),
                    "",
                    if self.p.compact { 214. } else { 300. },
                    true,
                );
                let mut sub = ui.new_child(
                    UiBuilder::new()
                        .max_rect(area.expand2(vec2(0., if self.p.compact { 2. } else { 3. }))),
                );
                if tabs(
                    &mut sub,
                    "heights",
                    &mut height,
                    &[t("Plné", "Full"), "1080p", "720p", "480p", "360p"],
                ) {
                    c.clip_height = heights[height];
                }
                self.key_row(ui, t("Uložit klip", "Save clip"), 2);
                let c = &mut self.record.draft;
                switch(
                    ui,
                    &mut c.games_only,
                    t("Jen při hraní", "Only while gaming"),
                );
                switch(
                    ui,
                    &mut c.fullscreen_only,
                    t("Jen na celé obrazovce", "Fullscreen only"),
                );
                if !c.games_only && !c.fullscreen_only {
                    let mut idle = c.idle_fps.to_string();
                    dropdown(
                        ui,
                        "idle-fps",
                        t("FPS mimo hru", "FPS outside games"),
                        &mut idle,
                        &[
                            ("0".into(), t("Stejné", "Same").into()),
                            ("30".into(), t("30 · šetří GPU", "30 · saves GPU").into()),
                            ("15".into(), t("15 · nejméně GPU", "15 · least GPU").into()),
                        ],
                    );
                    c.idle_fps = idle.parse().unwrap_or(0);
                }
                switch(
                    ui,
                    &mut c.name_app,
                    t("Název hry v názvu souboru", "Game name in file names"),
                );
                if c.games_only {
                    hint(
                        ui,
                        tr(
                            en,
                            "Klipuje, jen když běží hra (Steam, Lutris, Heroic, hry z nabídky nebo okna steam_app_*). Jinak nic nezatěžuje.",
                            "Clips only while a game runs (Steam, Lutris, Heroic, .desktop games or steam_app_* windows). Otherwise it uses nothing.",
                        ),
                    );
                } else if c.fullscreen_only {
                    hint(
                        ui,
                        t(
                            "Při přepnutí na plochu se historie smaže.",
                            "Leaving fullscreen clears clip history.",
                        ),
                    );
                } else {
                    hint(
                        ui,
                        t(
                            "Klip uložíš zkratkou nebo z nabídky u hodin.",
                            "Use your shortcut or the tray menu to save a clip.",
                        ),
                    );
                }
                if ui
                    .button(if self.record.clip_advanced {
                        t("Skrýt pokročilé", "Hide advanced")
                    } else {
                        t("Pokročilé nastavení", "Advanced settings")
                    })
                    .clicked()
                {
                    self.record.clip_advanced = !self.record.clip_advanced;
                }
                if !self.record.clip_advanced {
                    return;
                }
                switch(ui, &mut c.eco_replay, t("Úsporné klipy", "Eco replay"));
                hint(
                    ui,
                    t(
                        "Úsporný režim používá až 15 FPS a 5 Mb/s. Klipy kóduje grafická karta přímo v aplikaci.",
                        "Eco uses up to 15 FPS and 5 Mb/s. The graphics card encodes clips inside the app.",
                    ),
                );
                number(ui, t("Vlastní FPS", "Custom FPS"), &mut c.clip_fps, 10, 240);
                number(ui, "Mb/s", &mut c.clip_bitrate, 1, 150);
                number(
                    ui,
                    t("Délka klipu (s)", "Clip length (s)"),
                    &mut c.seconds,
                    5,
                    600,
                );
                number(
                    ui,
                    t("Limit paměti (MB)", "Memory limit (MB)"),
                    &mut c.memory,
                    64,
                    4096,
                );
                let estimate = ((c.seconds as u32
                    * (if c.eco_replay {
                        c.clip_bitrate.min(5)
                    } else {
                        c.clip_bitrate
                    } + 2))
                    / 6
                    + 32)
                    .clamp(64, 4096);
                ui.add_space(8.);
                if ui
                    .button(format!(
                        "{} · {estimate} MB",
                        t("Doporučený limit", "Recommended limit")
                    ))
                    .clicked()
                {
                    c.memory = estimate as _
                }
            }
            1 => {
                ui.add_enabled_ui(!v.recording, |ui| {
                    let mut sources = vec![];
                    if let Some(list) = &self.record.sources {
                        for (i, d) in list.monitors.iter().enumerate() {
                            sources.push((format!("m{i}"), format!("Monitor {} · {d}", i + 1)))
                        }
                        for (h, name) in &list.windows {
                            sources.push((format!("w{h}"), name.clone()))
                        }
                    }
                    let mut id = if c.window == 0 {
                        format!("m{}", c.monitor)
                    } else {
                        format!("w{}", c.window)
                    };
                    if sources.is_empty() {
                        sources.push((id.clone(), format!("Monitor {}", c.monitor + 1)))
                    }
                    dropdown(ui, "source", t("Zdroj", "Source"), &mut id, &sources);
                    if let Some(m) = id.strip_prefix('m') {
                        c.monitor = m.parse().unwrap_or_default();
                        c.window = 0
                    } else if let Some(h) = id.strip_prefix('w') {
                        c.window = h.parse().unwrap_or_default()
                    }

                    ui.add_space(5.);
                    // Clips and recordings keep separate quality settings.
                    let clips = self.page == "clipping";
                    let (fps, bitrate, preset, height) = if clips {
                        (&mut c.clip_fps, &mut c.clip_bitrate, &mut c.clip_preset, &mut c.clip_height)
                    } else {
                        (&mut c.fps, &mut c.bitrate, &mut c.preset, &mut c.height)
                    };
                    let profiles = vec![
                        (30, 6, "fast", 720),
                        (60, 16, "fast", 1080),
                        if clips { (60, 12, "balanced", 1080) } else { (60, 16, "balanced", 0) },
                        (60, if clips { 24 } else { 32 }, "quality", 0),
                    ];
                    let names = vec![
                        t("Úsporné", "Light"),
                        t("Hraní", "Gaming"),
                        t("Vyvážené", "Balanced"),
                        t("Detaily", "Detailed"),
                    ];
                    let mut p = profiles
                        .iter()
                        .position(|v| {
                            *v == (*fps, *bitrate, preset.as_str(), *height) && c.encoder == "auto"
                        })
                        .unwrap_or(profiles.len());
                    if tabs(ui, if clips { "clip-profiles" } else { "profiles" }, &mut p, &names) {
                        let (f, rate, name, h) = profiles[p];
                        *fps = f;
                        *bitrate = rate;
                        *preset = name.into();
                        *height = h;
                        if clips {
                            c.eco_replay = false;
                        } else if name == "fast" {
                            c.constant_fps = false;
                        }
                        c.encoder = "auto".into();
                    }
                    hint(
                        ui,
                        &format!(
                            "{}{} FPS · {} Mb/s · {} {} MB/min",
                            if clips {
                                t("Klipy · ", "Clips · ")
                            } else {
                                t("Záznam · ", "Recording · ")
                            },
                            *fps,
                            *bitrate,
                            t("asi", "about"),
                            (*bitrate as f32 * 7.5).round()
                        ),
                    );
                    if !clips && p == 1 {
                        hint(ui, t("Hraní omezuje výšku na 1080p a šetří GPU při 60 FPS.", "Gaming caps output at 1080p to reduce GPU load at 60 FPS."));
                    }
                    if !clips {
                        let mut text = height.to_string();
                        dropdown(
                            ui,
                            "record-height",
                            t("Rozlišení", "Resolution"),
                            &mut text,
                            &[
                                ("0".into(), t("Původní", "Native").into()),
                                ("2160".into(), "4K (2160p)".into()),
                                ("1440".into(), "1440p".into()),
                                ("1080".into(), "1080p".into()),
                                ("720".into(), "720p".into()),
                            ],
                        );
                        *height = text.parse().unwrap_or(0);
                        if *height >= 1440 {
                            hint(
                                ui,
                                t(
                                    "Zvětšení obrazu zatěžuje GPU. Při hraní zvol původní nebo nižší rozlišení.",
                                    "Upscaling increases GPU load. For gaming, use native resolution or lower.",
                                ),
                            );
                        }
                    }
                    if self.page == "capture" {
                        let mut limit = c.limit_minutes.to_string();
                        let mut limits = vec![("0".into(), t("Bez limitu", "No limit").into())];
                        for n in [1, 5, 10, 15, 30, 60, 90, 120, 180, 240, 360, 720] {
                            limits.push((n.to_string(), format!("{n} min")))
                        }
                        dropdown(
                            ui,
                            "limit",
                            t("Zastavit záznam po", "Stop recording after"),
                            &mut limit,
                            &limits,
                        );
                        c.limit_minutes = limit.parse().unwrap_or_default();
                    }
                    if c.window == 0 {
                        switch(
                            ui,
                            &mut c.exclude_quant,
                            t(
                                "Vynechat QUANT ze záznamů a klipů",
                                "Exclude QUANT from recordings and clips",
                            ),
                        );
                        if c.exclude_quant {
                            hint(
                                ui,
                                t(
                                    "Hlavní okno může zůstat otevřené. Během snímání ho Windows skryje i v dalších aplikacích pro záznam plochy.",
                                    "You can keep the main window open. Windows also hides it from other desktop capture apps while capture is active.",
                                ),
                            );
                        }
                    }
                    switch(ui, &mut c.cursor, t("Zachytit kurzor", "Capture cursor"));
                    if !clips && preset != "quality" {
                        hint(
                            ui,
                            t(
                                "Barvy 4:2:0 šetří GPU. Pro 4:4:4 vyber Detaily.",
                                "4:2:0 colour reduces GPU load. Select Detailed for 4:4:4.",
                            ),
                        );
                    } else if !clips {
                        switch(
                            ui,
                            &mut c.full_color,
                            t("Barvy jako na monitoru (4:4:4)", "Screen-exact colour (4:4:4)"),
                        );
                        if c.full_color {
                            hint(
                                ui,
                                t(
                                    "Ostřejší barevný text za cenu vyšší zátěže GPU. Vyžaduje NVIDIA GTX 16 nebo novější a přehrávač s podporou HEVC 4:4:4.",
                                    "Sharper coloured text at higher GPU load. Requires NVIDIA GTX 16 or newer and a player with HEVC 4:4:4 support.",
                                ),
                            );
                        }
                    }
                    if self.page == "capture" {
                        switch(
                            ui,
                            &mut c.hide,
                            t("Při spuštění skrýt do lišty", "Minimize to tray on start"),
                        );
                        switch(
                            ui,
                            &mut c.constant_fps,
                            t("Pevné FPS pro střih", "Fixed FPS for editing"),
                        );
                        hint(
                            ui,
                            t(
                                "Když jsou pevné FPS vypnuté, QUANT šetří GPU vynecháním stejných snímků. Délka videa i zvuk zůstanou stejné.",
                                "Leave off to skip unchanged frames and reduce GPU load. Video duration and audio stay the same.",
                            ),
                        );
                    }
                    ui.add_space(6.);
                    if ui
                        .button(if self.record.advanced {
                            t("Skrýt pokročilé", "Hide advanced")
                        } else {
                            t("Pokročilé nastavení", "Advanced settings")
                        })
                        .clicked()
                    {
                        self.record.advanced = !self.record.advanced
                    }
                    if self.record.advanced {
                        let mut text = height.to_string();
                        pick(
                            ui,
                            en,
                            t("Výška (0 = původní)", "Height (0 = native)"),
                            &mut text,
                            "0 480 720 900 1080 1440 2160",
                        );
                        *height = text.parse().unwrap_or(0);
                        number(ui, "FPS", fps, 10, 240);
                        number(ui, "Mb/s", bitrate, 1, 150);
                        pick(
                            ui,
                            en,
                            t("Enkodér", "Encoder"),
                            &mut c.encoder,
                            "auto nvenc hevc amf qsv cpu",
                        );
                        pick(ui,en, t("Profil", "Preset"), preset, "balanced fast quality");
                        number(
                            ui,
                            t("Vlastní limit (min)", "Custom limit (min)"),
                            &mut c.limit_minutes,
                            0,
                            720,
                        );
                    }
                });
                c.normalize_color();
                if v.recording {
                    ui.small(t(
                        "Pro změnu videa zastav nahrávání.",
                        "Stop recording to change video.",
                    ));
                }
            }
            2 => {
                for (mic, enabled, volume, device) in [
                    (
                        false,
                        &mut c.system,
                        &mut c.system_volume,
                        &mut c.output_device,
                    ),
                    (true, &mut c.mic, &mut c.mic_volume, &mut c.mic_device),
                ] {
                    switch(
                        ui,
                        enabled,
                        if mic {
                            t("Mikrofon", "Microphone")
                        } else {
                            t("Zvuk počítače", "System audio")
                        },
                    );

                    if *enabled {
                        let mut choices = vec![(
                            String::new(),
                            t("Výchozí zařízení", "Default device").to_owned(),
                        )];
                        if let Some(s) = &self.record.sources {
                            for (id, name, input) in &s.audio {
                                if *input == mic {
                                    choices.push((id.clone(), name.clone()))
                                }
                            }
                        }
                        ui.add_enabled_ui(!v.recording, |ui| {
                            dropdown(
                                ui,
                                if mic { "mic" } else { "out" },
                                if mic {
                                    t("Vstup", "Input")
                                } else {
                                    t("Výstup", "Output")
                                },
                                device,
                                &choices,
                            )
                        });
                        number(
                            ui,
                            if mic {
                                t("Hlasitost mikrofonu (%)", "Mic volume (%)")
                            } else {
                                t("Hlasitost PC (%)", "PC volume (%)")
                            },
                            volume,
                            0,
                            200,
                        );
                    }
                }
                switch(ui, &mut c.sounds, t("Zvukové signály", "Sound cues"));
                if c.sounds {
                    number(
                        ui,
                        t("Hlasitost signálů (%)", "Cue volume (%)"),
                        &mut c.cue_volume,
                        10,
                        100,
                    );
                }
                let mut rate = c.audio_rate.min(192).to_string();
                pick(
                    ui,
                    en,
                    t("Kvalita zvuku (kb/s)", "Quality (kb/s)"),
                    &mut rate,
                    "96 128 160 192",
                );
                c.audio_rate = rate.parse().unwrap_or(192);
            }
            _ => {
                let mut listen = None;
                for (i, label) in [
                    t("Záznam", "Recording"),
                    t("Klipování", "Clipping"),
                    t("Uložit klip", "Save clip"),
                    t("Otevřít QUANT", "Open QUANT"),
                    t("Snímek obrazovky", "Screenshot"),
                ]
                .iter()
                .enumerate()
                {
                    let w = if self.p.compact { 207. } else { 330. };
                    let (_, area) = row(ui, label, "", w, false);
                    let right = area.right();
                    let input = Rect::from_min_max(area.min, pos2(right - 102., area.bottom()));
                    place(
                        ui,
                        input,
                        TextEdit::singleline(&mut c.keys[i])
                            .font(font(if self.p.compact { 12. } else { 13. }, false))
                            .vertical_align(Align::Center)
                            .desired_width(input.width() - 16.)
                            .margin(Margin::symmetric(8, 3)),
                    );
                    let bind = Rect::from_min_size(
                        pos2(right - 97., area.top()),
                        vec2(70., area.height()),
                    );
                    if place(
                        ui,
                        bind,
                        Button::new(if self.record.listen == Some(i) {
                            "…"
                        } else {
                            t("Nastavit", "Bind")
                        }),
                    )
                    .clicked()
                    {
                        listen = Some(i)
                    }
                    let del = Rect::from_min_size(
                        pos2(right - 23., area.top()),
                        vec2(23., area.height()),
                    );
                    let remove = ui
                        .interact(del, ui.id().with(("clear-binding", i)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let hover = ui
                        .ctx()
                        .animate_bool(remove.id.with("hover"), remove.hovered());
                    ui.painter().rect_filled(
                        Rect::from_center_size(del.center(), Vec2::splat(21.)),
                        6,
                        RED.gamma_multiply(hover * 0.12),
                    );
                    ui.painter().text(
                        del.center(),
                        Align2::CENTER_CENTER,
                        "×",
                        font(15., false),
                        MUTED.lerp_to_gamma(RED, hover),
                    );
                    if remove.clicked() {
                        c.keys[i].clear();
                    }
                }
                hint(
                    ui,
                    t(
                        "Stiskni klávesu nebo tlačítko myši. Složitější kombinaci můžeš napsat, třeba Ctrl+E+Mouse4.",
                        "Press a key or mouse button. You can type combinations like Ctrl+E+Mouse4.",
                    ),
                );
                if self.record.listen.is_some() {
                    let m = ui.input(|i| i.modifiers);
                    let mods = m.ctrl as u64 + 2 * m.alt as u64 + 4 * m.shift as u64;
                    let key = ui.input(|i| {
                        i.events.iter().find_map(|e| match e {
                            EventKey::Key {
                                key, pressed: true, ..
                            } => Some(format!("{key:?}").replace("Num", "")),
                            EventKey::PointerButton {
                                button,
                                pressed: true,
                                ..
                            } => Some(
                                match button {
                                    PointerButton::Primary => "MouseLeft",
                                    PointerButton::Secondary => "MouseRight",
                                    PointerButton::Middle => "MouseMiddle",
                                    PointerButton::Extra1 => "Mouse4",
                                    PointerButton::Extra2 => "Mouse5",
                                }
                                .into(),
                            ),
                            EventKey::MouseWheel { delta, .. } => {
                                Some(if delta.y > 0. { "WheelUp" } else { "WheelDown" }.into())
                            }
                            _ => None,
                        })
                    });
                    if let Some(key) = key {
                        self.bind(keyname(mods, &key))
                    }
                }
                let c = &mut self.record.draft;
                let mut menu = !c.keys[3].is_empty();
                if setting(
                    ui,
                    &mut menu,
                    t("Otevřít klávesou", "Open with a key"),
                    t("Zobrazí QUANT odkudkoli.", "Open QUANT from anywhere."),
                    true,
                ) {
                    c.keys[3] = if menu {
                        // Keep the default away from Ctrl+Alt+F1..F12 VT switches on Linux.
                        if cfg!(windows) {
                            "Ctrl+Alt+F11".into()
                        } else {
                            "Ctrl+Alt+Shift+F11".into()
                        }
                    } else {
                        String::new()
                    };
                }
                if ui.button(t("Výchozí zkratky", "Reset shortcuts")).clicked() {
                    self.cancel_bind();
                    let defaults = capture::Options::default().keys;
                    self.record.draft.keys[..3].clone_from_slice(&defaults[..3]);
                }
                if let Some(i) = listen {
                    self.record.listen = Some(i);
                    let _ = capture::keys_pause(self.a.clone(), true);
                }
            }
        }
    }
    pub fn apply_bar(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        if self.record.needs_keys || self.record.needs_source || self.record.draft != self.p.record
        {
            ui.columns(2, |cols| {
                if primary(&mut cols[0], tr(en, "Použít nastavení", "Apply settings")) {
                    self.cancel_bind();
                    match capture::capture_setup(self.a.clone(), self.record.draft.clone()) {
                        Ok(()) => {
                            let start = (self.record.needs_source || self.record.needs_keys)
                                && self.p.resume[1]
                                && !self.a.hub.view().replay;
                            self.record.needs_source = false;
                            self.record.needs_keys = false;
                            self.p.record = self.record.draft.clone();
                            self.notice.clear();
                            if start {
                                self.action("replay")
                            }
                        }
                        Err(e) => self.notice = message(en, &e),
                    }
                }
                if cols[1]
                    .add_enabled(
                        !self.record.needs_source,
                        Button::new(tr(en, "Vrátit změny", "Revert")).min_size(vec2(
                            cols[1].available_width(),
                            if controls::compact(&cols[1]) {
                                31.
                            } else {
                                40.
                            },
                        )),
                    )
                    .clicked()
                {
                    self.cancel_bind();
                    self.record.draft = self.p.record.clone()
                }
            });
        }
    }
    pub fn status_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |cs, en_| tr(en, cs, en_);
        let v = self.a.hub.view();
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        let width = ui.available_width();
        let row = |ui: &mut Ui| ui.allocate_space(vec2(width, 34.)).1;
        for rec in [true, false] {
            let on = if rec { v.recording } else { v.replay };
            let label = if rec {
                t("Nahrávání", "Recording")
            } else {
                t("Klipování", "Clipping")
            };
            let value = if !on {
                t("Vypnuto", "Off").into()
            } else if rec {
                overlay::elapsed(v.elapsed)
            } else if v.sleeping {
                t("Čeká", "Waiting").into()
            } else if !v.ready {
                t("Start", "Starting").into()
            } else {
                format!("{} s", self.p.record.seconds)
            };
            let r = row(ui);
            let area = r.with_min_x(r.right() - 100.);
            ui.painter().text(
                r.left_center(),
                Align2::LEFT_CENTER,
                format!("{label}  ·  {value}"),
                font(13., true),
                if !on {
                    MUTED
                } else if rec {
                    RED
                } else {
                    green()
                },
            );
            if controls::choice(
                ui,
                area,
                if on {
                    if rec {
                        "Stop"
                    } else {
                        t("Pozastavit", "Pause")
                    }
                } else {
                    t("Otevřít", "Open")
                },
                false,
            )
            .clicked()
            {
                if on {
                    self.action(if rec { "record" } else { "replay" })
                } else {
                    self.go(if rec { "capture" } else { "clipping" });
                }
            }
        }
        ui.separator();
        setting(
            ui,
            &mut self.p.show_record,
            t("Čas nahrávání na obrazovce", "On-screen recording timer"),
            t(
                "Vpravo nahoře i při hraní.",
                "Top right, even while playing.",
            ),
            true,
        );
        setting(
            ui,
            &mut self.p.show_clips,
            t("Stav klipů na obrazovce", "On-screen clip status"),
            t(
                "Když neběží souvislý záznam.",
                "When no recording is running.",
            ),
            true,
        );
        let limit = self.p.record.limit_minutes;
        let msg = if limit == 0 {
            t("Bez limitu", "No time limit").to_owned()
        } else {
            format!("{limit} min")
        };
        let r = row(ui);
        if controls::choice(
            ui,
            r,
            &format!("{} · {msg}", t("Limit záznamu", "Recording limit")),
            false,
        )
        .clicked()
        {
            self.go("capture");
            self.record.tab = 1;
        }
    }
    pub fn startup_option(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        if setting(
            ui,
            &mut self.auto,
            tr(en, "Spustit po startu Windows", "Start with Windows"),
            tr(
                en,
                "Spustí QUANT na pozadí a připraví zkratky.",
                "Run in the tray and enable shortcuts.",
            ),
            true,
        ) && self.a.hwnd != 0
        {
            let command = format!(
                r#""{}" --autostart"#,
                std::env::current_exe().unwrap().display()
            );
            if let Err(e) = system::set_autostart("QUANT", self.auto.then_some(command.as_str())) {
                self.notice = e;
                self.auto = !self.auto;
            }
        }
    }
    pub fn settings(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        let small = self.p.compact;
        let (_, r) = row(
            ui,
            t("Velikost okna", "Window size"),
            "",
            if small { 116. } else { 166. },
            true,
        );
        for (i, s) in [t("Malé", "Small"), t("Velké", "Large")].iter().enumerate() {
            let w = (r.width() - 6.) / 2.;
            let rect =
                Rect::from_min_size(r.min + vec2(i as f32 * (w + 6.), 0.), vec2(w, r.height()));
            let active = small == (i == 0);
            if controls::choice(ui, rect, s, active).clicked() && !active {
                self.toggle()
            }
        }
        let (_, r) = row(
            ui,
            t("Jazyk", "Language"),
            "",
            if small { 110. } else { 120. },
            true,
        );
        let mut lang = if en { "en" } else { "cs" }.to_owned();
        controls::combo(
            ui,
            r,
            "language",
            t("Jazyk", "Language"),
            &mut lang,
            &[
                ("cs".into(), "Čeština".into()),
                ("en".into(), "English".into()),
            ],
        );
        if (lang == "en") != en {
            self.p.en = !en;
            self.items = catalog(!en);
        }
        self.destination(ui, true);
        self.startup_option(ui);
        setting(
            ui,
            &mut self.p.resume[1],
            t("Klipy po spuštění", "Auto-start clips"),
            t(
                "Po spuštění stačí stisknout zkratku pro uložení.",
                "Start buffering clips when QUANT opens.",
            ),
            true,
        );
        setting(
            ui,
            &mut self.p.resume[0],
            t("Obnovit nahrávání", "Resume recording"),
            t(
                "Pokud běželo, začne nový soubor se stejným zvukem.",
                "Start a new file with the same audio settings.",
            ),
            true,
        );
        setting(
            ui,
            &mut self.p.reveal_result,
            t("Po dokončení ukázat soubor", "Show file when finished"),
            t(
                "Otevře složku s výsledkem.",
                "Open the output folder with the file selected.",
            ),
            true,
        );
        if setting(
            ui,
            &mut self.p.pinned,
            t("Vždy navrchu", "Always on top"),
            "",
            true,
        ) {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::WindowLevel(if self.p.pinned {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                }))
        }
        setting(
            ui,
            &mut self.p.greeting,
            t("Pozdrav při přihlášení", "Welcome at sign-in"),
            t(
                "Po startu Windows otevře okno s pozdravem. Zavřeš ho křížkem nebo Pokračovat.",
                "Opens a welcome window when Windows starts. Close it or press Continue.",
            ),
            true,
        );
        setting(
            ui,
            &mut self.p.check_updates,
            t("Kontrolovat aktualizace", "Check for updates"),
            t(
                "Při otevření a poté jednou denně.",
                "On open and once a day.",
            ),
            true,
        );
        let (_, r) = row(
            ui,
            concat!("QUANT ", env!("CARGO_PKG_VERSION")),
            "",
            144.,
            true,
        );
        if controls::choice(ui, r, self.updates.status(en), false).clicked() {
            self.updates.check(ui.ctx().clone(), true);
        }
        ui.add_space(8.);
        let r = ui.allocate_space(vec2(ui.available_width(), 34.)).1;
        if controls::choice(ui, r, t("Spustit průvodce", "Replay welcome tour"), false).clicked() {
            self.guide.start();
        }
        ui.add_space(10.);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(concat!("QUANT ", env!("CARGO_PKG_VERSION")))
                    .size(12.)
                    .color(MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("Ukončit", "Quit")).clicked() {
                    self.a.quit.store(true, SeqCst);
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            });
        });
    }
    pub fn report(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let list = self
            .items
            .iter()
            .enumerate()
            .map(|(i, t)| (i.to_string(), t["title"].as_str().unwrap().to_owned()))
            .collect::<Vec<_>>();
        let mut selected = self.selected.to_string();
        layout::choose(ui, "issue", "", &mut selected, &list);
        self.selected = selected.parse().unwrap_or(self.selected);
        let id = self.items[self.selected]["id"].as_str().unwrap();
        if self.record.report != Some(self.selected) {
            self.record.report = Some(self.selected);
            self.record.note = self.p.notes.get(id).cloned().unwrap_or_default();
        }
        let t = |a, b| tr(en, a, b);
        let mut tab = usize::from(self.record.private_note);
        tabs(ui, "report-kind", &mut tab, &[
            t("Hlášení", "Report"),
            t("Soukromá poznámka", "Private note"),
        ]);
        self.record.private_note = tab == 1;
        if self.record.private_note {
            hint(ui, t("Pouze na tomto PC. Do hlášení se nepřidá.", "Only on this PC. Never included in reports."));
            ui.add(
                TextEdit::multiline(&mut self.record.note)
                    .id_salt(("private-note", id))
                    .margin(Margin::symmetric(10, 8))
                    .desired_rows(if self.p.compact { 3 } else { 6 })
                    .desired_width(f32::INFINITY),
            );
            ui.columns(2, |cols| {
                if action_cell(&mut cols[0], t("Uložit", "Save"), true) && !self.record.note.trim().is_empty() {
                    self.p.notes.insert(id.into(), self.record.note.clone());
                }
                if action_cell(&mut cols[1], t("Smazat", "Delete"), false) {
                    self.p.notes.remove(id);
                    self.record.note.clear();
                }
            });
            return;
        }

        hint(ui, t(
            "Veřejné hlášení. Nepiš osobní údaje. Na GitHubu se přihlas a potvrď odeslání.",
            "Public report. Leave out personal data. Sign in to GitHub and confirm submission there.",
        ));
        let draft = self.record.reports.entry(id.into()).or_default();
        ui.add(
            TextEdit::multiline(draft)
                .id_salt(("public-report", id))
                .hint_text(t("Co nefunguje? Jak chybu zopakovat?", "What went wrong? How can we reproduce it?"))
                .margin(Margin::symmetric(10, 8))
                .desired_rows(if self.p.compact { 3 } else { 6 })
                .desired_width(f32::INFINITY),
        );
        let link = issue_url(id, &list[self.selected].1, draft);
        if link.is_none() && !draft.trim().is_empty() {
            hint(ui, t("Zkrať popis. Podrobnosti můžeš doplnit na GitHubu.", "Shorten the report. Add details on GitHub."));
        }
        let btn = Button::new(t("Pokračovat na GitHub", "Continue to GitHub"))
            .min_size(vec2(ui.available_width(), if self.p.compact { 32. } else { 40. }));
        if ui.add_enabled(link.is_some(), btn).clicked() && let Some(url) = link {
            ui.ctx().open_url(OpenUrl::new_tab(url));
        }
        ui.horizontal_wrapped(|ui| {
            ui.hyperlink_to(t("Přehled hlášení", "Browse issues"), REPORTS);
            if ui.link(t("Vymazat koncept", "Clear draft")).clicked() {
                draft.clear();
            }
        });
    }
    pub fn clicker(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        let small = controls::compact(ui);
        let p = &mut self.p.plan;
        let s = &mut self.click_session;
        let count = p.points.len();
        let target = if count == 0 {
            t("U kurzoru", "At cursor").to_owned()
        } else {
            format!("{} · {count}/100", t("Body", "Points"))
        };
        let status = if s.picking {
            format!("{} · {count}/100", t("Vybírám body", "Picking points"))
        } else if s.running {
            if s.countdown > 0 {
                format!("{} {} s", t("Start za", "Starting in"), s.countdown)
            } else {
                format!(
                    "{} · {} / {}",
                    t("Běží", "Running"),
                    s.done,
                    if p.total() == 0 {
                        "∞".into()
                    } else {
                        p.total().to_string()
                    }
                )
            }
        } else {
            target
        };
        let detail = if s.picking {
            t(
                "F7 přidá bod   ·   F6 nebo Esc dokončí výběr",
                "F7 adds a point   ·   F6 or Esc finishes",
            )
            .into()
        } else if s.running {
            t(
                "F6 nebo Esc okamžitě zastaví klikání",
                "F6 or Esc stops clicking",
            )
            .into()
        } else {
            let cycles = if p.cycles == 0 {
                t("bez limitu", "continuous").to_owned()
            } else {
                format!("{}×", p.cycles)
            };
            let delay = if count == 0 {
                format!("{} ms", p.interval)
            } else {
                t("vlastní prodlevy", "per-point delays").to_owned()
            };
            format!(
                "{delay}   ·   {cycles}   ·   {} {} s",
                t("start za", "start in"),
                p.countdown
            )
        };
        if !small || s.tab == 0 || s.active() {
            let banner = ui
                .allocate_space(vec2(ui.available_width(), if small { 54. } else { 72. }))
                .1;
            let accent = if s.active() { green() } else { TEXT };
            ui.painter().rect_filled(
                banner,
                9,
                if s.active() {
                    BG.lerp_to_gamma(green(), 0.15)
                } else {
                    FIELD
                },
            );
            ui.painter()
                .circle_filled(banner.left_center() + vec2(16., -10.), 4., accent);
            for (text, offset, size, color, bold) in [
                (&status, -10., if small { 14. } else { 16. }, accent, true),
                (&detail, 11., if small { 12. } else { 14. }, MUTED, false),
            ] {
                ui.painter().text(
                    banner.left_center() + vec2(29., offset),
                    Align2::LEFT_CENTER,
                    text,
                    font(size, bold),
                    color,
                );
            }
        }
        if s.active() {
            if primary(
                ui,
                if s.picking {
                    t("Dokončit výběr", "Finish picking")
                } else {
                    t("Zastavit", "Stop")
                },
            ) {
                clicker::click_stop();
            }
            if s.picking {
                for (i, pt) in p.points.iter().enumerate().rev().take(6) {
                    ui.colored_label(
                        if i + 1 == count { green() } else { MUTED },
                        format!(
                            "#{}    X  {}     Y  {}     ·   {} ms",
                            i + 1,
                            pt.x,
                            pt.y,
                            pt.delay
                        ),
                    );
                }
            }
            return;
        }
        if !small || s.tab == 0 {
            ui.columns(2, |cols| {
                let pick = cols[0]
                    .add_enabled_ui(count < 100, |ui| {
                        action_cell(
                            ui,
                            if count == 0 {
                                t("Vybrat body", "Pick points")
                            } else {
                                t("Přidat body", "Add points")
                            },
                            false,
                        )
                    })
                    .inner;
                let run = primary(&mut cols[1], t("Spustit", "Start"));
                if pick || run {
                    match clicker::click_start(self.a.clone(), p.clone(), pick, en) {
                        Ok(()) => {
                            self.notice.clear();
                            *s = clicker::Session {
                                picking: pick,
                                running: run,
                                countdown: p.countdown as u64,
                                ..Default::default()
                            };
                        }
                        Err(e) => self.notice = message(en, &e),
                    }
                }
            });
        }
        tabs(
            ui,
            "click-page",
            &mut s.tab,
            &[t("Body", "Points"), t("Nastavení", "Settings")],
        );
        ui.add_space(if small { 6. } else { 12. });
        if s.tab == 1 {
            choose(
                ui,
                "click-button",
                if small {
                    ""
                } else {
                    t("Tlačítko myši", "Mouse button")
                },
                &mut p.button,
                &[
                    ("left".into(), t("Levé", "Left").into()),
                    ("middle".into(), t("Prostřední", "Middle").into()),
                    ("right".into(), t("Pravé", "Right").into()),
                ],
            );
            switch(ui, &mut p.double, t("Dvojklik", "Double click"));
            number(
                ui,
                t("Prodleva (ms)", "Delay (ms)"),
                &mut p.interval,
                30,
                60000,
            );
            if count > 0
                && action_cell(
                    ui,
                    t("Nastavit prodlevu všem bodům", "Apply delay to all points"),
                    false,
                )
            {
                for pt in &mut p.points {
                    pt.delay = p.interval;
                }
                s.status = t("Prodleva nastavena", "Delay applied").into();
                s.tab = 0;
            }
            number(
                ui,
                t("Cyklů (0 = stále)", "Cycles (0 = ∞)"),
                &mut p.cycles,
                0,
                10000,
            );
            number(
                ui,
                t("Odpočet (s)", "Countdown (s)"),
                &mut p.countdown,
                1,
                15,
            );
            if small {
                hint(
                    ui,
                    t("Spuštění najdeš na kartě Body.", "Open Points to start."),
                );
            }
            return;
        }
        if !s.status.is_empty() {
            ui.colored_label(green(), &s.status);
        }
        if count == 0 {
            ui.label(t(
                "Bez bodů kliká na aktuální pozici kurzoru.",
                "With no points, clicks follow the cursor.",
            ));
            ui.colored_label(MUTED,t("Klikni na Vybrat body. Najeď na místo a stiskni F7 pro každý bod. Výběr dokončíš klávesou F6.","Choose Pick points. Move the cursor and press F7 at each target. Press F6 to finish."));
            return;
        }
        ui.horizontal(|ui| {
            if !s.confirm_clear && ui.button(t("Vrátit poslední", "Undo last")).clicked() {
                p.points.pop();
                s.status.clear();
                s.confirm_clear = false;
            }
            if ui
                .button(if s.confirm_clear {
                    t("Potvrdit smazání", "Confirm clear")
                } else {
                    t("Smazat vše", "Clear all")
                })
                .clicked()
            {
                if s.confirm_clear {
                    p.points.clear();
                    s.status.clear();
                }
                s.confirm_clear = !s.confirm_clear;
            }
            if s.confirm_clear && ui.button(t("Zrušit", "Cancel")).clicked() {
                s.confirm_clear = false;
            }
        });
        let mut edit = None;
        let n = p.points.len();
        for (i, pt) in p.points.iter_mut().enumerate() {
            let r = ui
                .allocate_space(vec2(ui.available_width(), if small { 30. } else { 38. }))
                .1;
            let b = if small { 27. } else { 36. };
            let mut end = r.right();
            for (label, help, delta, enabled) in [
                ("×", t("Odebrat", "Remove"), 0, true),
                ("↓", t("Posunout dolů", "Move down"), 1, i + 1 < n),
                ("↑", t("Posunout nahoru", "Move up"), -1, i > 0),
            ] {
                let rect = r.with_min_x(end - b).with_max_x(end);
                if enabled
                    && place(ui, rect, Button::new(label))
                        .on_hover_text(help)
                        .clicked()
                {
                    edit = Some((i, delta));
                }
                end -= b + 4.;
            }
            let delay = r
                .with_max_x(end)
                .with_min_x(end - if small { 76. } else { 112. });
            place(
                ui,
                delay,
                DragValue::new(&mut pt.delay)
                    .range(30..=60000)
                    .suffix(" ms"),
            )
            .on_hover_text(t("Prodleva po bodu", "Delay after point"));
            let label = format!("#{}    {}, {}", i + 1, pt.x, pt.y);
            let line = controls::single_line(
                ui,
                &label,
                font(if small { 12. } else { 14. }, true),
                TEXT,
                delay.left() - r.left() - 5.,
            );
            ui.painter()
                .galley(r.left_center() - vec2(0., line.size().y * 0.5), line, TEXT);
        }
        if let Some((i, delta)) = edit {
            if delta == 0 {
                p.points.remove(i);
            } else {
                p.points.swap(i, i.saturating_add_signed(delta));
            }
            s.status.clear();
            s.confirm_clear = false;
        }
    }
}
use eframe::egui::Event as EventKey;

#[test]
fn automatic_clips_are_independent_of_previous_pause() {
    assert_eq!(launch_actions([false, true], [false, false]), [false, true]);
    assert_eq!(launch_actions([false, true], [true, true]), [false, true]);
    assert_eq!(
        launch_actions([false, false], [false, true]),
        [false, false]
    );
    assert_eq!(launch_actions([true, true], [false, false]), [false, true]);
    assert_eq!(launch_actions([true, true], [true, false]), [true, true]);
}

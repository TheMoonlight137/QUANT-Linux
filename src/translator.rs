use super::*;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Clone, PartialEq)]
pub struct Languages {
    pub source: String,
    pub target: String,
}
impl Default for Languages {
    fn default() -> Self {
        Self {
            source: "auto".into(),
            target: "cs".into(),
        }
    }
}
#[derive(Deserialize, Default, Clone)]
pub struct Translation {
    pub text: String,
    pub lang: String,
}
impl Languages {
    pub fn reverse(&mut self) {
        if self.source == "auto" {
            self.source = if self.target == "en" { "cs" } else { "en" }.into();
        }
        std::mem::swap(&mut self.source, &mut self.target);
    }
    fn choices(en: bool) -> Vec<(String, String)> {
        let languages = [
            ("auto", "Rozpoznat", "Detect"),
            ("cs", "Čeština", "Czech"),
            ("en", "Angličtina", "English"),
            ("sk", "Slovenština", "Slovak"),
            ("de", "Němčina", "German"),
            ("pl", "Polština", "Polish"),
            ("uk", "Ukrajinština", "Ukrainian"),
            ("ru", "Ruština", "Russian"),
            ("fr", "Francouzština", "French"),
            ("es", "Španělština", "Spanish"),
            ("it", "Italština", "Italian"),
            ("pt", "Portugalština", "Portuguese"),
            ("tr", "Turečtina", "Turkish"),
            ("hu", "Maďarština", "Hungarian"),
            ("ro", "Rumunština", "Romanian"),
            ("nl", "Nizozemština", "Dutch"),
            ("sv", "Švédština", "Swedish"),
            ("da", "Dánština", "Danish"),
            ("fi", "Finština", "Finnish"),
            ("no", "Norština", "Norwegian"),
            ("ja", "Japonština", "Japanese"),
            ("ko", "Korejština", "Korean"),
            ("zh-CN", "Čínština", "Chinese"),
            ("ar", "Arabština", "Arabic"),
            ("vi", "Vietnamština", "Vietnamese"),
        ]
        .map(|(id, cs, eng)| (id.to_string(), tr(en, cs, eng).to_string()));
        languages.to_vec()
    }
    pub fn reply(&self, detected: &str) -> Self {
        let mut pair = self.clone();
        let lang = if detected.starts_with("zh") {
            "zh-CN"
        } else {
            detected
        };
        if pair.source == "auto"
            && lang != pair.target
            && Self::choices(false).iter().any(|(id, _)| id == lang)
        {
            pair.source = lang.to_owned();
        }
        pair.reverse();
        pair
    }
    pub fn ui(&mut self, ui: &mut Ui, en: bool, key: &str) {
        let languages = Self::choices(en);
        let before = self.clone();
        let r = ui.allocate_space(vec2(ui.available_width(), 31.)).1;
        let mid = Rect::from_center_size(r.center(), vec2(35., r.height()));
        controls::combo(
            ui,
            r.with_max_x(mid.left() - 6.),
            &format!("{key}-from"),
            "",
            &mut self.source,
            &languages,
        );
        let resp = controls::choice(ui, mid, "", false);
        for dir in [-1.0_f32, 1.] {
            let p = mid.center() + vec2(-7. * dir, -3. * dir);
            let end = p + vec2(14. * dir, 0.);
            let stroke = Stroke::new(1.5_f32, layout::TEXT);
            ui.painter().line_segment([p, end], stroke);
            ui.painter()
                .line_segment([end, end + vec2(-3. * dir, -3. * dir)], stroke);
        }
        if resp
            .on_hover_text(tr(en, "Prohodit jazyky", "Swap languages"))
            .clicked()
        {
            self.reverse()
        }
        controls::combo(
            ui,
            r.with_min_x(mid.right() + 6.),
            &format!("{key}-to"),
            "",
            &mut self.target,
            &languages[1..],
        );
        if self.source == self.target {
            if before.source == self.source {
                self.source = before.target;
            } else {
                self.target = before.reply("").target;
            }
        }
    }
    pub fn translate(
        &self,
        text: &str,
        active: &AtomicBool,
        en: bool,
        chat: bool,
    ) -> Result<Translation> {
        if self.source == self.target || text.is_empty() {
            return Ok(Translation {
                text: text.to_owned(),
                lang: self.source.clone(),
            });
        }
        let mut child = engine::hidden(Command::new(engine::tool("node.exe")))
            .env_remove("NODE_OPTIONS")
            .args(["-e", include_str!("../ui/translate.cjs")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(err)?;
        let payload = json!({"text":text,"from":self.source,"to":self.target,"chat":chat});
        if let Err(e) = write!(child.stdin.take().unwrap(), "{payload}") {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err(e));
        }
        // Drain output while polling so that even a large Unicode reply cannot fill the pipe.
        let mut out = child.stdout.take().unwrap();
        let data = std::thread::spawn(move || {
            let mut result = String::new();
            let _ = std::io::Read::read_to_string(&mut out, &mut result);
            result
        });
        let start = Instant::now();
        while child.try_wait().map_err(err)?.is_none() {
            if !active.load(SeqCst) || start.elapsed() > Duration::from_secs(9) {
                let _ = child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(32));
        }
        let status = child.wait_with_output().map_err(err)?;
        let result = data.join().unwrap_or_default();
        if status.status.success() && !result.is_empty() {
            serde_json::from_str(&result).map_err(err)
        } else {
            let why = String::from_utf8_lossy(&status.stderr);
            Err(format!(
                "{} · {}",
                tr(
                    en,
                    "Překlad selhal. Zkus to později",
                    "Translation failed. Try again later"
                ),
                if why.starts_with("HTTP ") {
                    why.trim()
                } else {
                    "Google"
                }
            ))
        }
    }
}
pub struct Writer {
    pub pair: Languages,
    input: String,
    value: String,
    pending: Option<(Arc<AtomicBool>, mpsc::Receiver<Result<String>>)>,
    error: String,
}
impl Default for Writer {
    fn default() -> Self {
        Self {
            pair: Languages {
                source: "cs".into(),
                target: "en".into(),
            },
            input: String::new(),
            value: String::new(),
            pending: None,
            error: String::new(),
        }
    }
}
impl Writer {
    pub fn set_reply(&mut self, pair: Languages) {
        if self.pair != pair {
            self.cancel();
            self.pair = pair;
            self.value.clear();
            self.error.clear();
        }
    }
    pub fn cancel(&mut self) {
        if let Some((flag, _)) = self.pending.take() {
            flag.store(false, SeqCst)
        }
    }
    pub fn ui(&mut self, ui: &mut Ui, en: bool, agreed: bool) {
        let t = |cs, en_| tr(en, cs, en_);
        let old = self.pair.clone();
        self.pair.ui(ui, en, "reply");
        let w = ui.available_width();
        let edit = ui.add(
            TextEdit::multiline(&mut self.input)
                .desired_width(w)
                .desired_rows(2)
                .char_limit(1200)
                .hint_text(t(
                    "Napiš větu nebo vlož zprávu…",
                    "Type a reply or paste a message…",
                )),
        );
        if edit.changed() || old != self.pair {
            self.cancel();
            self.value.clear();
            self.error.clear();
        }
        if let Some((_, rx)) = &self.pending
            && let Ok(value) = rx.try_recv()
        {
            self.pending = None;
            match value {
                Ok(v) => self.value = v,
                Err(e) => self.error = e,
            }
        }
        let run = agreed && self.pending.is_none() && !self.input.trim().is_empty();
        let enter = edit.has_focus() && ui.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Enter));
        let r = ui.allocate_space(vec2(w, 32.)).1;
        let click = ui
            .add_enabled_ui(run, |ui| {
                controls::button(
                    ui,
                    r,
                    if self.pending.is_some() {
                        "…"
                    } else {
                        t("Přeložit", "Translate")
                    },
                    true,
                    true,
                )
                .clicked()
            })
            .inner;
        if run && (click || enter) {
            self.error.clear();
            let text = self.input.trim().to_owned();
            let pair = self.pair.clone();
            let ctx = ui.ctx().clone();
            let (tx, rx) = mpsc::channel();
            let flag = Arc::new(AtomicBool::new(true));
            self.pending = Some((flag.clone(), rx));
            std::thread::spawn(move || {
                let _ = tx.send(pair.translate(&text, &flag, en, false).map(|r| r.text));
                ctx.request_repaint();
            });
        }
        if !self.error.is_empty() {
            ui.colored_label(RED, &self.error);
        }
        if !self.value.is_empty() {
            ui.colored_label(green(), &self.value);
            let r = ui.allocate_space(vec2(w, 32.)).1;
            if controls::choice(ui, r, t("Kopírovat překlad", "Copy translation"), false).clicked()
            {
                ui.ctx().copy_text(self.value.clone())
            }
        }
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.cancel()
    }
}
#[test]
fn swap_never_targets_auto() {
    let mut l = Languages::default();
    l.reverse();
    assert_eq!((&*l.source, &*l.target), ("cs", "en"));
}

#[test]
fn detected_reply_language() {
    let l = Languages::default();
    assert_eq!(l.reply("de").target, "de");
    assert_eq!(l.reply("cs").target, "en");
    assert_eq!(l.reply("xyz").target, "en");
    assert_eq!(l.reply("zh-TW").target, "zh-CN");
    assert_eq!(l.reply("pl").source, "cs");
}

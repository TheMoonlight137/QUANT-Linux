use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use layout::{green, MUTED, RED, tr};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    thread,
};
#[cfg(windows)]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

#[cfg(windows)]
fn actions(msg: &V) -> Vec<INPUT> {
    let mut list = Vec::new();
    let mouse = |flags, dx, dy, wheel: i32| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                dx,
                dy,
                mouseData: wheel as _,
                ..Default::default()
            },
        },
    };
    let mut key = |vk, scan, flags| {
        for dw in [flags, flags | KEYEVENTF_KEYUP] {
            list.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: scan,
                        dwFlags: dw,
                        ..Default::default()
                    },
                },
            });
        }
    };
    let delta = |k: &str| msg[k].as_i64().unwrap_or_default().clamp(-300, 300) as i32;
    match msg["k"].as_str().unwrap_or_default() {
        "move" => list.push(mouse(MOUSEEVENTF_MOVE, delta("x"), delta("y"), 0)),
        "left" => list.extend([
            mouse(MOUSEEVENTF_LEFTDOWN, 0, 0, 0),
            mouse(MOUSEEVENTF_LEFTUP, 0, 0, 0),
        ]),
        "right" => list.extend([
            mouse(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0),
            mouse(MOUSEEVENTF_RIGHTUP, 0, 0, 0),
        ]),
        "up" => list.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, 120)),
        "down" => list.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, -120)),
        "text" => {
            for c in msg["text"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(400)
            {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    key(0, *unit, KEYEVENTF_UNICODE)
                }
            }
        }
        "erase" => key(VK_BACK, 0, 0),
        "delete" => key(VK_DELETE, 0, KEYEVENTF_EXTENDEDKEY),
        "cursorLeft" => key(VK_LEFT, 0, KEYEVENTF_EXTENDEDKEY),
        "cursorRight" => key(VK_RIGHT, 0, KEYEVENTF_EXTENDEDKEY),
        "space" => key(VK_SPACE, 0, 0),
        "back" => key(VK_PRIOR, 0, KEYEVENTF_EXTENDEDKEY),
        "forward" => key(VK_NEXT, 0, KEYEVENTF_EXTENDEDKEY),
        "play" => key(VK_MEDIA_PLAY_PAUSE, 0, KEYEVENTF_EXTENDEDKEY),
        "prev" => key(VK_MEDIA_PREV_TRACK, 0, KEYEVENTF_EXTENDEDKEY),
        "next" => key(VK_MEDIA_NEXT_TRACK, 0, KEYEVENTF_EXTENDEDKEY),
        "less" => key(VK_VOLUME_DOWN, 0, KEYEVENTF_EXTENDEDKEY),
        "more" => key(VK_VOLUME_UP, 0, KEYEVENTF_EXTENDEDKEY),
        _ => {}
    }
    list
}
#[cfg(windows)]
fn dispatch_input(msg: &V) {
    let list = actions(msg);
    if !list.is_empty() {
        unsafe {
            SendInput(
                list.len() as _,
                list.as_ptr(),
                std::mem::size_of::<INPUT>() as _,
            );
        }
    }
}

/// Translate a phone input message into local commands. On Linux pointer and
/// keyboard events are injected through the session's input tools; the same
/// allow-list of actions as on Windows is kept.
#[cfg(not(windows))]
fn actions(msg: &V) -> Vec<Vec<String>> {
    let mut list: Vec<Vec<String>> = Vec::new();
    let delta = |k: &str| msg[k].as_i64().unwrap_or_default().clamp(-300, 300);
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let has = |name: &str| {
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|p| p.join(name).is_file())
        })
    };
    let cmd = |args: &[&str]| args.iter().map(|s| (*s).to_owned()).collect::<Vec<String>>();
    let key = |name: &str| -> Vec<String> {
        if wayland && has("wtype") {
            cmd(&["wtype", "-k", name])
        } else {
            cmd(&["xdotool", "key", "--clearmodifiers", name])
        }
    };
    let click = |button: &str| -> Vec<String> {
        if has("xdotool") {
            cmd(&["xdotool", "click", button])
        } else {
            let code = match button { "1" => "0xC0", "3" => "0xC1", _ => "0xC0" };
            cmd(&["ydotool", "click", code])
        }
    };
    match msg["k"].as_str().unwrap_or_default() {
        "move" => {
            let (dx, dy) = (delta("x"), delta("y"));
            if dx == 0 && dy == 0 {
                return list;
            }
            if let Ok(out) = Command::new("hyprctl").arg("cursorpos").output()
                && out.status.success()
                && let Ok(text) = String::from_utf8(out.stdout)
                && let Some((x, y)) = text.trim().split_once(',')
                && let (Ok(x), Ok(y)) = (x.trim().parse::<i64>(), y.trim().parse::<i64>())
            {
                let (nx, ny) = (x + dx, y + dy);
                list.push(cmd(&["hyprctl", "dispatch", "movecursor", &nx.to_string(), &ny.to_string()]));
            } else {
                list.push(cmd(&["xdotool", "mousemove_relative", "--", &dx.to_string(), &dy.to_string()]));
            }
        }
        "left" => list.push(click("1")),
        "right" => list.push(click("3")),
        "up" => list.push(if has("xdotool") { cmd(&["xdotool", "click", "4"]) } else { cmd(&["ydotool", "click", "0x40"]) }),
        "down" => list.push(if has("xdotool") { cmd(&["xdotool", "click", "5"]) } else { cmd(&["ydotool", "click", "0x41"]) }),
        "text" => {
            let text: String = msg["text"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(400)
                .collect();
            if !text.is_empty() {
                if wayland && has("wtype") {
                    list.push(vec!["wtype".into(), "--".into(), text]);
                } else {
                    list.push(vec!["xdotool".into(), "type".into(), "--delay".into(), "12".into(), "--".into(), text]);
                }
            }
        }
        "erase" => list.push(key("BackSpace")),
        "delete" => list.push(key("Delete")),
        "cursorLeft" => list.push(key("Left")),
        "cursorRight" => list.push(key("Right")),
        "space" => list.push(key("space")),
        "back" => list.push(key("Prior")),
        "forward" => list.push(key("Next")),
        "play" => list.push(key("XF86AudioPlay")),
        "prev" => list.push(key("XF86AudioPrev")),
        "next" => list.push(key("XF86AudioNext")),
        "less" => list.push(cmd(&["pactl", "set-sink-volume", "@DEFAULT_SINK@", "-5%"])),
        "more" => list.push(cmd(&["pactl", "set-sink-volume", "@DEFAULT_SINK@", "+5%"])),
        _ => {}
    }
    list
}

#[cfg(not(windows))]
fn dispatch_input(msg: &V) {
    for args in actions(msg) {
        if let Some((program, rest)) = args.split_first() {
            let _ = Command::new(program)
                .args(rest)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

pub(super) fn media(key: &str) {
    if !matches!(key, "play" | "prev" | "next" | "less" | "more") {
        return;
    }
    dispatch_input(&json!({"k":key}));
}
enum Event {
    Info(V),

    Closed,
    Error(String),
}
struct Link {
    child: Child,
    live: Arc<AtomicBool>,
    events: mpsc::Receiver<Event>,
    tx: mpsc::SyncSender<V>,
    url: String,
    obs: String,
    qr: Option<qrcode::QrCode>,
    peer: String,
    browser: String,
    code: String,
    ready: bool,
    fingerprint: String,
    latest: Arc<Mutex<Option<(ColorImage, u64)>>>,
    fps: u64,
    preview: Option<TextureHandle>,
    player: Option<voice::Player>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.live.store(false, SeqCst);
        self.player = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn camera(encoded: &str) -> Option<ColorImage> {
    let data = B64.decode(encoded).ok()?;
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(data), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1280);
    limits.max_image_height = Some(1280);
    limits.max_alloc = Some(24 << 20);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(480, 360).to_rgb8();
    Some(ColorImage::from_rgb(
        [image.width() as _, image.height() as _],
        &image,
    ))
}
fn stream_desktop(
    live: Arc<AtomicBool>,
    tx: mpsc::SyncSender<V>,
    screen: Option<RECT>,
    events: mpsc::SyncSender<Event>,
) {
    thread::spawn(move || {
        let mut last = String::new();
        let mut previous = None;
        while live.load(SeqCst) {
            if let Some(r) = screen {
                if !monitors().iter().any(|a| {
                    (a.left, a.top, a.right, a.bottom) == (r.left, r.top, r.right, r.bottom)
                }) {
                    let _ = events.try_send(Event::Error("Display disconnected".into()));
                    break;
                }
                let Ok(img) = vision::grab(r, 1440) else {
                    let _ = events.try_send(Event::Error("Display unavailable".into()));
                    break;
                };
                if previous.as_ref() == Some(&img) {
                    thread::sleep(Duration::from_millis(100));
                    continue;
                }
                let mut jpeg = Vec::new();
                if image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 72)
                    .encode_image(&img)
                    .is_ok()
                    && tx.try_send(json!({"frame":B64.encode(jpeg)})).is_ok()
                {
                    previous = Some(img);
                }
                thread::sleep(Duration::from_millis(100));
            } else {
                let mut value = arboard::Clipboard::new()
                    .and_then(|mut c| c.get_text())
                    .unwrap_or_default();
                if value.len() > 65536 {
                    value.clear()
                }
                if value != last && tx.try_send(json!({"text":value})).is_ok() {
                    last = value
                }
                thread::sleep(Duration::from_millis(330));
            }
        }
    });
}
impl Link {
    fn start(
        ctx: Context,
        mode: &str,
        ip: &str,
        screen: Option<RECT>,
        en: bool,
        player: Option<voice::Player>,
        bookmark: &str,
        portal: Option<String>,
        deck: Option<(AppHandle, deck::Config, bool)>,
    ) -> Result<Self> {
        if !ip
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|a| a.is_private())
        {
            return Err("LAN".into());
        }
        let cert_path = dir().join("mobile-cert.pem");
        let key_path = dir().join("mobile-key.pem");
        let (cert, key) = if cert_path.exists() || key_path.exists() {
            (
                fs::read_to_string(cert_path).map_err(err)?,
                fs::read_to_string(key_path).map_err(err)?,
            )
        } else {
            let tls = rcgen::generate_simple_self_signed(vec![ip.into()]).map_err(err)?;
            (tls.cert.pem(), tls.key_pair.serialize_pem())
        };
        let config = json!({"ip":ip,"bookmark":bookmark,"portal":portal,"mode":mode,"en":en,"cert":cert,"key":key,"html":include_str!("../ui/mobile.html")});
        let mut child = engine::hidden(Command::new(engine::tool("node.exe")))
            .env_remove("NODE_OPTIONS")
            .args(["-e", include_str!("../ui/bridge.cjs")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(err)?;
        let mut writer = child.stdin.take().unwrap();
        let reader = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel::<V>(3);
        let (send, events) = mpsc::sync_channel(8);
        let live = Arc::new(AtomicBool::new(true));
        let active = live.clone();
        thread::spawn(move || {
            for msg in std::iter::once(config).chain(rx) {
                if !active.load(SeqCst) || writeln!(&mut writer, "{msg}").is_err() {
                    break;
                }
            }
        });
        let active = live.clone();
        let latest = Arc::new(Mutex::new(None));
        let slot = latest.clone();
        let to_node = tx.clone();
        let mode = mode.to_owned();
        let audio = player.as_ref().map(|p| p.tx.clone());
        thread::spawn(move || {
            let mut ready = false;
            let (commands, events) = mpsc::sync_channel(3);
            let mut deck = deck.map(|(app, config, pulse)| deck::Session {
                pulse,
                app,
                config,
                en,
                events,
            });
            for line in BufReader::new(reader).lines().map_while(|r| r.ok()) {
                if !active.load(SeqCst) {
                    break;
                }
                let Ok(v) = serde_json::from_str::<V>(&line) else {
                    continue;
                };
                if v["ready"] == true && !ready {
                    ready = true;
                    if mode == "deck"
                        && let Some(session) = deck.take()
                    {
                        let running = active.clone();
                        let relay = to_node.clone();
                        thread::spawn(move || session.run(running, relay));
                    }
                    if mode == "speaker" {
                        let running = active.clone();
                        let relay = to_node.clone();
                        let report = send.clone();
                        thread::spawn(move || {
                            if let Err(e) = sound::speaker(&running, |buf| {
                                let _ = relay.try_send(json!({"sound":B64.encode(buf)}));
                            }) {
                                let _ = report.try_send(Event::Error(e.to_string()));
                            }
                        });
                    }
                    if matches!(mode.as_str(), "second" | "clipboard") {
                        stream_desktop(active.clone(), to_node.clone(), screen, send.clone());
                    }
                }
                if ready {
                    if mode == "deck" && v["deck"].is_object() {
                        let _ = commands.try_send(v["deck"].clone());
                        continue;
                    }
                    if mode == "touchpad" && v["input"].is_object() {
                        if active.load(SeqCst) {
                            dispatch_input(&v["input"]);
                        }
                        continue;
                    }
                    if mode == "clipboard"
                        && let Some(s) = v["copy"].as_str()
                    {
                        if s.len() <= 65536 && active.load(SeqCst) {
                            let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text(s));
                        }
                        continue;
                    }
                    if mode == "wifimic"
                        && let Some(p) = &audio
                        && let Some(s) = v["pcm"].as_str()
                    {
                        if let Ok(raw) = B64.decode(s) {
                            let _ = p.try_send(
                                raw.chunks_exact(2)
                                    .map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.)
                                    .collect(),
                            );
                        }
                        continue;
                    }
                    if mode == "wificam"
                        && let Some(s) = v["jpeg"].as_str()
                    {
                        if let Some(img) = camera(s) {
                            *slot.lock().unwrap() =
                                Some((img, v["fps"].as_u64().unwrap_or_default()));
                            ctx.request_repaint();
                        }
                        continue;
                    }
                }
                if send.try_send(Event::Info(v)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
            active.store(false, SeqCst);
            let _ = send.try_send(Event::Closed);
            ctx.request_repaint();
        });
        Ok(Self {
            child,
            live,
            events,
            tx,
            url: String::new(),
            obs: String::new(),
            fingerprint: String::new(),
            qr: None,
            peer: String::new(),
            browser: String::new(),
            code: String::new(),
            ready: false,
            player,
            latest,
            fps: 0,
            preview: None,
        })
    }
    fn poll(&mut self, ctx: &Context, en: bool) -> Result<()> {
        if let Some(p) = &self.player
            && let Some(e) = p.error()
        {
            return Err(e);
        }
        if let Some((img, fps)) = self.latest.lock().unwrap().take() {
            self.fps = fps;
            if let Some(tex) = self.preview.as_mut() {
                tex.set(img, TextureOptions::LINEAR)
            } else {
                self.preview = Some(ctx.load_texture("camera", img, TextureOptions::LINEAR))
            }
        }
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Event::Error(e) => return Err(e),
                Event::Closed => {
                    return Err(if self.url.is_empty() {
                        tr(en, "Síť není dostupná", "Network unavailable")
                    } else {
                        tr(en, "Relace skončila", "Session ended")
                    }
                    .into());
                }
                Event::Info(v) => {
                    if let Some(url) = v["url"].as_str() {
                        self.url = url.into();
                        self.qr = Some(qrcode::QrCode::new(url).map_err(err)?);
                        self.obs = v["obs"].as_str().unwrap_or_default().into();
                        self.fingerprint = v["fingerprint"].as_str().unwrap_or_default().into();
                    }
                    if let Some(code) = v["pair"].as_str() {
                        self.peer = v["ip"].as_str().unwrap_or_default().into();
                        self.browser = v["browser"].as_str().unwrap_or_default().into();
                        self.code = code.into();
                    }
                    if v["ready"] == true {
                        self.ready = true;
                        self.qr = None
                    }
                    if v["clear"] == true {
                        self.preview = None;
                    }
                }
            }
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Settings {
    pub ip: String,
    display: String,
    output: String,
    gain: Option<u32>,
    bookmark: String,
    browser: String,
}
#[derive(Default)]
pub struct Panel {
    #[cfg(test)]
    pub demo: bool,
    network: phone::Panel,
    link: Option<Link>,
    message: String,
}
fn pairing(ui: &mut Ui, en: bool, qr: &qrcode::QrCode, url: &str, fingerprint: &str) {
    let t = |cs, en_| tr(en, cs, en_);
    let width = ui.available_width();
    let side = if controls::compact(ui) {
        (width * 0.46).min(146.)
    } else {
        (width * 0.43).min(216.)
    };
    let frame = ui.allocate_space(vec2(width, side.max(144.))).1;
    let square = Rect::from_min_size(frame.min, Vec2::splat(side));
    phone::paint_code(ui, square, qr);
    let col = frame.with_min_x(square.right() + 10.);
    let mut notes = ui.new_child(
        UiBuilder::new()
            .max_rect(col)
            .layout(Layout::top_down(Align::Min)),
    );
    notes.spacing_mut().item_spacing.y = 5.;
    notes.label(t(
        "Na stejné Wi-Fi načti QR a ověř kód.",
        "Scan on the same Wi-Fi and match the code.",
    ));
    notes.colored_label(green(), url.split('/').nth(2).unwrap_or_default());
    if notes
        .add_sized(
            [col.width(), 30.],
            Button::new(t("Kopírovat URL", "Copy URL")),
        )
        .clicked()
    {
        ui.ctx().copy_text(url.to_owned());
    }
    if notes.min_rect().bottom() > frame.bottom() {
        ui.add_space(notes.min_rect().bottom() - frame.bottom());
    }
    ui.add_space(4.);
    ui.colored_label(
        MUTED,
        t(
            "Použij důvěryhodnou Wi-Fi a ověř certifikát.",
            "Use trusted Wi-Fi and verify the certificate.",
        ),
    );
    ui.collapsing("SHA-256", |ui| {
        ui.add(Label::new(fingerprint).wrap());
    });
}
impl Panel {
    pub fn stop(&mut self) {
        self.link = None;
        self.network.scanned = false;
        self.message.clear();
    }
    pub fn ready(&self) -> bool {
        self.link
            .as_ref()
            .is_some_and(|l| l.ready && l.live.load(SeqCst))
    }
    pub fn active(&self) -> bool {
        self.link.is_some()
    }
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        en: bool,
        mode: &str,
        voice: &mut voice::Panel,
        real: bool,
        settings: &mut Settings,
        app: &AppHandle,
        tools: &suite::Settings,
        portal: &mut phone::Panel,
        folder: &Path,
    ) {
        let t = |cs, en_| tr(en, cs, en_);
        let width = ui.available_width();
        let row = |ui: &mut Ui| ui.allocate_space(vec2(width, 32.)).1;
        #[cfg(test)]
        if self.demo {
            let url = "https://192.168.1.12:35444/abcdefghijklmnopqrstuvwxyzi/";
            let r = row(ui);
            let _ = controls::choice(ui, r.with_min_x(r.right() - 84.), "Stop", false);
            ui.painter().text(
                r.left_center(),
                Align2::LEFT_CENTER,
                t("Párování", "Pairing"),
                controls::font(13., true),
                green(),
            );
            pairing(ui, en, &qrcode::QrCode::new(url).unwrap(), url, "TEST");
            return;
        }
        let description = match mode {
            "portal" => t(
                "Sdílí vybrané soubory a text oběma směry. Při přenosu můžeš QUANT minimalizovat.",
                "Shares selected files and text both ways. You can minimize QUANT during transfers.",
            ),
            "deck" => t(
                "Telefon ovládá tlačítka nastavená níže, včetně vybraných programů. Povol jen vlastní zařízení.",
                "The phone controls your configured buttons, including selected apps. Only allow your own device.",
            ),
            "speaker" => t(
                "Posílej veškerý zvuk výchozího výstupu PC do telefonu. Na telefonu klepni na Přehrát.",
                "Streams all audio from your default PC output. Tap Play on your phone.",
            ),
            "second" => t(
                "Sdílí vybraný monitor. Pro rozšíření plochy vyber druhou obrazovku už přidanou ve Windows.",
                "Streams one display. To extend your desktop, select a second display already added in Windows.",
            ),
            "wifimic" => t(
                "Mikrofon telefonu → výstup na PC",
                "Phone microphone → PC output",
            ),
            "wificam" => t(
                "V OBS přidej zdroj Prohlížeč přes místní URL a spusť virtuální kameru.",
                "Add the local URL as an OBS Browser source and start Virtual Camera.",
            ),
            "touchpad" => t(
                "Telefon bude moci ovládat kurzor, psát do aktivního okna a ovládat média.",
                "Allow this phone to move the mouse, type into the active window and control media.",
            ),
            _ => t(
                "Sdílí veškerý text ze schránky oběma směry včetně hesel. Před spuštěním schránku vyčisti.",
                "Shares clipboard text both ways, including passwords. Clear sensitive text before starting.",
            ),
        };
        if let Some(link) = &mut self.link
            && let Err(e) = link.poll(ui.ctx(), en)
        {
            let unavailable = link.url.is_empty() && !settings.bookmark.is_empty();
            self.stop();
            self.message = if unavailable {
                format!(
                    "{} · {}",
                    e,
                    t(
                        "Ověř síť nebo vypni stejný odkaz a zkus nový QR kód.",
                        "Check the network or turn off link reuse and try a fresh QR code."
                    )
                )
            } else {
                e
            };
        }
        if let Some(link) = &mut self.link {
            ui.ctx().request_repaint_after(Duration::from_millis(450));
            let r = row(ui);
            if controls::choice(ui, r.with_min_x(r.right() - 84.), "Stop", false).clicked() {
                self.stop();
                return;
            }
            ui.painter().text(
                r.left_center(),
                Align2::LEFT_CENTER,
                if link.ready {
                    format!("{} · {}", t("Připojeno", "Connected"), link.peer)
                } else {
                    t("Párování", "Pairing").to_owned()
                },
                controls::font(13., true),
                green(),
            );
            if !link.ready && !link.code.is_empty() {
                ui.heading(format!("{}   ·   {}", link.code, link.peer));
                if !link.browser.is_empty() && settings.browser == link.browser {
                    ui.colored_label(
                        green(),
                        t("Dříve použitý prohlížeč", "Previously used browser"),
                    );
                }
                ui.label(t(
                    "Ověř stejný kód v telefonu.",
                    "Match the code on your phone.",
                ));
                ui.colored_label(MUTED, description);
                let r = row(ui);
                if controls::button(
                    ui,
                    r,
                    t("Povolit připojení", "Allow connection"),
                    true,
                    true,
                )
                .clicked()
                {
                    if link.tx.try_send(json!({"allow":link.code})).is_ok() {
                        settings.browser.clone_from(&link.browser);
                    }
                }
            } else if let Some(qr) = &link.qr {
                if !settings.bookmark.is_empty() {
                    ui.colored_label(
                        green(),
                        t(
                            "Otevři uloženou záložku nebo načti QR.",
                            "Open your bookmark or scan the QR.",
                        ),
                    );
                }
                pairing(ui, en, qr, &link.url, &link.fingerprint);
            } else if link.ready {
                if !link.obs.is_empty() {
                    let r = row(ui);
                    if controls::button(
                        ui,
                        r,
                        t("Kopírovat URL pro OBS", "Copy OBS URL"),
                        true,
                        true,
                    )
                    .clicked()
                    {
                        ui.ctx().copy_text(link.obs.clone());
                    }
                    if let Some(tex) = &link.preview {
                        if link.fps > 0 {
                            ui.colored_label(green(), format!("{} FPS", link.fps));
                        }
                        let sz = tex.size_vec2();
                        ui.image((tex.id(), sz * (width / sz.x).min(1.)));
                    }
                }
                ui.label(description);
                ui.colored_label(
                    MUTED,
                    t(
                        "Odchod z nástroje relaci ukončí. Limit 2 hodiny.",
                        "Leaving the tool ends the session. Limit 2 hours.",
                    ),
                );
            } else {
                ui.spinner();
            }
            return;
        }
        if mode == "portal" && !controls::compact(ui) {
            suite::preview(ui, 1, en, "", "", 0);
        }
        let net = &mut self.network;
        if !net.scanned && real {
            net.scan(&settings.ip)
        }
        let r = row(ui);
        let area = r.with_max_x(r.right() - 86.);
        if net.devices.is_empty() {
            ui.painter().text(
                area.left_center(),
                Align2::LEFT_CENTER,
                t("Chybí místní síť", "No local network"),
                controls::font(13., true),
                MUTED,
            );
        } else {
            let before = net.ip.clone();
            controls::combo(ui, area, "local", "", &mut net.ip, &net.devices);
            if before != net.ip {
                settings.ip = net.ip.clone();
            }
        }
        if controls::choice(
            ui,
            r.with_min_x(r.right() - 80.),
            t("Obnovit", "Refresh"),
            false,
        )
        .clicked()
        {
            net.scan(&settings.ip)
        }
        let mut monitor = None;
        if mode == "second" {
            let screens = vision::screens(en);
            if !screens.iter().any(|(id, _)| id == &settings.display) {
                settings.display = "0".into();
            }
            let r = row(ui);
            controls::combo(ui, r, "screen", "", &mut settings.display, &screens);
            monitor = monitors()
                .get(settings.display.parse::<usize>().unwrap_or_default())
                .copied();
        }
        let output_ready = mode != "wifimic"
            || voice.mobile_setup(ui, en, real, &mut settings.output, &mut settings.gain);
        ui.label(description);
        let mut remember = !settings.bookmark.is_empty();
        suite::toggle(
            ui,
            &mut remember,
            t(
                "Stejný odkaz pro mobilní nástroje",
                "Reuse link for mobile tools",
            ),
        );
        if remember {
            if settings.bookmark.is_empty() {
                settings.bookmark = uuid::Uuid::new_v4().simple().to_string();
            }
            controls::hint(
                ui,
                t(
                    "Ulož si stránku v telefonu. Příště spusť nástroj a otevři záložku. Kód potvrď vždy. Vypnutím volby odkaz zrušíš.",
                    "Bookmark the page on your phone. Next time start the tool and open the bookmark. Always confirm the code. Uncheck to revoke the link.",
                ),
            );
        } else {
            settings.bookmark.clear();
            settings.browser.clear();
        }
        let enabled = !net.ip.is_empty() && output_ready && (mode != "second" || monitor.is_some());
        ui.add_enabled_ui(enabled, |ui| {
            let r = row(ui);
            if controls::button(
                ui,
                r,
                if remember {
                    t("Spustit párování", "Start pairing")
                } else {
                    t("Vytvořit QR kód", "Create pairing QR")
                },
                true,
                true,
            )
            .clicked()
            {
                self.message.clear();
                let player = (mode == "wifimic").then(|| voice.start(false));
                settings.ip.clone_from(&net.ip);
                let relay = if mode == "portal" {
                    match portal.portal_start(folder.join("Phone")) {
                        Ok(url) => Some(url),
                        Err(e) => {
                            self.message = e;
                            return;
                        }
                    }
                } else {
                    None
                };
                match Link::start(
                    ui.ctx().clone(),
                    mode,
                    &net.ip,
                    monitor,
                    en,
                    player,
                    &settings.bookmark,
                    relay,
                    (mode == "deck").then(|| (app.clone(), tools.deck.clone(), tools.pulse)),
                ) {
                    Ok(link) => {
                        self.link = Some(link);
                        ui.ctx().request_repaint();
                    }
                    Err(e) => self.message = e,
                }
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(RED, &self.message);
        }
        if matches!(mode, "deck" | "portal") {
            return;
        }
        if mode == "wifimic" {
            voice::routing(ui, en);
        }
        if controls::compact(ui) {
            ui.colored_label(
                MUTED,
                t(
                    "Stejná Wi-Fi • Otevři QR v telefonu a potvrď kód na PC.",
                    "Same Wi-Fi • Open the QR on your phone and confirm the code on your PC.",
                ),
            );
        } else {
            ui.add_space(6.);
            ui.separator();
            for (step, heading, hint) in [
                (
                    "01",
                    t("Připojení", "Connect"),
                    t(
                        "Na stejné Wi-Fi otevři QR ve fotoaparátu telefonu. Vyber adresu své domácí sítě.",
                        "Use the same Wi-Fi and scan the QR with your phone camera. Choose your home network address.",
                    ),
                ),
                (
                    "02",
                    t("Ověření", "Verify"),
                    t(
                        "Ověř adresu a šestimístný kód. Povol jen svůj telefon. Relace se ukončí při odchodu z nástroje.",
                        "Match the address and six-digit code. Allow only your own phone. Leaving this tool stops the session.",
                    ),
                ),
                (
                    "03",
                    t("Použití", "Use"),
                    match mode {
                        "wifimic" | "wificam" => t(
                            "Klepni na Spustit a povol přístup v telefonu. Prohlížeč může vyžadovat důvěryhodný certifikát HTTPS.",
                            "Tap Start and grant access on your phone. The browser may require a trusted HTTPS certificate.",
                        ),
                        "touchpad" => t(
                            "Klepnutí je levé tlačítko, podržení pravé. Page Up a Page Down ovládají prezentaci.",
                            "Tap to left click or hold to right click. Use Page Up and Page Down to present slides.",
                        ),
                        "clipboard" => t(
                            "Po zkopírování na PC klepni v telefonu na Kopírovat. Pro opačný směr použij spodní pole.",
                            "After copying on PC, tap Copy on the phone. Use the lower field for the other direction.",
                        ),
                        "second" => t(
                            "Otoč zařízení na šířku a klepni na Celá obrazovka.",
                            "Turn your device sideways and tap Full screen.",
                        ),
                        _ => t(
                            "Nech stránku otevřenou. Hlasitost ovládej v telefonu.",
                            "Keep the page open. Adjust the volume on your phone.",
                        ),
                    },
                ),
            ] {
                ui.horizontal(|ui| {
                    ui.colored_label(green(), step);
                    ui.strong(heading);
                });
                ui.colored_label(MUTED, hint);
            }
        }
    }
}
#[cfg(windows)]
#[test]
fn allowed_controls_only() {
    assert!(actions(&json!({"k":"unknown"})).is_empty());
    assert_eq!(
        unsafe { actions(&json!({"k":"erase"}))[0].Anonymous.ki.wVk },
        VK_BACK
    );
    assert_eq!(actions(&json!({"k":"text","text":"ž🙂\n"})).len(), 6);
    let m = actions(&json!({"k":"move","x":4000,"y":-600}));
    assert_eq!(unsafe { m[0].Anonymous.mi.dx }, 300);
}

#[test]
fn paired_loopback_only() {
    let tls = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode_image(&image::RgbImage::new(32, 32))
        .unwrap();
    let encoded = B64.encode(jpeg);
    assert!(camera(&encoded).is_some());
    let folder = tempfile::tempdir().unwrap();
    let mut portal = phone::Panel::default();
    let file = folder.path().join("from.txt");
    fs::write(&file, b"from PC").unwrap();
    portal.extend(vec![file]);
    portal.portal_text("Here");
    let relay = portal.portal_start(folder.path().into()).unwrap();
    let cfg = json!({"portal":relay,"ip":"127.0.0.1","en":false,"jpeg":encoded,"cert":tls.cert.pem(),"key":tls.key_pair.serialize_pem(),"html":include_str!("../ui/mobile.html"),"script":include_str!("../ui/bridge.cjs")});
    let mut child = engine::hidden(Command::new(engine::tool("node.exe")))
        .args(["-e", include_str!("../ui/bridge.test.cjs")])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{cfg}").unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(fs::read(folder.path().join("phone.txt")).unwrap(), b"hello");
}

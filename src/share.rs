use super::*;
use controls::{button, choice, font};
use layout::{green, MUTED, RED, TEXT, tr};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
const PROGRAM: &str = concat!(
    include_str!("../ui/send.cjs"),
    r#"
process.stdin.on('end',()=>process.exit(2)).resume();
transfer(process.argv[1],process.argv[2],Number(process.argv[3]),msg=>console.log(msg))
.then(()=>{console.log('done');process.exit(0)},e=>{console.log('error '+e.message);process.exit(1)});
"#
);

struct Upload {
    child: Child,
    rx: mpsc::Receiver<String>,
    url: String,
    bytes: u64,
    ready: bool,
    sending: bool,
    copied: bool,
}
impl Drop for Upload {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Upload {
    fn start(file: &Path, len: u64) -> std::io::Result<Self> {
        let url = format!("https://ppng.io/{}", uuid::Uuid::new_v4().simple());
        Self::connect(file, len, url)
    }
    fn connect(file: &Path, len: u64, url: String) -> std::io::Result<Self> {
        let mut cmd = engine::hidden(Command::new(engine::tool("node.exe")));
        let mut child = cmd
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_TLS_REJECT_UNAUTHORIZED")
            .args(["-e", PROGRAM, "--", &url])
            .arg(file)
            .arg(len.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in reader.lines().map_while(|line| line.ok()) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            rx,
            url,
            bytes: 0,
            ready: false,
            sending: false,
            copied: false,
        })
    }
    fn poll(&mut self) -> Option<String> {
        loop {
            match self.rx.try_recv() {
                Ok(line) => match line.as_str() {
                    "waiting" => self.ready = true,
                    "sending" => self.sending = true,
                    "done" => return Some(line),
                    _ if line.starts_with("error ") => return Some(line),
                    _ => {
                        if let Ok(bytes) = line.parse() {
                            self.bytes = bytes;
                        }
                    }
                },
                Err(mpsc::TryRecvError::Disconnected) => return Some("error network".into()),
                Err(mpsc::TryRecvError::Empty) => return None,
            }
        }
    }
}
#[derive(Default)]
pub struct Panel {
    file: Option<(PathBuf, u64)>,
    upload: Option<Upload>,
    status: String,
}
impl Panel {
    pub fn active(&self) -> bool {
        self.upload.is_some()
    }
    pub fn poll(&mut self, ctx: &Context) {
        if let Some(upload) = &mut self.upload {
            if let Some(msg) = upload.poll() {
                self.status = msg;
                self.upload = None;
            }
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }
    fn select(&mut self, path: PathBuf) {
        self.file = None;
        if let Ok(meta) = path.metadata()
            && meta.is_file()
            && meta.len() > 0
        {
            self.file = Some((path, meta.len()));
            self.status.clear();
        } else {
            self.status = "empty".into();
        }
    }
}
pub fn bytes(n: u64) -> String {
    let mut value = n as f64;
    for unit in ["B", "KB", "MB", "GB", "TB", "PB"] {
        if value < 1024. {
            return format!("{value:.1} {unit}");
        }
        value /= 1024.;
    }
    format!("{n} B")
}
impl App {
    pub fn share_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        let p = &mut self.share;
        let small = controls::compact(ui);
        let h = if small { 32. } else { 40. };
        let width = ui.available_width();
        let row = |ui: &mut Ui, h: f32| ui.allocate_space(vec2(width, h)).1;
        if !p.active() {
            let zone = row(ui, if small { 64. } else { 112. });
            let hover = ui
                .interact(zone, ui.id().with("drop-link"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let drag = ui.input(|i| !i.raw.hovered_files.is_empty());
            ui.painter().rect(
                zone,
                10,
                layout::FIELD,
                Stroke::new(
                    1_f32,
                    if drag || hover.hovered() {
                        green()
                    } else {
                        layout::LINE
                    },
                ),
                StrokeKind::Inside,
            );
            let (title, detail) = match &p.file {
                Some((path, size)) => (
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                    format!("{}  ·  {}", bytes(*size), t("Změnit soubor", "Change file")),
                ),
                None => (
                    t("Přetáhni sem soubor", "Drop a file here").into(),
                    t("nebo ho vyber kliknutím", "or click to browse").into(),
                ),
            };
            let g = controls::single_line(
                ui,
                &title,
                font(if small { 14. } else { 17. }, true),
                TEXT,
                width - 22.,
            );
            ui.painter().galley(
                zone.center() - vec2(g.size().x / 2., g.size().y + 2.),
                g,
                TEXT,
            );
            ui.painter().text(
                zone.center() + vec2(0., 11.),
                Align2::CENTER_CENTER,
                detail,
                font(13., false),
                green(),
            );
            if let Some((file, _)) = &p.file {
                controls::tooltip(&hover, &file.display().to_string());
            }
            let dropped = ui.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .collect::<Vec<_>>()
            });
            if dropped.len() > 1 {
                p.file = None;
                p.status = "multiple".into();
            } else if let Some(path) = dropped.into_iter().next() {
                p.select(path);
            } else if hover.clicked()
                && let Some(file) = rfd::FileDialog::new().pick_file()
            {
                p.select(file);
            }
            ui.label(t(
                "Jednorázový odkaz · bez účtu",
                "One-time link · no account",
            ));
            ui.colored_label(MUTED,t("Přes ppng.io může soubor stáhnout první, kdo odkaz otevře. Služba vidí obsah. Nesdílej citlivá data.","The first to open the link downloads via ppng.io. The relay can read the file. Avoid sensitive data."));
            let start = ui
                .add_enabled_ui(p.file.is_some(), |ui| {
                    let r = row(ui, h);
                    button(ui, r, t("Vytvořit odkaz", "Create link"), true, true).clicked()
                })
                .inner;
            if start && let Some((path, size)) = &p.file {
                match Upload::start(path, *size) {
                    Ok(upload) => {
                        p.upload = Some(upload);
                        p.status.clear();
                        ui.ctx().request_repaint();
                    }
                    Err(e) => self.notice = e.to_string(),
                }
            }
            if !p.status.is_empty() {
                let status = match p.status.as_str() {
                    "done" => t(
                        "Přenos dokončen. Odkaz už neplatí.",
                        "Transfer complete. Link expired.",
                    ),
                    "stopped" => t("Sdílení ukončeno.", "Sharing stopped."),
                    "multiple" => t("Vyber jen jeden soubor.", "Choose just one file."),
                    "empty" => t("Vyber neprázdný soubor.", "Choose a non-empty file."),
                    "error expired" => t(
                        "Odkaz po 30 minutách vypršel.",
                        "Link expired after 30 minutes.",
                    ),
                    "error changed" => t(
                        "Soubor se změnil. Vyber ho znovu.",
                        "File changed. Choose it again.",
                    ),
                    _ => t(
                        "Přenos se nezdařil. Zkontroluj připojení a vytvoř nový odkaz.",
                        "Transfer failed. Check your connection and create a new link.",
                    ),
                };
                ui.colored_label(
                    if p.status.starts_with("error") {
                        RED
                    } else {
                        green()
                    },
                    status,
                );
            }
            controls::hint(
                ui,
                t(
                    "Nech QUANT spuštěný. Příjemce má 30 minut na zahájení stahování.",
                    "Keep QUANT running. The recipient has 30 minutes to start downloading.",
                ),
            );
        } else if let Some(u) = &mut p.upload {
            let (file, len) = p.file.as_ref().unwrap();
            ui.add(
                Label::new(
                    RichText::new(file.file_name().unwrap_or_default().to_string_lossy()).strong(),
                )
                .truncate(),
            );
            ui.colored_label(
                green(),
                if u.sending {
                    t("Odesílám", "Sending")
                } else if u.ready {
                    t("Čekám na stažení", "Waiting for download")
                } else {
                    t("Připojuji se k ppng.io…", "Connecting to ppng.io…")
                },
            );
            if u.ready && !u.sending {
                let mut url = u.url.as_str();
                ui.add(TextEdit::singleline(&mut url).desired_width(f32::INFINITY));
                let r = row(ui, h);
                if button(
                    ui,
                    r,
                    if u.copied {
                        t("Zkopírováno", "Copied")
                    } else {
                        t("Kopírovat odkaz", "Copy link")
                    },
                    true,
                    true,
                )
                .clicked()
                {
                    ui.ctx().copy_text(u.url.clone());
                    u.copied = true;
                }
            } else if u.sending {
                ui.add(
                    ProgressBar::new((u.bytes as f64 / *len as f64) as f32)
                        .fill(green())
                        .text(format!("{} / {}", bytes(u.bytes), bytes(*len))),
                );
            }
            let r = row(ui, h);
            if choice(ui, r, t("Ukončit sdílení", "Stop sharing"), false).clicked() {
                p.upload = None;
                p.status = "stopped".into();
            }
            controls::hint(
                ui,
                t(
                    "Nech QUANT spuštěný. Automatický náhled v chatu může odkaz spotřebovat. Pošli ho bez náhledu.",
                    "Keep QUANT running. Disable chat link previews so they don't use up the link.",
                ),
            );
        }
    }
}

#[test]
fn link_streams_from_bundled_node_to_test_relay() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("Příběh #1.dat");
    let sample = (0..1_200_781).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    fs::write(&file, &sample).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/random", listener.local_addr().unwrap());
    let mut upload = Upload::connect(&file, sample.len() as u64, url).unwrap();
    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    let wait = || {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    };
    let stream = loop {
        if let Ok((s, _)) = listener.accept() {
            break s;
        }
        wait();
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut stream = BufReader::new(stream);
    let mut header = String::new();
    while !header.ends_with("\r\n\r\n") {
        assert_ne!(stream.read_line(&mut header).unwrap(), 0);
    }
    assert!(
        header.starts_with("PUT /random HTTP/1.1") && header.contains("filename*=UTF-8''P%C5%99")
    );
    assert!(header.contains(&format!("Content-Length: {}", sample.len())));
    let greeting = "[INFO] Waiting for 1 receiver(s)...\n";
    let begin = "[INFO] Start sending to 1 receiver(s)!\n";
    let end = "[INFO] All receiver(s) was/were received successfully.\n";
    write!(
        stream.get_mut(),
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{greeting}",
        greeting.len() + begin.len() + end.len()
    )
    .unwrap();
    while !upload.ready {
        assert!(upload.poll().is_none());
        wait();
    }
    assert!(!upload.sending && stream.buffer().is_empty());
    stream.get_mut().write_all(begin.as_bytes()).unwrap();
    let mut bytes = vec![0; sample.len()];
    stream.read_exact(&mut bytes).unwrap();
    assert_eq!(bytes, sample);
    stream.get_mut().write_all(end.as_bytes()).unwrap();
    loop {
        if let Some(msg) = upload.poll() {
            assert_eq!(msg, "done");
            break;
        }
        wait();
    }
}

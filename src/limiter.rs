use super::*;
mod graph;
mod picker;
use layout::{green, LINE, MUTED, RED, TEXT, tr};
use sha2::{Digest, Sha256};
use std::{collections::VecDeque, process::Command};

const ASSETS: [(&str, &str); 2] = [
    (
        "WinDivert.dll",
        "C1E060EE19444A259B2162F8AF0F3FE8C4428A1C6F694DCE20DE194AC8D7D9A2",
    ),
    (
        "WinDivert64.sys",
        "8DA085332782708D8767BCACE5327A6EC7283C17CFB85E40B03CD2323A90DDC2",
    ),
];
fn cache() -> PathBuf {
    dir().join("WinDivert-2.2.2")
}
fn checked(path: &Path, sum: &str) -> Result<Vec<u8>> {
    let bytes = fs::read(path).map_err(err)?;
    if format!("{:X}", Sha256::digest(&bytes)) != sum {
        return Err("SHA-256".into());
    }
    Ok(bytes)
}
fn prepare() -> Result<()> {
    let path = cache();
    if ASSETS
        .iter()
        .all(|(name, hash)| checked(&path.join(name), hash).is_ok())
    {
        return Ok(());
    }
    fs::create_dir_all(&path).map_err(err)?;
    let tmp = tempfile::tempdir_in(&path).map_err(err)?;
    let sys = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Windows")?).join("System32");
    let run = |exe: &str, args: &[&str]| -> Result<()> {
        let ok = Command::new(sys.join(exe))
            .args(args)
            .current_dir(tmp.path())
            .status()
            .map_err(err)?;
        if !ok.success() {
            return Err(exe.into());
        }
        Ok(())
    };
    run(
        "curl.exe",
        &[
            "-q",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--max-time",
            "90",
            "-o",
            "driver.zip",
            "https://github.com/basil00/WinDivert/releases/download/v2.2.2/WinDivert-2.2.2-A.zip",
        ],
    )?;
    checked(
        &tmp.path().join("driver.zip"),
        "63CB41763BB4B20F600B6DE04E991A9C2BE73279E317D4D82F237B150C5F3F15",
    )?;
    run(
        "tar.exe",
        &[
            "-xf",
            "driver.zip",
            "WinDivert-2.2.2-A/x64/WinDivert.dll",
            "WinDivert-2.2.2-A/x64/WinDivert64.sys",
        ],
    )?;
    for (name, hash) in ASSETS {
        let src = tmp.path().join("WinDivert-2.2.2-A/x64").join(name);
        checked(&src, hash)?;
        fs::rename(src, path.join(name)).map_err(err)?;
    }
    Ok(())
}

unsafe extern "C" {
    fn ql_start(key: *const u16, image: *const u16, rate: i64, pid: u32, created: u64) -> usize;
    fn ql_birth(pid: u32) -> u64;
    fn ql_poll(session: usize, rate: i64, bytes: *mut i64) -> i32;
    fn ql_stop(session: usize);
    fn ql_worker(key: *const u16, path: *const u16) -> i32;
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
struct Session(usize);
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { ql_stop(self.0) }
    }
}

// Reverify and copy the exact bytes into a fresh administrator-only location.
// Never load a DLL in-place from the user-writable download cache.
#[cfg(windows)]
pub fn worker() -> i32 {
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
    };
    let Some(key) = std::env::args_os()
        .nth(2)
        .and_then(|v| v.into_string().ok())
        .and_then(|s| uuid::Uuid::parse_str(&s).ok())
    else {
        return 1;
    };
    if std::env::args_os().nth(3).as_deref() == Some(std::ffi::OsStr::new("monitor")) {
        return unsafe { ql_worker(wide(&key.to_string()).as_ptr(), std::ptr::null()) };
    }
    let base = unsafe {
        let Ok(p) = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None) else {
            return 1;
        };
        let value = p.to_string();
        CoTaskMemFree(Some(p.0.cast()));
        let Ok(path) = value else { return 1 };
        PathBuf::from(path)
    };
    let Ok(tmp) = tempfile::Builder::new()
        .prefix("QUANT-Limiter-")
        .tempdir_in(base)
    else {
        return 1;
    };
    for (name, hash) in ASSETS {
        let Ok(bytes) = checked(&cache().join(name), hash) else {
            return 1;
        };
        if fs::write(tmp.path().join(name), bytes).is_err() {
            return 1;
        }
    }
    let dll = tmp.path().join("WinDivert.dll");
    unsafe {
        ql_worker(
            wide(&key.to_string()).as_ptr(),
            wide(&dll.to_string_lossy()).as_ptr(),
        )
    }
}

#[cfg(not(windows))]
pub fn worker() -> i32 {
    // Traffic shaping with WinDivert is Windows only.
    1
}

// Linux placeholder symbols so the unmodified panel links. The Windows driver
// implements packet redirection; on Linux the limiter reports unavailable.
#[cfg(not(windows))]
mod native_stub {
    use super::*;
    #[unsafe(no_mangle)]
    extern "C" fn ql_start(_key: *const u16, _image: *const u16, _rate: i64, _pid: u32, _created: u64) -> usize { 0 }
    #[unsafe(no_mangle)]
    extern "C" fn ql_birth(_pid: u32) -> u64 { 0 }
    #[unsafe(no_mangle)]
    extern "C" fn ql_poll(_session: usize, _rate: i64, _bytes: *mut i64) -> i32 { -1 }
    #[unsafe(no_mangle)]
    extern "C" fn ql_stop(_session: usize) {}
    #[unsafe(no_mangle)]
    extern "C" fn ql_worker(_key: *const u16, _path: *const u16) -> i32 { 1 }
    #[unsafe(no_mangle)]
    extern "C" fn ql_adapters(_out: *mut std::ffi::c_void, _capacity: u32) -> i32 { 0 }
    #[unsafe(no_mangle)]
    extern "C" fn ql_rates(_session: usize, _out: *mut std::ffi::c_void, _capacity: u32) -> i32 { 0 }
    #[unsafe(no_mangle)]
    extern "C" fn ql_test_wait(_bytes: u32, _rate: i64) {}
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    image: String,
    kbps: u32,
    megabytes: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            image: String::new(),
            kbps: 25000,
            megabytes: false,
        }
    }
}
impl Settings {
    fn rate(&self) -> i64 {
        i64::from(self.kbps.clamp(100, 10_000_000)) * 125
    }
    fn divisor(&self) -> f64 {
        if self.megabytes { 8000. } else { 1000. }
    }
    fn unit(&self) -> &'static str {
        if self.megabytes { "MB/s" } else { "Mb/s" }
    }
}
#[derive(Default)]
pub struct Panel {
    session: Option<Session>,
    preparing: Option<mpsc::Receiver<Result<()>>>,
    picker: picker::Picker,
    target: Option<picker::Target>,
    status: i32,
    graph: graph::Graph,
    failure: Option<String>,
}
impl Panel {
    fn tick(&mut self, ui: &Ui, en: bool, s: &Settings) {
        if let Some(rx) = &self.preparing {
            ui.ctx().request_repaint_after(Duration::from_millis(150));
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(Ok(())) => {
                    let key = wide(&uuid::Uuid::new_v4().to_string());
                    let image = wide(
                        self.target
                            .as_ref()
                            .map_or(s.image.as_str(), |p| p.name.as_str()),
                    );
                    if image.len() > 260 {
                        self.preparing = None;
                        self.failure = Some("Invalid name".into());
                        return;
                    }
                    let (pid, created) =
                        self.target.as_ref().map_or((0, 0), |p| (p.pid, p.created));
                    let handle =
                        unsafe { ql_start(key.as_ptr(), image.as_ptr(), s.rate(), pid, created) };
                    if handle == 0 {
                        self.failure = Some(
                            tr(en, "Spuštění nebylo potvrzeno.", "Launch was not approved.").into(),
                        )
                    } else {
                        self.session = Some(Session(handle));
                        self.graph = Default::default();
                        self.status = 0;
                    }
                }
                _ => {
                    self.failure = Some(
                        tr(
                            en,
                            "Stažení nebo ověření WinDivert selhalo.",
                            "Could not download or verify WinDivert.",
                        )
                        .into(),
                    )
                }
            }
            self.preparing = None;
        }
        if let Some(session) = &self.session {
            let mut total = 0;
            self.status = unsafe { ql_poll(session.0, s.rate(), &mut total) };
            if self.status < 0 {
                self.session = None;
                self.graph = Default::default();
                ui.ctx().request_repaint();
                if self.target.as_ref().is_some_and(|p| !p.alive()) {
                    self.failure = Some(
                        tr(
                            en,
                            "Vybraný proces skončil. Vyber jiný.",
                            "Selected process exited. Choose another.",
                        )
                        .into(),
                    );
                    return;
                }
                self.failure = Some(
                    tr(
                        en,
                        "Omezení skončilo. Zkontroluj oprávnění a dostupnost ovladače WinDivert.",
                        "Limiter stopped. Check permissions and WinDivert availability.",
                    )
                    .into(),
                );
                return;
            }
            self.graph.update(ui, Some(total));
        } else if !self.picker.open {
            self.graph.update(ui, None);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, en: bool, s: &mut Settings) {
        s.kbps = s.kbps.clamp(100, 10_000_000);
        self.tick(ui, en, s);
        let initial_rate = s.rate();
        let small = controls::compact(ui);
        let live = self.session.is_some();
        let pending = self.preparing.is_some();
        let gap = if small { 6. } else { 12. };
        ui.spacing_mut().item_spacing = Vec2::splat(gap);
        if self.picker.open {
            self.picker_ui(ui, en, s, live);
            return;
        }
        self.draw_graph(ui, en, s, small);
        if !small {
            ui.label(
                RichText::new(tr(en, "Cíl omezení", "Limit target"))
                    .font(controls::font(15., true)),
            );
        }
        self.target_row(ui, en, s, live, pending);
        let r = ui
            .allocate_space(vec2(ui.available_width(), if small { 30. } else { 40. }))
            .1;
        let tight = r.width() < 435.;
        let unit_w = if tight { 54. } else { 72. };
        let mb = r.with_min_x(r.right() - unit_w);
        let bit = mb.translate(vec2(-unit_w - 4., 0.));
        let edit = r.with_max_x(bit.left() - gap);
        let edit = edit.with_min_x(edit.right() - if tight { 77. } else { 112. });
        ui.painter().text(
            r.left_center(),
            Align2::LEFT_CENTER,
            if tight {
                "Limit"
            } else {
                tr(en, "Limit stahování", "Download limit")
            },
            controls::font(if small { 13. } else { 15. }, true),
            TEXT,
        );
        for (rect, unit, bytes, tip) in [
            (
                bit,
                "Mb/s",
                false,
                tr(en, "Megabity za sekundu", "Megabits per second"),
            ),
            (
                mb,
                "MB/s",
                true,
                tr(en, "Megabajty za sekundu", "Megabytes per second"),
            ),
        ] {
            if controls::choice(ui, rect, unit, s.megabytes == bytes)
                .on_hover_text(tip)
                .clicked()
            {
                s.megabytes = bytes;
            }
        }
        let k = s.divisor();
        let mut n = f64::from(s.kbps) / k;
        if controls::place(
            ui,
            edit,
            DragValue::new(&mut n)
                .speed(0.1)
                .range(100. / k..=10_000_000. / k)
                .max_decimals(4)
                .update_while_editing(false),
        )
        .changed()
        {
            s.kbps = (n * k).round() as u32;
        }
        let row = ui
            .allocate_space(vec2(ui.available_width(), if small { 30. } else { 40. }))
            .1;
        let w = (row.width() + gap) / 5.;
        for (i, preset) in [5, 10, 25, 50, 100].into_iter().enumerate() {
            let b = Rect::from_min_size(
                row.min + vec2(w * i as f32, 0.),
                vec2(w - gap, row.height()),
            );
            let rate = preset * k as u32;
            let label = if tight {
                preset.to_string()
            } else {
                format!("{preset} {}", s.unit())
            };
            if controls::choice(ui, b, &label, s.kbps == rate).clicked() {
                s.kbps = rate;
            }
        }
        if live && s.rate() != initial_rate {
            self.tick(ui, en, s);
        }
        if let Some(msg) = &self.failure {
            ui.colored_label(RED, msg);
        }
        if pending {
            ui.label(tr(en, "Připravuji WinDivert…", "Preparing WinDivert…"));
        } else if live {
            if layout::action_cell(ui, tr(en, "Vypnout limit", "Stop limiting"), false) {
                self.session = None;
                self.graph = Default::default();
                ui.ctx().request_repaint();
            }
        } else if layout::primary(ui, tr(en, "Zapnout limit", "Start limiting")) {
            if self.target.as_ref().is_some_and(|p| !p.alive()) {
                self.failure = Some(
                    tr(
                        en,
                        "Vybraný proces skončil. Vyber jiný.",
                        "Selected process exited. Choose another.",
                    )
                    .into(),
                );
                return;
            }
            self.failure = None;
            let (tx, rx) = mpsc::channel();
            self.preparing = Some(rx);
            ui.ctx().request_repaint();
            std::thread::spawn(move || {
                let _ = tx.send(prepare());
            });
        }
        if !pending && !live {
            ui.label(
                RichText::new(tr(
                    en,
                    "Zapnutí limitu vyžaduje WinDivert a souhlas správce.",
                    "Limiting requires WinDivert and admin approval.",
                ))
                .size(12.)
                .color(MUTED),
            );
        } else if live {
            ui.label(
                RichText::new(tr(
                    en,
                    "Limit se vypne při ukončení QUANT.",
                    "The limit stops when QUANT exits.",
                ))
                .size(12.)
                .color(MUTED),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units() {
        let mut s = Settings::default();
        assert_eq!(s.rate(), 3_125_000);
        s.megabytes = true;
        assert_eq!(s.kbps as f64 / s.divisor(), 3.125);
        assert_eq!(s.rate(), 3_125_000);
    }
    #[cfg(windows)]
    #[test]
    fn paced_download() {
        use std::{
            io::{Read, Write},
            net::{TcpListener, TcpStream},
        };
        unsafe extern "C" {
            fn ql_test_wait(bytes: u32, rate: i64);
        }
        let listen = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listen.local_addr().unwrap();
        let sender = std::thread::spawn(move || {
            let (mut client, _) = listen.accept().unwrap();
            client.write_all(&vec![42; 250000]).unwrap();
        });
        let mut stream = TcpStream::connect(address).unwrap();
        let now = Instant::now();
        let mut data = [0; 25000];
        for _ in 0..10 {
            stream.read_exact(&mut data).unwrap();
            unsafe {
                ql_test_wait(data.len() as u32, 250000);
            }
            assert!(data.iter().all(|&b| b == 42));
        }
        sender.join().unwrap();
        let elapsed = now.elapsed().as_secs_f32();
        println!("250000 bytes in {elapsed:.3}s");
        assert!((0.93..2.0).contains(&elapsed));
    }
}

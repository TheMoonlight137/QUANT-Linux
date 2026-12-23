use super::*;
use layout::{FIELD, green, MUTED, TEXT, tr};
use std::{collections::VecDeque, ffi::c_void, thread};
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    island: bool,
    pub edge: bool,
    floating: bool,
    shake: bool,
    fullscreen: bool,
    pub pulse: bool,
    remember: bool,
    paths: Vec<PathBuf>,
    pub deck: deck::Config,
}

#[derive(Clone)]
#[repr(C)]
struct Sample {
    cpu: f64,
    ram: f64,
    disk: f64,
    gpu: f64,
    vram: f64,
    capacity: f64,
    temp: f64,
    proc_cpu: f64,
    io: f64,
    proc_gpu: f64,
    cpu_name: [u16; 80],
    io_name: [u16; 80],
    gpu_name: [u16; 80],
}
unsafe extern "C" {
    fn q_meter() -> *mut c_void;
    fn q_sample(m: *mut c_void, s: *mut Sample);
    fn q_free_meter(m: *mut c_void);
    fn q_surface() -> *mut c_void;
    fn q_close(s: *mut c_void);
    fn q_event(s: *mut c_void) -> *const u16;
    fn q_tick(
        s: *mut c_void,
        flags: i32,
        status: *const u16,
        stats: *const u16,
        track: *const u16,
        paths: *const u16,
        n: i32,
    ) -> i32;
    fn q_drag(paths: *const u16) -> i32;
    fn q_track(out: *mut u16, size: i32);
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn string(s: &[u16]) -> String {
    String::from_utf16_lossy(s.split(|n| *n == 0).next().unwrap_or_default())
}
fn wide_string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}
fn paths(files: &[PathBuf]) -> String {
    files
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n")
}
fn pct(n: f64) -> String {
    if n < 0. {
        "–".into()
    } else {
        format!("{n:.0}%")
    }
}
impl Sample {
    fn take(m: *mut c_void) -> Self {
        let mut sample: Self = unsafe { std::mem::zeroed() };
        unsafe { q_sample(m, &mut sample) };
        sample
    }
    fn summary(&self) -> String {
        let mut label = format!(
            "CPU {}     GPU {}     RAM {}",
            pct(self.cpu),
            pct(self.gpu),
            pct(self.ram)
        );
        if self.temp > 0. {
            label += &format!("     {:.0} °C", self.temp)
        }
        label
    }
    fn values(&self) -> [f64; 4] {
        [self.cpu, self.gpu, self.ram, self.disk]
    }
}
#[derive(Default)]
struct Live {
    flags: i32,
    files: Arc<Vec<u16>>,
    transfer: Option<phone::Progress>,
    captured: Option<Instant>,
    count: usize,
    activity: String,
    history: VecDeque<(Instant, Sample)>,
    frozen: Vec<Sample>,
    track: String,
    key_error: bool,
    problem: bool,
}
impl Live {
    fn trim(&mut self, now: Instant) {
        self.history
            .retain(|(at, _)| now.duration_since(*at) < Duration::from_secs(30));
    }
    fn freeze(&mut self) {
        self.trim(Instant::now());
        if self.flags & 8 == 0 || self.history.is_empty() {
            return;
        }
        self.captured = Some(Instant::now());
        self.frozen = self.history.iter().map(|(_, s)| s.clone()).collect();
    }
}
#[derive(Default)]
pub struct Panel {
    live: Arc<Mutex<Live>>,
    started: bool,
    pub files: Vec<PathBuf>,
    cached: Vec<PathBuf>,
    pub portal: phone::Panel,
    pub editor: deck::Editor,
    format: String,
    outputs: Vec<PathBuf>,
    task: Option<mpsc::Receiver<Result<Vec<PathBuf>>>>,
}
impl Panel {
    pub fn snapshot(&self) {
        self.live.lock().unwrap().freeze()
    }
    pub fn working(&self) -> bool {
        self.task.is_some()
    }
    pub fn init(&mut self, settings: &Settings) {
        if settings.remember {
            self.files = settings.paths.clone();
        }
    }
    pub fn persist_paths(&self, c: &mut Settings) {
        if c.remember {
            if c.paths != self.files {
                c.paths.clone_from(&self.files)
            }
        } else {
            c.paths.clear()
        }
    }
    pub fn sync(
        &mut self,
        app: &AppHandle,
        p: &mut Prefs,
        activity: String,
        transfer: Option<phone::Progress>,
    ) {
        // Keep saved preferences dormant while the suite is unavailable.
        const AVAILABLE: bool = false;
        if !AVAILABLE {
            return;
        }
        if let Some(rx) = &self.task
            && let Ok(result) = rx.try_recv()
        {
            self.task = None;
            match result {
                Ok(out) => self.outputs = out,
                Err(msg) => {
                    let _ = app.emit("suite-error", msg);
                }
            }
        }
        let c = &mut p.suite;
        let flags = c.island as i32
            | (c.edge as i32) << 1
            | (c.floating as i32) << 2
            | (c.pulse as i32) << 3
            | (p.en as i32) << 4
            | (!c.fullscreen as i32) << 5
            | (c.shake as i32) << 6;
        if !self.started && flags & 79 != 0 && app.hwnd != 0 {
            self.started = true;
            run(self.live.clone(), app.clone());
        }
        if self.started {
            let mut l = self.live.lock().unwrap();
            if l.flags & 8 != 0 && !c.pulse {
                l.history.clear();
                l.frozen.clear();
                l.key_error = false;
            }
            l.flags = flags;
            l.activity = activity;
            l.transfer = transfer;
            if l.files.is_empty() || self.cached != self.files {
                self.cached.clone_from(&self.files);
                l.files = Arc::new(wide(&paths(&self.files)));
                l.count = self.files.len();
            }
        }
    }
    #[cfg(test)]
    pub fn demo(&mut self, name: &str, c: &mut Settings) {
        c.pulse = name == "pulse";
        self.files.clear();
        if name == "pocket" {
            self.files = vec![r"C:\Demo\Photo.png".into(), r"C:\Demo\Notes.txt".into()];
        }
        if c.pulse {
            let mut l = self.live.lock().unwrap();
            l.history.clear();
            for i in 0..30 {
                let mut sample: Sample = unsafe { std::mem::zeroed() };
                sample.cpu = 26. + (i * 7 % 11) as f64;
                sample.gpu = if (16..=20).contains(&i) {
                    96.
                } else {
                    51. + (i * 5 % 13) as f64
                };
                sample.ram = 44.;
                sample.disk = 5. + (i * 7 % 13) as f64;
                sample.proc_gpu = sample.gpu - 2.;
                sample.gpu_name[..5].copy_from_slice(&wide("Game"));
                sample.capacity = 8. * 1073741824.;
                sample.vram = 4.5 * 1073741824.;
                sample.temp = 64.;
                l.history
                    .push_back((Instant::now() - Duration::from_secs(29 - i), sample));
            }
        }
    }
    fn add(&mut self, items: Vec<PathBuf>) {
        let mut seen: HashSet<_> = self.files.iter().cloned().collect();
        self.files.extend(
            items
                .into_iter()
                .filter(|p| p.is_absolute() && p.is_file() && seen.insert(p.clone())),
        );
    }
}
fn run(live: Arc<Mutex<Live>>, app: AppHandle) {
    let state = live.clone();
    let quit = app.quit.clone();
    thread::spawn(move || {
        let mut meter: *mut c_void = std::ptr::null_mut();
        while !quit.load(SeqCst) {
            let flags = state.lock().unwrap().flags;
            if flags & 9 != 0 {
                if meter.is_null() {
                    meter = unsafe { q_meter() };
                } else {
                    let sample = Sample::take(meter);
                    let mut l = state.lock().unwrap();
                    let now = Instant::now();
                    l.trim(now);
                    if l.flags & 8 == 0 {
                        l.history.clear()
                    }
                    l.history.push_back((now, sample));
                }
            } else if !meter.is_null() {
                unsafe { q_free_meter(meter) };
                meter = std::ptr::null_mut();
                state.lock().unwrap().history.clear();
            }
            thread::sleep(Duration::from_secs(1));
        }
        unsafe { q_free_meter(meter) };
    });
    let state = live.clone();
    let quit = app.quit.clone();
    thread::spawn(move || {
        while !quit.load(SeqCst) {
            if state.lock().unwrap().flags & 1 != 0 {
                let mut song = [0; 512];
                unsafe { q_track(song.as_mut_ptr(), 512) }
                state.lock().unwrap().track = string(&song);
            }
            thread::sleep(Duration::from_secs(3));
        }
    });
    thread::spawn(move || {
        let mut s: *mut c_void = std::ptr::null_mut();
        let mut sent: Option<Arc<Vec<u16>>> = None;
        while !app.quit.load(SeqCst) {
            let flags = live.lock().unwrap().flags;
            if flags & 79 == 0 {
                if !s.is_null() {
                    unsafe { q_close(s) };
                    s = std::ptr::null_mut();
                }
                thread::sleep(Duration::from_millis(450));
                continue;
            }
            if s.is_null() {
                sent = None;
                s = unsafe { q_surface() };
                if s.is_null() {
                    live.lock().unwrap().problem = true;
                    break;
                }
            }
            let v = app.hub.view();
            let l = live.lock().unwrap();
            let en = flags & 16 != 0;
            let status = if l
                .captured
                .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
            {
                tr(en, "Pulse  ·  Snímek uložen", "Pulse  ·  Snapshot saved").to_owned()
            } else if v.recording {
                format!("REC   {}", overlay::elapsed(v.elapsed))
            } else if let Some(n) = l.transfer.as_ref().and_then(phone::Progress::percent) {
                format!("{}  ·  {n}%", tr(en, "Přenos", "Transfer"))
            } else if let Some(n) = engine::download_percent() {
                format!("{}  ·  {n}%", tr(en, "Stahování", "Download"))
            } else if !l.activity.is_empty() {
                l.activity.clone()
            } else if v.saving > 0 {
                tr(flags & 16 != 0, "Ukládám klip", "Saving clip").to_owned()
            } else if v.replay {
                format!("QUANT    ·    {} s", v.buffered)
            } else if !l.track.is_empty() {
                l.track.clone()
            } else {
                "QUANT Island".to_owned()
            };
            let stats = l
                .history
                .back()
                .map(|(_, s)| s.summary())
                .unwrap_or_default();
            let track = l.track.clone();
            let files = l.files.clone();
            let count = l.count;
            drop(l);
            let delay = unsafe {
                q_tick(
                    s,
                    flags,
                    wide(&status).as_ptr(),
                    wide(&stats).as_ptr(),
                    wide(&track).as_ptr(),
                    if sent.as_ref().is_some_and(|f| Arc::ptr_eq(f, &files)) {
                        std::ptr::null()
                    } else {
                        files.as_ptr()
                    },
                    count as i32,
                )
            };
            sent = Some(files);
            loop {
                let ptr = unsafe { q_event(s) };
                if ptr.is_null() {
                    break;
                }
                let msg = wide_string(ptr);
                match msg.as_str() {
                    "keyError" => live.lock().unwrap().key_error = true,
                    "dropError" => live.lock().unwrap().problem = true,
                    "snapshot" => {
                        live.lock().unwrap().freeze();
                        app.ctx.request_repaint();
                    }
                    _ => {
                        let _ = app.emit("suite", msg);
                    }
                }
            }
            thread::sleep(Duration::from_millis(delay as u64));
        }
        if !s.is_null() {
            unsafe { q_close(s) }
        }
    });
}
unsafe extern "C" {
    fn q_preview(
        pixels: *mut u8,
        w: i32,
        h: i32,
        kind: i32,
        en: bool,
        drag: bool,
        title: *const u16,
        stats: *const u16,
        count: i32,
    );
}
fn artwork(kind: i32, en: bool, drag: bool, title: &str, stats: &str, count: usize) -> ColorImage {
    let (w, h) = match kind {
        1 => (208, 248),
        2 => (464, 152),
        _ => (740, 272),
    };
    let mut rgba = vec![0; w * h * 4];
    unsafe {
        q_preview(
            rgba.as_mut_ptr(),
            w as _,
            h as _,
            kind,
            en,
            drag,
            wide(title).as_ptr(),
            wide(stats).as_ptr(),
            count as _,
        )
    };
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    ColorImage::from_rgba_premultiplied([w, h], &rgba)
}
pub fn preview(ui: &mut Ui, kind: i32, en: bool, title: &str, stats: &str, count: usize) {
    let size = match kind {
        1 => vec2(104., 124.),
        2 => vec2(232., 76.),
        _ => vec2(370., 136.),
    };
    let width = ui.available_width();
    let factor = if kind == 1 {
        0.78
    } else {
        ((width - 12.) / size.x).min(1.)
    };
    let (r, response) = ui.allocate_exact_size(vec2(width, size.y * factor + 12.), Sense::hover());
    let drag = response.hovered() || ui.input(|i| !i.raw.hovered_files.is_empty());
    let key = ui.id().with(("surface-art", kind));
    let signature = (en, drag, title, stats, count);
    let hash = Id::new(signature);
    let tex = ui
        .data(|d| d.get_temp::<(Id, TextureHandle)>(key))
        .filter(|x| x.0 == hash)
        .map(|x| x.1)
        .unwrap_or_else(|| {
            let tex = ui.ctx().load_texture(
                "surface",
                artwork(kind, en, drag, title, stats, count),
                TextureOptions::LINEAR,
            );
            ui.data_mut(|d| d.insert_temp(key, (hash, tex.clone())));
            tex
        });
    let p = ui.painter();
    p.rect_filled(r, 14, Color32::from_rgb(24, 30, 34));
    for x in 0..(width / 14.) as i32 {
        for y in 0..(r.height() / 14.) as i32 {
            p.circle_filled(
                r.min + vec2(8. + x as f32 * 14., 8. + y as f32 * 14.),
                0.8,
                Color32::from_rgb(50, 63, 67),
            );
        }
    }
    let center = if kind == 1 {
        let x = r.left() + 19.;
        p.text(
            pos2(x, r.center().y - 14.),
            Align2::LEFT_CENTER,
            tr(en, "Přenos u okraje", "Edge transfer"),
            controls::font(16., true),
            TEXT,
        );
        p.text(
            pos2(x, r.center().y + 11.),
            Align2::LEFT_CENTER,
            tr(en, "Soubory, text a odkazy", "Files, text and links"),
            controls::font(13., false),
            MUTED,
        );
        r.right_center() - vec2(56., 0.)
    } else {
        r.center()
    };
    p.image(
        tex.id(),
        Rect::from_center_size(center, size * factor),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}
pub fn toggle(ui: &mut Ui, value: &mut bool, name: &str) {
    let w = ui.available_width();
    let g = ui
        .painter()
        .layout(name.into(), controls::font(13., true), TEXT, w - 65.);
    let (r, res) = ui.allocate_exact_size(vec2(w, (g.size().y + 14.).max(38.)), Sense::click());
    if res.clicked() {
        *value = !*value;
    }
    let t = ui.ctx().animate_bool(res.id, *value);
    let p = ui.painter();
    p.rect_filled(r, 10, if res.hovered() { layout::LINE } else { FIELD });
    p.galley(r.left_center() + vec2(12., -g.size().y / 2.), g, TEXT);
    let c = r.right_center() - vec2(30., 0.);
    p.rect_filled(
        Rect::from_center_size(c, vec2(36., 20.)),
        10,
        Color32::from_gray(67).lerp_to_gamma(green(), t),
    );
    p.circle_filled(
        c + vec2(-8. + t * 16., 0.),
        7.,
        TEXT.lerp_to_gamma(FIELD, t),
    );
    res.on_hover_cursor(CursorIcon::PointingHand);
}
pub fn button(ui: &mut Ui, name: &str, on: bool) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::click());
    let p = ui.painter();
    let fill = if on {
        green()
    } else if res.hovered() {
        Color32::from_rgb(53, 56, 66)
    } else {
        Color32::from_rgb(36, 38, 46)
    };
    p.rect_filled(r, 10, fill);
    let ink = if on { layout::BG } else { TEXT };
    let g = controls::single_line(ui, name, controls::font(13., true), ink, r.width() - 8.);
    if g.elided {
        controls::tooltip(&res, name)
    }
    p.galley(r.center() - g.size() / 2., g, ink);
    res.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
pub fn heading(ui: &mut Ui, name: &str, detail: &str) {
    ui.horizontal(|ui| {
        ui.colored_label(green(), RichText::new("●").size(12.));
        ui.strong(name);
    });
    controls::hint(ui, detail);
    ui.add_space(3.);
}

impl Panel {
    pub fn pulse(&mut self, ui: &mut Ui, en: bool, c: &mut Settings) {
        let t = |a, b| tr(en, a, b);
        let mut l = self.live.lock().unwrap();
        toggle(
            ui,
            &mut c.pulse,
            t("Měřit výkon na pozadí", "Monitor in background"),
        );
        if !c.pulse {
            heading(
                ui,
                "Pulse",
                t(
                    "Každou sekundu změří CPU, GPU, RAM a disk. Alt + Shift + F10 zachytí posledních 30 sekund do paměti.",
                    "Samples CPU, GPU, RAM and disk every second. Alt + Shift + F10 captures the last 30 seconds in memory.",
                ),
            );
            return;
        }
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        if l.key_error {
            ui.colored_label(
                layout::RED,
                t(
                    "Zkratka je obsazená. Použij tlačítko.",
                    "Shortcut unavailable. Use the button.",
                ),
            );
        }
        let frozen = !l.frozen.is_empty();
        if button(
            ui,
            if frozen {
                t("Zpět na živá data", "Back to live data")
            } else {
                t(
                    "Zachytit 30 s  ·  Alt + Shift + F10",
                    "Snapshot 30 s  ·  Alt + Shift + F10",
                )
            },
            frozen,
        ) {
            if frozen { l.frozen.clear() } else { l.freeze() }
        }
        let frozen = !l.frozen.is_empty();
        let data: Vec<_> = if frozen {
            l.frozen.clone()
        } else {
            l.history.iter().map(|(_, s)| s.clone()).collect()
        };
        drop(l);
        let Some(last) = data.last() else {
            ui.spinner();
            ui.label(t("Čekám na první vzorek…", "Waiting for first sample…"));
            return;
        };
        let colors = [
            green(),
            Color32::from_rgb(157, 171, 255),
            Color32::from_rgb(255, 199, 112),
            Color32::from_rgb(243, 138, 169),
        ];
        let labels = ["CPU", "GPU", "RAM", t("Disk", "Disk")];
        let (r, response) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                if controls::compact(ui) { 92. } else { 145. },
            ),
            Sense::hover(),
        );
        let p = ui.painter();
        p.rect_filled(r, 10, FIELD);
        let chart = r.shrink(10.);
        let xy = |i: usize, y: f64| {
            pos2(
                chart.right() - (data.len() - 1 - i) as f32 * chart.width() / 29.,
                chart.bottom() - chart.height() * (y as f32 / 100.).clamp(0., 1.),
            )
        };
        for n in 0..=4 {
            p.hline(
                chart.x_range(),
                xy(0, n as f64 * 25.).y,
                Stroke::new(1_f32, layout::LINE),
            );
        }
        for (i, pair) in data.windows(2).enumerate() {
            for j in 0..4 {
                let a = pair[0].values()[j];
                let b = pair[1].values()[j];
                if a >= 0. && b >= 0. {
                    p.line_segment([xy(i, a), xy(i + 1, b)], Stroke::new(1.8_f32, colors[j]));
                }
            }
        }
        let i = response
            .hover_pos()
            .map(|pos| {
                data.len().saturating_sub(
                    1 + ((chart.right() - pos.x) * 29. / chart.width()).round() as usize,
                )
            })
            .unwrap_or(data.len() - 1);
        let sample = &data[i];
        if response.hovered() {
            p.vline(xy(i, 0.).x, chart.y_range(), Stroke::new(1_f32, MUTED));
        }
        for (j, v) in sample.values().into_iter().enumerate() {
            if v >= 0. {
                p.circle_filled(xy(i, v), 3.3, colors[j]);
            }
        }
        ui.columns(4, |cols| {
            for j in 0..4 {
                let w = cols[j].available_width();
                let r = cols[j].allocate_space(vec2(w, 53.)).1;
                let p = cols[j].painter();
                p.rect_filled(r, 10, FIELD);
                p.circle_filled(r.min + vec2(12., 15.), 3., colors[j]);
                p.text(
                    r.min + vec2(21., 15.),
                    Align2::LEFT_CENTER,
                    labels[j],
                    controls::font(11., true),
                    MUTED,
                );
                p.text(
                    r.min + vec2(9., 35.),
                    Align2::LEFT_CENTER,
                    pct(sample.values()[j]),
                    controls::font(17., true),
                    TEXT,
                );
            }
        });
        ui.small(format!(
            "−{} s    ·    {} / 30    ·    {}",
            data.len() - 1 - i,
            data.len(),
            if frozen {
                t("Snímek", "Snapshot")
            } else {
                t("Živě", "Live")
            }
        ));
        if sample.vram >= 0. {
            let mut s = format!("VRAM   {:.1} GiB", sample.vram / 1073741824.);
            if sample.capacity > 0. {
                s += &format!(" / {:.1} GiB", sample.capacity / 1073741824.)
            }
            if sample.temp > 0. {
                s += &format!("    ·    GPU 0    {:.0} °C", sample.temp);
            }
            ui.label(s);
        }
        ui.separator();
        ui.strong(t("Nejvyšší zátěž v záznamu", "Peak load in this window"));
        for j in [0, 1, 2, 3] {
            let peak = data
                .iter()
                .max_by(|a, b| a.values()[j].total_cmp(&b.values()[j]))
                .unwrap_or(last);
            let name = match j {
                0 if peak.proc_cpu > 0. => {
                    format!("{}  {}", string(&peak.cpu_name), pct(peak.proc_cpu))
                }
                1 if peak.proc_gpu > 0. => {
                    format!("{}  {}", string(&peak.gpu_name), pct(peak.proc_gpu))
                }
                3 if peak.io > 0. => {
                    format!("{}  I/O {:.1} MB/s", string(&peak.io_name), peak.io / 1e6)
                }
                _ => String::new(),
            };
            let n = peak.values()[j];
            if n < 0. {
                continue;
            }
            let extra = if n >= 90. {
                t(" · vysoké", " · high")
            } else {
                ""
            };
            ui.colored_label(
                colors[j],
                format!("{}  {}{}    {}", labels[j], pct(n), extra, name),
            );
        }
        if data
            .iter()
            .any(|s| s.capacity > 0. && s.vram / s.capacity >= 0.95)
        {
            controls::hint(
                ui,
                t(
                    "VRAM je téměř plná. Zkus snížit kvalitu textur.",
                    "VRAM is nearly full. Try lowering texture quality.",
                ),
            );
        }
        let tips = [
            t(
                "CPU je delší dobu vytížené. Zkontroluj procesy na pozadí.",
                "Sustained CPU load. Check background processes.",
            ),
            t(
                "GPU je delší dobu vytížené. Zkus omezit FPS nebo snížit rozlišení.",
                "Sustained GPU load. Try an FPS cap or a lower resolution.",
            ),
            t(
                "Dochází RAM. Zavři aplikace, které právě nepotřebuješ.",
                "Memory pressure. Close unused apps.",
            ),
            t(
                "Disk je vytížený. Zkontroluj kopírování nebo instalace.",
                "High disk activity. Check file copies or installations.",
            ),
        ];
        for (j, tip) in tips.iter().enumerate() {
            if data
                .windows(3)
                .any(|w| w.iter().all(|s| s.values()[j] >= 90.))
            {
                controls::hint(ui, tip);
            }
        }
        controls::hint(
            ui,
            t(
                "Najeď na graf pro detail. U špiček vidíš nejaktivnější proces ve vzorku. I/O zahrnuje i síť. Jde o možné souvislosti, FPS se neměří.",
                "Hover for details. Peaks show the busiest process at that sample. I/O includes network activity. These are possible clues. FPS is not measured.",
            ),
        );
    }
    pub fn island(&self, ui: &mut Ui, en: bool, c: &mut Settings) {
        let t = |a, b| tr(en, a, b);
        let l = self.live.lock().unwrap();
        let title = if l.track.is_empty() {
            "QUANT Island"
        } else {
            &l.track
        };
        let stats = l
            .history
            .back()
            .map(|(_, s)| s.summary())
            .unwrap_or("CPU   –      GPU   –      RAM   –".into());
        preview(ui, 0, en, title, &stats, self.files.len());
        if l.problem {
            ui.colored_label(
                layout::RED,
                t(
                    "Windows nepovolil plovoucí okno nebo přetažení.",
                    "Windows could not enable the floating drop target.",
                ),
            );
        }
        drop(l);
        toggle(
            ui,
            &mut c.island,
            t("Zobrazit Island nad okny", "Show Island above windows"),
        );
        toggle(
            ui,
            &mut c.fullscreen,
            t(
                "Ukazovat i přes celou obrazovku",
                "Show over fullscreen apps",
            ),
        );
        controls::hint(
            ui,
            t(
                "Najeď nahoru doprostřed pro hudbu, výkon a Pocket. Přetáhni soubory na vybranou akci. Teplota je dostupná s podporovaným ovladačem NVIDIA.",
                "Hover at the top center for music, performance and Pocket. Drop files onto an action. Temperature requires a supported NVIDIA driver.",
            ),
        );
        if c.island {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
    }
}
fn archive(files: &[PathBuf], out: &Path) -> Result<PathBuf> {
    fs::create_dir_all(out).map_err(err)?;
    let dir = tempfile::tempdir_in(out).map_err(err)?;
    let stage = dir.path().join("files");
    fs::create_dir(&stage).map_err(err)?;
    for src in files {
        let name = src.file_name().ok_or("file")?;
        if !src.is_file() || src.is_symlink() {
            return Err(format!("{} · unavailable", src.display()));
        }
        let mut target = stage.join(name);
        let mut num = 1;
        while target.exists() {
            num += 1;
            target = stage.join(format!("{num} - {}", name.to_string_lossy()));
        }
        if fs::hard_link(src, &target).is_err() {
            fs::copy(src, &target).map_err(err)?;
        }
    }
    let zip = dir.path().join("Pocket.zip");
    #[cfg(windows)]
    let result = {
        let tar =
            PathBuf::from(std::env::var_os("SystemRoot").ok_or("Windows")?).join("System32/tar.exe");
        engine::hidden(std::process::Command::new(tar))
            .args(["-a", "-cf"])
            .arg(&zip)
            .arg("-C")
            .arg(&stage)
            .arg(".")
            .output()
            .map_err(err)?
    };
    #[cfg(not(windows))]
    let result = engine::hidden(std::process::Command::new("zip"))
        .args(["-q", "-r", "-y"])
        .arg(&zip)
        .arg(".")
        .current_dir(&stage)
        .output()
        .map_err(err)?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).into());
    }
    engine::publish(&zip, out)
}

impl App {
    fn suite_open(&mut self, tool: &str) {
        if let Some(i) = self.items.iter().position(|v| v["id"] == tool) {
            if self.page != "tool" || self.selected != i {
                self.open_tool(i)
            }
            self.a.visible(true);
        }
    }
    pub fn suite_event(&mut self, msg: &str) {
        let (kind, rest) = msg.split_once('\n').unwrap_or((msg, ""));
        match kind {
            "closePocket" => self.p.suite.floating = false,
            "openIsland" => self.suite_open("island"),
            "openPocket" => self.suite_open("pocket"),

            "portal" | "text" => {
                let ready = self.connect.ready() && self.suite.portal.sharing();
                if !ready {
                    self.suite_open("portal")
                }
                if kind == "text" {
                    self.suite.portal.portal_text(rest)
                } else {
                    self.suite
                        .portal
                        .extend(rest.lines().map(PathBuf::from).collect())
                }
            }
            "zip" | "convert" | "pocket" => {
                let paths: Vec<_> = rest
                    .lines()
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute() && p.is_file())
                    .collect();
                if kind == "zip" && !paths.is_empty() {
                    self.start_batch(paths, "zip".into());
                    self.suite_open("pocket");
                } else {
                    self.suite.add(paths);
                    if kind == "convert" {
                        self.suite_open("pocket")
                    } else {
                        self.p.suite.floating = true;
                    }
                }
            }
            _ => {}
        }
    }
    fn start_batch(&mut self, files: Vec<PathBuf>, format: String) {
        if self.suite.working() || files.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.suite.task = Some(rx);
        self.suite.outputs.clear();
        let out = self.p.folder.join("Pocket");
        let ctx = self.a.ctx.clone();
        thread::spawn(move || {
            let result = if format == "zip" {
                archive(&files, &out).map(|p| vec![p])
            } else {
                files
                    .iter()
                    .map(|p| {
                        engine::process(
                            engine::Job {
                                kind: "convert".into(),
                                source: p.to_string_lossy().into(),
                                option: format.clone(),
                            },
                            &out,
                            &AtomicBool::new(false),
                        )
                    })
                    .collect()
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub fn pocket_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        let c = &mut self.p.suite;
        if self.suite.files.is_empty() || !controls::compact(ui) {
            preview(ui, 2, en, "", "", self.suite.files.len());
        }
        toggle(ui, &mut c.floating, t("Plovoucí kapsa", "Floating Pocket"));
        toggle(
            ui,
            &mut c.shake,
            t(
                "Při tažení zatřes kurzorem pro otevření",
                "Shake while dragging to open",
            ),
        );
        toggle(
            ui,
            &mut c.remember,
            t(
                "Uchovat cesty i po restartu",
                "Remember paths after restart",
            ),
        );
        let mut files = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect::<Vec<_>>()
        });
        if button(
            ui,
            t("+ Přidat nebo přetáhnout soubory", "+ Add or drop files"),
            true,
        ) {
            files.extend(rfd::FileDialog::new().pick_files().unwrap_or_default())
        }
        if !files.is_empty() {
            self.suite.add(files)
        }
        let s = &mut self.suite;
        if s.working() {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(300));
        }
        if !s.outputs.is_empty()
            && button(
                ui,
                t("Ukázat výsledek v Průzkumníku", "Show result in Explorer"),
                false,
            )
            && let Err(e) = system::explore(&s.outputs[0], true)
        {
            self.notice = e
        }
        if s.files.is_empty() {
            controls::hint(
                ui,
                t(
                    "Pocket drží odkazy na soubory. Přidej je z různých složek a přetáhni najednou z plovoucí kapsy. Odebrání nemaže originály.",
                    "Pocket holds file references. Collect from multiple folders, then drag from the floating Pocket. Removal keeps originals.",
                ),
            );
            return;
        }
        let mut send = false;
        let mut job = None;
        let r = ui.allocate_space(vec2(ui.available_width(), 40.)).1;
        ui.painter().rect_filled(r, 9, FIELD);
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            format!(
                "{}  ·  {}",
                t("Přetáhni vše ven", "Drag all out"),
                s.files.len()
            ),
            controls::font(14., true),
            green(),
        );
        if ui
            .interact(r, ui.id().with("drag-all"), Sense::drag())
            .on_hover_cursor(CursorIcon::Grab)
            .drag_started()
        {
            let buf = wide(&(paths(&s.files).replace('\n', "\0") + "\0"));
            unsafe {
                q_drag(buf.as_ptr());
            }
        }
        ui.columns(3, |cols| {
            send = button(&mut cols[0], "Portal", false);
            if button(&mut cols[1], "ZIP", false) {
                job = Some("zip".into());
            }
            if button(&mut cols[2], t("Vyprázdnit", "Clear"), false) {
                s.files.clear();
            }
        });
        if s.format.is_empty() {
            s.format = "png".into();
        }
        ui.columns(2, |cols| {
            let r = cols[0]
                .allocate_space(vec2(cols[0].available_width(), 33.))
                .1;
            controls::combo(
                &mut cols[0],
                r,
                "format",
                "",
                &mut s.format,
                &["png", "jpg", "webp"].map(|v| (v.to_owned(), v.to_uppercase())),
            );
            if button(&mut cols[1], t("Převést obrázky", "Convert images"), false) {
                job = Some(s.format.clone());
            }
        });
        let mut remove = None;
        for (i, p) in s.files.iter().enumerate() {
            let r = ui.allocate_space(vec2(ui.available_width(), 28.)).1;
            if !ui.is_rect_visible(r) {
                continue;
            }
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            let g =
                controls::single_line(ui, &name, controls::font(13., false), TEXT, r.width() - 44.);
            ui.painter().galley(r.min + vec2(2., 6.), g, TEXT);
            ui.interact(
                r.with_max_x(r.right() - 40.),
                ui.id().with(("path", i)),
                Sense::hover(),
            )
            .on_hover_text(p.display().to_string());
            if controls::choice(ui, r.with_min_x(r.right() - 34.), "×", false).clicked() {
                remove = Some(i);
            }
        }
        if let Some(i) = remove {
            s.files.remove(i);
        }
        if let Some(format) = job {
            let files = s.files.clone();
            self.start_batch(files, format);
        }
        if send {
            self.suite_open("portal");
            self.suite.portal.extend(self.suite.files.clone());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pocket_zip_dedup_and_unchanged_sources() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("žluť.txt");
        let b = d.path().join("sub").join("žluť.txt");
        fs::create_dir(b.parent().unwrap()).unwrap();
        fs::write(&a, b"1").unwrap();
        fs::write(&b, b"2").unwrap();
        let mut panel = Panel::default();
        panel.add(vec![a.clone(), a.clone(), b.clone()]);
        let mut settings = Settings::default();
        panel.persist_paths(&mut settings);
        assert!(settings.paths.is_empty());
        settings.remember = true;
        panel.persist_paths(&mut settings);
        let mut restored = Panel::default();
        restored.init(&settings);
        assert_eq!(restored.files, panel.files);
        settings.remember = false;
        panel.persist_paths(&mut settings);
        assert!(settings.paths.is_empty());
        assert_eq!(panel.files.len(), 2);
        let file = archive(&panel.files, d.path()).unwrap();
        assert!(fs::read(file).unwrap().starts_with(b"PK"));
        assert_eq!(fs::read(a).unwrap(), b"1");
        assert_eq!(fs::read(b).unwrap(), b"2");
    }
    #[test]
    fn pulse_history_is_bounded_and_frozen() {
        let mut s = Live::default();
        s.flags = 8;
        for n in (0..60).rev() {
            s.history
                .push_back((Instant::now() - Duration::from_secs(n), unsafe {
                    std::mem::zeroed()
                }));
        }
        s.freeze();
        s.history.clear();
        assert_eq!(s.frozen.len(), 30);
    }
    #[test]
    fn floating_artwork() {
        for (kind, name) in ["island", "portal", "pocket"].into_iter().enumerate() {
            for drag in [false, true] {
                let img = artwork(
                    kind as i32,
                    false,
                    drag,
                    "QUANT Island",
                    "CPU 18%     GPU 32%     RAM 46%     52 °C",
                    4,
                );
                assert!(img.pixels.iter().any(|c| c.a() == 255));
                assert_eq!(img.pixels[0].a(), 0);
                if let Ok(path) = std::env::var("VECTRA_TEST_RENDER") {
                    let data = img
                        .pixels
                        .iter()
                        .flat_map(|c| c.to_srgba_unmultiplied())
                        .collect::<Vec<_>>();
                    image::save_buffer(
                        Path::new(&path).join(format!("float-{name}-{drag}.png")),
                        &data,
                        img.width() as u32,
                        img.height() as u32,
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                }
            }
        }
    }
    #[test]
    fn native_pocket_accepts_shell_data_offscreen() {
        unsafe extern "C" {
            fn q_test_drop(s: *mut c_void, path: *const u16) -> bool;
        }
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("test.txt");
        fs::write(&path, "Test").unwrap();
        let path = path.to_string_lossy();
        unsafe {
            let s = q_surface();
            assert!(!s.is_null());
            let ok = q_test_drop(s, wide(&path).as_ptr());
            let p = q_event(s);
            let event = if p.is_null() {
                String::new()
            } else {
                wide_string(p)
            };
            q_close(s);
            assert!(ok);
            assert_eq!(event, format!("pocket\n{path}"));
        }
    }
    #[test]
    fn sample_windows_counters() {
        unsafe {
            let meter = q_meter();
            assert!(!meter.is_null());
            thread::sleep(Duration::from_millis(1050));
            let x = Sample::take(meter);
            q_free_meter(meter);
            println!(
                "{}  Disk {}  VRAM {} MiB",
                x.summary(),
                pct(x.disk),
                x.vram / 1048576.
            );
            assert!((0.0..=100.0).contains(&x.ram));
        }
    }
}


#[cfg(not(windows))]
mod native_linux {
    use super::*;
    #[repr(C)]
    struct MeterState {
        prev_idle: u64,
        prev_total: u64,
    }
    struct SurfaceState {
        events: std::collections::VecDeque<String>,
        event_buf: Vec<u16>,
    }
    fn meter_ptr(m: *mut c_void) -> Option<&'static mut MeterState> {
        unsafe { (m as *mut MeterState).as_mut() }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_meter() -> *mut c_void {
        // Seed counters so the first sample reports actual load instead of 0%.
        let (idle, total) = cpu_counters();
        Box::into_raw(Box::new(MeterState { prev_idle: idle, prev_total: total })) as *mut c_void
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_free_meter(m: *mut c_void) {
        if !m.is_null() {
            unsafe { drop(Box::from_raw(m as *mut MeterState)) };
        }
    }
    fn cpu_counters() -> (u64, u64) {
        let Ok(text) = std::fs::read_to_string("/proc/stat") else { return (0, 0) };
        let Some(line) = text.lines().find(|l| l.starts_with("cpu ")) else { return (0, 0) };
        let vals: Vec<u64> = line.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
        if vals.len() < 4 { return (0, 0); }
        let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
        let total: u64 = vals.iter().sum();
        (idle, total)
    }
    fn mem_used_percent() -> f64 {
        let Ok(text) = std::fs::read_to_string("/proc/meminfo") else { return -1.0 };
        let get = |key: &str| -> Option<f64> {
            text.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse().ok())
        };
        match (get("MemTotal:"), get("MemAvailable:")) {
            (Some(total), Some(avail)) if total > 0.0 => (total - avail) / total * 100.0,
            _ => -1.0,
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_sample(m: *mut c_void, out: *mut Sample) {
        if m.is_null() || out.is_null() { return; }
        let cpu = if let Some(state) = meter_ptr(m) {
            let (idle, total) = cpu_counters();
            let di = idle.saturating_sub(state.prev_idle) as f64;
            let dt = total.saturating_sub(state.prev_total) as f64;
            state.prev_idle = idle;
            state.prev_total = total;
            if dt > 0.0 { ((dt - di) / dt * 100.0).clamp(0.0, 100.0) } else { -1.0 }
        } else { -1.0 };
        let s = unsafe { &mut *out };
        *s = Sample {
            cpu,
            ram: mem_used_percent(),
            disk: -1.0,
            gpu: -1.0,
            vram: -1.0,
            capacity: -1.0,
            temp: -1.0,
            proc_cpu: -1.0,
            io: -1.0,
            proc_gpu: -1.0,
            cpu_name: [0; 80],
            io_name: [0; 80],
            gpu_name: [0; 80],
        };
        let put = |dst: &mut [u16; 80], text: &str| {
            for (d, c) in dst.iter_mut().zip(text.encode_utf16()) { *d = c; }
        };
        put(&mut s.cpu_name, &std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|t| t.lines().find(|l| l.starts_with("model name")).map(|l| l.split_once(':').map(|x| x.1.trim()).unwrap_or("").to_owned()))
            .unwrap_or_else(|| "Linux CPU".into()));
        put(&mut s.gpu_name, "Linux");
        put(&mut s.io_name, "Disk");
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_surface() -> *mut c_void {
        Box::into_raw(Box::new(SurfaceState {
            events: std::collections::VecDeque::new(),
            event_buf: Vec::new(),
        })) as *mut c_void
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_close(s: *mut c_void) {
        if !s.is_null() { unsafe { drop(Box::from_raw(s as *mut SurfaceState)) }; }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_event(s: *mut c_void) -> *const u16 {
        if s.is_null() { return std::ptr::null(); }
        let state = unsafe { &mut *(s as *mut SurfaceState) };
        if let Some(event) = state.events.pop_front() {
            state.event_buf = event.encode_utf16().chain([0]).collect();
            state.event_buf.as_ptr()
        } else {
            std::ptr::null()
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_tick(_s: *mut c_void, _flags: i32, _status: *const u16, _stats: *const u16, _track: *const u16, _paths: *const u16, _n: i32) -> i32 {
        120
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_drag(_paths: *const u16) -> i32 { 0 }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_track(out: *mut u16, size: i32) {
        if out.is_null() || size <= 0 { return; }
        let text = std::process::Command::new("playerctl")
            .args(["metadata", "--format", "{{artist}} – {{title}}"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        let units: Vec<u16> = text.encode_utf16().take(size as usize - 1).collect();
        unsafe {
            for (i, c) in units.iter().enumerate() { *out.add(i) = *c; }
            *out.add(units.len()) = 0;
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_preview(pixels: *mut u8, w: i32, h: i32, kind: i32, _en: bool, _drag: bool, _title: *const u16, _stats: *const u16, _count: i32) {
        if pixels.is_null() || w <= 0 || h <= 0 { return; }
        let total = (w * h * 4) as usize;
        let buf = unsafe { std::slice::from_raw_parts_mut(pixels, total) };
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = (y * w as usize + x) * 4;
                let f = y as f32 / h as f32;
                let (r, g, b) = match kind {
                    1 => (24.0 + 14.0 * f, 21.0 + 12.0 * f, 18.0 + 30.0 * f),
                    _ => (22.0 + 8.0 * f, 20.0 + 8.0 * f, 26.0 + 22.0 * f),
                };
                // Rounded card corners match the floating surface silhouette.
                let radius = 14.0f32;
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let dx = (radius - px).max(0.0).max(px - (w as f32 - radius));
                let dy = (radius - py).max(0.0).max(py - (h as f32 - radius));
                let inside = dx * dx + dy * dy <= radius * radius;
                // The caller swaps R and B; provide BGRA.
                buf[i] = b as u8;
                buf[i + 1] = g as u8;
                buf[i + 2] = r as u8;
                buf[i + 3] = if inside { 255 } else { 0 };
            }
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn q_test_drop(s: *mut c_void, path: *const u16) -> bool {
        if s.is_null() || path.is_null() { return false; }
        let state = unsafe { &mut *(s as *mut SurfaceState) };
        let path = wide_string(path);
        if path.is_empty() || !std::path::Path::new(&path).exists() {
            return false;
        }
        state.events.push_back(format!("pocket\n{path}"));
        true
    }
}

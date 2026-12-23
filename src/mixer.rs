use super::*;
use controls::{font, place, tooltip};
use layout::{green, MUTED, RED, TEXT, tr};
use serde_json::Value;
use std::sync::atomic::AtomicU32;
use std::thread;

type Res<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_DB: f32 = 999_999.;
const DIGITAL: Color32 = Color32::from_rgb(161, 187, 255);
const SOFTWARE_ONLY: Range = Range {
    min: 0.,
    max: 0.,
    step: 1.,
    db: 0.,
};
const GOLD: Color32 = Color32::from_rgb(255, 187, 94);
#[derive(Clone, Copy, PartialEq, Debug)]
struct Range {
    min: f32,
    max: f32,
    step: f32,
    db: f32,
}

struct Apartment;
impl Apartment {
    fn open() -> Res<Self> {
        Ok(Self)
    }
}

#[derive(Clone, Default)]
struct Row {
    pid: u32,
    name: String,
    level: u32,
    muted: bool,
    active: bool,
    boostable: bool,
}
#[derive(Default)]
struct View {
    id: String,
    devices: Vec<(String, String)>,
    outputs: Vec<(String, String)>,
    rows: Vec<Row>,
    boost: Option<Range>,
    input: Option<Range>,
    applied: Option<(f32, f32)>,
}
#[derive(Clone, Copy)]
enum Change {
    Read,
    Volume(u32, u32),
    Mute(u32, bool),
    Boost(Plan),
}
struct Request {
    mic: bool,
    id: String,
    action: Change,
}
struct Boost(Arc<AtomicU32>);
impl Drop for Boost {
    fn drop(&mut self) {
        self.0.store(0, SeqCst)
    }
}

/// Process table from /proc: pid -> (name, parent pid).
pub(super) fn processes() -> HashMap<u32, (String, u32)> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return map;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else {
            continue;
        };
        // comm is inside parentheses and may contain spaces or parentheses.
        let Some(close) = stat.rfind(')') else { continue };
        let Some(open) = stat.find('(') else { continue };
        let comm = stat[open + 1..close].to_owned();
        let mut fields = stat[close + 1..].split_whitespace();
        let _state = fields.next();
        let parent = fields.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let exe = std::fs::read_link(e.path().join("exe"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or(comm);
        map.insert(pid, (exe.trim_end_matches(".exe").to_owned(), parent));
    }
    map
}

struct Monitor {
    live: Arc<AtomicBool>,
    volume: Arc<AtomicU32>,
    peak: Arc<AtomicU32>,
    worker: thread::JoinHandle<()>,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.live.store(false, SeqCst)
    }
}
impl Monitor {
    fn start(mic: String, output: String, level: u32, extra: f32) -> Self {
        let live = Arc::new(AtomicBool::new(true));
        let volume = Arc::new(AtomicU32::new(level));
        let peak = Arc::new(AtomicU32::new(0));
        let (active, gain, meter) = (live.clone(), volume.clone(), peak.clone());
        let worker = thread::spawn(move || {
            let _ = listen_linux(&mic, &output, &active, &gain, &meter, extra);
        });
        Self {
            live,
            volume,
            peak,
            worker,
        }
    }
}
fn listen_linux(
    mic: &str,
    output: &str,
    live: &AtomicBool,
    volume: &AtomicU32,
    peak: &AtomicU32,
    extra: f32,
) -> Res<()> {
    use std::io::{Read, Write};
    let mic = if mic.is_empty() {
        "@DEFAULT_SOURCE@".to_owned()
    } else {
        mic.to_owned()
    };
    let output = if output.is_empty() {
        "@DEFAULT_SINK@".to_owned()
    } else {
        output.to_owned()
    };
    let mut rec = std::process::Command::new("pw-cat")
        .args([
            "--record", "--raw", "--format", "f32", "--rate", "48000", "--channels", "2",
            "--target",
        ])
        .arg(&mic)
        .arg("-")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let mut play = std::process::Command::new("pw-cat")
        .args([
            "--playback", "--raw", "--format", "f32", "--rate", "48000", "--channels", "2",
            "--target",
        ])
        .arg(&output)
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let mut stdout = rec.stdout.take().ok_or("pw-cat stdout")?;
    let mut stdin = play.stdin.take().ok_or("pw-cat stdin")?;
    let boost = sound::MicGain::new(extra);
    let mut raw = vec![0u8; 1920 * 2 * 4];
    while live.load(SeqCst) {
        if !read_full(&mut stdout, &mut raw) {
            break;
        }
        let pct = volume.load(SeqCst);
        let gain = pct.min(100) as f32 / 100.;
        let mut max = 0f32;
        for chunk in raw.chunks_exact_mut(4) {
            let x = f32::from_le_bytes(chunk.try_into().unwrap());
            let x = boost.sample(x);
            max = max.max(x.abs());
            let y = (x * gain).clamp(-1., 1.);
            chunk.copy_from_slice(&y.to_le_bytes());
        }
        if pct > 0 {
            peak.fetch_max(percent(max), SeqCst);
        }
        if stdin.write_all(&raw).is_err() {
            break;
        }
    }
    drop(stdin);
    let _ = rec.kill();
    let _ = play.kill();
    let _ = rec.wait();
    let _ = play.wait();
    Ok(())
}
fn read_full(r: &mut impl std::io::Read, buf: &mut [u8]) -> bool {
    let mut off = 0;
    while off < buf.len() {
        match r.read(&mut buf[off..]) {
            Ok(0) => return false,
            Ok(n) => off += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

fn pactl(args: &[&str]) -> Res<String> {
    let out = std::process::Command::new("pactl").args(args).output()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned().into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
fn pactl_json(kind: &str) -> Vec<Value> {
    std::process::Command::new("pactl")
        .args(["-f", "json", "list", kind])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice::<Vec<Value>>(&o.stdout).ok())
        .unwrap_or_default()
}
fn default_name(kind: &str) -> String {
    std::process::Command::new("pactl")
        .args(["get-default", kind])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}
fn vol_percent(item: &Value) -> u32 {
    if let Some(obj) = item["volume"].as_object() {
        let vals: Vec<f64> = obj
            .values()
            .filter_map(|v| {
                v["value_percent"]
                    .as_str()
                    .and_then(|s| s.trim_end_matches('%').parse::<f64>().ok())
                    .or_else(|| v["value"].as_f64().map(|x| x / 65536.0 * 100.0))
            })
            .collect();
        if !vals.is_empty() {
            return (vals.iter().sum::<f64>() / vals.len() as f64).round() as u32;
        }
    }
    0
}

#[allow(dead_code)]
fn extra_sample(sample: f32, pct: u32) -> f32 {
    let gain = pct.saturating_sub(100).min(100) as f32 / 100.;
    if !sample.is_finite() {
        return 0.;
    }
    (sample * gain).clamp(-0.96, 0.96)
}

#[derive(Default)]
struct Engine {
    boosts: HashMap<u32, Boost>,
    out: String,
}
impl Engine {
    fn refresh(&mut self, q: Request) -> Res<View> {
        let mut v = View::default();
        if q.mic {
            let defaults = default_name("source");
            let sources = pactl_json("sources");
            let mut has = false;
            for s in &sources {
                let (Some(name), Some(desc)) = (s["name"].as_str(), s["description"].as_str()) else {
                    continue;
                };
                if name.ends_with(".monitor") || desc.starts_with("Monitor of ") {
                    continue;
                }
                v.devices.push((name.to_owned(), desc.to_owned()));
                if name == q.id || (q.id.is_empty() && name == defaults) {
                    has = true;
                }
            }
            if !has && v.devices.iter().any(|(id, _)| *id == q.id) {
                has = true;
            }
            if v.devices.is_empty() {
                return Err("device".into());
            }
            let id = if q.id.is_empty() {
                if v.devices.iter().any(|(id, _)| *id == defaults) {
                    defaults
                } else {
                    v.devices[0].0.clone()
                }
            } else {
                if !v.devices.iter().any(|(id, _)| *id == q.id) {
                    return Err("device".into());
                }
                q.id.clone()
            };
            v.id = id.clone();
            let sink_default = default_name("sink");
            for s in pactl_json("sinks") {
                if let (Some(name), Some(desc)) = (s["name"].as_str(), s["description"].as_str()) {
                    v.outputs.push((name.to_owned(), desc.to_owned()));
                }
            }
            if let Some(pos) = v.outputs.iter().position(|(id, _)| *id == sink_default) {
                let item = v.outputs.remove(pos);
                v.outputs.insert(0, item);
            }
            match q.action {
                Change::Volume(_, n) => {
                    pactl(&["set-source-volume", &id, &format!("{}%", n.min(200))])?;
                }
                Change::Mute(_, m) => {
                    pactl(&["set-source-mute", &id, if m { "1" } else { "0" }])?;
                }
                _ => {}
            }
            let after = pactl_json("sources")
                .into_iter()
                .find(|s| s["name"].as_str() == Some(id.as_str()));
            if let Some(s) = after {
                v.rows.push(Row {
                    level: vol_percent(&s),
                    muted: s["mute"].as_bool().unwrap_or(false),
                    ..Default::default()
                });
            }
            v.boost = Some(SOFTWARE_ONLY);
            v.input = Some(Range { min: 0., max: 0., step: 1., db: 0. });
            if let Change::Boost(plan) = q.action {
                if plan.before != SOFTWARE_ONLY {
                    return Err("mic_changed".into());
                }
                v.applied = Some((plan.base, plan.extra));
            }
            return Ok(v);
        }
        let sink_default = default_name("sink");
        for s in pactl_json("sinks") {
            if let (Some(name), Some(desc)) = (s["name"].as_str(), s["description"].as_str()) {
                v.devices.push((name.to_owned(), desc.to_owned()));
            }
        }
        if v.devices.is_empty() {
            return Err("device".into());
        }
        let id = if q.id.is_empty() {
            if v.devices.iter().any(|(id, _)| *id == sink_default) {
                sink_default
            } else {
                v.devices[0].0.clone()
            }
        } else {
            if !v.devices.iter().any(|(id, _)| *id == q.id) {
                return Err("device".into());
            }
            q.id.clone()
        };
        v.id = id.clone();
        if self.out != v.id {
            self.boosts.clear();
            self.out = v.id.clone();
        }
        // pactl keys volume and mute by sink-input index; the UI keys rows by process.
        let mut entries: Vec<(u64, u32, String, bool, bool, u32)> = Vec::new();
        for input in pactl_json("sink-inputs") {
            let Some(index) = input["index"].as_u64() else { continue };
            let props = &input["properties"];
            let pid = props["application.process.id"]
                .as_str()
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|p| *p > 0)
                .unwrap_or(index as u32);
            let pname = props["application.name"]
                .as_str()
                .or_else(|| props["application.process.binary"].as_str())
                .or_else(|| props["media.name"].as_str())
                .unwrap_or("Audio")
                .trim_end_matches(".exe")
                .to_owned();
            let active = !input["corked"].as_bool().unwrap_or(false);
            let muted = input["mute"].as_bool().unwrap_or(false);
            entries.push((index, pid, pname, muted, active, vol_percent(&input)));
        }
        match q.action {
            Change::Volume(p, n) => {
                for (index, pid, _, _, _, _) in &entries {
                    if *pid == p {
                        pactl(&["set-sink-input-volume", &index.to_string(), &format!("{}%", n.min(200))])?;
                    }
                }
            }
            Change::Mute(p, m) => {
                for (index, pid, _, _, _, _) in &entries {
                    if *pid == p {
                        pactl(&["set-sink-input-mute", &index.to_string(), if m { "1" } else { "0" }])?;
                    }
                }
            }
            _ => {}
        }
        let mut fresh: HashMap<u32, Row> = HashMap::new();
        for (_, pid, name, muted, active, level) in entries {
            let row = fresh.entry(pid).or_insert_with(|| Row {
                pid,
                name,
                level,
                muted,
                active,
                boostable: false,
            });
            row.active |= active;
            row.muted |= muted;
            row.level = row.level.min(level);
        }
        let mut rows: Vec<Row> = fresh.into_values().collect();
        for r in &mut rows {
            r.boostable = r.active && !r.muted;
        }
        rows.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.pid.cmp(&b.pid))
        });
        v.rows = rows;
        Ok(v)
    }
}
fn percent(n: f32) -> u32 {
    (n.clamp(0., 1.) * 100.).round() as u32
}

// Remember the untrimmed Windows input only while both controls still
// match their readback. A manual volume change establishes a new baseline.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Trim {
    base: f32,
    hardware: f32,
    input: f32,
}
impl Trim {
    fn matches(self, boost: Range, input: Range) -> bool {
        self.hardware == boost.db
            && self.input == input.db
            && (input.db..=input.max).contains(&self.base)
            && self.base - input.db <= boost.step + 0.001
            && boost.db + input.db - self.base >= boost.min - 0.001
    }
}

#[derive(Clone, Copy, Debug)]
struct Plan {
    before: Range,
    input: Option<Range>,
    base: f32,
    hardware: f32,
    windows: f32,
    extra: f32,
    previous_extra: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum SetGain {
    Hardware(f32),
    Windows(f32),
}
impl Plan {
    fn current(boost: Range, input: Option<Range>, trim: Option<Trim>) -> Self {
        let windows = input.map_or(0., |i| i.db);
        let base = match (input, trim) {
            (Some(i), Some(t)) if t.matches(boost, i) => t.base,
            _ => windows,
        };
        Self {
            before: boost,
            input,
            base,
            hardware: boost.db,
            windows,
            extra: 0.,
            previous_extra: 0.,
        }
    }
    fn with_extra(mut self, extra: f32) -> Self {
        self.extra = if extra.is_finite() {
            extra.clamp(0., MAX_DB)
        } else {
            0.
        };
        self.previous_extra = self.extra;
        self
    }
    fn total(self) -> f32 {
        self.gain() + self.extra
    }
    fn requested(self, db: f32) -> Option<Self> {
        if !(self.before.min..=MAX_DB).contains(&db) {
            return None;
        }
        let mut p = self.target(db.min(self.before.max))?;
        // QUANT adds what Windows cannot reach, so the total matches the request.
        p.extra = if db > self.before.max {
            db - p.gain()
        } else {
            0.
        };
        Some(p)
    }
    fn gain(self) -> f32 {
        self.hardware + (self.windows - self.base)
    }
    fn target(self, want: f32) -> Option<Self> {
        let b = self.before;
        if !(b.min..=b.max).contains(&want) {
            return None;
        }
        let steps = (want - b.min) / b.step;
        let mut best = Self {
            hardware: (b.min + steps.round() * b.step).clamp(b.min, b.max),
            windows: self.base,
            ..self
        };
        // Fine adjustment uses at most one boost interval of attenuation.
        // Avoid driving the preamp to its maximum for a small requested boost.
        if let Some(input) = self.input {
            let hardware = (b.min + steps.ceil() * b.step).min(b.max);
            let db = (self.base + want - hardware).clamp(input.min, self.base);
            let windows = (input.min + ((db - input.min) / input.step).round() * input.step)
                .clamp(input.min, self.base);
            let fine = Self {
                hardware,
                windows,
                ..self
            };
            if self.base - windows <= b.step + 0.001
                && fine.gain() >= b.min
                && (fine.gain() - want).abs() + 0.0001 < (best.gain() - want).abs()
            {
                best = fine;
            }
        }
        Some(best)
    }
    fn changed(self) -> bool {
        self.extra != self.previous_extra
            || (self.hardware - self.before.db).abs() > 0.0001
            || self
                .input
                .is_some_and(|i| (self.windows - i.db).abs() > 0.0001)
    }
    fn write(self, mut apply: impl FnMut(SetGain) -> Res<()>) -> Res<()> {
        let old = self.input.map_or(0., |r| r.db);
        let hardware = (
            SetGain::Hardware(self.hardware),
            SetGain::Hardware(self.before.db),
        );
        let input = (SetGain::Windows(self.windows), SetGain::Windows(old));
        let mut undo = None;
        // Do the cut first to avoid a loud transient between the two writes.
        for (next, prior) in if self.windows < old {
            [input, hardware]
        } else {
            [hardware, input]
        } {
            if next == prior {
                continue;
            }
            if let Err(e) = apply(next) {
                if let Some(restore) = undo {
                    apply(restore)?;
                }
                return Err(e);
            }
            undo = Some(prior);
        }
        Ok(())
    }
}

struct Playback {
    tab: usize,
    output: String,
    volume: u32,
    monitor: Option<Monitor>,
    error: bool,
    peak: f32,
    warned: bool,
}
impl Default for Playback {
    fn default() -> Self {
        Self {
            tab: 0,
            output: String::new(),
            volume: 20,
            monitor: None,
            error: false,
            peak: 0.,
            warned: false,
        }
    }
}
#[derive(Default)]
pub struct Panel {
    playback: Playback,
    draft: Option<String>,
    applying: bool,
    tx: Option<mpsc::Sender<Request>>,
    rx: Option<mpsc::Receiver<(bool, std::result::Result<View, String>)>>,
    views: [View; 2],
    last: [Option<Instant>; 2],
    pending: [bool; 2],
    errors: [String; 2],
    only_active: bool,
}
impl Panel {
    pub fn tab(&self) -> usize {
        self.playback.tab
    }
    pub fn stop_listening(&mut self) {
        self.playback = Playback::default();
        self.draft = None;
    }
    fn send(&mut self, mic: bool, id: String, action: Change) {
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<Request>();
            let (result, read) = mpsc::channel();
            self.tx = Some(tx);
            self.rx = Some(read);
            thread::spawn(move || {
                let com = Apartment::open();
                let mut engine = Engine::default();
                while let Ok(q) = rx.recv() {
                    let mic = q.mic;
                    let data = if com.is_ok() {
                        engine.refresh(q).map_err(|e| e.to_string())
                    } else {
                        Err("COM".into())
                    };
                    if result.send((mic, data)).is_err() {
                        break;
                    }
                }
            });
        }
        let i = mic as usize;
        if !matches!(action, Change::Read) {
            self.errors[i].clear();
        }
        self.last[i] = Some(Instant::now());
        self.pending[i] = self
            .tx
            .as_ref()
            .unwrap()
            .send(Request { mic, id, action })
            .is_ok();
    }
    pub fn receive(
        &mut self,
        trims: &mut HashMap<String, Trim>,
        extra: &mut HashMap<String, f32>,
        hub: &capture::Hub,
    ) {
        if let Some(rx) = &self.rx {
            while let Ok((m, res)) = rx.try_recv() {
                let i = m as usize;
                self.pending[i] = false;
                match res {
                    Ok(v) => {
                        if m {
                            if v.id != self.views[i].id {
                                self.draft = None;
                            }
                            if let Some((base, db)) = v.applied {
                                if db > 0. {
                                    extra.insert(v.id.clone(), db);
                                } else {
                                    extra.remove(&v.id);
                                }
                                hub.set_mic_extra(extra);
                                self.applying = false;
                                self.draft = None;
                                if let (Some(b), Some(input)) = (v.boost, v.input) {
                                    trims.insert(
                                        v.id.clone(),
                                        Trim {
                                            base,
                                            hardware: b.db,
                                            input: input.db,
                                        },
                                    );
                                }
                            }
                            if !matches!((v.boost,v.input,trims.get(&v.id)),(Some(b),Some(i),Some(t)) if t.base>i.db && t.matches(b,i))
                            {
                                trims.remove(&v.id);
                            }
                        }
                        self.views[i] = v
                    }
                    Err(e) => {
                        if m {
                            self.playback.monitor = None;
                            self.applying = false;
                        }
                        if e != "boost" && e != "overlap" {
                            self.views[i] = View::default();
                        } else {
                            self.last[i] = None;
                        }
                        self.errors[i] = e;
                    }
                }
            }
        }
    }
    fn read(&mut self, mic: bool) {
        let i = mic as usize;
        if !self.pending[i] && self.last[i].is_none_or(|t| t.elapsed() > Duration::from_millis(800))
        {
            self.send(mic, self.views[i].id.clone(), Change::Read);
        }
    }
}

enum Scale {
    Windows,
    Boost(bool),
    Listen,
}
fn volume_row(
    ui: &mut Ui,
    key: impl std::hash::Hash,
    title: &str,
    level: &mut u32,
    scale: Scale,
    mute: Option<bool>,
    en: bool,
) -> (bool, bool) {
    let extent = if matches!(scale, Scale::Boost(_)) {
        200
    } else {
        100
    };
    let limit = if matches!(scale, Scale::Boost(true)) {
        200
    } else {
        100
    };
    let small = controls::compact(ui);
    let id = ui.id().with(key);
    let original = *level;
    let row = ui
        .allocate_space(vec2(ui.available_width(), if small { 56. } else { 68. }))
        .1;
    let h = if small { 27. } else { 34. };
    let right = row.right();
    let w = if small { 68. } else { 84. };
    let field = Rect::from_min_size(pos2(right - w, row.top()), vec2(w, h));
    let has_mute = mute.is_some();
    let gap = if matches!(scale, Scale::Windows) {
        if small { 22. } else { 32. }
    } else {
        6.
    };
    let button = field.translate(vec2(-w - gap, 0.));
    let end = if has_mute {
        button.left()
    } else {
        field.left()
    };
    let galley = controls::single_line(
        ui,
        title,
        font(if small { 13. } else { 15. }, true),
        TEXT,
        end - row.left() - 8.,
    );
    if galley.elided {
        tooltip(
            &ui.interact(row.with_max_x(end - 5.), id.with("title"), Sense::hover()),
            title,
        );
    }
    ui.painter().galley(
        pos2(row.left(), field.center().y - galley.size().y * 0.5),
        galley,
        TEXT,
    );
    let toggle = mute.is_some_and(|m| {
        controls::choice(
            ui,
            button,
            if m {
                tr(en, "Zapnout", "Unmute")
            } else {
                tr(en, "Ztlumit", "Mute")
            },
            m,
        )
        .clicked()
    });
    place(
        ui,
        field,
        DragValue::new(level)
            .range(0..=limit)
            .suffix(" %")
            .update_while_editing(false),
    );
    let track = row.with_min_y(field.bottom() + 1.);
    let resp = ui
        .interact(track, id.with("bar"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    let rail = track.shrink2(vec2(7., 0.));
    if let Some(p) = resp.interact_pointer_pos() {
        *level = ((p.x - rail.left()) / rail.width() * extent as f32)
            .round()
            .clamp(0., limit as f32) as u32;
    }
    if resp.double_clicked() {
        *level = if matches!(scale, Scale::Listen) {
            20
        } else {
            100
        };
    }
    if resp.has_focus() {
        let delta = ui.input(|i| {
            i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32
        });
        *level = (*level as i32 + delta).clamp(0, limit as i32) as u32;
    }
    let at = |n: u32| rail.left() + rail.width() * n as f32 / extent as f32;
    let draw = |a, b, color| {
        ui.painter().rect_filled(
            Rect::from_min_max(
                pos2(at(a), rail.center().y - 2.5),
                pos2(at(b), rail.center().y + 2.5),
            ),
            3,
            color,
        )
    };
    draw(0, 100, Color32::from_rgb(55, 56, 65));
    if extent > 100 {
        draw(
            100,
            extent,
            if limit > 100 {
                Color32::from_rgb(78, 56, 32)
            } else {
                Color32::from_rgb(35, 35, 41)
            },
        );
        if limit == 100 {
            tooltip(
                &resp,
                tr(
                    en,
                    "Zesílení je dostupné pro aktivní neztlumené aplikace.",
                    "Boost is available for active, unmuted applications.",
                ),
            );
        }
    }
    draw(
        0,
        (*level).min(100),
        if mute == Some(true) { MUTED } else { green() },
    );
    if *level > 100 {
        draw(100, *level, GOLD);
    }
    if extent > 100 {
        ui.painter().vline(
            at(100),
            rail.center().y - 8. ..=rail.center().y + 8.,
            Stroke::new(1.75_f32, TEXT),
        );
    }
    ui.painter().circle_filled(
        pos2(at(*level), rail.center().y),
        6.,
        if *level > 100 { GOLD } else { TEXT },
    );
    (*level != original, toggle)
}
impl App {
    pub fn audio_ui(&mut self, ui: &mut Ui, mic: bool) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        let p = &mut self.mixer;
        let i = mic as usize;
        if self.a.hwnd != 0 {
            p.read(mic);
            ui.ctx()
                .request_repaint_after(Duration::from_millis(if p.pending[i] { 60 } else { 410 }));
        }
        if !p.errors[i].is_empty() {
            let msg = match p.errors[i].as_str() {
                "mic_changed" => t(
                    "Nastavení mikrofonu se změnilo. Zkontroluj hodnotu a potvrď ji znovu.",
                    "Microphone settings changed. Check the value and reapply.",
                ),
                "boost" => t(
                    "Zesílení aplikace selhalo. Zůstává hlasitost Windows.",
                    "App boost unavailable. Windows volume remains active.",
                ),
                "overlap" => t(
                    "Nadřazený nebo podřízený proces už má zesílení.",
                    "A parent or child process is already boosted.",
                ),
                _ => t(
                    "Zvukové zařízení se nepodařilo nastavit.",
                    "Could not access the audio device.",
                ),
            };
            ui.colored_label(RED, msg).on_hover_text(&p.errors[i]);
            if ui.button(t("Obnovit", "Refresh")).clicked() {
                p.errors[i].clear();
                p.last[i] = None;
            }
        }
        let v = &mut p.views[i];
        if v.devices.is_empty() {
            ui.label(t("Načítám zvuková zařízení…", "Loading audio devices…"));
            return;
        }
        let mut selected = v.id.clone();
        let area = ui
            .allocate_space(vec2(
                ui.available_width(),
                if controls::compact(ui) { 32. } else { 40. },
            ))
            .1;
        controls::combo(
            ui,
            area,
            "device",
            if mic {
                t("Mikrofon", "Microphone")
            } else {
                t("Výstup", "Output")
            },
            &mut selected,
            &v.devices,
        );
        if selected != v.id {
            p.errors[i].clear();
            if mic {
                p.playback.monitor = None;
                p.draft = None;
            }
            p.send(mic, selected, Change::Read);
            return;
        }
        let mut action = None;
        if mic {
            let playback = &mut p.playback;
            controls::tabs(
                ui,
                "mic-mode",
                &mut playback.tab,
                &[t("Hlasitost", "Levels"), t("Odposlech", "Listen")],
            );
            ui.add_space(if controls::compact(ui) { 7. } else { 10. });
            let extra = self.p.mic_extra.get(&v.id).copied().unwrap_or_default();
            playback.ui(ui, v, en, self.a.hwnd != 0, extra);
            if playback.tab == 1 {
                return;
            }
            if let Some(r) = v.rows.first_mut() {
                let (changed, mute) = volume_row(
                    ui,
                    "input",
                    t("Vstup Windows", "Windows input"),
                    &mut r.level,
                    Scale::Windows,
                    Some(r.muted),
                    en,
                );
                if changed {
                    action = Some(Change::Volume(0, r.level));
                }
                if mute {
                    playback.monitor = None;
                    action = Some(Change::Mute(0, !r.muted));
                }
            }
            let current = Plan::current(
                v.boost.unwrap_or(SOFTWARE_ONLY),
                v.input,
                self.p.mic_trim.get(&v.id).copied(),
            )
            .with_extra(extra);
            if let Some(plan) = boost_ui(ui, en, current, &mut p.draft, p.applying) {
                if plan.extra != extra {
                    playback.monitor = None;
                    if plan.extra > 0. {
                        playback.volume = playback.volume.min(5);
                    }
                }
                action = Some(Change::Boost(plan));
            }
            ui.add_space(3.);
            let mut gain = self.p.record.mic_volume as u32;
            if volume_row(
                ui,
                "record-gain",
                t("Jen záznamy QUANT", "QUANT recordings only"),
                &mut gain,
                Scale::Boost(true),
                None,
                en,
            )
            .0
            {
                self.a.hub.mic_gain(gain as u16);
                self.p.record.mic_volume = gain as u16;
                self.record.draft.mic_volume = gain as u16;
            }
            controls::hint(
                ui,
                t(
                    "Dolní posuvník platí pro mikrofon vybraný v Nahrávání → Zvuk. Nezapíná snímání. Dvojklik vrátí 100 %.",
                    "The last slider affects the mic in Recording → Audio. It does not enable recording. Double-click for 100%.",
                ),
            );
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 18.;
                ui.colored_label(green(), "Windows  0–100 %");
                ui.colored_label(GOLD, t("Zesílení  101–200 %", "Boost  101–200 %"));
            });
            controls::switch(
                ui,
                &mut p.only_active,
                t("Jen aktivní aplikace", "Only active apps"),
            );
            let mut shown = 0;
            for r in &mut v.rows {
                if p.only_active && !r.active {
                    continue;
                }
                shown += 1;
                let name = if r.pid == 0 {
                    t("Systémové zvuky", "System sounds").to_owned()
                } else {
                    format!("{}  ·  {}", r.name, r.pid)
                };
                ui.push_id(r.pid, |ui| {
                    let (changed, mute) = volume_row(
                        ui,
                        "volume",
                        &name,
                        &mut r.level,
                        Scale::Boost(r.boostable),
                        Some(r.muted),
                        en,
                    );
                    if changed {
                        action = Some(Change::Volume(r.pid, r.level));
                    }
                    if mute {
                        action = Some(Change::Mute(r.pid, !r.muted));
                    }
                });
            }
            if shown == 0 {
                ui.label(t(
                    "Spusť v aplikaci zvuk nebo vyber jiný výstup.",
                    "Play audio in an app or select another output.",
                ));
            }
            controls::hint(
                ui,
                t(
                    "Bílá čárka značí 100 %. Dvojklik vrátí 100 %. Nad limit QUANT přimíchá zvuk aktivního procesu a jeho podprocesů. Může vzniknout krátká ozvěna. Ztlumení nebo změna výstupu zesílení vypne.",
                    "The white mark is 100%. Double-click to reset. Boost adds audio from the active process and its children and may cause a short echo. Muting or switching outputs stops it.",
                ),
            );
        }
        if let Some(change) = action
            && self.a.hwnd != 0
        {
            if matches!(change, Change::Boost(_)) {
                p.applying = true;
            }
            p.send(mic, selected, change);
        }
    }
}

#[test]
fn gain_bounds() {
    assert_eq!(extra_sample(0.5, 100), 0.);
    assert_eq!(extra_sample(0.5, 150), 0.25);
    assert_eq!(extra_sample(-0.2, 200), -0.2);
    assert_eq!(extra_sample(f32::NAN, 200), 0.);
    assert_eq!(extra_sample(2., 200), 0.96);
    assert_eq!(percent(0.42), 42);
}

#[cfg(test)]
impl Panel {
    pub fn high_example(&mut self) {
        self.draft = Some("999999".into());
    }
    pub fn draft_example(&mut self) {
        self.draft = Some("15".into());
    }
    pub fn listen_tab(&mut self, active: bool) {
        self.playback.tab = 1;
        if active {
            let live = Arc::new(AtomicBool::new(true));
            let on = live.clone();
            let worker = thread::spawn(move || {
                while on.load(SeqCst) {
                    thread::sleep(Duration::from_millis(10));
                }
            });
            self.playback.output = "out".into();
            self.playback.monitor = Some(Monitor {
                live,
                volume: Arc::new(AtomicU32::new(20)),
                peak: Arc::new(AtomicU32::new(84)),
                worker,
            });
        }
    }
    pub fn demo() -> Self {
        let mut p = Panel::default();
        for (i, v) in p.views.iter_mut().enumerate() {
            v.id = "default".into();
            v.devices.push((
                v.id.clone(),
                if i == 0 {
                    "Speakers (High Definition Audio Device)"
                } else {
                    "Microphone (High Definition Audio Device)"
                }
                .into(),
            ));
            if i == 0 {
                v.rows.push(Row {
                    pid: 1284,
                    name: "Spotify".into(),
                    level: 145,
                    active: true,
                    boostable: true,
                    ..Default::default()
                });
                v.rows.push(Row {
                    pid: 8132,
                    name: "Discord".into(),
                    level: 80,
                    active: true,
                    boostable: true,
                    ..Default::default()
                });
                v.rows.push(Row {
                    pid: 9420,
                    name: "Chrome".into(),
                    level: 90,
                    muted: true,
                    ..Default::default()
                });
            } else {
                v.outputs.push((
                    "out".into(),
                    "Headphones (High Definition Audio Device)".into(),
                ));
                v.input = Some(Range {
                    min: -34.5,
                    max: 12.,
                    step: 1.5,
                    db: 12.,
                });
                v.boost = Some(Range {
                    min: 0.,
                    max: 30.,
                    step: 10.,
                    db: 10.,
                });
                v.rows.push(Row {
                    level: 100,
                    ..Default::default()
                });
            }
        }
        p
    }
}

impl Playback {
    fn ui(&mut self, ui: &mut Ui, v: &View, en: bool, real: bool, extra: f32) {
        let t = |a, b| tr(en, a, b);
        let small = controls::compact(ui);
        if self
            .monitor
            .as_ref()
            .is_some_and(|m| m.worker.is_finished())
        {
            self.monitor = None;
            self.error = true;
        }
        if !v.outputs.iter().any(|(id, _)| id == &self.output) {
            self.monitor = None;
            self.output = v
                .outputs
                .first()
                .map(|(id, _)| id.clone())
                .unwrap_or_default();
        }
        if self.tab == 0 && self.monitor.is_none() {
            return;
        }
        if self.output.is_empty() {
            ui.colored_label(
                RED,
                t(
                    "Připoj sluchátka nebo reproduktory.",
                    "Connect headphones or speakers.",
                ),
            );
            return;
        }
        let h = if small { 32. } else { 40. };
        let muted = v.rows.first().is_none_or(|r| r.muted);
        if muted {
            self.monitor = None;
        }
        if self.tab == 1 {
            if extra > 0. {
                if self.monitor.is_none() && !self.warned {
                    self.volume = self.volume.min(5);
                    self.warned = true;
                }
                ui.colored_label(
                    GOLD,
                    format!(
                        "QUANT +{} dB  ·  {}",
                        db_text(extra),
                        t("Začni potichu", "Start at low volume")
                    ),
                );
            }
            let old = self.output.clone();
            let area = ui.allocate_space(vec2(ui.available_width(), h)).1;
            controls::combo(
                ui,
                area,
                "listen-device",
                t("Přehrát do", "Listen on"),
                &mut self.output,
                &v.outputs,
            );
            if self.output != old {
                self.monitor = None;
                self.error = false;
            }
            volume_row(
                ui,
                "listen-volume",
                t("Hlasitost odposlechu", "Listening volume"),
                &mut self.volume,
                Scale::Listen,
                None,
                en,
            );
        } else if self.monitor.is_none() {
            return;
        }
        let listening = self.monitor.is_some();
        let label = if listening {
            t("Vypnout odposlech", "Stop listening")
        } else {
            t("Poslechnout se", "Listen to myself")
        };
        let area = ui.allocate_space(vec2(ui.available_width(), h)).1;
        let button = if listening {
            area.with_min_x(area.right() - if small { 148. } else { 180. })
        } else {
            area
        };
        let click = ui
            .add_enabled_ui(!muted, |ui| {
                controls::button(ui, button, label, true, !listening).clicked()
            })
            .inner;
        if click && real {
            self.error = false;
            if listening {
                self.monitor = None;
            } else {
                self.monitor = Some(Monitor::start(
                    v.id.clone(),
                    self.output.clone(),
                    self.volume,
                    extra,
                ));
            }
        }
        if let Some(m) = &self.monitor {
            m.volume.store(self.volume, SeqCst);
            ui.ctx().request_repaint_after(Duration::from_millis(40));
            let peak = m.peak.swap(0, SeqCst) as f32 / 100.;
            self.peak = peak.max(self.peak * 0.86);
            let meter = area
                .with_max_x(button.left() - 12.)
                .shrink2(vec2(0., (h - 16.) * 0.5));
            if meter.width() < 80. {
                return;
            }
            let size = meter.width() / 36.;
            for i in 0..36 {
                let rect = Rect::from_min_size(
                    meter.min + vec2(size * i as f32, 2.),
                    vec2(size - 2., 12.),
                );
                let ink = if i as f32 >= 36. * self.peak {
                    layout::LINE
                } else if i > 33 {
                    RED
                } else if i > 28 {
                    GOLD
                } else {
                    green()
                };
                ui.painter().rect_filled(rect, 2, ink);
            }
        } else {
            self.peak = 0.;
            if muted {
                ui.colored_label(
                    GOLD,
                    t(
                        "Nejdřív zapni mikrofon na kartě Hlasitost.",
                        "Unmute the microphone in Levels first.",
                    ),
                );
            }
            if self.error {
                ui.colored_label(
                    RED,
                    t(
                        "Odposlech se nezdařil. Zkontroluj zařízení a přístup k mikrofonu.",
                        "Check your devices and microphone permissions.",
                    ),
                );
            }
        }
        if self.tab == 1 {
            controls::hint(
                ui,
                t(
                    "Použij sluchátka. Zvuk můžeš ladit i na kartě Hlasitost. Při záznamu zvuku PC bude hlas i v klipu.",
                    "Use headphones. Adjust gain in Levels while listening. PC audio recordings may include your voice.",
                ),
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn monitor_volume_and_stop() {
    let live = AtomicBool::new(true);
    let volume = AtomicU32::new(20);
    let meter = AtomicU32::new(0);
    let source = Source::Microphone(&live, &volume, &meter, sound::MicGain::new(0.));
    let mut chunk = [0.5f32, -0.75, 0.0, 0.1].map(f32::to_le_bytes).concat();
    source.mix(&mut chunk);
    assert_eq!(meter.load(SeqCst), 75);
    assert_eq!(f32::from_le_bytes(chunk[..4].try_into().unwrap()), 0.1);
    volume.store(0, SeqCst);
    source.mix(&mut chunk);
    assert!(
        chunk
            .chunks_exact(4)
            .all(|s| f32::from_le_bytes(s.try_into().unwrap()) == 0.)
    );
    assert!(source.running());
    live.store(false, SeqCst);
    assert!(!source.running());
}

#[cfg(windows)]
#[test]
#[ignore = "Uses a silent test process and the Windows audio engine, no microphone"]
fn silent_process_loopback() -> Res<()> {
    use wasapi::{AudioClient, SampleType, StreamMode, WaveFormat};
    let _com = Apartment::open()?;
    let api = DeviceEnumerator::new()?;
    let d = api.get_default_device(Direction::Render)?;
    let fmt = WaveFormat::new(32, 32, SampleType::Float, 48000, 2, None);
    let mut input = AudioClient::new_application_loopback_client(std::process::id(), true)?;
    input.initialize_client(
        &fmt,
        Direction::Capture,
        StreamMode::EventsShared {
            autoconvert: true,
            buffer_duration_hns: 0,
        },
        None,
    )?;
    let event = input.set_get_eventhandle()?;
    let reader = input.get_audiocaptureclient()?;
    let mut output = d.get_iaudioclient()?;
    output.initialize_client(
        &fmt,
        Direction::Render,
        StreamMode::PollingShared {
            autoconvert: true,
            buffer_duration_hns: 400_000,
        },
        None,
    )?;
    let writer = output.get_audiorenderclient()?;
    let mut queue = std::collections::VecDeque::new();
    input.start_stream()?;
    writer.write_to_device(&[0u8; 960 * 8], None)?;
    output.start_stream()?;
    for _ in 0..15 {
        let _ = event.wait_for_event(50);
        if reader.get_next_packet_size()?.unwrap_or(0) > 0 {
            reader.read_from_device_to_deque(&mut queue)?;
            if !queue.is_empty() {
                break;
            }
        }
        let bytes = output.get_available_space_in_frames()?.min(480) as usize * 8;
        if bytes != 0 {
            writer.write_to_device(&vec![0; bytes], None)?;
        }
    }
    input.stop_stream()?;
    output.stop_stream()?;
    assert!(!queue.is_empty());
    assert!(queue.iter().all(|v| *v == 0));
    Ok(())
}

fn db_text(value: f32) -> String {
    // f64: at a million dB, f32 cannot hold the hundredths.
    let n = (f64::from(value) * 100.).round() / 100.;
    if n == 0. { "0".into() } else { n.to_string() }
}
fn parse_gain(s: &str) -> Option<f32> {
    let s = s.trim().replace(',', ".");
    if s.trim_start_matches('+')
        .chars()
        .any(|c| !c.is_ascii_digit() && c != '.')
    {
        return None;
    }
    s.parse::<f32>().ok().filter(|v| v.is_finite())
}

fn boost_ui(
    ui: &mut Ui,
    en: bool,
    current: Plan,
    draft: &mut Option<String>,
    busy: bool,
) -> Option<Plan> {
    let t = |a, b| tr(en, a, b);
    let b = current.before;
    let small = controls::compact(ui);
    let h = if small { 32. } else { 38. };
    let width = ui.available_width();
    let head = ui
        .allocate_space(vec2(width, if small { 18. } else { 23. }))
        .1;
    let f = font(if small { 13. } else { 15. }, true);
    ui.painter().text(
        head.left_center(),
        Align2::LEFT_CENTER,
        t("Zesílení mikrofonu", "Microphone boost"),
        f.clone(),
        GOLD,
    );
    let now = format!("{}  {} dB", t("Nyní", "Now"), db_text(current.total()));
    ui.painter()
        .text(head.right_center(), Align2::RIGHT_CENTER, now, f, TEXT);
    let row = ui.allocate_space(vec2(width, h)).1;
    let button = row.with_min_x(row.right() - if small { 72. } else { 100. });
    let gap = if small { 10. } else { 16. };
    let num = row
        .with_max_x(button.left() - gap)
        .with_min_x(button.left() - gap - if small { 90. } else { 112. });
    let slider = row.with_max_x(num.left() - gap);
    let rail = slider.shrink2(vec2(7., 0.));
    let resp = ui
        .interact(slider, ui.id().with("mic-gain"), Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);
    // Keep fine control in the normal range. Larger values are entered directly.
    let boundary = if b.max > b.min { 0.70 } else { 0. };
    let beyond = 30.;
    let mut value = draft.clone().unwrap_or_else(|| db_text(current.total()));
    if let Some(pos) = resp.interact_pointer_pos() {
        let ratio = ((pos.x - rail.left()) / rail.width()).clamp(0., 1.);
        let db = if ratio < boundary {
            b.min + ratio / boundary * (b.max - b.min)
        } else {
            b.max + (ratio - boundary) / (1. - boundary) * beyond
        };
        value = db_text(((db * 2.).round() / 2.).clamp(b.min, b.max + beyond));
        *draft = Some(value.clone());
    }
    if resp.has_focus() {
        let d = ui.input(|i| {
            i.num_presses(Key::ArrowRight) as i32 - i.num_presses(Key::ArrowLeft) as i32
        });
        if d != 0 {
            value = db_text(
                (parse_gain(&value).unwrap_or(current.total()) + d as f32 * 0.5)
                    .clamp(b.min, MAX_DB),
            );
            *draft = Some(value.clone());
        }
    }
    let edit = place(
        ui,
        num,
        TextEdit::singleline(&mut value)
            .id(ui.id().with("mic-gain-db"))
            .font(font(if small { 13. } else { 14. }, true))
            .char_limit(8)
            .horizontal_align(Align::Center)
            .vertical_align(Align::Center)
            .margin(Margin {
                left: 4,
                right: 26,
                top: 2,
                bottom: 2,
            }),
    );
    if edit.gained_focus()
        && let Some(mut state) = TextEdit::load_state(ui.ctx(), edit.id)
    {
        use eframe::egui::text::{CCursor, CCursorRange};
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(0),
            CCursor::new(value.chars().count()),
        )));
        state.store(ui.ctx(), edit.id);
    }
    if edit.changed() {
        *draft = Some(value.clone());
    }
    ui.painter().text(
        num.right_center() - vec2(8., 0.),
        Align2::RIGHT_CENTER,
        "dB",
        font(12., false),
        MUTED,
    );
    let want = parse_gain(&value);
    let plan = want.and_then(|x| current.requested(x));
    let at = |db: f32| {
        let ratio = if db < b.max && b.max > b.min {
            boundary * (db - b.min) / (b.max - b.min)
        } else {
            boundary + (1. - boundary) * (db - b.max) / beyond
        };
        rail.left() + rail.width() * ratio.clamp(0., 1.)
    };
    let x = at(want.unwrap_or(current.total()));
    let mid = at(b.max);
    let y = rail.center().y;
    ui.painter()
        .hline(rail.x_range(), y, Stroke::new(5_f32, layout::LINE));
    ui.painter().hline(
        mid..=rail.right(),
        y,
        Stroke::new(5_f32, Color32::from_rgb(58, 70, 105)),
    );
    if mid > rail.left() {
        ui.painter()
            .hline(rail.left()..=x.min(mid), y, Stroke::new(5_f32, GOLD));
    }
    if x > mid {
        ui.painter().hline(mid..=x, y, Stroke::new(5_f32, DIGITAL));
    }
    let count = ((b.max - b.min) / b.step).round() as usize;
    if count <= 12 {
        for i in 0..=count {
            let x = at(b.min + b.step * i as f32);
            ui.painter()
                .vline(x, y - 5. ..=y + 5., Stroke::new(1_f32, MUTED));
        }
    }
    if boundary > 0. {
        ui.painter()
            .vline(mid, y - 8. ..=y + 8., Stroke::new(1.5_f32, TEXT));
    }
    ui.painter()
        .circle_filled(pos2(x, y), 6., if x > mid { DIGITAL } else { GOLD });
    let can_apply = !busy && draft.is_some() && plan.is_some_and(Plan::changed);
    let mut action_ui = ui.new_child(UiBuilder::new().max_rect(button));
    if !can_apply {
        action_ui.disable();
    }
    let clicked = controls::button(
        &mut action_ui,
        button,
        if busy { "…" } else { t("Použít", "Apply") },
        can_apply,
        true,
    )
    .clicked();
    let limits = format!("{}–{} dB", db_text(b.min), db_text(MAX_DB));
    let (msg, color) = match plan {
        None => (
            format!(
                "{} {limits}",
                t("Zadej hodnotu v rozsahu", "Enter a value in the range")
            ),
            RED,
        ),
        Some(p) if p.extra > 0. => (
            format!(
                "Windows  {} dB   +   QUANT  {} dB",
                db_text(p.gain()),
                db_text(p.extra)
            ),
            DIGITAL,
        ),
        Some(p) if current.extra > 0. => (
            format!("Windows  {} dB   ·   QUANT  0 dB", db_text(p.gain())),
            green(),
        ),
        Some(p)
            if p.changed() || p.windows != p.base || (want.unwrap() - p.gain()).abs() > 0.005 =>
        {
            let mut line = format!("{} {} dB", t("Výsledek", "Result"), db_text(p.gain()));
            if p.windows != p.base || p.windows != current.windows {
                line = format!(
                    "{} dB  −  {} dB (Windows)  =  {} dB",
                    db_text(p.hardware),
                    db_text(p.base - p.windows),
                    db_text(p.gain())
                );
            }
            (line, if p.changed() { GOLD } else { MUTED })
        }
        _ => (
            format!(
                "Windows  {} dB   ·   QUANT  {} dB",
                db_text(b.max),
                db_text(MAX_DB)
            ),
            MUTED,
        ),
    };
    ui.label(
        RichText::new(msg)
            .font(font(if small { 12. } else { 13. }, false))
            .color(color),
    );
    if plan.is_some_and(|p| p.extra > 0.) {
        ui.label(RichText::new(t("Nad limit jen pro odposlech a záznamy QUANT. Vysoké hodnoty zkreslují zvuk.","Extra gain only affects QUANT monitoring and recordings. High values distort audio.")).color(GOLD).font(font(if small{12.}else{13.},false)));
    } else if plan.is_some() && current.extra == 0. && draft.is_none() {
        ui.label(RichText::new(t("Vyšší číslo napiš do pole. Nad limit Windows platí jen v QUANT.","Type a higher value in the box. Boost above the Windows limit only applies in QUANT.")).color(MUTED).font(font(if small{12.}else{13.},false)));
    }
    if can_apply && clicked { plan } else { None }
}

#[cfg(test)]
mod gain_tests {
    use super::*;
    fn initial() -> Plan {
        Plan::current(
            Range {
                min: 0.,
                max: 30.,
                step: 10.,
                db: 0.,
            },
            Some(Range {
                min: -34.5,
                max: 12.,
                step: 1.5,
                db: 12.,
            }),
            None,
        )
    }
    #[test]
    fn boost_above_the_windows_limit() {
        let p = initial();
        let huge = p.requested(MAX_DB).unwrap();
        assert_eq!(huge.gain(), p.target(30.).unwrap().gain());
        assert!((huge.total() - MAX_DB).abs() < 0.1);
        assert_eq!(db_text(MAX_DB - 30.), "999969");
        assert_eq!(p.requested(40.).unwrap().total(), 40.);
        assert!(p.requested(MAX_DB + 1.).is_none());
        assert_eq!(p.requested(20.).unwrap().extra, 0.);
        let soft = Plan::current(SOFTWARE_ONLY, None, None);
        assert_eq!(soft.requested(500.).unwrap().extra, 500.);
        let g = crate::sound::MicGain::new(MAX_DB);
        assert_eq!(g.sample(0.), 0.);
        assert_eq!(g.sample(f32::NAN), 0.);
        for x in [f32::MIN_POSITIVE, 1e-30, 0.5, -1.] {
            assert!(g.sample(x).abs() <= 1.);
        }
        assert_eq!(crate::sound::MicGain::new(0.).sample(0.3), 0.3);
    }
    #[test]
    fn input_validation_and_rounding() {
        let p = initial();
        assert_eq!(parse_gain(" 15,5 "), Some(15.5));
        assert_eq!(parse_gain("+7.5"), Some(7.5));
        for text in ["", "-2", "nan", "1e2", "∞", "1.2.3", "30.1", "31"] {
            assert!(parse_gain(text).and_then(|n| p.target(n)).is_none());
        }
        for i in 0..=300 {
            let want = i as f32 / 10.;
            let target = p.target(want).unwrap();
            assert!((target.gain() - want).abs() <= 0.751);
            assert!(target.windows <= 12.);
            assert_eq!(target.hardware % 10., 0.);
            assert_eq!(target.windows % 1.5, 0.);
        }
        let no_master = Plan::current(p.before, None, None);
        assert_eq!(no_master.target(8.).unwrap().gain(), 10.);
        assert_eq!(no_master.target(30.).unwrap().gain(), 30.);
    }
    #[test]
    fn gain_trim_does_not_accumulate() {
        let p = initial().target(15.).unwrap();
        assert_eq!(p.gain(), 15.5);
        let trim = Trim {
            base: p.base,
            hardware: p.hardware,
            input: p.windows,
        };
        let mut b = p.before;
        b.db = p.hardware;
        let mut i = p.input.unwrap();
        i.db = p.windows;
        let applied = Plan::current(b, Some(i), Some(trim));
        assert_eq!(applied.gain(), 15.5);
        assert!(!applied.target(15.).unwrap().changed());
        assert_eq!(applied.target(0.).unwrap().windows, 12.);
        let mut writes = vec![];
        applied
            .target(0.)
            .unwrap()
            .write(|s| {
                writes.push(s);
                Ok(())
            })
            .unwrap();
        assert_eq!(writes, [SetGain::Hardware(0.), SetGain::Windows(12.)]);
        i.db -= 3.;
        assert_eq!(Plan::current(b, Some(i), Some(trim)).base, i.db);
    }
    #[test]
    fn failed_boost_restores_input() {
        let mut writes = vec![];
        let result = initial().target(8.5).unwrap().write(|s| {
            writes.push(s);
            if matches!(s, SetGain::Hardware(_)) {
                return Err("unavailable".into());
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(
            writes,
            [
                SetGain::Windows(10.5),
                SetGain::Hardware(10.),
                SetGain::Windows(12.)
            ]
        );
    }
    #[test]
    fn preview_survives_reads_until_apply() {
        let mut panel = Panel::demo();
        let (tx, rx) = mpsc::channel();
        panel.rx = Some(rx);
        panel.draft_example();
        let mut trims = HashMap::new();
        let mut extra = HashMap::new();
        let hub = capture::Hub::default();
        let mut v = std::mem::take(&mut Panel::demo().views[1]);
        tx.send((true, Ok(v))).unwrap();
        panel.receive(&mut trims, &mut extra, &hub);
        assert_eq!(panel.draft.as_deref(), Some("15"));
        assert!(trims.is_empty());
        v = std::mem::take(&mut Panel::demo().views[1]);
        v.applied = Some((12., 0.));
        v.input.as_mut().unwrap().db = 7.5;
        v.boost.as_mut().unwrap().db = 20.;
        tx.send((true, Ok(v))).unwrap();
        panel.receive(&mut trims, &mut extra, &hub);
        assert!(panel.draft.is_none());
        assert_eq!(trims["default"].input, 7.5);
        panel.draft_example();
        panel.stop_listening();
        assert!(panel.draft.is_none());
    }
}

#[test]
fn boost_control_requires_apply() {
    use eframe::egui::Event;
    let ctx = Context::default();
    let _icons = layout::theme(&ctx);
    let mut draft = None;
    let plan = Plan::current(
        Range {
            min: 0.,
            max: 30.,
            step: 10.,
            db: 0.,
        },
        Some(Range {
            min: -34.5,
            max: 12.,
            step: 1.5,
            db: 12.,
        }),
        None,
    );
    let mut frame = |events: Vec<Event>| {
        let mut action = None;
        let _ = ctx.run(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(319., 200.))),
                events,
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 7.;
                    action = boost_ui(ui, true, plan, &mut draft, false);
                });
            },
        );
        (draft.clone(), action)
    };
    let mouse = |x, pressed| {
        let pos = pos2(x, 41.);
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]
    };
    assert!(frame(vec![]).1.is_none());
    assert!(frame(mouse(76., true)).1.is_none());
    let (typed, action) = frame(mouse(76., false));
    assert!(typed.is_some() && action.is_none());
    assert!(frame(mouse(194., true)).1.is_none());
    assert!(frame(mouse(194., false)).1.is_none());
    let (typed, action) = frame(vec![Event::Text("8,5".into())]);
    assert_eq!(typed.as_deref(), Some("8,5"));
    assert!(action.is_none());
    assert!(frame(mouse(284., true)).1.is_none());
    let (_, applied) = frame(mouse(284., false));
    assert_eq!(applied.unwrap().gain(), 8.5);
}

pub(super) fn deck_change(app: &str, delta: i32) -> Res<String> {
    if delta == 0 {
        let source = default_name("source");
        let muted = pactl_json("sources")
            .into_iter()
            .find(|s| s["name"].as_str() == Some(source.as_str()))
            .and_then(|s| s["mute"].as_bool())
            .unwrap_or(false);
        pactl(&["set-source-mute", &source, if muted { "0" } else { "1" }])?;
        return Ok(if !muted { "MIC OFF" } else { "MIC ON" }.into());
    }
    let wanted = app.trim().trim_end_matches(".exe").to_lowercase();
    let mut result = None;
    for input in pactl_json("sink-inputs") {
        let Some(index) = input["index"].as_u64() else { continue };
        let props = &input["properties"];
        let name = props["application.name"]
            .as_str()
            .or_else(|| props["application.process.binary"].as_str())
            .unwrap_or("")
            .trim_end_matches(".exe")
            .to_lowercase();
        if name != wanted {
            continue;
        }
        let current = vol_percent(&input) as i32;
        let target = (current + delta).clamp(0, 100);
        pactl(&["set-sink-input-volume", &index.to_string(), &format!("{target}%")])?;
        result = Some(format!("{app}  {target}%"));
    }
    result.ok_or_else(|| "No audio session".into())
}

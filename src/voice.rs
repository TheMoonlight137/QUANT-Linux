use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use layout::{green, MUTED, RED, tr};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    thread,
};
type Res<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Effect {
    net: Box<nnnoiseless::DenoiseState<'static>>,
    delay: [f32; 2048],
    pos: usize,
    phase: f32,
    low: f32,
    pitch: f32,
    tone: f32,
}
impl Effect {
    fn new(semitones: f32, tone: f32) -> Self {
        Self {
            net: nnnoiseless::DenoiseState::new(),
            delay: [0.; 2048],
            pos: 0,
            phase: 0.,
            low: 0.,
            pitch: 2f32.powf(semitones / 12.),
            tone,
        }
    }
    fn sample(&self, phase: f32) -> f32 {
        let d = phase * 1680. + 2.;
        let j = (self.pos + 2048 - d as usize) % 2048;
        let x = self.delay[j] * (1. - d.fract()) + self.delay[(j + 2047) % 2048] * d.fract();
        x * (std::f32::consts::PI * phase).sin().powi(2)
    }
    fn process(&mut self, frame: &mut [f32]) {
        let mut clean = [0.; 480];
        for v in frame.iter_mut() {
            *v *= 32768.;
        }
        self.net.process_frame(&mut clean, frame);
        for (v, x) in frame.iter_mut().zip(clean) {
            let dry = x / 32768.;
            self.delay[self.pos] = dry;
            let y = if self.pitch == 1. {
                dry
            } else {
                self.sample(self.phase) + self.sample((self.phase + 0.5).fract())
            };
            self.phase = (self.phase + (1. - self.pitch) / 1680.).rem_euclid(1.);
            self.pos = (self.pos + 1) % 2048;
            self.low += 0.12 * (y - self.low);
            *v = (y + self.tone * (y - 1.6 * self.low)).clamp(-1., 1.);
        }
    }
}
// w-okada REST bridge. The destination is always the user's loopback device.
fn convert(port: u16, frame: &[f32], seq: u64) -> Res<Vec<f32>> {
    let data: Vec<u8> = frame
        .iter()
        .flat_map(|x| ((x.clamp(-1., 1.) * 32767.) as i16).to_le_bytes())
        .collect();
    let body = json!({"timestamp":seq,"buffer":B64.encode(data)}).to_string();
    let mut socket = std::net::TcpStream::connect_timeout(
        &([127, 0, 0, 1], port).into(),
        Duration::from_secs(1),
    )?;
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    write!(
        socket,
        "POST /test HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    let mut response = String::new();
    socket.take(262144).read_to_string(&mut response)?;
    let (headers, json) = response.split_once("\r\n\r\n").ok_or("HTTP")?;
    if !headers.starts_with("HTTP/1.1 200") {
        return Err("w-okada REST /test".into());
    }
    let reply: V = serde_json::from_str(json)?;
    let raw = B64.decode(
        reply["changedVoiceBase64"]
            .as_str()
            .ok_or("w-okada model")?,
    )?;
    if raw.is_empty() || raw.len() > frame.len() * 4 || raw.len() % 2 != 0 {
        return Err("Invalid model response".into());
    }
    Ok(raw
        .chunks_exact(2)
        .map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.)
        .collect())
}
fn capture(
    mic: String,
    tx: mpsc::SyncSender<Vec<f32>>,
    live: &AtomicBool,
    pitch: f32,
    tone: f32,
    port: u16,
) -> Res<()> {
    if mic.is_empty() {
        return Err("Select a microphone".into());
    }
    let block = if port == 0 { 480 } else { 6144 };
    let mut effect = Effect::new(pitch, tone);
    let mut seq = 0u64;
    let mut pending: VecDeque<f32> = VecDeque::new();
    let mut failure: Option<String> = None;
    let mut sent_error = false;
    let result = sound::microphone(&mic, live, |queue| {
        if failure.is_some() {
            queue.clear();
            return;
        }
        // The callback queue holds interleaved stereo samples.
        pending.extend(queue.drain(..));
        while pending.len() >= block * 2 {
            let mut chunk = Vec::with_capacity(block);
            for pair in pending.drain(..block * 2).collect::<Vec<_>>().chunks_exact(2) {
                chunk.push((pair[0] + pair[1]) * 0.5);
            }
            if port == 0 {
                effect.process(&mut chunk);
            } else {
                seq += 1;
                match convert(port, &chunk, seq) {
                    Ok(out) => chunk = out,
                    Err(e) => {
                        failure = Some(e.to_string());
                        pending.clear();
                        return;
                    }
                }
            }
            if !sent_error
                && let Err(mpsc::TrySendError::Disconnected(_)) = tx.try_send(chunk)
            {
                sent_error = true;
            }
        }
    });
    if let Some(e) = failure {
        return Err(e.into());
    }
    result
}
fn render(
    output: String,
    rx: mpsc::Receiver<Vec<f32>>,
    live: &AtomicBool,
    volume: f32,
    _phone: bool,
) -> Res<()> {
    let target = if output.is_empty() {
        "@DEFAULT_SINK@".to_owned()
    } else {
        output
    };
    let mut child = std::process::Command::new("pw-cat")
        .args([
            "--playback",
            "--raw",
            "--format",
            "f32",
            "--rate",
            "48000",
            "--channels",
            "2",
            "--target",
        ])
        .arg(&target)
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or("pw-cat stdin")?;
    while live.load(SeqCst) {
        let data = match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(data) => data,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) => continue,
        };
        let mut bytes = Vec::with_capacity(data.len() * 8);
        for x in data {
            let v = (x * volume).clamp(-1., 1.).to_le_bytes();
            bytes.extend(v);
            bytes.extend(v);
        }
        if stdin.write_all(&bytes).is_err() {
            break;
        }
    }
    drop(stdin);
    let _ = child.wait();
    Ok(())
}
pub struct Player {
    live: Arc<AtomicBool>,
    pub tx: mpsc::SyncSender<Vec<f32>>,
    errors: mpsc::Receiver<String>,
}
impl Drop for Player {
    fn drop(&mut self) {
        self.live.store(false, SeqCst);
    }
}
impl Player {
    pub fn error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}
#[derive(Default)]
pub struct Panel {
    devices: Option<mpsc::Receiver<Vec<(String, String, bool)>>>,
    inputs: Vec<(String, String)>,
    outputs: Vec<(String, String)>,
    mic: String,
    pub output: String,
    gain: Option<u32>,
    pitch: f32,
    tone: f32,
    port: Option<u16>,
    mode: usize,
    player: Option<Player>,
    message: String,
}
impl Panel {
    pub fn stop(&mut self) {
        self.player = None;
    }
    pub fn start(&self, microphone: bool) -> Player {
        let (tx, rx) = mpsc::sync_channel(5);
        let (error, errors) = mpsc::channel();
        let live = Arc::new(AtomicBool::new(true));
        let rt = live.clone();
        let err_out = error.clone();
        let out = self.output.clone();
        let volume = self.gain.unwrap_or(45) as f32 / 100.;
        thread::spawn(move || {
            if let Err(e) = render(out, rx, &rt, volume, !microphone) {
                let _ = err_out.send(e.to_string());
                rt.store(false, SeqCst);
            }
        });
        if microphone {
            let mic = self.mic.clone();
            let rt = live.clone();
            let send = tx.clone();
            let (pitch, tone, port) = (
                self.pitch,
                self.tone,
                if self.mode == 1 {
                    self.port.unwrap_or(18888)
                } else {
                    0
                },
            );
            thread::spawn(move || {
                if let Err(e) = capture(mic, send, &rt, pitch, tone, port) {
                    let _ = error.send(e.to_string());
                    rt.store(false, SeqCst);
                }
            });
        }
        Player { live, tx, errors }
    }
    pub fn mobile_setup(
        &mut self,
        ui: &mut Ui,
        en: bool,
        real: bool,
        output: &mut String,
        gain: &mut Option<u32>,
    ) -> bool {
        if self.devices.is_none() {
            if self.output.is_empty() {
                self.output.clone_from(output);
            }
            if self.gain.is_none() {
                self.gain = gain.map(|g| g.min(100));
            }
        }
        self.setup(ui, en, false, real);
        *gain = self.gain;
        if !self.outputs.is_empty() {
            output.clone_from(&self.output);
        }
        self.outputs.iter().any(|(id, _)| id == &self.output)
    }
    pub fn setup(&mut self, ui: &mut Ui, en: bool, voice: bool, real: bool) {
        let t = |cs, en_| tr(en, cs, en_);
        if self.devices.is_none() && real {
            let (tx, rx) = mpsc::channel();
            let ctx = ui.ctx().clone();
            self.devices = Some(rx);
            thread::spawn(move || {
                let _ = tx.send(sound::devices());
                ctx.request_repaint();
            });
        }
        if let Some(rx) = &self.devices
            && let Ok(devices) = rx.try_recv()
        {
            self.inputs.clear();
            self.outputs.clear();
            for (id, name, is_mic) in devices {
                if is_mic {
                    &mut self.inputs
                } else {
                    &mut self.outputs
                }
                .push((id, name));
            }
            if !self.inputs.iter().any(|(id, _)| id == &self.mic) {
                self.mic = self.inputs.first().map(|x| x.0.clone()).unwrap_or_default()
            }
            if !self.outputs.iter().any(|(id, _)| id == &self.output) {
                self.output = self
                    .outputs
                    .iter()
                    .find(|x| x.1.to_lowercase().contains("cable input"))
                    .map(|x| x.0.clone())
                    .unwrap_or_default()
            }
        }
        let width = ui.available_width();
        if voice {
            if self.mic.is_empty() {
                ui.colored_label(MUTED, t("Mikrofon nenalezen", "No microphone detected"));
            } else {
                let r = ui.allocate_space(vec2(width, 32.)).1;
                controls::combo(ui, r, "mic", "", &mut self.mic, &self.inputs);
            }
        }
        let r = ui.allocate_space(vec2(width, 32.)).1;
        let mut list = vec![("".to_owned(), t("Vybrat výstup", "Choose output").into())];
        list.extend(self.outputs.clone());
        controls::combo(
            ui,
            r.with_max_x(r.right() - 84.),
            "output",
            "",
            &mut self.output,
            &list,
        );
        if controls::choice(
            ui,
            r.with_min_x(r.right() - 78.),
            t("Obnovit", "Refresh"),
            false,
        )
        .clicked()
        {
            self.devices = None;
        }
        ui.horizontal(|ui| {
            ui.label(t("Výstup", "Output"));
            ui.add(Slider::new(self.gain.get_or_insert(45), 0..=100).suffix(" %"));
        });
    }
    pub fn ui(&mut self, ui: &mut Ui, en: bool, real: bool) {
        let t = |cs, en_| tr(en, cs, en_);
        let width = ui.available_width();
        if let Some(player) = &self.player {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            if let Some(error) = player.error() {
                self.message = error;
                self.stop();
            } else {
                ui.colored_label(
                    green(),
                    if self.mode == 0 {
                        t("Živě · hlasové efekty", "Live · Voice effects")
                    } else {
                        "Live · w-okada"
                    },
                );
                if let Some((_, name)) = self.outputs.iter().find(|x| x.0 == self.output) {
                    ui.label(name);
                }
                let r = ui.allocate_space(vec2(width, 34.)).1;
                if controls::button(ui, r, "Stop", true, true).clicked() {
                    self.stop();
                }
                return;
            }
        }
        controls::tabs(
            ui,
            "voice-mode",
            &mut self.mode,
            &[t("Efekty", "Effects"), "AI · w-okada"],
        );
        self.setup(ui, en, true, real);
        if self.mode == 1 {
            ui.horizontal(|ui| {
                ui.label("127.0.0.1");
                ui.add(DragValue::new(self.port.get_or_insert(18888)).range(1..=65535));
            });
            ui.label(t(
                "Vyžaduje místní server w-okada s modelem. REST /test, 48 kHz, mono.",
                "Requires a local w-okada server with a loaded model. REST /test, 48 kHz mono.",
            ));
        } else {
            let r = ui.allocate_space(vec2(width, 30.)).1;
            for (i, (name, p, v)) in [
                (t("Hlubší", "Deep"), -4., -0.42),
                (t("Čistý", "Clean"), 0., 0.),
                (t("Jasný", "Bright"), 3., 0.4),
                (t("Vysoký", "High"), 6., 0.2),
            ]
            .into_iter()
            .enumerate()
            {
                let w = (width + 5.) / 4.;
                let rect =
                    Rect::from_min_size(r.min + vec2(i as f32 * w, 0.), vec2(w - 5., r.height()));
                if controls::choice(ui, rect, name, (self.pitch, self.tone) == (p, v)).clicked() {
                    self.pitch = p;
                    self.tone = v;
                }
            }
        }
        ui.add_enabled_ui(!self.mic.is_empty() && !self.output.is_empty(), |ui| {
            let r = ui.allocate_space(vec2(width, 34.)).1;
            if controls::button(ui, r, t("Spustit", "Start"), true, true).clicked() {
                self.message.clear();
                self.player = Some(self.start(true));
                ui.ctx().request_repaint();
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(RED, &self.message);
        }
        if self.mode == 0 {
            ui.add(
                Slider::new(&mut self.pitch, -9.0..=9.0)
                    .step_by(0.5)
                    .text(t("Půltóny", "Semitones")),
            );
            ui.add(
                Slider::new(&mut self.tone, -0.75..=0.75)
                    .step_by(0.05)
                    .text(t("Barva", "Tone")),
            );
            ui.colored_label(
                MUTED,
                t(
                    "AI potlačuje šum. Výšku a barvu mění zvukové efekty.",
                    "AI removes noise. Audio effects change pitch and tone.",
                ),
            );
        }
        routing(ui, en);
    }
}
pub fn routing(ui: &mut Ui, en: bool) {
    ui.colored_label(MUTED,tr(en,"Pro Discord či hry vyber zde CABLE Input a ve hře CABLE Output (vyžaduje VB-CABLE). Pro poslech použij sluchátka.","For Discord or games, choose CABLE Input here and CABLE Output in the game (requires VB-CABLE). Use headphones for monitoring."));
}
#[test]
fn effect_bounded() {
    let mut fx = Effect::new(-4., -0.45);
    let mut peak = 0f32;
    for _ in 0..25 {
        let mut signal = std::array::from_fn::<_, 480, _>(|i| ((i as f32) * 0.1309).sin() * 0.5);
        fx.process(&mut signal);
        for v in signal {
            assert!(v.is_finite() && v.abs() <= 1.);
            peak = peak.max(v.abs())
        }
    }
    assert!(peak > 0.00001);
}

#[test]
fn mock_voice_model_roundtrip() {
    use std::io::{BufRead, BufReader};
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let mock = thread::spawn(move || {
        let (mut s, _) = socket.accept().unwrap();
        let mut reader = BufReader::new(&s);
        let mut len = 0;
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some(size) = line.strip_prefix("Content-Length: ") {
                len = size.trim().parse().unwrap();
            }
        }
        let mut data = vec![0; len];
        reader.read_exact(&mut data).unwrap();
        let v: V = serde_json::from_slice(&data).unwrap();
        assert_eq!(v["timestamp"], 7);
        let out = json!({"changedVoiceBase64": v["buffer"]});
        write!(s, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{out}").unwrap();
    });
    let r = convert(port, &[0.5, -0.5, 0.], 7).unwrap();
    mock.join().unwrap();
    assert_eq!(r.len(), 3);
    assert!((r[0] - 0.5).abs() < 0.001 && r[1] < 0.);
}

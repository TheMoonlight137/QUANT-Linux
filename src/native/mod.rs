#[cfg(windows)]
include!("windows/mod.rs");

#[cfg(not(windows))]
mod linux {
    use crate::capture::*;
    use quant::engine::{self, Result, err};
    use std::collections::VecDeque;
    use std::io::{self, Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex, atomic::AtomicBool, atomic::Ordering, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    pub(crate) fn codec_id(encoder: &str) -> i32 {
        match encoder {
            "nvenc" => 1,
            "hevc" => 2,
            "amf" | "qsv" => 3,
            "cpu" => 4,
            _ => 0,
        }
    }

    // Replay ring and audio packet ring share the same model as the Windows encoder.
    #[derive(Clone)]
    struct Frame {
        ms: u64,
        /// Presentation timestamp in 90 kHz ticks relative to the first frame.
        pts: u64,
        key: bool,
        data: Arc<Vec<u8>>,
    }
    #[derive(Default)]
    struct Ring {
        items: VecDeque<Frame>,
        bytes: usize,
    }
    impl Ring {
        fn push(&mut self, frame: Frame, secs: usize, limit: usize) {
            let cutoff = frame.ms.saturating_sub(secs as u64 * 1000);
            let mut frame = frame;
            if frame.key
                && let Some(prev) = self.items.back()
                && prev.key
                && prev.data == frame.data
            {
                frame.data = prev.data.clone();
            }
            self.bytes += frame.data.len();
            self.items.push_back(frame);
            while self.items.front().is_some_and(|f| {
                !f.key
                    || self.bytes > limit
                    || (f.ms < cutoff
                        && self
                            .items
                            .iter()
                            .skip(1)
                            .find(|f| f.key)
                            .is_some_and(|k| k.ms <= cutoff))
            }) {
                self.bytes -= self.items.pop_front().unwrap().data.len();
            }
        }
    }
    #[derive(Default)]
    struct Audio {
        packets: VecDeque<(u64, Arc<[u8]>)>,
        next: u64,
        cap: usize,
    }
    struct Mixer(Arc<Mutex<Audio>>);
    impl Write for Mixer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            static SILENCE: std::sync::OnceLock<Arc<[u8]>> = std::sync::OnceLock::new();
            let pcm = if buf.len() == 7680 && buf.iter().all(|&b| b == 0) {
                SILENCE.get_or_init(|| Arc::from([0u8; 3840])).clone()
            } else {
                let mut pcm: Arc<[u8]> = if buf.len() == 7680 {
                    Arc::new([0u8; 3840])
                } else {
                    Arc::from(vec![0u8; buf.len() / 2])
                };
                for (dst, chunk) in Arc::get_mut(&mut pcm)
                    .unwrap()
                    .chunks_exact_mut(2)
                    .zip(buf.chunks_exact(4))
                {
                    let s = f32::from_le_bytes(chunk.try_into().unwrap());
                    dst.copy_from_slice(&((s * 32767.) as i16).to_le_bytes());
                }
                pcm
            };
            let mut ring = self.0.lock().unwrap();
            let t = ring.next;
            ring.next += 20;
            ring.packets.push_back((t, pcm));
            while ring.packets.len() > ring.cap {
                ring.packets.pop_front();
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    /// Continuous 48 kHz stereo s16 PCM for `from..to` ms, silence in gaps.
    fn pcm<'a>(packets: impl IntoIterator<Item = &'a (u64, Arc<[u8]>)>, from: u64, to: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity((to.saturating_sub(from) * 192) as usize);
        let mut cursor = from;
        for (ms, chunk) in packets {
            let ms = *ms;
            if ms + 20 <= cursor || ms >= to {
                continue;
            }
            if cursor < ms {
                out.resize(out.len() + ((ms - cursor) * 192) as usize, 0);
                cursor = ms;
            }
            let end = (ms + 20).min(to);
            out.extend_from_slice(
                &chunk[((cursor - ms) * 192) as usize..((end - ms) * 192) as usize],
            );
            cursor = end;
        }
        out
    }

    fn monitor_name(index: u32) -> Option<String> {
        let out = Command::new("hyprctl")
            .args(["monitors", "-j"])
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let list = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout).ok()?;
        list.get(index as usize)
            .and_then(|m| m["name"].as_str())
            .map(|s| s.to_owned())
            .or_else(|| Some(list.first()?.get("name")?.as_str()?.to_owned()))
    }
    fn monitor_name_fallback(index: u32) -> Option<String> {
        let out = Command::new("wf-recorder").arg("-L").output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let names: Vec<String> = text
            .lines()
            .filter_map(|l| l.split("Name:").nth(1))
            .map(|s| s.split_whitespace().next().unwrap_or("").to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        names
            .get(index as usize)
            .or_else(|| names.first())
            .cloned()
    }
    fn monitor_name_for(index: u32) -> Option<String> {
        monitor_name(index).or_else(|| monitor_name_fallback(index))
    }

    /// Incremental MPEG-TS -> Annex B H.264 frame demultiplexer for wf-recorder.
    struct TsParser {
        buf: Vec<u8>,
        video_pid: Option<u16>,
        cur: Vec<u8>,
        cur_pts: Option<u64>,
        base_pts: Option<u64>,
        last_ms: u64,
        fps: u64,
    }
    impl TsParser {
        fn new(fps: u32) -> Self {
            Self {
                buf: Vec::new(),
                video_pid: None,
                cur: Vec::new(),
                cur_pts: None,
                base_pts: None,
                last_ms: 0,
                fps: fps.max(1) as u64,
            }
        }
        fn flush(&mut self, out: &mut Vec<Frame>) {
            if self.cur.is_empty() {
                return;
            }
            let pts = self.cur_pts.unwrap_or_else(|| {
                let t = self.last_ms * 90000 / 1000;
                t
            });
            let base = *self.base_pts.get_or_insert(pts);
            let rel = pts.saturating_sub(base);
            let ms = (rel / 90) as u64;
            let data = std::mem::take(&mut self.cur);
            let key = is_keyframe(&data);
            let pts = if ms < self.last_ms {
                self.last_ms * 90
            } else {
                rel
            };
            let ms = pts / 90;
            self.last_ms = ms;
            out.push(Frame {
                ms,
                pts,
                key,
                data: Arc::new(data),
            });
            self.cur_pts = None;
        }
        fn feed(&mut self, input: &[u8], out: &mut Vec<Frame>) {
            self.buf.extend_from_slice(input);
            let mut off = 0usize;
            while off + 188 <= self.buf.len() {
                if self.buf[off] != 0x47 {
                    // Lost sync: find the next packet start.
                    if let Some(pos) = self.buf[off + 1..].iter().position(|&b| b == 0x47) {
                        off += 1 + pos;
                        continue;
                    } else {
                        off = self.buf.len();
                        break;
                    }
                }
                let pkt = &self.buf[off..off + 188];
                off += 188;
                let pid = ((pkt[1] as u16 & 0x1f) << 8) | pkt[2] as u16;
                let pusi = pkt[1] & 0x40 != 0;
                let afc = (pkt[3] >> 4) & 3;
                let mut start = 4usize;
                if afc & 2 != 0 {
                    let len = pkt[4] as usize;
                    start = 5 + len;
                }
                if start >= 188 || afc & 1 == 0 {
                    continue;
                }
                let payload = &pkt[start..];
                if pid == 0 || pid == 0x1000 || payload.is_empty() {
                    continue;
                }
                let payload = payload.to_vec();
                let is_pes_start = pusi
                    && payload.len() >= 9
                    && payload[0] == 0
                    && payload[1] == 0
                    && payload[2] == 1
                    && (0xE0..=0xEF).contains(&payload[3]);
                if is_pes_start {
                    if self.video_pid.is_none() {
                        self.video_pid = Some(pid);
                    }
                    if self.video_pid == Some(pid) {
                        self.flush(out);
                        let flags = payload[7];
                        let hlen = payload[8] as usize;
                        if flags & 0x80 != 0 && payload.len() >= 14 {
                            let pts = (((payload[9] >> 1) as u64 & 7) << 30)
                                | ((payload[10] as u64) << 22)
                                | (((payload[11] >> 1) as u64) << 15)
                                | ((payload[12] as u64) << 7)
                                | ((payload[13] >> 1) as u64);
                            self.cur_pts = Some(pts);
                        }
                        let pstart = 9 + hlen;
                        if pstart < payload.len() {
                            self.cur.extend_from_slice(&payload[pstart..]);
                        }
                    }
                    continue;
                }
                if self.video_pid == Some(pid) {
                    self.cur.extend_from_slice(&payload);
                }
            }
            if off > 0 {
                self.buf.drain(..off);
            }
        }
    }
    fn is_keyframe(data: &[u8]) -> bool {
        let mut i = 0;
        while i + 4 <= data.len() {
            let start = if data[i] == 0
                && data[i + 1] == 0
                && data[i + 2] == 1
            {
                3
            } else if i + 5 <= data.len()
                && data[i] == 0
                && data[i + 1] == 0
                && data[i + 2] == 0
                && data[i + 3] == 1
            {
                4
            } else {
                i += 1;
                continue;
            };
            let pos = i + start;
            if pos < data.len() {
                let nal = data[pos] & 0x1f;
                if nal == 5 {
                    return true;
                }
            }
            i = pos;
        }
        false
    }

    fn preset_name(preset: &str, nvenc: bool) -> &'static str {
        if nvenc {
            match preset {
                "fast" => "p1",
                "quality" => "p5",
                _ => "p4",
            }
        } else {
            match preset {
                // Keep the background replay buffer cheap on CPU-only systems.
                "fast" | "balanced" => "ultrafast",
                "quality" => "medium",
                _ => "ultrafast",
            }
        }
    }
    fn nvenc_available() -> bool {
        static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *AVAILABLE.get_or_init(|| {
            if !Path::new("/proc/driver/nvidia/version").exists() {
                return false;
            }
            Command::new(engine::tool("ffmpeg.exe"))
                .args(["-hide_banner", "-encoders"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains("h264_nvenc"))
        })
    }
    fn encoder_choice(cfg: &Options) -> (&'static str, bool) {
        match cfg.encoder.as_str() {
            "cpu" => ("libx264", false),
            _ if nvenc_available() => ("h264_nvenc", true),
            // nvenc / hevc / amf / qsv / auto fall back to H.264 software.
            _ => ("libx264", false),
        }
    }
    fn spawn_wf(cfg: &Options, mono: &str) -> Result<Child> {
        let fps = cfg.fps.max(1);
        let bitrate = cfg.bitrate.clamp(1, 150);
        let (codec, nvenc) = encoder_choice(cfg);
        let mut cmd = Command::new("wf-recorder");
        cmd.args(["-o", mono, "-c", codec, "-r", &fps.to_string()])
            .args(["-p", &format!("preset={}", preset_name(&cfg.preset, nvenc))])
            .args(["-p", "bf=0"])
            .args(["-p", &format!("g={fps}")])
            .args(["-p", "aud=1"])
            .args(["-p", &format!("b:v={bitrate}M")])
            .args(["-m", "mpegts", "-f", "/dev/stdout"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        cmd.spawn().map_err(|e| format!("ffmpeg: {e}"))
    }

    fn crc32_mpeg(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= (b as u32) << 24;
            for _ in 0..8 {
                crc = if crc & 0x8000_0000 != 0 {
                    (crc << 1) ^ 0x04C1_1DB7
                } else {
                    crc << 1
                };
            }
        }
        crc
    }
    fn psi_packet(pid: u16, section: &[u8]) -> [u8; 188] {
        let mut pkt = [0xFFu8; 188];
        pkt[0] = 0x47;
        pkt[1] = 0x40 | ((pid >> 8) as u8 & 0x1f);
        pkt[2] = pid as u8;
        pkt[3] = 0x10;
        pkt[4] = 0; // pointer_field
        let n = section.len().min(183);
        pkt[5..5 + n].copy_from_slice(&section[..n]);
        pkt
    }
    /// PAT and PMT for a single H.264 video stream on PID 0x100.
    fn ts_tables() -> Vec<[u8; 188]> {
        let mut pat = vec![0x00u8, 0xB0, 0x0D, 0x00, 0x01, 0xC1, 0x00, 0x00, 0x00, 0x01, 0xF0, 0x00];
        pat.extend_from_slice(&crc32_mpeg(&pat).to_be_bytes());
        let mut pmt = vec![
            0x02u8, 0xB0, 0x12, 0x00, 0x01, 0xC1, 0x00, 0x00, 0xE1, 0x00, 0xF0, 0x00, 0x1B, 0xE1,
            0x00, 0xF0, 0x00,
        ];
        pmt.extend_from_slice(&crc32_mpeg(&pmt).to_be_bytes());
        vec![psi_packet(0, &pat), psi_packet(0x1000, &pmt)]
    }
    /// Writes access units as a valid MPEG-TS stream with their original PTS.
    struct TsWriter {
        cc: u8,
        tables_written: bool,
    }
    impl TsWriter {
        fn new() -> Self {
            Self { cc: 0, tables_written: false }
        }
        fn write_tables(&mut self, out: &mut impl Write) -> io::Result<()> {
            if !self.tables_written {
                for t in ts_tables() {
                    out.write_all(&t)?;
                }
                self.tables_written = true;
            }
            Ok(())
        }
        fn write_frame(&mut self, out: &mut impl Write, f: &Frame) -> io::Result<()> {
            self.write_tables(out)?;
            let pts = (f.pts + 90_000) & 0x1_FFFF_FFFF;
            let header = [
                0x00u8,
                0x00,
                0x01,
                0xE0,
                0x00,
                0x00,
                0x80,
                0x80,
                0x05,
                (((pts >> 29) & 0x0e) as u8) | 0x21,
                ((pts >> 22) & 0xff) as u8,
                (((pts >> 14) & 0xfe) as u8) | 0x01,
                ((pts >> 7) & 0xff) as u8,
                (((pts << 1) & 0xfe) as u8) | 0x01,
            ];
            let mut data = Vec::with_capacity(14 + f.data.len());
            data.extend_from_slice(&header);
            data.extend_from_slice(&f.data);
            for (i, chunk) in data.chunks(184).enumerate() {
                let mut pkt = [0xFFu8; 188];
                pkt[0] = 0x47;
                pkt[1] = (if i == 0 { 0x40 } else { 0 }) | 0x01;
                pkt[2] = 0x00;
                let len = chunk.len();
                if len == 184 {
                    pkt[3] = 0x10 | (self.cc & 0x0f);
                    pkt[4..188].copy_from_slice(chunk);
                } else {
                    let af_len = 183 - len;
                    pkt[3] = 0x30 | (self.cc & 0x0f);
                    pkt[4] = af_len as u8;
                    if af_len > 0 {
                        pkt[5] = 0x00;
                        // remaining adaptation bytes stay 0xFF
                    }
                    let start = 5 + af_len;
                    pkt[start..start + len].copy_from_slice(chunk);
                }
                out.write_all(&pkt)?;
                self.cc = (self.cc + 1) & 0x0f;
            }
            Ok(())
        }
    }

    struct Rec {
        tx: mpsc::Sender<RecMsg>,
        done: thread::JoinHandle<Result<PathBuf>>,
        audio_at: u64,
    }
    enum RecMsg {
        Video(Frame),
        Audio(Vec<u8>),
        End(u64),
    }
    impl Rec {
        fn start(folder: PathBuf, cfg: Options, _fps: u32, origin: u64) -> Self {
            let (tx, rx) = mpsc::channel::<RecMsg>();
            let app = if cfg.name_app { front_app() } else { String::new() };
            let done = thread::spawn(move || {
                let name = format!("QUANT Recording {app}{}", stamp());
                let dir = folder.join("Recordings");
                let target = (1..)
                    .map(|i| {
                        dir.join(if i == 1 {
                            format!("{name}.mp4")
                        } else {
                            format!("{name} ({i}).mp4")
                        })
                    })
                    .find(|p| !p.exists() && !p.with_extension("mp4.part").exists())
                    .unwrap();
                let part = target.with_extension("mp4.part");
                let result = (|| -> Result<PathBuf> {
                    fs::create_dir_all(&dir).map_err(err)?;
                    let tmp = tempfile::tempdir().map_err(err)?;
                    let video = tmp.path().join("video.ts");
                    let audio = tmp.path().join("audio.pcm");
                    let mut vf = fs::File::create(&video).map_err(err)?;
                    let mut af = fs::File::create(&audio).map_err(err)?;
                    let mut writer = TsWriter::new();
                    let mut end = origin;
                    let sound = cfg.system || cfg.mic;
                    let mut saw_video = false;
                    let mut saw_audio = false;
                    for msg in rx {
                        match msg {
                            RecMsg::Video(f) => {
                                saw_video = true;
                                end = end.max(f.ms);
                                writer.write_frame(&mut vf, &f).map_err(err)?;
                            }
                            RecMsg::Audio(p) => {
                                saw_audio = true;
                                af.write_all(&p).map_err(err)?;
                            }
                            RecMsg::End(ms) => end = end.max(ms),
                        }
                    }
                    drop(vf);
                    drop(af);
                    if !saw_video {
                        return Err("warming".into());
                    }
                    let mut args: Vec<String> = vec![
                        "-hide_banner".into(),
                        "-loglevel".into(),
                        "error".into(),
                        "-y".into(),
                        "-i".into(),
                        video.to_string_lossy().into_owned(),
                    ];
                    if sound && saw_audio {
                        args.extend([
                            "-f".into(),
                            "s16le".into(),
                            "-ar".into(),
                            "48000".into(),
                            "-ac".into(),
                            "2".into(),
                            "-i".into(),
                            audio.to_string_lossy().into_owned(),
                            "-c:a".into(),
                            "aac".into(),
                            "-b:a".into(),
                            format!("{}k", cfg.audio_rate.clamp(96, 320)),
                        ]);
                    }
                    args.extend([
                        "-c:v".into(),
                        "copy".into(),
                        "-movflags".into(),
                        "+faststart".into(),
                        "-f".into(),
                        "mp4".into(),
                        part.to_string_lossy().into_owned(),
                    ]);
                    let out = engine::hidden(Command::new(engine::tool("ffmpeg.exe")))
                        .args(&args)
                        .output()
                        .map_err(err)?;
                    if !out.status.success() {
                        let msg = String::from_utf8_lossy(&out.stderr);
                        return Err(msg.lines().last().unwrap_or("writeFailed").to_owned());
                    }
                    fs::rename(&part, &target).map_err(err)?;
                    let _ = end;
                    Ok(target)
                })();
                if result.is_err() {
                    let _ = fs::remove_file(&part);
                }
                result
            });
            Self {
                tx,
                done,
                audio_at: origin,
            }
        }
        fn close(self, h: &Hub, end: u64) {
            let _ = self.tx.send(RecMsg::End(end));
            drop(self.tx);
            h.0.lock().unwrap().saving += 1;
            let hub = h.clone();
            let done = self.done;
            thread::spawn(move || {
                let result = done.join().unwrap_or_else(|_| Err("writeFailed".into()));
                report_save(&hub, &result);
                let mut s = hub.0.lock().unwrap();
                s.saving -= 1;
                match result {
                    Ok(path) => s.saved = Some(path),
                    Err(msg) => s.error = msg,
                }
            });
        }
    }

    struct Clip {
        frames: Vec<Frame>,
        audio: Vec<(u64, Arc<[u8]>)>,
        end: u64,
    }
    impl Clip {
        fn save(self, dir: &Path, cfg: &Options, name: &str) -> Result<PathBuf> {
            let dir = &dir.join("Clips");
            fs::create_dir_all(dir).map_err(err)?;
            let tmp_out = tempfile::Builder::new()
                .prefix(".quant-")
                .tempdir_in(dir)
                .map_err(err)?;
            let first = self.frames.first().ok_or("warming")?;
            let start = first.ms;
            let target = tmp_out.path().join(format!("QUANT Clip {name}.mp4"));
            let tmp = tempfile::tempdir().map_err(err)?;
            let video = tmp.path().join("video.ts");
            let audio = tmp.path().join("audio.pcm");
            {
                let mut vf = fs::File::create(&video).map_err(err)?;
                let mut writer = TsWriter::new();
                for f in &self.frames {
                    writer.write_frame(&mut vf, f).map_err(err)?;
                }
            }
            let sound = cfg.system || cfg.mic;
            let audio_bytes = if sound {
                pcm(&self.audio, start, self.end)
            } else {
                vec![]
            };
            let mut args: Vec<String> = vec![
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-y".into(),
                "-i".into(),
                video.to_string_lossy().into_owned(),
            ];
            if sound && !audio_bytes.is_empty() {
                fs::write(&audio, &audio_bytes).map_err(err)?;
                args.extend([
                    "-f".into(),
                    "s16le".into(),
                    "-ar".into(),
                    "48000".into(),
                    "-ac".into(),
                    "2".into(),
                    "-i".into(),
                    audio.to_string_lossy().into_owned(),
                    "-c:a".into(),
                    "aac".into(),
                    "-b:a".into(),
                    format!("{}k", cfg.audio_rate.clamp(96, 320)),
                ]);
            }
            args.extend([
                "-c:v".into(),
                "copy".into(),
                "-movflags".into(),
                "+faststart".into(),
                "-f".into(),
                "mp4".into(),
                target.to_string_lossy().into_owned(),
            ]);
            let out = engine::hidden(Command::new(engine::tool("ffmpeg.exe")))
                .args(&args)
                .output()
                .map_err(err)?;
            if !out.status.success() {
                let msg = String::from_utf8_lossy(&out.stderr);
                return Err(msg.lines().last().unwrap_or("writeFailed").to_owned());
            }
            drop(tmp);
            let result = engine::publish(&target, dir);
            drop(tmp_out);
            result
        }
    }

    /// Replay buffer and manual recording from one wf-recorder stream and the
    /// audio mixer. The video is demuxed from MPEG-TS and muxed with ffmpeg.
    pub(crate) fn run(
        h: &Hub,
        cfg: &Options,
        test: u32,
        mut switch: impl FnMut() -> bool,
    ) -> Result<()> {
        if test > 0 {
            return Err("testUnsupported".into());
        }
        let mono = monitor_name_for(cfg.monitor).ok_or("displayUnavailable")?;
        let mut child = spawn_wf(cfg, &mono)?;
        let stdout = child.stdout.take().ok_or("capture")?;
        let (tx, rx) = mpsc::channel::<Frame>();
        let fps = cfg.fps.max(1);
        let reader = thread::spawn(move || {
            let mut out = stdout;
            let mut parser = TsParser::new(fps);
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                match out.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut frames = Vec::new();
                        parser.feed(&buf[..n], &mut frames);
                        for f in frames {
                            if tx.send(f).is_err() {
                                return;
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let mut tail = Vec::new();
            parser.flush(&mut tail);
            for f in tail {
                let _ = tx.send(f);
            }
        });

        let audio = Arc::new(Mutex::new(Audio {
            cap: ((cfg.seconds + 1) * 50).min(cfg.memory * 64),
            ..Default::default()
        }));
        let alive = Arc::new(AtomicBool::new(false));
        let mut mic: Option<thread::JoinHandle<()>> = None;
        let mut t0 = Instant::now();
        let mut ring = Ring::default();
        let mut recorder = None::<Rec>;
        let mut got_frame = false;
        let sound = cfg.system || cfg.mic;

        let save_requested = |s: &mut Inner, ring: &Ring, audio: &Arc<Mutex<Audio>>, end: u64| {
            if s.clip && !ring.items.is_empty() {
                s.clip = false;
                s.saving += 1;
                let clip = Clip {
                    frames: ring.items.iter().cloned().collect(),
                    audio: audio.lock().unwrap().packets.iter().cloned().collect(),
                    end,
                };
                let folder = s.folder.clone();
                let app = if s.cfg.name_app { front_app() } else { String::new() };
                let opt = cfg.clone();
                let hub = h.clone();
                thread::spawn(move || {
                    let result = clip.save(&folder, &opt, &format!("{app}{}", stamp()));
                    report_save(&hub, &result);
                    let mut s = hub.0.lock().unwrap();
                    s.saving -= 1;
                    match result {
                        Ok(path) => {
                            s.saved = Some(path);
                            if s.cfg.sounds {
                                drop(s);
                                cues::play(Cue::Saved);
                            }
                        }
                        Err(msg) => s.error = msg,
                    }
                });
            }
        };

        let result = (|| -> Result<()> {
            loop {
                if h.0.lock().unwrap().stopping || switch() {
                    return Ok(());
                }
                match rx.recv_timeout(Duration::from_millis(40)) {
                    Ok(frame) => {
                        if !got_frame {
                            got_frame = true;
                            t0 = Instant::now();
                            if sound {
                                alive.store(true, Ordering::Relaxed);
                                let a = audio.clone();
                                let h2 = h.clone();
                                let live = alive.clone();
                                let config = cfg.clone();
                                mic = Some(thread::spawn(move || {
                                    let _ = crate::sound::stream(
                                        Mixer(a),
                                        &config,
                                        &live,
                                        || {
                                            let s = h2.0.lock().unwrap();
                                            (
                                                s.cfg.system,
                                                s.cfg.system_volume,
                                                s.cfg.mic,
                                                s.cfg.mic_volume,
                                            )
                                        },
                                        |id| {
                                            h2.0.lock()
                                                .unwrap()
                                                .mic_extra
                                                .get(id)
                                                .copied()
                                                .unwrap_or_default()
                                        },
                                    );
                                }));
                            }
                        }
                        let now = t0.elapsed().as_millis() as u64;
                        let (secs, cap, replay, recording) = {
                            let mut s = h.0.lock().unwrap();
                            s.frames += 1;
                            if s.frames > 0 {
                                s.recovering = false;
                            }
                            (
                                s.cfg.seconds,
                                s.cfg.memory,
                                s.replay || s.clip,
                                s.recording && s.active_revision == s.revision,
                            )
                        };
                        if recording && recorder.is_none() && frame.key {
                            let (folder, name_app) = {
                                let s = h.0.lock().unwrap();
                                (s.folder.clone(), s.cfg.name_app)
                            };
                            recorder = Some(Rec::start(
                                folder,
                                Options {
                                    name_app,
                                    ..cfg.clone()
                                },
                                cfg.fps,
                                frame.ms,
                            ));
                            let mut s = h.0.lock().unwrap();
                            if std::mem::take(&mut s.pending_start) && s.cfg.sounds {
                                cues::play(Cue::Start);
                            }
                        }
                        let mut failed = false;
                        if let Some(r) = &recorder {
                            failed |= r.tx.send(RecMsg::Video(frame.clone())).is_err();
                        }
                        let audio_bytes = if mic.is_some() {
                            let mut a = audio.lock().unwrap();
                            a.cap = ((secs + 1) * 50).min(cap * 1024 * 1024 / 3840 / 2);
                            a.packets.len() * 3840
                        } else {
                            0
                        };
                        if replay {
                            let limit = cap * 1024 * 1024;
                            ring.push(
                                frame,
                                if audio_bytes > 0 {
                                    secs.min(limit / 3840 / 2 / 50)
                                } else {
                                    secs
                                },
                                limit.saturating_sub(audio_bytes),
                            );
                        }
                        if let Some(r) = &mut recorder
                            && mic.is_some()
                        {
                            let a = audio.lock().unwrap();
                            if a.next > r.audio_at {
                                let block = pcm(&a.packets, r.audio_at, a.next);
                                r.audio_at = a.next;
                                failed |= r.tx.send(RecMsg::Audio(block)).is_err();
                            }
                        }
                        if recorder.is_some() && (!recording || failed) {
                            recorder.take().unwrap().close(h, now);
                            let mut s = h.0.lock().unwrap();
                            if failed {
                                s.recording = false;
                                s.stopping |= !s.replay;
                            }
                            if !s.recording {
                                s.since = None;
                            }
                        }
                        {
                            let mut s = h.0.lock().unwrap();
                            let end = t0.elapsed().as_millis() as u64;
                            let duration = ring
                                .items
                                .front()
                                .map_or(0, |f| end.saturating_sub(f.ms));
                            if s.active_revision == s.revision {
                                s.ready = if replay {
                                    duration >= 1000 && !ring.items.is_empty()
                                } else {
                                    s.frames > 0
                                };
                                s.native_buffer = Some((
                                    (duration as usize / 1000).min(secs),
                                    ring.bytes + audio_bytes,
                                ));
                                save_requested(&mut s, &ring, &audio, end);
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let recording = {
                            let s = h.0.lock().unwrap();
                            s.recording && s.active_revision == s.revision
                        };
                        if recorder.is_some() && !recording {
                            let end = t0.elapsed().as_millis() as u64;
                            recorder.take().unwrap().close(h, end);
                            let mut s = h.0.lock().unwrap();
                            if !s.recording {
                                s.since = None;
                            }
                        }
                        if !got_frame && t0.elapsed() > Duration::from_secs(4) {
                            let _ = child.try_wait();
                            return Err("No desktop frames".into());
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        if h.0.lock().unwrap().stopping || switch() {
                            return Ok(());
                        }
                        return Err("No desktop frames".into());
                    }
                }
            }
        })();
        let end = t0.elapsed().as_millis() as u64;
        let _ = child.kill();
        let _ = child.wait();
        let _ = reader.join();
        if let Some(r) = recorder.take() {
            r.close(h, end);
        }
        {
            let mut s = h.0.lock().unwrap();
            s.native_buffer = None;
            s.ready = false;
            if s.active_revision == s.revision {
                save_requested(&mut s, &ring, &audio, end);
            }
        }
        alive.store(false, Ordering::Relaxed);
        if let Some(t) = mic {
            let _ = t.join();
        }
        result
    }
    #[test]
    #[ignore = "captures the real desktop with wf-recorder"]
    fn linux_record_and_clip_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let h = Hub::default();
        let cfg = Options {
            encoder: "cpu".into(),
            fps: 30,
            bitrate: 4,
            seconds: 5,
            memory: 128,
            system: true,
            mic: false,
            sounds: false,
            cue_volume: 0,
            ..Default::default()
        };
        {
            let mut s = h.0.lock().unwrap();
            s.cfg = cfg.clone();
        }
        h.switch("record", dir.path().into()).unwrap();
        h.switch("replay", dir.path().into()).unwrap();
        let worker = h.clone();
        let cfg2 = cfg.clone();
        let t = thread::spawn(move || run(&worker, &cfg2, 0, || false));
        // Wait for the replay buffer and recording to produce frames.
        let start = Instant::now();
        loop {
            {
                let s = h.0.lock().unwrap();
                if s.frames > 70 && s.native_buffer.is_some_and(|v| v.0 >= 2) {
                    break;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(15), "no frames from wf-recorder");
            thread::sleep(Duration::from_millis(100));
        }
        h.switch("clip", std::path::PathBuf::new()).unwrap();
        let start = Instant::now();
        loop {
            {
                let s = h.0.lock().unwrap();
                if !s.clip && s.saving == 0 && s.saved.is_some() {
                    break;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(15), "clip did not save");
            thread::sleep(Duration::from_millis(100));
        }
        h.switch("record", std::path::PathBuf::new()).unwrap();
        let start = Instant::now();
        loop {
            let done = fs::read_dir(dir.path().join("Recordings"))
                .map(|entries| {
                    entries.flatten().any(|e| {
                        e.path().extension().is_some_and(|x| x == "mp4")
                    })
                })
                .unwrap_or(false);
            if done {
                break;
            }
            {
                let s = h.0.lock().unwrap();
                assert!(s.error.is_empty(), "recording failed: {}", s.error);
            }
            assert!(start.elapsed() < Duration::from_secs(15), "recording did not close");
            thread::sleep(Duration::from_millis(100));
        }
        {
            let mut s = h.0.lock().unwrap();
            s.stopping = true;
        }
        t.join().unwrap().unwrap();
        for folder in ["Clips", "Recordings"] {
            let dir = dir.path().join(folder);
            let files: Vec<_> = fs::read_dir(&dir)
                .unwrap_or_else(|_| panic!("missing {folder}"))
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "mp4"))
                .collect();
            assert!(!files.is_empty(), "no file in {folder}");
            for f in files {
                let probe = engine::hidden(Command::new(engine::tool("ffprobe.exe")))
                    .args([
                        "-v", "error", "-show_entries",
                        "stream=codec_name,codec_type,width,height:format=duration",
                        "-of", "json",
                    ])
                    .arg(&f)
                    .output()
                    .unwrap();
                let v: serde_json::Value = serde_json::from_slice(&probe.stdout).unwrap();
                let streams = v["streams"].as_array().unwrap();
                assert!(streams.iter().any(|s| s["codec_type"] == "video" && s["codec_name"] == "h264"), "{v}");
                assert!(streams.iter().any(|s| s["codec_type"] == "audio" && s["codec_name"] == "aac"), "{v}");
                let dur: f64 = v["format"]["duration"].as_str().unwrap().parse().unwrap();
                assert!(dur > 0.5, "{folder} too short: {dur}");
                println!("{folder}: {} {:.2}s", f.display(), dur);
            }
        }
    }

}

#[cfg(not(windows))]
pub(super) use linux::{codec_id, run};

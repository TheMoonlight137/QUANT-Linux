#[cfg(windows)]
include!("platform/windows/sound.rs");

#[cfg(not(windows))]
mod linux {
    use super::super::capture::Options;
    use serde_json::Value;
    use std::{
        collections::VecDeque,
        io::{Read, Write},
        process::{Child, Command, Stdio},
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    type Res<T> = Result<T, Box<dyn std::error::Error>>;

    fn pactl() -> Vec<Value> {
        let Ok(out) = Command::new("pactl")
            .args(["-f", "json", "list", "sinks"])
            .output()
        else {
            return vec![];
        };
        let _ = out;
        vec![]
    }
    fn list(kind: &str) -> Vec<Value> {
        Command::new("pactl")
            .args(["-f", "json", "list", kind])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
    }
    /// (device id, human name, is_microphone)
    pub fn devices() -> Vec<(String, String, bool)> {
        let mut list_out = Vec::new();
        for s in list("sinks") {
            let (Some(name), Some(desc)) = (s["name"].as_str(), s["description"].as_str()) else {
                continue;
            };
            list_out.push((name.to_owned(), desc.to_owned(), false));
        }
        for s in list("sources") {
            let (Some(name), Some(desc)) = (s["name"].as_str(), s["description"].as_str()) else {
                continue;
            };
            if name.ends_with(".monitor") || desc.starts_with("Monitor of ") {
                continue;
            }
            list_out.push((name.to_owned(), desc.to_owned(), true));
        }
        list_out
    }
    fn monitor_source(id: &str) -> String {
        if id.is_empty() {
            return "@DEFAULT_MONITOR@".into();
        }
        if id.ends_with(".monitor") {
            return id.into();
        }
        for s in list("sinks") {
            if s["name"].as_str() == Some(id) {
                if let Some(m) = s["monitor_source"].as_str() {
                    return m.into();
                }
            }
        }
        format!("{id}.monitor")
    }
    fn source_id(id: &str) -> String {
        if id.is_empty() {
            "@DEFAULT_SOURCE@".into()
        } else {
            id.into()
        }
    }

    // The quietest nonzero f32 sample is already above full scale after
    // 920 dB. Bound the exponent, preserving silence even at huge settings.
    #[derive(Clone, Copy)]
    pub struct MicGain(f64);
    impl MicGain {
        pub fn new(db: f32) -> Self {
            let db = if db.is_finite() {
                db.clamp(0., 920.)
            } else {
                0.
            };
            Self(10_f64.powf(f64::from(db) / 20.))
        }
        pub fn sample(self, x: f32) -> f32 {
            if !x.is_finite() {
                return 0.;
            }
            if self.0 == 1. {
                return x;
            }
            let y = f64::from(x) * self.0;
            // A soft knee limits the boosted mic before adding any system sound
            // or scaling by the independent listening volume.
            let excess = y.abs() - 0.75;
            if excess <= 0. {
                return y as f32;
            }
            (y.signum() * (1. - 0.25 / (1. + 4. * excess))) as f32
        }
    }

    struct Reader {
        id: String,
        child: Child,
        buf: Arc<Mutex<VecDeque<f32>>>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }
    impl Reader {
        fn open(id: String, device: String) -> Res<Self> {
            let mut child = Command::new("pw-cat")
                .args([
                    "--record", "--raw", "--format", "f32", "--rate", "48000", "--channels", "2",
                    "--target",
                ])
                .arg(&device)
                .arg("-")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let mut stdout = child.stdout.take().ok_or("pw-cat stdout")?;
            let buf = Arc::new(Mutex::new(VecDeque::<f32>::with_capacity(96000)));
            let stop = Arc::new(AtomicBool::new(false));
            let b = buf.clone();
            let s = stop.clone();
            let handle = thread::spawn(move || {
                let mut raw = [0u8; 1920 * 4];
                while !s.load(Ordering::Relaxed) {
                    let n = match stdout.read(&mut raw) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    };
                    if n % 4 != 0 {
                        continue;
                    }
                    let mut q = b.lock().unwrap();
                    for chunk in raw[..n].chunks_exact(4) {
                        q.push_back(f32::from_le_bytes(chunk.try_into().unwrap()));
                    }
                    let excess = q.len().saturating_sub(96000);
                    q.drain(..excess);
                }
            });
            Ok(Self {
                id,
                child,
                buf,
                stop,
                handle: Some(handle),
            })
        }
        fn pop_into(&self, dst: &mut [f32]) -> usize {
            let mut q = self.buf.lock().unwrap();
            let mut n = 0;
            for slot in dst.iter_mut() {
                if let Some(v) = q.pop_front() {
                    *slot = v;
                    n += 1;
                } else {
                    *slot = 0.;
                }
            }
            n
        }
    }
    impl Drop for Reader {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn mix_into(dst: &mut [f32], samples: &mut VecDeque<f32>, gain: f32, boost: MicGain) {
        for value in dst {
            let Some(sample) = samples.pop_front() else {
                break;
            };
            *value += boost.sample(sample) * gain;
        }
    }

    /// Mix system loopback and microphone as stereo float PCM at 48 kHz.
    pub fn stream(
        mut pipe: impl Write,
        cfg: &Options,
        alive: &AtomicBool,
        levels: impl Fn() -> (bool, u16, bool, u16),
        mic_extra: impl Fn(&str) -> f32,
    ) -> Res<()> {
        let start = Instant::now();
        let mut sources: [Option<Reader>; 2] = [None, None];
        let mut out = [0u8; 7680];
        let mut count = 0u64;
        while alive.load(Ordering::Relaxed) {
            let (system, output, mic, voice) = levels();
            let wanted = [
                (0, system, &cfg.output_device),
                (1, mic, &cfg.mic_device),
            ];
            for (index, on, device) in wanted {
                let device = if index == 0 {
                    monitor_source(device)
                } else {
                    source_id(device)
                };
                if !on {
                    sources[index] = None;
                    continue;
                }
                if sources[index]
                    .as_ref()
                    .is_none_or(|r| r.id != device)
                {
                    sources[index] = Some(Reader::open(device, match index {
                        0 => monitor_source(&cfg.output_device),
                        _ => source_id(&cfg.mic_device),
                    })?);
                }
            }
            let ticks = start.elapsed().as_millis() as u64 / 20;
            while count < ticks {
                let mut mixed = [0f32; 1920];
                if let Some(r) = &sources[0] {
                    let mut tmp = [0f32; 1920];
                    r.pop_into(&mut tmp);
                    let gain = output as f32 / 100.;
                    for (dst, s) in mixed.iter_mut().zip(tmp) {
                        *dst += s * gain;
                    }
                }
                if let Some(r) = &sources[1] {
                    let mut tmp = [0f32; 1920];
                    r.pop_into(&mut tmp);
                    let gain = voice as f32 / 100.;
                    let boost = MicGain::new(mic_extra(&r.id));
                    for (dst, s) in mixed.iter_mut().zip(tmp) {
                        *dst += boost.sample(s) * gain;
                    }
                }
                for (dst, s) in out.chunks_exact_mut(4).zip(mixed) {
                    dst.copy_from_slice(&s.clamp(-1., 1.).to_le_bytes())
                }
                if let Err(e) = pipe.write_all(&out) {
                    if e.kind() == std::io::ErrorKind::BrokenPipe {
                        return Ok(());
                    }
                    return Err(e.into());
                }
                count += 1;
            }
            thread::sleep(
                (start + Duration::from_millis((count + 1) * 20))
                    .saturating_duration_since(Instant::now()),
            );
        }
        Ok(())
    }

    // Stereo PCM16 blocks for a paired phone, independent of the recorder.
    pub fn speaker(alive: &AtomicBool, mut send: impl FnMut(&[u8])) -> Res<()> {
        let mut device = Reader::open(
            "@DEFAULT_MONITOR@".into(),
            monitor_source(""),
        )?;
        let mut samples = VecDeque::<f32>::with_capacity(9600);
        let mut bytes = Vec::with_capacity(7680);
        while alive.load(Ordering::SeqCst) {
            let mut tmp = [0f32; 960];
            device.pop_into(&mut tmp);
            samples.extend(tmp);
            while samples.len() >= 3840 {
                bytes.clear();
                for sample in samples.drain(..3840) {
                    bytes.extend(((sample.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
                }
                send(&bytes);
            }
            thread::sleep(Duration::from_millis(8));
        }
        Ok(())
    }

    // Interleaved stereo f32 at 48 kHz from one microphone until `alive` turns false.
    pub fn microphone(
        id: &str,
        alive: &AtomicBool,
        mut each: impl FnMut(&mut VecDeque<f32>),
    ) -> Res<()> {
        let src = source_id(id);
        let device = Reader::open(src.clone(), src)?;
        let mut q = VecDeque::<f32>::with_capacity(9600);
        while alive.load(Ordering::Relaxed) {
            let mut tmp = [0f32; 960];
            device.pop_into(&mut tmp);
            q.extend(tmp);
            let excess = q.len().saturating_sub(48000);
            q.drain(..excess);
            each(&mut q);
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn mixes_voice_with_system_and_mutes_independently() {
            let mut frame = [0.; 4];
            super::mix_into(
                &mut frame,
                &mut [0.5, -0.5, 0.2, 0.2].into(),
                0.5,
                super::MicGain::new(0.),
            );
            super::mix_into(
                &mut frame,
                &mut [0.25, 0.25].into(),
                1.,
                super::MicGain::new(0.),
            );
            super::mix_into(
                &mut frame,
                &mut [1., 1., 1., 1.].into(),
                0.,
                super::MicGain::new(0.),
            );
            assert_eq!(frame, [0.5, 0., 0.1, 0.1]);
        }
    }
}
#[cfg(not(windows))]
pub use linux::*;

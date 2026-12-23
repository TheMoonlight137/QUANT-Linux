use super::capture::Options;
use std::{
    collections::VecDeque,
    io::Write,
    thread,
    time::{Duration, Instant},
};
use wasapi::{
    AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode,
    WaveFormat,
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;
struct Com;
impl Com {
    fn open() -> Res<Self> {
        wasapi::initialize_mta().ok()?;
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { wasapi::deinitialize() }
    }
}

pub fn devices() -> Vec<(String, String, bool)> {
    let mut list = Vec::new();
    let Ok(_com) = Com::open() else { return list };
    let Ok(api) = DeviceEnumerator::new() else {
        return list;
    };
    for (dir, mic) in [(Direction::Render, false), (Direction::Capture, true)] {
        if let Ok(devices) = api.get_device_collection(dir) {
            for i in 0..devices.get_nbr_devices().unwrap_or(0) {
                if let Ok(d) = devices.get_device_at_index(i)
                    && let (Ok(id), Ok(name)) = (d.get_id(), d.get_friendlyname())
                {
                    list.push((id, name, mic))
                }
            }
        }
    }
    list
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
struct Input {
    id: String,
    boost: MicGain,
    reader: AudioCaptureClient,
    client: AudioClient,
    samples: VecDeque<f32>,
    raw: Vec<u8>,
    gain: f32,
}
impl Input {
    fn open(id: &str, direction: Direction, volume: u16) -> Res<Self> {
        let e = DeviceEnumerator::new()?;
        let d = if id.is_empty() {
            e.get_default_device(direction)?
        } else {
            e.get_device(id)?
        };
        if d.get_direction() != direction {
            return Err("Invalid audio endpoint".into());
        }
        let mut client = d.get_iaudioclient()?;
        let fmt = WaveFormat::new(32, 32, SampleType::Float, 48000, 2, None);
        client.initialize_client(
            &fmt,
            Direction::Capture,
            StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: 1_000_000,
            },
            None,
        )?;
        let reader = client.get_audiocaptureclient()?;
        let raw = vec![0; client.get_buffer_size()? as usize * 8];
        client.start_stream()?;
        Ok(Self {
            id: d.get_id()?,
            boost: MicGain::new(0.),
            client,
            reader,
            gain: volume as f32 / 100.,
            raw,
            samples: VecDeque::with_capacity(12000),
        })
    }
    fn poll(&mut self) -> Res<()> {
        while self.reader.get_next_packet_size()?.unwrap_or(0) > 0 {
            let (n, meta) = self.reader.read_from_device(&mut self.raw)?;
            if n == 0 {
                break;
            }
            if meta.flags.silent {
                self.samples.resize(self.samples.len() + n as usize * 2, 0.)
            } else {
                self.samples.extend(
                    self.raw[..n as usize * 8]
                        .chunks_exact(4)
                        .map(|p| f32::from_le_bytes(p.try_into().unwrap())),
                )
            }
        }
        let excess = self.samples.len().saturating_sub(9600);
        self.samples.drain(..excess);
        Ok(())
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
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
// Drive both endpoints from the same clock, including when a silent loopback device sends no packets.
pub fn stream(
    mut pipe: impl Write,
    cfg: &Options,
    alive: &std::sync::atomic::AtomicBool,
    levels: impl Fn() -> (bool, u16, bool, u16),
    mic_extra: impl Fn(&str) -> f32,
) -> Res<()> {
    let _com = Com::open()?;
    let mut inputs: [Option<Input>; 2] = [None, None];
    let start = Instant::now();
    let mut count = 0u64;
    let mut out = [0u8; 7680];
    while alive.load(std::sync::atomic::Ordering::Relaxed) {
        let (system, output, mic, voice) = levels();
        for (index, on, gain, device, direction) in [
            (0, system, output, &cfg.output_device, Direction::Render),
            (1, mic, voice, &cfg.mic_device, Direction::Capture),
        ] {
            if !on {
                inputs[index] = None;
                continue;
            }
            if inputs[index].is_none() {
                inputs[index] = Some(Input::open(device, direction, gain)?);
            }
            if let Some(input) = &mut inputs[index] {
                input.gain = gain as f32 / 100.;
                if direction == Direction::Capture {
                    input.boost = MicGain::new(mic_extra(&input.id));
                }
                input.poll()?;
            }
        }
        let ticks = start.elapsed().as_millis() as u64 / 20;
        while count < ticks {
            let mut mixed = [0f32; 1920];
            for i in inputs.iter_mut().flatten() {
                mix_into(&mut mixed, &mut i.samples, i.gain, i.boost);
            }
            for (dst, s) in out.chunks_exact_mut(4).zip(mixed) {
                dst.copy_from_slice(&s.clamp(-1., 1.).to_le_bytes())
            }
            // FFmpeg may close stdin first when the display changes. Let the supervisor read its diagnostic.
            if let Err(e) = pipe.write_all(&out) {
                if e.kind() == std::io::ErrorKind::BrokenPipe
                    || matches!(e.raw_os_error(), Some(232 | 233))
                {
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
    #[test]
    #[ignore = "requires a Windows playback endpoint"]
    fn open_loopback_without_reading() {
        let _com = super::Com::open().unwrap();
        let _device = super::Input::open("", wasapi::Direction::Render, 100).unwrap();
    }
}

// Stereo PCM16 blocks for a paired phone, independent of the recorder.
pub fn speaker(alive: &std::sync::atomic::AtomicBool, mut send: impl FnMut(&[u8])) -> Res<()> {
    let _com = Com::open()?;
    let mut device = Input::open("", Direction::Render, 100)?;
    let mut bytes = Vec::with_capacity(7680);
    while alive.load(std::sync::atomic::Ordering::SeqCst) {
        device.poll()?;
        while device.samples.len() >= 3840 {
            bytes.clear();
            for sample in device.samples.drain(..3840) {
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
    alive: &std::sync::atomic::AtomicBool,
    mut each: impl FnMut(&mut VecDeque<f32>),
) -> Res<()> {
    let _com = Com::open()?;
    let mut device = Input::open(id, Direction::Capture, 100)?;
    while alive.load(std::sync::atomic::Ordering::Relaxed) {
        device.poll()?;
        each(&mut device.samples);
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

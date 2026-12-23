//! Short original PCM cues. Each buffer lives until the process exits.
use std::{
    f32::consts::TAU,
    sync::{
        OnceLock,
        atomic::{AtomicU8, Ordering::Relaxed},
    },
};
#[cfg(windows)]
#[link(name = "winmm")]
unsafe extern "system" {
    fn PlaySoundW(sound: *const u8, module: usize, flags: u32) -> i32;
}
#[derive(Copy, Clone)]
pub enum Cue {
    Start,
    Stop,
    Saved,
}
const NOTES: [&[(f32, f32)]; 3] = [
    &[(0., 523.25), (0.083, 784.)],
    &[(0., 784.), (0.10, 392.)],
    &[(0., 784.), (0.054, 1046.5), (0.15, 1318.51)],
];
fn synth(notes: &[(f32, f32)], volume: u8) -> Vec<u8> {
    const RATE: u32 = 24000;
    let frames = ((notes.last().unwrap().0 + 0.24) * RATE as f32) as u32;
    let mut wave = Vec::with_capacity(44 + frames as usize * 2);
    wave.extend(b"RIFF");
    wave.extend((36 + frames * 2).to_le_bytes());
    wave.extend(b"WAVEfmt ");
    wave.extend(16u32.to_le_bytes());
    wave.extend([1, 0, 1, 0]);
    wave.extend(RATE.to_le_bytes());
    wave.extend((2 * RATE).to_le_bytes());
    wave.extend([2, 0, 16, 0]);
    wave.extend(b"data");
    wave.extend((frames * 2).to_le_bytes());
    for i in 0..frames {
        let mut sample = 0.;
        for &(start, hz) in notes {
            let t = i as f32 / RATE as f32 - start;
            if !(0.0..0.24).contains(&t) {
                continue;
            }
            let env = (t / 0.006).min(1.) * (-17. * t).exp() * ((0.24 - t) * 50.).min(1.);
            let p = TAU * hz * t + 0.28 * (1. - (-42. * t).exp());
            sample += env * (p.sin() + 0.16 * (p * 2.005).sin() + 0.07 * (p * 3.01).sin());
        }
        wave.extend(((sample * 62. * volume as f32) as i16).to_le_bytes());
    }
    wave
}
static VOLUME: AtomicU8 = AtomicU8::new(100);
pub fn volume(percent: u8) {
    VOLUME.store(percent.min(100), Relaxed);
}
pub fn play(cue: Cue) {
    let volume = VOLUME.load(Relaxed);
    if cfg!(test) || volume == 0 {
        return;
    }
    // Windows reads the buffer while it plays, so a bank is never freed. There
    // are at most ten, one per volume step in use.
    static BANKS: [OnceLock<[Vec<u8>; 3]>; 10] = [const { OnceLock::new() }; 10];
    let step = volume.div_ceil(10);
    let bank = BANKS[step as usize - 1].get_or_init(|| NOTES.map(|n| synth(n, step * 10)));
    // SND_MEMORY | SND_ASYNC | SND_NODEFAULT. No file access or system volume changes.
    #[cfg(windows)]
    unsafe {
        PlaySoundW(bank[cue as usize].as_ptr(), 0, 0x0007);
    }
    #[cfg(not(windows))]
    {
        // Play the short in-memory WAV through PipeWire/PulseAudio.
        let bytes = &bank[cue as usize];
        let name = match cue {
            Cue::Start => "start",
            Cue::Stop => "stop",
            Cue::Saved => "saved",
        };
        let path = std::env::temp_dir().join(format!("quant-cue-{name}.wav"));
        if std::fs::write(&path, bytes).is_ok() {
            for player in ["pw-play", "paplay", "aplay"] {
                let mut cmd = std::process::Command::new(player);
                if player == "aplay" {
                    cmd.arg("-q");
                }
                if cmd
                    .arg(&path)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .is_ok()
                {
                    return;
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn short_distinct_cues() {
        let bank = super::NOTES.map(|n| super::synth(n, 100));
        for (i, w) in bank.iter().enumerate() {
            assert_eq!(&w[..4], b"RIFF");
            assert_eq!(
                u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize,
                w.len() - 44
            );
            assert!(!bank[..i].contains(w));
            let peak = w[44..]
                .chunks_exact(2)
                .map(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs())
                .max()
                .unwrap();
            assert!((2000..18000).contains(&peak));
            assert!(w.len() < 24000);
        }
    }
}

use crate::engine::{Job, Result, check, err, run, tool};
pub use crate::split::separate;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};

fn ff(src: &Path, dir: &Path) -> Command {
    let mut c = Command::new(tool("ffmpeg.exe"));
    c.current_dir(dir)
        .args(["-nostdin", "-v", "error", "-y", "-i"])
        .arg(src);
    c
}
fn probe(src: &Path, dir: &Path, cancel: &AtomicBool) -> Result<(f64, bool)> {
    let mut c = Command::new(tool("ffprobe.exe"));
    let file = dir.join("probe.json");
    c.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration:stream=codec_type",
        "-of",
        "json",
        "-o",
    ])
    .arg(&file)
    .arg(src);
    run(c, dir, cancel)?;
    let data: serde_json::Value =
        serde_json::from_slice(&fs::read(file).map_err(err)?).map_err(err)?;
    let duration = data["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.)
        .ok_or("Missing video duration")?;
    let audio = data["streams"]
        .as_array()
        .is_some_and(|s| s.iter().any(|t| t["codec_type"] == "audio"));
    Ok((duration, audio))
}

// Weight motion and edges in each column. A dead zone and bounded pan keep HUD flicker from moving the crop.
fn focal(frame: &[u8], prev: &[u8], last: f64) -> f64 {
    let mut total = 0.;
    let mut sum = 0.;
    for y in 4..50 {
        for x in 3..93 {
            let i = y * 96 + x;
            let motion = frame[i].abs_diff(prev[i]).saturating_sub(12) as f64;
            let edge = frame[i].abs_diff(frame[i - 1]) as f64;
            let weight = motion.min(100.).powi(2) + edge * 2.;
            sum += weight * x as f64 / 95.;
            total += weight;
        }
    }
    let target = if total > 1. { sum / total } else { 0.5 };
    if (target - last).abs() < 0.04 {
        last
    } else {
        last + ((target - last) * 0.55).clamp(-0.15, 0.15)
    }
}
fn track(src: &Path, dir: &Path, cancel: &AtomicBool) -> Result<bool> {
    let raw = dir.join("analysis.gray");
    let mut c = ff(src, dir);
    c.args([
        "-an",
        "-vf",
        "fps=2,scale=96:54,format=gray",
        "-f",
        "rawvideo",
    ])
    .arg(&raw);
    run(c, dir, cancel)?;
    let mut input = fs::File::open(raw).map_err(err)?;
    let mut prev = [0; 96 * 54];
    let mut frame = prev;
    if input.read_exact(&mut prev).is_err() {
        return Ok(false);
    }
    let mut script = std::io::BufWriter::new(fs::File::create(dir.join("pan.txt")).map_err(err)?);
    let mut last = 0.5;
    let mut n = 0;
    while input.read_exact(&mut frame).is_ok() {
        check(cancel)?;
        let next = focal(&frame, &prev, last);
        for step in 1..=12 {
            let x = last + (next - last) * step as f64 / 12.;
            writeln!(
                script,
                "{:.6} crop@follow x 'clip(iw*{:.5}-ow/2,0,iw-ow)';",
                n as f64 / 24.,
                x
            )
            .map_err(err)?;
            n += 1;
        }
        last = next;
        prev = frame;
    }
    script.flush().map_err(err)?;
    Ok(n > 0)
}
pub(crate) fn video(job: &Job, dir: &Path, stem: &str, cancel: &AtomicBool) -> Result<PathBuf> {
    let src = Path::new(&job.source);
    let file = dir.join(format!("{stem} - {}.mp4", job.kind));
    if job.kind == "reframe" {
        let pan = job.option == "auto" && track(src, dir, cancel)?;
        let prefix = if pan { "sendcmd=f=pan.txt," } else { "" };
        let vf = format!(
            "{}crop@follow=w='trunc(min(iw,ih*9/16)/2)*2':h='trunc(min(ih,iw*16/9)/2)*2',scale=1080:1920:flags=bicubic,setsar=1",
            prefix
        );
        let mut c = ff(src, dir);
        c.args([
            "-map",
            "0:v:0",
            "-map",
            "0:a:0?",
            "-vf",
            &vf,
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "19",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
        ])
        .arg(&file);
        run(c, dir, cancel)?;
        return Ok(file);
    }
    let limit = job
        .option
        .parse::<u64>()
        .ok()
        .filter(|v| (1..=4096).contains(v))
        .ok_or("1–4096 MB")?
        * 1_000_000;
    let (duration, audio) = probe(src, dir, cancel)?;
    let total = limit as f64 * 7.72 / duration;
    let sound = if audio {
        (total * 0.15).clamp(32000., 160000.)
    } else {
        0.
    };
    let mut rate = (total - sound).min(80_000_000.);
    for _ in 0..3 {
        if rate < 45000. {
            break;
        }
        let edge = if rate < 250000. {
            426
        } else if rate < 650000. {
            854
        } else if rate < 1600000. {
            1280
        } else if rate < 4500000. {
            1920
        } else {
            3840
        };
        let vf = format!(
            "scale=w='min(iw,{edge})':h='min(ih,{edge})':force_original_aspect_ratio=decrease:force_divisible_by=2"
        );
        for pass in ["1", "2"] {
            let mut c = ff(src, dir);
            c.args([
                "-map",
                "0:v:0",
                "-vf",
                &vf,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-pix_fmt",
                "yuv420p",
                "-b:v",
                &format!("{rate:.0}"),
                "-pass",
                pass,
                "-passlogfile",
                "fit",
            ]);
            if pass == "1" {
                c.args(["-an", "-f", "null", "-"]);
            } else {
                if audio {
                    c.args([
                        "-map",
                        "0:a:0",
                        "-c:a",
                        "aac",
                        "-ac",
                        "2",
                        "-b:a",
                        &format!("{sound:.0}"),
                    ]);
                }
                c.args(["-movflags", "+faststart"]).arg(&file);
            }
            run(c, dir, cancel)?;
        }
        let actual = fs::metadata(&file).map_err(err)?.len();
        if actual <= limit {
            return Ok(file);
        }
        rate = rate * 0.95 * limit as f64 / actual as f64;
    }
    Err("fit-limit".into())
}

#[derive(Default)]
pub struct Scan {
    pub groups: Vec<(bool, Vec<PathBuf>)>,
    pub skipped: usize,
    pub checked: usize,
}
fn digest(p: &Path, cancel: &AtomicBool) -> Result<[u8; 32]> {
    let mut f = fs::File::open(p).map_err(err)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    loop {
        check(cancel)?;
        let n = f.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().into())
}
struct Print {
    bits: Vec<u64>,
    gray: Vec<u8>,
    duration: f64,
}
impl Print {
    fn similar(&self, other: &Self) -> bool {
        self.bits.len() == other.bits.len()
            && (self.duration - other.duration).abs() <= 0.6
            && self
                .bits
                .iter()
                .zip(&other.bits)
                .all(|(a, b)| (a ^ b).count_ones() <= 8)
            && self
                .gray
                .iter()
                .zip(&other.gray)
                .map(|(a, b)| a.abs_diff(*b) as usize)
                .sum::<usize>()
                <= self.gray.len() * 13
    }
}
fn fingerprint(p: &Path, dir: &Path, cancel: &AtomicBool) -> Result<Option<Print>> {
    let ext = p
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let (gray, duration) = match ext.as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "bmp" => {
            let im = crate::pictures::read(p)?;
            (
                im.resize_exact(9, 8, image::imageops::FilterType::Triangle)
                    .into_luma8()
                    .into_raw(),
                0.,
            )
        }
        "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v" => {
            let (seconds, _) = probe(p, dir, cancel)?;
            // Seek directly to three frames instead of decoding every frame of a recording.
            let mut c = Command::new(tool("ffmpeg.exe"));
            c.current_dir(dir).args(["-nostdin", "-v", "error", "-y"]);
            for fraction in [0.16, 0.5, 0.84] {
                c.args([
                    "-ss",
                    &format!("{:.6}", seconds * fraction),
                    "-threads",
                    "2",
                    "-i",
                ])
                .arg(p);
            }
            for i in 0..3 {
                c.args([
                    "-map",
                    &format!("{i}:v:0"),
                    "-vf",
                    "scale=9:8:flags=area,format=gray",
                    "-frames:v",
                    "1",
                    "-f",
                    "rawvideo",
                ])
                .arg(format!("{i}.gray"));
            }
            run(c, dir, cancel)?;
            let mut gray = Vec::with_capacity(216);
            for i in 0..3 {
                gray.extend(fs::read(dir.join(format!("{i}.gray"))).map_err(err)?);
            }
            if gray.len() != 216 {
                return Err("frames".into());
            }
            (gray, seconds)
        }
        _ => return Ok(None),
    };
    let bits = gray
        .chunks_exact(72)
        .map(|f| {
            f.chunks_exact(9)
                .flat_map(|r| r.windows(2))
                .fold(0u64, |bits, p| (bits << 1) | u64::from(p[0] > p[1]))
        })
        .collect();
    Ok(Some(Print {
        bits,
        gray,
        duration,
    }))
}
pub fn duplicates(root: &Path, near: bool, cancel: &AtomicBool) -> Result<Scan> {
    use std::collections::{BTreeMap, HashMap};
    if !root.is_dir() {
        return Err("Folder".into());
    }
    let mut todo = vec![root.to_owned()];
    let mut report = Scan::default();
    let mut sizes = BTreeMap::<u64, Vec<PathBuf>>::new();
    while let Some(dir) = todo.pop() {
        check(cancel)?;
        let Ok(entries) = fs::read_dir(dir) else {
            report.skipped += 1;
            continue;
        };
        for item in entries {
            check(cancel)?;
            let Ok(entry) = item else {
                report.skipped += 1;
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                report.skipped += 1;
                continue;
            };
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & (0x400 | 0x1000) != 0 {
                    report.skipped += 1;
                    continue;
                }
            }
            #[cfg(not(windows))]
            {
                let hidden = entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with('.');
                if hidden || entry.file_type().map(|t| t.is_symlink()).unwrap_or(false) {
                    report.skipped += 1;
                    continue;
                }
            }
            if meta.is_dir() {
                todo.push(entry.path())
            } else if meta.is_file() && meta.len() > 0 {
                sizes.entry(meta.len()).or_default().push(entry.path());
                report.checked += 1;
            }
        }
    }
    let tmp = tempfile::tempdir().map_err(err)?;
    let mut visual: Vec<(Print, Vec<PathBuf>)> = vec![];
    for (_, files) in sizes.into_iter().rev() {
        let mut exact = HashMap::<[u8; 32], Vec<PathBuf>>::new();
        if files.len() > 1 {
            for p in files {
                match digest(&p, cancel) {
                    Ok(h) => exact.entry(h).or_default().push(p),
                    Err(_) => report.skipped += 1,
                }
            }
        } else if near {
            exact.insert([0; 32], files);
        }
        for mut group in exact.into_values() {
            check(cancel)?;
            group.sort();
            let p = group[0].clone();
            if group.len() > 1 {
                report.groups.push((true, group));
            }
            if near {
                match fingerprint(&p, tmp.path(), cancel) {
                    Ok(Some(key)) => {
                        if let Some((_, matches)) = visual.iter_mut().find(|(k, _)| k.similar(&key))
                        {
                            matches.push(p)
                        } else {
                            visual.push((key, vec![p]))
                        }
                    }
                    Ok(None) => {}
                    Err(_) => report.skipped += 1,
                }
            }
        }
    }
    check(cancel)?;
    report.groups.extend(
        visual
            .into_iter()
            .filter(|(_, v)| v.len() > 1)
            .map(|(_, v)| (false, v)),
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copies() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        fs::write(p.join("one.bin"), b"identical").unwrap();
        fs::write(p.join("two.bin"), b"identical").unwrap();
        fs::write(p.join("not.bin"), b"different").unwrap();
        for width in [100, 200] {
            image::GrayImage::from_fn(width, 100, |x, _| image::Luma([(x * 240 / width) as u8]))
                .save(p.join(format!("{width}.png")))
                .unwrap();
        }
        let result = duplicates(p, true, &AtomicBool::new(false)).unwrap();
        assert_eq!(result.groups.len(), 2);
        assert!(result.groups[0].0 && !result.groups[1].0);
        assert!(duplicates(p, true, &AtomicBool::new(true)).is_err());
    }
    #[test]
    fn pan_and_limit() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let src = dir.join("sample.mp4");
        assert!(
            Command::new(tool("ffmpeg.exe"))
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=640x360:rate=24:duration=4",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=duration=4",
                    "-c:v",
                    "libx264"
                ])
                .arg(&src)
                .status()
                .unwrap()
                .success()
        );
        let cancel = AtomicBool::new(false);
        for (kind, option) in [("fit", "1"), ("reframe", "auto")] {
            let path = video(
                &Job {
                    source: src.to_string_lossy().into(),
                    kind: kind.into(),
                    option: option.into(),
                },
                dir,
                "test",
                &cancel,
            )
            .unwrap();
            assert!(probe(&path, dir, &cancel).unwrap().1);
            if kind == "fit" {
                assert!(path.metadata().unwrap().len() <= 1_000_000);
            } else {
                assert!(
                    fs::read_to_string(dir.join("pan.txt"))
                        .unwrap()
                        .contains("crop@follow")
                );
            }
        }
        assert!(fingerprint(&src, dir, &cancel).unwrap().is_some());
    }
}

use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Mode {
    Preferred,
    Combined,
    Checked,
}

pub(super) fn configure(cmd: &mut Command, job: &Job, mode: Mode) -> Result<()> {
    use Mode::*;
    let kind = job.kind.as_str();
    let opt = job.option.as_str();
    if mode == Checked {
        // Skip broken URLs during selection. Prefer direct transfers to fragmented media.
        cmd.args([
            "--check-formats",
            "-S",
            "proto:https,res,vcodec:h264,acodec:aac",
        ]);
    }
    if ONLINE.contains(&kind) && kind.ends_with("audio") && matches!(opt, "128" | "192" | "320") {
        let selector = match mode {
            Preferred => "ba/b",
            Combined => "b",
            Checked => "ba[ext=m4a]/ba/b",
        };
        cmd.args([
            "-f",
            selector,
            "-x",
            "--audio-format",
            "mp3",
            "--audio-quality",
            &format!("{opt}K"),
        ]);
        return Ok(());
    }
    let limit = if RESIZABLE.contains(&kind) && matches!(opt, "360" | "720" | "1080" | "2160") {
        format!("[height<={opt}]")
    } else if matches!(kind, "instagramvideo" | "tiktokvideo") {
        String::new()
    } else {
        return Err("Neplatná kvalita.".into());
    };
    let filter = if kind == "tiktokvideo" && opt == "clean" {
        "[format_note!*=?watermarked]"
    } else {
        ""
    };
    let select = |height: &str| {
        let video = format!("{filter}{height}");
        match mode {
            Preferred => format!("bv*{video}+ba/b{video}"),
            Combined => format!("b{video}"),
            Checked => format!("bv{video}+ba/b{video}"),
        }
    };
    let mut selector = select(&limit);
    if !limit.is_empty() {
        // A higher-only source is scaled locally by cap_video.
        selector.push_str(&format!("/{}", select("")));
    }
    cmd.args(["-t", "mp4", "-f", &selector]);
    Ok(())
}

fn terminal(error: &str) -> bool {
    let lower = error.to_lowercase();
    [
        "private video",
        "video is private",
        "login required",
        "sign in",
        "přihlášení",
        "prihlášení",
        "prihlaseni",
        "video není dostupné",
        "unavailable in your country",
        "not available in your country",
        "removed by",
        "copyright",
        "drm protected",
        "drm-protected",
        "unsupported url",
        "too many requests",
        "http error 429",
        "permission denied",
        "access is denied",
        "no space left",
        "disk full",
        "nelze spustit",
        "zrušeno",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

fn attempts(
    root: &Path,
    cancel: &AtomicBool,
    mut attempt: impl FnMut(Mode, &Path) -> Result<PathBuf>,
) -> Result<PathBuf> {
    let mut last = String::new();
    for mode in [Mode::Preferred, Mode::Combined, Mode::Checked] {
        check(cancel)?;
        // Separate partial files and intermediate streams between strategies.
        let dir = tempfile::tempdir_in(root).map_err(err)?;
        let result = attempt(mode, dir.path());
        check(cancel)?;
        match result {
            Ok(path) => {
                let _ = dir.keep();
                return Ok(path);
            }
            Err(error) if terminal(&error) => return Err(error),
            Err(error) => {
                if last.is_empty() || !error.contains("Requested format is not available") {
                    last = error;
                }
            }
        }
    }
    Err(last)
}

fn verify(path: &Path, video: bool) -> Result<()> {
    let out = hidden(Command::new(tool("ffprobe.exe")))
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-select_streams",
            if video { "V:0" } else { "a:0" },
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("Nelze spustit ffprobe. {e}"))?;
    let expected = if video { "video" } else { "audio" };
    if out.status.success()
        && String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|s| s.split(',').next() == Some(expected))
    {
        Ok(())
    } else {
        Err("Soubor neobsahuje požadovanou stopu.".into())
    }
}

pub(super) fn fetch(job: &Job, root: &Path, cancel: &AtomicBool) -> Result<PathBuf> {
    let video = job.kind.ends_with("video");
    let ext = if video { "mp4" } else { "mp3" };
    // Validate the URL and options before initiating any retry.
    let _ = yt_command(job, root, Mode::Preferred)?;
    attempts(root,cancel,|mode,dir| {
        run(yt_command(job,dir,mode)?,dir,cancel)?;
        check(cancel)?;
        let file = fs::read_dir(dir).map_err(err)?.flatten().map(|e|e.path())
            .find(|p|p.is_file() && p.extension().is_some_and(|e|e==ext))
            .ok_or("Soubor se nepodařilo získat. Zkontroluj, zda je video veřejné a nejde o živý přenos.")?;
        verify(&file,video)?;
        if RESIZABLE.contains(&job.kind.as_str()) {
            cap_video(file,&job.option,dir,cancel)
        } else { Ok(file) }
    }).map_err(|error| {
        if job.kind=="tiktokvideo" && job.option=="clean" && error.contains("Requested format is not available") {
            "clean-unavailable".into()
        } else {error}
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fallback_is_isolated_and_stops_at_success() {
        let root = tempfile::tempdir().unwrap();
        let mut seen = Vec::new();
        let file = attempts(root.path(), &AtomicBool::new(false), |mode, dir| {
            seen.push(mode);
            let f = dir.join("clip.mp4");
            assert!(!f.exists());
            if mode == Mode::Preferred {
                fs::write(f, b"partial").unwrap();
                return Err("HTTP Error 503".into());
            }
            fs::write(&f, b"complete").unwrap();
            Ok(f)
        })
        .unwrap();
        assert_eq!(seen, [Mode::Preferred, Mode::Combined]);
        assert_eq!(fs::read(file).unwrap(), b"complete");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
    #[test]
    fn rejects_empty_or_wrong_media() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("clip.mp3");
        fs::write(&file, b"").unwrap();
        assert!(verify(&file, false).is_err());
        let status = Command::new(tool("ffmpeg.exe"))
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=duration=0.25",
            ])
            .arg(&file)
            .status()
            .unwrap();
        assert!(status.success());
        verify(&file, false).unwrap();
        assert!(verify(&file, true).is_err());
    }
    #[test]
    fn bounded_and_cancellable() {
        let root = tempfile::tempdir().unwrap();
        for (msg, count) in [
            ("HTTP Error 429", 1),
            ("Private video", 1),
            ("Služba vyžaduje přihlášení.", 1),
            ("timeout", 3),
            ("cancel", 1),
        ] {
            let stop = AtomicBool::new(false);
            let mut n = 0;
            let error = attempts(root.path(), &stop, |_, _| {
                n += 1;
                stop.store(msg == "cancel", Ordering::SeqCst);
                Err(msg.into())
            })
            .unwrap_err();
            assert_eq!(n, count);
            assert_eq!(error, if msg == "cancel" { "Zrušeno" } else { msg });
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        }
    }
    #[test]
    fn selectors_preserve_output_and_clean_filter() {
        for &kind in ONLINE {
            let opt = if kind.ends_with("audio") {
                "192"
            } else if kind == "tiktokvideo" {
                "clean"
            } else {
                "720"
            };
            let job = Job {
                kind: kind.into(),
                source: String::new(),
                option: opt.into(),
            };
            let mut selectors = std::collections::HashSet::new();
            for mode in [Mode::Preferred, Mode::Combined, Mode::Checked] {
                let mut cmd = Command::new("yt-dlp.exe");
                configure(&mut cmd, &job, mode).unwrap();
                let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
                let selector = args[args.iter().position(|a| *a == "-f").unwrap() + 1];
                selectors.insert(selector.to_owned());
                assert_eq!(args.contains(&"--check-formats"), mode == Mode::Checked);
                if opt == "clean" {
                    assert!(
                        selector
                            .split('/')
                            .all(|s| s.contains("[format_note!*=?watermarked]"))
                    );
                }
                if RESIZABLE.contains(&kind) {
                    assert!(selector.contains("[height<=720]"));
                }
                if opt == "192" {
                    assert!(args.contains(&"192K") && args.contains(&"mp3"));
                }
            }
            assert_eq!(selectors.len(), 3);
        }
    }
}

use crate::engine::{Result, err};
use std::path::{Path, PathBuf};
use std::process::Command;

fn autostart_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(dir).join("autostart")
    } else {
        let home = std::env::var_os("HOME").unwrap_or_default();
        PathBuf::from(home).join(".config/autostart")
    }
}
fn autostart_file(name: &str) -> PathBuf {
    autostart_dir().join(format!("{name}.desktop"))
}

/// Exec line stored in the XDG autostart entry, if any.
pub fn autostart(name: &str) -> Option<String> {
    let data = std::fs::read_to_string(autostart_file(name)).ok()?;
    data.lines()
        .find_map(|line| line.strip_prefix("Exec=").map(|s| s.to_owned()))
}

pub fn set_autostart(name: &str, command: Option<&str>) -> Result<()> {
    let file = autostart_file(name);
    match command {
        Some(cmd) => {
            std::fs::create_dir_all(autostart_dir()).map_err(err)?;
            let body = format!(
                "[Desktop Entry]\nType=Application\nVersion=1.0\nName={name}\nComment=QUANT\nExec={cmd}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
            );
            std::fs::write(&file, body).map_err(err)
        }
        None => match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(err(e)),
        },
    }
}

/// Move a file or folder to the freedesktop.org trash at ~/.local/share/Trash.
/// Works for files on other mounts (such as /tmp) where gio refuses to trash.
pub fn trash(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err("Soubor není dostupný.".into());
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map_err(err)?.join(path)
    };
    let data = if let Some(base) = std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        PathBuf::from(base)
    } else {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
    };
    let trash_dir = data.join("Trash");
    let files = trash_dir.join("files");
    let info = trash_dir.join("info");
    std::fs::create_dir_all(&files).map_err(err)?;
    std::fs::create_dir_all(&info).map_err(err)?;
    let base_name = path
        .file_name()
        .ok_or("Soubor se nepodařilo přesunout do koše.")?
        .to_string_lossy()
        .into_owned();
    let mut chosen = base_name.clone();
    for i in 1..=9999 {
        let candidate = files.join(&chosen);
        if !candidate.exists() && !info.join(format!("{chosen}.trashinfo")).exists() {
            break;
        }
        chosen = format!("{base_name}.{i}");
    }
    let dest = files.join(&chosen);
    let info_file = info.join(format!("{chosen}.trashinfo"));
    if std::fs::rename(path, &dest).is_err() {
        // Different filesystem: copy then remove the original.
        fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
            let meta = std::fs::symlink_metadata(from)?;
            if meta.is_dir() && !meta.file_type().is_symlink() {
                std::fs::create_dir_all(to)?;
                for e in std::fs::read_dir(from)? {
                    let e = e?;
                    copy_tree(&e.path(), &to.join(e.file_name()))?;
                }
            } else if meta.file_type().is_symlink() {
                let target = std::fs::read_link(from)?;
                #[cfg(unix)]
                std::os::unix::fs::symlink(target, to)?;
            } else {
                std::fs::copy(from, to)?;
            }
            Ok(())
        }
        copy_tree(path, &dest).map_err(|_| "Soubor se nepodařilo přesunout do koše.".to_string())?;
        let removed = if path.is_dir() && !std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        };
        if let Err(e) = removed {
            let _ = if dest.is_dir() { std::fs::remove_dir_all(&dest) } else { std::fs::remove_file(&dest) };
            return Err(err(e));
        }
    }
    let mut encoded = String::new();
    for b in abs.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            encoded.push(b as char);
        } else {
            encoded.push_str(&format!("%{b:02X}"));
        }
    }
    let now = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    let body = format!("[Trash Info]\nPath={encoded}\nDeletionDate={now}\n");
    if std::fs::write(&info_file, body).is_err() {
        let _ = if dest.is_dir() { std::fs::remove_dir_all(&dest) } else { std::fs::remove_file(&dest) };
        return Err("Soubor se nepodařilo přesunout do koše.".into());
    }
    Ok(())
}

/// Linux paths use their native separators everywhere.
pub fn shell_path(p: &Path) -> PathBuf {
    p.to_path_buf()
}

pub fn explore(p: &Path, select: bool) -> Result<()> {
    if !p.is_absolute() {
        return Err("folder".into());
    }
    if !select && !p.is_file() {
        std::fs::create_dir_all(p).map_err(err)?;
    }
    let target = if select && p.is_file() { p } else { p };
    // Ask the desktop file manager to reveal the file or open the folder.
    let raw = target.to_string_lossy();
    let mut uri = String::from("file://");
    uri.push_str(&percent_encode_path(&raw));
    if !select && !p.is_file() && !uri.ends_with('/') {
        uri.push('/');
    }
    if let Ok(out) = Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.FileManager1",
            "--type=method_call",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("array:string:{uri}"),
            "string:",
        ])
        .output()
        && out.status.success()
        && String::from_utf8_lossy(&out.stdout).contains("method return")
    {
        return Ok(());
    }
    let target = if select && p.is_file() {
        p.parent().unwrap_or(Path::new("/"))
    } else {
        p
    };
    Command::new("xdg-open")
        .arg(target)
        .spawn()
        .map_err(|_| "folder".to_string())?;
    Ok(())
}

fn percent_encode_path(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn move_without_overwrite(from: &Path, to: &Path) -> Result<()> {
    if to.exists() {
        return Err("exists".into());
    }
    match std::fs::hard_link(from, to) {
        Ok(()) => {
            std::fs::remove_file(from).map_err(err)?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err("exists".into()),
        Err(_) => {
            // Different filesystem or no hard links: copy into a new file, then remove.
            let mut src = std::fs::File::open(from).map_err(err)?;
            let mut dst = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(to)
            {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    return Err("exists".into());
                }
                Err(e) => return Err(err(e)),
            };
            if let Err(e) = std::io::copy(&mut src, &mut dst) {
                drop(dst);
                let _ = std::fs::remove_file(to);
                return Err(err(e));
            }
            let perms = std::fs::metadata(from).map(|m| m.permissions()).ok();
            if let Some(perms) = perms {
                let _ = std::fs::set_permissions(to, perms);
            }
            std::fs::remove_file(from).map_err(err)?;
            Ok(())
        }
    }
}

fn file_uri_list(path: &Path) -> Result<String> {
    if !path.is_absolute() || !path.is_file() {
        return Err("missing".into());
    }
    let mut uri = String::from("file://");
    uri.push_str(&percent_encode_path(&path.to_string_lossy()));
    // URI list uses CRLF per RFC 2483; text/uri-list consumers accept LF too.
    Ok(format!("{uri}\r\n"))
}

/// Put a file on the clipboard as text/uri-list so file managers and chat apps can paste it.
pub fn copy_file(_hwnd: isize, path: &Path) -> Result<()> {
    let data = file_uri_list(path)?;
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        use std::io::Write;
        use std::process::Stdio;
        if let Ok(mut child) = Command::new("wl-copy")
            .args(["--type", "text/uri-list"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(data.as_bytes());
            }
            if child.wait().is_ok_and(|s| s.success()) {
                return Ok(());
            }
        }
    }
    if let Ok(mut child) = Command::new("xclip")
        .args(["-i", "-selection", "clipboard", "-t", "text/uri-list"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        use std::io::Write;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(data.as_bytes());
        }
        if child.wait().is_ok_and(|s| s.success()) {
            return Ok(());
        }
    }
    Err("clipboard".into())
}

/// Desktop entries that look like games, lowercase. Used as a hint for auto-clipping.
pub fn known_games() -> Vec<String> {
    let mut games = Vec::new();
    let roots = [
        "/usr/share/applications",
        "/usr/local/share/applications",
        "/var/lib/flatpak/exports/share/applications",
        "/var/lib/snapd/desktop/applications",
    ];
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(home) = home {
        let local = home.join(".local/share/applications");
        if local.is_dir() {
            for e in std::fs::read_dir(&local).into_iter().flatten().flatten() {
                collect_game(&e.path(), &mut games);
            }
        }
    }
    for root in roots {
        for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
            collect_game(&e.path(), &mut games);
        }
    }
    games
}
fn collect_game(path: &Path, out: &mut Vec<String>) {
    if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let is_game = text
        .lines()
        .filter_map(|l| l.strip_prefix("Categories="))
        .any(|cats| cats.split(';').any(|c| c.trim() == "Game"));
    if !is_game {
        return;
    }
    let Some(exec) = text.lines().find_map(|l| l.strip_prefix("Exec=")) else {
        return;
    };
    let mut words = exec.split_whitespace();
    let mut prog = words.next().unwrap_or_default();
    // Skip wrappers such as `env VAR=value game` and flatpak-style commands.
    while prog.is_empty()
        || prog == "env"
        || prog == "flatpak"
        || prog == "sh"
        || prog == "bash"
        || prog.ends_with('=')
        || (prog.contains('=') && !prog.contains('/'))
    {
        let Some(next) = words.next() else { return };
        prog = next;
    }
    let prog = prog.trim_matches(|c| c == '"' || c == '\'' || c == ',');
    let name = prog.rsplit(['/', '\\']).next().unwrap_or(prog).to_lowercase();
    if !name.is_empty() {
        out.push(name);
    }
}

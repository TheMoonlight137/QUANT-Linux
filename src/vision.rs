#[cfg(windows)]
include!("platform/windows/vision.rs");

#[cfg(not(windows))]
use super::*;
#[cfg(not(windows))]
use layout::{green, MUTED, RED, tr};

#[cfg(not(windows))]
pub fn screens(en: bool) -> Vec<(String, String)> {
    monitors()
        .into_iter()
        .enumerate()
        .map(|(i, r)| {
            (
                i.to_string(),
                format!(
                    "{} {} · {} × {}",
                    tr(en, "Obrazovka", "Display"),
                    i + 1,
                    r.right - r.left,
                    r.bottom - r.top
                ),
            )
        })
        .collect()
}

/// Capture a desktop region through the Wayland screenshot protocol (grim),
/// falling back to X11 grab. Large regions are downscaled to `limit` pixels.
#[cfg(not(windows))]
pub fn grab(area: RECT, limit: u32) -> Result<image::RgbImage> {
    let (a, b) = (area.right - area.left, area.bottom - area.top);
    if a < 1 || b < 1 {
        return Err("Invalid region".into());
    }
    let geometry = format!("{},{} {}x{}", area.left, area.top, a, b);
    let mut bytes = Vec::new();
    let mut ok = false;
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        if let Ok(out) = std::process::Command::new("grim")
            .args(["-g", &geometry, "-t", "png", "-"])
            .output()
            && out.status.success()
            && !out.stdout.is_empty()
        {
            bytes = out.stdout;
            ok = true;
        }
    }
    if !ok {
        let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
        let input = format!("{display}+{},{}", area.left, area.top);
        let size = format!("{a}x{b}");
        if let Ok(out) = std::process::Command::new("ffmpeg")
            .args([
                "-hide_banner", "-loglevel", "error", "-nostdin", "-f", "x11grab",
                "-video_size", &size, "-i", &input, "-frames:v", "1",
                "-f", "image2pipe", "-vcodec", "png", "-",
            ])
            .output()
            && out.status.success()
            && !out.stdout.is_empty()
        {
            bytes = out.stdout;
            ok = true;
        }
    }
    if !ok {
        return Err("Display capture failed".into());
    }
    let img = image::load_from_memory(&bytes).map_err(err)?.into_rgb8();
    let s = (limit as f64 / a.max(b) as f64).min(1.);
    if s < 1. {
        let w = ((a as f64 * s).round() as u32).max(1);
        let h = ((b as f64 * s).round() as i32).max(1) as u32;
        Ok(image::imageops::resize(
            &img,
            w,
            h,
            image::imageops::FilterType::Triangle,
        ))
    } else {
        Ok(img)
    }
}

#[cfg(not(windows))]
fn tesseract_lang(lang: &str) -> Option<&'static str> {
    Some(match lang {
        "cs" => "ces",
        "en" => "eng",
        "sk" => "slk",
        "de" => "deu",
        "pl" => "pol",
        "uk" => "ukr",
        "ru" => "rus",
        "fr" => "fra",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "tr" => "tur",
        "hu" => "hun",
        "ro" => "ron",
        "nl" => "nld",
        "sv" => "swe",
        "da" => "dan",
        "fi" => "fin",
        "no" => "nor",
        "ja" => "jpn",
        "ko" => "kor",
        "zh-CN" | "zh" => "chi_sim",
        "ar" => "ara",
        "vi" => "vie",
        _ => return None,
    })
}
#[cfg(not(windows))]
fn installed_tesseract_langs() -> Vec<String> {
    std::process::Command::new("tesseract")
        .arg("--list-langs")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.starts_with("List of"))
                .map(|l| l.trim().to_owned())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}
#[cfg(not(windows))]
fn recognize(img: &image::RgbImage, lang: &str) -> std::result::Result<String, Box<dyn std::error::Error>> {
    let available = installed_tesseract_langs();
    if available.is_empty() {
        return Err("Tesseract OCR is not installed".into());
    }
    let wanted: Vec<&str> = if lang == "auto" {
        ["eng", "ces"]
            .iter()
            .copied()
            .filter(|l| available.iter().any(|a| a == l))
            .collect()
    } else {
        match tesseract_lang(lang) {
            Some(code) if available.iter().any(|a| a == code) => vec![code],
            Some(code) => {
                return Err(format!(
                    "OCR language '{code}' is not installed (install tesseract-data-{code})"
                )
                .into());
            }
            None => return Err("Unknown OCR language".into()),
        }
    };
    if wanted.is_empty() {
        return Err("No OCR language data installed".into());
    }
    let dir = tempfile::tempdir()?;
    let input = dir.path().join("ocr.png");
    img.save(&input)?;
    let out = std::process::Command::new("tesseract")
        .arg(&input)
        .arg("stdout")
        .args(["-l", &wanted.join("+")])
        .args(["--psm", "6"])
        .output()?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        return Err(msg.trim().to_owned().into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end()).collect();
    Ok(lines.join("\n").trim().to_owned())
}

#[cfg(not(windows))]
fn portion(r: RECT, uv: Rect) -> RECT {
    let x = |u: f32| r.left + ((r.right - r.left) as f32 * u.clamp(0., 1.)).round() as i32;
    let y = |v: f32| r.top + ((r.bottom - r.top) as f32 * v.clamp(0., 1.)).round() as i32;
    RECT {
        left: x(uv.left()),
        right: x(uv.right()),
        top: y(uv.top()),
        bottom: y(uv.bottom()),
    }
}
#[cfg(not(windows))]
struct Still {
    img: image::RgbImage,
    tex: TextureHandle,
    screen: RECT,
    uv: Rect,
    view: region::View,
}
#[cfg(not(windows))]
impl Still {
    fn crop(&self) -> image::RgbImage {
        let r = portion(
            RECT {
                left: 0,
                top: 0,
                right: self.img.width() as _,
                bottom: self.img.height() as _,
            },
            self.uv,
        );
        image::imageops::crop_imm(
            &self.img,
            r.left as _,
            r.top as _,
            (r.right - r.left) as _,
            (r.bottom - r.top) as _,
        )
        .to_image()
    }
}
#[cfg(not(windows))]
include!("vision_ui.rs");
#[test]
fn negative_monitor_coordinates() {
    let r = portion(
        RECT {
            left: -1920,
            top: -600,
            right: 0,
            bottom: 480,
        },
        Rect::from_min_max(pos2(0.25, 0.5), pos2(1., 1.)),
    );
    assert_eq!((r.left, r.right, r.top, r.bottom), (-1440, 0, -60, 480));
}

use super::*;
use layout::{green, MUTED, RED, tr};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::*;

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

// The memory DC is private to the calling thread. Never persist a frame unless Save is pressed.
pub fn grab(area: RECT, limit: u32) -> Result<image::RgbImage> {
    let (a, b) = (area.right - area.left, area.bottom - area.top);
    if a < 1 || b < 1 {
        return Err("Invalid region".into());
    }
    let s = (limit as f64 / a.max(b) as f64).min(1.);
    let w = ((a as f64 * s).round() as i32).max(1);
    let h = ((b as f64 * s).round() as i32).max(1);
    let mut info = BITMAPINFO::default();
    let header = &mut info.bmiHeader;
    header.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as _;
    header.biWidth = w;
    header.biHeight = -h;
    header.biPlanes = 1;
    header.biBitCount = 32;
    let mut bytes = vec![0u8; (w * h * 4) as usize];
    let ok = unsafe {
        let src = GetDC(null_mut());
        if src.is_null() {
            return Err("Display unavailable".into());
        }
        let dst = CreateCompatibleDC(src);
        let bitmap = CreateCompatibleBitmap(src, w, h);
        let mut ok = false;
        if !dst.is_null() && !bitmap.is_null() {
            let old = SelectObject(dst, bitmap);
            SetStretchBltMode(dst, HALFTONE);
            SetBrushOrgEx(dst, 0, 0, null_mut());
            ok = StretchBlt(
                dst,
                0,
                0,
                w,
                h,
                src,
                area.left,
                area.top,
                a,
                b,
                SRCCOPY | CAPTUREBLT,
            ) != 0;
            SelectObject(dst, old);
            ok = ok
                && GetDIBits(
                    dst,
                    bitmap,
                    0,
                    h as u32,
                    bytes.as_mut_ptr().cast(),
                    &mut info,
                    DIB_RGB_COLORS,
                ) == h;
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !dst.is_null() {
            DeleteDC(dst);
        }
        ReleaseDC(null_mut(), src);
        ok
    };
    if !ok {
        return Err("Display capture failed".into());
    }
    let mut img = image::RgbImage::new(w as _, h as _);
    for (p, c) in img.pixels_mut().zip(bytes.chunks_exact(4)) {
        p.0 = [c[2], c[1], c[0]];
    }
    Ok(img)
}
fn recognize(img: &image::RgbImage, lang: &str) -> windows::core::Result<String> {
    use windows::{
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Storage::Streams::DataWriter,
    };
    let (w, h) = img.dimensions();
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for p in img.pixels() {
        data.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let writer = DataWriter::new()?;
    writer.WriteBytes(&data)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Bgra8,
        w as _,
        h as _,
    )?;
    let engine = if lang != "auto" {
        windows::Globalization::Language::CreateLanguage(&windows::core::HSTRING::from(lang))
            .and_then(|language| OcrEngine::TryCreateFromLanguage(&language))
            .or_else(|_| OcrEngine::TryCreateFromUserProfileLanguages())?
    } else {
        OcrEngine::TryCreateFromUserProfileLanguages()?
    };
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let lines = result.Lines()?;
    let mut out = Vec::new();
    for i in 0..lines.Size()? {
        out.push(lines.GetAt(i)?.Text()?.to_string());
    }
    Ok(out.join("\n"))
}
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
struct Still {
    img: image::RgbImage,
    tex: TextureHandle,
    screen: RECT,
    uv: Rect,
    view: region::View,
}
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
#[test]
fn synthetic_ocr() {
    let Some(path) = std::env::var_os("QUANT_OCR_FIXTURE") else {
        return;
    };
    let img = image::open(path).unwrap().to_rgb8();
    wasapi::initialize_mta().ok().unwrap();
    let v = recognize(&img, "auto");
    unsafe {
        wasapi::deinitialize();
    }
    assert!(v.unwrap().contains("12345"));
}

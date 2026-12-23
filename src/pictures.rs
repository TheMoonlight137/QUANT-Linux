use super::engine::{Result, err};
use image::{
    DynamicImage, GrayImage, ImageReader, Luma,
    imageops::{self, FilterType},
};
use ort::{session::Session, value::Tensor};
use std::path::{Path, PathBuf};

pub fn read(path: &Path) -> Result<DynamicImage> {
    use image::ImageDecoder;
    let mut decoder = ImageReader::open(path)
        .map_err(err)?
        .with_guessed_format()
        .map_err(err)?
        .into_decoder()
        .map_err(|_| "Tento formát obrázku nelze otevřít.".to_string())?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w as u64 * h as u64 > 50_000_000 || w.max(h) > 32768 {
        return Err("Vyber obrázek do 50 megapixelů s hranou nejvýše 32 768 px.".into());
    }
    let orientation = decoder.orientation().map_err(err)?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(err)?;
    img.apply_orientation(orientation);
    Ok(img)
}

pub(crate) fn session(model: &Path) -> Result<Session> {
    #[cfg(windows)]
    let mut dll = crate::engine::tool("onnxruntime.dll");
    #[cfg(windows)]
    if !dll.is_absolute() {
        dll = Path::new(&std::env::var_os("SystemRoot").ok_or("Chybí složka Windows.")?)
            .join("System32/onnxruntime.dll");
    }
    #[cfg(not(windows))]
    let dll = {
        let bundled = crate::engine::tools().join("libonnxruntime.so");
        if bundled.is_file() {
            bundled
        } else if let Some(p) = std::env::var_os("ORT_DYLIB_PATH").map(PathBuf::from) {
            p
        } else if Path::new("/usr/lib/libonnxruntime.so").is_file() {
            PathBuf::from("/usr/lib/libonnxruntime.so")
        } else if Path::new("/usr/local/lib/libonnxruntime.so").is_file() {
            PathBuf::from("/usr/local/lib/libonnxruntime.so")
        } else {
            PathBuf::from("libonnxruntime.so")
        }
    };
    static ENV: std::sync::OnceLock<Result<ort::environment::Environment>> =
        std::sync::OnceLock::new();
    let env = ENV
        .get_or_init(|| {
            ort::init_from(dll)
                .map_err(|e| format!("ONNX Runtime není dostupný. {e}"))?
                .build()
                .map_err(err)
        })
        .as_ref()
        .map_err(Clone::clone)?;
    Session::builder(env)
        .map_err(err)?
        .with_intra_threads(4)
        .map_err(err)?
        .commit_from_file(model)
        .map_err(err)
}

pub fn cutout(img: DynamicImage, model: &Path) -> Result<DynamicImage> {
    let mut session = session(model)?;
    const N: usize = 320;
    const AREA: usize = N * N;
    let small = img
        .resize_exact(N as _, N as _, FilterType::Lanczos3)
        .to_rgb8();
    let peak = small.as_raw().iter().copied().max().unwrap_or(1).max(1) as f32;
    let mut input = vec![0f32; AREA * 3];
    for (i, p) in small.pixels().enumerate() {
        for c in 0..3 {
            input[i + AREA * c] =
                (p[c] as f32 / peak - [0.485, 0.456, 0.406][c]) / [0.229, 0.224, 0.225][c];
        }
    }
    let tensor = Tensor::from_array(([1usize, 3, N, N], input)).map_err(err)?;
    let outputs = session.run(ort::inputs![tensor]).map_err(err)?;
    let (_, data) = outputs[0].try_extract_tensor::<f32>().map_err(err)?;
    let lo = data.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = data.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if hi - lo < 0.00001 {
        return Err("Nedaří se rozpoznat popředí. Zkus výraznější objekt.".into());
    }
    let mask = GrayImage::from_raw(
        N as _,
        N as _,
        data.iter()
            .map(|v| ((v - lo) * 255. / (hi - lo)).round() as u8)
            .collect(),
    )
    .ok_or("Neplatná maska.")?;
    let mut pixels = img.into_rgba8();
    let mask = imageops::resize(
        &mask,
        pixels.width(),
        pixels.height(),
        FilterType::CatmullRom,
    );
    for (p, a) in pixels.pixels_mut().zip(mask.pixels()) {
        p[3] = ((p[3] as u16 * a[0] as u16 + 127) / 255) as u8;
    }
    Ok(DynamicImage::ImageRgba8(pixels))
}

pub fn resize(img: DynamicImage, edge: u32) -> DynamicImage {
    if img.width().max(img.height()) <= edge {
        img
    } else {
        img.resize(edge, edge, FilterType::Lanczos3)
    }
}

pub fn save(img: DynamicImage, path: &Path, ext: &str) -> Result<()> {
    if ext == "jpg" {
        let mut pixels = img.into_rgba8();
        for p in pixels.pixels_mut() {
            let a = p[3] as u16;
            for c in &mut p.0[..3] {
                *c = (255 - ((255 - *c as u16) * a + 127) / 255) as u8
            }
        }
        let rgb = DynamicImage::ImageRgba8(pixels).into_rgb8();
        let file = std::fs::File::create(path).map_err(err)?;
        image::codecs::jpeg::JpegEncoder::new_with_quality(file, 92)
            .encode_image(&rgb)
            .map_err(err)
    } else {
        img.save(path).map_err(err)
    }
}

pub fn qr(text: &str) -> Result<DynamicImage> {
    if text.trim().is_empty() {
        return Err("Zadej odkaz nebo text.".into());
    }
    let qr =
        qrcode::QrCode::new(text.as_bytes()).map_err(|_| "Text je pro QR kód příliš dlouhý.")?;
    let width = qr.width() as u32;
    let scale = (1024 / (width + 8)).max(4);
    let side = (width + 8) * scale;
    let img = GrayImage::from_fn(side, side, |x, y| {
        let (x, y) = (x / scale, y / scale);
        let black = (4..width + 4).contains(&x)
            && (4..width + 4).contains(&y)
            && qr[((x - 4) as _, (y - 4) as _)] == qrcode::Color::Dark;
        Luma([if black { 0 } else { 255 }])
    });
    Ok(DynamicImage::ImageLuma8(img))
}

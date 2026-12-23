use super::*;
use translator::Languages;

pub struct Reading {
    pub frame: ColorImage,
    pub source: String,
    pub result: String,
    pub detected: String,
    pub count: usize,
    pub copied: bool,
    pub shortened: bool,
}
pub struct Reader {
    pub live: bool,
    active: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<Result<Reading>>>>,
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.active.store(false, SeqCst)
    }
}

fn decode(img: &image::RgbImage, lang: Option<&Languages>) -> Result<String> {
    #[cfg(windows)]
    wasapi::initialize_mta().ok().map_err(err)?;
    let result = recognize(img, lang.map(|l| l.source.as_str()).unwrap_or("auto")).map_err(err);
    #[cfg(windows)]
    unsafe {
        wasapi::deinitialize();
    }
    result
}
fn tail(value: &str, limit: usize) -> (&str, bool) {
    if value.chars().count() <= limit {
        return (value, false);
    }
    let start = value.char_indices().rev().nth(limit - 1).unwrap().0;
    (&value[start..], true)
}
impl Reader {
    pub fn poll(&self) -> Option<Result<Reading>> {
        self.latest.lock().unwrap().take()
    }
    pub(super) fn start(
        ctx: Context,
        still: &Still,
        live: bool,
        pair: Option<Languages>,
        en: bool,
        caption: bool,
    ) -> Self {
        Self::run(ctx, still, live, pair, en, caption, move |full, area| {
            if !monitors().iter().any(|m| {
                (m.left, m.top, m.right, m.bottom) == (full.left, full.top, full.right, full.bottom)
            }) {
                return Err(tr(
                    en,
                    "Změna monitoru. Vyber oblast znovu.",
                    "Display changed. Select the area again.",
                )
                .into());
            }
            grab(area, 4096)
        })
    }
    fn run(
        ctx: Context,
        still: &Still,
        live: bool,
        pair: Option<Languages>,
        en: bool,
        caption: bool,
        mut capture: impl FnMut(RECT, RECT) -> Result<image::RgbImage> + Send + 'static,
    ) -> Self {
        let full = still.screen;
        let area = portion(full, still.uv);
        let mut initial = (!live).then(|| still.crop());
        let active = Arc::new(AtomicBool::new(true));
        let latest = Arc::new(Mutex::new(None));
        let job = Self {
            active: active.clone(),
            latest: latest.clone(),
            live,
        };
        std::thread::spawn(move || {
            let mut banner = (live && caption && pair.is_some()).then(overlay::Banner::new);
            let mut previous = String::new();
            let mut result = translator::Translation::default();
            let top = area.bottom > full.bottom - 180;
            let mut copied = false;
            let mut last_image = None;
            let mut last_source = String::new();
            let mut last_translation = Instant::now() - Duration::from_secs(2);
            let mut counter = 0;
            while active.load(SeqCst) {
                counter += 1;
                let start = Instant::now();
                let update = (|| -> Result<Reading> {
                    let img = if let Some(img) = initial.take() {
                        img
                    } else {
                        capture(full, area)?
                    };
                    if last_image.as_ref() != Some(&img) {
                        last_source = decode(&img, pair.as_ref()).map_err(|e| {
                            format!(
                                "{} · {e}",
                                tr(
                                    en,
                                    "Zkontroluj jazyk OCR ve Windows",
                                    "Check the installed Windows OCR language"
                                )
                            )
                        })?;
                    }
                    let (source, shortened) = if pair.is_some() {
                        tail(last_source.trim(), 1200)
                    } else {
                        (last_source.trim(), false)
                    };
                    if !active.load(SeqCst) {
                        return Err("Stopped".into());
                    }
                    if source != previous || (!copied && !source.is_empty() && pair.is_none()) {
                        if let Some(pair) = &pair {
                            if !live
                                || last_translation.elapsed() >= Duration::from_millis(1100)
                                || source.is_empty()
                            {
                                result = pair.translate(source, &active, en, live)?;
                                last_translation = Instant::now();
                                previous = source.into();
                            }
                        } else {
                            copied = !source.is_empty()
                                && arboard::Clipboard::new()
                                    .and_then(|mut c| c.set_text(source.to_owned()))
                                    .is_ok();
                            previous = source.into();
                        }
                    }
                    let scale = (680. / img.width() as f64)
                        .min(320. / img.height() as f64)
                        .min(1.);
                    let thumb = image::imageops::thumbnail(
                        &img,
                        ((img.width() as f64 * scale) as u32).max(1),
                        ((img.height() as f64 * scale) as u32).max(1),
                    );
                    let frame =
                        ColorImage::from_rgb([thumb.width() as _, thumb.height() as _], &thumb);
                    last_image = Some(img);
                    Ok(Reading {
                        frame,
                        // During throttling, keep the recognized text paired with its own translation.
                        source: if pair.is_some() {
                            previous.clone()
                        } else {
                            source.into()
                        },
                        result: result.text.clone(),
                        detected: result.lang.clone(),
                        count: counter,
                        copied,
                        shortened,
                    })
                })();
                if !active.load(SeqCst) {
                    break;
                }
                let stop = update.is_err() || !live;
                *latest.lock().unwrap() = Some(update);
                ctx.request_repaint();
                if stop {
                    break;
                }
                let period = Duration::from_millis(if pair.is_some() { 650 } else { 480 });
                let label = tail(&result.text, 184).0;
                let label = label
                    .lines()
                    .rev()
                    .take(3)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                loop {
                    if let Some(win) = banner.as_mut() {
                        win.show(&label, 0, full, top);
                    }
                    if !active.load(SeqCst) || start.elapsed() >= period {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
            }
        });
        job
    }
}
#[test]
fn unicode_tail() {
    assert_eq!(tail("čéřŽ 😀", 3), ("Ž 😀", true));
    assert_eq!(tail("123", 3), ("123", false));
}

#[test]
fn live_reader_sees_changes_without_ui_frames() {
    let Some(path) = std::env::var_os("QUANT_OCR_FIXTURE") else {
        return;
    };
    let img = image::open(path).unwrap().to_rgb8();
    let ctx = Context::default();
    let still = Still::new(
        &ctx,
        img.clone(),
        RECT {
            left: 0,
            top: 0,
            right: 700,
            bottom: 130,
        },
    );
    let (tx, rx) = mpsc::channel();
    let task = Reader::run(
        ctx,
        &still,
        true,
        Some(Languages {
            source: "en".into(),
            target: "en".into(),
        }),
        true,
        false,
        move |_, _| rx.recv_timeout(Duration::from_secs(5)).map_err(err),
    );
    let wait = || {
        let start = Instant::now();
        loop {
            if let Some(v) = task.poll() {
                return v.unwrap();
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    tx.send(img).unwrap();
    let a = wait();
    assert!(a.source.contains("12345"));
    tx.send(image::RgbImage::new(700, 130)).unwrap();
    let b = wait();
    assert!(b.source.is_empty());
    assert_eq!(b.count, 2);
    assert_ne!(a.frame.pixels, b.frame.pixels);
}

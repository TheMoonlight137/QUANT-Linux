// Monitor colour like the NVIDIA Control Panel. Brightness, contrast and gamma
// per channel go through the GDI gamma ramp, digital vibrance through NVAPI.
// QUANT applies the saved colour at start and restores it whenever a game,
// a mode change or the lock screen resets the ramp.
use super::*;
use controls::{hint, number, place, tabs};
use layout::*;
use std::collections::BTreeMap;
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::{
    CreateDCW, DeleteDC, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW,
};
#[cfg(windows)]
use windows_sys::Win32::UI::ColorSystem::{GetDeviceGammaRamp, SetDeviceGammaRamp};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Channel {
    pub brightness: i32,
    pub contrast: i32,
    // Hundredths: 100 is a gamma of 1.00.
    pub gamma: i32,
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            brightness: 50,
            contrast: 50,
            gamma: 100,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Color {
    pub rgb: [Channel; 3],
    // Percent as in the NVIDIA Control Panel: 50 is the driver default.
    pub vibrance: i32,
    pub shadows: i32,
    pub midtones: i32,
    pub blacks: i32,
    pub clarity: i32,
    pub highlights: i32,
    pub warmth: i32,
    pub saturation: i32,
}
impl Default for Color {
    fn default() -> Self {
        Self {
            rgb: Default::default(),
            vibrance: 50,
            shadows: 0,
            midtones: 0,
            blacks: 0,
            clarity: 0,
            highlights: 0,
            warmth: 0,
            saturation: 0,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // Keyed by the GDI device name, e.g. \\.\DISPLAY1.
    pub monitors: BTreeMap<String, Color>,
    pub presets: Vec<(String, Color)>,
}
impl Settings {
    fn save_profile(&mut self, name: &str, color: Color) {
        if let Some((_, saved)) = self.presets.iter_mut().find(|(n, _)| n == name) {
            *saved = color;
        } else {
            self.presets.push((name.to_owned(), color));
        }
    }
}
#[derive(Default)]
pub struct Panel {
    monitor: usize,
    channel: usize,
    pub(super) tab: usize,
    undo: Option<Color>,
    pending: Option<Color>,
    confirm: Option<String>,
    feedback: String,
    full_range: bool,
    name: String,
    preset: String,
    error: String,
    nvidia: Option<(String, bool)>,
}

impl Panel {
    pub fn confirm_reset(&mut self) {
        self.confirm = None;
        self.feedback.clear();
        self.pending = None;
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
/// Device names of the attached monitors with a readable label.
#[cfg(windows)]
pub fn monitors() -> Vec<(String, String)> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, p: isize) -> i32 {
        unsafe {
            let mut info = MONITORINFOEXW {
                monitorInfo: MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFOEXW>() as u32,
                    ..Default::default()
                },
                szDevice: [0; 32],
            };
            if GetMonitorInfoW(m, &mut info as *mut _ as *mut MONITORINFO) != 0 {
                let n = info.szDevice.iter().position(|c| *c == 0).unwrap_or(32);
                let r = info.monitorInfo.rcMonitor;
                (*(p as *mut Vec<(String, String)>)).push((
                    String::from_utf16_lossy(&info.szDevice[..n]),
                    format!("{}×{}", r.right - r.left, r.bottom - r.top),
                ));
            }
        }
        1
    }
    let mut list = Vec::<(String, String)>::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(add),
            &mut list as *mut _ as isize,
        )
    };
    list.sort();
    list.into_iter()
        .enumerate()
        .map(|(i, (dev, size))| (dev, format!("Monitor {} · {size}", i + 1)))
        .collect()
}
#[cfg(not(windows))]
pub fn monitors() -> Vec<(String, String)> {
    let mut list: Vec<(String, String)> = Vec::new();
    if let Ok(out) = std::process::Command::new("hyprctl").args(["monitors", "-j"]).output()
        && out.status.success()
        && let Ok(items) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout)
    {
        for m in items {
            let (Some(name), Some(w), Some(h)) = (
                m["name"].as_str(),
                m["width"].as_i64(),
                m["height"].as_i64(),
            ) else {
                continue;
            };
            list.push((name.to_owned(), format!("{w}×{h}")));
        }
    }
    if list.is_empty() {
        for (i, r) in super::monitors().iter().enumerate() {
            list.push((
                format!("\\.\\DISPLAY{i}"),
                format!("{}×{}", r.right - r.left, r.bottom - r.top),
            ));
        }
    }
    list.sort();
    list.into_iter()
        .enumerate()
        .map(|(i, (dev, size))| (dev, format!("Monitor {} · {size}", i + 1)))
        .collect()
}
// The two tone controls peak at 25% and 75%. Their slopes are bounded
// so even the extreme combinations preserve the order of the input levels.
fn tone(c: &Color, ch: usize, input: f64) -> f64 {
    let p = c.rgb[ch];
    let gamma = p.gamma.clamp(30, 280) as f64 / 100.;
    let contrast = 1. + (p.contrast.clamp(0, 100) - 50) as f64 / 100.;
    let brightness = (p.brightness.clamp(0, 100) - 50) as f64 / 200.;
    let x = input.powf(1. / gamma);
    let lift = c.shadows.clamp(-100, 100) as f64 * 0.009;
    let light = c.highlights.clamp(-100, 100) as f64 * 0.009;
    let mapped = x + x * (1. - x) * (lift * (1. - x).powi(2) + light * x * x);
    // Compose monotone curves to preserve the black and white points.
    let x = mapped;
    let x = x + c.blacks.clamp(0, 100) as f64 * 0.023 * x * (1. - x).powi(10);
    let x = x + c.midtones.clamp(-100, 100) as f64 * 0.005 * x * (1. - x);
    let mapped = x + c.clarity.clamp(-100, 100) as f64 * 0.008 * x * (1. - x) * (2. * x - 1.);
    let temp = c.warmth.clamp(-100, 100) as f64 / 500.;
    let gain = 1. - [-temp, 0., temp][ch].max(0.);
    ((mapped - 0.5) * contrast + 0.5 + brightness) * gain
}
fn ramp(c: &Color) -> [u16; 768] {
    std::array::from_fn(|i| {
        (tone(c, i / 256, (i % 256) as f64 / 255.).clamp(0., 1.) * 65535.).round() as u16
    })
}
fn neutral_curve(c: &Color) -> bool {
    c.rgb == Color::default().rgb
        && c.shadows == 0
        && c.highlights == 0
        && c.warmth == 0
        && c.blacks == 0
        && c.midtones == 0
        && c.clarity == 0
}
fn preset(i: usize) -> Color {
    let (shadows, highlights, warmth, vibrance, saturation, gamma) = match i {
        0 => (62, -24, -8, 72, 8, 109),
        1 => (12, -8, 0, 78, 16, 100),
        3 => (35, -20, 0, 62, 4, 103),
        4 => (10, -55, -6, 68, 7, 100),
        5 => (18, -42, 0, 56, 0, 100),
        _ => (25, -35, 38, 58, 4, 103),
    };
    Color {
        shadows,
        blacks: if i == 3 { 50 } else { 0 },
        midtones: match i {
            3 => 18,
            5 => -12,
            _ => 0,
        },
        clarity: match i {
            4 => 64,
            5 => -28,
            _ => 0,
        },
        highlights,
        warmth,
        vibrance,
        saturation,
        rgb: [Channel {
            gamma,
            ..Default::default()
        }; 3],
    }
}
// Selecting "All" must never overwrite individual adjustments, even on
// the next idle frame. Link only the property the user actually edited.
fn edit_channels(c: &mut Color, selected: usize, value: Channel) {
    let idx = selected.saturating_sub(1);
    let old = c.rgb[idx];
    if selected != 0 {
        c.rgb[idx] = value;
        return;
    }
    for p in &mut c.rgb {
        if old.gamma != value.gamma {
            p.gamma = value.gamma;
        }
        if old.brightness != value.brightness {
            p.brightness = value.brightness;
        }
        if old.contrast != value.contrast {
            p.contrast = value.contrast;
        }
    }
}
#[cfg(windows)]
fn with_dc<T>(device: &str, f: impl FnOnce(HDC) -> T) -> Option<T> {
    let name = wide(device);
    unsafe {
        let dc = CreateDCW(
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
        );
        if dc.is_null() {
            return None;
        }
        let out = f(dc);
        DeleteDC(dc);
        Some(out)
    }
}
#[cfg(windows)]
fn read_ramp(device: &str) -> Option<[u16; 768]> {
    with_dc(device, |dc| {
        let mut r = [0u16; 768];
        (unsafe { GetDeviceGammaRamp(dc, r.as_mut_ptr().cast()) } != 0).then_some(r)
    })
    .flatten()
}
#[cfg(windows)]
fn apply(device: &str, c: &Color) -> std::result::Result<(), String> {
    let single = monitors().len() == 1;
    let r = ramp(c);
    let accepted = with_dc(
        device,
        |dc| unsafe { SetDeviceGammaRamp(dc, r.as_ptr().cast()) } != 0,
    )
    .ok_or("monitor")?;
    let fallback = !accepted && !neutral_curve(c);
    if fallback && read_ramp(device).is_some() {
        return Err("range".into());
    }
    // Fullscreen colour effects affect every monitor. Never tint other
    // displays because one of them has a locked ramp.
    if fallback && !single {
        return Err("multiple".into());
    }
    if fallback || (single && c.saturation != 0) {
        let m = if fallback {
            matrix(c)
        } else {
            saturation_matrix(c.saturation)
        };
        if !mag::set(&m) {
            return Err("locked".into());
        }
        *mag::OWNER.lock().unwrap() = Some(device.into());
    } else {
        release(device);
    }
    if nv::available(device) && !nv::set(device, c.vibrance) {
        return Err("nvidia".into());
    }
    Ok(())
}


#[cfg(not(windows))]
mod xrandr_gamma {
    use super::monitors;
    use std::ffi::{c_char, c_int, c_ulong, c_void};
    #[repr(C)]
    struct ScreenResources {
        timestamp: c_ulong,
        config_timestamp: c_ulong,
        ncrtc: c_int,
        crtcs: *mut c_ulong,
        noutput: c_int,
        outputs: *mut c_ulong,
        nmode: c_int,
        modes: *mut c_void,
    }
    #[repr(C)]
    struct OutputInfo {
        timestamp: c_ulong,
        crtc: c_ulong,
        name: *mut c_char,
        name_len: c_int,
        mm_width: c_ulong,
        mm_height: c_ulong,
        connection: c_int,
        subpixel_order: c_int,
        ncrtc: c_int,
        crtcs: *mut c_ulong,
        nclone: c_int,
        clones: *mut c_ulong,
        nmode: c_int,
        npreferred: c_int,
        modes: *mut c_ulong,
    }
    #[repr(C)]
    struct CrtcGamma {
        size: c_int,
        red: *mut u16,
        green: *mut u16,
        blue: *mut u16,
    }
    #[link(name = "X11")]
    unsafe extern "C" {
        fn XOpenDisplay(name: *const c_char) -> *mut c_void;
        fn XCloseDisplay(dpy: *mut c_void) -> c_int;
        fn XDefaultRootWindow(dpy: *mut c_void) -> c_ulong;
        fn XFree(data: *mut c_void);
    }
    #[link(name = "Xrandr")]
    unsafe extern "C" {
        fn XRRGetScreenResources(dpy: *mut c_void, window: c_ulong) -> *mut ScreenResources;
        fn XRRFreeScreenResources(res: *mut ScreenResources);
        fn XRRGetOutputInfo(dpy: *mut c_void, res: *mut ScreenResources, output: c_ulong) -> *mut OutputInfo;
        fn XRRFreeOutputInfo(info: *mut OutputInfo);
        fn XRRGetCrtcGammaSize(dpy: *mut c_void, crtc: c_ulong) -> c_int;
        fn XRRGetCrtcGamma(dpy: *mut c_void, crtc: c_ulong) -> *mut CrtcGamma;
        fn XRRSetCrtcGamma(dpy: *mut c_void, crtc: c_ulong, gamma: *mut CrtcGamma);
        fn XRRFreeGamma(gamma: *mut CrtcGamma);
    }
    struct Display(*mut c_void);
    impl Drop for Display {
        fn drop(&mut self) {
            unsafe { XCloseDisplay(self.0) };
        }
    }
    fn open() -> Option<Display> {
        let dpy = unsafe { XOpenDisplay(std::ptr::null()) };
        (!dpy.is_null()).then_some(Display(dpy))
    }
    fn crtc_for(dpy: *mut c_void, device: &str) -> Option<c_ulong> {
        unsafe {
            let root = XDefaultRootWindow(dpy);
            let res = XRRGetScreenResources(dpy, root);
            if res.is_null() {
                return None;
            }
            let mut found = None;
            for i in 0..(*res).noutput {
                let output = *(*res).outputs.offset(i as isize);
                let info = XRRGetOutputInfo(dpy, res, output);
                if info.is_null() {
                    continue;
                }
                if (*info).name_len > 0 && !(*info).name.is_null() {
                    let bytes = std::slice::from_raw_parts(
                        (*info).name as *const u8,
                        (*info).name_len as usize,
                    );
                    if bytes == device.as_bytes() && (*info).crtc != 0 {
                        found = Some((*info).crtc);
                    }
                }
                XRRFreeOutputInfo(info);
                if found.is_some() {
                    break;
                }
            }
            XRRFreeScreenResources(res);
            found
        }
    }
    pub fn read(device: &str) -> Option<[u16; 768]> {
        let d = open()?;
        let crtc = crtc_for(d.0, device)?;
        unsafe {
            let size = XRRGetCrtcGammaSize(d.0, crtc);
            if !(1..=256).contains(&size) {
                return None;
            }
            let gamma = XRRGetCrtcGamma(d.0, crtc);
            if gamma.is_null() {
                return None;
            }
            let mut out = [0u16; 768];
            for ch in 0..3 {
                let src = [(*gamma).red, (*gamma).green, (*gamma).blue][ch];
                if src.is_null() {
                    XRRFreeGamma(gamma);
                    return None;
                }
                for i in 0..size as usize {
                    let v = *src.add(i);
                    // Stretch a smaller ramp over the 256-entry layout.
                    let idx = i * 256 / size as usize;
                    let next = (i + 1) * 256 / size as usize;
                    for k in idx..next.min(256) {
                        out[ch * 256 + k] = v;
                    }
                }
            }
            XRRFreeGamma(gamma);
            Some(out)
        }
    }
    pub fn set(device: &str, ramp: &[u16; 768]) -> bool {
        let Some(d) = open() else { return false };
        let Some(crtc) = crtc_for(d.0, device) else { return false };
        unsafe {
            let size = XRRGetCrtcGammaSize(d.0, crtc);
            if !(1..=256).contains(&size) {
                return false;
            }
            let gamma = XRRGetCrtcGamma(d.0, crtc);
            if gamma.is_null() {
                return false;
            }
            (*gamma).size = size;
            for ch in 0..3 {
                let dst = [(*gamma).red, (*gamma).green, (*gamma).blue][ch];
                if dst.is_null() {
                    XRRFreeGamma(gamma);
                    return false;
                }
                for i in 0..size as usize {
                    *dst.add(i) = ramp[ch * 256 + i * 256 / size as usize];
                }
            }
            XRRSetCrtcGamma(d.0, crtc, gamma);
            XRRFreeGamma(gamma);
            read(device).is_some()
        }
    }
    pub fn _unused(_: &[String]) { let _ = monitors(); unsafe { let _ = XFree(std::ptr::null_mut()); } }
}
#[cfg(not(windows))]
fn read_ramp(device: &str) -> Option<[u16; 768]> {
    xrandr_gamma::read(device)
}
#[cfg(not(windows))]
fn apply(device: &str, c: &Color) -> std::result::Result<(), String> {
    let r = ramp(c);
    if xrandr_gamma::set(device, &r) {
        Ok(())
    } else {
        Err("monitor".into())
    }
}
// The fallback is a linear fit to the same curves used by GDI.
#[cfg(windows)]
mod mag {
    use std::sync::Mutex;
    #[link(name = "magnification")]
    unsafe extern "system" {
        fn MagInitialize() -> i32;
        fn MagSetFullscreenColorEffect(m: *const f32) -> i32;
        fn MagGetFullscreenColorEffect(m: *mut f32) -> i32;
    }
    pub const IDENTITY: [f32; 25] = {
        let mut m = [0.; 25];
        let mut i = 0;
        while i < 5 {
            m[i * 6] = 1.;
            i += 1;
        }
        m
    };
    // Device whose colour the matrix shows.
    pub static OWNER: Mutex<Option<String>> = Mutex::new(None);
    type Reply = std::sync::mpsc::Sender<Option<[f32; 25]>>;
    // The API only answers the thread that initialised it, and the effect ends
    // with that thread, so one thread owns it for the life of QUANT.
    fn call(set: Option<[f32; 25]>) -> Option<[f32; 25]> {
        static WORKER: std::sync::OnceLock<
            Mutex<std::sync::mpsc::Sender<(Option<[f32; 25]>, Reply)>>,
        > = std::sync::OnceLock::new();
        let worker = WORKER.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<(Option<[f32; 25]>, Reply)>();
            std::thread::spawn(move || {
                let ready = unsafe { MagInitialize() } != 0;
                for (set, reply) in rx {
                    let mut m = set.unwrap_or([0.; 25]);
                    let ok = ready
                        && unsafe {
                            match set {
                                Some(_) => MagSetFullscreenColorEffect(m.as_ptr()),
                                None => MagGetFullscreenColorEffect(m.as_mut_ptr()),
                            }
                        } != 0;
                    let _ = reply.send(ok.then_some(m));
                }
            });
            Mutex::new(tx)
        });
        let (tx, rx) = std::sync::mpsc::channel();
        worker.lock().unwrap().send((set, tx)).ok()?;
        rx.recv().ok().flatten()
    }
    pub fn set(m: &[f32; 25]) -> bool {
        call(Some(*m)).is_some()
    }
    pub fn get() -> Option<[f32; 25]> {
        call(None)
    }
}
#[cfg(not(windows))]
mod mag {
    use std::sync::Mutex;
    pub const IDENTITY: [f32; 25] = {
        let mut m = [0.; 25];
        let mut i = 0;
        while i < 5 {
            m[i * 6] = 1.;
            i += 1;
        }
        m
    };
    pub static OWNER: Mutex<Option<String>> = Mutex::new(None);
    pub fn set(_m: &[f32; 25]) -> bool {
        false
    }
    pub fn get() -> Option<[f32; 25]> {
        None
    }
}
fn saturation_matrix(amount: i32) -> [f32; 25] {
    let mut m = mag::IDENTITY;
    let s = 1. + amount.clamp(-100, 60) as f32 / 100.;
    for (i, y) in [0.2126, 0.7152, 0.0722].into_iter().enumerate() {
        for j in 0..3 {
            m[i * 5 + j] = (1. - s) * y + if i == j { s } else { 0. };
        }
    }
    m
}
fn matrix(c: &Color) -> [f32; 25] {
    let mut m = saturation_matrix(c.saturation);
    for ch in 0..3 {
        let (mut sum, mut cross, mut var) = (0., 0., 0.);
        for i in 0..256 {
            let x = (i as f64 + 0.5) / 256.;
            let y = tone(c, ch, x);
            sum += y;
            cross += (x - 0.5) * y;
            var += (x - 0.5).powi(2);
        }
        let a = cross / var;
        let b = sum / 256. - a / 2.;
        for j in 0..3 {
            m[20 + j] += b as f32 * m[ch * 5 + j];
            m[ch * 5 + j] *= a as f32;
        }
    }
    m
}
fn filtered(device: &str) -> bool {
    mag::OWNER.lock().unwrap().as_deref() == Some(device)
}
fn release(device: &str) {
    let mut owner = mag::OWNER.lock().unwrap();
    if owner.as_deref() == Some(device) && mag::set(&mag::IDENTITY) {
        *owner = None;
    }
}
fn shown(device: &str, c: &Color) -> bool {
    let owned = filtered(device);
    let single = monitors().len() == 1;
    if owned && !single {
        return false;
    }
    let needs_sat = single && c.saturation != 0;
    match read_ramp(device) {
        Some(r) => {
            r.iter().zip(ramp(c)).all(|(a, b)| a.abs_diff(b) <= 512)
                && if needs_sat {
                    owned && mag::get() == Some(saturation_matrix(c.saturation))
                } else {
                    !owned
                }
        }
        None => {
            if neutral_curve(c) && !needs_sat {
                !owned
            } else {
                owned && mag::get() == Some(matrix(c))
            }
        }
    }
}
#[cfg(windows)]
mod nv {
    // Digital vibrance through the NVIDIA driver interface, as the NVIDIA
    // Control Panel does. The functions are looked up by their interface ids.
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    #[repr(C)]
    #[derive(Default)]
    struct Info {
        version: u32,
        current: i32,
        min: i32,
        max: i32,
    }
    type Enum = unsafe extern "C" fn(u32, *mut isize) -> i32;
    type Name = unsafe extern "C" fn(isize, *mut [u8; 64]) -> i32;
    type Get = unsafe extern "C" fn(isize, u32, *mut Info) -> i32;
    type Set = unsafe extern "C" fn(isize, u32, i32) -> i32;
    struct Api {
        enumerate: Enum,
        name: Name,
        get: Get,
        set: Set,
    }
    fn api() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let dll: Vec<u16> = "nvapi64.dll\0".encode_utf16().collect();
            let lib = LoadLibraryW(dll.as_ptr());
            if lib.is_null() {
                return None;
            }
            let query: unsafe extern "C" fn(u32) -> *const c_void = std::mem::transmute(
                GetProcAddress(lib, c"nvapi_QueryInterface".as_ptr().cast())?,
            );
            let f = |id| {
                let p = query(id);
                (!p.is_null()).then_some(p)
            };
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(f(0x0150E828)?);
            if init() != 0 {
                return None;
            }
            Some(Api {
                enumerate: std::mem::transmute::<*const c_void, Enum>(f(0x9ABDD40D)?),
                name: std::mem::transmute::<*const c_void, Name>(f(0x22A78B05)?),
                get: std::mem::transmute::<*const c_void, Get>(f(0x4085DE45)?),
                set: std::mem::transmute::<*const c_void, Set>(f(0x172409B4)?),
            })
        })
        .as_ref()
    }
    fn handle(device: &str) -> Option<isize> {
        let api = api()?;
        (0..16).find_map(|i| unsafe {
            let mut h = 0;
            if (api.enumerate)(i, &mut h) != 0 {
                return None;
            }
            let mut name = [0u8; 64];
            if (api.name)(h, &mut name) != 0 {
                return None;
            }
            let n = name.iter().position(|c| *c == 0).unwrap_or(64);
            (std::str::from_utf8(&name[..n]).ok()? == device).then_some(h)
        })
    }
    fn info(h: isize) -> Option<Info> {
        let mut i = Info {
            version: std::mem::size_of::<Info>() as u32 | 1 << 16,
            ..Default::default()
        };
        (unsafe { (api()?.get)(h, 0, &mut i) } == 0 && i.max > 0).then_some(i)
    }
    pub fn available(device: &str) -> bool {
        handle(device).and_then(info).is_some()
    }
    /// Percent from 50 (driver default) to 100.
    pub fn get(device: &str) -> Option<i32> {
        let i = info(handle(device)?)?;
        let span = (i.max - i.min).max(1) as f64;
        Some(50 + ((i.current - i.min) as f64 * 50. / span).round() as i32)
    }
    pub fn set(device: &str, percent: i32) -> bool {
        let Some(h) = handle(device) else {
            return false;
        };
        let Some(i) = info(h) else {
            return false;
        };
        let span = (i.max - i.min) as f64;
        let level = i.min + ((percent.clamp(50, 100) - 50) as f64 * span / 50.).round() as i32;
        i.current == level || unsafe { (api().unwrap().set)(h, 0, level) } == 0
    }
}

#[cfg(not(windows))]
mod nv {
    pub fn available(_device: &str) -> bool {
        false
    }
    pub fn get(_device: &str) -> Option<i32> {
        None
    }
    pub fn set(_device: &str, _percent: i32) -> bool {
        false
    }
}
// Colours QUANT keeps applied, shared with the watcher thread.
static ACTIVE: Mutex<BTreeMap<String, Color>> = Mutex::new(BTreeMap::new());
/// Applies the saved colours and keeps them: a game or the lock screen may
/// reset the ramp, so check every few seconds and restore it.
pub fn start(settings: &Settings) {
    *ACTIVE.lock().unwrap() = settings.monitors.clone();
    std::thread::spawn(|| {
        loop {
            {
                let active = ACTIVE.lock().unwrap();
                let devices = if active.is_empty() {
                    vec![]
                } else {
                    monitors()
                };
                let owner = mag::OWNER.lock().unwrap().clone();
                if let Some(owner) = owner {
                    if devices.len() != 1 || !devices.iter().any(|d| d.0 == owner) {
                        release(&owner);
                    }
                }
                for (device, c) in active.iter() {
                    if !devices.iter().any(|d| d.0 == *device) {
                        continue;
                    }
                    if !shown(device, c)
                        || (c.vibrance != 50 && nv::get(device).is_some_and(|v| v != c.vibrance))
                    {
                        let _ = apply(device, c);
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}
fn commit(device: &str, before: &Color, c: &Color) -> std::result::Result<(), String> {
    let mut active = ACTIVE.lock().unwrap();
    if let Err(e) = apply(device, c) {
        let _ = apply(device, before);
        return Err(e);
    }
    if *c == Color::default() {
        active.remove(device);
    } else {
        active.insert(device.into(), *c);
    }
    Ok(())
}
/// Asks for administrator rights once to let Windows accept the full ramp range.
#[cfg(windows)]
fn allow_full_range() {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let args = wide(
        "add \"HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ICM\" /v GdiIcmGammaRange /t REG_DWORD /d 256 /f",
    );
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("runas").as_ptr(),
            wide("reg.exe").as_ptr(),
            args.as_ptr(),
            std::ptr::null(),
            0,
        );
    }
}

#[cfg(not(windows))]
fn allow_full_range() {}

fn swatches(ui: &mut Ui) {
    // Reference patches are drawn once, without applying the screen transform twice.
    let r = ui.allocate_space(vec2(ui.available_width(), 30.)).1;
    let colors = [
        [0, 0, 0],
        [12, 12, 12],
        [26, 26, 26],
        [46, 46, 46],
        [86, 86, 86],
        [135, 135, 135],
        [180, 180, 180],
        [220, 220, 220],
        [240, 240, 240],
        [255, 255, 255],
        [232, 83, 86],
        [240, 171, 69],
        [157, 211, 76],
        [58, 184, 158],
        [58, 138, 237],
        [153, 110, 216],
    ];
    let w = (r.width() + 3.) / colors.len() as f32;
    for (i, [a, b, c]) in colors.into_iter().enumerate() {
        let patch = Rect::from_min_size(r.min + vec2(w * i as f32, 0.), vec2(w - 3., r.height()));
        ui.painter()
            .rect_filled(patch, 4, Color32::from_rgb(a, b, c));
    }
}
impl App {
    pub fn display_ui(&mut self, ui: &mut Ui) {
        let en = self.p.en;
        let t = |a, b| tr(en, a, b);
        let list = monitors();
        if list.is_empty() {
            ui.label(t("Žádný monitor.", "No monitor found."));
            return;
        }
        let d = &mut self.display;
        let small = controls::compact(ui);
        let multi = list.len() > 1;
        d.monitor = d.monitor.min(list.len() - 1);
        if multi {
            let mut id = list[d.monitor].0.clone();
            controls::dropdown(
                ui,
                "display-monitor",
                t("Monitor", "Display"),
                &mut id,
                &list,
            );
            d.monitor = list.iter().position(|m| m.0 == id).unwrap_or(0);
        }
        let device = &list[d.monitor].0;
        if d.nvidia.as_ref().is_none_or(|(dev, _)| dev != device) {
            d.nvidia = Some((device.clone(), nv::available(device)));
            d.undo = None;
            d.pending = None;
            d.error.clear();
            d.full_range = false;
            d.feedback.clear();
            d.confirm = None;
        }
        let nv = d.nvidia.as_ref().is_some_and(|(_, v)| *v);
        let settings = &mut self.p.display;
        let before = settings
            .monitors
            .get(device)
            .copied()
            .unwrap_or_else(|| Color {
                vibrance: nv::get(device).unwrap_or(50),
                ..Default::default()
            });
        let mut c = d.pending.take().unwrap_or(before);
        if !small {
            if !multi {
                ui.label(RichText::new(&list[0].1).font(controls::font(15., true)));
            }
            swatches(ui);
            ui.add_space(4.);
        }
        if tabs(
            ui,
            "display-page",
            &mut d.tab,
            &[t("Obraz", "Picture"), "RGB", t("Profily", "Profiles")],
        ) {
            d.confirm = None;
            d.feedback.clear();
        }
        ui.add_space(if small { 4. } else { 9. });
        if !d.error.is_empty() {
            ui.colored_label(RED, &d.error);
        }
        let mut reset = false;
        match d.tab {
            0 => {
                if nv {
                    number(
                        ui,
                        t("Živost NVIDIA %", "NVIDIA vibrance %"),
                        &mut c.vibrance,
                        50,
                        100,
                    );
                }
                if !multi {
                    number(ui, t("Sytost", "Saturation"), &mut c.saturation, -100, 60);
                }
                number(ui, t("Stíny", "Shadows"), &mut c.shadows, -100, 100);
                number(
                    ui,
                    t("Detaily ve tmě", "Black equalizer"),
                    &mut c.blacks,
                    0,
                    100,
                );
                number(
                    ui,
                    t("Střední tóny", "Midtones"),
                    &mut c.midtones,
                    -100,
                    100,
                );
                number(
                    ui,
                    t("Kontrast tónů", "Tone contrast"),
                    &mut c.clarity,
                    -100,
                    100,
                );
                number(ui, t("Světla", "Highlights"), &mut c.highlights, -100, 100);
                number(ui, t("Teplota", "Warmth"), &mut c.warmth, -100, 100);
            }
            1 => {
                tabs(
                    ui,
                    "display-channel",
                    &mut d.channel,
                    &[
                        t("Vše", "All"),
                        t("Červená", "Red"),
                        t("Zelená", "Green"),
                        t("Modrá", "Blue"),
                    ],
                );
                let mut value = c.rgb[d.channel.saturating_sub(1)];
                number(ui, t("Jas", "Brightness"), &mut value.brightness, 0, 100);
                number(ui, t("Kontrast", "Contrast"), &mut value.contrast, 0, 100);
                controls::scaled_number(ui, t("Gama", "Gamma"), &mut value.gamma, 30, 280, 100);
                edit_channels(&mut c, d.channel, value);
            }
            _ => {
                if !small {
                    ui.label(
                        RichText::new(t("Rychlé předvolby", "Quick presets"))
                            .font(controls::font(14., true)),
                    );
                }
                for group in 0..2 {
                    ui.columns(3, |cols| {
                        for (i, title) in [
                            t("Tmavé scény", "Dark scenes"),
                            t("Živé barvy", "Vivid"),
                            t("Večer", "Evening"),
                            t("Noční hra", "Night game"),
                            t("Mlha", "Haze"),
                            t("Sníh", "Snow"),
                        ][group * 3..group * 3 + 3]
                            .iter()
                            .enumerate()
                        {
                            let mut profile = preset(group * 3 + i);
                            if multi {
                                profile.saturation = 0;
                            }
                            if !nv {
                                profile.vibrance = 50;
                            }
                            if action_cell(&mut cols[i], title, c == profile) {
                                c = profile;
                                d.confirm = None;
                                d.feedback.clear();
                            }
                        }
                    });
                }
                let names: Vec<_> = settings
                    .presets
                    .iter()
                    .map(|(name, _)| (name.clone(), name.clone()))
                    .collect();
                if !names.is_empty() {
                    if !small {
                        ui.label(
                            RichText::new(t("Uložené profily", "Saved profiles"))
                                .font(controls::font(14., true)),
                        );
                    }
                    if !names.iter().any(|(name, _)| name == &d.preset) {
                        d.preset = names[0].0.clone();
                    }
                    let prev = d.preset.clone();
                    let row = ui
                        .allocate_space(vec2(ui.available_width(), if small { 31. } else { 40. }))
                        .1;
                    controls::combo(
                        ui,
                        row,
                        "color-profile",
                        t("Uložené profily", "Saved profiles"),
                        &mut d.preset,
                        &names,
                    );
                    if d.preset != prev {
                        d.confirm = None;
                        d.feedback.clear();
                    }
                    ui.columns(3, |cols| {
                        if primary(&mut cols[0], t("Použít", "Apply")) {
                            if let Some((_, saved)) =
                                settings.presets.iter().find(|(n, _)| n == &d.preset)
                            {
                                c = *saved;
                                if !nv {
                                    c.vibrance = 50;
                                }
                                if multi {
                                    c.saturation = 0;
                                }
                                d.feedback = format!("{} · {}", t("Vybráno", "Selected"), d.preset);
                                d.confirm = None;
                            }
                        }
                        let key = format!("replace:{}", d.preset);
                        let confirm = d.confirm.as_ref() == Some(&key);
                        if action_cell(
                            &mut cols[1],
                            if confirm {
                                t("Potvrdit", "Confirm")
                            } else {
                                t("Přepsat", "Overwrite")
                            },
                            false,
                        ) {
                            if confirm {
                                settings.save_profile(&d.preset, c);
                                d.confirm = None;
                                d.feedback = format!("{} · {}", t("Uloženo", "Saved"), d.preset);
                            } else {
                                d.confirm = Some(key);
                                d.feedback = format!(
                                    "{} · {}",
                                    t(
                                        "Přepsat nastavením monitoru?",
                                        "Replace with current display settings?"
                                    ),
                                    d.preset
                                );
                            }
                        }
                        let key = format!("delete:{}", d.preset);
                        let confirm = d.confirm.as_ref() == Some(&key);
                        if action_cell(
                            &mut cols[2],
                            if confirm {
                                t("Potvrdit", "Confirm")
                            } else {
                                t("Smazat", "Delete")
                            },
                            false,
                        ) {
                            if confirm {
                                settings.presets.retain(|(n, _)| n != &d.preset);
                                d.confirm = None;
                                d.feedback = t("Profil smazán", "Profile deleted").into();
                            } else {
                                d.confirm = Some(key);
                            }
                        }
                    });
                }
                let row = ui
                    .allocate_space(vec2(ui.available_width(), if small { 34. } else { 42. }))
                    .1;
                let b = row.with_min_x(row.right() - if small { 98. } else { 140. });
                if place(
                    ui,
                    row.with_max_x(b.left() - 7.),
                    TextEdit::singleline(&mut d.name)
                        .hint_text(t("Nový název", "New profile name"))
                        .char_limit(64)
                        .margin(Margin::symmetric(8, 4))
                        .vertical_align(Align::Center),
                )
                .changed()
                {
                    d.confirm = None;
                    d.feedback.clear();
                }
                let name = d.name.trim().to_owned();
                let exists = settings.presets.iter().any(|(n, _)| n == &name);
                let key = format!("save:{name}");
                let confirm = d.confirm.as_ref() == Some(&key);
                let title = if confirm {
                    t("Potvrdit", "Confirm")
                } else if exists {
                    t("Přepsat", "Overwrite")
                } else {
                    t("Uložit", "Save")
                };
                let mut save = ui.new_child(UiBuilder::new().max_rect(b));
                if name.is_empty() {
                    save.disable();
                }
                if controls::button(&mut save, b, title, true, true).clicked() {
                    if exists && !confirm {
                        d.confirm = Some(key);
                    } else {
                        settings.save_profile(&name, c);
                        d.preset = name;
                        d.feedback = t("Profil uložen", "Profile saved").into();
                        d.confirm = None;
                        d.name.clear();
                    }
                }
                if !d.feedback.is_empty() && d.error.is_empty() {
                    ui.colored_label(green(), &d.feedback);
                }
            }
        }
        ui.add_space(if small { 3. } else { 8. });
        ui.columns(2, |cols| {
            if cols[0]
                .add_enabled_ui(d.undo.is_some(), |ui| {
                    action_cell(ui, t("Vrátit změnu", "Undo change"), false)
                })
                .inner
            {
                c = d.undo.unwrap_or(before);
            }
            if action_cell(&mut cols[1], t("Výchozí", "Restore defaults"), false) {
                c = Color::default();
                reset = true;
            }
        });
        if c != before || reset {
            if ui.input(|i| i.pointer.primary_down()) {
                d.pending = Some(c);
            } else {
                d.full_range = false;
                match commit(device, &before, &c) {
                    Ok(()) => {
                        d.error.clear();
                        d.undo = Some(before);
                        if c == Color::default() {
                            settings.monitors.remove(device);
                        } else {
                            settings.monitors.insert(device.clone(), c);
                        }
                    }
                    Err(e) => {
                        d.feedback.clear();
                        d.full_range = e == "range";
                        d.error=match e.as_str(){
                            "range"=>t("Windows odmítl křivku. Zkus menší změnu.","Windows rejected the curve. Try a smaller adjustment."),
                            "multiple"=>t("Windows blokuje křivku. Filtr nelze omezit na jeden monitor.","Windows blocked the curve. The filter cannot target just one display."),
                            "locked"=>t("Filtr není dostupný. Zkus vypnout HDR nebo Noční světlo.","Filter unavailable. Try turning off HDR or Night light."),
                            "nvidia"=>t("Ovladač odmítl změnu živosti.","The driver rejected the vibrance adjustment."),
                            _=>t("Monitor nejde nastavit.","Cannot adjust this monitor."),
                        }.into();
                    }
                }
                ui.ctx().request_repaint();
            }
        }
        if filtered(device) && read_ramp(device).is_none() {
            hint(
                ui,
                t(
                    "Křivka je zamčená. Stíny, světla a gama jsou přibližné.",
                    "The curve is locked. Shadows, highlights and gamma are approximate.",
                ),
            );
        } else if multi {
            hint(
                ui,
                t(
                    "Přídavná sytost funguje jen s jedním připojeným monitorem.",
                    "Extra saturation requires a single connected display.",
                ),
            );
        } else if d.tab == 0 {
            hint(
                ui,
                t(
                    "Změny se použijí po puštění posuvníku. Kladné stíny zesvětlí tmavá místa, záporná světla ztlumí jasné plochy.",
                    "Release a slider to apply. Raise shadows for dark areas and lower highlights for bright ones.",
                ),
            );
        } else if d.tab == 1 {
            hint(
                ui,
                t(
                    "Vše mění jen upravenou hodnotu ve všech kanálech. Zobrazené hodnoty vycházejí z červené.",
                    "All links only the adjustment you edit. Values shown are from the red channel.",
                ),
            );
        }
        if d.full_range {
            hint(
                ui,
                t(
                    "Plný rozsah mění systémový registr Windows a vyžaduje správce.",
                    "Full range changes the Windows registry and requires administrator access.",
                ),
            );
            if action_cell(ui, t("Povolit plný rozsah", "Allow full range"), false) {
                allow_full_range();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_updates_and_visibility() {
        let mut s = Settings::default();
        s.save_profile("Game", preset(0));
        s.save_profile("Work", preset(1));
        s.save_profile("Game", preset(3));
        assert_eq!(
            s.presets,
            vec![("Game".into(), preset(3)), ("Work".into(), preset(1))]
        );
        let old: Color = serde_json::from_str(r#"{"shadows":12}"#).unwrap();
        assert_eq!(old.blacks, 0);
        for i in 0..6 {
            let r = ramp(&preset(i));
            assert!(r[..256].windows(2).all(|p| p[0] <= p[1]));
        }
        assert!(ramp(&preset(3))[12] > ramp(&Color::default())[12]);
    }
    #[test]
    fn tone_ranges_and_color_balance() {
        for shadows in [-100, 0, 100] {
            for highlights in [-100, 0, 100] {
                let c = Color {
                    shadows,
                    highlights,
                    ..Default::default()
                };
                let r = ramp(&c);
                assert!(r[..256].windows(2).all(|p| p[0] <= p[1]));
                assert_eq!((r[0], r[255]), (0, 65535));
            }
        }
        let base = ramp(&Color::default());
        let lift = ramp(&Color {
            shadows: 80,
            highlights: -80,
            ..Default::default()
        });
        assert!(lift[50] > base[50] && lift[210] < base[210]);
        let warm = ramp(&Color {
            warmth: 60,
            ..Default::default()
        });
        assert!(warm[640] < warm[128]);
        for amount in [-100, 0, 60] {
            let m = saturation_matrix(amount);
            for j in 0..3 {
                assert!((m[j] + m[5 + j] + m[10 + j] - 1.0).abs() < 0.0001);
            }
        }
        assert!(saturation_matrix(40)[0] > 1.);
        assert_eq!(saturation_matrix(0), mag::IDENTITY);
        for i in 0..3 {
            assert_ne!(ramp(&preset(i)), base);
        }
    }
    #[test]
    fn channel_link_is_non_destructive() {
        let mut c = Color::default();
        c.rgb[1].brightness = 62;
        c.rgb[2].gamma = 154;
        let old = c;
        edit_channels(&mut c, 0, old.rgb[0]);
        assert_eq!(c, old);
        edit_channels(
            &mut c,
            0,
            Channel {
                contrast: 67,
                ..old.rgb[0]
            },
        );
        assert!(c.rgb.iter().all(|p| p.contrast == 67));
        assert_eq!(c.rgb[1].brightness, 62);
        assert_eq!(c.rgb[2].gamma, 154);
        assert_eq!(serde_json::from_value::<Color>(json!(c)).unwrap(), c);
    }
    #[test]
    fn identity_and_curves() {
        let id = ramp(&Color::default());
        for i in 0..256 {
            assert!(id[i].abs_diff((i * 257) as u16) <= 1, "{i}");
        }
        let mut c = Color::default();
        c.rgb[0].brightness = 70;
        c.rgb[2].gamma = 200;
        let r = ramp(&c);
        assert!(r[128] > id[128]);
        assert_eq!(&r[256..512], &id[256..512]);
        assert!(r[512 + 64] > id[64]);
        // Old settings without a field keep their defaults.
        let old: Settings =
            serde_json::from_str(r#"{"presets":[["CS2",{"vibrance":80}]]}"#).unwrap();
        assert_eq!(old.presets[0].1.rgb, Color::default().rgb);
        let near = |a: [f32; 25], b: [f32; 25]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(near(matrix(&Color::default()), mag::IDENTITY));
        let lift = matrix(&c);
        assert!(lift[20] > 0. && lift[22] > 0. && lift[21].abs() < 1e-5);
        assert!([6, 18, 24].iter().all(|i| (lift[*i] - 1.).abs() < 1e-5) && lift[12] < 1.);
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "Briefly changes and restores the real monitor colours"]
    fn live_ramp_and_vibrance() {
        let (device, label) = monitors().into_iter().next().unwrap();
        println!("{device} {label} dc={:?}", with_dc(&device, |_| ()));
        if let Some(before) = read_ramp(&device) {
            let mut c = Color::default();
            c.vibrance = nv::get(&device).unwrap_or(50);
            c.rgb = [Channel {
                brightness: 55,
                contrast: 50,
                gamma: 110,
            }; 3];
            apply(&device, &c).unwrap();
            let got = read_ramp(&device).unwrap();
            assert!(got.iter().zip(ramp(&c)).all(|(a, b)| a.abs_diff(b) <= 512));
            with_dc(&device, |dc| unsafe {
                SetDeviceGammaRamp(dc, before.as_ptr().cast())
            });
        } else {
            println!("gamma ramp locked on {device}, testing the screen filter");
            let mut c = Color::default();
            c.vibrance = nv::get(&device).unwrap_or(50);
            c.rgb[0].brightness = 55;
            let d = device.clone();
            std::thread::spawn(move || apply(&d, &c))
                .join()
                .unwrap()
                .unwrap();
            assert!(filtered(&device));
            assert!(shown(&device, &c));
            c.rgb = Color::default().rgb;
            apply(&device, &c).unwrap();
            assert!(!filtered(&device));
            assert_eq!(mag::get(), Some(mag::IDENTITY));
        }
        println!("nvapi vibrance: {:?}", nv::get(&device));
        if let Some(v) = nv::get(&device) {
            assert!(nv::set(&device, 60));
            assert_eq!(nv::get(&device), Some(60));
            assert!(nv::set(&device, v));
            println!("vibrance restored to {v}");
        }
    }
}

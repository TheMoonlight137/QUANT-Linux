use super::AppHandle;
use quant::engine::Result;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::atomic::{AtomicBool, Ordering::SeqCst},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Session {
    pub picking: bool,
    pub running: bool,
    pub countdown: u64,
    pub done: u64,
    pub tab: usize,
    pub confirm_clear: bool,
    pub status: String,
}
impl Session {
    pub fn active(&self) -> bool {
        self.picking || self.running
    }
}
pub static ACTIVE: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
#[derive(Deserialize, Clone, Copy, Serialize, PartialEq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
    pub delay: u32,
}
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Plan {
    pub points: Vec<Point>,
    pub button: String,
    pub interval: u32,
    pub cycles: u32,
    pub countdown: u32,
    pub double: bool,
}
impl Plan {
    fn validate(&self) -> Result<()> {
        if self.points.len() > 100
            || !(30..=60000).contains(&self.interval)
            || self.points.iter().any(|p| !(30..=60000).contains(&p.delay))
            || self.cycles > 10000
            || !(1..=15).contains(&self.countdown)
            || !matches!(self.button.as_str(), "left" | "right" | "middle")
        {
            return Err("invalid".into());
        }
        Ok(())
    }
    fn step(&self, i: u64) -> (Option<Point>, u32) {
        let point = self
            .points
            .get((i % self.points.len().max(1) as u64) as usize)
            .copied();
        (point, point.map_or(self.interval, |p| p.delay))
    }
    pub fn total(&self) -> u64 {
        self.cycles as u64 * self.points.len().max(1) as u64
    }
}

// Linux input codes (linux/input-event-codes.h).
const KEY_ESC: u32 = 1;
const KEY_F6: u32 = 64;
const KEY_F7: u32 = 65;

mod evdev {
    use super::*;
    use std::ffi::{c_char, c_int, c_ulong, c_void};
    unsafe extern "C" {
        fn open(path: *const c_char, flags: c_int, ...) -> c_int;
        fn close(fd: c_int) -> c_int;
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }
    fn refresh() -> Vec<c_int> {
        let mut fds = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/dev/input") {
            for e in entries.flatten() {
                let name = e.file_name();
                if !name.to_string_lossy().starts_with("event") {
                    continue;
                }
                let path = std::ffi::CString::new(e.path().to_string_lossy().as_bytes()).ok();
                if let Some(path) = path {
                    let fd = unsafe { open(path.as_ptr(), 0) };
                    if fd >= 0 {
                        fds.push(fd);
                    }
                }
            }
        }
        fds
    }
    /// Current global key state; works on Wayland without a focused window.
    pub fn query(bit: u32) -> Option<bool> {
        static FDS: std::sync::OnceLock<std::sync::Mutex<Vec<c_int>>> = std::sync::OnceLock::new();
        let mut fds = FDS.get_or_init(|| std::sync::Mutex::new(refresh())).lock().unwrap();
        if fds.is_empty() {
            *fds = refresh();
        }
        if fds.is_empty() {
            return None;
        }
        let mut state = [0u8; 128];
        // EVIOCGKEY(len) = _IOC(_IOC_READ, 'E', 0x18, len)
        let request: c_ulong = (2u64 << 30) | ((state.len() as u64) << 16) | ((b'E' as u64) << 8) | 0x18;
        let mut any = false;
        let mut down = false;
        for &fd in fds.iter() {
            state.fill(0);
            if unsafe { ioctl(fd, request, state.as_mut_ptr() as *mut c_void) } >= 0 {
                any = true;
                let idx = (bit / 8) as usize;
                if idx < state.len() && state[idx] & (1 << (bit % 8)) != 0 {
                    down = true;
                }
            }
        }
        any.then_some(down)
    }
    #[allow(dead_code)]
    fn close_all(fds: &[c_int]) {
        for &fd in fds {
            unsafe { close(fd) };
        }
    }
}

fn vk_key(vk: u16) -> Option<u32> {
    match vk {
        0x1b => Some(KEY_ESC),
        0x75 => Some(KEY_F6),
        0x76 => Some(KEY_F7),
        _ => None,
    }
}
fn held(key: u16) -> bool {
    vk_key(key).and_then(evdev::query).unwrap_or(false)
}
pub(crate) fn key_down(vk: u16) -> bool {
    held(vk)
}
fn hypr_socket() -> Option<UnixStream> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
    UnixStream::connect(format!("{runtime}/hypr/{sig}/.socket.sock")).ok()
}
fn hypr_command(cmd: &str) -> Option<String> {
    let mut s = hypr_socket()?;
    s.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    s.write_all(cmd.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    Some(out)
}
fn cursor() -> Result<super::POINT> {
    if let Some(out) = hypr_command("cursorpos")
        && let Some((x, y)) = out.trim().split_once(',')
        && let (Ok(x), Ok(y)) = (x.trim().parse::<i32>(), y.trim().parse::<i32>())
    {
        return Ok(super::POINT { x, y });
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_none()
        && let Ok(out) = std::process::Command::new("xdotool").args(["getmouselocation", "--shell"]).output()
        && out.status.success()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        let val = |name: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(name)?.trim().parse::<i32>().ok())
        };
        if let (Some(x), Some(y)) = (val("X="), val("Y=")) {
            return Ok(super::POINT { x, y });
        }
    }
    if let Ok(out) = std::process::Command::new("hyprctl").arg("cursorpos").output()
        && out.status.success()
        && let Some((x, y)) = String::from_utf8_lossy(&out.stdout).trim().split_once(',')
        && let (Ok(x), Ok(y)) = (x.trim().parse::<i32>(), y.trim().parse::<i32>())
    {
        return Ok(super::POINT { x, y });
    }
    Err("cursor".into())
}
fn on_screen(p: super::POINT) -> bool {
    super::monitors().iter().any(|r| {
        p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
    })
}
fn move_cursor(target: super::POINT) -> Result<()> {
    // Hyprland's IPC cursor movement is exact and works for native Wayland windows.
    if hypr_socket().is_some() {
        let expr = format!("dispatch hl.dsp.cursor.move({{x={},y={}}})", target.x, target.y);
        let ok = hypr_command(&expr).is_some()
            || std::process::Command::new("hyprctl")
                .args(["dispatch", &format!("hl.dsp.cursor.move({{x={},y={}}})", target.x, target.y)])
                .status()
                .is_ok_and(|s| s.success());
        if ok {
            // Let the compositor finish moving before pressing.
            let start = Instant::now();
            loop {
                if let Ok(now) = cursor()
                    && (now.x - target.x).abs() <= 2
                    && (now.y - target.y).abs() <= 2
                {
                    return Ok(());
                }
                if start.elapsed() >= Duration::from_millis(400) {
                    break;
                }
                thread::sleep(Duration::from_millis(8));
            }
        }
    }
    // Generic fallback: X11 absolute move, then calibrated uinput absolute move.
    if std::env::var_os("WAYLAND_DISPLAY").is_none()
        && std::process::Command::new("xdotool")
            .args(["mousemove", &target.x.to_string(), &target.y.to_string()])
            .status()
            .is_ok_and(|s| s.success())
    {
        return Ok(());
    }
    // ydotoold maps its absolute range (0..1920) across the union desktop width.
    let total_w = super::monitors()
        .iter()
        .map(|r| r.right)
        .max()
        .unwrap_or(1920)
        .max(1) as f64;
    let origin_x = super::monitors().iter().map(|r| r.left).min().unwrap_or(0);
    let origin_y = super::monitors().iter().map(|r| r.top).min().unwrap_or(0);
    let k = 1920.0 / total_w;
    let ux = ((target.x - origin_x) as f64 * k).round() as i64;
    let uy = ((target.y - origin_y) as f64 * k).round() as i64;
    if std::process::Command::new("ydotool")
        .args(["mousemove", "--absolute", "-x", &ux.to_string(), "-y", &uy.to_string()])
        .status()
        .is_ok_and(|s| s.success())
    {
        return Ok(());
    }
    Err("cursor".into())
}
fn send_click(button: &str) -> Result<()> {
    let code = match button {
        "right" => "0xC1",
        "middle" => "0xC2",
        _ => "0xC0",
    };
    let ok = std::process::Command::new("ydotool")
        .args(["click", code])
        .status()
        .is_ok_and(|s| s.success());
    if !ok && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        let xbtn = match button {
            "right" => "3",
            "middle" => "2",
            _ => "1",
        };
        return std::process::Command::new("xdotool")
            .args(["click", xbtn])
            .status()
            .map_err(|_| "blocked".to_string())
            .and_then(|s| if s.success() { Ok(()) } else { Err("blocked".into()) });
    }
    if ok { Ok(()) } else { Err("blocked".into()) }
}
fn stopped() -> bool {
    CANCEL.load(SeqCst) || held(0x1b) || held(0x75)
}
fn pause(ms: u32) -> bool {
    let end = Instant::now() + Duration::from_millis(ms as u64);
    while !stopped() {
        let remaining = end.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return true;
        }
        thread::sleep(remaining.min(Duration::from_millis(12)));
    }
    false
}
fn click(point: Option<Point>, button: &str) -> Result<()> {
    let target = match point {
        Some(p) => super::POINT { x: p.x, y: p.y },
        None => cursor()?,
    };
    if !on_screen(target) {
        return Err("screen".into());
    }
    if point.is_some() {
        move_cursor(target)?;
    }
    let now = cursor()?;
    if (now.x - target.x).abs() > 2 || (now.y - target.y).abs() > 2 {
        return Err("screen".into());
    }
    if stopped() {
        return Ok(());
    }
    send_click(button)
}
fn run(app: &AppHandle, p: &Plan) -> Result<()> {
    for n in (1..=p.countdown).rev() {
        let _ = app.emit("click-count", n);
        if !pause(1000) {
            return Ok(());
        }
    }
    let _ = app.emit("click-count", 0);
    let total = p.total();
    let mut i = 0;
    while !stopped() && (total == 0 || i < total) {
        let (pt, delay) = p.step(i);
        click(pt, &p.button)?;
        if p.double && pause(65) {
            click(pt, &p.button)?;
        }
        i += 1;
        let _ = app.emit("click-progress", i);
        if i != total && !pause(delay) {
            break;
        }
    }
    Ok(())
}
fn collect(app: &AppHandle, max: usize, en: bool) -> Result<()> {
    let mut hud = super::point_hud::Hud::new();
    let mut flash = None::<Instant>;
    let mut before = held(0x76);
    let mut left = max;
    while !stopped() && left > 0 {
        let key = held(0x76);
        let p = cursor()?;
        if key && !before {
            app.emit("click-point", (p.x, p.y)).map_err(|_| "cursor")?;
            left -= 1;
            flash = Some(Instant::now());
        }
        hud.update(
            p,
            100 - left,
            flash.is_some_and(|t| t.elapsed() < Duration::from_millis(480)),
            en,
        );
        before = key;
        thread::sleep(Duration::from_millis(13));
    }
    Ok(())
}
pub fn click_start(app: AppHandle, plan: Plan, pick: bool, en: bool) -> Result<()> {
    plan.validate()?;
    if ACTIVE.swap(true, SeqCst) {
        return Err("active".into());
    }
    CANCEL.store(false, SeqCst);
    thread::spawn(move || {
        let result = if pick {
            collect(&app, 100 - plan.points.len(), en)
        } else {
            run(&app, &plan)
        };
        ACTIVE.store(false, SeqCst);
        let _ = app.emit("click-end", result.err().unwrap_or_default());
    });
    Ok(())
}
pub fn click_stop() {
    CANCEL.store(true, SeqCst)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordered_plan_without_mouse_input() {
        let mut p = Plan {
            points: vec![],
            button: "left".into(),
            interval: 150,
            cycles: 2,
            countdown: 3,
            double: false,
        };
        assert!(p.validate().is_ok());
        assert_eq!(p.step(0).1, 150);
        p.points = vec![
            Point { x: -500, y: 9, delay: 125 },
            Point { x: 300, y: 4, delay: 600 },
        ];
        assert_eq!(
            (0..p.total())
                .map(|i| {
                    let (q, t) = p.step(i);
                    (q.unwrap().x, t)
                })
                .collect::<Vec<_>>(),
            [(-500, 125), (300, 600), (-500, 125), (300, 600)]
        );
        p.cycles = 0;
        assert_eq!(p.total(), 0);
        p.points[1].delay = 0;
        assert!(p.validate().is_err());
    }
}

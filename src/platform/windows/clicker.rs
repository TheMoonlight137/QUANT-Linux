use super::AppHandle;
use quant::engine::Result;
use serde::{Deserialize, Serialize};
use std::{
    sync::atomic::{AtomicBool, Ordering::SeqCst},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint};
use windows_sys::Win32::{
    Foundation::POINT,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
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
fn held(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}
fn stopped() -> bool {
    CANCEL.load(SeqCst) || held(VK_ESCAPE) || held(VK_F6)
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
fn cursor() -> Result<POINT> {
    let mut p = POINT::default();
    if unsafe { GetCursorPos(&mut p) } == 0 {
        return Err("cursor".into());
    }
    Ok(p)
}
fn click(point: Option<Point>, button: &str) -> Result<()> {
    let target = match point {
        Some(p) => POINT { x: p.x, y: p.y },
        None => cursor()?,
    };
    unsafe {
        if MonitorFromPoint(target, MONITOR_DEFAULTTONULL).is_null() {
            return Err("screen".into());
        }
        let mut pid = 0;
        GetWindowThreadProcessId(GetAncestor(WindowFromPoint(target), GA_ROOT), &mut pid);
        if pid == std::process::id() {
            return Err("self".into());
        }
        if point.is_some() && SetCursorPos(target.x, target.y) == 0 {
            return Err("cursor".into());
        }
        let now = cursor()?;
        if now.x != target.x || now.y != target.y {
            return Err("screen".into());
        }
        if stopped() {
            return Ok(());
        }
        let (a, b) = match button {
            "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
            _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        };
        let pair = [a, b].map(|flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        });
        let sent = SendInput(2, pair.as_ptr(), size_of::<INPUT>() as i32);
        if sent == 1 {
            SendInput(1, &pair[1], size_of::<INPUT>() as i32);
        }
        if sent != 2 {
            return Err("blocked".into());
        }
    }
    Ok(())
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
    let mut before = held(VK_F7);
    let mut left = max;
    while !stopped() && left > 0 {
        let key = held(VK_F7);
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
            Point {
                x: -500,
                y: 9,
                delay: 125,
            },
            Point {
                x: 300,
                y: 4,
                delay: 600,
            },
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

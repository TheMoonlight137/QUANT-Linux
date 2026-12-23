#[cfg(windows)]
include!("platform/windows/point_hud.rs");

#[cfg(not(windows))]
mod linux {
    use crate::*;
    /// Feedback label shown while picking auto-clicker points. On Wayland the
    /// same live coordinates are shown in the auto-clicker panel status line.
    pub struct Hud {
        last: Option<(i32, i32, usize, bool)>,
    }
    impl Hud {
        pub fn new() -> Self {
            Self { last: None }
        }
        pub fn update(&mut self, p: POINT, count: usize, saved: bool, _en: bool) {
            self.last = Some((p.x, p.y, count, saved));
        }
    }
}
#[cfg(not(windows))]
pub use linux::*;

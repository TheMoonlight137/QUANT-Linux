#[cfg(windows)]
include!("platform/windows/overlay.rs");

#[cfg(not(windows))]
mod linux {
    use crate::*;
    pub fn elapsed(n: u64) -> String {
        format!("{:02}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
    }
    /// Floating recording/clip badge. On Wayland an application cannot place
    /// an unmanaged click-through window over other windows without a
    /// compositor specific layer shell, so the timer stays in the main UI.
    pub struct Banner;
    impl Banner {
        pub fn new() -> Self {
            Self
        }
        pub fn badge(&mut self, _label: &str, _style: isize, _monitor: RECT, _corner: usize, _alpha: u8) {}
        pub fn show(&mut self, _label: &str, _style: isize, _monitor: RECT, _at_top: bool) {}
    }
    /// Recording badge, clip badge, English, monitor, corner and opacity.
    pub type Badge = (bool, bool, bool, u32, usize, u8);
    pub fn watch(app: AppHandle, _settings: Arc<Mutex<Badge>>) {
        std::thread::spawn(move || {
            while !app.quit.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(400));
            }
        });
    }
    #[test]
    fn timer_keeps_hours() {
        assert_eq!(elapsed(7324), "02:02:04");
    }
}
#[cfg(not(windows))]
pub use linux::*;

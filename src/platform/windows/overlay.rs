//! Independent, non-interactive windows for recording time and translated captions.
use super::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::HWND, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
};

pub fn elapsed(n: u64) -> String {
    format!("{:02}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60)
}
unsafe extern "system" fn draw(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(h, msg, w, l);
        }
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut ps);
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let style = GetWindowLongPtrW(h, GWLP_USERDATA);
        let bg = CreateSolidBrush(if style == 1 { 0x24205a } else { 0x191510 });
        FillRect(dc, &r, bg);
        DeleteObject(bg);
        let font = CreateFontW(
            if style == 0 { -21 } else { -16 },
            0,
            0,
            0,
            FW_SEMIBOLD as _,
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            0,
            0,
            CLEARTYPE_QUALITY as _,
            0,
            windows_sys::w!("Segoe UI"),
        );
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as _);
        SetTextColor(dc, if style == 2 { 0xaceb62 } else { 0xffffff });
        let mut label = [0u16; 2048];
        let n = GetWindowTextW(h, label.as_mut_ptr(), 2048);
        r.left += 10;
        r.right -= 10;
        r.top += 6;
        r.bottom -= 6;
        let flags = DT_NOPREFIX
            | DT_CENTER
            | if style == 0 {
                DT_WORDBREAK | DT_END_ELLIPSIS
            } else {
                DT_SINGLELINE | DT_VCENTER
            };
        DrawTextW(dc, label.as_ptr(), n, &mut r, flags);
        SelectObject(dc, old);
        DeleteObject(font);
        EndPaint(h, &ps);
        0
    }
}
pub struct Banner {
    h: HWND,
    last: String,
    left: bool,
    alpha: u8,
}
impl Banner {
    pub fn new() -> Self {
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(draw),
                hInstance: GetModuleHandleW(null()),
                lpszClassName: windows_sys::w!("QUANTBanner"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_LAYERED
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT,
                class.lpszClassName,
                null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                class.hInstance,
                null(),
            );
            if !h.is_null() {
                SetLayeredWindowAttributes(h, 0, 232, LWA_ALPHA);
                SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE);
            }
            Self {
                h,
                last: String::new(),
                left: false,
                alpha: 232,
            }
        }
    }
    /// `corner`: 0 top right, 1 top left, 2 bottom right, 3 bottom left.
    pub fn badge(&mut self, label: &str, style: isize, monitor: RECT, corner: usize, alpha: u8) {
        self.left = corner % 2 == 1;
        if self.alpha != alpha && !self.h.is_null() {
            self.alpha = alpha;
            unsafe { SetLayeredWindowAttributes(self.h, 0, alpha, LWA_ALPHA) };
        }
        self.show(label, style, monitor, corner < 2)
    }
    pub fn show(&mut self, label: &str, style: isize, monitor: RECT, at_top: bool) {
        if self.h.is_null() {
            return;
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, self.h, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            let signature = format!(
                "{style}:{at_top}:{}:{}:{}:{label}",
                self.left, monitor.left, monitor.top
            );
            if self.last == signature {
                return;
            }
            self.last = signature;
            if label.is_empty() {
                ShowWindow(self.h, SW_HIDE);
                return;
            }
            let text: Vec<u16> = label.encode_utf16().chain([0]).collect();
            let w = (monitor.right - monitor.left - 32).clamp(
                120,
                match style {
                    0 => 800,
                    _ => 186,
                },
            );
            let h = match style {
                0 => 92,
                _ => 36,
            };
            let x = if style == 0 {
                (monitor.left + monitor.right - w) / 2
            } else if self.left {
                monitor.left + 18
            } else {
                monitor.right - w - 18
            };
            let y = if at_top {
                monitor.top + if style == 0 { 62 } else { 16 }
            } else {
                monitor.bottom - h - 56
            };
            SetWindowLongPtrW(self.h, GWLP_USERDATA, style);
            SetWindowTextW(self.h, text.as_ptr());
            SetWindowPos(
                self.h,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            InvalidateRect(self.h, null(), 0);
            UpdateWindow(self.h);
        }
    }
}
impl Drop for Banner {
    fn drop(&mut self) {
        if !self.h.is_null() {
            unsafe {
                DestroyWindow(self.h);
            }
        }
    }
}
/// Recording badge, clip badge, English, monitor, corner and opacity.
pub type Badge = (bool, bool, bool, u32, usize, u8);
pub fn watch(app: AppHandle, settings: Arc<Mutex<Badge>>) {
    std::thread::spawn(move || {
        let mut badge = None;
        while !app.quit.load(SeqCst) {
            let v = app.hub.view();
            let (rec, clips, en, monitor, corner, alpha) = *settings.lock().unwrap();
            let label = if rec && v.recording {
                format!("REC   {}", elapsed(v.elapsed))
            } else if clips && v.replay {
                format!("{}   {} s", layout::tr(en, "KLIPY", "CLIPS"), v.buffered)
            } else {
                String::new()
            };
            if label.is_empty() {
                badge = None
            } else {
                let screens = monitors();
                if let Some(&screen) = screens.get(monitor as usize).or_else(|| screens.first()) {
                    badge.get_or_insert_with(Banner::new).badge(
                        &label,
                        if v.recording && rec { 1 } else { 2 },
                        screen,
                        corner,
                        alpha,
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(if badge.is_some() {
                160
            } else {
                650
            }));
        }
    });
}
#[test]
fn timer_keeps_hours() {
    assert_eq!(elapsed(7324), "02:02:04");
}

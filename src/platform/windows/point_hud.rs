//! Click-through feedback on the picker thread. Never takes focus or captures input.
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

unsafe extern "system" fn paint(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(h, msg, w, l);
        }
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut ps);
        let mut rect = RECT::default();
        GetClientRect(h, &mut rect);
        let mut text = [0u16; 128];
        let n = GetWindowTextW(h, text.as_mut_ptr(), text.len() as i32);
        let flash = GetWindowLongPtrW(h, GWLP_USERDATA) != 0;
        let brush = CreateSolidBrush(if flash { 0x385721 } else { 0x201818 });
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
        let font = CreateFontW(
            -16,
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
        SetTextColor(dc, if flash { 0xffffff } else { 0xa0e560 });
        DrawTextW(
            dc,
            text.as_ptr(),
            n,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(dc, old);
        DeleteObject(font);
        EndPaint(h, &ps);
        0
    }
}
pub struct Hud {
    window: HWND,
    last: Option<(i32, i32, usize, bool)>,
}
impl Hud {
    pub fn new() -> Self {
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(paint),
                hInstance: GetModuleHandleW(null()),
                lpszClassName: windows_sys::w!("QUANTPointHint"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE,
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
            if !window.is_null() {
                SetLayeredWindowAttributes(window, 0, 248, LWA_ALPHA);
            }
            Self { window, last: None }
        }
    }
    pub fn update(&mut self, p: POINT, count: usize, saved: bool, en: bool) {
        let h = self.window;
        if h.is_null() {
            return;
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, h, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            let state = (p.x, p.y, count, saved);
            if self.last == Some(state) {
                return;
            }
            self.last = Some(state);
            let label = match (saved, en) {
                (true, true) => "Saved",
                (true, false) => "Uloženo",
                (false, true) => "F7 Add",
                (false, false) => "F7 Přidat",
            };
            let end = if en { "F6 Done" } else { "F6 Konec" };
            let text: Vec<u16> = format!(
                "{label}   ·   {count}/100   ·   {}, {}   ·   {end}",
                p.x, p.y
            )
            .encode_utf16()
            .chain([0])
            .collect();
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            if GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
                return;
            }
            let r = info.rcMonitor;
            let (w, b) = (366, 38);
            let x = (p.x + 18).clamp(r.left, (r.right - w).max(r.left));
            let y = if p.y + 24 + b > r.bottom {
                p.y - 16 - b
            } else {
                p.y + 24
            };
            SetWindowLongPtrW(h, GWLP_USERDATA, saved as isize);
            SetWindowTextW(h, text.as_ptr());
            SetWindowPos(h, HWND_TOPMOST, x, y, w, b, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            InvalidateRect(h, null(), 0);
            UpdateWindow(h);
        }
    }
}
impl Drop for Hud {
    fn drop(&mut self) {
        if !self.window.is_null() {
            unsafe {
                DestroyWindow(self.window);
            }
        }
    }
}

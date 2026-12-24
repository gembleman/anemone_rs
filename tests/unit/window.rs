use super::*;
use windows_sys::Win32::{
    Foundation::POINT,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, LWA_ALPHA, SetLayeredWindowAttributes, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        WS_VISIBLE, WindowFromPoint,
    },
};

struct Popup(HWND);

impl Popup {
    fn new(ex_style: u32) -> Self {
        let class = crate::win32::to_wide("BUTTON");
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_VISIBLE,
                40,
                40,
                200,
                120,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        Self(hwnd)
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

fn window_at(x: i32, y: i32) -> HWND {
    unsafe { WindowFromPoint(POINT { x, y }) }
}

#[test]
fn points_outside_the_window_region_reach_the_window_below() {
    let below = Popup::new(0);
    let overlay = Popup::new(WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP);
    assert_ne!(
        unsafe { SetLayeredWindowAttributes(overlay.0, 0, 255, LWA_ALPHA) },
        0
    );
    let inside = (40 + 20, 40 + 20);
    let outside = (40 + 150, 40 + 90);
    assert_eq!(window_at(outside.0, outside.1), overlay.0);

    let mut region = WindowRegion::default();
    let text = [RECT {
        left: 10,
        top: 10,
        right: 60,
        bottom: 40,
    }];
    region.apply(overlay.0, Some(&text));
    assert_eq!(window_at(inside.0, inside.1), overlay.0);
    assert_eq!(window_at(outside.0, outside.1), below.0);

    region.apply(overlay.0, Some(&[]));
    assert_eq!(window_at(inside.0, inside.1), below.0);

    region.apply(overlay.0, None);
    assert_eq!(window_at(outside.0, outside.1), overlay.0);
}

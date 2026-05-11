use windows::Win32::{
    Foundation::HWND,
    UI::HiDpi::{GetDpiForSystem, GetDpiForWindow},
    UI::WindowsAndMessaging::USER_DEFAULT_SCREEN_DPI,
};

pub const BASE_DPI: u32 = USER_DEFAULT_SCREEN_DPI;

pub fn dpi_for_window(hwnd: HWND) -> u32 {
    unsafe {
        if !hwnd.0.is_null() {
            let dpi = GetDpiForWindow(hwnd);
            if dpi > 0 {
                return dpi;
            }
        }
        let sys = GetDpiForSystem();
        if sys > 0 { sys } else { BASE_DPI }
    }
}

#[inline]
pub fn scale(value: i32, dpi: u32) -> i32 {
    ((value as i64) * (dpi as i64) / (BASE_DPI as i64)) as i32
}

#[inline]
pub fn scale_for_window(value: i32, hwnd: HWND) -> i32 {
    scale(value, dpi_for_window(hwnd))
}

#[inline]
pub fn scale_font_for_window(logical_height: i32, hwnd: HWND) -> i32 {
    scale_for_window(logical_height, hwnd)
}

#[inline]
pub fn scale_font_for_system(logical_height: i32) -> i32 {
    let dpi = unsafe { GetDpiForSystem() };
    let dpi = if dpi > 0 { dpi } else { BASE_DPI };
    scale(logical_height, dpi)
}

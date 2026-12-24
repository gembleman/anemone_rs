use std::mem::zeroed;

use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        CombineRgn, CreateRectRgn, DeleteObject, RGN_ERROR, RGN_OR, ScreenToClient, SetWindowRgn,
    },
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetClientRect, GetWindowLongW, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT,
        HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, MINMAXINFO, SW_HIDE,
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongW, SetWindowPos,
        ShowWindow, WS_EX_TRANSPARENT,
    },
};

pub fn set_window_visible(hwnd: HWND, visible: bool) {
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

pub fn set_topmost(hwnd: HWND, topmost: bool) {
    unsafe {
        let hwnd_insert = if topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let _ = SetWindowPos(
            hwnd,
            hwnd_insert,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn set_click_through(hwnd: HWND, click_through: bool) {
    unsafe {
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let mask = WS_EX_TRANSPARENT;
        let new_style = if click_through {
            style | mask
        } else {
            style & !mask
        };
        SetWindowLongW(hwnd, GWL_EXSTYLE, new_style as i32);
    }
}

pub fn hit_test_resize_border(hwnd: HWND, x: i32, y: i32, border_width: i32) -> Option<i32> {
    unsafe {
        let mut rc: RECT = zeroed();
        if GetClientRect(hwnd, &mut rc) == 0 {
            return None;
        }

        let mut pt = POINT { x, y };
        let _ = ScreenToClient(hwnd, &mut pt);

        let w = rc.right;
        let h = rc.bottom;

        if pt.y < border_width {
            if pt.x < border_width {
                return Some(HTTOPLEFT as i32);
            } else if pt.x >= w - border_width {
                return Some(HTTOPRIGHT as i32);
            }
            return Some(HTTOP as i32);
        }

        if pt.y >= h - border_width {
            if pt.x < border_width {
                return Some(HTBOTTOMLEFT as i32);
            } else if pt.x >= w - border_width {
                return Some(HTBOTTOMRIGHT as i32);
            }
            return Some(HTBOTTOM as i32);
        }

        if pt.x < border_width {
            return Some(HTLEFT as i32);
        }
        if pt.x >= w - border_width {
            return Some(HTRIGHT as i32);
        }

        None
    }
}

pub fn set_min_track_size(mm: &mut MINMAXINFO, min_width: i32, min_height: i32) {
    mm.ptMinTrackSize.x = min_width;
    mm.ptMinTrackSize.y = min_height;
}

#[derive(Debug, Default)]
pub struct WindowRegion(Option<Vec<[i32; 4]>>);

impl WindowRegion {
    pub fn apply(&mut self, hwnd: HWND, rects: Option<&[RECT]>) {
        let next = rects.map(|rects| {
            rects
                .iter()
                .map(|rect| [rect.left, rect.top, rect.right, rect.bottom])
                .collect::<Vec<_>>()
        });
        if next == self.0 {
            return;
        }
        if set_window_region(hwnd, next.as_deref()) {
            self.0 = next;
        } else {
            tracing::warn!("window region update failed");
        }
    }
}

fn set_window_region(hwnd: HWND, rects: Option<&[[i32; 4]]>) -> bool {
    unsafe {
        let Some(rects) = rects else {
            return SetWindowRgn(hwnd, std::ptr::null_mut(), 1) != 0;
        };
        let region = CreateRectRgn(0, 0, 0, 0);
        if region.is_null() {
            return false;
        }
        for &[left, top, right, bottom] in rects {
            let part = CreateRectRgn(left, top, right, bottom);
            if part.is_null() {
                DeleteObject(region);
                return false;
            }
            let combined = CombineRgn(region, region, part, RGN_OR);
            DeleteObject(part);
            if combined == RGN_ERROR {
                DeleteObject(region);
                return false;
            }
        }
        if SetWindowRgn(hwnd, region, 1) == 0 {
            DeleteObject(region);
            return false;
        }
        true
    }
}

#[cfg(test)]
#[path = "../tests/unit/window.rs"]
mod tests;

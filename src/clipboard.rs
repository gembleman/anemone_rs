use windows::Win32::{
    Foundation::*,
    System::DataExchange::*,
    System::Memory::{GlobalLock, GlobalUnlock},
    UI::WindowsAndMessaging::*,
};

use crate::constants::CF_UNICODETEXT;

pub struct ClipboardWatcher {
    hwnd: HWND,
    next_viewer: HWND,
    watching: bool,
    ignore_next: bool,
}

impl ClipboardWatcher {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            next_viewer: HWND::default(),
            watching: false,
            ignore_next: false,
        }
    }

    pub fn start(&mut self) {
        if !self.watching {
            unsafe {
                self.next_viewer = SetClipboardViewer(self.hwnd)
                    .inspect_err(|e| tracing::warn!("SetClipboardViewer failed: {e}"))
                    .unwrap_or_default();
            }
            self.watching = true;
            self.ignore_next = true;
        }
    }

    pub fn stop(&mut self) {
        if self.watching {
            unsafe {
                let _ = ChangeClipboardChain(self.hwnd, self.next_viewer);
            }
            self.next_viewer = HWND::default();
            self.watching = false;
        }
    }

    pub fn restart(&mut self) {
        self.stop();
        self.start();
    }

    pub fn is_watching(&self) -> bool {
        self.watching
    }

    pub fn on_draw_clipboard(&mut self) -> Option<String> {
        if !self.next_viewer.is_invalid() {
            unsafe {
                let _ = SendMessageW(
                    self.next_viewer,
                    WM_DRAWCLIPBOARD,
                    Some(WPARAM(0)),
                    Some(LPARAM(0)),
                );
            }
        }

        if self.ignore_next {
            self.ignore_next = false;
            return None;
        }

        self.get_text()
    }

    pub fn on_change_chain(&mut self, wparam: WPARAM, lparam: LPARAM) {
        let removed = HWND(wparam.0 as *mut _);
        let next = HWND(lparam.0 as *mut _);

        if removed == self.next_viewer {
            self.next_viewer = next;
        } else if !self.next_viewer.is_invalid() {
            unsafe {
                let _ = SendMessageW(
                    self.next_viewer,
                    WM_CHANGECBCHAIN,
                    Some(wparam),
                    Some(lparam),
                );
            }
        }
    }

    pub fn get_text(&self) -> Option<String> {
        unsafe {
            if OpenClipboard(Some(self.hwnd)).is_err() {
                return None;
            }

            let result = (|| {
                if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
                    return None;
                }

                let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
                let ptr = GlobalLock(std::mem::transmute(handle)) as *const u16;
                if ptr.is_null() {
                    return None;
                }

                let mut len = 0;
                while *ptr.add(len) != 0 {
                    len += 1;
                }

                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);

                let _ = GlobalUnlock(std::mem::transmute(handle));
                Some(text)
            })();

            let _ = CloseClipboard();
            result
        }
    }

    pub fn ignore_next_change(&mut self) {
        self.ignore_next = true;
    }
}

impl Drop for ClipboardWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

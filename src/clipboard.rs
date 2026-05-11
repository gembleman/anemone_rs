use windows::Win32::{
    Foundation::*,
    System::DataExchange::*,
    System::Memory::{GlobalLock, GlobalUnlock},
};

use crate::constants::CF_UNICODETEXT;

pub struct ClipboardWatcher {
    hwnd: HWND,
    watching: bool,
    ignore_next: bool,
}

impl ClipboardWatcher {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            watching: false,
            ignore_next: false,
        }
    }

    pub fn start(&mut self) {
        if !self.watching {
            unsafe {
                if let Err(e) = AddClipboardFormatListener(self.hwnd) {
                    tracing::warn!("AddClipboardFormatListener failed: {e}");
                    return;
                }
            }
            self.watching = true;
            self.ignore_next = true;
        }
    }

    pub fn stop(&mut self) {
        if self.watching {
            unsafe {
                let _ = RemoveClipboardFormatListener(self.hwnd);
            }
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

    pub fn on_clipboard_update(&mut self) -> Option<String> {
        if self.ignore_next {
            self.ignore_next = false;
            return None;
        }
        self.get_text()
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

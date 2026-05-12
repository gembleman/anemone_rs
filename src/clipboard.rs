use windows::Win32::{
    Foundation::*,
    System::DataExchange::*,
    System::Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    System::Ole::CF_UNICODETEXT,
};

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

            let format = CF_UNICODETEXT.0 as u32;
            let result = (|| {
                if IsClipboardFormatAvailable(format).is_err() {
                    return None;
                }

                let handle = GetClipboardData(format).ok()?;
                let hglobal = windows::Win32::Foundation::HGLOBAL(handle.0);
                let byte_size = GlobalSize(hglobal);
                if byte_size == 0 {
                    return None;
                }
                if !byte_size.is_multiple_of(2) {
                    tracing::warn!(
                        "CF_UNICODETEXT 가 홀수 바이트 크기({}); 손상 가능성, 마지막 바이트 무시",
                        byte_size
                    );
                }
                let max_words = byte_size / 2;

                let ptr = GlobalLock(hglobal) as *const u16;
                if ptr.is_null() {
                    return None;
                }

                let mut len = 0;
                while len < max_words && *ptr.add(len) != 0 {
                    len += 1;
                }

                let slice = std::slice::from_raw_parts(ptr, len);
                let text = String::from_utf16_lossy(slice);

                let _ = GlobalUnlock(hglobal);
                Some(text)
            })();

            let _ = CloseClipboard();
            result
        }
    }

}

impl Drop for ClipboardWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

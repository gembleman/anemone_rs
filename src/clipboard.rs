use windows::Win32::{
    Foundation::*,
    System::DataExchange::*,
    System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
    System::Ole::CF_UNICODETEXT,
};
use windows::core::Result;

pub(crate) struct ClipboardGuard;

impl ClipboardGuard {
    pub(crate) fn open(owner: HWND) -> Result<Self> {
        unsafe { OpenClipboard(Some(owner))? };
        Ok(Self)
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

pub(crate) struct OwnedGlobalMemory(Option<HGLOBAL>);

impl OwnedGlobalMemory {
    pub(crate) fn allocate(bytes: usize) -> Result<Self> {
        unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }.map(|handle| Self(Some(handle)))
    }

    pub(crate) fn handle(&self) -> HGLOBAL {
        self.0
            .expect("global memory exists until ownership transfer")
    }

    pub(crate) fn release_to_system(&mut self) {
        self.0 = None;
    }
}

impl Drop for OwnedGlobalMemory {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            unsafe {
                let _ = GlobalFree(Some(handle));
            }
        }
    }
}

pub struct ClipboardWatcher {
    hwnd: HWND,
    watching: bool,
    last_sequence: u32,
}

impl ClipboardWatcher {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            watching: false,
            last_sequence: 0,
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
            self.last_sequence = unsafe { GetClipboardSequenceNumber() };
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
        let sequence = unsafe { GetClipboardSequenceNumber() };
        if sequence != 0 && sequence == self.last_sequence {
            return None;
        }
        self.last_sequence = sequence;
        self.get_text()
    }

    pub fn get_text(&self) -> Option<String> {
        unsafe {
            let _clipboard = ClipboardGuard::open(self.hwnd).ok()?;

            let format = CF_UNICODETEXT.0 as u32;
            (|| {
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
            })()
        }
    }
}

impl Drop for ClipboardWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

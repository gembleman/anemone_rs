use std::io;

use windows_sys::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
    System::DataExchange::{
        AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
        GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
        RemoveClipboardFormatListener, SetClipboardData,
    },
    System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
    System::Ole::CF_UNICODETEXT,
};

pub enum ClipboardUpdate {
    Unchanged,
    Text(String),
    TooLong,
    Retry(io::Error),
    Failed(io::Error),
}

pub enum TextRead {
    None,
    Text(String),
    TooLong,
}

pub(crate) struct ClipboardGuard;

impl ClipboardGuard {
    pub(crate) fn open(owner: HWND) -> io::Result<Self> {
        if unsafe { OpenClipboard(owner) } == 0 {
            return Err(io::Error::last_os_error());
        }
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

fn utf16_scan_limit(max_len: usize, max_words: usize) -> usize {
    if max_len == 0 {
        max_words
    } else {
        max_len.saturating_mul(2).saturating_add(1).min(max_words)
    }
}

impl OwnedGlobalMemory {
    pub(crate) fn allocate(bytes: usize) -> io::Result<Self> {
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) };
        if handle.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(Some(handle)))
        }
    }

    pub(crate) fn handle(&self) -> Option<HGLOBAL> {
        self.0
    }

    pub(crate) fn release_to_system(&mut self) {
        self.0 = None;
    }
}

impl Drop for OwnedGlobalMemory {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            unsafe {
                let _ = GlobalFree(handle);
            }
        }
    }
}

pub(crate) fn set_text(owner: HWND, text: &str) -> io::Result<()> {
    let wide = crate::win32::to_wide(text);
    let _clipboard = ClipboardGuard::open(owner)?;
    if unsafe { EmptyClipboard() } == 0 {
        return Err(io::Error::last_os_error());
    }

    let mut memory = OwnedGlobalMemory::allocate(wide.len() * 2)?;
    let Some(handle) = memory.handle() else {
        return Err(io::Error::other(
            "clipboard global memory handle을 사용할 수 없습니다",
        ));
    };
    unsafe {
        let ptr = GlobalLock(handle).cast::<u16>();
        if ptr.is_null() {
            return Err(io::Error::last_os_error());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(handle);
        if SetClipboardData(CF_UNICODETEXT as u32, handle as HANDLE).is_null() {
            return Err(io::Error::last_os_error());
        }
    }
    memory.release_to_system();
    Ok(())
}

pub struct ClipboardWatcher {
    hwnd: HWND,
    watching: bool,
    last_sequence: u32,
    pending_sequence: u32,
    read_failures: u8,
}

impl ClipboardWatcher {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            watching: false,
            last_sequence: 0,
            pending_sequence: 0,
            read_failures: 0,
        }
    }

    pub fn start(&mut self) -> io::Result<()> {
        if !self.watching {
            if unsafe { AddClipboardFormatListener(self.hwnd) } == 0 {
                return Err(io::Error::last_os_error());
            }
            self.watching = true;
            self.last_sequence = unsafe { GetClipboardSequenceNumber() };
            self.pending_sequence = 0;
            self.read_failures = 0;
        }
        Ok(())
    }

    pub fn stop(&mut self) -> io::Result<()> {
        if self.watching {
            if unsafe { RemoveClipboardFormatListener(self.hwnd) } == 0 {
                return Err(io::Error::last_os_error());
            }
            self.watching = false;
        }
        Ok(())
    }

    pub fn stop_for_window_destroy(&mut self) -> io::Result<()> {
        let result = self.stop();
        self.watching = false;
        result
    }

    pub fn is_watching(&self) -> bool {
        self.watching
    }

    pub fn on_clipboard_update(&mut self, max_len: usize) -> ClipboardUpdate {
        let sequence = unsafe { GetClipboardSequenceNumber() };
        if sequence != 0 && sequence == self.last_sequence {
            return ClipboardUpdate::Unchanged;
        }
        if sequence != self.pending_sequence {
            self.pending_sequence = sequence;
            self.read_failures = 0;
        }
        match self.get_text(max_len) {
            Ok(TextRead::None) => {
                self.last_sequence = sequence;
                self.pending_sequence = 0;
                self.read_failures = 0;
                ClipboardUpdate::Unchanged
            }
            Ok(TextRead::Text(text)) => {
                self.last_sequence = sequence;
                self.pending_sequence = 0;
                self.read_failures = 0;
                ClipboardUpdate::Text(text)
            }
            Ok(TextRead::TooLong) => {
                self.last_sequence = sequence;
                self.pending_sequence = 0;
                self.read_failures = 0;
                ClipboardUpdate::TooLong
            }
            Err(error) => {
                self.read_failures = self.read_failures.saturating_add(1);
                if self.read_failures < 3 {
                    ClipboardUpdate::Retry(error)
                } else {
                    self.last_sequence = sequence;
                    self.pending_sequence = 0;
                    self.read_failures = 0;
                    ClipboardUpdate::Failed(error)
                }
            }
        }
    }

    pub fn get_text(&self, max_len: usize) -> io::Result<TextRead> {
        let _clipboard = ClipboardGuard::open(self.hwnd)?;

        let format = CF_UNICODETEXT as u32;
        (|| {
            if unsafe { IsClipboardFormatAvailable(format) } == 0 {
                return Ok(TextRead::None);
            }

            let handle: HANDLE = unsafe { GetClipboardData(format) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let hglobal: HGLOBAL = handle;
            let byte_size = unsafe { GlobalSize(hglobal) };
            if byte_size == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "클립보드 text buffer 크기를 읽을 수 없습니다",
                ));
            }
            if !byte_size.is_multiple_of(2) {
                tracing::warn!(
                    "CF_UNICODETEXT 가 홀수 바이트 크기({}); 손상 가능성, 마지막 바이트 무시",
                    byte_size
                );
            }
            let max_words = byte_size / 2;

            let ptr = unsafe { GlobalLock(hglobal) } as *const u16;
            if ptr.is_null() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "클립보드 text buffer를 잠글 수 없습니다",
                ));
            }

            let scan_limit = utf16_scan_limit(max_len, max_words);
            let mut len = 0;
            while len < scan_limit && unsafe { *ptr.add(len) } != 0 {
                len += 1;
            }

            if max_len > 0 && len > max_len.saturating_mul(2) {
                unsafe {
                    let _ = GlobalUnlock(hglobal);
                }
                return Ok(TextRead::TooLong);
            }

            let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
            let text = String::from_utf16_lossy(slice);

            unsafe {
                let _ = GlobalUnlock(hglobal);
            }
            Ok(TextRead::Text(text))
        })()
    }
}

impl Drop for ClipboardWatcher {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            tracing::warn!("RemoveClipboardFormatListener failed during drop: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::utf16_scan_limit;

    #[test]
    fn bounded_scan_stops_at_the_first_definitely_too_long_word() {
        assert_eq!(utf16_scan_limit(3, 100), 7);
        assert_eq!(utf16_scan_limit(3, 6), 6);
    }

    #[test]
    fn zero_max_length_keeps_the_unlimited_scan() {
        assert_eq!(utf16_scan_limit(0, usize::MAX), usize::MAX);
    }
}

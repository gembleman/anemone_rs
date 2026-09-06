use std::io;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

use super::PipeError;

pub(super) struct OverlappedOp {
    pub(super) overlapped: OVERLAPPED,
}

impl OverlappedOp {
    pub(super) fn new() -> Result<Self, io::Error> {
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let overlapped = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        Ok(Self { overlapped })
    }

    pub(super) fn wait(&self, timeout_ms: u32) -> Result<bool, ()> {
        match unsafe { WaitForSingleObject(self.overlapped.hEvent, timeout_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(()),
        }
    }

    pub(super) fn cancel_and_settle(&self, pipe: HANDLE) {
        unsafe {
            let _ = CancelIoEx(pipe, &self.overlapped);
            let mut transferred = 0u32;
            let _ = GetOverlappedResult(pipe, &self.overlapped, &mut transferred, 1);
        }
    }
}

impl Drop for OverlappedOp {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.overlapped.hEvent);
        }
    }
}

pub(super) fn start_io(result: i32) -> Result<bool, PipeError> {
    if result != 0 {
        return Ok(false);
    }
    if unsafe { GetLastError() } == ERROR_IO_PENDING {
        Ok(true)
    } else {
        Err(PipeError::Disconnected)
    }
}

pub(super) unsafe fn finish_io(pipe: HANDLE, op: &OverlappedOp) -> Result<u32, PipeError> {
    unsafe {
        if op.wait(INFINITE).is_err() {
            op.cancel_and_settle(pipe);
            return Err(PipeError::Disconnected);
        }
        let mut transferred = 0u32;
        if GetOverlappedResult(pipe, &op.overlapped, &mut transferred, 1) == 0 {
            return Err(PipeError::Disconnected);
        }
        Ok(transferred)
    }
}

pub(super) unsafe fn finish_io_with_timeout(
    pipe: HANDLE,
    op: &OverlappedOp,
    timeout: Duration,
) -> Result<u32, PipeError> {
    match op.wait(timeout.as_millis().min(u32::MAX as u128) as u32) {
        Ok(true) => unsafe {
            let mut transferred = 0u32;
            if GetOverlappedResult(pipe, &op.overlapped, &mut transferred, 1) == 0 {
                return Err(PipeError::Disconnected);
            }
            Ok(transferred)
        },
        Ok(false) => {
            op.cancel_and_settle(pipe);
            Err(PipeError::Disconnected)
        }
        Err(()) => {
            op.cancel_and_settle(pipe);
            Err(PipeError::Disconnected)
        }
    }
}

pub(super) fn last_win_error() -> io::Error {
    io::Error::from_raw_os_error(unsafe { GetLastError() } as i32)
}

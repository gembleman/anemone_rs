use std::io;
use std::sync::Mutex;
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND,
    ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
    PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

use lunahook_rs::protocol::{HOOK_PIPE, HOST_PIPE, PIPE_AVAILABLE_EVENT, rpc_frame, rpc_id};

use super::PipeError;
use super::handshake;
use super::notification::{Notification, parse_notification};
use super::overlapped::{
    OverlappedOp, finish_io, finish_io_with_timeout, last_win_error, start_io,
};
use super::security::{PipeSecurity, pipe_name};

const CONNECT_TIMEOUT_MS: u32 = 15_000;

pub(crate) struct PipeServer {
    pid: u32,
    hook_pipe: HANDLE,
    host_pipe: HANDLE,
    available_event: HANDLE,
    write_lock: Mutex<()>,
}

unsafe impl Send for PipeServer {}
unsafe impl Sync for PipeServer {}

impl Drop for PipeServer {
    fn drop(&mut self) {
        unsafe {
            let _ = CancelIoEx(self.hook_pipe, std::ptr::null());
            let _ = CancelIoEx(self.host_pipe, std::ptr::null());
            let _ = DisconnectNamedPipe(self.hook_pipe);
            let _ = DisconnectNamedPipe(self.host_pipe);
            let _ = CloseHandle(self.hook_pipe);
            let _ = CloseHandle(self.host_pipe);
        }
        unsafe {
            let _ = CloseHandle(self.available_event);
        }
    }
}

impl PipeServer {
    pub fn create(pid: u32) -> Result<Self, PipeError> {
        const BUFFER_SIZE: u32 = 50_000;
        let mut security = PipeSecurity::permissive().map_err(PipeError::Create)?;

        let hook_pipe = unsafe {
            CreateNamedPipeW(
                pipe_name(HOOK_PIPE, pid).as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                1,
                BUFFER_SIZE,
                BUFFER_SIZE,
                0,
                security.as_mut_ptr(),
            )
        };
        if hook_pipe.is_null() || hook_pipe == (-1isize as HANDLE) {
            return Err(PipeError::Create(last_win_error()));
        }

        let host_pipe = unsafe {
            CreateNamedPipeW(
                pipe_name(HOST_PIPE, pid).as_ptr(),
                PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                1,
                BUFFER_SIZE,
                BUFFER_SIZE,
                0,
                security.as_mut_ptr(),
            )
        };
        if host_pipe.is_null() || host_pipe == (-1isize as HANDLE) {
            let error = last_win_error();
            unsafe {
                let _ = CloseHandle(hook_pipe);
            }
            return Err(PipeError::Create(error));
        }

        let event_name = pipe_name(PIPE_AVAILABLE_EVENT, pid);
        let event = unsafe { CreateEventW(security.as_ptr(), 0, 0, event_name.as_ptr()) };
        let event = if !event.is_null() {
            event
        } else {
            let error = io::Error::last_os_error();
            unsafe {
                let _ = CloseHandle(hook_pipe);
                let _ = CloseHandle(host_pipe);
            }
            return Err(PipeError::Create(error));
        };
        let set_result = unsafe { SetEvent(event) };
        if set_result == 0 {
            let error = io::Error::last_os_error();
            unsafe {
                let _ = CloseHandle(event);
                let _ = CloseHandle(hook_pipe);
                let _ = CloseHandle(host_pipe);
            }
            return Err(PipeError::Create(error));
        }

        Ok(Self {
            pid,
            hook_pipe,
            host_pipe,
            available_event: event,
            write_lock: Mutex::new(()),
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub(super) fn read_exact(&self, out: &mut [u8]) -> Result<(), PipeError> {
        let mut filled = 0usize;
        while filled < out.len() {
            let read_bytes = self.read_chunk(&mut out[filled..])?;
            if read_bytes == 0 {
                return Err(PipeError::Disconnected);
            }
            filled += read_bytes as usize;
        }
        Ok(())
    }

    pub(super) fn read_message(&self, out: &mut [u8]) -> Result<usize, PipeError> {
        let read_bytes = self.read_chunk(out)?;
        if read_bytes == 0 {
            return Err(PipeError::Disconnected);
        }
        Ok(read_bytes as usize)
    }

    fn read_chunk(&self, out: &mut [u8]) -> Result<u32, PipeError> {
        let mut op = OverlappedOp::new().map_err(PipeError::Create)?;
        unsafe {
            let mut transferred = 0u32;
            start_io(ReadFile(
                self.hook_pipe,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut transferred,
                &mut op.overlapped,
            ))?
        };
        unsafe { finish_io(self.hook_pipe, &op) }
    }

    pub fn wait_connect(&self) -> Result<(), PipeError> {
        self.wait_connect_within(Duration::from_millis(u64::from(CONNECT_TIMEOUT_MS)))
    }

    fn wait_connect_within(&self, timeout: Duration) -> Result<(), PipeError> {
        self.connect_one(self.hook_pipe, timeout)?;
        self.connect_one(self.host_pipe, timeout)
    }

    fn connect_one(&self, pipe: HANDLE, timeout: Duration) -> Result<(), PipeError> {
        let mut op = OverlappedOp::new().map_err(PipeError::Create)?;
        let started = unsafe { ConnectNamedPipe(pipe, &mut op.overlapped) };
        let pending = if started != 0 || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
            false
        } else {
            start_io(0)?
        };
        if !pending {
            return Ok(());
        }
        match op.wait(timeout.as_millis().min(u32::MAX as u128) as u32) {
            Ok(true) => {
                let mut transferred = 0u32;
                if unsafe { GetOverlappedResult(pipe, &op.overlapped, &mut transferred, 1) } == 0 {
                    Err(PipeError::Disconnected)
                } else {
                    Ok(())
                }
            }
            Ok(false) => {
                op.cancel_and_settle(pipe);
                Err(PipeError::ConnectTimeout)
            }
            Err(()) => {
                op.cancel_and_settle(pipe);
                Err(PipeError::Disconnected)
            }
        }
    }

    pub fn handshake(&self) -> Result<String, PipeError> {
        handshake::perform_handshake(self)
    }

    pub fn read_notification(&self, out: &mut [u8]) -> Option<Notification> {
        let read_bytes = match self.read_chunk(out) {
            Ok(bytes) => bytes as usize,
            Err(PipeError::Disconnected) => return None,
            Err(error) => {
                tracing::warn!("파이프 읽기 실패: {error}");
                return None;
            }
        };
        if read_bytes == 0 || read_bytes > out.len() {
            return None;
        }
        parse_notification(&out[..read_bytes])
    }

    pub fn write_command(&self, command: &[u8]) -> Result<(), PipeError> {
        self.write_command_with_timeout(command, None)
    }

    fn write_command_with_timeout(
        &self,
        command: &[u8],
        timeout: Option<Duration>,
    ) -> Result<(), PipeError> {
        let guard = self
            .write_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut op = OverlappedOp::new().map_err(PipeError::Create)?;
        unsafe {
            let mut transferred = 0u32;
            start_io(WriteFile(
                self.host_pipe,
                command.as_ptr(),
                command.len() as u32,
                &mut transferred,
                &mut op.overlapped,
            ))?;
            if let Some(timeout) = timeout {
                finish_io_with_timeout(self.host_pipe, &op, timeout)?;
            } else {
                finish_io(self.host_pipe, &op)?;
            }
        }
        drop(guard);
        Ok(())
    }
    pub fn shutdown(&self) {
        let detach = rpc_frame(rpc_id::DETACH, &[]).unwrap_or_else(|| {
            tracing::error!("DETACH 프레임이 파이프 버퍼 크기를 초과했습니다 (있을 수 없는 상황)");
            Vec::new()
        });
        self.cancel_pending();
        let _ = self.write_command_with_timeout(&detach, Some(Duration::from_millis(500)));
    }

    pub fn cancel_pending(&self) {
        unsafe {
            let _ = CancelIoEx(self.hook_pipe, std::ptr::null());
            let _ = CancelIoEx(self.host_pipe, std::ptr::null());
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/pipe_client/server.rs"]
mod tests;

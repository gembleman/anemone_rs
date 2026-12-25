mod helper;
mod same_bitness;

use std::io;
use std::os::windows::io::{FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Threading::{
    IsWow64Process, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_CREATE_THREAD,
    PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};

use super::Arch;

pub use helper::{inject_via_helper, uninject_via_helper};
pub use same_bitness::{inject_same_bitness, uninject_same_bitness};

#[derive(Debug, thiserror::Error)]
pub enum InjectError {
    #[error("대상 프로세스를 열 수 없습니다 (관리자 권한이 필요할 수 있습니다): {0}")]
    OpenProcess(io::Error),
    #[error("대상 프로세스에 메모리를 할당할 수 없습니다: {0}")]
    AllocFailed(io::Error),
    #[error("DLL 경로를 대상 프로세스에 쓰지 못했습니다: {0}")]
    WriteFailed(io::Error),
    #[error("원격 스레드를 만들지 못했습니다: {0}")]
    ThreadFailed(io::Error),
    #[error("LoadLibraryW 스레드가 실패했습니다 (DLL 로드 거부 또는 의존성 누락)")]
    LoadFailed,
    #[error("인젝션이 제한 시간 안에 끝나지 않았습니다")]
    Timeout,
    #[error("원격 스레드 대기에 실패했습니다: {0}")]
    WaitFailed(io::Error),
    #[error("x86 게임 인젝터 헬퍼가 없거나 실패했습니다: {0}")]
    Helper(String),
    #[error("프로세스 비트니스를 판별하지 못했습니다: {0}")]
    ArchDetection(io::Error),
}

pub unsafe fn detect_arch(pid: u32) -> Result<Arch, InjectError> {
    unsafe {
        let process = open_process(pid)?;
        let result = detect_arch_of(process);
        let _ = CloseHandle(process);
        result
    }
}

pub fn hold_process(pid: u32) -> Result<OwnedHandle, InjectError> {
    let process = open_process(pid)?;
    Ok(unsafe { OwnedHandle::from_raw_handle(process) })
}

unsafe fn detect_arch_of(process: HANDLE) -> Result<Arch, InjectError> {
    let mut wow64 = 0i32;
    unsafe {
        if IsWow64Process(process, &mut wow64) == 0 {
            return Err(InjectError::ArchDetection(io::Error::last_os_error()));
        }
        Ok(if wow64 != 0 { Arch::X86 } else { Arch::X64 })
    }
}

fn open_process(pid: u32) -> Result<HANDLE, InjectError> {
    fn injection_rights() -> PROCESS_ACCESS_RIGHTS {
        PROCESS_CREATE_THREAD
            | PROCESS_QUERY_INFORMATION
            | PROCESS_VM_OPERATION
            | PROCESS_VM_WRITE
            | PROCESS_VM_READ
    }
    let process = unsafe { OpenProcess(injection_rights(), 0, pid) };
    if process.is_null() {
        Err(InjectError::OpenProcess(io::Error::last_os_error()))
    } else {
        Ok(process)
    }
}

fn last_win_error() -> io::Error {
    io::Error::from_raw_os_error(unsafe { GetLastError() } as i32)
}

fn classify_wait_result(wait: u32, wait_error: Option<io::Error>) -> Result<(), InjectError> {
    match wait {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err(InjectError::Timeout),
        WAIT_FAILED => {
            Err(InjectError::WaitFailed(wait_error.unwrap_or_else(|| {
                io::Error::other("WaitForSingleObject failed")
            })))
        }
        other => Err(InjectError::WaitFailed(io::Error::other(format!(
            "WaitForSingleObject returned unexpected status 0x{other:08X}"
        )))),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/inject/mod.rs"]
mod tests;

use std::ffi::c_void;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
};
use windows::Win32::System::Threading::{
    CreateRemoteThread, GetExitCodeThread, IsWow64Process, OpenProcess, PROCESS_ACCESS_RIGHTS,
    PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ,
    PROCESS_VM_WRITE, WaitForSingleObject,
};
use windows::core::{Error as WinError, PCWSTR};

use super::Arch;

#[derive(Debug, thiserror::Error)]
pub enum InjectError {
    #[error("대상 프로세스를 열 수 없습니다 (관리자 권한이 필요할 수 있습니다): {0}")]
    OpenProcess(WinError),
    #[error("대상 프로세스에 메모리를 할당할 수 없습니다: {0}")]
    AllocFailed(WinError),
    #[error("DLL 경로를 대상 프로세스에 쓰지 못했습니다: {0}")]
    WriteFailed(WinError),
    #[error("원격 스레드를 만들지 못했습니다: {0}")]
    ThreadFailed(WinError),
    #[error("LoadLibraryW 스레드가 실패했습니다 (DLL 로드 거부 또는 의존성 누락)")]
    LoadFailed,
    #[error("인젝션이 제한 시간 안에 끝나지 않았습니다")]
    Timeout,
    #[error("x86 게임 인젝터 헬퍼가 없거나 실패했습니다: {0}")]
    Helper(String),
    #[error("프로세스 비트니스를 판별하지 못했습니다: {0}")]
    ArchDetection(WinError),
}

pub unsafe fn detect_arch(pid: u32) -> Result<Arch, InjectError> {
    unsafe {
        let process = open_process(pid)?;
        let result = detect_arch_of(process);
        let _ = CloseHandle(process);
        result
    }
}

unsafe fn detect_arch_of(process: HANDLE) -> Result<Arch, InjectError> {
    let mut wow64 = windows::core::BOOL::default();
    unsafe {
        IsWow64Process(process, &mut wow64).map_err(InjectError::ArchDetection)?;
        Ok(if wow64.as_bool() {
            Arch::X86
        } else {
            Arch::X64
        })
    }
}

pub unsafe fn inject_same_bitness(pid: u32, dll_path: &Path) -> Result<(), InjectError> {
    use std::os::windows::ffi::OsStrExt;

    unsafe {
        let process = open_process(pid)?;

        let load_library: unsafe extern "system" fn(*mut c_void) -> u32 = {
            let kernel32 = GetModuleHandleW(PCWSTR::from_raw(
                windows::core::w!("kernel32.dll").as_ptr(),
            ))
            .map_err(InjectError::ThreadFailed)?;
            let address = GetProcAddress(kernel32, windows::core::s!("LoadLibraryW"))
                .ok_or(InjectError::LoadFailed)?;
            std::mem::transmute(address)
        };

        let mut path_utf16: Vec<u16> = dll_path.as_os_str().encode_wide().collect();
        path_utf16.push(0);
        let bytes = std::slice::from_raw_parts(
            path_utf16.as_ptr().cast::<u8>(),
            path_utf16.len() * std::mem::size_of::<u16>(),
        );

        let remote = VirtualAllocEx(
            process,
            None,
            bytes.len(),
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            let error = WinError::from(windows::core::HRESULT::from_win32(
                windows::Win32::Foundation::GetLastError().0,
            ));
            let _ = CloseHandle(process);
            return Err(InjectError::AllocFailed(error));
        }

        if let Err(error) =
            WriteProcessMemory(process, remote, bytes.as_ptr().cast(), bytes.len(), None)
        {
            cleanup_remote(&process, remote);
            let _ = CloseHandle(process);
            return Err(InjectError::WriteFailed(error));
        }

        match CreateRemoteThread(
            process,
            None,
            0,
            Some(load_library),
            Some(remote.cast_const()),
            0,
            None,
        ) {
            Ok(thread) => run_injection_thread(thread, &process, remote),
            Err(error) => {
                cleanup_remote(&process, remote);
                let _ = CloseHandle(process);
                Err(InjectError::ThreadFailed(error))
            }
        }
    }
}

unsafe fn run_injection_thread(
    thread: HANDLE,
    process: &HANDLE,
    remote: *mut c_void,
) -> Result<(), InjectError> {
    const INJECTION_TIMEOUT_MS: u32 = 10_000;
    unsafe {
        let wait = WaitForSingleObject(thread, INJECTION_TIMEOUT_MS);
        let result = if wait != WAIT_OBJECT_0 {
            Err(InjectError::Timeout)
        } else {
            let mut exit_code = 0u32;
            GetExitCodeThread(thread, &mut exit_code).map_err(|_| InjectError::LoadFailed)?;
            if exit_code == 0 {
                Err(InjectError::LoadFailed)
            } else {
                Ok(())
            }
        };
        let _ = CloseHandle(thread);
        cleanup_remote(process, remote);
        result
    }
}

unsafe fn cleanup_remote(process: &HANDLE, remote: *mut c_void) {
    unsafe {
        let _ = VirtualFreeEx(*process, remote, 0, MEM_RELEASE);
    }
}

pub fn inject_via_helper(helper: &Path, pid: u32, dll_path: &Path) -> Result<(), InjectError> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !helper.is_file() {
        return Err(InjectError::Helper(format!(
            "{} 파일이 없습니다",
            helper.display()
        )));
    }
    let output = std::process::Command::new(helper)
        .arg(pid.to_string())
        .arg(dll_path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| InjectError::Helper(error.to_string()))?;

    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    let detail = detail.trim();
    if detail.is_empty() {
        return Err(InjectError::Helper(format!(
            "exit code {}",
            output.status.code().unwrap_or(-1)
        )));
    }
    Err(InjectError::Helper(detail.to_string()))
}

fn open_process(pid: u32) -> Result<HANDLE, InjectError> {
    fn injection_rights() -> PROCESS_ACCESS_RIGHTS {
        PROCESS_CREATE_THREAD
            | PROCESS_QUERY_INFORMATION
            | PROCESS_VM_OPERATION
            | PROCESS_VM_WRITE
            | PROCESS_VM_READ
    }
    unsafe { OpenProcess(injection_rights(), false, pid) }.map_err(InjectError::OpenProcess)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_process_is_native_bitness() {
        let arch = unsafe { detect_arch(std::process::id()) }.expect("self arch");
        assert_eq!(arch, Arch::X64, "anemone은 x64 전용 빌드다");
    }

    #[test]
    fn helper_missing_file_is_reported() {
        let result = inject_via_helper(
            Path::new("Z:/존재하지않음/inject32.exe"),
            1,
            Path::new("a.dll"),
        );
        assert!(matches!(result, Err(InjectError::Helper(_))));
    }
}

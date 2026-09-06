use std::ffi::c_void;
use std::path::Path;

use std::io;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, HMODULE, WAIT_FAILED};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
};
use windows_sys::Win32::System::ProcessStatus::{K32EnumProcessModules, K32GetModuleFileNameExW};
use windows_sys::Win32::System::Threading::{
    CreateRemoteThread, GetExitCodeThread, WaitForSingleObject,
};

use super::{InjectError, classify_wait_result, last_win_error, open_process};

pub unsafe fn inject_same_bitness(pid: u32, dll_path: &Path) -> Result<u64, InjectError> {
    use std::os::windows::ffi::OsStrExt;

    unsafe {
        let process = open_process(pid)?;

        let load_library: unsafe extern "system" fn(*mut c_void) -> u32 = {
            let kernel32 = GetModuleHandleW(windows_sys::core::w!("kernel32.dll"));
            if kernel32.is_null() {
                let error = io::Error::last_os_error();
                let _ = CloseHandle(process);
                return Err(InjectError::ThreadFailed(error));
            }
            let address = GetProcAddress(kernel32, c"LoadLibraryW".as_ptr().cast());
            if address.is_none() {
                let _ = CloseHandle(process);
                return Err(InjectError::LoadFailed);
            }
            std::mem::transmute(address)
        };

        let mut path_utf16: Vec<u16> = dll_path.as_os_str().encode_wide().collect();
        path_utf16.push(0);
        let bytes = std::slice::from_raw_parts(
            path_utf16.as_ptr().cast::<u8>(),
            path_utf16.len() * size_of::<u16>(),
        );

        let remote = VirtualAllocEx(
            process,
            std::ptr::null(),
            bytes.len(),
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            let error = io::Error::from_raw_os_error(GetLastError() as i32);
            let _ = CloseHandle(process);
            return Err(InjectError::AllocFailed(error));
        }

        if WriteProcessMemory(
            process,
            remote,
            bytes.as_ptr().cast(),
            bytes.len(),
            std::ptr::null_mut(),
        ) == 0
        {
            let error = io::Error::last_os_error();
            cleanup_remote(&process, remote);
            let _ = CloseHandle(process);
            return Err(InjectError::WriteFailed(error));
        }

        match CreateRemoteThread(
            process,
            std::ptr::null_mut(),
            0,
            Some(load_library),
            remote.cast_const(),
            0,
            std::ptr::null_mut(),
        ) {
            thread if !thread.is_null() => run_injection_thread(thread, &process, remote, dll_path),
            _ => {
                let error = io::Error::last_os_error();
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
    dll_path: &Path,
) -> Result<u64, InjectError> {
    const INJECTION_TIMEOUT_MS: u32 = 10_000;
    unsafe {
        let wait = WaitForSingleObject(thread, INJECTION_TIMEOUT_MS);
        let wait_result = if wait == WAIT_FAILED {
            let error = last_win_error();
            classify_wait_result(wait, Some(error))
        } else {
            classify_wait_result(wait, None)
        };
        let completed = wait_result.is_ok();
        let result = match wait_result {
            Ok(()) => {
                let mut exit_code = 0u32;
                if GetExitCodeThread(thread, &mut exit_code) == 0 {
                    Err(InjectError::LoadFailed)
                } else {
                    if exit_code == 0 {
                        Err(InjectError::LoadFailed)
                    } else {
                        find_remote_module(*process, dll_path)
                    }
                }
            }
            Err(error) => Err(error),
        };
        let _ = CloseHandle(thread);
        if completed {
            cleanup_remote(process, remote);
        }
        let _ = CloseHandle(*process);
        result
    }
}

unsafe fn find_remote_module(process: HANDLE, dll_path: &Path) -> Result<u64, InjectError> {
    if dll_path.as_os_str().is_empty() {
        return Err(InjectError::LoadFailed);
    }
    let mut modules = vec![std::ptr::null_mut::<c_void>(); 256];
    loop {
        let mut needed = 0u32;
        let module_bytes = (modules.len() * size_of::<HMODULE>()) as u32;
        let enumerated = unsafe {
            K32EnumProcessModules(process, modules.as_mut_ptr(), module_bytes, &mut needed)
        };
        if enumerated == 0 {
            return Err(InjectError::ThreadFailed(last_win_error()));
        }
        if needed as usize > module_bytes as usize {
            modules.resize(
                (needed as usize / size_of::<HMODULE>()) + 1,
                std::ptr::null_mut(),
            );
            continue;
        }
        let count = (needed as usize / size_of::<HMODULE>()).min(modules.len());
        for module in &modules[..count] {
            let mut path = vec![0u16; 32_768];
            let length = unsafe {
                K32GetModuleFileNameExW(process, *module, path.as_mut_ptr(), path.len() as u32)
            };
            if length == 0 {
                continue;
            }
            let actual = String::from_utf16_lossy(&path[..length as usize]);
            if module_paths_match(dll_path, Path::new(&actual)) {
                return Ok(*module as usize as u64);
            }
        }
        return Err(InjectError::LoadFailed);
    }
}

fn module_paths_match(wanted: &Path, actual: &Path) -> bool {
    let wanted_canonical = std::fs::canonicalize(wanted);
    let actual_canonical = std::fs::canonicalize(actual);
    match (wanted_canonical, actual_canonical) {
        (Ok(wanted), Ok(actual))
            if normalized_windows_path(&wanted) == normalized_windows_path(&actual) =>
        {
            true
        }
        _ => normalized_windows_path(wanted) == normalized_windows_path(actual),
    }
}

fn normalized_windows_path(path: &Path) -> String {
    let mut value = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    if let Some(rest) = value.strip_prefix(r"\\?\unc\") {
        value = format!(r"\\{rest}");
    } else if let Some(rest) = value.strip_prefix(r"\\?\") {
        value = rest.to_string();
    }
    value
}

unsafe fn cleanup_remote(process: &HANDLE, remote: *mut c_void) {
    unsafe {
        let _ = VirtualFreeEx(*process, remote, 0, MEM_RELEASE);
    }
}

pub unsafe fn uninject_same_bitness(pid: u32, module: u64) -> Result<(), InjectError> {
    unsafe {
        let process = open_process(pid)?;
        let result = (|| {
            let kernel32 = GetModuleHandleW(windows_sys::core::w!("kernel32.dll"));
            if kernel32.is_null() {
                return Err(InjectError::ThreadFailed(io::Error::last_os_error()));
            }
            let address = GetProcAddress(kernel32, c"FreeLibrary".as_ptr().cast());
            if address.is_none() {
                return Err(InjectError::LoadFailed);
            }
            let free_library: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(address);
            let thread = CreateRemoteThread(
                process,
                std::ptr::null(),
                0,
                Some(free_library),
                module as usize as *mut c_void,
                0,
                std::ptr::null_mut(),
            );
            if thread.is_null() {
                return Err(InjectError::ThreadFailed(io::Error::last_os_error()));
            }
            let wait = WaitForSingleObject(thread, 10_000);
            let wait_result = if wait == WAIT_FAILED {
                let error = last_win_error();
                classify_wait_result(wait, Some(error))
            } else {
                classify_wait_result(wait, None)
            };
            let result = match wait_result {
                Ok(()) => {
                    let mut exit_code = 0u32;
                    if GetExitCodeThread(thread, &mut exit_code) == 0 {
                        Err(InjectError::LoadFailed)
                    } else {
                        (exit_code != 0)
                            .then_some(())
                            .ok_or(InjectError::LoadFailed)
                    }
                }
                Err(error) => Err(error),
            };
            let _ = CloseHandle(thread);
            result
        })();
        let _ = CloseHandle(process);
        result
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/inject/same_bitness.rs"]
mod tests;

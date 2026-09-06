use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;

use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{
    IsWow64Process, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};
use windows_sys::core::BOOL;

use super::Arch;

#[derive(Debug, Clone)]
pub struct ProcessEntry {
    pub pid: u32,
    pub title: String,
    pub name: String,
    pub arch: Option<Arch>,
}

thread_local! {
    static COLLECTED: RefCell<Vec<(HWND, u32)>> = const { RefCell::new(Vec::new()) };
}

pub fn visible_windows() -> Vec<ProcessEntry> {
    COLLECTED.with(|slot| slot.borrow_mut().clear());
    let result = unsafe { EnumWindows(Some(collect_callback), 0) };
    if result == 0 {
        return Vec::new();
    }
    let raw = COLLECTED.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
    let self_pid = std::process::id();
    let mut entries: Vec<ProcessEntry> = raw
        .into_iter()
        .filter(|(hwnd, pid)| {
            *pid != self_pid && window_title(*hwnd).is_some_and(|title| !title.is_empty())
        })
        .map(|(hwnd, pid)| ProcessEntry {
            pid,
            title: window_title(hwnd).unwrap_or_default(),
            name: process_image_name(pid),
            arch: process_arch(pid),
        })
        .collect();
    deduplicate_processes(&mut entries);
    entries.sort_by_key(|entry| entry.title.to_lowercase());
    entries
}

fn deduplicate_processes(entries: &mut Vec<ProcessEntry>) {
    let mut seen_pids = HashSet::new();
    entries.retain(|entry| seen_pids.insert(entry.pid));
}

extern "system" fn collect_callback(hwnd: HWND, _lparam: LPARAM) -> BOOL {
    let visible = unsafe { IsWindowVisible(hwnd) };
    if visible != 0 {
        COLLECTED.with(|slot| slot.borrow_mut().push((hwnd, window_pid(hwnd))));
    }
    1
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        let _ =
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, &mut pid);
    }
    pid
}

fn window_title(hwnd: HWND) -> Option<String> {
    let mut buffer = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    (len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}

fn process_image_name(pid: u32) -> String {
    process_image_full_path(pid)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn process_image_full_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let result =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut len);
        let succeeded = result != 0;
        let _ = CloseHandle(process);
        if !succeeded {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buffer[..len as usize],
        )))
    }
}

fn process_arch(pid: u32) -> Option<Arch> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut wow64 = BOOL::default();
        let ok = IsWow64Process(process, &mut wow64);
        let _ = CloseHandle(process);
        (ok != 0).then_some(if wow64 != 0 { Arch::X86 } else { Arch::X64 })
    }
}

#[cfg(test)]
#[path = "../../tests/unit/hook/process_list.rs"]
mod tests;

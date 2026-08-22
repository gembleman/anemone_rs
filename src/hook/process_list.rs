use std::cell::RefCell;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};
use windows::core::PWSTR;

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
    let result = unsafe { EnumWindows(Some(collect_callback), LPARAM(0)) };
    if result.is_err() {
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
    entries.sort_by_key(|entry| entry.title.to_lowercase());
    entries
}

extern "system" fn collect_callback(hwnd: HWND, _lparam: LPARAM) -> windows::core::BOOL {
    let visible = unsafe { IsWindowVisible(hwnd) };
    if visible.as_bool() {
        COLLECTED.with(|slot| slot.borrow_mut().push((hwnd, window_pid(hwnd))));
    }
    true.into()
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        let _ =
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    pid
}

fn window_title(hwnd: HWND) -> Option<String> {
    let mut buffer = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    (len > 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}

fn process_image_name(pid: u32) -> String {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
        .map(|_| len);
        let _ = CloseHandle(process);
        match result {
            Ok(len) => {
                let full = String::from_utf16_lossy(&buffer[..len as usize]);
                full.rsplit(['\\', '/'])
                    .next()
                    .unwrap_or_default()
                    .to_string()
            }
            Err(_) => String::new(),
        }
    }
}

fn process_arch(pid: u32) -> Option<Arch> {
    use windows::Win32::System::Threading::IsWow64Process;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut wow64 = windows::core::BOOL::default();
        let ok = IsWow64Process(process, &mut wow64);
        let _ = CloseHandle(process);
        ok.ok().map(|_| {
            if wow64.as_bool() {
                Arch::X86
            } else {
                Arch::X64
            }
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_at_least_console_window_or_empty_without_panic() {
        let _ = super::visible_windows();
    }

    #[test]
    fn self_process_is_excluded() {
        let list = super::visible_windows();
        assert!(list.iter().all(|entry| entry.pid != std::process::id()));
    }
}

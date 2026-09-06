use std::io;
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND, SetLastError},
    UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DeleteMenu, DestroyMenu, GetMenuItemCount, MF_BYPOSITION,
        MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW, SetForegroundWindow,
        TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
    },
};

use crate::config::Config;

fn popup_flags() -> u32 {
    TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY
}

pub mod id {
    pub const WINDOW_SHOW: u16 = 101;
    pub const CLICK_THROUGH: u16 = 103;
    pub const CLIPBOARD_WATCH: u16 = 104;
    pub const BACKGROUND_TOGGLE: u16 = 105;
    pub const BORDER_TOGGLE: u16 = 106;
    pub const MAGNETIC_MODE: u16 = 107;
    pub const SETTINGS: u16 = 108;
    pub const BACKLOG: u16 = 109;
    pub const TRANSLATE: u16 = 111;
    pub const FILE_TRANS: u16 = 112;
    pub const HOOK_FIND: u16 = 114;
    pub const HOOK_STOP: u16 = 115;
    pub const EXIT: u16 = 110;

    pub const TEXT_SIZE_UP: u16 = 201;
    pub const TEXT_SIZE_DOWN: u16 = 202;
}

#[inline]
fn checked_flag(checked: bool) -> u32 {
    if checked {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    }
}

#[inline]
pub fn enabled_flag(enabled: bool) -> u32 {
    if enabled {
        MF_STRING
    } else {
        MF_GRAYED | MF_STRING
    }
}

#[inline]
fn clipboard_watch_flag(watching: bool, hook_active: bool) -> u32 {
    checked_flag(watching) | if hook_active { MF_GRAYED } else { 0 }
}

pub struct ContextMenu {
    hmenu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
}

impl ContextMenu {
    pub fn new() -> io::Result<Self> {
        unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(Self { hmenu })
        }
    }

    pub fn append(&self, flags: u32, id: u16, text: &str) -> io::Result<()> {
        let wide = crate::win32::to_wide(text);
        if unsafe { AppendMenuW(self.hmenu, flags, id as usize, wide.as_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn build(&self, config: &Config, hook_active: bool) -> io::Result<()> {
        unsafe {
            macro_rules! append {
                ($flags:expr, $id:expr, $text:expr) => {{
                    let wide = crate::win32::to_wide($text);
                    if AppendMenuW(self.hmenu, $flags, $id as usize, wide.as_ptr()) == 0 {
                        return Err(io::Error::last_os_error());
                    }
                }};
                ($flags:expr, $id:expr) => {{
                    if AppendMenuW(self.hmenu, $flags, $id as usize, std::ptr::null()) == 0 {
                        return Err(io::Error::last_os_error());
                    }
                }};
            }
            while GetMenuItemCount(self.hmenu) > 0 {
                let _ = DeleteMenu(self.hmenu, 0, MF_BYPOSITION);
            }

            let show_text = if config.window_visible {
                "윈도우 숨기기"
            } else {
                "윈도우 표시"
            };
            append!(MF_STRING, id::WINDOW_SHOW, show_text);
            append!(MF_SEPARATOR, 0);

            append!(
                checked_flag(config.click_through),
                id::CLICK_THROUGH,
                "클릭 통과"
            );
            append!(
                clipboard_watch_flag(config.clipboard_watch, hook_active),
                id::CLIPBOARD_WATCH,
                "클립보드 감시"
            );
            append!(
                checked_flag(config.magnetic_mode),
                id::MAGNETIC_MODE,
                "자석 모드"
            );
            append!(MF_SEPARATOR, 0);

            append!(
                checked_flag(config.background_visible),
                id::BACKGROUND_TOGGLE,
                "배경 표시"
            );
            append!(
                checked_flag(config.border_visible),
                id::BORDER_TOGGLE,
                "테두리 표시"
            );
            append!(MF_SEPARATOR, 0);

            append!(MF_STRING, id::TRANSLATE, "번역");
            append!(MF_STRING, id::FILE_TRANS, "파일 번역");
            append!(MF_STRING, id::HOOK_FIND, "후킹 관리…");
            append!(enabled_flag(hook_active), id::HOOK_STOP, "후킹 중지");
            append!(MF_STRING, id::BACKLOG, "백로그");
            append!(MF_STRING, id::SETTINGS, "설정");
            append!(MF_SEPARATOR, 0);

            append!(MF_STRING, id::EXIT, "종료");
        }
        Ok(())
    }

    pub fn show(&self, hwnd: HWND, x: i32, y: i32) -> io::Result<Option<u16>> {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
            SetLastError(0);
            let command =
                TrackPopupMenu(self.hmenu, popup_flags(), x, y, 0, hwnd, std::ptr::null());
            if command == 0 {
                let error = GetLastError();
                if error != 0 {
                    return Err(io::Error::from_raw_os_error(error as i32));
                }
            }
            let _ = PostMessageW(hwnd, WM_NULL, 0, 0);
            Ok((command != 0).then_some(command as u16))
        }
    }
}

impl Drop for ContextMenu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.hmenu);
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/menu.rs"]
mod tests;

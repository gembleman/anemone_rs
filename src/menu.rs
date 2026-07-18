use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::*,
};

use crate::config::Config;

fn popup_flags() -> TRACK_POPUP_MENU_FLAGS {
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
    pub const HOOK_SETTINGS: u16 = 113;
    pub const EXIT: u16 = 110;

    pub const TEXT_SIZE_UP: u16 = 201;
    pub const TEXT_SIZE_DOWN: u16 = 202;
}

pub struct ContextMenu {
    hmenu: HMENU,
}

impl ContextMenu {
    pub fn new() -> Result<Self> {
        unsafe {
            let hmenu = CreatePopupMenu()?;
            Ok(Self { hmenu })
        }
    }

    pub fn build(&self, config: &Config) -> Result<()> {
        #[inline]
        fn checked_flag(checked: bool) -> MENU_ITEM_FLAGS {
            if checked {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            }
        }

        unsafe {
            while GetMenuItemCount(Some(self.hmenu)) > 0 {
                let _ = DeleteMenu(self.hmenu, 0, MF_BYPOSITION);
            }

            let show_text = if config.window_visible {
                w!("윈도우 숨기기")
            } else {
                w!("윈도우 표시")
            };
            AppendMenuW(self.hmenu, MF_STRING, id::WINDOW_SHOW as usize, show_text)?;
            AppendMenuW(self.hmenu, MF_SEPARATOR, 0, None)?;

            AppendMenuW(
                self.hmenu,
                checked_flag(config.click_through),
                id::CLICK_THROUGH as usize,
                w!("클릭 통과"),
            )?;
            AppendMenuW(
                self.hmenu,
                checked_flag(config.clipboard_watch),
                id::CLIPBOARD_WATCH as usize,
                w!("클립보드 감시"),
            )?;
            AppendMenuW(
                self.hmenu,
                checked_flag(config.magnetic_mode),
                id::MAGNETIC_MODE as usize,
                w!("자석 모드"),
            )?;
            AppendMenuW(self.hmenu, MF_SEPARATOR, 0, None)?;

            AppendMenuW(
                self.hmenu,
                checked_flag(config.background_visible),
                id::BACKGROUND_TOGGLE as usize,
                w!("배경 표시"),
            )?;
            AppendMenuW(
                self.hmenu,
                checked_flag(config.border_visible),
                id::BORDER_TOGGLE as usize,
                w!("테두리 표시"),
            )?;
            AppendMenuW(self.hmenu, MF_SEPARATOR, 0, None)?;

            AppendMenuW(self.hmenu, MF_STRING, id::TRANSLATE as usize, w!("번역"))?;
            AppendMenuW(
                self.hmenu,
                MF_STRING,
                id::FILE_TRANS as usize,
                w!("파일 번역"),
            )?;
            AppendMenuW(self.hmenu, MF_STRING, id::BACKLOG as usize, w!("백로그"))?;
            AppendMenuW(
                self.hmenu,
                MF_STRING,
                id::HOOK_SETTINGS as usize,
                w!("후크 설정"),
            )?;
            AppendMenuW(self.hmenu, MF_STRING, id::SETTINGS as usize, w!("설정"))?;
            AppendMenuW(self.hmenu, MF_SEPARATOR, 0, None)?;

            AppendMenuW(self.hmenu, MF_STRING, id::EXIT as usize, w!("종료"))?;

            Ok(())
        }
    }

    pub fn show(&self, hwnd: HWND, x: i32, y: i32) -> Result<Option<u16>> {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
            SetLastError(WIN32_ERROR(0));
            let command = TrackPopupMenu(self.hmenu, popup_flags(), x, y, None, hwnd, None);
            if command.0 == 0 {
                let error = GetLastError();
                if error.0 != 0 {
                    return Err(Error::from_hresult(HRESULT::from_win32(error.0)));
                }
            }
            PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0))?;
            Ok((command.0 != 0).then_some(command.0 as u16))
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
mod tests {
    use super::*;

    #[test]
    fn popup_returns_commands_without_notifying_owner() {
        let flags = popup_flags().0;
        assert_ne!(flags & TPM_RETURNCMD.0, 0);
        assert_ne!(flags & TPM_NONOTIFY.0, 0);
    }
}

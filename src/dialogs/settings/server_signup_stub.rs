use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW, WM_APP};

use super::SettingsDialog;

pub(super) const WM_SERVER_SIGNUP_RESULT: u32 = WM_APP + 0x32;

const UNAVAILABLE: &str = "이 빌드에는 서버 엔진이 들어 있지 않습니다.";

pub(super) struct SignupWorker;

impl SignupWorker {
    pub(super) fn shutdown(&self) {}
}

impl SettingsDialog {
    pub(super) fn handle_server_free_token_button(&mut self) {
        self.show_server_unavailable_notice();
    }

    pub(super) fn handle_server_signup_result(&mut self) {}

    fn show_server_unavailable_notice(&self) {
        unsafe {
            let _ = MessageBoxW(
                self.hwnd,
                crate::win32::to_wide(UNAVAILABLE).as_ptr(),
                crate::win32::to_wide("서버 엔진").as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }
}

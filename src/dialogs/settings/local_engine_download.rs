use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetDlgItem, GetWindowLongW, IDYES, KillTimer, MB_DEFBUTTON2, MB_ICONINFORMATION,
    MB_ICONWARNING, MB_OK, MB_YESNO, MessageBoxW, SetTimer, WS_VISIBLE,
};

use super::{SettingsDialog, ctrl_id};
use crate::engine_install::{self, Outcome, Progress};
use crate::translation::local_engine::DEFAULT_FOLDER;
use crate::translation::settings::{TranslationSettingChange, TranslationSettingsEditor};
use crate::win32::to_wide;

pub(super) const DOWNLOAD_TIMER: usize = 0x4C45;
const TITLE: &str = "로컬 엔진 업데이트";
const REFRESH_INTERVAL_MS: u32 = 200;
const BYTES_PER_MB: u64 = 1024 * 1024;

pub(super) fn progress_text(progress: Progress) -> String {
    match progress {
        Progress::Downloading(download) => {
            let received = download.received / BYTES_PER_MB;
            match download.total.filter(|total| *total > 0) {
                Some(total) => format!(
                    "내려받는 중 {}% ({received}/{} MB)",
                    download.received * 100 / total,
                    total / BYTES_PER_MB
                ),
                None if download.received == 0 => "내려받기 서버에 연결하는 중...".to_string(),
                None => format!("내려받는 중 ({received} MB)"),
            }
        }
        Progress::Unpacking => "압축을 푸는 중...".to_string(),
        Progress::Testing => "새 엔진을 시험하는 중...".to_string(),
        Progress::WaitingForEngine => "진행 중인 번역이 끝나기를 기다리는 중...".to_string(),
        Progress::Replacing => "엔진 폴더를 설치하는 중...".to_string(),
    }
}

impl SettingsDialog {
    pub(super) fn handle_local_engine_download_button(&self) {
        if engine_install::progress().is_some() {
            engine_install::cancel();
            return;
        }
        if engine_install::has_outcome() {
            self.refresh_local_engine_download();
            return;
        }
        let replace_existing = engine_install::target_has_engine();
        if replace_existing && !self.confirm_engine_replacement() {
            return;
        }
        engine_install::start(replace_existing);
        self.follow_local_engine_download();
    }

    fn confirm_engine_replacement(&self) -> bool {
        self.ask_about_engine(
            &format!(
                "새 버전이 있으면 프로그램 옆의 {DEFAULT_FOLDER} 폴더를 새 엔진으로 바꿉니다.\n\
                 지금 폴더는 휴지통으로 보내고, 사용자 사전과 엔진 설정은 새 폴더로 옮깁니다.\n\n\
                 계속할까요?"
            ),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }

    fn ask_about_engine(&self, message: &str, style: u32) -> i32 {
        let title = to_wide(TITLE);
        let message = to_wide(message);
        unsafe { MessageBoxW(self.hwnd, message.as_ptr(), title.as_ptr(), style) }
    }

    pub(super) fn follow_local_engine_download(&self) {
        let timer = unsafe { SetTimer(self.hwnd, DOWNLOAD_TIMER, REFRESH_INTERVAL_MS, None) };
        if timer == 0 {
            tracing::warn!("engine download progress timer failed to start");
        }
        self.refresh_local_engine_download();
    }

    fn enable_shown_control(&self, id: u16, enabled: bool) {
        unsafe {
            let control = GetDlgItem(self.hwnd, i32::from(id));
            let shown = GetWindowLongW(control, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            let enabled = enabled && shown;
            if (IsWindowEnabled(control) != 0) != enabled {
                let _ = EnableWindow(control, i32::from(enabled));
            }
        }
    }

    pub(super) fn refresh_local_engine_download(&self) {
        let progress = engine_install::progress();
        self.enable_shown_control(
            ctrl_id::LOCAL_ENGINE_DOWNLOAD_BTN,
            progress != Some(Progress::Replacing),
        );
        for path_control in [
            ctrl_id::LOCAL_ENGINE_PATH_EDIT,
            ctrl_id::LOCAL_ENGINE_PATH_BROWSE,
        ] {
            self.enable_shown_control(path_control, progress.is_none());
        }
        if let Some(progress) = progress {
            self.set_control_text(ctrl_id::LOCAL_ENGINE_DOWNLOAD_BTN, "취소");
            self.set_control_text(
                ctrl_id::LOCAL_ENGINE_WARNING_LABEL,
                &progress_text(progress),
            );
            return;
        }
        unsafe {
            let _ = KillTimer(self.hwnd, DOWNLOAD_TIMER);
        }
        self.set_control_text(ctrl_id::LOCAL_ENGINE_DOWNLOAD_BTN, "업데이트");
        let outcome = engine_install::take_outcome();
        let use_default_folder = match outcome {
            Some(Outcome::Installed) => true,
            Some(Outcome::UpToDate(_)) => TranslationSettingsEditor::local_engine_folder_invalid(
                &self.draft.borrow().translation.local_engine_path,
            ),
            _ => false,
        };
        if use_default_folder {
            let _ = self.apply_translation_change(TranslationSettingChange::LocalEnginePath(
                DEFAULT_FOLDER.to_string(),
            ));
            self.set_control_text(ctrl_id::LOCAL_ENGINE_PATH_EDIT, DEFAULT_FOLDER);
        }
        self.request_local_engine_path_validation();
        match outcome {
            Some(Outcome::Failed(message)) => {
                crate::dialogs::helpers::show_error_message(self.hwnd, TITLE, &message);
            }
            Some(Outcome::UpToDate(message)) => {
                self.ask_about_engine(&message, MB_OK | MB_ICONINFORMATION);
            }
            Some(Outcome::Installed | Outcome::Cancelled) | None => {}
        }
    }
}

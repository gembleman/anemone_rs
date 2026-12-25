use std::cell::Cell;

use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_OK, MB_YESNO, MessageBoxW,
        PostMessageW as PostMessageWSys, WM_CLOSE,
    },
};

use crate::dialogs::SettingsDialog;
use crate::dialogs::file_trans_progress::FileTransProgressDialog;
use crate::update::check::UpdateCheck;
use crate::update::schedule::{
    AUTO_CHECK_INTERVAL_SECS, should_auto_check, should_update_last_check,
};
use crate::update::worker::{CheckTrigger, UpdateOutcome};
use crate::update::{UpdateError, Version};

use super::messages::WM_APP_FILE_TRANSLATION_ENDED;
use super::{App, state};

fn now_unix() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

fn auto_update_disabled_for_test() -> bool {
    cfg!(test) || std::env::var_os("ANEMONE_DISABLE_AUTO_UPDATE").is_some()
}

thread_local! {
    static RESTART_REQUESTED: Cell<bool> = const { Cell::new(false) };
}

pub fn take_restart_requested() -> bool {
    RESTART_REQUESTED.with(|flag| flag.replace(false))
}

fn manual_check_failure_text(error: &UpdateError) -> String {
    match error {
        UpdateError::Network(_) => {
            "업데이트 서버에 연결할 수 없습니다. 인터넷 연결을 확인해주세요.".to_string()
        }
        UpdateError::RateLimited => {
            "확인 요청이 많아 잠시 제한되었습니다. 1시간 뒤 다시 시도해주세요.".to_string()
        }
        UpdateError::Api { code } => format!("업데이트 서버가 오류를 반환했습니다 (HTTP {code})"),
        UpdateError::Parse(_) => "업데이트 정보를 해석할 수 없습니다.".to_string(),
        UpdateError::UntrustedUrl(_) => "허용되지 않은 주소로 연결을 시도했습니다.".to_string(),
        UpdateError::TooLarge { .. } => "내려받을 데이터가 너무 큽니다.".to_string(),
        UpdateError::ChecksumMismatch => {
            "내려받은 파일이 손상되었습니다. 다시 시도해주세요.".to_string()
        }
        UpdateError::Hash(_) => "해시를 계산할 수 없습니다.".to_string(),
        UpdateError::NotWritable(_) => {
            "이 폴더에 쓸 수 없어 자동 업데이트를 적용할 수 없습니다. 릴리스 페이지에서 직접 내려받아주세요.".to_string()
        }
        UpdateError::RollbackFailed { .. } => error.to_string(),
        UpdateError::IncompleteRelease(_) => error.to_string(),
        UpdateError::Io(_) => "파일을 저장할 수 없습니다.".to_string(),
    }
}

fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    if bytes < MB {
        format!("{} KB", bytes.div_ceil(KB))
    } else {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    }
}

fn download_progress_text(progress: crate::update::download::DownloadProgress) -> String {
    match progress.total {
        Some(total) if total > 0 => {
            let percent = (progress.received as f64 / total as f64 * 100.0).min(100.0);
            format!(
                "다운로드 중... {percent:.0}% ({} / {})",
                format_size(progress.received),
                format_size(total)
            )
        }
        _ => format!("다운로드 중... ({})", format_size(progress.received)),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UpdateOperation {
    Checking,
    Downloading,
}

impl App {
    pub(super) fn maybe_start_auto_update_check(&self) {
        if auto_update_disabled_for_test() {
            tracing::debug!("테스트/검증 실행에서는 자동 업데이트 확인을 건너뜁니다");
            return;
        }
        let config = self.model.config.effective();
        if !should_auto_check(
            config.update_check_enabled,
            config.last_update_check,
            now_unix(),
            AUTO_CHECK_INTERVAL_SECS,
        ) {
            return;
        }
        tracing::debug!("자동 업데이트 확인을 시작합니다");
        if let Err(error) = self
            .services
            .request_update_check(Version::current(), CheckTrigger::Auto)
        {
            tracing::warn!("{error}");
        }
    }

    pub(super) fn check_or_apply_update(&mut self) {
        if self.update_operation.is_some() {
            return;
        }
        match self.pending_update.clone() {
            Some(update) => self.start_update_apply(update),
            None => self.start_manual_update_check(),
        }
    }

    pub(super) fn show_update_state(&self) {
        self.refresh_update_button();
        if self.staged_update.is_some() {
            SettingsDialog::update_status_text("파일 번역이 끝나면 업데이트를 적용합니다.");
            return;
        }
        match (self.update_operation, &self.pending_update) {
            (Some(UpdateOperation::Checking), _) => {
                SettingsDialog::update_status_text("확인 중...");
            }
            (Some(UpdateOperation::Downloading), _) => {
                SettingsDialog::update_status_text(&download_progress_text(
                    self.services.update_download_progress(),
                ));
            }
            (None, Some(update)) => SettingsDialog::update_status_text(&format!(
                "새 버전 v{}을 사용할 수 있습니다. \"지금 업데이트\"를 누르면 내려받아 적용합니다.",
                update.version
            )),
            (None, None) => {}
        }
    }

    fn refresh_update_button(&self) {
        SettingsDialog::set_update_button(
            self.pending_update.is_some(),
            self.update_operation.is_none(),
        );
    }

    fn start_manual_update_check(&mut self) {
        self.update_operation = Some(UpdateOperation::Checking);
        self.show_update_state();
        if let Err(error) = self
            .services
            .request_update_check(Version::current(), CheckTrigger::Manual)
        {
            tracing::warn!("{error}");
            self.finish_update_operation(&error.to_string());
        }
    }

    fn start_update_apply(&mut self, update: crate::update::AvailableUpdate) {
        if FileTransProgressDialog::is_running() {
            SettingsDialog::update_status_text(
                "파일 번역이 진행 중입니다. 완료한 뒤 다시 시도해주세요.",
            );
            return;
        }

        let confirmed = unsafe {
            let message: Vec<u16> = format!(
                "새 버전 {}을(를) 내려받아 적용할까요?\n적용 후 아네모네가 자동으로 재시작됩니다.",
                update.version
            )
            .encode_utf16()
            .chain([0])
            .collect();
            let caption: Vec<u16> = "업데이트 적용".encode_utf16().chain([0]).collect();
            MessageBoxW(
                self.hwnd,
                message.as_ptr(),
                caption.as_ptr(),
                MB_ICONQUESTION | MB_YESNO,
            )
        };
        if confirmed != IDYES {
            return;
        }

        self.update_operation = Some(UpdateOperation::Downloading);
        self.pending_update = None;
        self.refresh_update_button();
        SettingsDialog::update_status_text("다운로드 중...");

        let Ok(current_exe) = std::env::current_exe() else {
            tracing::error!("실행 파일 경로를 확인할 수 없어 업데이트를 적용할 수 없습니다");
            self.finish_update_operation("실행 파일 경로를 확인할 수 없습니다.");
            return;
        };
        let destination = current_exe.with_extension("exe.download");

        if let Err(error) = self
            .services
            .request_update_download(update.clone(), destination)
        {
            tracing::warn!("{error}");
            self.pending_update = Some(update);
            self.finish_update_operation(&error.to_string());
        }
    }

    fn finish_update_operation(&mut self, status: &str) {
        self.update_operation = None;
        self.refresh_update_button();
        SettingsDialog::update_status_text(status);
    }

    pub(super) fn handle_update_progress(&mut self) {
        if self.update_operation != Some(UpdateOperation::Downloading)
            || self.staged_update.is_some()
        {
            return;
        }
        let progress = self.services.update_download_progress();
        SettingsDialog::update_status_text(&download_progress_text(progress));
    }

    pub(super) fn handle_update_result(&mut self) {
        let outcomes = self.services.drain_update_results();
        for outcome in outcomes {
            match outcome {
                UpdateOutcome::Check { result, trigger } => {
                    self.handle_update_check_result(result, trigger);
                }
                UpdateOutcome::Download(result) => self.handle_update_download_result(result),
            }
        }
    }

    fn handle_update_check_result(
        &mut self,
        result: Result<UpdateCheck, UpdateError>,
        trigger: CheckTrigger,
    ) {
        let new_last_check = should_update_last_check(&result).then(now_unix);
        let effects = self
            .model
            .update(state::AppAction::UpdateCheckSettled(new_last_check));
        self.run_effects(effects);

        if trigger == CheckTrigger::Manual {
            self.update_operation = None;
        }

        match result {
            Ok(UpdateCheck::UpToDate) => {
                tracing::debug!("업데이트 확인 결과: 최신 버전입니다");
                self.pending_update = None;
                if trigger == CheckTrigger::Manual {
                    SettingsDialog::update_status_text("최신 버전입니다.");
                }
            }
            Ok(UpdateCheck::Available(update)) => {
                tracing::info!("새 버전을 사용할 수 있습니다: {}", update.version);
                self.pending_update = Some(update);
            }
            Ok(UpdateCheck::Unsupported {
                version,
                reason,
                release_page_url,
            }) => {
                tracing::warn!(
                    "새 버전 {version}이(가) 있지만 자동 업데이트를 지원하지 않습니다: \
                     {reason} (수동 내려받기: {release_page_url})"
                );
                self.pending_update = None;
                if trigger == CheckTrigger::Manual {
                    SettingsDialog::update_status_text(&format!(
                        "새 버전 v{version}이 있지만 자동 업데이트를 지원하지 않습니다. 릴리스 페이지에서 직접 내려받아주세요."
                    ));
                }
            }
            Err(error) => {
                tracing::warn!("업데이트 확인 실패: {error}");
                if trigger == CheckTrigger::Manual {
                    SettingsDialog::update_status_text(&manual_check_failure_text(&error));
                }
            }
        }
        self.show_update_state();
    }

    fn handle_update_download_result(
        &mut self,
        result: Result<crate::update::download::StagedUpdate, UpdateError>,
    ) {
        match result {
            Ok(staged) => {
                tracing::info!(
                    "업데이트 파일을 내려받아 검증했습니다: {}",
                    staged.path().display()
                );
                self.staged_update = Some(staged);
                self.apply_staged_update_when_idle();
            }
            Err(error) => {
                tracing::warn!("업데이트 다운로드 실패: {error}");
                self.finish_update_operation(&manual_check_failure_text(&error));
            }
        }
    }

    pub(super) fn apply_staged_update_when_idle(&mut self) {
        if self.staged_update.is_none() {
            return;
        }
        if FileTransProgressDialog::is_running() {
            FileTransProgressDialog::notify_when_closed(self.hwnd, WM_APP_FILE_TRANSLATION_ENDED);
            self.show_update_state();
            return;
        }
        let Some(staged) = self.staged_update.take() else {
            return;
        };
        self.update_operation = None;
        self.refresh_update_button();
        self.apply_staged_update(staged);
    }

    fn apply_staged_update(&mut self, staged: crate::update::download::StagedUpdate) {
        let Ok(current_exe) = std::env::current_exe() else {
            tracing::error!("실행 파일 경로를 확인할 수 없어 업데이트를 적용할 수 없습니다");
            SettingsDialog::update_status_text("실행 파일 경로를 확인할 수 없습니다.");
            return;
        };

        let staged_path = staged.into_applied();
        match crate::update::apply::replace_running_executable(&current_exe, &staged_path) {
            Ok(crate::update::apply::Applied::ReadyToRestart) => {
                tracing::info!("업데이트를 적용했습니다. 재시작합니다.");
                SettingsDialog::update_status_text("적용 완료. 재시작합니다...");
                RESTART_REQUESTED.with(|flag| flag.set(true));
                if unsafe { PostMessageWSys(self.hwnd, WM_CLOSE, 0, 0) } == 0 {
                    tracing::error!("업데이트 적용 후 종료 요청(WM_CLOSE) 게시 실패");
                    RESTART_REQUESTED.with(|flag| flag.set(false));
                }
            }
            Err(UpdateError::RollbackFailed { backup, cause }) => {
                tracing::error!(
                    "업데이트 롤백 실패. 실행 파일이 {}에 남아 있습니다: {cause}",
                    backup.display()
                );
                let message: Vec<u16> = format!(
                    "업데이트에 실패했고 이전 버전으로 되돌리지도 못했습니다.\n\n{}\n\n파일의 확장자를 .exe로 바꿔주세요.\n(원인: {cause})",
                    backup.display()
                )
                .encode_utf16()
                .chain([0])
                .collect();
                let caption: Vec<u16> = "업데이트 적용 실패".encode_utf16().chain([0]).collect();
                unsafe {
                    let _ = MessageBoxW(
                        self.hwnd,
                        message.as_ptr(),
                        caption.as_ptr(),
                        MB_OK | MB_ICONERROR,
                    );
                }
                SettingsDialog::update_status_text("업데이트 적용에 실패했습니다.");
            }
            Err(error) => {
                tracing::error!("업데이트 적용 실패: {error}");
                SettingsDialog::update_status_text(&manual_check_failure_text(&error));
            }
        }
    }
}

pub fn restart_after_update_if_requested() {
    if !take_restart_requested() {
        return;
    }
    let Ok(current_exe) = std::env::current_exe() else {
        tracing::error!("재시작할 실행 파일 경로를 확인할 수 없습니다");
        return;
    };
    match std::process::Command::new(&current_exe)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(_) => tracing::info!("업데이트된 실행 파일로 재시작했습니다."),
        Err(error) => tracing::error!("업데이트 후 재시작에 실패했습니다: {error}"),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/update.rs"]
mod tests;

pub(crate) fn open_release_page(owner: HWND) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let url = format!(
        "https://github.com/{}/{}/releases",
        crate::update::GITHUB_OWNER,
        crate::update::GITHUB_REPO
    );
    let url_wide: Vec<u16> = url.encode_utf16().chain([0]).collect();
    let operation: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    let result = unsafe {
        ShellExecuteW(
            owner,
            operation.as_ptr(),
            url_wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as usize) <= 32 {
        tracing::warn!("릴리스 페이지를 열지 못했습니다 (코드 {})", result as isize);
    }
}

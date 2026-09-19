use windows_sys::Win32::Foundation::HWND;

use crate::app::App;
use crate::dialogs::{BacklogDialog, FileTransDialog, SettingsDialog, TranslateDialog};

impl App {
    pub(in crate::app) fn open_hook_find_dialog(&mut self) {
        let main_hwnd = self.hwnd;
        let hook = self.services.hook.clone();
        let actions = self.action_sender();
        let target_label = self.model.runtime.hook_session.as_ref().map(|session| {
            format!(
                "{} (PID {}, {})",
                session.process_name, session.pid, session.arch_label
            )
        });
        let merge_window_ms = self.model.config.hook.merge_window_ms;
        Self::open_dialog_generic("hook_find", || {
            crate::dialogs::hook_find::HookFindDialog::show(
                main_hwnd,
                hook,
                target_label,
                actions,
                merge_window_ms,
            )
        });
    }

    pub(in crate::app) fn stop_hook_session(&mut self) {
        let Some(session) = self.model.runtime.hook_session.take() else {
            return;
        };
        tracing::info!(
            pid = session.pid,
            name = %session.process_name,
            arch = %session.arch_label,
            "후킹 중지 요청"
        );
        crate::hook::set_session_active(false);
        crate::hook::set_session_identity(None);
        crate::dialogs::hook_find::notify_detaching();
        if self
            .services
            .hook
            .request(crate::hook::HookRequest::Detach)
            .is_err()
        {
            crate::dialogs::hook_find::notify_detached();
            crate::dialogs::helpers::show_error_message(
                self.hwnd,
                "후킹 중지 실패",
                "후킹 워커가 이미 종료되었습니다.",
            );
        }
        self.clear_hook_pending();
        self.resume_clipboard_capture();
    }

    fn open_dialog_generic<F, E>(dialog_name: &str, create_fn: F)
    where
        F: FnOnce() -> std::result::Result<HWND, E>,
        E: std::fmt::Display,
    {
        match create_fn() {
            Ok(_) => {}
            Err(e) => {
                tracing::error!("Failed to open {} dialog: {}", dialog_name, e);
            }
        }
    }

    pub(in crate::app) fn open_settings_dialog(&mut self) {
        self.settings_dialog_active = true;
        if !self.pause_clipboard_capture("설정 창") {
            self.settings_dialog_active = false;
            return;
        }
        let main_hwnd = self.hwnd;
        let config = self.model.config.clone();
        let actions = self.action_sender();
        if let Err(error) = SettingsDialog::show(main_hwnd, config, Some(actions)) {
            self.settings_dialog_active = false;
            tracing::error!("Failed to open settings dialog: {error}");
            self.resume_clipboard_capture();
        }
    }

    pub(in crate::app) fn handle_settings_dialog_closed(&mut self) {
        self.settings_dialog_active = false;
        self.resume_clipboard_capture();
        self.resume_hotkeys();
    }

    pub(in crate::app) fn open_translate_dialog(&mut self) {
        if let Some(session) = TranslateDialog::current_session() {
            self.translate_dialog_session = Some(session);
            if !self.pause_clipboard_capture("번역 창") {
                return;
            }
            let main_hwnd = self.hwnd;
            let config = self.model.config.clone();
            let translation = self.services.translation_ui.clone();
            let actions = self.action_sender();
            Self::open_dialog_generic("translate", || {
                TranslateDialog::show(main_hwnd, config, translation, actions, session)
            });
            return;
        }
        self.translate_dialog_session = None;

        if !self.pause_clipboard_capture("번역 창") {
            return;
        }

        let session = self.next_clipboard_pause_session();
        self.translate_dialog_session = Some(session);

        let main_hwnd = self.hwnd;
        let config = self.model.config.clone();
        let translation = self.services.translation_ui.clone();
        let actions = self.action_sender();
        if let Err(error) = TranslateDialog::show(main_hwnd, config, translation, actions, session)
        {
            self.translate_dialog_session = None;
            tracing::error!("Failed to open translate dialog: {error}");
            self.resume_clipboard_capture();
        }
    }

    pub(in crate::app) fn handle_translate_dialog_closed(&mut self, session: u64) {
        if self.translate_dialog_session != Some(session) {
            return;
        }
        self.translate_dialog_session = None;
        self.resume_clipboard_capture();
    }

    pub(in crate::app) fn open_backlog_dialog(&mut self) {
        let main_hwnd = self.hwnd;
        let store = self.model.backlog.clone();
        let actions = self.action_sender();
        Self::open_dialog_generic("backlog", || BacklogDialog::show(main_hwnd, store, actions));
    }

    pub(in crate::app) fn open_file_trans_dialog(&mut self) {
        if let Some(session) = FileTransDialog::current_session() {
            self.file_trans_dialog_session = Some(session);
            if !self.pause_clipboard_capture("파일 번역 창") {
                return;
            }
            let main_hwnd = self.hwnd;
            let config = self.model.config.clone();
            let supervisor = self.services.file_translation.clone();
            let actions = self.action_sender();
            Self::open_dialog_generic("file_trans", || {
                FileTransDialog::show(main_hwnd, config, supervisor, actions, session)
            });
            return;
        }
        self.file_trans_dialog_session = None;

        if !self.pause_clipboard_capture("파일 번역 창") {
            return;
        }
        let session = self.next_clipboard_pause_session();
        self.file_trans_dialog_session = Some(session);

        let main_hwnd = self.hwnd;
        let config = self.model.config.clone();
        let supervisor = self.services.file_translation.clone();
        let actions = self.action_sender();
        if let Err(error) = FileTransDialog::show(main_hwnd, config, supervisor, actions, session) {
            self.file_trans_dialog_session = None;
            tracing::error!("Failed to open file_trans dialog: {error}");
            self.resume_clipboard_capture();
        }
    }

    pub(in crate::app) fn handle_file_trans_dialog_closed(&mut self, session: u64) {
        if self.file_trans_dialog_session != Some(session) {
            return;
        }
        self.file_trans_dialog_session = None;
        self.resume_clipboard_capture();
    }
}

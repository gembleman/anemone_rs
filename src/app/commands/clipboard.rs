use crate::app::{App, state};
use crate::window;

fn advance_pause_session_counter(current: u64) -> (u64, u64) {
    let issued = current;
    let mut next = current.wrapping_add(1);
    if next == 0 {
        next = 1;
    }
    (issued, next)
}

impl App {
    pub(in crate::app) fn clipboard_capture_paused(&self) -> bool {
        state::clipboard_capture_is_paused(
            self.translate_dialog_session.is_some(),
            self.file_trans_dialog_session.is_some(),
            self.settings_dialog_active,
            self.context_menu_active,
            self.model.runtime.overlay_notice.is_some(),
            self.model.runtime.hook_session.is_some(),
        )
    }

    pub(super) fn next_clipboard_pause_session(&mut self) -> u64 {
        let (session, next) = advance_pause_session_counter(self.next_clipboard_pause_session);
        self.next_clipboard_pause_session = next;
        session
    }

    pub(in crate::app) fn pause_clipboard_capture(&mut self, reason: &str) -> bool {
        if self.clipboard.is_watching()
            && let Err(error) = self.clipboard.stop()
        {
            tracing::error!("Failed to pause clipboard listener for {reason}: {error}");
            crate::dialogs::helpers::show_error_message(
                self.hwnd,
                "클립보드 감시 오류",
                &format!("{reason} 사용 중 클립보드 감시를 중지하지 못했습니다.\n\n{error}"),
            );
            return false;
        }
        self.drop_clipboard_debounce();
        true
    }

    pub(in crate::app) fn resume_clipboard_capture(&mut self) {
        if self.clipboard_capture_paused()
            || !self.model.config.effective().clipboard_watch
            || self.clipboard.is_watching()
        {
            return;
        }
        if let Err(error) = self.clipboard.start() {
            self.reconcile_clipboard_watch(true, false);
            tracing::error!("Failed to resume clipboard listener after temporary pause: {error}");
            crate::dialogs::helpers::show_error_message(
                self.hwnd,
                "클립보드 감시 오류",
                &format!("클립보드 감시를 재개하지 못했습니다.\n\n{error}"),
            );
        }
        self.refresh_settings_dialog();
    }

    fn reconcile_clipboard_watch(&mut self, requested: bool, actual: bool) -> bool {
        self.model
            .config
            .reconcile(|config| &mut config.clipboard_watch, requested, actual)
    }

    pub(in crate::app) fn sync_window_state(&mut self) {
        let cfg = self.model.config.effective();
        let click_through = cfg.click_through;
        let topmost = cfg.window_topmost;
        let magnetic_enabled = cfg.magnetic_mode;
        drop(cfg);
        if let Err(error) = self.set_magnetic_enabled(magnetic_enabled) {
            tracing::error!("Failed to synchronize magnetic mode: {error}");
        }
        if self.reconcile_magnetic(magnetic_enabled)
            && !self
                .services
                .config_save
                .request(self.model.config.committed().clone())
        {
            tracing::error!("Failed to request magnetic mode persistence");
        }

        let watch = state::should_watch_clipboard(
            self.model.config.effective().clipboard_watch,
            self.clipboard_capture_paused(),
        );

        window::set_click_through(self.hwnd, click_through);
        window::set_topmost(self.hwnd, topmost);
        self.apply_window_visibility();

        if watch && !self.clipboard.is_watching() {
            if let Err(error) = self.clipboard.start() {
                self.reconcile_clipboard_watch(true, false);
                tracing::error!("Failed to start clipboard listener: {error}");
                crate::dialogs::helpers::show_error_message(
                    self.hwnd,
                    "클립보드 감시 오류",
                    &format!("클립보드 감시를 시작하지 못했습니다.\n\n{error}"),
                );
            }
        } else if !watch && self.clipboard.is_watching() {
            match self.clipboard.stop() {
                Ok(()) => self.drop_clipboard_debounce(),
                Err(error) => {
                    self.reconcile_clipboard_watch(false, true);
                    tracing::error!("Failed to stop clipboard listener: {error}");
                    crate::dialogs::helpers::show_error_message(
                        self.hwnd,
                        "클립보드 감시 오류",
                        &format!("클립보드 감시를 중지하지 못했습니다.\n\n{error}"),
                    );
                }
            }
        }
        self.refresh_settings_dialog();
    }

    pub(in crate::app) fn apply_clipboard_watch(&mut self, enabled: bool) {
        let should_watch = state::should_watch_clipboard(enabled, self.clipboard_capture_paused());
        let result = if should_watch {
            self.clipboard.start()
        } else {
            self.clipboard.stop()
        };
        match result {
            Ok(()) => {
                if !enabled {
                    self.cancel_clipboard_translation();
                }
            }
            Err(error) => {
                self.reconcile_clipboard_watch(enabled, !enabled);
                tracing::error!("Failed to change clipboard listener state: {error}");
                crate::dialogs::helpers::show_error_message(
                    self.hwnd,
                    "클립보드 감시 오류",
                    &format!("클립보드 감시 상태를 변경하지 못했습니다.\n\n{error}"),
                );
            }
        }
        self.refresh_settings_dialog();
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/commands/clipboard.rs"]
mod tests;

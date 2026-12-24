use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE},
};

use super::messages::WM_APP_ACTION;
use super::{App, state::AppAction, state::DialogKind, state::Effect};
use crate::window;

const ACTION_BATCH_SIZE: usize = 32;

#[derive(Clone)]
pub(crate) struct AppActionSender {
    hwnd: HWND,
    queue: Rc<RefCell<VecDeque<AppAction>>>,
}

impl AppActionSender {
    pub(super) fn new(hwnd: HWND, queue: Rc<RefCell<VecDeque<AppAction>>>) -> Self {
        Self { hwnd, queue }
    }

    fn send(&self, action: AppAction) {
        self.queue.borrow_mut().push_back(action);
        if unsafe { PostMessageW(self.hwnd, WM_APP_ACTION, 0, 0) } == 0 {
            tracing::error!("AppAction 알림을 게시하지 못했습니다");
        }
    }

    pub(crate) fn settings_applied(&self) {
        self.send(AppAction::SettingsApplied);
    }

    pub(crate) fn preview_settings(&self, session: u64) {
        let mut queue = self.queue.borrow_mut();
        if matches!(queue.back(), Some(AppAction::PreviewSettings(last)) if *last == session) {
            return;
        }
        let notify = !matches!(queue.back(), Some(AppAction::PreviewSettings(_)));
        queue.push_back(AppAction::PreviewSettings(session));
        drop(queue);
        if notify && unsafe { PostMessageW(self.hwnd, WM_APP_ACTION, 0, 0) } == 0 {
            tracing::error!("AppAction 알림을 게시하지 못했습니다");
        }
    }

    pub(crate) fn clear_backlog(&self) {
        self.send(AppAction::ClearBacklog);
    }

    pub(crate) fn clear_translation_cache(&self) {
        self.send(AppAction::ClearTranslationCache);
    }

    pub(crate) fn set_translation_route(
        &self,
        route: crate::config::TranslationRoute,
        config: crate::config::TranslationRouteConfig,
    ) {
        self.send(AppAction::SetTranslationRoute { route, config });
    }

    pub(crate) fn save_hook_profile(&self, hook_name: String, hook_code: Option<String>) {
        self.send(AppAction::SaveHookProfile {
            hook_name,
            hook_code,
        });
    }

    pub(crate) fn set_hook_merge_window(&self, window_ms: u32) {
        self.send(AppAction::SetHookMergeWindow(window_ms));
    }

    pub(crate) fn hotkey_capture_started(&self) {
        self.send(AppAction::HotkeyCaptureStarted);
    }

    pub(crate) fn hotkey_capture_ended(&self) {
        self.send(AppAction::HotkeyCaptureEnded);
    }

    pub(crate) fn settings_dialog_closed(&self, session: u64) {
        self.send(AppAction::SettingsDialogClosed(session));
    }

    pub(crate) fn translate_dialog_closed(&self, session: u64) {
        self.send(AppAction::TranslateDialogClosed(session));
    }

    pub(crate) fn file_trans_dialog_closed(&self, session: u64) {
        self.send(AppAction::FileTransDialogClosed(session));
    }

    pub(crate) fn press_update_button(&self) {
        self.send(AppAction::UpdateButtonPressed);
    }
}

impl App {
    pub(super) fn action_sender(&self) -> AppActionSender {
        AppActionSender::new(self.hwnd, self.action_queue.clone())
    }

    pub(super) fn process_actions(&mut self) {
        for _ in 0..ACTION_BATCH_SIZE {
            let action = { self.action_queue.borrow_mut().pop_front() };
            let Some(action) = action else {
                break;
            };
            if let AppAction::PreviewSettings(session) = action {
                let mut queue = self.action_queue.borrow_mut();
                while matches!(queue.front(), Some(AppAction::PreviewSettings(next)) if *next == session)
                {
                    queue.pop_front();
                }
            }
            let effects = self.model.update(action);
            self.run_effects(effects);
        }
        if !self.action_queue.borrow().is_empty()
            && unsafe { PostMessageW(self.hwnd, WM_APP_ACTION, 0, 0) } == 0
        {
            tracing::error!("남은 AppAction 알림을 게시하지 못했습니다");
        }
    }

    pub(super) fn run_effects(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Repaint => {
                    if let Err(error) = self.paint() {
                        tracing::warn!("AppAction repaint failed: {error}");
                    }
                }
                Effect::SyncWindowState => self.sync_window_state(),
                Effect::SaveConfig => {
                    if !self
                        .services
                        .config_save
                        .request(self.model.config.committed().clone())
                    {
                        tracing::error!("설정 저장 워커가 요청을 받지 못했습니다");
                    }
                }
                Effect::SetWindowVisible(visible) => {
                    self.model.runtime.notice_shows_window = visible;
                    if let Some(magnetic) = self.magnetic.as_mut().filter(|_| visible) {
                        magnetic.show_until_next_minimize();
                    }
                    self.apply_window_visibility();
                }
                Effect::SetClickThrough(enabled) => {
                    window::set_click_through(self.hwnd, enabled);
                }
                Effect::SetClipboardWatch(enabled) => self.apply_clipboard_watch(enabled),
                Effect::SetMagnetic(enabled) => self.apply_magnetic_request(enabled),
                Effect::RefreshSettings => self.refresh_settings_dialog(),
                Effect::ReregisterHotkeys => self.reregister_hotkeys(),
                Effect::SuspendHotkeys => self.suspend_hotkeys(),
                Effect::ResumeHotkeys => self.resume_hotkeys(),
                Effect::OpenDialog(kind) => match kind {
                    DialogKind::Settings => self.open_settings_dialog(),
                    DialogKind::Translate => self.open_translate_dialog(),
                    DialogKind::Backlog => self.open_backlog_dialog(),
                    DialogKind::FileTranslation => self.open_file_trans_dialog(),
                    DialogKind::HookFind => self.open_hook_find_dialog(),
                },
                Effect::ClearTranslationCache => self.services.translation_cache.clear(),
                Effect::SettingsDialogClosed => self.handle_settings_dialog_closed(),
                Effect::TranslateDialogClosed(session) => {
                    self.handle_translate_dialog_closed(session);
                }
                Effect::FileTransDialogClosed(session) => {
                    self.handle_file_trans_dialog_closed(session);
                }
                Effect::Close => {
                    if unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) } == 0 {
                        tracing::error!("WM_CLOSE 게시 실패");
                    }
                }
                Effect::CheckOrApplyUpdate => self.check_or_apply_update(),
                Effect::HookStop => self.stop_hook_session(),
            }
        }
    }
}

use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::{App, HOOK_MERGE_TIMER};
use crate::hook::{HookEvent, text_bridge::HookText};

impl App {
    pub(super) fn handle_hook_state(&mut self) {
        for event in self.services.hook.drain_events() {
            match event {
                HookEvent::Attached {
                    pid,
                    arch,
                    process_name,
                } => self.handle_hook_attached(pid, arch, process_name),
                HookEvent::AttachFailed { pid, error } => {
                    tracing::error!(pid, "후킹 연결 실패: {error}");
                    crate::dialogs::helpers::show_error_message(
                        self.hwnd,
                        "후킹 연결 실패",
                        &error,
                    );
                }
                HookEvent::Detached { pid, by_user } => {
                    tracing::debug!(pid, by_user, "후킹 세션 종료 처리");
                    self.handle_hook_detached(by_user);
                }
                HookEvent::Text(hook_text) => self.submit_hook_text(hook_text),
                HookEvent::FoundHook(found) => {
                    crate::dialogs::hook_find::add_candidate(found);
                }
                HookEvent::Info(message) => {
                    tracing::info!(target: "hook_dll", "{message}");
                }
            }
        }
    }

    fn handle_hook_attached(&mut self, pid: u32, arch: crate::hook::Arch, process_name: String) {
        tracing::info!(pid, arch = arch.label(), %process_name, "게임 후킹 시작");
        self.model.runtime.hook_session = Some(super::state::HookSessionInfo {
            pid,
            process_name: process_name.clone(),
            arch_label: arch.label().to_string(),
        });
        if let Err(error) = self.model.config.save() {
            tracing::warn!("마지막 후킹 대상 저장 실패: {error}");
        }
    }

    fn handle_hook_detached(&mut self, by_user: bool) {
        if !by_user {
            tracing::info!("게임과의 후킹 세션이 끊겼습니다 (프로세스 종료 추정)");
        }
        self.clear_hook_pending();
        self.model.runtime.hook_session = None;
    }

    fn submit_hook_text(&mut self, hook_text: HookText) {
        let hook_config = &self.model.config.hook;
        if !hook_config.enabled {
            return;
        }
        if hook_config.max_text_length > 0
            && hook_text.text.chars().count() > hook_config.max_text_length as usize
        {
            tracing::debug!(
                len = hook_text.text.chars().count(),
                "hook text skipped: exceeds max_text_length"
            );
            return;
        }

        self.model.runtime.hook_merger.submit(hook_text);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), HOOK_MERGE_TIMER);
        }
        let delay = self.model.config.hook.merge_window_ms.max(1);
        let timer = unsafe { SetTimer(Some(self.hwnd), HOOK_MERGE_TIMER, delay, None) };
        if timer == 0 {
            tracing::warn!("후킹 병합 타이머를 만들지 못했습니다; 즉시 번역합니다");
            self.flush_hook_texts();
        }
    }

    pub(super) fn handle_hook_merge_timer(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), HOOK_MERGE_TIMER);
        }
        self.flush_hook_texts();
    }

    fn flush_hook_texts(&mut self) {
        let ready = self.model.runtime.hook_merger.drain_all();
        if let Some(latest) = ready.last() {
            self.request_translation_async(&latest.text);
        }
    }

    pub(super) fn clear_hook_pending(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::KillTimer as kill;
        unsafe {
            let _ = kill(Some(self.hwnd), HOOK_MERGE_TIMER);
        }
        self.model.runtime.hook_merger.drain_all();
    }
}

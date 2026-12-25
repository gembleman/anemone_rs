use std::collections::VecDeque;

use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use super::{App, HOOK_MERGE_TIMER, state};
use crate::hook::{HookEvent, text_bridge::HookText};

const MERGE_TIMER_PERIOD_MS: u32 = 10;
const HOOK_EVENT_BATCH_SIZE: usize = 64;

impl App {
    pub(super) fn handle_hook_state(&mut self) {
        for event in self.services.hook.drain_events_batch(HOOK_EVENT_BATCH_SIZE) {
            match event {
                HookEvent::Attached {
                    pid,
                    arch,
                    process_name,
                    exe_sha256,
                } => {
                    let target_label = format!("{} (PID {}, {})", process_name, pid, arch.label());
                    self.handle_hook_attached(pid, arch, process_name, exe_sha256);
                    crate::dialogs::hook_find::notify_attached(target_label);
                }
                HookEvent::UpdatingFiles => crate::dialogs::hook_find::notify_updating_files(),
                HookEvent::AttachFailed { pid, error } => {
                    tracing::error!(pid, "후킹 연결 실패: {error}");
                    self.handle_hook_detached(true);
                    crate::dialogs::hook_find::notify_detached();
                    crate::dialogs::helpers::show_error_message(
                        self.hwnd,
                        "후킹 연결 실패",
                        &error,
                    );
                }
                HookEvent::Detached { pid, by_user } => {
                    tracing::debug!(pid, by_user, "후킹 세션 종료 처리");
                    self.handle_hook_detached(by_user);
                    crate::dialogs::hook_find::notify_detached();
                }
                HookEvent::Text { text, received_at } => {
                    self.submit_hook_text(text, received_at);
                }
                HookEvent::EngineDetected(engine_name) => {
                    self.handle_engine_detected(engine_name);
                }
                HookEvent::FoundHook { found, generation } => {
                    crate::dialogs::hook_find::add_candidate(generation, *found);
                }
                HookEvent::HookInserted { address, hook_code } => {
                    crate::dialogs::hook_find::note_hook_inserted(address, hook_code);
                }
                HookEvent::Info(message) => {
                    tracing::info!(target: "hook_dll", "{message}");
                }
            }
        }
        if self.services.hook.has_pending_events() {
            self.services
                .hook
                .notify_pending_events(self.hwnd as usize, super::messages::WM_APP_HOOK_STATE);
        }
    }

    fn handle_hook_attached(
        &mut self,
        pid: u32,
        arch: crate::hook::Arch,
        process_name: String,
        exe_sha256: Option<String>,
    ) {
        crate::dialogs::hook_find::reset_session();
        tracing::info!(pid, arch = arch.label(), %process_name, "게임 후킹 시작");
        let saved_profile = self
            .model
            .config
            .effective()
            .hook
            .saved_profile(&process_name, exe_sha256.as_deref())
            .cloned();
        self.model.runtime.hook_session = Some(super::state::HookSessionInfo {
            pid,
            process_name: process_name.clone(),
            exe_sha256: exe_sha256.clone(),
            arch_label: arch.label().to_string(),
            detected_engines: Vec::new(),
        });
        crate::hook::set_session_active(true);
        self.start_hook_merge_timer();
        crate::hook::set_session_identity(Some(crate::hook::ProcessIdentity {
            pid,
            name: process_name.clone(),
            sha256: exe_sha256,
        }));
        self.pause_clipboard_capture("게임 후킹");
        self.model.config.change(
            |_| (pid, process_name),
            |target, (pid, name)| {
                target.hook.enabled = true;
                target.hook.last_target_pid = pid;
                target.hook.last_target_name = name;
            },
        );
        if !self
            .services
            .config_save
            .request(self.model.config.committed().clone())
        {
            tracing::warn!("마지막 후킹 대상 저장 요청 실패");
        }

        if let Some(profile) = saved_profile {
            let auto_hook_name = if profile.hook_code.is_some() {
                "UserUI".to_string()
            } else {
                profile.hook_name.clone()
            };
            crate::dialogs::hook_find::prepare_auto_select(auto_hook_name);
            if let Some(code) = profile.hook_code {
                let wide: Vec<u16> = code.encode_utf16().collect();
                if let Some(mut hook_param) = lunahook_rs::hookcode::parse(&wide) {
                    hook_param.name[..6].copy_from_slice(b"UserUI");
                    if self
                        .services
                        .hook
                        .request(crate::hook::HookRequest::NewHook(Box::new(hook_param)))
                        .is_err()
                    {
                        tracing::warn!("저장된 후크 자동 설치 실패: 후킹 워커 종료됨");
                    }
                } else {
                    tracing::warn!("저장된 후크 코드를 해석할 수 없어 자동 설치를 건너뜁니다");
                }
            }
        }
    }

    fn handle_engine_detected(&mut self, engine_name: String) {
        let Some(session) = self.model.runtime.hook_session.as_mut() else {
            return;
        };
        if !session
            .detected_engines
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&engine_name))
        {
            session.detected_engines.push(engine_name);
        }
    }

    fn handle_hook_detached(&mut self, by_user: bool) {
        if !by_user {
            tracing::info!("게임과의 후킹 세션이 끊겼습니다 (프로세스 종료 추정)");
        }
        self.clear_hook_pending();
        crate::dialogs::hook_find::reset_session();
        self.last_render_diagnostic = None;
        self.model.runtime.hook_session = None;
        crate::hook::set_session_active(false);
        crate::hook::set_session_identity(None);
        self.resume_clipboard_capture();
    }

    fn submit_hook_text(&mut self, hook_text: HookText, received_at: std::time::Instant) {
        let ready = self
            .model
            .runtime
            .hook_merger
            .submit_at(hook_text, received_at);
        self.dispatch_hook_texts(ready);
        if self.hook_merge_timer_active {
            return;
        }
        let ready = self.model.runtime.hook_merger.drain_all();
        self.dispatch_hook_texts(ready);
    }

    fn start_hook_merge_timer(&mut self) {
        if self.hook_merge_timer_active {
            return;
        }
        let timer = unsafe { SetTimer(self.hwnd, HOOK_MERGE_TIMER, MERGE_TIMER_PERIOD_MS, None) };
        if timer == 0 {
            tracing::warn!("후킹 병합 타이머를 만들지 못했습니다; 문장을 즉시 번역합니다");
            return;
        }
        self.hook_merge_timer_active = true;
    }

    fn stop_hook_merge_timer(&mut self) {
        if !self.hook_merge_timer_active {
            return;
        }
        unsafe {
            let _ = KillTimer(self.hwnd, HOOK_MERGE_TIMER);
        }
        self.hook_merge_timer_active = false;
    }

    pub(super) fn handle_hook_merge_timer(&mut self) {
        let ready = self.model.runtime.hook_merger.flush_expired();
        self.dispatch_hook_texts(ready);
        if self.services.hook.has_pending_events() {
            self.services
                .hook
                .notify_pending_events(self.hwnd as usize, super::messages::WM_APP_HOOK_STATE);
        }
    }

    fn dispatch_hook_texts(&mut self, mut ready: Vec<HookText>) {
        let kirikiri_engine = self
            .model
            .runtime
            .hook_session
            .as_ref()
            .and_then(|session| {
                session
                    .detected_engines
                    .iter()
                    .find(|engine| crate::hook::text_bridge::is_kirikiri_engine(engine))
                    .map(String::as_str)
            });
        if let Some(engine_name) = kirikiri_engine {
            for text in &mut ready {
                crate::hook::text_bridge::postprocess_hook_text(engine_name, &mut text.text);
            }
        }

        for text in &ready {
            crate::dialogs::hook_find::observe_text(text);
        }

        if !self.model.config.effective().hook.enabled {
            return;
        }

        let max_len = self.model.config.effective().hook.max_text_length;
        for text in ready
            .into_iter()
            .filter(|text| crate::dialogs::hook_find::accepts(text.source))
        {
            tracing::info!(
                target: crate::logging::LUNAHOOK_TARGET,
                "[merged @{:x} ctx={:x} ctx2={:x} {}]{}",
                text.source.address,
                text.source.context,
                text.source.subcontext,
                text.hook_name,
                text.text
            );
            if max_len > 0 && text.text.chars().count() > max_len as usize {
                tracing::debug!(
                    len = text.text.chars().count(),
                    "hook text skipped: exceeds max_text_length"
                );
                continue;
            }
            let queued = state::QueuedHookText {
                text: text.text,
                full_string: text.full_string,
            };
            if let Some(dropped) = queue_hook_text(&mut self.model.runtime.hook_text_queue, queued)
            {
                tracing::debug!(
                    dropped = dropped.text,
                    "후킹 문장 대기열이 가득 차 앞 문장을 버립니다"
                );
            }
        }
        self.pump_hook_translation();
    }

    pub(super) fn pump_hook_translation(&mut self) {
        if self.model.runtime.hook_text_queue.is_empty() {
            return;
        }
        let pending_age = self
            .model
            .runtime
            .pending_translation
            .as_ref()
            .map(state::PendingTranslation::age);
        if state::waits_for_pending_translation(pending_age) {
            return;
        }

        if let Some(joined) = take_queued_hook_text(&mut self.model.runtime.hook_text_queue) {
            tracing::info!(
                target: crate::logging::LUNAHOOK_TARGET,
                "[translate-request]{}",
                joined
            );
            self.request_translation_async(&joined);
        }
    }

    pub(super) fn clear_hook_pending(&mut self) {
        self.stop_hook_merge_timer();
        self.model.runtime.hook_merger.drain_all();
        self.model.runtime.hook_text_queue.clear();
    }
}

fn queue_hook_text(
    queue: &mut VecDeque<state::QueuedHookText>,
    text: state::QueuedHookText,
) -> Option<state::QueuedHookText> {
    let dropped = (queue.len() >= state::MAX_QUEUED_HOOK_TEXTS)
        .then(|| queue.pop_front())
        .flatten();
    queue.push_back(text);
    dropped
}

fn take_queued_hook_text(queue: &mut VecDeque<state::QueuedHookText>) -> Option<String> {
    let mut joined = String::new();
    for piece in queue.drain(..) {
        if piece.full_string && !joined.is_empty() {
            joined.push('\n');
        }
        joined.push_str(&piece.text);
    }
    (!joined.is_empty()).then_some(joined)
}

#[cfg(test)]
#[path = "../../tests/unit/app/hook_text.rs"]
mod tests;

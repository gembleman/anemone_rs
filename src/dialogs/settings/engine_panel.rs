use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::sync_util::lock_or_recover;

use windows_sys::Win32::{
    Foundation::HWND,
    UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled},
    UI::WindowsAndMessaging::*,
};

use super::{SettingsDialog, TAB_TRANSLATION, ctrl_id};
use crate::dialogs::helpers::{combobox_reset_languages, combobox_select_item};
use crate::translation::TranslationEngine;

pub(super) const WM_SERVER_USAGE_RESULT: u32 = WM_APP + 0x33;

type UsageRequest = (String, String);
type UsageResult = Option<crate::translation::server_usage::UsageSnapshot>;
type UsageResultSlot = Arc<Mutex<Vec<UsageResult>>>;

pub(super) struct ServerUsageWorker {
    sender: Mutex<Option<Sender<UsageRequest>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    results: UsageResultSlot,
    active: Arc<AtomicBool>,
}

impl ServerUsageWorker {
    pub(super) fn spawn(hwnd: HWND) -> Option<Self> {
        let (tx, rx) = mpsc::channel::<UsageRequest>();
        let results: UsageResultSlot = Arc::new(Mutex::new(Vec::new()));
        let worker_results = Arc::clone(&results);
        let active = Arc::new(AtomicBool::new(true));
        let worker_active = Arc::clone(&active);
        let hwnd_raw = hwnd as usize;
        let handle = std::thread::Builder::new()
            .name("anemone-server-usage".to_string())
            .spawn(move || Self::worker_thread(rx, worker_results, worker_active, hwnd_raw))
            .map_err(|error| {
                tracing::error!("서버 엔진 사용량 워커를 시작하지 못했습니다: {error}");
            })
            .ok()?;
        Some(Self {
            sender: Mutex::new(Some(tx)),
            handle: Mutex::new(Some(handle)),
            results,
            active,
        })
    }

    pub(super) fn request(&self, url: String, token: String) -> bool {
        let sender = lock_or_recover(&self.sender);
        sender
            .as_ref()
            .is_some_and(|tx| tx.send((url, token)).is_ok())
    }

    pub(super) fn drain_results(&self) -> Vec<UsageResult> {
        let mut results = lock_or_recover(&self.results);
        std::mem::take(&mut *results)
    }

    pub(super) fn shutdown(&self) {
        self.active.store(false, Ordering::Release);
        *lock_or_recover(&self.sender) = None;
        let handle = lock_or_recover(&self.handle).take();
        if let Some(handle) = handle
            && handle.is_finished()
        {
            let _ = handle.join();
        }
    }

    fn worker_thread(
        rx: Receiver<UsageRequest>,
        results: UsageResultSlot,
        active: Arc<AtomicBool>,
        hwnd_raw: usize,
    ) {
        while let Ok((url, token)) = rx.recv() {
            let result = crate::translation::server_usage::snapshot(&url, &token);
            if !active.load(Ordering::Acquire) {
                break;
            }
            lock_or_recover(&results).push(result);
            if unsafe { PostMessageW(hwnd_raw as HWND, WM_SERVER_USAGE_RESULT, 0, 0) } == 0 {
                tracing::warn!("서버 엔진 사용량 결과 알림을 게시하지 못했습니다");
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EngineGroup {
    LocalEngine = 0,
    DeepL = 1,
    Papago = 2,
    Llm = 3,
    Custom = 4,
    ServerEngine = 5,
}

fn format_count(value: u64) -> String {
    let digits = value.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            formatted.push(',');
        }
        formatted.push(character);
    }
    formatted
}

pub(super) fn format_server_usage(
    snapshot: Option<crate::translation::server_usage::UsageSnapshot>,
) -> String {
    let Some(usage) = snapshot else {
        return "이번 달 사용량: 아직 없음".to_string();
    };
    format!(
        "이번 달: 신규 {}토큰 (입력 {} / 출력 {})\r\n캐시 {}자 · 처리 {}건",
        format_count(usage.fresh_total_tokens()),
        format_count(usage.fresh_prompt_tokens),
        format_count(usage.fresh_output_tokens),
        format_count(usage.cached_characters),
        format_count(usage.total_count()),
    )
}

impl SettingsDialog {
    pub(super) fn engine_group(engine: TranslationEngine) -> Option<EngineGroup> {
        match engine {
            TranslationEngine::LocalEngine => Some(EngineGroup::LocalEngine),
            TranslationEngine::DeepL => Some(EngineGroup::DeepL),
            TranslationEngine::Papago => Some(EngineGroup::Papago),
            TranslationEngine::Llm => Some(EngineGroup::Llm),
            TranslationEngine::Custom => Some(EngineGroup::Custom),
            TranslationEngine::ServerEngine => Some(EngineGroup::ServerEngine),
            TranslationEngine::Google => None,
        }
    }

    pub(super) fn update_engine_controls(&self, engine: TranslationEngine) {
        let active = Self::engine_group(engine).map(|group| group as usize);
        let translation_tab_visible = self.current_tab == TAB_TRANSLATION;
        let free_token_button = self.control(ctrl_id::SERVER_ENGINE_FREE_TOKEN_BTN).ok();
        let usage_refresh_button = self.control(ctrl_id::SERVER_ENGINE_USAGE_REFRESH_BTN).ok();
        let signup_in_progress = self.server_signup_in_progress.get();
        let usage_refresh_in_progress = self.server_usage_refresh_in_progress.get();
        unsafe {
            for (idx, group) in self.engine_controls.iter().enumerate() {
                let visible = translation_tab_visible && active == Some(idx);
                for &h in group {
                    let blocked_by_signup = signup_in_progress && Some(h) == free_token_button;
                    let blocked_by_usage =
                        usage_refresh_in_progress && Some(h) == usage_refresh_button;
                    let enabled = visible && !blocked_by_signup && !blocked_by_usage;
                    if (IsWindowEnabled(h) != 0) != enabled {
                        let _ = EnableWindow(h, if enabled { 1 } else { 0 });
                    }
                    if (IsWindowVisible(h) != 0) != visible {
                        let _ = ShowWindow(h, if visible { SW_SHOW } else { SW_HIDE });
                    }
                }
            }
        }
        if translation_tab_visible && engine == TranslationEngine::ServerEngine {
            self.refresh_server_token_status();
        }
        if translation_tab_visible && engine == TranslationEngine::LocalEngine {
            self.request_local_engine_path_validation();
        }
    }

    pub(super) fn refresh_server_token_status(&self) {
        let configured = !self
            .draft
            .borrow()
            .translation
            .server_engine_api_key
            .trim()
            .is_empty();
        self.set_control_text(
            ctrl_id::SERVER_ENGINE_TOKEN_STATUS_LABEL,
            if configured {
                "발급됨 (앱이 보관합니다)"
            } else {
                "없음 — [무료 API key 받기]를 눌러 주세요"
            },
        );
    }

    pub(super) fn handle_server_usage_refresh_button(&mut self) {
        if self.server_usage_refresh_in_progress.get() {
            return;
        }
        let (url, token) = {
            let draft = self.draft.borrow();
            (
                draft.translation.server_engine_url.clone(),
                draft.translation.server_engine_api_key.clone(),
            )
        };
        let accepted = {
            let mut slot = self.server_usage_worker.borrow_mut();
            if slot.is_none() {
                *slot = ServerUsageWorker::spawn(self.hwnd);
            }
            slot.as_ref()
                .is_some_and(|worker| worker.request(url, token))
        };
        if !accepted {
            crate::dialogs::helpers::show_error_message(
                self.hwnd,
                "사용량 새로고침",
                "사용량 조회를 시작할 수 없습니다.",
            );
            return;
        }
        self.set_control_text(
            ctrl_id::SERVER_ENGINE_USAGE_LABEL,
            "이번 달 사용량: 조회 중...",
        );
        self.set_server_usage_refresh_in_progress(true);
    }

    pub(super) fn handle_server_usage_result(&mut self) {
        let results = {
            let slot = self.server_usage_worker.borrow();
            match slot.as_ref() {
                Some(worker) => worker.drain_results(),
                None => return,
            }
        };
        let Some(result) = results.last().copied() else {
            return;
        };
        self.set_server_usage_refresh_in_progress(false);
        self.set_control_text(
            ctrl_id::SERVER_ENGINE_USAGE_LABEL,
            &format_server_usage(result),
        );
    }

    fn set_server_usage_refresh_in_progress(&self, in_progress: bool) {
        self.server_usage_refresh_in_progress.set(in_progress);
        let engine = self.draft.borrow().translation.get_engine();
        if let Ok(engine) = engine {
            self.update_engine_controls(engine);
        }
    }

    pub(super) fn refresh_language_combos(&self, engine: TranslationEngine) {
        unsafe {
            let src = GetDlgItem(self.hwnd, ctrl_id::TRANS_SOURCE_LANG as i32);
            let tgt = GetDlgItem(self.hwnd, ctrl_id::TRANS_TARGET_LANG as i32);
            if src.is_null() || tgt.is_null() {
                return;
            }

            combobox_reset_languages(src, engine.supported_source_languages());
            let index = self.draft.borrow().translation.source_lang_index(engine);
            let src_sel = match index {
                Ok(index) => index,
                Err(error) => {
                    tracing::error!("번역 언어 설정 오류: {error}");
                    return;
                }
            };
            combobox_select_item(src, src_sel);

            let source = engine
                .supported_source_languages()
                .get(src_sel)
                .copied()
                .or_else(|| engine.supported_source_languages().first().copied());
            let Some(source) = source else {
                return;
            };
            let targets = engine.supported_targets_for(source);

            combobox_reset_languages(tgt, &targets);
            let configured_target = self.draft.borrow().translation.get_target_language().ok();
            let tgt_sel = configured_target
                .and_then(|target| targets.iter().position(|&language| language == target))
                .unwrap_or(0);
            combobox_select_item(tgt, tgt_sel);
        }
    }

    pub(super) fn apply_engine_state(&mut self, engine: TranslationEngine) {
        self.resize_translation_group(engine);
        self.update_engine_controls(engine);
        self.refresh_language_combos(engine);
        if self.current_tab == TAB_TRANSLATION {
            self.adjust_dialog_size_for_tab(TAB_TRANSLATION);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/settings/engine_panel.rs"]
mod tests;

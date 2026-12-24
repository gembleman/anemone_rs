use std::sync::Arc;

use super::backlog::LogEntry;
use super::{App, state};
use crate::clipboard::ClipboardUpdate;
use crate::translation::{Language, TranslationEngine};

const PAID_ENGINE_DEBOUNCE_MS: u32 = 150;

fn debounce_delay_ms(engine: TranslationEngine, configured_ms: u32) -> u32 {
    match engine {
        TranslationEngine::Llm => configured_ms,
        TranslationEngine::Google
        | TranslationEngine::DeepL
        | TranslationEngine::Papago
        | TranslationEngine::ServerEngine
        | TranslationEngine::Custom => PAID_ENGINE_DEBOUNCE_MS,
        TranslationEngine::LocalEngine => 0,
    }
}

fn bypasses_translation(guard_enabled: bool, source_lang: Language, text: &str) -> bool {
    guard_enabled && !crate::translation::lang_utils::text_matches_script(source_lang, text)
}

fn log_clipboard_metadata(text: &str) {
    tracing::debug!(
        clipboard_chars = text.chars().count(),
        "clipboard text detected"
    );
}

fn log_translation_failure(error: &crate::translation::TranslationError) {
    tracing::error!(
        category = error.log_category(),
        status_code = ?error.log_status_code(),
        "translation failed"
    );
}

impl App {
    pub(super) fn handle_clipboard_change(&mut self) {
        if !self.model.config.effective().clipboard_watch || !self.clipboard.is_watching() {
            return;
        }
        if self.clipboard_capture_paused() {
            return;
        }
        let max_len = self.model.config.effective().clipboard_max_length as usize;
        match self.clipboard.on_clipboard_update(max_len) {
            ClipboardUpdate::Unchanged => {}
            ClipboardUpdate::TooLong => {
                tracing::debug!("Clipboard text skipped: exceeds clipboard_max_length {max_len}");
            }
            ClipboardUpdate::Retry(error) => {
                tracing::debug!("clipboard read failed temporarily; retrying: {error}");
                let timer = unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(
                        self.hwnd,
                        super::CLIPBOARD_READ_RETRY_TIMER,
                        50,
                        None,
                    )
                };
                if timer == 0 {
                    tracing::warn!("clipboard read retry timer could not be created");
                }
            }
            ClipboardUpdate::Failed(error) => {
                tracing::warn!("clipboard read failed after retries: {error}");
            }
            ClipboardUpdate::Text(text) => {
                if max_len > 0 {
                    let text_len = text.chars().count();
                    if text_len > max_len {
                        tracing::debug!(
                            "Clipboard text skipped: length {} exceeds clipboard_max_length {}",
                            text_len,
                            max_len
                        );
                        return;
                    }
                }

                log_clipboard_metadata(&text);

                if self.clipboard_text_bypasses_translation(&text) {
                    tracing::debug!(
                        "clipboard text skipped: 소스 언어의 문자가 없어 원문을 그대로 표시합니다"
                    );
                    self.show_untranslated(text);
                    return;
                }

                let delay_ms = {
                    let config = self.model.config.effective();
                    match config.translation.get_engine() {
                        Ok(engine) => debounce_delay_ms(engine, config.translation.llm.debounce_ms),
                        Err(error) => {
                            tracing::error!("자동 번역 설정 오류: {error}");
                            0
                        }
                    }
                };
                self.schedule_clipboard_translation(text, delay_ms);
            }
        }
    }

    fn clipboard_text_bypasses_translation(&self, text: &str) -> bool {
        let config = self.model.config.effective();
        let Ok(source_lang) = config.translation.get_source_language() else {
            return false;
        };
        bypasses_translation(config.clipboard_source_language_guard, source_lang, text)
    }

    fn show_untranslated(&mut self, text: String) {
        self.cancel_clipboard_translation();
        self.model.runtime.original_text.clone_from(&text);
        self.model.runtime.translated_text.clone_from(&text);
        self.push_backlog(LogEntry::new(text.clone()).with_translation(text));
        if let Err(e) = self.paint() {
            tracing::warn!("paint failed during untranslated passthrough: {e}");
        }
    }

    fn schedule_clipboard_translation(&mut self, text: String, debounce_ms: u32) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

        self.model.runtime.clipboard_debounce.submit(text);
        unsafe {
            let _ = KillTimer(self.hwnd, super::CLIPBOARD_DEBOUNCE_TIMER);
            let _ = KillTimer(self.hwnd, super::CLIPBOARD_READ_RETRY_TIMER);
        }
        if debounce_ms == 0 {
            self.handle_clipboard_debounce_timer();
            return;
        }

        let timer = unsafe {
            SetTimer(
                self.hwnd,
                super::CLIPBOARD_DEBOUNCE_TIMER,
                debounce_ms,
                None,
            )
        };
        if timer == 0 {
            tracing::warn!(
                "clipboard debounce timer could not be created; dispatching immediately"
            );
            self.handle_clipboard_debounce_timer();
        }
    }

    pub(super) fn handle_clipboard_debounce_timer(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::KillTimer;
        unsafe {
            let _ = KillTimer(self.hwnd, super::CLIPBOARD_DEBOUNCE_TIMER);
            let _ = KillTimer(self.hwnd, super::CLIPBOARD_READ_RETRY_TIMER);
        }
        if let Some(text) = self.model.runtime.clipboard_debounce.take() {
            self.request_translation_async(&text);
        }
    }

    pub(super) fn cancel_clipboard_translation(&mut self) {
        self.drop_clipboard_debounce();
        self.services.translation_ui.cancel(self.hwnd);
        if self.model.discard_pending_translation()
            && let Err(error) = self.paint()
        {
            tracing::warn!("paint failed after translation cancel: {error}");
        }
    }

    pub(super) fn drop_clipboard_debounce(&mut self) {
        use windows_sys::Win32::UI::WindowsAndMessaging::KillTimer;
        unsafe {
            let _ = KillTimer(self.hwnd, super::CLIPBOARD_DEBOUNCE_TIMER);
            let _ = KillTimer(self.hwnd, super::CLIPBOARD_READ_RETRY_TIMER);
        }
        self.model.runtime.clipboard_debounce.clear();
    }

    pub(super) fn request_translation_async(&mut self, text: &str) {
        use crate::translation::PreparedJob;

        let cache_enabled = self.model.config.effective().clipboard_cache_enabled;
        let prepared = PreparedJob::from_config_cached(&self.model.config.effective().translation);
        let job = match prepared {
            Ok(spec) => spec,
            Err(error) => {
                tracing::warn!("자동 번역 요청을 구성할 수 없습니다: {error}");
                self.capture_without_translation(text);
                return;
            }
        };

        let engine_id = job.engine().cache_engine_id();
        let lookup = cache_enabled && engine_id.is_some();
        let cache_key = job.cache_key(engine_id.unwrap_or_default(), text);

        if lookup && let Some(cached) = self.services.translation_cache.get(&cache_key) {
            tracing::debug!("clipboard translation cache hit");
            tracing::info!(
                target: crate::logging::LUNAHOOK_TARGET,
                "[translate-cache-hit original={:?}]{}",
                text,
                cached
            );
            self.services.translation_ui.cancel(self.hwnd);
            self.model.runtime.pending_translation = None;
            self.model.runtime.original_text = text.to_string();
            self.model.runtime.translated_text.clone_from(&cached);
            self.push_backlog(LogEntry::new(text.to_string()).with_translation(cached));
            if let Err(e) = self.paint() {
                tracing::warn!("paint failed during cached translation: {e}");
            }
            return;
        }

        let original: Arc<str> = Arc::from(text);

        let request =
            self.services
                .translation_ui
                .request(self.hwnd, Arc::clone(&original), (*job).clone());

        match request {
            Ok(req_id) => {
                self.model.runtime.pending_translation =
                    Some(state::PendingTranslation::new(req_id, original, cache_key));
                self.model.runtime.original_text = text.to_string();
                self.model.runtime.translated_text = state::TRANSLATING_TEXT.to_string();
            }
            Err(error) => {
                tracing::error!("Translation request failed: {error}");
                self.model.runtime.pending_translation = None;
                self.model.runtime.original_text = text.to_string();
                self.model.runtime.translated_text.clear();
                self.push_backlog(LogEntry::new(text.to_string()));
            }
        }

        if let Err(e) = self.paint() {
            tracing::warn!("paint failed during translation: {e}");
        }
    }

    fn capture_without_translation(&mut self, text: &str) {
        self.model.runtime.pending_translation = None;
        self.model.runtime.original_text = text.to_string();
        self.model.runtime.translated_text.clear();
        self.push_backlog(LogEntry::new(text.to_string()));
        if let Err(e) = self.paint() {
            tracing::warn!("paint failed during untranslated capture: {e}");
        }
    }

    pub(super) fn handle_translation_complete(&mut self) {
        let Some((req_id, response)) = self.services.translation_ui.take_response(self.hwnd) else {
            return;
        };

        let cache_engine_id = response.cache_engine_id;
        let Some(completion) = state::correlate_translation(
            &mut self.model.runtime.pending_translation,
            req_id,
            response.result,
        ) else {
            tracing::debug!("Ignoring stale translation response: req_id={req_id}");
            return;
        };

        let original = completion.original;
        let translation = match completion.result {
            Ok(translated) => {
                tracing::info!(
                    target: crate::logging::LUNAHOOK_TARGET,
                    "[translate-complete req_id={req_id} original={:?}]{}",
                    original,
                    translated
                );
                self.model.runtime.original_text = original.to_string();
                self.model.runtime.translated_text.clone_from(&translated);
                if self.model.config.effective().clipboard_cache_enabled
                    && let Some(engine_id) = cache_engine_id
                {
                    let cache_key = crate::translation::CacheKey {
                        engine_id,
                        ..completion.cache_key
                    };
                    self.services.translation_cache.put(&cache_key, &translated);
                }
                Some(translated)
            }
            Err(err) => {
                log_translation_failure(&err);
                self.model.runtime.original_text = original.to_string();
                self.model.runtime.translated_text.clear();
                None
            }
        };

        let mut entry = LogEntry::new(original.to_string());
        if let Some(trans) = translation {
            entry = entry.with_translation(trans);
        }
        self.push_backlog(entry);

        if let Err(e) = self.paint() {
            tracing::warn!("paint failed after translation complete: {e}");
        }

        self.pump_hook_translation();
    }

    fn push_backlog(&mut self, entry: LogEntry) {
        let evicted = self.model.backlog.push(entry.clone());
        self.model.runtime.overlay_view = self
            .model
            .runtime
            .overlay_view
            .keep_anchored_after_push(self.model.backlog.len());
        crate::dialogs::backlog::append_entry(entry, evicted);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/translation.rs"]
mod tests;

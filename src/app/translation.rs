use super::{App, CLIPBOARD_TRANSLATION_TIMER, state};
use crate::dialogs::{LogEntry, add_to_backlog};
use crate::translation::{TranslationEngine, request_translation, take_response};
use windows::Win32::UI::WindowsAndMessaging::SetTimer;

fn debounce_delay_ms(engine: TranslationEngine, configured_ms: u32) -> u32 {
    if engine == TranslationEngine::Llm {
        configured_ms
    } else {
        0
    }
}

impl App {
    pub(super) fn handle_clipboard_change(&mut self) {
        if let Some(text) = self.clipboard.on_clipboard_update() {
            let max_len = self.config.borrow().clipboard_max_length as usize;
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

            tracing::debug!("Clipboard: {}", text);

            let delay_ms = {
                let config = self.config.borrow();
                let engine = match config.translation.get_engine() {
                    Ok(engine) => engine,
                    Err(error) => {
                        tracing::error!("자동 번역 설정 오류: {error}");
                        return;
                    }
                };
                debounce_delay_ms(engine, config.translation.llm.debounce_ms)
            };
            if delay_ms == 0 {
                self.pending_clipboard_translation = None;
                self.request_translation_async(&text);
            } else {
                self.pending_clipboard_translation = Some(text);
                unsafe {
                    SetTimer(Some(self.hwnd), CLIPBOARD_TRANSLATION_TIMER, delay_ms, None);
                }
            }
        }
    }

    pub(super) fn flush_debounced_translation(&mut self) {
        if let Some(text) = self.pending_clipboard_translation.take() {
            self.request_translation_async(&text);
        }
    }

    fn request_translation_async(&mut self, text: &str) {
        use crate::translation::TranslationJobSpec;

        let config = self.config.borrow();
        let spec = match TranslationJobSpec::from_config(&config.translation) {
            Ok(spec) => spec,
            Err(error) => {
                tracing::warn!("자동 번역 요청을 구성할 수 없습니다: {error}");
                return;
            }
        };
        if let Err(error) = spec.prepare() {
            tracing::warn!("자동 번역 엔진을 준비할 수 없습니다: {error}");
            return;
        }

        drop(config);

        let request = request_translation(
            self.hwnd,
            text.to_string(),
            spec.engine(),
            spec.source_lang(),
            spec.target_lang(),
            spec.credentials(),
        );

        match request {
            Ok(req_id) => {
                self.state.pending_translation =
                    Some(state::PendingTranslation::new(req_id, text.to_string()));
                self.state.current_text = format!("[번역 중...]\n{text}");
            }
            Err(error) => {
                tracing::error!("Translation request failed: {error}");
                self.state.pending_translation = None;
                self.state.current_text = text.to_string();
                add_to_backlog(&self.backlog_store, LogEntry::new(text.to_string()));
            }
        }

        if let Err(e) = self.paint() {
            tracing::warn!("paint failed during translation: {e}");
        }
    }

    pub(super) fn handle_translation_complete(&mut self, req_id: u64) {
        let Some(response) = take_response(req_id) else {
            return;
        };

        let Some(completion) = state::correlate_translation(
            &mut self.state.pending_translation,
            req_id,
            response.result,
        ) else {
            tracing::debug!("Ignoring stale translation response: req_id={req_id}");
            return;
        };

        let translation = match completion.result {
            Ok(translated) => {
                self.state.current_text = translated.clone();
                Some(translated)
            }
            Err(err) => {
                tracing::error!("Translation error: {}", err);
                self.state.current_text = completion.original.clone();
                None
            }
        };

        let mut entry = LogEntry::new(completion.original);
        if let Some(trans) = translation {
            entry = entry.with_translation(trans);
        }
        add_to_backlog(&self.backlog_store, entry);

        if let Err(e) = self.paint() {
            tracing::warn!("paint failed after translation complete: {e}");
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/translation.rs"]
mod tests;

use super::*;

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

        self.pending_original_text = Some(text.to_string());

        self.current_text = format!("[번역 중...]\n{}", text);
        if let Err(e) = self.paint() {
            tracing::warn!("paint failed during translation: {e}");
        }

        request_translation(
            self.hwnd,
            text.to_string(),
            spec.engine(),
            spec.source_lang(),
            spec.target_lang(),
            spec.credentials(),
        );
    }

    pub(super) fn handle_translation_complete(&mut self, req_id: u64) {
        let Some(response) = take_response(req_id) else {
            return;
        };

        let translation = match response.result {
            Ok(translated) => {
                self.current_text = translated.clone();
                Some(translated)
            }
            Err(err) => {
                tracing::error!("Translation error: {}", err);
                if let Some(ref original) = self.pending_original_text {
                    self.current_text = original.clone();
                }
                None
            }
        };

        if let Some(original) = self.pending_original_text.take() {
            let mut entry = LogEntry::new(original);
            if let Some(trans) = translation {
                entry = entry.with_translation(trans);
            }
            add_to_backlog(&self.backlog_store, entry);
        }

        if let Err(e) = self.paint() {
            tracing::warn!("paint failed after translation complete: {e}");
        }
    }
}

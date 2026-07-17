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
        use crate::translation::{EngineCredentials, TranslationEngine, get_eztrans_manager};

        let config = self.config.borrow();
        let engine = config.translation.get_engine();
        let source_lang = config.translation.get_source_language();
        let target_lang = config.translation.get_target_language();
        let credentials = match engine {
            TranslationEngine::DeepL => EngineCredentials::DeepL {
                keys: config.translation.deepl_effective_keys(),
                strategy: config.translation.deepl_strategy(),
            },
            TranslationEngine::Papago => EngineCredentials::Papago {
                client_id: config.translation.papago_client_id.clone(),
                client_secret: config.translation.papago_client_secret.clone(),
            },
            TranslationEngine::Llm => {
                EngineCredentials::Llm(config.translation.llm.to_call_params())
            }
            _ => EngineCredentials::None,
        };

        if engine == TranslationEngine::EzTrans && !config.translation.eztrans_dll_path.is_empty() {
            let manager = get_eztrans_manager();
            if let Ok(mut mgr) = manager.lock()
                && let Err(e) = mgr.init(
                    &config.translation.eztrans_dll_path,
                    &config.translation.eztrans_dat_path,
                )
            {
                tracing::warn!("EzTrans init failed: {e}");
            }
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
            engine,
            source_lang,
            target_lang,
            credentials,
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

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::TranslationRequest;
use super::dispatch::TranslationDispatch;
use crate::translation::llm::LlmProvider;
use crate::translation::{
    DeepLStrategy, Language, LocalEngineConfig, PreparedEngineKind, TranslationError,
    TranslationResult,
};

pub(super) struct Translated {
    pub(super) text: String,
    pub(super) cache_engine_id: Option<String>,
}

struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl TranslationDispatch {
    const MAX_RETRIES: u32 = 3;
    const INITIAL_BACKOFF_MS: u64 = 500;

    pub(super) async fn translate_deepl_multi_key(
        client: &reqwest::Client,
        text: &str,
        source: Language,
        target: Language,
        keys: &[String],
        strategy: DeepLStrategy,
    ) -> TranslationResult {
        if keys.is_empty() {
            return Err(TranslationError::MissingApiKey);
        }

        let start = match strategy {
            DeepLStrategy::Failover => 0,
            DeepLStrategy::RoundRobin => {
                use std::sync::atomic::AtomicUsize;
                static COUNTER: AtomicUsize = AtomicUsize::new(0);
                COUNTER.fetch_add(1, Ordering::Relaxed) % keys.len()
            }
        };

        let mut last_err = None;
        for offset in 0..keys.len() {
            let idx = (start + offset) % keys.len();
            let key = &keys[idx];
            match super::super::deepl::translate_async_with_client(
                client, text, source, target, key,
            )
            .await
            {
                Ok(s) => return Ok(s),
                Err(e) => {
                    if Self::deepl_should_fallback(&e) && offset + 1 < keys.len() {
                        tracing::warn!(
                            key_index = idx,
                            category = e.log_category(),
                            status_code = ?e.log_status_code(),
                            "DeepL key failed; trying fallback"
                        );
                        last_err = Some(e);
                        continue;
                    }
                    return Err(e);
                }
            }
        }

        Err(last_err.unwrap_or(TranslationError::MissingApiKey))
    }

    pub(super) fn deepl_should_fallback(err: &TranslationError) -> bool {
        match err {
            TranslationError::Api { code, .. } | TranslationError::RateLimited { code, .. } => {
                matches!(code, 429 | 456 | 403)
            }
            _ => false,
        }
    }

    pub(crate) async fn translate_async(
        req: &TranslationRequest,
        client: &reqwest::Client,
    ) -> TranslationResult {
        Self::translate_identified(req, client)
            .await
            .map(|translated| translated.text)
    }

    pub(super) async fn translate_identified(
        req: &TranslationRequest,
        client: &reqwest::Client,
    ) -> Result<Translated, TranslationError> {
        let mut last_err = None;
        let request_id = super::super::server_engine::next_request_id();

        let length = req.text.chars().count();
        let max = req.job.engine().max_input_chars();
        if length > max {
            return Err(TranslationError::InputTooLong {
                engine: req.job.engine().display_name(),
                length,
                max,
            });
        }

        for attempt in 0..=Self::MAX_RETRIES {
            if attempt > 0 {
                let server_delay = Self::retry_delay(last_err.as_ref(), attempt);
                let jitter = Duration::from_millis(
                    (req.id.wrapping_mul(37).wrapping_add(attempt as u64 * 101)) % 251,
                );
                let delay = server_delay.saturating_add(jitter);
                tracing::warn!(
                    attempt,
                    max_retries = Self::MAX_RETRIES,
                    delay_ms = delay.as_millis(),
                    "translation retry scheduled"
                );
                tokio::time::sleep(delay).await;
            }

            match Self::translate_once(req, client, request_id).await {
                Ok(result) => return Ok(result),
                Err(e) => {
                    if e.is_retryable() && attempt < Self::MAX_RETRIES {
                        tracing::warn!(
                            category = e.log_category(),
                            status_code = ?e.log_status_code(),
                            "retryable translation failure"
                        );
                        last_err = Some(e);
                        continue;
                    }
                    return Err(e);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| TranslationError::Engine("알 수 없는 오류".to_string())))
    }

    pub(super) fn retry_delay(error: Option<&TranslationError>, attempt: u32) -> Duration {
        error
            .and_then(TranslationError::retry_after)
            .unwrap_or_else(|| {
                Duration::from_millis(Self::INITIAL_BACKOFF_MS * 2u64.pow(attempt - 1))
            })
    }

    async fn translate_once(
        req: &TranslationRequest,
        client: &reqwest::Client,
        request_id: u64,
    ) -> Result<Translated, TranslationError> {
        let languages = req.job.languages();
        let result = match req.job.engine().kind() {
            PreparedEngineKind::LocalEngine { process, .. } => {
                return Self::translate_local_engine(req, process.clone()).await;
            }
            PreparedEngineKind::Google => {
                super::super::google::translate_async_with_client(
                    client,
                    &req.text,
                    languages.source(),
                    languages.target(),
                )
                .await
            }
            PreparedEngineKind::DeepL { keys, strategy } => {
                Self::translate_deepl_multi_key(
                    client,
                    &req.text,
                    languages.source(),
                    languages.target(),
                    keys.as_slice(),
                    *strategy,
                )
                .await
            }
            PreparedEngineKind::Papago {
                client_id,
                client_secret,
            } => {
                super::super::papago_api::translate_async_with_client(
                    client,
                    &req.text,
                    languages.source(),
                    languages.target(),
                    client_id,
                    client_secret,
                )
                .await
            }
            PreparedEngineKind::Llm(params) => {
                let result = match params.provider {
                    LlmProvider::OpenAi | LlmProvider::Grok | LlmProvider::OpenRouter => {
                        super::super::llm::openai_compat::translate_async_with_client(
                            client,
                            &req.text,
                            languages.source(),
                            languages.target(),
                            params,
                        )
                        .await
                    }
                    LlmProvider::Anthropic => {
                        super::super::llm::anthropic::translate_async_with_client(
                            client,
                            &req.text,
                            languages.source(),
                            languages.target(),
                            params,
                        )
                        .await
                    }
                    LlmProvider::Gemini => {
                        super::super::llm::gemini::translate_async_with_client(
                            client,
                            &req.text,
                            languages.source(),
                            languages.target(),
                            params,
                        )
                        .await
                    }
                };
                if let Ok(ref output) = result {
                    super::super::llm::usage::record(req.text.len(), output.len());
                }
                result
            }
            PreparedEngineKind::ServerEngine(params) => {
                super::super::server_engine::translate_async_with_client_for_request(
                    client,
                    &req.text,
                    languages.source(),
                    languages.target(),
                    params,
                    request_id,
                )
                .await
            }
            PreparedEngineKind::Custom(params) => {
                super::super::custom::translate_async_with_client(
                    client,
                    &req.text,
                    languages.source(),
                    languages.target(),
                    params,
                )
                .await
            }
        };
        result.map(|text| Translated {
            text,
            cache_engine_id: req.job.engine().cache_engine_id(),
        })
    }

    async fn translate_local_engine(
        req: &TranslationRequest,
        process: LocalEngineConfig,
    ) -> Result<Translated, TranslationError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let _cancel_on_drop = CancelOnDrop(Arc::clone(&cancelled));
        let text = Arc::clone(&req.text);
        let job = req.job.clone();
        tokio::task::spawn_blocking(move || {
            let source_lines = text.split('\n').collect::<Vec<_>>();
            let lines = source_lines
                .iter()
                .map(|line| line.strip_suffix('\r').unwrap_or(line))
                .collect::<Vec<_>>();
            let translation = crate::translation::local_engine::shared(&process)
                .map_err(TranslationError::Engine)?
                .translate_lines(&lines, &cancelled)
                .map_err(|error| TranslationError::Engine(error.to_string()))?;
            let text = translation
                .lines
                .into_iter()
                .zip(source_lines)
                .map(|(translated, source)| {
                    translated.map_or_else(
                        || source.to_string(),
                        |text| {
                            let ending = if source.ends_with('\r') { "\r" } else { "" };
                            job.postprocess(text) + ending
                        },
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            Ok(Translated {
                text,
                cache_engine_id: translation
                    .identity
                    .map(|identity| job.engine().local_engine_cache_id(&identity)),
            })
        })
        .await
        .map_err(|error| TranslationError::Engine(format!("로컬 엔진 실행 오류: {error}")))?
    }
}

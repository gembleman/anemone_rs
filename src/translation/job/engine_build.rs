use crate::config::TranslationConfig;
use crate::translation::custom::CustomApiCallParams;
use crate::translation::server_engine::ServerEngineCallParams;
use crate::translation::{LocalEngineConfig, Language, TranslationEngine};

use super::{PreparedEngineKind, PreparedJob, TranslationConfigError};

impl PreparedJob {
    pub fn with_engine_languages(
        config: &TranslationConfig,
        engine: TranslationEngine,
        source: Language,
        target: Language,
    ) -> Result<Self, TranslationConfigError> {
        let kind =
            match engine {
                TranslationEngine::Google => PreparedEngineKind::Google,
                TranslationEngine::DeepL => {
                    let keys = config
                        .deepl_effective_keys()
                        .into_iter()
                        .filter(|key| !key.trim().is_empty())
                        .collect::<Vec<_>>();
                    if keys.is_empty() {
                        return Err(TranslationConfigError::MissingCredential("DeepL API 키"));
                    }
                    PreparedEngineKind::DeepL {
                        keys,
                        strategy: config.deepl_strategy(),
                    }
                }
                TranslationEngine::Papago => {
                    if config.papago_client_id.trim().is_empty()
                        || config.papago_client_secret.trim().is_empty()
                    {
                        return Err(TranslationConfigError::MissingCredential(
                            "Papago client_id/client_secret",
                        ));
                    }
                    PreparedEngineKind::Papago {
                        client_id: config.papago_client_id.clone(),
                        client_secret: config.papago_client_secret.clone(),
                    }
                }
                TranslationEngine::Llm => {
                    if config.llm.api_key.trim().is_empty() {
                        return Err(TranslationConfigError::MissingCredential("LLM API 키"));
                    }
                    PreparedEngineKind::Llm(config.llm.to_call_params().map_err(|error| {
                        TranslationConfigError::InvalidSetting(error.to_string())
                    })?)
                }
                TranslationEngine::ServerEngine => {
                    if config.server_engine_url.trim().is_empty()
                        || config.server_engine_api_key.trim().is_empty()
                    {
                        return Err(TranslationConfigError::MissingCredential(
                            "서버 엔진 URL/API 토큰",
                        ));
                    }
                    let params = ServerEngineCallParams {
                        base_url: config.server_engine_url.clone(),
                        api_token: config.server_engine_api_key.clone(),
                    };
                    params
                        .validate()
                        .map_err(TranslationConfigError::InvalidSetting)?;
                    PreparedEngineKind::ServerEngine(params)
                }
                TranslationEngine::Custom => {
                    let custom = config.active_custom_api().map_err(|error| {
                        TranslationConfigError::InvalidSetting(error.to_string())
                    })?;
                    let params = CustomApiCallParams::from_config(custom);
                    params
                        .validate()
                        .map_err(TranslationConfigError::InvalidSetting)?;
                    PreparedEngineKind::Custom(params)
                }
                TranslationEngine::LocalEngine => PreparedEngineKind::LocalEngine {
                    process: LocalEngineConfig::from_config(config),
                    postprocess_dictionary: config.postprocess_dictionary.clone(),
                    postprocess_matcher: super::super::postprocess::PostprocessMatcher::new(
                        &config.postprocess_dictionary,
                    ),
                },
            };

        Self::from_kind(kind, source, target)
    }
}

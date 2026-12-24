use crate::config::TranslationConfig;
use crate::translation::custom::CustomApiCallParams;
use crate::translation::{LocalEngineConfig, TranslationEngine};

use super::TranslationConfigError;

pub(super) fn config_fingerprint(
    config: &TranslationConfig,
) -> Result<u64, TranslationConfigError> {
    use std::hash::{Hash, Hasher};

    let engine = config
        .get_engine()
        .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
    let source = config
        .get_source_language()
        .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
    let target = config
        .get_target_language()
        .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
    let mut hasher = std::hash::DefaultHasher::new();
    (engine as u8).hash(&mut hasher);
    source.hash(&mut hasher);
    target.hash(&mut hasher);
    match engine {
        TranslationEngine::Google => {}
        TranslationEngine::DeepL => {
            config.deepl_effective_keys().hash(&mut hasher);
            (config.deepl_strategy() as u8).hash(&mut hasher);
        }
        TranslationEngine::Papago => {
            config.papago_client_id.hash(&mut hasher);
            config.papago_client_secret.hash(&mut hasher);
        }
        TranslationEngine::Llm => {
            let params = config
                .llm
                .to_call_params()
                .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
            params.hash_output_settings(&mut hasher);
            params.api_key.hash(&mut hasher);
        }
        TranslationEngine::ServerEngine => {
            config.server_engine_url.hash(&mut hasher);
            config.server_engine_api_key.hash(&mut hasher);
        }
        TranslationEngine::LocalEngine => {
            LocalEngineConfig::from_config(config).hash(&mut hasher);
            config.postprocess_dictionary.hash(&mut hasher);
        }
        TranslationEngine::Custom => {
            let custom = config
                .active_custom_api()
                .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
            let params = CustomApiCallParams::from_config(custom);
            params.hash_output_settings(&mut hasher);
            params.api_key.hash(&mut hasher);
            params.auth_header.hash(&mut hasher);
            params.auth_scheme.hash(&mut hasher);
        }
    }
    Ok(hasher.finish())
}

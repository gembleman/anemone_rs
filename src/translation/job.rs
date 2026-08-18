use std::sync::{Arc, Mutex, OnceLock};

use crate::config::{EzTransPostprocessEntry, TranslationConfig};
use crate::translation::custom::CustomApiCallParams;
use crate::translation::llm::LlmCallParams;
use crate::translation::{EzTransProcessConfig, Language, TranslationEngine, prepare_eztrans};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DeepLStrategy {
    #[default]
    Failover,
    RoundRobin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguagePair {
    source: Language,
    target: Language,
}

impl LanguagePair {
    pub const fn new(source: Language, target: Language) -> Self {
        Self { source, target }
    }

    pub const fn source(self) -> Language {
        self.source
    }

    pub const fn target(self) -> Language {
        self.target
    }
}

pub(crate) enum PreparedEngineKind {
    EzTrans {
        process: EzTransProcessConfig,
        postprocess_dictionary: Vec<EzTransPostprocessEntry>,
        postprocess_matcher: Option<super::postprocess::EzTransPostprocessMatcher>,
    },
    Google,
    DeepL {
        keys: Vec<String>,
        strategy: DeepLStrategy,
    },
    Papago {
        client_id: String,
        client_secret: String,
    },
    Llm(LlmCallParams),
    Custom(CustomApiCallParams),
}

impl PreparedEngineKind {
    fn engine(&self) -> TranslationEngine {
        match self {
            Self::EzTrans { .. } => TranslationEngine::EzTrans,
            Self::Google => TranslationEngine::Google,
            Self::DeepL { .. } => TranslationEngine::DeepL,
            Self::Papago { .. } => TranslationEngine::Papago,
            Self::Llm(_) => TranslationEngine::Llm,
            Self::Custom(_) => TranslationEngine::Custom,
        }
    }
}

#[derive(Clone)]
pub struct PreparedEngine {
    kind: Arc<PreparedEngineKind>,
    cache_engine_id: OnceLock<String>,
}

impl PreparedEngine {
    fn new(kind: PreparedEngineKind) -> Self {
        Self {
            kind: Arc::new(kind),
            cache_engine_id: OnceLock::new(),
        }
    }

    pub fn engine(&self) -> TranslationEngine {
        self.kind.engine()
    }

    pub fn display_name(&self) -> &'static str {
        self.engine().to_str()
    }

    pub fn max_input_chars(&self) -> usize {
        self.engine().max_input_chars()
    }

    pub fn is_blocking(&self) -> bool {
        matches!(self.kind.as_ref(), PreparedEngineKind::EzTrans { .. })
    }

    pub fn supports_batch(&self) -> bool {
        matches!(self.kind.as_ref(), PreparedEngineKind::EzTrans { .. })
    }

    pub(crate) fn kind(&self) -> &PreparedEngineKind {
        self.kind.as_ref()
    }

    pub(crate) fn eztrans_process(&self) -> Option<&EzTransProcessConfig> {
        match self.kind.as_ref() {
            PreparedEngineKind::EzTrans { process, .. } => Some(process),
            _ => None,
        }
    }

    pub fn cache_engine_id(&self) -> String {
        self.cache_engine_id
            .get_or_init(|| Self::compute_cache_engine_id(&self.kind))
            .clone()
    }

    fn compute_cache_engine_id(kind: &PreparedEngineKind) -> String {
        match kind {
            PreparedEngineKind::Llm(params) => format!("llm:{}", params.model),
            PreparedEngineKind::EzTrans {
                postprocess_dictionary,
                ..
            } if !postprocess_dictionary.is_empty() => {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                postprocess_dictionary.hash(&mut hasher);
                format!("eztrans:{:016x}", hasher.finish())
            }
            _ => kind.engine().to_str().to_string(),
        }
    }
}

impl std::fmt::Debug for PreparedEngine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreparedEngine")
            .field("engine", &self.engine())
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct PreparedJob {
    engine: PreparedEngine,
    languages: LanguagePair,
}

impl PreparedJob {
    pub fn google(source: Language, target: Language) -> Result<Self, TranslationConfigError> {
        Self::from_kind(PreparedEngineKind::Google, source, target)
    }

    pub fn eztrans(
        dictionary_path: String,
        ehnd_path: String,
        process_count: usize,
        source: Language,
        target: Language,
    ) -> Result<Self, TranslationConfigError> {
        if dictionary_path.trim().is_empty() || ehnd_path.trim().is_empty() {
            return Err(TranslationConfigError::MissingEzTransPath);
        }
        Self::from_kind(
            PreparedEngineKind::EzTrans {
                process: EzTransProcessConfig {
                    dictionary_path,
                    ehnd_path,
                    process_count: crate::config::limits::eztrans_process_count_usize(
                        process_count,
                    ),
                },
                postprocess_dictionary: Vec::new(),
                postprocess_matcher: None,
            },
            source,
            target,
        )
    }

    pub fn from_config(config: &TranslationConfig) -> Result<Self, TranslationConfigError> {
        let engine = config
            .get_engine()
            .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
        let source = config
            .get_source_language()
            .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
        let target = config
            .get_target_language()
            .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
        Self::with_engine_languages(config, engine, source, target)
    }

    pub fn from_config_cached(
        config: &TranslationConfig,
    ) -> Result<Arc<PreparedJob>, TranslationConfigError> {
        let fingerprint = config_fingerprint(config)?;
        let mut cache = PREPARED_JOB_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((_, job)) = cache.iter().find(|(key, _)| *key == fingerprint) {
            return Ok(job.clone());
        }
        let job = Arc::new(Self::from_config(config)?);
        cache.insert(0, (fingerprint, job.clone()));
        cache.truncate(PREPARED_JOB_CACHE_MAX);
        Ok(job)
    }

    pub fn with_engine_languages(
        config: &TranslationConfig,
        engine: TranslationEngine,
        source: Language,
        target: Language,
    ) -> Result<Self, TranslationConfigError> {
        let kind =
            match engine {
                TranslationEngine::EzTrans => {
                    if config.eztrans_dictionary_path.trim().is_empty()
                        || config.eztrans_ehnd_path.trim().is_empty()
                    {
                        return Err(TranslationConfigError::MissingEzTransPath);
                    }
                    PreparedEngineKind::EzTrans {
                        process: EzTransProcessConfig {
                            dictionary_path: resolve_configured_eztrans_path(
                                &config.eztrans_dictionary_path,
                            ),
                            ehnd_path: resolve_configured_eztrans_path(&config.eztrans_ehnd_path),
                            process_count: crate::config::limits::eztrans_process_count(
                                config.eztrans_process_count,
                            ) as usize,
                        },
                        postprocess_dictionary: config.eztrans_postprocess_dictionary.clone(),
                        postprocess_matcher: super::postprocess::EzTransPostprocessMatcher::new(
                            &config.eztrans_postprocess_dictionary,
                        ),
                    }
                }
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
                TranslationEngine::Custom => {
                    let custom = config.active_custom_api().map_err(|error| {
                        TranslationConfigError::InvalidSetting(error.to_string())
                    })?;
                    let params = CustomApiCallParams {
                        url: custom.url.clone(),
                        api_key: custom.api_key.clone(),
                        auth_header: custom.auth_header.clone(),
                        auth_scheme: custom.auth_scheme.clone(),
                        headers: custom.headers.clone(),
                        request_template: custom.request_template.clone(),
                        response_path: custom.response_path.clone(),
                    };
                    params
                        .validate()
                        .map_err(TranslationConfigError::InvalidSetting)?;
                    PreparedEngineKind::Custom(params)
                }
            };

        Self::from_kind(kind, source, target)
    }

    fn from_kind(
        kind: PreparedEngineKind,
        source: Language,
        target: Language,
    ) -> Result<Self, TranslationConfigError> {
        let engine = kind.engine();
        if !engine.supports_pair(source, target) {
            return Err(TranslationConfigError::UnsupportedLanguagePair {
                engine: engine.to_str(),
            });
        }
        Ok(Self {
            engine: PreparedEngine::new(kind),
            languages: LanguagePair::new(source, target),
        })
    }

    pub fn prepare(&self) -> Result<(), TranslationPrepareError> {
        let Some(config) = self.engine.eztrans_process() else {
            return Ok(());
        };
        prepare_eztrans(&config.dictionary_path, &config.ehnd_path)
            .map_err(TranslationPrepareError::EzTransInitialization)
    }

    pub fn engine(&self) -> &PreparedEngine {
        &self.engine
    }

    pub fn languages(&self) -> LanguagePair {
        self.languages
    }

    pub(crate) fn cache_key(&self, original: &str) -> super::CacheKey {
        super::CacheKey {
            engine_id: self.engine.cache_engine_id(),
            source_lang: crate::translation::lang_utils::to_code(self.languages.source()),
            target_lang: crate::translation::lang_utils::to_code(self.languages.target()),
            original: original.to_string(),
        }
    }

    pub(crate) fn postprocess(&self, translated: String) -> String {
        match self.engine.kind() {
            PreparedEngineKind::EzTrans {
                postprocess_matcher: Some(matcher),
                ..
            } => matcher.apply(translated),
            _ => translated,
        }
    }
}

static PREPARED_JOB_CACHE: Mutex<Vec<(u64, Arc<PreparedJob>)>> = Mutex::new(Vec::new());
const PREPARED_JOB_CACHE_MAX: usize = 4;

fn config_fingerprint(config: &TranslationConfig) -> Result<u64, TranslationConfigError> {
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
        TranslationEngine::EzTrans => {
            config.eztrans_dictionary_path.hash(&mut hasher);
            config.eztrans_ehnd_path.hash(&mut hasher);
            config.eztrans_process_count.hash(&mut hasher);
            config.eztrans_postprocess_dictionary.hash(&mut hasher);
        }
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
            (params.provider as u8).hash(&mut hasher);
            params.model.hash(&mut hasher);
            params.api_key.hash(&mut hasher);
            params.base_url.hash(&mut hasher);
            params.system_prompt.hash(&mut hasher);
            params.temperature.to_bits().hash(&mut hasher);
            params.top_p.to_bits().hash(&mut hasher);
            params.frequency_penalty.to_bits().hash(&mut hasher);
            params.presence_penalty.to_bits().hash(&mut hasher);
            params.max_tokens.hash(&mut hasher);
            params
                .reasoning_effort
                .map(|effort| effort as u8)
                .hash(&mut hasher);
            for entry in &params.glossary {
                entry.source.hash(&mut hasher);
                entry.target.hash(&mut hasher);
            }
        }
        TranslationEngine::Custom => {
            let custom = config
                .active_custom_api()
                .map_err(|error| TranslationConfigError::InvalidSetting(error.to_string()))?;
            custom.name.hash(&mut hasher);
            custom.url.hash(&mut hasher);
            custom.api_key.hash(&mut hasher);
            custom.auth_header.hash(&mut hasher);
            custom.auth_scheme.hash(&mut hasher);
            custom.headers.hash(&mut hasher);
            custom.request_template.hash(&mut hasher);
            custom.response_path.hash(&mut hasher);
        }
    }
    Ok(hasher.finish())
}

pub fn resolve_configured_eztrans_path(configured: &str) -> String {
    let path = std::path::Path::new(configured);
    if path.is_absolute() {
        return configured.to_string();
    }
    crate::runtime::data_dir()
        .join(path)
        .to_string_lossy()
        .into_owned()
}

impl std::fmt::Debug for PreparedJob {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PreparedJob")
            .field("engine", &self.engine)
            .field("languages", &self.languages)
            .finish()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TranslationConfigError {
    #[error("{0}가 설정되지 않았습니다.")]
    MissingCredential(&'static str),
    #[error("EzTrans 평면 사전/Ehnd 경로가 설정되지 않았습니다.")]
    MissingEzTransPath,
    #[error("{engine} 엔진은 선택한 언어 조합을 지원하지 않습니다.")]
    UnsupportedLanguagePair { engine: &'static str },
    #[error("잘못된 번역 설정: {0}")]
    InvalidSetting(String),
}

#[derive(Debug, thiserror::Error)]
pub enum TranslationPrepareError {
    #[error("EzTrans 초기화 실패: {0}")]
    EzTransInitialization(String),
}

#[cfg(test)]
#[path = "../../tests/unit/translation/job.rs"]
mod tests;

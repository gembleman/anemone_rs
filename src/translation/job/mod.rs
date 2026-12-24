mod engine_build;
mod fingerprint;

use std::sync::{Arc, Mutex, OnceLock};

use crate::config::{PostprocessEntry, TranslationConfig};
use crate::sync_util::lock_or_recover;
use crate::translation::custom::CustomApiCallParams;
use crate::translation::server_engine::ServerEngineCallParams;
use crate::translation::llm::LlmCallParams;
use crate::translation::{LocalEngineConfig, Language, TranslationEngine};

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
    ServerEngine(ServerEngineCallParams),
    Custom(CustomApiCallParams),
    LocalEngine {
        process: LocalEngineConfig,
        postprocess_dictionary: Vec<PostprocessEntry>,
        postprocess_matcher: Option<super::postprocess::PostprocessMatcher>,
    },
}

impl PreparedEngineKind {
    fn engine(&self) -> TranslationEngine {
        match self {
            Self::Google => TranslationEngine::Google,
            Self::DeepL { .. } => TranslationEngine::DeepL,
            Self::Papago { .. } => TranslationEngine::Papago,
            Self::Llm(_) => TranslationEngine::Llm,
            Self::ServerEngine(_) => TranslationEngine::ServerEngine,
            Self::Custom(_) => TranslationEngine::Custom,
            Self::LocalEngine { .. } => TranslationEngine::LocalEngine,
        }
    }
}

#[derive(Clone)]
pub struct PreparedEngine {
    kind: Arc<PreparedEngineKind>,
    cache_id_memo: OnceLock<String>,
}

impl PreparedEngine {
    fn new(kind: PreparedEngineKind) -> Self {
        Self {
            kind: Arc::new(kind),
            cache_id_memo: OnceLock::new(),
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
        matches!(self.kind.as_ref(), PreparedEngineKind::LocalEngine { .. })
    }

    pub(crate) fn local_engine(&self) -> Option<&LocalEngineConfig> {
        match self.kind.as_ref() {
            PreparedEngineKind::LocalEngine { process, .. } => Some(process),
            _ => None,
        }
    }

    pub(crate) fn kind(&self) -> &PreparedEngineKind {
        self.kind.as_ref()
    }

    pub fn cache_engine_id(&self) -> Option<String> {
        match self.kind.as_ref() {
            PreparedEngineKind::LocalEngine { process, .. } => {
                super::local_engine::recorded_identity(process)
                    .map(|identity| self.local_engine_cache_id(&identity))
            }
            kind => Some(
                self.cache_id_memo
                    .get_or_init(|| match kind {
                        PreparedEngineKind::Llm(params) => format!(
                            "llm:{}:{:016x}",
                            params.model,
                            output_settings_hash(|state| params.hash_output_settings(state))
                        ),
                        PreparedEngineKind::Custom(params) => format!(
                            "{}:{:016x}",
                            kind.engine().to_str(),
                            output_settings_hash(|state| params.hash_output_settings(state))
                        ),
                        PreparedEngineKind::ServerEngine(params) => {
                            format!("server_engine:{}", params.base_url)
                        }
                        kind => kind.engine().to_str().to_string(),
                    })
                    .clone(),
            ),
        }
    }

    pub(crate) fn local_engine_cache_id(&self, identity: &str) -> String {
        let dictionary = self.cache_id_memo.get_or_init(|| match self.kind.as_ref() {
            PreparedEngineKind::LocalEngine {
                postprocess_dictionary,
                ..
            } if !postprocess_dictionary.is_empty() => {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                postprocess_dictionary.hash(&mut hasher);
                format!(":{:016x}", hasher.finish())
            }
            _ => String::new(),
        });
        format!("local_engine:{identity}{dictionary}")
    }
}

fn output_settings_hash(write: impl FnOnce(&mut std::hash::DefaultHasher)) -> u64 {
    use std::hash::Hasher;

    let mut hasher = std::hash::DefaultHasher::new();
    write(&mut hasher);
    hasher.finish()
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
    #[cfg(any(test, feature = "benchmark"))]
    pub fn google(source: Language, target: Language) -> Result<Self, TranslationConfigError> {
        Self::from_kind(PreparedEngineKind::Google, source, target)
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
        let fingerprint = fingerprint::config_fingerprint(config)?;
        let mut cache = lock_or_recover(&PREPARED_JOB_CACHE);
        if let Some((_, job)) = cache.iter().find(|(key, _)| *key == fingerprint) {
            return Ok(job.clone());
        }
        let job = Arc::new(Self::from_config(config)?);
        cache.insert(0, (fingerprint, job.clone()));
        cache.truncate(PREPARED_JOB_CACHE_MAX);
        Ok(job)
    }

    pub(super) fn from_kind(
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

    pub fn prepare(&self) {
        if let Some(config) = self.engine.local_engine() {
            super::local_engine::start_in_background(config);
        }
    }

    pub fn engine(&self) -> &PreparedEngine {
        &self.engine
    }

    pub fn languages(&self) -> LanguagePair {
        self.languages
    }

    pub(crate) fn cache_key(&self, engine_id: String, original: &str) -> super::CacheKey {
        super::CacheKey {
            engine_id,
            source_lang: crate::translation::lang_utils::to_code(self.languages.source()),
            target_lang: crate::translation::lang_utils::to_code(self.languages.target()),
            original: original.to_string(),
        }
    }

    pub(crate) fn postprocess(&self, translated: String) -> String {
        match self.engine.kind() {
            PreparedEngineKind::LocalEngine {
                postprocess_matcher: Some(matcher),
                ..
            } => matcher.apply(translated),
            _ => translated,
        }
    }
}

static PREPARED_JOB_CACHE: Mutex<Vec<(u64, Arc<PreparedJob>)>> = Mutex::new(Vec::new());
const PREPARED_JOB_CACHE_MAX: usize = 4;

pub fn resolve_configured_path(configured: &str) -> String {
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
    #[error("{engine} 엔진은 선택한 언어 조합을 지원하지 않습니다.")]
    UnsupportedLanguagePair { engine: &'static str },
    #[error("잘못된 번역 설정: {0}")]
    InvalidSetting(String),
}

#[cfg(test)]
#[path = "../../../tests/unit/translation/job.rs"]
mod tests;

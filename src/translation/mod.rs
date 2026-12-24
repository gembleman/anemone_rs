mod batch;
mod cache_key;
pub(crate) mod custom;
pub(crate) mod deepl;
mod error;
pub(crate) mod google;
pub(crate) mod http_common;
#[cfg_attr(not(server_private), path = "local_engine_stub.rs")]
pub(crate) mod local_engine;
mod local_engine_config;
#[cfg_attr(not(server_private), path = "server_engine_stub.rs")]
pub(crate) mod server_engine;
mod job;
mod language;
pub(crate) mod llm;
pub(crate) mod manual;
pub(crate) mod papago_api;
mod postprocess;
#[cfg(server_private)]
pub(crate) mod server_signup;
#[cfg_attr(not(server_private), path = "server_usage_stub.rs")]
pub(crate) mod server_usage;
#[cfg(feature = "benchmark")]
pub use postprocess::{
    PostprocessMatcher as BenchmarkPostprocessMatcher, benchmark_apply_postprocess_dictionary,
};
mod service;
pub(crate) mod settings;
#[cfg_attr(not(server_private), path = "tls_pin_stub.rs")]
mod tls_pin;
pub(crate) mod worker;

#[cfg(feature = "benchmark")]
pub use batch::BatchError as BenchmarkBatchError;
#[cfg(feature = "benchmark")]
pub use batch::BatchTranslator as BenchmarkBatchTranslator;
pub(crate) use batch::{BatchError, BatchTranslator};
pub(crate) use cache_key::CacheKey;
#[cfg(feature = "benchmark")]
pub use cache_key::CacheKey as BenchmarkCacheKey;
pub(crate) use deepl::DeepLApiTier;
pub use error::{TranslationError, TranslationResult};
pub(crate) use local_engine_config::LocalEngineConfig;
pub(crate) use job::{DeepLStrategy, PreparedEngineKind};
pub use job::{PreparedJob, resolve_configured_path};
pub use language::{EnumParseError, Language, TranslationEngine, lang_utils};
pub use llm::LlmProvider;
pub use service::TranslationService;

pub static GOOGLE_SUPPORTED_LANGUAGES: &[Language] = language::GOOGLE_SUPPORTED_LANGUAGES;
pub static DEEPL_SUPPORTED_LANGUAGES: &[Language] = language::DEEPL_SUPPORTED_LANGUAGES;
pub static PAPAGO_SUPPORTED_LANGUAGES: &[Language] = language::PAPAGO_SUPPORTED_LANGUAGES;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LocalEngineConfig {
    pub folder: String,
    pub threads: usize,
}

impl LocalEngineConfig {
    pub(crate) fn from_config(config: &crate::config::TranslationConfig) -> Self {
        Self {
            folder: super::resolve_configured_path(&config.local_engine_path),
            threads: crate::config::limits::local_engine_threads(config.local_engine_threads)
                as usize,
        }
    }
}

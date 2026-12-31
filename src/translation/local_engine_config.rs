#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LocalEngineConfig {
    pub folder: String,
}

impl LocalEngineConfig {
    pub(crate) fn from_config(config: &crate::config::TranslationConfig) -> Self {
        Self {
            folder: super::resolve_configured_path(&config.local_engine_path),
        }
    }
}

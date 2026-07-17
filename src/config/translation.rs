use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::LlmConfig;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TranslationConfig {
    #[serde(default = "default_engine")]
    pub engine: String,
    #[serde(default = "default_source_lang")]
    pub source_lang: String,
    #[serde(default = "default_target_lang")]
    pub target_lang: String,
    #[serde(default)]
    pub eztrans_dll_path: String,
    #[serde(default)]
    pub eztrans_dat_path: String,
    #[serde(default)]
    pub deepl_api_key: String,
    #[serde(default)]
    pub deepl_keys: Vec<String>,
    #[serde(default = "default_deepl_strategy")]
    pub deepl_strategy: String,
    #[serde(default)]
    pub papago_client_id: String,
    #[serde(default)]
    pub papago_client_secret: String,
    #[serde(default)]
    pub llm: LlmConfig,
}

fn default_engine() -> String {
    "eztrans".to_string()
}

fn default_source_lang() -> String {
    "ja".to_string()
}

fn default_target_lang() -> String {
    "ko".to_string()
}

fn default_deepl_strategy() -> String {
    "failover".to_string()
}

impl TranslationConfig {
    pub fn get_engine(&self) -> crate::translation::TranslationEngine {
        crate::translation::TranslationEngine::from_str(&self.engine)
    }

    pub fn get_source_language(&self) -> isolang::Language {
        crate::translation::lang_utils::from_code(&self.source_lang)
            .unwrap_or(isolang::Language::Jpn)
    }

    pub fn get_target_language(&self) -> isolang::Language {
        crate::translation::lang_utils::from_code(&self.target_lang)
            .unwrap_or(isolang::Language::Kor)
    }

    pub fn set_engine(&mut self, engine: crate::translation::TranslationEngine) {
        self.engine = engine.to_str().to_string();
    }

    pub fn set_source_language(&mut self, lang: isolang::Language) {
        self.source_lang = crate::translation::lang_utils::to_code(lang).to_string();
    }

    pub fn set_target_language(&mut self, lang: isolang::Language) {
        self.target_lang = crate::translation::lang_utils::to_code(lang).to_string();
    }

    pub fn engine_as_u8(&self) -> u8 {
        match self.engine.to_lowercase().as_str() {
            "eztrans" => 0,
            "google" => 1,
            "deepl" => 2,
            "papago" => 3,
            "llm" => 4,
            _ => 0,
        }
    }

    pub fn source_lang_index(&self, engine: crate::translation::TranslationEngine) -> usize {
        let lang = self.get_source_language();
        let supported = engine.supported_source_languages();
        supported.iter().position(|&l| l == lang).unwrap_or(0)
    }

    pub fn target_lang_index(&self, engine: crate::translation::TranslationEngine) -> usize {
        let lang = self.get_target_language();
        let supported = engine.supported_target_languages();
        supported.iter().position(|&l| l == lang).unwrap_or(0)
    }

    pub fn set_source_lang_by_index(
        &mut self,
        index: usize,
        engine: crate::translation::TranslationEngine,
    ) {
        let supported = engine.supported_source_languages();
        if let Some(&lang) = supported.get(index) {
            self.set_source_language(lang);
        }
    }

    pub fn set_target_lang_by_index(
        &mut self,
        index: usize,
        engine: crate::translation::TranslationEngine,
    ) {
        let supported = engine.supported_target_languages();
        if let Some(&lang) = supported.get(index) {
            self.set_target_language(lang);
        }
    }

    pub fn deepl_strategy(&self) -> crate::translation::worker::DeepLStrategy {
        use crate::translation::worker::DeepLStrategy;
        match self.deepl_strategy.to_lowercase().as_str() {
            "round-robin" | "roundrobin" | "rr" => DeepLStrategy::RoundRobin,
            _ => DeepLStrategy::Failover,
        }
    }

    pub fn deepl_effective_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = if !self.deepl_keys.is_empty() {
            self.deepl_keys
                .iter()
                .filter(|k| !k.is_empty())
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if keys.is_empty() && !self.deepl_api_key.is_empty() {
            keys.push(self.deepl_api_key.clone());
        }
        keys
    }
}

fn default_eztrans_subpath(sub: &str) -> String {
    let rel = PathBuf::from("eztrans_dll").join(sub);
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        return exe_dir.join(&rel).to_string_lossy().into_owned();
    }
    rel.to_string_lossy().into_owned()
}

impl Default for TranslationConfig {
    fn default() -> Self {
        Self {
            engine: "eztrans".to_string(),
            source_lang: "ja".to_string(),
            target_lang: "ko".to_string(),
            eztrans_dll_path: default_eztrans_subpath("J2KEngine.dll"),
            eztrans_dat_path: default_eztrans_subpath("Dat"),
            deepl_api_key: String::new(),
            deepl_keys: Vec::new(),
            deepl_strategy: default_deepl_strategy(),
            papago_client_id: String::new(),
            papago_client_secret: String::new(),
            llm: LlmConfig::default(),
        }
    }
}

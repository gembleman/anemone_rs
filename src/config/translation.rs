use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{CustomApiConfig, LlmConfig};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TranslationConfig {
    #[serde(default = "default_engine", deserialize_with = "deserialize_engine")]
    pub engine: String,
    #[serde(
        default = "default_source_lang",
        deserialize_with = "deserialize_language"
    )]
    pub source_lang: String,
    #[serde(
        default = "default_target_lang",
        deserialize_with = "deserialize_language"
    )]
    pub target_lang: String,
    #[serde(default)]
    pub eztrans_dll_path: String,
    #[serde(default)]
    pub eztrans_dat_path: String,
    #[serde(default = "default_eztrans_process_count")]
    pub eztrans_process_count: u32,
    #[serde(default)]
    pub deepl_api_key: String,
    #[serde(default)]
    pub deepl_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deepl_key_tiers: Vec<String>,
    #[serde(default = "default_deepl_strategy")]
    pub deepl_strategy: String,
    #[serde(default)]
    pub papago_client_id: String,
    #[serde(default)]
    pub papago_client_secret: String,
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default, skip_serializing_if = "CustomApiConfig::is_default")]
    pub custom: CustomApiConfig,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_api: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_apis: Vec<CustomApiConfig>,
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

fn default_eztrans_process_count() -> u32 {
    2
}

impl TranslationConfig {
    pub fn get_engine(
        &self,
    ) -> Result<crate::translation::TranslationEngine, crate::translation::EnumParseError> {
        self.engine.parse()
    }

    pub fn get_source_language(&self) -> Result<crate::translation::Language, InvalidLanguageCode> {
        crate::translation::lang_utils::from_code(&self.source_lang)
            .ok_or_else(|| InvalidLanguageCode(self.source_lang.clone()))
    }

    pub fn get_target_language(&self) -> Result<crate::translation::Language, InvalidLanguageCode> {
        crate::translation::lang_utils::from_code(&self.target_lang)
            .ok_or_else(|| InvalidLanguageCode(self.target_lang.clone()))
    }

    pub fn set_engine(&mut self, engine: crate::translation::TranslationEngine) {
        self.engine = engine.to_str().to_string();
    }

    pub fn active_custom_api(&self) -> Result<&CustomApiConfig, CustomApiSelectionError> {
        if self.custom_apis.is_empty() {
            return Ok(&self.custom);
        }

        self.validate_custom_api_names()?;
        if self.custom_api.is_empty() {
            return Ok(&self.custom_apis[0]);
        }
        self.custom_apis
            .iter()
            .find(|api| api.name == self.custom_api)
            .ok_or_else(|| CustomApiSelectionError::NotFound(self.custom_api.clone()))
    }

    pub fn active_custom_api_mut(
        &mut self,
    ) -> Result<&mut CustomApiConfig, CustomApiSelectionError> {
        if self.custom_apis.is_empty() {
            return Ok(&mut self.custom);
        }

        self.validate_custom_api_names()?;
        let index = if self.custom_api.is_empty() {
            0
        } else {
            self.custom_apis
                .iter()
                .position(|api| api.name == self.custom_api)
                .ok_or_else(|| CustomApiSelectionError::NotFound(self.custom_api.clone()))?
        };
        Ok(&mut self.custom_apis[index])
    }

    pub fn active_custom_api_index(&self) -> Result<usize, CustomApiSelectionError> {
        if self.custom_apis.is_empty() {
            return Ok(0);
        }
        self.validate_custom_api_names()?;
        if self.custom_api.is_empty() {
            return Ok(0);
        }
        self.custom_apis
            .iter()
            .position(|api| api.name == self.custom_api)
            .ok_or_else(|| CustomApiSelectionError::NotFound(self.custom_api.clone()))
    }

    pub fn select_custom_api(&mut self, name: &str) -> Result<bool, CustomApiSelectionError> {
        if self.custom_apis.is_empty() {
            if name == self.custom.name {
                return Ok(false);
            }
            return Err(CustomApiSelectionError::NotFound(name.to_string()));
        }
        self.validate_custom_api_names()?;
        if !self.custom_apis.iter().any(|api| api.name == name) {
            return Err(CustomApiSelectionError::NotFound(name.to_string()));
        }
        if self.custom_api == name {
            return Ok(false);
        }
        self.custom_api = name.to_string();
        Ok(true)
    }

    fn validate_custom_api_names(&self) -> Result<(), CustomApiSelectionError> {
        let mut names = std::collections::HashSet::new();
        for api in &self.custom_apis {
            if api.name.trim().is_empty() {
                return Err(CustomApiSelectionError::EmptyName);
            }
            if !names.insert(api.name.as_str()) {
                return Err(CustomApiSelectionError::DuplicateName(api.name.clone()));
            }
        }
        Ok(())
    }

    pub(crate) fn migrate_legacy_custom_api(&mut self) {
        if self.custom_apis.is_empty() && !self.custom.is_default() {
            let legacy = std::mem::take(&mut self.custom);
            self.custom_api = legacy.name.clone();
            self.custom_apis.push(legacy);
        } else if !self.custom_apis.is_empty() {
            self.custom = CustomApiConfig::default();
            if self.custom_api.is_empty() {
                self.custom_api = self.custom_apis[0].name.clone();
            }
        }
    }

    pub fn set_source_language(&mut self, lang: crate::translation::Language) {
        self.source_lang = crate::translation::lang_utils::to_code(lang).to_string();
    }

    pub fn set_target_language(&mut self, lang: crate::translation::Language) {
        self.target_lang = crate::translation::lang_utils::to_code(lang).to_string();
    }

    pub fn engine_as_u8(&self) -> Result<u8, crate::translation::EnumParseError> {
        self.get_engine().map(|engine| engine as u8)
    }

    pub fn source_lang_index(
        &self,
        engine: crate::translation::TranslationEngine,
    ) -> Result<usize, String> {
        let lang = self
            .get_source_language()
            .map_err(|error| error.to_string())?;
        let supported = engine.supported_source_languages();
        supported.iter().position(|&l| l == lang).ok_or_else(|| {
            format!(
                "{} 엔진이 소스 언어 {}를 지원하지 않습니다",
                engine.to_str(),
                self.source_lang
            )
        })
    }

    pub(crate) fn deepl_strategy(&self) -> crate::translation::DeepLStrategy {
        use crate::translation::DeepLStrategy;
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

    pub(crate) fn deepl_key_tier(&self, index: usize) -> crate::translation::DeepLApiTier {
        self.deepl_key_tiers
            .get(index)
            .and_then(|tier| crate::translation::DeepLApiTier::from_config_value(tier))
            .unwrap_or_else(|| {
                crate::translation::DeepLApiTier::from_api_key(&self.deepl_keys[index])
            })
    }

    pub(crate) fn deepl_effective_keys_with_tiers(
        &self,
    ) -> Vec<(String, crate::translation::DeepLApiTier)> {
        let keys = self
            .deepl_keys
            .iter()
            .enumerate()
            .filter(|(_, key)| !key.is_empty())
            .map(|(index, key)| (key.clone(), self.deepl_key_tier(index)))
            .collect::<Vec<_>>();
        if !keys.is_empty() {
            return keys;
        }

        let key = self.deepl_api_key.clone();
        if key.is_empty() {
            Vec::new()
        } else {
            let tier = crate::translation::DeepLApiTier::from_api_key(&key);
            vec![(key, tier)]
        }
    }

    pub(crate) fn push_deepl_key(&mut self, key: String, tier: crate::translation::DeepLApiTier) {
        self.normalize_deepl_key_tiers();
        self.deepl_keys.push(key);
        self.deepl_key_tiers.push(tier.config_value().to_string());
    }

    pub(crate) fn remove_deepl_key(&mut self, index: usize) {
        self.normalize_deepl_key_tiers();
        self.deepl_keys.remove(index);
        self.deepl_key_tiers.remove(index);
    }

    fn normalize_deepl_key_tiers(&mut self) {
        self.deepl_key_tiers.truncate(self.deepl_keys.len());
        for index in self.deepl_key_tiers.len()..self.deepl_keys.len() {
            let tier = crate::translation::DeepLApiTier::from_api_key(&self.deepl_keys[index]);
            self.deepl_key_tiers.push(tier.config_value().to_string());
        }
        for index in 0..self.deepl_key_tiers.len() {
            let tier = self.deepl_key_tier(index);
            self.deepl_key_tiers[index] = tier.config_value().to_string();
        }
    }
}

fn deserialize_engine<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let value = String::deserialize(deserializer)?;
    value
        .parse::<crate::translation::TranslationEngine>()
        .map_err(D::Error::custom)?;
    Ok(value)
}

fn deserialize_language<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let value = String::deserialize(deserializer)?;
    crate::translation::lang_utils::from_code(&value)
        .ok_or_else(|| D::Error::custom(format!("알 수 없는 번역 언어 코드: {value}")))?;
    Ok(value)
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("알 수 없는 번역 언어 코드: {0}")]
pub struct InvalidLanguageCode(pub String);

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
            eztrans_process_count: default_eztrans_process_count(),
            deepl_api_key: String::new(),
            deepl_keys: Vec::new(),
            deepl_key_tiers: Vec::new(),
            deepl_strategy: default_deepl_strategy(),
            papago_client_id: String::new(),
            papago_client_secret: String::new(),
            llm: LlmConfig::default(),
            custom: CustomApiConfig::default(),
            custom_api: String::new(),
            custom_apis: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CustomApiSelectionError {
    #[error("Custom API 이름은 비워 둘 수 없습니다.")]
    EmptyName,
    #[error("Custom API 이름이 중복되었습니다: {0}")]
    DuplicateName(String),
    #[error("선택한 Custom API를 찾을 수 없습니다: {0}")]
    NotFound(String),
}

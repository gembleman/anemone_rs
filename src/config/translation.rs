use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{CustomApiConfig, LlmConfig};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EzTransPostprocessEntry {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub target: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationRoute {
    Manual,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslationRouteConfig {
    #[serde(deserialize_with = "deserialize_engine")]
    pub engine: String,
    #[serde(deserialize_with = "deserialize_language")]
    pub source_lang: String,
    #[serde(deserialize_with = "deserialize_language")]
    pub target_lang: String,
    pub custom_api: String,
}

impl Default for TranslationRouteConfig {
    fn default() -> Self {
        Self {
            engine: default_engine(),
            source_lang: default_source_lang(),
            target_lang: default_target_lang(),
            custom_api: String::new(),
        }
    }
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual: Option<TranslationRouteConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<TranslationRouteConfig>,
    #[serde(default, alias = "eztrans_dll_path")]
    pub eztrans_dictionary_path: String,
    #[serde(default)]
    pub eztrans_ehnd_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) eztrans_dat_path: Option<String>,
    #[serde(default = "default_eztrans_process_count")]
    pub eztrans_process_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub eztrans_postprocess_dictionary: Vec<EzTransPostprocessEntry>,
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
    #[serde(default = "default_mys_translater_url")]
    pub mys_translater_url: String,
    #[serde(
        default,
        deserialize_with = "deserialize_secret",
        serialize_with = "serialize_secret"
    )]
    pub mys_translater_api_key: String,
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

fn default_mys_translater_url() -> String {
    crate::translation::mys_translater::default_base_url().to_string()
}

fn default_eztrans_process_count() -> u32 {
    2
}

fn dat_to_sibling_ehnd(dat_path: &str) -> String {
    let path = std::path::Path::new(dat_path);
    if path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("Dat"))
    {
        return path
            .parent()
            .map_or_else(|| PathBuf::from("Ehnd"), |parent| parent.join("Ehnd"))
            .to_string_lossy()
            .into_owned();
    }
    dat_path.to_string()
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

    pub fn activate_route(&mut self, route: TranslationRoute) {
        let selection = match route {
            TranslationRoute::Manual => self.manual.clone(),
            TranslationRoute::File => self.file.clone(),
        };
        let Some(selection) = selection else {
            return;
        };
        self.engine = selection.engine;
        self.source_lang = selection.source_lang;
        self.target_lang = selection.target_lang;
        self.custom_api = selection.custom_api;
        if !self.custom_apis.is_empty() && self.active_custom_api_index().is_err() {
            self.custom_api = self.custom_apis[0].name.clone();
        }
    }

    pub fn store_active_route(&mut self, route: TranslationRoute) -> TranslationRouteConfig {
        let selection = TranslationRouteConfig {
            engine: self.engine.clone(),
            source_lang: self.source_lang.clone(),
            target_lang: self.target_lang.clone(),
            custom_api: self.custom_api.clone(),
        };
        match route {
            TranslationRoute::Manual => self.manual = Some(selection.clone()),
            TranslationRoute::File => self.file = Some(selection.clone()),
        }
        selection
    }

    pub fn set_route_config(
        &mut self,
        route: TranslationRoute,
        selection: TranslationRouteConfig,
    ) -> bool {
        let slot = match route {
            TranslationRoute::Manual => &mut self.manual,
            TranslationRoute::File => &mut self.file,
        };
        if slot.as_ref() == Some(&selection) {
            return false;
        }
        *slot = Some(selection);
        true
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
            self.custom_api.clone_from(&legacy.name);
            self.custom_apis.push(legacy);
        } else if !self.custom_apis.is_empty() {
            self.custom = CustomApiConfig::default();
            if self.custom_api.is_empty() {
                self.custom_api = self.custom_apis[0].name.clone();
            }
        }
    }

    pub(crate) fn migrate_legacy_ehnd_path(&mut self) {
        let Some(dat_path) = self.eztrans_dat_path.take() else {
            return;
        };
        if !self.eztrans_ehnd_path.trim().is_empty() {
            return;
        }
        self.eztrans_ehnd_path = dat_to_sibling_ehnd(&dat_path);
    }

    pub fn set_source_language(&mut self, lang: crate::translation::Language) {
        self.source_lang = crate::translation::lang_utils::to_code(lang).to_string();
    }

    pub fn set_target_language(&mut self, lang: crate::translation::Language) {
        self.target_lang = crate::translation::lang_utils::to_code(lang).to_string();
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

fn serialize_secret<S>(value: &str, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    use serde::ser::Error;
    if value.is_empty() {
        return serializer.serialize_str("");
    }
    let sealed = super::secret::seal(value).map_err(S::Error::custom)?;
    serializer.serialize_str(&sealed)
}

fn deserialize_secret<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = String::deserialize(deserializer)?;
    if !super::secret::looks_sealed(&value) {
        return Ok(value);
    }
    Ok(super::secret::open(&value).unwrap_or_else(|error| {
        tracing::warn!("저장된 토큰을 복호화할 수 없습니다: {error}");
        String::new()
    }))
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
            manual: None,
            file: None,
            eztrans_dictionary_path: default_eztrans_subpath("JisJK.flat.bin"),
            eztrans_ehnd_path: default_eztrans_subpath("Ehnd"),
            eztrans_dat_path: None,
            eztrans_process_count: default_eztrans_process_count(),
            eztrans_postprocess_dictionary: Vec::new(),
            deepl_api_key: String::new(),
            deepl_keys: Vec::new(),
            deepl_strategy: default_deepl_strategy(),
            papago_client_id: String::new(),
            papago_client_secret: String::new(),
            mys_translater_url: default_mys_translater_url(),
            mys_translater_api_key: String::new(),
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

#[cfg(test)]
#[path = "../../tests/unit/config/translation.rs"]
mod tests;

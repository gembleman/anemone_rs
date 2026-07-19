use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LlmGlossaryEntry {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub target: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LlmConfig {
    #[serde(
        default = "default_llm_provider",
        deserialize_with = "deserialize_llm_provider"
    )]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default = "default_llm_system_prompt")]
    pub system_prompt: String,
    #[serde(default = "default_llm_temperature")]
    pub temperature: f32,
    #[serde(default = "default_llm_top_p")]
    pub top_p: f32,
    #[serde(default = "default_llm_penalty")]
    pub frequency_penalty: f32,
    #[serde(default = "default_llm_penalty")]
    pub presence_penalty: f32,
    #[serde(default = "default_llm_max_tokens")]
    pub max_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<crate::translation::llm::ReasoningEffort>,
    #[serde(default)]
    pub glossary: Vec<LlmGlossaryEntry>,
    #[serde(default = "default_llm_debounce_ms")]
    pub debounce_ms: u32,
}

fn default_llm_provider() -> String {
    "openai".to_string()
}

fn deserialize_llm_provider<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let value = String::deserialize(deserializer)?;
    value
        .parse::<crate::translation::LlmProvider>()
        .map_err(D::Error::custom)?;
    Ok(value)
}

fn default_llm_system_prompt() -> String {
    crate::translation::llm::DEFAULT_SYSTEM_PROMPT.to_string()
}

fn default_llm_temperature() -> f32 {
    0.3
}

fn default_llm_top_p() -> f32 {
    1.0
}

fn default_llm_penalty() -> f32 {
    0.0
}

fn default_llm_max_tokens() -> u32 {
    1024
}

fn default_llm_debounce_ms() -> u32 {
    300
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: default_llm_provider(),
            model: String::new(),
            api_key: String::new(),
            base_url: String::new(),
            system_prompt: default_llm_system_prompt(),
            temperature: default_llm_temperature(),
            top_p: default_llm_top_p(),
            frequency_penalty: default_llm_penalty(),
            presence_penalty: default_llm_penalty(),
            max_tokens: default_llm_max_tokens(),
            reasoning_effort: None,
            glossary: Vec::new(),
            debounce_ms: default_llm_debounce_ms(),
        }
    }
}

impl LlmConfig {
    pub fn get_provider(
        &self,
    ) -> Result<crate::translation::LlmProvider, crate::translation::EnumParseError> {
        self.provider.parse()
    }

    pub fn set_provider(&mut self, provider: crate::translation::LlmProvider) {
        self.provider = provider.to_str().to_string();
    }

    pub fn to_call_params(
        &self,
    ) -> Result<crate::translation::llm::LlmCallParams, crate::translation::EnumParseError> {
        Ok(crate::translation::llm::LlmCallParams {
            provider: self.get_provider()?,
            model: self.model.clone(),
            api_key: self.api_key.clone(),
            base_url: self.base_url.clone(),
            system_prompt: self.system_prompt.clone(),
            temperature: self.temperature,
            top_p: self.top_p,
            frequency_penalty: self.frequency_penalty,
            presence_penalty: self.presence_penalty,
            max_tokens: self.max_tokens,
            reasoning_effort: self.reasoning_effort,
            glossary: self
                .glossary
                .iter()
                .map(|e| crate::translation::llm::GlossaryEntry {
                    source: e.source.clone(),
                    target: e.target.clone(),
                })
                .collect(),
        })
    }
}

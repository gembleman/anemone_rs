use super::error::TranslationError;
use thiserror::Error;

pub mod lang_utils;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("알 수 없는 {kind} 값: {value}")]
pub struct EnumParseError {
    kind: &'static str,
    value: String,
}

impl EnumParseError {
    pub(crate) fn new(kind: &'static str, value: &str) -> Self {
        Self {
            kind,
            value: value.to_string(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Language {
    Jpn,
    Kor,
    Eng,
    ZhoHans,
    ZhoHant,
    Spa,
    Fra,
    Deu,
    Ita,
    Por,
    Rus,
    Ara,
    Hin,
    Tha,
    Vie,
    Ind,
    Msa,
    Nld,
    Pol,
    Tur,
    Ukr,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TranslationEngine {
    #[default]
    LocalEngine = 0,
    ServerEngine = 1,
    Google = 2,
    DeepL = 3,
    Papago = 4,
    Llm = 5,
    Custom = 6,
}

impl TranslationEngine {
    pub const ALL: [Self; 7] = [
        Self::LocalEngine,
        Self::ServerEngine,
        Self::Google,
        Self::DeepL,
        Self::Papago,
        Self::Llm,
        Self::Custom,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::LocalEngine => super::local_engine::DISPLAY_NAME,
            Self::Google => "Google",
            Self::DeepL => "DeepL",
            Self::Papago => "Papago API",
            Self::Llm => "LLM",
            Self::ServerEngine => super::server_engine::DISPLAY_NAME,
            Self::Custom => "Custom API",
        }
    }

    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::LocalEngine),
            1 => Some(Self::ServerEngine),
            2 => Some(Self::Google),
            3 => Some(Self::DeepL),
            4 => Some(Self::Papago),
            5 => Some(Self::Llm),
            6 => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn to_str(self) -> &'static str {
        match self {
            Self::LocalEngine => "local_engine",
            Self::Google => "google",
            Self::DeepL => "deepl",
            Self::Papago => "papago",
            Self::Llm => "llm",
            Self::ServerEngine => "server_engine",
            Self::Custom => "custom",
        }
    }

    pub fn supported_source_languages(&self) -> &'static [Language] {
        match self {
            Self::LocalEngine | Self::ServerEngine => &[Language::Jpn],
            Self::Google => super::GOOGLE_SUPPORTED_LANGUAGES,
            Self::DeepL => super::DEEPL_SUPPORTED_LANGUAGES,
            Self::Papago => super::PAPAGO_SUPPORTED_LANGUAGES,
            Self::Llm | Self::Custom => super::GOOGLE_SUPPORTED_LANGUAGES,
        }
    }

    pub fn supported_target_languages(&self) -> &'static [Language] {
        match self {
            Self::LocalEngine | Self::ServerEngine => &[Language::Kor],
            Self::Google => super::GOOGLE_SUPPORTED_LANGUAGES,
            Self::DeepL => super::DEEPL_SUPPORTED_LANGUAGES,
            Self::Papago => super::PAPAGO_SUPPORTED_LANGUAGES,
            Self::Llm | Self::Custom => super::GOOGLE_SUPPORTED_LANGUAGES,
        }
    }

    pub fn supports_pair(&self, source: Language, target: Language) -> bool {
        if source == target
            || !self.supported_source_languages().contains(&source)
            || !self.supported_target_languages().contains(&target)
        {
            return false;
        }

        match self {
            Self::Papago => papago_supports_pair(source, target),
            _ => true,
        }
    }

    pub const fn requires_hook_session(self) -> bool {
        matches!(self, Self::ServerEngine)
    }

    pub const fn supports_file_translation(self) -> bool {
        !self.requires_hook_session()
    }

    pub fn max_input_chars(self) -> usize {
        match self {
            Self::Google | Self::Papago => 5_000,
            Self::DeepL | Self::Llm | Self::Custom | Self::LocalEngine | Self::ServerEngine => {
                100_000
            }
        }
    }

    pub fn supported_targets_for(self, source: Language) -> Vec<Language> {
        self.supported_target_languages()
            .iter()
            .copied()
            .filter(|&target| self.supports_pair(source, target))
            .collect()
    }
}

impl std::str::FromStr for TranslationEngine {
    type Err = EnumParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_lowercase().as_str() {
            "local_engine" => Ok(Self::LocalEngine),
            "google" => Ok(Self::Google),
            "deepl" => Ok(Self::DeepL),
            "papago" => Ok(Self::Papago),
            "llm" => Ok(Self::Llm),
            "server_engine" => Ok(Self::ServerEngine),
            "custom" => Ok(Self::Custom),
            _ => Err(EnumParseError::new("번역 엔진", value)),
        }
    }
}

fn papago_supports_pair(source: Language, target: Language) -> bool {
    let paired = |anchor, others: &[Language]| {
        (source == anchor && others.contains(&target))
            || (target == anchor && others.contains(&source))
    };

    paired(
        Language::Kor,
        &[
            Language::Eng,
            Language::Jpn,
            Language::ZhoHans,
            Language::ZhoHant,
            Language::Vie,
            Language::Tha,
            Language::Ind,
            Language::Fra,
            Language::Spa,
            Language::Rus,
            Language::Deu,
            Language::Ita,
        ],
    ) || paired(
        Language::Eng,
        &[
            Language::Jpn,
            Language::ZhoHans,
            Language::ZhoHant,
            Language::Vie,
            Language::Tha,
            Language::Ind,
            Language::Fra,
            Language::Spa,
            Language::Rus,
            Language::Deu,
        ],
    ) || paired(
        Language::Jpn,
        &[
            Language::ZhoHans,
            Language::ZhoHant,
            Language::Vie,
            Language::Tha,
            Language::Ind,
            Language::Fra,
        ],
    ) || matches!(
        (source, target),
        (Language::ZhoHans, Language::ZhoHant) | (Language::ZhoHant, Language::ZhoHans)
    )
}

pub static GOOGLE_SUPPORTED_LANGUAGES: &[Language] = &[
    Language::Jpn,
    Language::Kor,
    Language::Eng,
    Language::ZhoHans,
    Language::ZhoHant,
    Language::Spa,
    Language::Fra,
    Language::Deu,
    Language::Ita,
    Language::Por,
    Language::Rus,
    Language::Ara,
    Language::Hin,
    Language::Tha,
    Language::Vie,
    Language::Ind,
    Language::Msa,
    Language::Nld,
    Language::Pol,
    Language::Tur,
    Language::Ukr,
];

pub static DEEPL_SUPPORTED_LANGUAGES: &[Language] = &[
    Language::Jpn,
    Language::Kor,
    Language::Eng,
    Language::ZhoHans,
    Language::ZhoHant,
    Language::Spa,
    Language::Fra,
    Language::Deu,
    Language::Ita,
    Language::Por,
    Language::Rus,
    Language::Nld,
    Language::Pol,
    Language::Tur,
    Language::Ukr,
];

pub static PAPAGO_SUPPORTED_LANGUAGES: &[Language] = &[
    Language::Kor,
    Language::Eng,
    Language::Jpn,
    Language::ZhoHans,
    Language::ZhoHant,
    Language::Vie,
    Language::Tha,
    Language::Ind,
    Language::Fra,
    Language::Spa,
    Language::Rus,
    Language::Deu,
    Language::Ita,
];

#[cfg(test)]
#[path = "../../../tests/unit/translation/language.rs"]
mod tests;

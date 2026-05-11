pub mod deepl;
mod detect;
mod eztrans;
pub mod google;
mod http_common;
pub mod llm;
pub mod papago;
pub mod worker;

pub use deepl::DeepLTranslator;
pub use detect::is_source_language;
pub use eztrans::EzTransTranslator;
pub use google::GoogleTranslator;
pub use isolang::Language;
pub use llm::LlmProvider;
pub use papago::PapagoTranslator;
pub use worker::{EngineCredentials, TranslationWorker, take_all_responses};

use std::sync::{Arc, Mutex, OnceLock};
use thiserror::Error;

#[derive(Debug, Clone, Error)]
pub enum TranslationError {
    #[error("빈 텍스트입니다.")]
    EmptyText,

    #[error("엔진이 초기화되지 않았습니다: {0}")]
    EngineNotInitialized(&'static str),

    #[error("지원하지 않는 언어 쌍입니다.")]
    UnsupportedLanguagePair,

    #[error("API 키가 설정되지 않았습니다.")]
    MissingApiKey,

    #[error("네트워크 오류: {0}")]
    Network(String),

    #[error("API 오류 ({code}): {message}")]
    Api { code: u16, message: String },

    #[error("응답 파싱 실패: {0}")]
    Parse(String),

    #[error("엔진 오류: {0}")]
    Engine(String),
}

impl TranslationError {
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Network(_) => true,
            Self::Api { code, .. } => matches!(code, 429 | 500 | 502 | 503 | 504),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TranslationEngine {
    #[default]
    EzTrans = 0,
    Google = 1,
    DeepL = 2,
    Papago = 3,
    Llm = 4,
}

impl TranslationEngine {
    pub fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::EzTrans,
            1 => Self::Google,
            2 => Self::DeepL,
            3 => Self::Papago,
            4 => Self::Llm,
            _ => Self::EzTrans,
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "eztrans" => Self::EzTrans,
            "google" => Self::Google,
            "deepl" => Self::DeepL,
            "papago" => Self::Papago,
            "llm" => Self::Llm,
            _ => Self::EzTrans,
        }
    }

    pub fn to_str(&self) -> &'static str {
        match self {
            Self::EzTrans => "eztrans",
            Self::Google => "google",
            Self::DeepL => "deepl",
            Self::Papago => "papago",
            Self::Llm => "llm",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::EzTrans => "EzTrans",
            Self::Google => "Google",
            Self::DeepL => "DeepL",
            Self::Papago => "Papago",
            Self::Llm => "LLM",
        }
    }

    pub fn supported_source_languages(&self) -> &'static [Language] {
        match self {
            Self::EzTrans => &[Language::Jpn],
            Self::Google => &GOOGLE_SUPPORTED_LANGUAGES,
            Self::DeepL => &DEEPL_SUPPORTED_LANGUAGES,
            Self::Papago => &PAPAGO_SUPPORTED_LANGUAGES,
            Self::Llm => &GOOGLE_SUPPORTED_LANGUAGES,
        }
    }

    pub fn supported_target_languages(&self) -> &'static [Language] {
        match self {
            Self::EzTrans => &[Language::Kor],
            Self::Google => &GOOGLE_SUPPORTED_LANGUAGES,
            Self::DeepL => &DEEPL_SUPPORTED_LANGUAGES,
            Self::Papago => &PAPAGO_SUPPORTED_LANGUAGES,
            Self::Llm => &GOOGLE_SUPPORTED_LANGUAGES,
        }
    }

    pub fn supports_language_pair(&self, source: Language, target: Language) -> bool {
        self.supported_source_languages().contains(&source)
            && self.supported_target_languages().contains(&target)
    }
}

pub static GOOGLE_SUPPORTED_LANGUAGES: &[Language] = &[
    Language::Jpn,
    Language::Kor,
    Language::Eng,
    Language::Zho,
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
    Language::Zho,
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
    Language::Zho,
    Language::Vie,
    Language::Tha,
    Language::Ind,
    Language::Fra,
    Language::Spa,
    Language::Rus,
    Language::Deu,
    Language::Ita,
    Language::Por,
];

pub mod lang_utils {
    use isolang::Language;

    pub fn from_code(code: &str) -> Option<Language> {
        if let Some(lang) = Language::from_639_1(code) {
            return Some(lang);
        }
        if let Some(lang) = Language::from_639_3(code) {
            return Some(lang);
        }
        match code.to_lowercase().as_str() {
            "zh-cn" | "zh-hans" | "zhs" => Some(Language::Zho),
            "zh-tw" | "zh-hant" | "zht" => Some(Language::Zho),
            _ => None,
        }
    }

    pub fn to_code(lang: Language) -> &'static str {
        lang.to_639_1().unwrap_or(lang.to_639_3())
    }

    pub fn to_korean_name(lang: Language) -> &'static str {
        match lang {
            Language::Jpn => "일본어",
            Language::Kor => "한국어",
            Language::Eng => "영어",
            Language::Zho => "중국어",
            Language::Spa => "스페인어",
            Language::Fra => "프랑스어",
            Language::Deu => "독일어",
            Language::Ita => "이탈리아어",
            Language::Por => "포르투갈어",
            Language::Rus => "러시아어",
            Language::Ara => "아랍어",
            Language::Hin => "힌디어",
            Language::Tha => "태국어",
            Language::Vie => "베트남어",
            Language::Ind => "인도네시아어",
            Language::Msa => "말레이어",
            Language::Nld => "네덜란드어",
            Language::Pol => "폴란드어",
            Language::Tur => "터키어",
            Language::Ukr => "우크라이나어",
            _ => lang.to_name(),
        }
    }

    pub fn to_google_code(lang: Language) -> &'static str {
        match lang {
            Language::Zho => "zh-CN",
            _ => lang.to_639_1().unwrap_or("en"),
        }
    }

    pub fn to_deepl_code(lang: Language) -> &'static str {
        match lang {
            Language::Jpn => "JA",
            Language::Kor => "KO",
            Language::Eng => "EN",
            Language::Zho => "ZH",
            Language::Spa => "ES",
            Language::Fra => "FR",
            Language::Deu => "DE",
            Language::Ita => "IT",
            Language::Por => "PT",
            Language::Rus => "RU",
            Language::Nld => "NL",
            Language::Pol => "PL",
            Language::Tur => "TR",
            Language::Ukr => "UK",
            _ => "EN",
        }
    }

    pub fn to_papago_code(lang: Language) -> &'static str {
        match lang {
            Language::Kor => "ko",
            Language::Eng => "en",
            Language::Jpn => "ja",
            Language::Zho => "zh-CN",
            Language::Vie => "vi",
            Language::Tha => "th",
            Language::Ind => "id",
            Language::Fra => "fr",
            Language::Spa => "es",
            Language::Rus => "ru",
            Language::Deu => "de",
            Language::Ita => "it",
            Language::Por => "pt",
            _ => "en",
        }
    }

    pub fn default_source() -> Language {
        Language::Jpn
    }

    pub fn default_target() -> Language {
        Language::Kor
    }
}

pub type TranslationResult = Result<String, TranslationError>;

pub trait Translator: Send + Sync {
    fn translate(&self, text: &str, source: Language, target: Language) -> TranslationResult;

    fn engine_name(&self) -> &'static str;

    fn is_available(&self) -> bool;
}

pub struct TranslationManager {
    eztrans: Option<EzTransTranslator>,
    google: GoogleTranslator,
    deepl: DeepLTranslator,
    papago: PapagoTranslator,
    llm_api_key: String,
    current_engine: TranslationEngine,
    source_lang: Language,
    target_lang: Language,
}

impl TranslationManager {
    pub fn new() -> Self {
        Self {
            eztrans: None,
            google: GoogleTranslator::new(),
            deepl: DeepLTranslator::new(String::new()),
            papago: PapagoTranslator::new(String::new(), String::new()),
            llm_api_key: String::new(),
            current_engine: TranslationEngine::EzTrans,
            source_lang: Language::Jpn,
            target_lang: Language::Kor,
        }
    }

    pub fn init_eztrans(&mut self, dll_path: &str, dat_path: &str) -> Result<(), String> {
        if self.eztrans.is_some() {
            return Ok(());
        }
        match EzTransTranslator::new(dll_path, dat_path) {
            Ok(engine) => {
                self.eztrans = Some(engine);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    pub fn set_deepl_api_key(&mut self, api_key: String) {
        self.deepl = DeepLTranslator::new(api_key);
    }

    pub fn set_papago_credentials(&mut self, client_id: String, client_secret: String) {
        self.papago.set_credentials(client_id, client_secret);
    }

    pub fn set_llm_api_key(&mut self, api_key: String) {
        self.llm_api_key = api_key;
    }

    pub fn set_engine(&mut self, engine: TranslationEngine) {
        self.current_engine = engine;
    }

    pub fn set_source_language(&mut self, lang: Language) {
        self.source_lang = lang;
    }

    pub fn set_target_language(&mut self, lang: Language) {
        self.target_lang = lang;
    }

    pub fn current_engine(&self) -> TranslationEngine {
        self.current_engine
    }

    pub fn source_language(&self) -> Language {
        self.source_lang
    }

    pub fn target_language(&self) -> Language {
        self.target_lang
    }

    pub fn translate(&self, text: &str) -> TranslationResult {
        match self.current_engine {
            TranslationEngine::EzTrans => {
                if let Some(ref engine) = self.eztrans {
                    engine.translate(text, self.source_lang, self.target_lang)
                } else {
                    Err(TranslationError::EngineNotInitialized("EzTrans"))
                }
            }
            TranslationEngine::Google => {
                self.google
                    .translate(text, self.source_lang, self.target_lang)
            }
            TranslationEngine::DeepL => {
                self.deepl
                    .translate(text, self.source_lang, self.target_lang)
            }
            TranslationEngine::Papago => {
                self.papago
                    .translate(text, self.source_lang, self.target_lang)
            }
            TranslationEngine::Llm => Err(TranslationError::Engine(
                "LLM 엔진은 비동기 워커를 통해서만 호출 가능합니다.".to_string(),
            )),
        }
    }

    pub fn is_current_engine_available(&self) -> bool {
        match self.current_engine {
            TranslationEngine::EzTrans => self.eztrans.as_ref().is_some_and(|e| e.is_available()),
            TranslationEngine::Google => self.google.is_available(),
            TranslationEngine::DeepL => self.deepl.is_available(),
            TranslationEngine::Papago => self.papago.is_available(),
            TranslationEngine::Llm => !self.llm_api_key.is_empty(),
        }
    }
}

impl Default for TranslationManager {
    fn default() -> Self {
        Self::new()
    }
}

static TRANSLATION_MANAGER: OnceLock<Arc<Mutex<TranslationManager>>> = OnceLock::new();

pub fn get_translation_manager() -> Arc<Mutex<TranslationManager>> {
    TRANSLATION_MANAGER
        .get_or_init(|| Arc::new(Mutex::new(TranslationManager::new())))
        .clone()
}

pub fn translate_with_eztrans(text: &str, source: Language, target: Language) -> TranslationResult {
    let manager = get_translation_manager();
    if let Ok(mgr) = manager.lock() {
        if let Some(ref engine) = mgr.eztrans {
            return engine.translate(text, source, target);
        }
    }
    Err(TranslationError::EngineNotInitialized("EzTrans"))
}

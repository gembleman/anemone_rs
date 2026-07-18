pub mod deepl;
mod eztrans;
pub mod google;
pub(crate) mod http_common;
mod job;
pub mod llm;
pub mod manual;
pub mod papago;
pub mod settings;
pub mod worker;

pub use eztrans::EzTransTranslator;
pub use isolang::Language;
pub use job::TranslationJobSpec;
pub use llm::LlmProvider;
pub use worker::{
    EngineCredentials, cancel as cancel_translation, shutdown, take_response,
    translate as request_translation, unregister_hwnd as unregister_translation_hwnd,
};

use std::path::Path;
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

    #[error("API 사용량 제한 ({code}): {message}")]
    RateLimited {
        code: u16,
        message: String,
        retry_after: Option<std::time::Duration>,
    },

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
            Self::RateLimited { .. } => true,
            _ => false,
        }
    }

    pub fn log_category(&self) -> &'static str {
        match self {
            Self::EmptyText => "empty_text",
            Self::EngineNotInitialized(_) => "engine_not_initialized",
            Self::UnsupportedLanguagePair => "unsupported_language_pair",
            Self::MissingApiKey => "missing_api_key",
            Self::Network(_) => "network",
            Self::Api { .. } | Self::RateLimited { .. } => "api",
            Self::Parse(_) => "parse",
            Self::Engine(_) => "engine",
        }
    }

    pub fn log_status_code(&self) -> Option<u16> {
        match self {
            Self::Api { code, .. } | Self::RateLimited { code, .. } if *code != 0 => Some(*code),
            _ => None,
        }
    }

    pub fn retry_after(&self) -> Option<std::time::Duration> {
        match self {
            Self::RateLimited { retry_after, .. } => *retry_after,
            _ => None,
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

    pub fn to_str(self) -> &'static str {
        match self {
            Self::EzTrans => "eztrans",
            Self::Google => "google",
            Self::DeepL => "deepl",
            Self::Papago => "papago",
            Self::Llm => "llm",
        }
    }

    pub fn supported_source_languages(&self) -> &'static [Language] {
        match self {
            Self::EzTrans => &[Language::Jpn],
            Self::Google => GOOGLE_SUPPORTED_LANGUAGES,
            Self::DeepL => DEEPL_SUPPORTED_LANGUAGES,
            Self::Papago => PAPAGO_SUPPORTED_LANGUAGES,
            Self::Llm => GOOGLE_SUPPORTED_LANGUAGES,
        }
    }

    pub fn supported_target_languages(&self) -> &'static [Language] {
        match self {
            Self::EzTrans => &[Language::Kor],
            Self::Google => GOOGLE_SUPPORTED_LANGUAGES,
            Self::DeepL => DEEPL_SUPPORTED_LANGUAGES,
            Self::Papago => PAPAGO_SUPPORTED_LANGUAGES,
            Self::Llm => GOOGLE_SUPPORTED_LANGUAGES,
        }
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
}

pub type TranslationResult = Result<String, TranslationError>;

pub struct EzTransManager {
    engine: Option<EzTransTranslator>,
    loaded_paths: Option<(String, String)>,
    registered_dll_dirs: Vec<String>,
}

impl EzTransManager {
    fn new() -> Self {
        Self {
            engine: None,
            loaded_paths: None,
            registered_dll_dirs: Vec::new(),
        }
    }

    pub fn init(&mut self, dll_path: &str, dat_path: &str) -> Result<(), String> {
        if let Some((loaded_dll, loaded_dat)) = &self.loaded_paths {
            if loaded_dll == dll_path && loaded_dat == dat_path && self.engine.is_some() {
                return Ok(());
            }
            self.engine = None;
            self.loaded_paths = None;
        }
        self.ensure_dll_directory_registered(dll_path)?;
        let engine = EzTransTranslator::new(dll_path, dat_path)?;
        self.engine = Some(engine);
        self.loaded_paths = Some((dll_path.to_string(), dat_path.to_string()));
        Ok(())
    }

    fn ensure_dll_directory_registered(&mut self, dll_path: &str) -> Result<(), String> {
        let dir = eztrans_dll_search_dir(dll_path)?;
        if self.registered_dll_dirs.iter().any(|d| d == &dir) {
            return Ok(());
        }

        let wide: Vec<u16> = dir.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let cookie = windows::Win32::System::LibraryLoader::AddDllDirectory(
                windows::core::PCWSTR(wide.as_ptr()),
            );
            if cookie.is_null() {
                let err = windows::Win32::Foundation::GetLastError();
                return Err(format!("EzTrans DLL 폴더 등록 실패: Win32 {}", err.0));
            }
        }
        self.registered_dll_dirs.push(dir);
        Ok(())
    }
}

fn eztrans_dll_search_dir(dll_path: &str) -> Result<String, String> {
    let path = Path::new(dll_path);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "EzTrans DLL 폴더를 확인할 수 없습니다.".to_string())?;
    let dir = if parent.is_absolute() {
        parent.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("현재 폴더 확인 실패: {e}"))?
            .join(parent)
    };
    dir.to_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "EzTrans DLL 폴더 경로가 UTF-8 이 아닙니다.".to_string())
}

static EZTRANS_MANAGER: OnceLock<Arc<Mutex<EzTransManager>>> = OnceLock::new();

pub fn get_eztrans_manager() -> Arc<Mutex<EzTransManager>> {
    EZTRANS_MANAGER
        .get_or_init(|| Arc::new(Mutex::new(EzTransManager::new())))
        .clone()
}

pub fn translate_with_eztrans(text: &str, source: Language, target: Language) -> TranslationResult {
    let manager = get_eztrans_manager();
    if let Ok(mgr) = manager.lock()
        && let Some(ref engine) = mgr.engine
    {
        return engine.translate(text, source, target);
    }
    Err(TranslationError::EngineNotInitialized("EzTrans"))
}

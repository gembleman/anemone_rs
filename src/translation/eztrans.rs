use super::{TranslationError, TranslationResult, Translator};
use eztrans_rs::EzTransEngine;
use isolang::Language;
use std::sync::Mutex;

pub struct EzTransTranslator {
    engine: Mutex<EzTransEngine>,
}

unsafe impl Send for EzTransTranslator {}
unsafe impl Sync for EzTransTranslator {}

impl EzTransTranslator {
    pub fn new(dll_path: &str, dat_path: &str) -> Result<Self, String> {
        let engine = EzTransEngine::new(dll_path)
            .map_err(|e| format!("DLL 로드 실패: {:?}", e))?;

        engine
            .initialize_ex("CSUSER123455", dat_path)
            .map_err(|e| format!("초기화 실패: {:?}", e))?;

        Ok(Self {
            engine: Mutex::new(engine),
        })
    }
}

impl Translator for EzTransTranslator {
    fn translate(&self, text: &str, source: Language, target: Language) -> TranslationResult {
        if source != Language::Jpn || target != Language::Kor {
            return Err(TranslationError::UnsupportedLanguagePair);
        }

        let engine = self
            .engine
            .lock()
            .map_err(|e| TranslationError::Engine(format!("엔진 잠금 실패: {}", e)))?;

        engine
            .default_translate(text)
            .map_err(|e| TranslationError::Engine(format!("번역 실패: {:?}", e)))
    }

    fn engine_name(&self) -> &'static str {
        "EzTrans"
    }

    fn is_available(&self) -> bool {
        self.engine.lock().is_ok()
    }
}

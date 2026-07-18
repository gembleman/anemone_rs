use super::{Language, TranslationError, TranslationResult};
use eztrans_rs::EzTransEngine;

pub struct EzTransTranslator {
    engine: EzTransEngine,
}

impl EzTransTranslator {
    pub fn new(dll_path: &str, dat_path: &str) -> Result<Self, String> {
        let engine = EzTransEngine::new(dll_path).map_err(|e| format!("DLL 로드 실패: {:?}", e))?;

        engine
            .initialize_ex("CSUSER123455", dat_path)
            .map_err(|e| format!("초기화 실패: {:?}", e))?;

        Ok(Self { engine })
    }

    pub fn translate(&self, text: &str, source: Language, target: Language) -> TranslationResult {
        if source != Language::Jpn || target != Language::Kor {
            return Err(TranslationError::UnsupportedLanguagePair);
        }

        self.engine
            .default_translate(text)
            .map_err(|e| TranslationError::Engine(format!("번역 실패: {:?}", e)))
    }
}

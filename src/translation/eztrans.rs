use super::{TranslationResult, Translator};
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
            return TranslationResult::Error(
                "EzTrans는 일본어→한국어 번역만 지원합니다.".to_string(),
            );
        }

        let engine = match self.engine.lock() {
            Ok(e) => e,
            Err(e) => return TranslationResult::Error(format!("엔진 잠금 실패: {}", e)),
        };

        match engine.default_translate(text) {
            Ok(result) => TranslationResult::Success(result),
            Err(e) => TranslationResult::Error(format!("번역 실패: {:?}", e)),
        }
    }

    fn engine_name(&self) -> &'static str {
        "EzTrans"
    }

    fn is_available(&self) -> bool {
        self.engine.lock().is_ok()
    }
}

use super::{lang_utils, TranslationResult, Translator};
use isolang::Language;

pub struct DeepLTranslator {
    api_key: String,
}

impl DeepLTranslator {
    pub fn new(api_key: String) -> Self {
        Self { api_key }
    }

    pub fn set_api_key(&mut self, api_key: String) {
        self.api_key = api_key;
    }

    pub fn api_key(&self) -> &str {
        &self.api_key
    }
}

impl Translator for DeepLTranslator {
    fn translate(&self, text: &str, source: Language, target: Language) -> TranslationResult {
        if text.is_empty() {
            return TranslationResult::Error("빈 텍스트입니다.".to_string());
        }

        if self.api_key.is_empty() {
            return TranslationResult::Error("DeepL API 키가 설정되지 않았습니다.".to_string());
        }

        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => return TranslationResult::Error(format!("런타임 생성 실패: {}", e)),
        };

        rt.block_on(translate_async(text, source, target, &self.api_key))
    }

    fn engine_name(&self) -> &'static str {
        "DeepL"
    }

    fn is_available(&self) -> bool {
        !self.api_key.is_empty()
    }
}

pub async fn translate_async(
    text: &str,
    source: Language,
    target: Language,
    api_key: &str,
) -> TranslationResult {
    if text.is_empty() {
        return TranslationResult::Error("빈 텍스트입니다.".to_string());
    }

    if api_key.is_empty() {
        return TranslationResult::Error("DeepL API 키가 설정되지 않았습니다.".to_string());
    }

    let source_code = lang_utils::to_deepl_code(source);
    let target_code = lang_utils::to_deepl_code(target);

    match call_deepl_api(text, source_code, target_code, api_key).await {
        Ok(result) => TranslationResult::Success(result),
        Err(e) => TranslationResult::Error(e),
    }
}

async fn call_deepl_api(
    text: &str,
    source_lang: &str,
    target_lang: &str,
    api_key: &str,
) -> Result<String, String> {
    let base_url = if api_key.ends_with(":fx") {
        "https://api-free.deepl.com"
    } else {
        "https://api.deepl.com"
    };

    let url = format!("{}/v2/translate", base_url);

    let params = [
        ("auth_key", api_key),
        ("text", text),
        ("source_lang", source_lang),
        ("target_lang", target_lang),
    ];

    let client = reqwest::Client::new();
    let response = client
        .post(&url)
        .form(&params)
        .header("User-Agent", "AnemoneRS/1.0")
        .send()
        .await
        .map_err(|e| format!("요청 전송 실패: {}", e))?;

    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("응답 읽기 실패: {}", e))?;

    if !status.is_success() {
        return Err(format!("DeepL API 오류 ({}): {}", status.as_u16(), body));
    }

    parse_deepl_response(&body)
}

fn parse_deepl_response(json: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("JSON 파싱 실패: {}", e))?;

    if let Some(translations) = value.get("translations") {
        if let Some(first) = translations.get(0) {
            if let Some(text) = first.get("text") {
                if let Some(s) = text.as_str() {
                    return Ok(s.to_string());
                }
            }
        }
    }

    if let Some(message) = value.get("message") {
        if let Some(s) = message.as_str() {
            return Err(format!("DeepL 에러: {}", s));
        }
    }

    Err("번역 결과를 찾을 수 없습니다.".to_string())
}

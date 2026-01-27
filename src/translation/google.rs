use super::{lang_utils, TranslationResult, Translator};
use isolang::Language;

pub struct GoogleTranslator;

impl GoogleTranslator {
    pub fn new() -> Self {
        Self
    }
}

impl Default for GoogleTranslator {
    fn default() -> Self {
        Self::new()
    }
}

impl Translator for GoogleTranslator {
    fn translate(&self, text: &str, source: Language, target: Language) -> TranslationResult {
        if text.is_empty() {
            return TranslationResult::Error("빈 텍스트입니다.".to_string());
        }

        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => return TranslationResult::Error(format!("런타임 생성 실패: {}", e)),
        };

        rt.block_on(translate_async(text, source, target))
    }

    fn engine_name(&self) -> &'static str {
        "Google Translate"
    }

    fn is_available(&self) -> bool {
        true
    }
}

pub async fn translate_async(
    text: &str,
    source: Language,
    target: Language,
) -> TranslationResult {
    if text.is_empty() {
        return TranslationResult::Error("빈 텍스트입니다.".to_string());
    }

    let source_code = lang_utils::to_google_code(source);
    let target_code = lang_utils::to_google_code(target);

    match call_google_api(text, source_code, target_code).await {
        Ok(result) => TranslationResult::Success(result),
        Err(e) => TranslationResult::Error(format!("Google 번역 실패: {}", e)),
    }
}

async fn call_google_api(
    text: &str,
    source_lang: &str,
    target_lang: &str,
) -> Result<String, String> {
    let encoded_text = url_encode(text);

    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl={}&tl={}&dt=t&q={}",
        source_lang, target_lang, encoded_text
    );

    let client = reqwest::Client::new();
    let response = client
        .get(&url)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .send()
        .await
        .map_err(|e| format!("요청 전송 실패: {}", e))?;

    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| format!("응답 읽기 실패: {}", e))?;

    if !status.is_success() {
        return Err(format!("Google API 오류 ({})", status.as_u16()));
    }

    parse_google_response(&body)
}

fn url_encode(s: &str) -> String {
    let mut result = String::new();
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                result.push(byte as char);
            }
            b' ' => {
                result.push_str("%20");
            }
            _ => {
                result.push_str(&format!("%{:02X}", byte));
            }
        }
    }
    result
}

fn parse_google_response(json: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("JSON 파싱 실패: {}", e))?;

    let mut result = String::new();

    if let Some(outer) = value.as_array() {
        if let Some(first) = outer.first() {
            if let Some(translations) = first.as_array() {
                for item in translations {
                    if let Some(inner) = item.as_array() {
                        if let Some(first_elem) = inner.first() {
                            if let Some(translated) = first_elem.as_str() {
                                result.push_str(translated);
                            }
                        }
                    }
                }
            }
        }
    }

    if result.is_empty() {
        Err("번역 결과를 찾을 수 없습니다.".to_string())
    } else {
        Ok(result)
    }
}

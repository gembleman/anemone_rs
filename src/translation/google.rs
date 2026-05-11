use super::http_common::{send_and_read_body, validate_not_empty};
use super::{TranslationError, TranslationResult, lang_utils};
use isolang::Language;

pub async fn translate_async_with_client(
    client: &reqwest::Client,
    text: &str,
    source: Language,
    target: Language,
) -> TranslationResult {
    validate_not_empty(text)?;

    let source_code = lang_utils::to_google_code(source);
    let target_code = lang_utils::to_google_code(target);

    let encoded_text = url_encode(text);
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl={}&tl={}&dt=t&q={}",
        source_code, target_code, encoded_text
    );

    let response = client
        .get(&url)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .send()
        .await
        .map_err(|e| TranslationError::Network(e.to_string()))?;

    let body = send_and_read_body(response).await?;
    parse_google_response(&body)
}

fn url_encode(s: &str) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(s.len() * 2);
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                result.push(byte as char);
            }
            b' ' => {
                result.push_str("%20");
            }
            _ => {
                let _ = write!(result, "%{:02X}", byte);
            }
        }
    }
    result
}

fn parse_google_response(json: &str) -> TranslationResult {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| TranslationError::Parse(e.to_string()))?;

    let mut result = String::with_capacity(json.len() / 4);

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
        Err(TranslationError::Parse(
            "번역 결과를 찾을 수 없습니다.".to_string(),
        ))
    } else {
        Ok(result)
    }
}

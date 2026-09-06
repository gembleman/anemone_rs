use super::Language;
use super::http_common::{send_and_read_body, validate_not_empty};
use super::{TranslationError, TranslationResult, lang_utils};

const ENDPOINT: &str = "https://papago.apigw.ntruss.com/nmt/v1/translation";

pub async fn translate_async_with_client(
    client: &reqwest::Client,
    text: &str,
    source: Language,
    target: Language,
    client_id: &str,
    client_secret: &str,
) -> TranslationResult {
    validate_not_empty(text)?;

    if !super::TranslationEngine::Papago.supports_pair(source, target) {
        return Err(TranslationError::UnsupportedLanguagePair);
    }

    if client_id.is_empty() || client_secret.is_empty() {
        return Err(TranslationError::MissingApiKey);
    }

    let source_code = lang_utils::to_papago_code(source)?;
    let target_code = lang_utils::to_papago_code(target)?;

    send_papago_request(
        client,
        ENDPOINT,
        text,
        source_code,
        target_code,
        client_id,
        client_secret,
    )
    .await
}

async fn send_papago_request(
    client: &reqwest::Client,
    endpoint: &str,
    text: &str,
    source_code: &str,
    target_code: &str,
    client_id: &str,
    client_secret: &str,
) -> TranslationResult {
    let params = [
        ("source", source_code),
        ("target", target_code),
        ("text", text),
    ];

    let response = client
        .post(endpoint)
        .header("X-NCP-APIGW-API-KEY-ID", client_id)
        .header("X-NCP-APIGW-API-KEY", client_secret)
        .form(&params)
        .send()
        .await
        .map_err(|e| TranslationError::Network(e.to_string()))?;

    let body = send_and_read_body(response).await?;
    parse_papago_response(&body)
}

fn parse_papago_response(json: &str) -> TranslationResult {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| TranslationError::Parse(e.to_string()))?;

    if let Some(text) = value
        .pointer("/message/result/translatedText")
        .and_then(|v| v.as_str())
    {
        return Ok(text.to_string());
    }

    if let Some(msg) = value.get("errorMessage").and_then(|v| v.as_str()) {
        let code = value
            .get("errorCode")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        return Err(TranslationError::Api {
            code,
            message: msg.to_string(),
            retry_after: None,
        });
    }

    Err(TranslationError::Parse(
        "Papago 응답에서 번역 결과를 찾을 수 없습니다.".to_string(),
    ))
}

#[cfg(test)]
#[path = "../../tests/unit/translation/papago_api.rs"]
mod tests;

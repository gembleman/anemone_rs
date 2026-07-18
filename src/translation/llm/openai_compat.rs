use isolang::Language;

use super::super::http_common::{LLM_REQUEST_TIMEOUT, send_and_read_body, validate_not_empty};
use super::super::{TranslationError, TranslationResult};
use super::{LlmCallParams, LlmProvider, build_system_prompt_with_glossary};

pub async fn translate_async_with_client(
    client: &reqwest::Client,
    text: &str,
    source: Language,
    target: Language,
    params: &LlmCallParams,
) -> TranslationResult {
    validate_not_empty(text)?;

    if params.api_key.is_empty() {
        return Err(TranslationError::MissingApiKey);
    }

    let system =
        build_system_prompt_with_glossary(&params.system_prompt, source, target, &params.glossary);
    let payload = serde_json::json!({
        "model": params.effective_model(),
        "messages": [
            { "role": "system", "content": system },
            { "role": "user",   "content": text },
        ],
        "temperature": params.temperature,
        "max_tokens": params.max_tokens,
    });

    let url = format!("{}/chat/completions", params.effective_base_url());
    let mut req = client
        .post(&url)
        .timeout(LLM_REQUEST_TIMEOUT)
        .bearer_auth(&params.api_key)
        .json(&payload);

    if params.provider == LlmProvider::OpenRouter {
        req = req
            .header("HTTP-Referer", "https://github.com/gembleman/anemone_rs")
            .header("X-Title", "Anemone");
    }

    let response = req
        .send()
        .await
        .map_err(|e| TranslationError::Network(e.to_string()))?;

    let body = send_and_read_body(response).await?;
    parse_chat_completion(&body)
}

fn parse_chat_completion(json: &str) -> TranslationResult {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| TranslationError::Parse(e.to_string()))?;

    let extracted = extract_message_text(value.pointer("/choices/0/message/content"));
    let finish_reason = value
        .pointer("/choices/0/finish_reason")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if let Some(text) = extracted {
        let trimmed = text.trim().to_string();
        if finish_reason == "length" {
            return Err(TranslationError::Api {
                code: 0,
                message: format!(
                    "LLM 응답이 max_tokens 한계로 절단됨 (finish_reason=length). 부분 결과: {}",
                    if trimmed.chars().count() > 80 {
                        let head: String = trimmed.chars().take(80).collect();
                        format!("{head}...")
                    } else {
                        trimmed.clone()
                    }
                ),
            });
        }
        if !trimmed.is_empty() {
            return Ok(trimmed);
        }
    }

    if let Some(refusal) = value
        .pointer("/choices/0/message/refusal")
        .and_then(|v| v.as_str())
        && !refusal.is_empty()
    {
        return Err(TranslationError::Api {
            code: 0,
            message: format!("LLM 응답 거부됨: {refusal}"),
        });
    }

    if let Some(err) = value.get("error") {
        let message = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("LLM 응답 에러")
            .to_string();
        let code = err
            .get("code")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        return Err(TranslationError::Api { code, message });
    }

    if !finish_reason.is_empty() && finish_reason != "stop" {
        return Err(TranslationError::Api {
            code: 0,
            message: format!("LLM 응답에 텍스트 없음 (finish_reason={finish_reason})"),
        });
    }

    Err(TranslationError::Parse(
        "LLM 응답에서 번역 결과를 찾을 수 없습니다.".to_string(),
    ))
}

fn extract_message_text(content: Option<&serde_json::Value>) -> Option<String> {
    let v = content?;
    if let Some(s) = v.as_str() {
        return Some(s.to_string());
    }
    if let Some(arr) = v.as_array() {
        let mut out = String::new();
        for part in arr {
            if let Some(t) = part.get("text").and_then(|x| x.as_str()) {
                out.push_str(t);
            }
        }
        if !out.is_empty() {
            return Some(out);
        }
    }
    None
}

#[cfg(test)]
#[path = "../../../tests/unit/translation/llm/openai_compat.rs"]
mod tests;

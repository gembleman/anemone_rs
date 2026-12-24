use serde_json::Value;

use super::http_common::{send_and_read_body, validate_not_empty};
use super::{Language, TranslationError, TranslationResult, lang_utils};

#[derive(Clone)]
pub struct CustomApiCallParams {
    pub url: String,
    pub api_key: String,
    pub auth_header: String,
    pub auth_scheme: String,
    pub headers: String,
    pub request_template: String,
    pub response_path: String,
}

impl CustomApiCallParams {
    pub(crate) fn from_config(custom: &crate::config::CustomApiConfig) -> Self {
        Self {
            url: custom.url.clone(),
            api_key: custom.api_key.clone(),
            auth_header: custom.auth_header.clone(),
            auth_scheme: custom.auth_scheme.clone(),
            headers: custom.headers.clone(),
            request_template: custom.request_template.clone(),
            response_path: custom.response_path.clone(),
        }
    }

    pub(crate) fn hash_output_settings(&self, state: &mut impl std::hash::Hasher) {
        use std::hash::Hash;

        let Self {
            url,
            api_key: _,
            auth_header: _,
            auth_scheme: _,
            headers,
            request_template,
            response_path,
        } = self;
        url.hash(state);
        headers.hash(state);
        request_template.hash(state);
        response_path.hash(state);
    }

    pub fn validate(&self) -> Result<(), String> {
        let url = reqwest::Url::parse(self.url.trim())
            .map_err(|error| format!("커스텀 API URL이 잘못되었습니다: {error}"))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("커스텀 API URL은 http 또는 https여야 합니다.".to_string());
        }
        serde_json::from_str::<Value>(&self.request_template)
            .map_err(|error| format!("커스텀 API 요청 템플릿이 올바른 JSON이 아닙니다: {error}"))?;
        let api_key = self.api_key.as_str();
        if !api_key.is_empty() && !self.auth_header.trim().is_empty() {
            reqwest::header::HeaderName::from_bytes(self.auth_header.trim().as_bytes())
                .map_err(|error| format!("커스텀 API 인증 헤더 이름이 잘못되었습니다: {error}"))?;
            let value = auth_value(self);
            reqwest::header::HeaderValue::from_str(&value)
                .map_err(|error| format!("커스텀 API 인증 헤더 값이 잘못되었습니다: {error}"))?;
        }
        build_extra_headers(&self.headers, &[("{api_key}", api_key)])?;
        Ok(())
    }
}

pub async fn translate_async_with_client(
    client: &reqwest::Client,
    text: &str,
    source: Language,
    target: Language,
    params: &CustomApiCallParams,
) -> TranslationResult {
    validate_not_empty(text)?;
    params.validate().map_err(TranslationError::Engine)?;

    let mut body: Value = serde_json::from_str(&params.request_template)
        .map_err(|error| TranslationError::Parse(error.to_string()))?;
    let api_key = params.api_key.as_str();
    let replacements = [
        ("{text}", text),
        ("{source}", lang_utils::to_code(source)),
        ("{target}", lang_utils::to_code(target)),
        ("{api_key}", api_key),
    ];
    substitute_json_strings(&mut body, &replacements);

    let mut request = client.post(params.url.trim()).json(&body);
    if !api_key.is_empty() && !params.auth_header.trim().is_empty() {
        let value = auth_value(params);
        request = request.header(params.auth_header.trim(), &value);
    }
    let headers =
        build_extra_headers(&params.headers, &replacements).map_err(TranslationError::Engine)?;
    request = request.headers(headers);
    let response = request
        .send()
        .await
        .map_err(|error| TranslationError::Network(error.to_string()))?;
    let response_body = send_and_read_body(response).await?;
    extract_translation(response_body, &params.response_path)
}

fn auth_value(params: &CustomApiCallParams) -> String {
    if params.auth_scheme.trim().is_empty() {
        params.api_key.clone()
    } else {
        format!("{} {}", params.auth_scheme.trim(), params.api_key)
    }
}

fn build_extra_headers(
    configured: &str,
    replacements: &[(&str, &str)],
) -> Result<reqwest::header::HeaderMap, String> {
    let values: serde_json::Map<String, Value> = serde_json::from_str(configured)
        .map_err(|error| format!("커스텀 API 추가 헤더가 JSON 객체가 아닙니다: {error}"))?;
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in values {
        let Value::String(mut value) = value else {
            return Err(format!("커스텀 API 헤더 값은 문자열이어야 합니다: {name}"));
        };
        substitute_string(&mut value, replacements);
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| format!("커스텀 API 헤더 이름이 잘못되었습니다: {error}"))?;
        let value = reqwest::header::HeaderValue::from_str(&value)
            .map_err(|error| format!("커스텀 API 헤더 값이 잘못되었습니다: {error}"))?;
        headers.insert(name, value);
    }
    Ok(headers)
}

fn substitute_string(text: &mut String, replacements: &[(&str, &str)]) {
    for (placeholder, replacement) in replacements {
        if text.contains(placeholder) {
            *text = text.replace(placeholder, replacement);
        }
    }
}

fn substitute_json_strings(value: &mut Value, replacements: &[(&str, &str)]) {
    match value {
        Value::String(text) => substitute_string(text, replacements),
        Value::Array(values) => {
            for value in values {
                substitute_json_strings(value, replacements);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                substitute_json_strings(value, replacements);
            }
        }
        _ => {}
    }
}

fn extract_translation(body: String, configured_path: &str) -> TranslationResult {
    let path = configured_path.trim();
    if path.is_empty() {
        return Ok(body);
    }

    let mut value: Value =
        serde_json::from_str(&body).map_err(|error| TranslationError::Parse(error.to_string()))?;
    let selected = if path.starts_with('/') {
        value.pointer_mut(path)
    } else {
        path.split('.')
            .filter(|segment| !segment.is_empty())
            .try_fold(&mut value, |value, segment| match value {
                Value::Array(values) => values.get_mut(segment.parse::<usize>().ok()?),
                Value::Object(values) => values.get_mut(segment),
                _ => None,
            })
    };

    match selected.map(Value::take) {
        Some(Value::String(translation)) => Ok(translation),
        _ => Err(TranslationError::Parse(format!(
            "커스텀 API 응답 경로에서 문자열 번역 결과를 찾을 수 없습니다: {path}"
        ))),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/translation/custom.rs"]
mod tests;

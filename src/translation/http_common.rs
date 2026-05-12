use std::sync::OnceLock;
use std::time::Duration;
use super::TranslationError;

static SHARED_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub const LLM_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

pub fn shared_client() -> reqwest::Client {
    SHARED_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .connect_timeout(CONNECT_TIMEOUT)
                .build()
                .unwrap_or_else(|e| {
                    tracing::warn!("reqwest 클라이언트 빌드 실패, 기본값 사용: {}", e);
                    reqwest::Client::new()
                })
        })
        .clone()
}

pub async fn send_and_read_body(
    response: reqwest::Response,
) -> Result<String, TranslationError> {
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| TranslationError::Network(e.to_string()))?;

    if !status.is_success() {
        return Err(TranslationError::Api {
            code: status.as_u16(),
            message: body,
        });
    }

    Ok(body)
}

pub fn validate_not_empty(text: &str) -> Result<(), TranslationError> {
    if text.is_empty() {
        return Err(TranslationError::EmptyText);
    }
    Ok(())
}

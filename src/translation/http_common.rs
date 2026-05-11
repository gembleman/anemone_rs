use std::sync::OnceLock;
use super::{TranslationError, TranslationResult};

static SHARED_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

pub fn shared_client() -> reqwest::Client {
    SHARED_CLIENT
        .get_or_init(|| reqwest::Client::new())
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

pub fn block_on_async<F, Fut>(f: F) -> TranslationResult
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = TranslationResult>,
{
    let rt = tokio::runtime::Runtime::new()
        .map_err(|e| TranslationError::Engine(format!("런타임 생성 실패: {}", e)))?;
    rt.block_on(f())
}

use std::sync::atomic::{AtomicU64, Ordering};

use super::Language;
use super::{TranslationError, TranslationResult};

pub(crate) const DISPLAY_NAME: &str = "서버 엔진";
const UNAVAILABLE: &str =
    "이 빌드에는 서버 엔진이 들어 있지 않습니다. 다른 번역 엔진을 선택해 주세요.";

static NEXT_CALL_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
#[allow(dead_code)]
pub struct ServerEngineCallParams {
    pub base_url: String,
    pub api_token: String,
}

impl ServerEngineCallParams {
    pub fn validate(&self) -> Result<(), String> {
        Err(UNAVAILABLE.to_string())
    }
}

pub(crate) fn current_engine_name(_name: &str) -> Option<&'static str> {
    None
}

pub(crate) fn rename_former_keys(_table: &mut toml::Table) {}

pub fn default_base_url() -> &'static str {
    ""
}

pub(crate) fn next_request_id() -> u64 {
    NEXT_CALL_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) async fn translate_async_with_client_for_request(
    _client: &reqwest::Client,
    _text: &str,
    _source: Language,
    _target: Language,
    _params: &ServerEngineCallParams,
    _request_id: u64,
) -> TranslationResult {
    Err(TranslationError::Engine(UNAVAILABLE.to_string()))
}

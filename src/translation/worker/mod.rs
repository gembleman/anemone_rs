mod dispatch;
mod state;
mod translate;

use std::sync::Arc;

use thiserror::Error;

use super::PreparedJob;
pub(super) use crate::sync_util::lock_or_recover;
pub(crate) use state::{CompletionNotifier, TargetId};

pub(crate) use dispatch::TranslationDispatch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TranslationRequestError {
    #[error("번역 워커가 종료되어 요청을 받을 수 없습니다.")]
    WorkerUnavailable,
}

#[derive(Debug, Clone)]
pub struct TranslationRequest {
    pub id: u64,
    pub text: Arc<str>,
    pub job: PreparedJob,
}

#[derive(Debug, Clone)]
pub struct TranslationResponse {
    pub result: super::TranslationResult,
    pub cache_engine_id: Option<String>,
}

#[cfg(test)]
#[path = "../../../tests/unit/translation/worker/dispatch.rs"]
mod dispatch_tests;

#[cfg(test)]
#[path = "../../../tests/unit/translation/worker/translate.rs"]
mod translate_tests;

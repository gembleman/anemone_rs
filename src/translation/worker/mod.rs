mod dispatch;
mod state;
mod translate;

use std::sync::{Mutex, MutexGuard};

use std::sync::Arc;

use thiserror::Error;

use super::PreparedJob;
pub(crate) use state::{CompletionNotifier, TargetId};

pub(crate) use dispatch::TranslationDispatch;

pub(super) fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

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
}

#[cfg(test)]
#[path = "../../../tests/unit/translation/worker/dispatch.rs"]
mod dispatch_tests;

#[cfg(test)]
#[path = "../../../tests/unit/translation/worker/translate.rs"]
mod translate_tests;

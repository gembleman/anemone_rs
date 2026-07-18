use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::constants::MAX_RESPONSE_STORAGE;
use secrecy::{ExposeSecret, SecretString};
use thiserror::Error;
use tokio::sync::{Semaphore, watch};

use super::custom::CustomApiCallParams;
use super::llm::{LlmCallParams, LlmProvider};
use super::{Language, TranslationEngine, TranslationError, TranslationResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TranslationRequestError {
    #[error("번역 워커가 종료되어 요청을 받을 수 없습니다.")]
    WorkerUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeepLStrategy {
    #[default]
    Failover,
    RoundRobin,
}

#[derive(Clone, Default)]
pub enum EngineCredentials {
    #[default]
    None,
    DeepL {
        keys: Vec<SecretString>,
        strategy: DeepLStrategy,
    },
    Papago {
        client_id: SecretString,
        client_secret: SecretString,
    },
    Llm(LlmCallParams),
    Custom(CustomApiCallParams),
}

impl std::fmt::Debug for EngineCredentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => formatter.write_str("None"),
            Self::DeepL { keys, strategy } => formatter
                .debug_struct("DeepL")
                .field("key_count", &keys.len())
                .field("strategy", strategy)
                .finish(),
            Self::Papago { .. } => formatter.write_str("Papago(<redacted>)"),
            Self::Llm(parameters) => formatter
                .debug_struct("Llm")
                .field("provider", &parameters.provider)
                .field("model", &parameters.effective_model())
                .finish(),
            Self::Custom(_) => formatter.write_str("Custom(<redacted>)"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TranslationRequest {
    pub id: u64,
    pub text: Arc<str>,
    pub engine: TranslationEngine,
    pub source_lang: Language,
    pub target_lang: Language,
    pub credentials: EngineCredentials,
}

#[derive(Debug, Clone)]
pub struct TranslationResponse {
    pub result: TranslationResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TargetId(usize);

impl TargetId {
    pub(crate) const fn new(raw: usize) -> Self {
        Self(raw)
    }

    pub(crate) const fn get(self) -> usize {
        self.0
    }
}

pub(crate) trait CompletionNotifier: Send + Sync {
    fn notify(&self, target: TargetId, request_id: u64) -> Result<(), String>;
}

struct DispatchJob {
    target: TargetId,
    req: TranslationRequest,
    route: Arc<RouteSlot>,
    cancellation: watch::Receiver<u64>,
}

struct RouteSlot {
    latest_id: Arc<AtomicU64>,
    cancellation: watch::Sender<u64>,
}

impl RouteSlot {
    fn new() -> Self {
        let (cancellation, _) = watch::channel(0);
        Self {
            latest_id: Arc::new(AtomicU64::new(0)),
            cancellation,
        }
    }

    fn set_latest(&self, id: u64) -> watch::Receiver<u64> {
        self.latest_id.store(id, Ordering::Release);
        self.cancellation.send_replace(id);
        self.cancellation.subscribe()
    }

    fn cancel(&self) {
        self.latest_id.store(0, Ordering::Release);
        self.cancellation.send_replace(0);
    }
}

struct DispatchState {
    next_id: u64,
    pending: VecDeque<PendingEntry>,
}

struct PendingEntry {
    req_id: u64,
    target: TargetId,
    response: TranslationResponse,
}

impl DispatchState {
    fn new() -> Self {
        Self {
            next_id: 1,
            pending: VecDeque::new(),
        }
    }

    fn assign_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn push_response(&mut self, entry: PendingEntry) {
        self.pending.push_back(entry);
        if self.pending.len() > MAX_RESPONSE_STORAGE {
            let excess = self.pending.len() - MAX_RESPONSE_STORAGE;
            tracing::warn!(
                "응답 저장소가 최대 크기({})를 초과하여 {}개의 오래된 항목을 제거합니다",
                MAX_RESPONSE_STORAGE,
                excess
            );
            self.pending.drain(..excess);
        }
    }

    #[cfg(test)]
    fn take_response(&mut self, req_id: u64) -> Option<TranslationResponse> {
        let idx = self.pending.iter().position(|e| e.req_id == req_id)?;
        self.pending.remove(idx).map(|e| e.response)
    }

    fn take_response_for_target(&mut self, target: TargetId) -> Option<(u64, TranslationResponse)> {
        let idx = self
            .pending
            .iter()
            .position(|entry| entry.target == target)?;
        self.pending
            .remove(idx)
            .map(|entry| (entry.req_id, entry.response))
    }

    fn drop_response(&mut self, req_id: u64) {
        self.pending.retain(|entry| entry.req_id != req_id);
    }

    fn drop_target(&mut self, target: TargetId) {
        self.pending.retain(|entry| entry.target != target);
    }
}

struct DispatchShared {
    state: Mutex<DispatchState>,
    routes: Mutex<HashMap<usize, Arc<RouteSlot>>>,
    notifier: Arc<dyn CompletionNotifier>,
}

impl DispatchShared {
    fn new(notifier: Arc<dyn CompletionNotifier>) -> Self {
        Self {
            state: Mutex::new(DispatchState::new()),
            routes: Mutex::new(HashMap::new()),
            notifier,
        }
    }

    fn route(&self, target: TargetId) -> Arc<RouteSlot> {
        let mut routes = self.routes.lock().expect("routes poisoned");
        routes
            .entry(target.get())
            .or_insert_with(|| Arc::new(RouteSlot::new()))
            .clone()
    }

    #[cfg(test)]
    fn latest_atomic_lookup(&self, target: TargetId) -> Option<Arc<AtomicU64>> {
        let routes = self.routes.lock().expect("routes poisoned");
        routes
            .get(&target.get())
            .map(|route| route.latest_id.clone())
    }

    fn unregister(&self, target: TargetId) {
        let mut routes = self.routes.lock().expect("routes poisoned");
        if let Some(route) = routes.remove(&target.get()) {
            route.cancel();
        }
        let mut state = self.state.lock().expect("dispatch state poisoned");
        state.drop_target(target);
    }
}

pub struct TranslationDispatch {
    sender: Mutex<Option<Sender<DispatchJob>>>,
    shared: Arc<DispatchShared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl TranslationDispatch {
    pub(crate) fn spawn(notifier: Arc<dyn CompletionNotifier>) -> Self {
        let (tx, rx) = mpsc::channel::<DispatchJob>();
        let shared = Arc::new(DispatchShared::new(notifier));
        let worker_shared = shared.clone();

        let handle = thread::spawn(move || {
            Self::worker_thread(rx, worker_shared);
        });

        Self {
            sender: Mutex::new(Some(tx)),
            shared,
            worker: Mutex::new(Some(handle)),
        }
    }

    pub(crate) fn shutdown(&self) {
        {
            let mut s = self.sender.lock().expect("dispatch sender poisoned");
            *s = None;
        }
        let handle = {
            let mut w = self.worker.lock().expect("dispatch worker poisoned");
            w.take()
        };
        if let Some(handle) = handle {
            let start = std::time::Instant::now();
            const MAX_WAIT: Duration = Duration::from_millis(2000);
            while !handle.is_finished() && start.elapsed() < MAX_WAIT {
                std::thread::sleep(Duration::from_millis(10));
            }
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                tracing::warn!(
                    "translation worker did not finish in {MAX_WAIT:?}, leaving detached"
                );
            }
        }
    }

    pub(crate) fn request(
        &self,
        target: TargetId,
        mut req: TranslationRequest,
    ) -> Result<u64, TranslationRequestError> {
        let id = {
            let mut st = self.shared.state.lock().expect("dispatch state poisoned");
            st.assign_id()
        };
        req.id = id;

        let route = self.shared.route(target);
        let cancellation = route.set_latest(id);

        let send_result = {
            let s = self.sender.lock().expect("dispatch sender poisoned");
            match s.as_ref() {
                Some(tx) => tx.send(DispatchJob {
                    target,
                    req,
                    route: route.clone(),
                    cancellation,
                }),
                None => {
                    if route
                        .latest_id
                        .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                    {
                        route.cancellation.send_replace(0);
                    }
                    return Err(TranslationRequestError::WorkerUnavailable);
                }
            }
        };
        if let Err(error) = send_result {
            if route
                .latest_id
                .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                route.cancellation.send_replace(0);
            }
            tracing::error!("Failed to send translation request: {error}");
            return Err(TranslationRequestError::WorkerUnavailable);
        }

        Ok(id)
    }

    #[cfg(test)]
    pub(crate) fn take_response(&self, req_id: u64) -> Option<TranslationResponse> {
        let mut st = self.shared.state.lock().expect("dispatch state poisoned");
        st.take_response(req_id)
    }

    pub(crate) fn take_response_for_target(
        &self,
        target: TargetId,
    ) -> Option<(u64, TranslationResponse)> {
        let mut st = self.shared.state.lock().expect("dispatch state poisoned");
        st.take_response_for_target(target)
    }

    pub(crate) fn unregister(&self, target: TargetId) {
        self.shared.unregister(target);
    }

    pub(crate) fn cancel(&self, target: TargetId) {
        self.shared.unregister(target);
    }

    fn worker_thread(rx: Receiver<DispatchJob>, shared: Arc<DispatchShared>) {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                tracing::error!("Failed to create tokio runtime: {}", e);
                return;
            }
        };

        let client = super::http_common::shared_client();
        let http_limit = Arc::new(Semaphore::new(4));

        while let Ok(job) = rx.recv() {
            if job.route.latest_id.load(Ordering::Acquire) != job.req.id {
                tracing::debug!("요청 #{} 폐기 (더 최신 요청 존재)", job.req.id);
                continue;
            }

            let task_shared = shared.clone();
            let task_client = client.clone();
            let task_limit = http_limit.clone();
            rt.spawn(async move {
                Self::run_job(job, task_shared, task_client, task_limit).await;
            });
        }

        rt.shutdown_timeout(Duration::from_secs(2));
    }

    async fn run_job(
        job: DispatchJob,
        shared: Arc<DispatchShared>,
        client: reqwest::Client,
        http_limit: Arc<Semaphore>,
    ) {
        let DispatchJob {
            target,
            req,
            route,
            mut cancellation,
        } = job;

        let translate = async {
            let _permit = if req.engine == TranslationEngine::EzTrans {
                None
            } else {
                match http_limit.acquire_owned().await {
                    Ok(permit) => Some(permit),
                    Err(_) => return Err(TranslationError::Engine("HTTP 스케줄러 종료".into())),
                }
            };
            Self::translate_async(&req, &client).await
        };

        let result = tokio::select! {
            result = translate => result,
            () = Self::wait_until_superseded(&mut cancellation, req.id) => {
                tracing::debug!("실행 중 요청 #{} 취소 (최신 요청/등록 해제)", req.id);
                return;
            }
        };

        Self::route_response(&shared, target, &route, req.id, result);
    }

    async fn wait_until_superseded(cancellation: &mut watch::Receiver<u64>, req_id: u64) {
        loop {
            if *cancellation.borrow() != req_id {
                return;
            }
            if cancellation.changed().await.is_err() {
                return;
            }
        }
    }

    fn route_response(
        shared: &DispatchShared,
        target: TargetId,
        route: &Arc<RouteSlot>,
        req_id: u64,
        result: TranslationResult,
    ) {
        let routes = shared.routes.lock().expect("routes poisoned");
        let Some(current) = routes.get(&target.get()) else {
            tracing::debug!("응답 #{} 폐기 (대상 등록 해제)", req_id);
            return;
        };
        if !Arc::ptr_eq(current, route) || route.latest_id.load(Ordering::Acquire) != req_id {
            tracing::debug!("응답 #{} 폐기 (stale 등록 세대/요청)", req_id);
            return;
        }

        {
            let mut state = shared.state.lock().expect("dispatch state poisoned");
            state.push_response(PendingEntry {
                req_id,
                target,
                response: TranslationResponse { result },
            });
        }

        if let Err(error) = shared.notifier.notify(target, req_id) {
            let mut state = shared.state.lock().expect("dispatch state poisoned");
            state.drop_response(req_id);
            tracing::warn!("번역 완료 통지 실패 (#{}): {}", req_id, error);
        }
        drop(routes);
    }

    const MAX_RETRIES: u32 = 3;
    const INITIAL_BACKOFF_MS: u64 = 500;

    async fn translate_deepl_multi_key(
        client: &reqwest::Client,
        text: &str,
        source: Language,
        target: Language,
        keys: &[SecretString],
        strategy: DeepLStrategy,
    ) -> TranslationResult {
        if keys.is_empty() || keys.iter().all(|key| key.expose_secret().is_empty()) {
            return Err(TranslationError::MissingApiKey);
        }

        let start = match strategy {
            DeepLStrategy::Failover => 0,
            DeepLStrategy::RoundRobin => {
                use std::sync::atomic::AtomicUsize;
                static COUNTER: AtomicUsize = AtomicUsize::new(0);
                COUNTER.fetch_add(1, Ordering::Relaxed) % keys.len()
            }
        };

        let mut last_err: Option<TranslationError> = None;
        for offset in 0..keys.len() {
            let idx = (start + offset) % keys.len();
            let key = &keys[idx];
            if key.expose_secret().is_empty() {
                continue;
            }
            match super::deepl::translate_async_with_client(client, text, source, target, key).await
            {
                Ok(s) => return Ok(s),
                Err(e) => {
                    if Self::deepl_should_fallback(&e) && offset + 1 < keys.len() {
                        tracing::warn!(
                            key_index = idx,
                            category = e.log_category(),
                            status_code = ?e.log_status_code(),
                            "DeepL key failed; trying fallback"
                        );
                        last_err = Some(e);
                        continue;
                    }
                    return Err(e);
                }
            }
        }

        Err(last_err.unwrap_or(TranslationError::MissingApiKey))
    }

    fn deepl_should_fallback(err: &TranslationError) -> bool {
        match err {
            TranslationError::Api { code, .. } | TranslationError::RateLimited { code, .. } => {
                matches!(code, 429 | 456 | 403)
            }
            _ => false,
        }
    }

    pub(crate) async fn translate_async(
        req: &TranslationRequest,
        client: &reqwest::Client,
    ) -> TranslationResult {
        let mut last_err = None;

        let length = req.text.chars().count();
        let max = req.engine.max_input_chars();
        if length > max {
            return Err(TranslationError::InputTooLong {
                engine: req.engine.to_str(),
                length,
                max,
            });
        }

        for attempt in 0..=Self::MAX_RETRIES {
            if attempt > 0 {
                let server_delay = Self::retry_delay(last_err.as_ref(), attempt);
                let jitter = Duration::from_millis(
                    (req.id.wrapping_mul(37).wrapping_add(attempt as u64 * 101)) % 251,
                );
                let delay = server_delay.saturating_add(jitter);
                tracing::warn!(
                    attempt,
                    max_retries = Self::MAX_RETRIES,
                    delay_ms = delay.as_millis(),
                    "translation retry scheduled"
                );
                tokio::time::sleep(delay).await;
            }

            match Self::translate_once(req, client).await {
                Ok(result) => return Ok(result),
                Err(e) => {
                    if e.is_retryable() && attempt < Self::MAX_RETRIES {
                        tracing::warn!(
                            category = e.log_category(),
                            status_code = ?e.log_status_code(),
                            "retryable translation failure"
                        );
                        last_err = Some(e);
                        continue;
                    }
                    return Err(e);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| TranslationError::Engine("알 수 없는 오류".to_string())))
    }

    fn retry_delay(error: Option<&TranslationError>, attempt: u32) -> Duration {
        error
            .and_then(TranslationError::retry_after)
            .unwrap_or_else(|| {
                Duration::from_millis(Self::INITIAL_BACKOFF_MS * 2u64.pow(attempt - 1))
            })
    }

    async fn translate_once(
        req: &TranslationRequest,
        client: &reqwest::Client,
    ) -> TranslationResult {
        match req.engine {
            TranslationEngine::EzTrans => {
                let text = Arc::clone(&req.text);
                let source = req.source_lang;
                let target = req.target_lang;

                match tokio::task::spawn_blocking(move || {
                    super::translate_with_eztrans(&text, source, target)
                })
                .await
                {
                    Ok(result) => result,
                    Err(e) => Err(TranslationError::Engine(format!(
                        "EzTrans 실행 오류: {}",
                        e
                    ))),
                }
            }
            TranslationEngine::Google => {
                super::google::translate_async_with_client(
                    client,
                    &req.text,
                    req.source_lang,
                    req.target_lang,
                )
                .await
            }
            TranslationEngine::DeepL => {
                let (keys, strategy) = match &req.credentials {
                    EngineCredentials::DeepL { keys, strategy } => (keys.as_slice(), *strategy),
                    _ => (&[][..], DeepLStrategy::Failover),
                };
                Self::translate_deepl_multi_key(
                    client,
                    &req.text,
                    req.source_lang,
                    req.target_lang,
                    keys,
                    strategy,
                )
                .await
            }
            TranslationEngine::Papago => {
                let empty = SecretString::default();
                let (client_id, client_secret) = match &req.credentials {
                    EngineCredentials::Papago {
                        client_id,
                        client_secret,
                    } => (client_id, client_secret),
                    _ => (&empty, &empty),
                };
                super::papago::translate_async_with_client(
                    client,
                    &req.text,
                    req.source_lang,
                    req.target_lang,
                    client_id,
                    client_secret,
                )
                .await
            }
            TranslationEngine::Llm => {
                let params = match &req.credentials {
                    EngineCredentials::Llm(p) => p,
                    _ => return Err(TranslationError::EngineNotInitialized("LLM")),
                };
                let result = match params.provider {
                    LlmProvider::OpenAi | LlmProvider::Grok | LlmProvider::OpenRouter => {
                        super::llm::openai_compat::translate_async_with_client(
                            client,
                            &req.text,
                            req.source_lang,
                            req.target_lang,
                            params,
                        )
                        .await
                    }
                    LlmProvider::Anthropic => {
                        super::llm::anthropic::translate_async_with_client(
                            client,
                            &req.text,
                            req.source_lang,
                            req.target_lang,
                            params,
                        )
                        .await
                    }
                    LlmProvider::Gemini => {
                        super::llm::gemini::translate_async_with_client(
                            client,
                            &req.text,
                            req.source_lang,
                            req.target_lang,
                            params,
                        )
                        .await
                    }
                };
                if let Ok(ref output) = result {
                    super::llm::usage::record(req.text.len(), output.len());
                }
                result
            }
            TranslationEngine::Custom => {
                let params = match &req.credentials {
                    EngineCredentials::Custom(params) => params,
                    _ => return Err(TranslationError::EngineNotInitialized("Custom API")),
                };
                super::custom::translate_async_with_client(
                    client,
                    &req.text,
                    req.source_lang,
                    req.target_lang,
                    params,
                )
                .await
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/translation/worker.rs"]
mod tests;

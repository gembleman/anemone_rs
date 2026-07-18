use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use isolang::Language;
use thiserror::Error;
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::constants::{MAX_RESPONSE_STORAGE, WM_TRANSLATION_COMPLETE};

use super::llm::{LlmCallParams, LlmProvider};
use super::{TranslationEngine, TranslationError, TranslationResult};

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
        keys: Vec<String>,
        strategy: DeepLStrategy,
    },
    Papago {
        client_id: String,
        client_secret: String,
    },
    Llm(LlmCallParams),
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

struct DispatchJob {
    hwnd_raw: usize,
    req: TranslationRequest,
}

struct DispatchState {
    next_id: u64,
    pending: VecDeque<PendingEntry>,
}

struct PendingEntry {
    req_id: u64,
    hwnd_raw: usize,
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

    fn take_response(&mut self, req_id: u64) -> Option<TranslationResponse> {
        let idx = self.pending.iter().position(|e| e.req_id == req_id)?;
        self.pending.remove(idx).map(|e| e.response)
    }

    fn drop_hwnd(&mut self, hwnd_raw: usize) {
        self.pending.retain(|e| e.hwnd_raw != hwnd_raw);
    }
}

struct DispatchShared {
    state: Mutex<DispatchState>,
    latest_snapshot: Mutex<HashMap<usize, std::sync::Arc<AtomicU64>>>,
}

impl DispatchShared {
    fn new() -> Self {
        Self {
            state: Mutex::new(DispatchState::new()),
            latest_snapshot: Mutex::new(HashMap::new()),
        }
    }

    fn latest_atomic(&self, hwnd_raw: usize) -> std::sync::Arc<AtomicU64> {
        let mut snap = self
            .latest_snapshot
            .lock()
            .expect("latest_snapshot poisoned");
        snap.entry(hwnd_raw)
            .or_insert_with(|| std::sync::Arc::new(AtomicU64::new(0)))
            .clone()
    }

    fn latest_atomic_lookup(&self, hwnd_raw: usize) -> Option<std::sync::Arc<AtomicU64>> {
        let snap = self
            .latest_snapshot
            .lock()
            .expect("latest_snapshot poisoned");
        snap.get(&hwnd_raw).cloned()
    }

    fn drop_latest_atomic(&self, hwnd_raw: usize) {
        let mut snap = self
            .latest_snapshot
            .lock()
            .expect("latest_snapshot poisoned");
        snap.remove(&hwnd_raw);
    }
}

pub struct TranslationDispatch {
    sender: Mutex<Option<Sender<DispatchJob>>>,
    shared: Arc<DispatchShared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

static DISPATCH: OnceLock<TranslationDispatch> = OnceLock::new();

pub fn dispatch() -> &'static TranslationDispatch {
    DISPATCH.get_or_init(TranslationDispatch::spawn)
}

pub fn take_response(req_id: u64) -> Option<TranslationResponse> {
    dispatch().take_response(req_id)
}

pub fn unregister_hwnd(hwnd: HWND) {
    dispatch().unregister_hwnd(hwnd);
}

pub fn shutdown() {
    if let Some(d) = DISPATCH.get() {
        d.shutdown();
    }
}

impl TranslationDispatch {
    fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<DispatchJob>();
        let shared = Arc::new(DispatchShared::new());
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

    fn shutdown(&self) {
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

    pub fn request(
        &self,
        hwnd: HWND,
        mut req: TranslationRequest,
    ) -> Result<u64, TranslationRequestError> {
        let hwnd_raw = hwnd.0 as usize;
        let id = {
            let mut st = self.shared.state.lock().expect("dispatch state poisoned");
            st.assign_id()
        };
        req.id = id;

        let latest = self.shared.latest_atomic(hwnd_raw);
        latest.store(id, Ordering::Release);

        let send_result = {
            let s = self.sender.lock().expect("dispatch sender poisoned");
            match s.as_ref() {
                Some(tx) => tx.send(DispatchJob { hwnd_raw, req }),
                None => {
                    let _ = latest.compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
                    return Err(TranslationRequestError::WorkerUnavailable);
                }
            }
        };
        if let Err(error) = send_result {
            let _ = latest.compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
            tracing::error!("Failed to send translation request: {error}");
            return Err(TranslationRequestError::WorkerUnavailable);
        }

        Ok(id)
    }

    pub fn take_response(&self, req_id: u64) -> Option<TranslationResponse> {
        let mut st = self.shared.state.lock().expect("dispatch state poisoned");
        st.take_response(req_id)
    }

    pub fn unregister_hwnd(&self, hwnd: HWND) {
        let hwnd_raw = hwnd.0 as usize;
        {
            let mut st = self.shared.state.lock().expect("dispatch state poisoned");
            st.drop_hwnd(hwnd_raw);
        }
        self.shared.drop_latest_atomic(hwnd_raw);
    }

    fn worker_thread(rx: Receiver<DispatchJob>, shared: Arc<DispatchShared>) {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                tracing::error!("Failed to create tokio runtime: {}", e);
                return;
            }
        };

        rt.block_on(async {
            let client = super::http_common::shared_client();

            while let Ok(job) = rx.recv() {
                let DispatchJob { hwnd_raw, req } = job;

                let latest = shared
                    .latest_atomic_lookup(hwnd_raw)
                    .map(|a| a.load(Ordering::Acquire))
                    .unwrap_or(0);
                if req.id < latest {
                    tracing::debug!("요청 #{} 폐기 (더 최신 요청 존재)", req.id);
                    continue;
                }

                let result = Self::translate_async(&req, &client).await;

                let latest = shared
                    .latest_atomic_lookup(hwnd_raw)
                    .map(|a| a.load(Ordering::Acquire))
                    .unwrap_or(0);
                if req.id < latest {
                    tracing::debug!("응답 #{} 폐기 (stale)", req.id);
                    continue;
                }

                if shared.latest_atomic_lookup(hwnd_raw).is_none() {
                    tracing::debug!("응답 #{} 폐기 (대상 hwnd 등록 해제)", req.id);
                    continue;
                }

                {
                    let mut st = shared.state.lock().expect("dispatch state poisoned");
                    st.push_response(PendingEntry {
                        req_id: req.id,
                        hwnd_raw,
                        response: TranslationResponse { result },
                    });
                }

                unsafe {
                    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
                    let _ = PostMessageW(
                        Some(hwnd),
                        WM_TRANSLATION_COMPLETE,
                        WPARAM(req.id as usize),
                        LPARAM(0),
                    );
                }
            }
        });
    }

    const MAX_RETRIES: u32 = 3;
    const INITIAL_BACKOFF_MS: u64 = 500;

    async fn translate_deepl_multi_key(
        client: &reqwest::Client,
        text: &str,
        source: Language,
        target: Language,
        keys: &[String],
        strategy: DeepLStrategy,
    ) -> TranslationResult {
        if keys.is_empty() || keys.iter().all(|k| k.is_empty()) {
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
            if key.is_empty() {
                continue;
            }
            match super::deepl::translate_async_with_client(client, text, source, target, key).await
            {
                Ok(s) => return Ok(s),
                Err(e) => {
                    if Self::deepl_should_fallback(&e) && offset + 1 < keys.len() {
                        tracing::warn!("DeepL 키 #{} 실패(폴백): {}", idx, e);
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
            TranslationError::Api { code, .. } => matches!(code, 429 | 456 | 403),
            _ => false,
        }
    }

    pub(crate) async fn translate_async(
        req: &TranslationRequest,
        client: &reqwest::Client,
    ) -> TranslationResult {
        let mut last_err = None;

        for attempt in 0..=Self::MAX_RETRIES {
            if attempt > 0 {
                let delay = Self::INITIAL_BACKOFF_MS * 2u64.pow(attempt - 1);
                tracing::warn!(
                    "번역 재시도 ({}/{}), {}ms 후...",
                    attempt,
                    Self::MAX_RETRIES,
                    delay
                );
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            }

            match Self::translate_once(req, client).await {
                Ok(result) => return Ok(result),
                Err(e) => {
                    if e.is_retryable() && attempt < Self::MAX_RETRIES {
                        tracing::warn!("재시도 가능한 에러: {}", e);
                        last_err = Some(e);
                        continue;
                    }
                    return Err(e);
                }
            }
        }

        Err(last_err.unwrap_or_else(|| TranslationError::Engine("알 수 없는 오류".to_string())))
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
                let (client_id, client_secret) = match &req.credentials {
                    EngineCredentials::Papago {
                        client_id,
                        client_secret,
                    } => (client_id.as_str(), client_secret.as_str()),
                    _ => ("", ""),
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
        }
    }
}

pub fn translate(
    hwnd: HWND,
    text: String,
    engine: TranslationEngine,
    source_lang: Language,
    target_lang: Language,
    credentials: EngineCredentials,
) -> Result<u64, TranslationRequestError> {
    dispatch().request(
        hwnd,
        TranslationRequest {
            id: 0,
            text: Arc::from(text),
            engine,
            source_lang,
            target_lang,
            credentials,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnected_worker_rejects_request_and_rolls_back_latest_id() {
        let (sender, receiver) = mpsc::channel();
        drop(receiver);
        let shared = Arc::new(DispatchShared::new());
        let dispatch = TranslationDispatch {
            sender: Mutex::new(Some(sender)),
            shared: shared.clone(),
            worker: Mutex::new(None),
        };

        let result = dispatch.request(
            HWND::default(),
            TranslationRequest {
                id: 0,
                text: Arc::from("source"),
                engine: TranslationEngine::Google,
                source_lang: Language::Jpn,
                target_lang: Language::Kor,
                credentials: EngineCredentials::None,
            },
        );

        assert_eq!(result, Err(TranslationRequestError::WorkerUnavailable));
        assert_eq!(
            shared
                .latest_atomic_lookup(0)
                .expect("request allocated a latest-id slot")
                .load(Ordering::Acquire),
            0
        );
    }
}

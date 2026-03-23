use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use isolang::Language;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::Foundation::{WPARAM, LPARAM};

use crate::constants::{MAX_RESPONSE_STORAGE, WM_TRANSLATION_COMPLETE};

use super::{TranslationEngine, TranslationError, TranslationResult};

#[derive(Debug, Clone)]
pub struct TranslationRequest {
    pub id: u64,
    pub text: String,
    pub engine: TranslationEngine,
    pub source_lang: Language,
    pub target_lang: Language,
    pub deepl_api_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TranslationResponse {
    pub id: u64,
    pub result: TranslationResult,
}

static RESPONSE_STORAGE: std::sync::OnceLock<Arc<Mutex<Vec<TranslationResponse>>>> =
    std::sync::OnceLock::new();

fn get_response_storage() -> Arc<Mutex<Vec<TranslationResponse>>> {
    RESPONSE_STORAGE
        .get_or_init(|| Arc::new(Mutex::new(Vec::new())))
        .clone()
}

pub fn store_response(response: TranslationResponse) {
    if let Ok(mut storage) = get_response_storage().lock() {
        storage.push(response);
        if storage.len() > MAX_RESPONSE_STORAGE {
            let excess = storage.len() - MAX_RESPONSE_STORAGE;
            tracing::warn!(
                "응답 저장소가 최대 크기({})를 초과하여 {}개의 오래된 항목을 제거합니다",
                MAX_RESPONSE_STORAGE,
                excess
            );
            storage.drain(..excess);
        }
    }
}

pub fn take_response(id: u64) -> Option<TranslationResponse> {
    if let Ok(mut storage) = get_response_storage().lock() {
        if let Some(pos) = storage.iter().position(|r| r.id == id) {
            return Some(storage.remove(pos));
        }
    }
    None
}

pub fn take_all_responses() -> Vec<TranslationResponse> {
    if let Ok(mut storage) = get_response_storage().lock() {
        std::mem::take(&mut *storage)
    } else {
        Vec::new()
    }
}

pub struct TranslationWorker {
    sender: Sender<TranslationRequest>,
    _handle: JoinHandle<()>,
    next_id: u64,
}

impl TranslationWorker {
    pub fn spawn(hwnd: HWND) -> Self {
        let (tx, rx) = mpsc::channel::<TranslationRequest>();

        let hwnd_raw = hwnd.0 as usize;

        let handle = thread::spawn(move || {
            Self::worker_thread(rx, hwnd_raw);
        });

        Self {
            sender: tx,
            _handle: handle,
            next_id: 1,
        }
    }

    fn worker_thread(rx: Receiver<TranslationRequest>, hwnd_raw: usize) {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                tracing::error!("Failed to create tokio runtime: {}", e);
                return;
            }
        };

        rt.block_on(async {
            let client = super::http_common::shared_client();
            while let Ok(req) = rx.recv() {
                let result = Self::translate_async(&req, &client).await;

                let response = TranslationResponse {
                    id: req.id,
                    result,
                };

                store_response(response);

                unsafe {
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

    async fn translate_async(req: &TranslationRequest, client: &reqwest::Client) -> TranslationResult {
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

    async fn translate_once(req: &TranslationRequest, client: &reqwest::Client) -> TranslationResult {
        match req.engine {
            TranslationEngine::EzTrans => {
                let text = req.text.clone();
                let source = req.source_lang;
                let target = req.target_lang;

                match tokio::task::spawn_blocking(move || {
                    super::translate_with_eztrans(&text, source, target)
                })
                .await
                {
                    Ok(result) => result,
                    Err(e) => Err(TranslationError::Engine(format!("EzTrans 실행 오류: {}", e))),
                }
            }
            TranslationEngine::Google => {
                super::google::translate_async_with_client(client, &req.text, req.source_lang, req.target_lang).await
            }
            TranslationEngine::DeepL => {
                let api_key = req.deepl_api_key.as_deref().unwrap_or("");
                super::deepl::translate_async_with_client(client, &req.text, req.source_lang, req.target_lang, api_key)
                    .await
            }
        }
    }

    pub fn request(&mut self, req: TranslationRequest) -> u64 {
        let id = self.next_id;
        self.next_id += 1;

        let mut request = req;
        request.id = id;

        if let Err(e) = self.sender.send(request) {
            tracing::error!("Failed to send translation request: {}", e);
        }

        id
    }

    pub fn translate(
        &mut self,
        text: String,
        engine: TranslationEngine,
        source_lang: Language,
        target_lang: Language,
        deepl_api_key: Option<String>,
    ) -> u64 {
        self.request(TranslationRequest {
            id: 0,
            text,
            engine,
            source_lang,
            target_lang,
            deepl_api_key,
        })
    }
}

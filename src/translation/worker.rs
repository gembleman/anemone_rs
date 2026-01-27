use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use isolang::Language;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::Win32::Foundation::{WPARAM, LPARAM};

use super::{TranslationEngine, TranslationResult};

pub const WM_TRANSLATION_COMPLETE: u32 = 0x0400 + 100;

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
    #[allow(dead_code)]
    handle: JoinHandle<()>,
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
            handle,
            next_id: 1,
        }
    }

    fn worker_thread(rx: Receiver<TranslationRequest>, hwnd_raw: usize) {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("Failed to create tokio runtime: {}", e);
                return;
            }
        };

        rt.block_on(async {
            while let Ok(req) = rx.recv() {
                let result = Self::translate_async(&req).await;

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

    async fn translate_async(req: &TranslationRequest) -> TranslationResult {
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
                    Err(e) => TranslationResult::Error(format!("EzTrans 실행 오류: {}", e)),
                }
            }
            TranslationEngine::Google => {
                super::google::translate_async(&req.text, req.source_lang, req.target_lang).await
            }
            TranslationEngine::DeepL => {
                let api_key = req.deepl_api_key.as_deref().unwrap_or("");
                super::deepl::translate_async(&req.text, req.source_lang, req.target_lang, api_key)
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
            eprintln!("Failed to send translation request: {}", e);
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

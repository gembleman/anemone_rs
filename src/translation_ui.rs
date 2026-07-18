use std::sync::{Arc, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::constants::WM_TRANSLATION_COMPLETE;
use crate::translation::worker::{
    CompletionNotifier, EngineCredentials, TargetId, TranslationDispatch, TranslationRequest,
    TranslationRequestError, TranslationResponse,
};
use crate::translation::{Language, TranslationEngine};

struct WindowMessageNotifier;

impl CompletionNotifier for WindowMessageNotifier {
    fn notify(&self, target: TargetId, request_id: u64) -> Result<(), String> {
        let hwnd = HWND(target.get() as *mut std::ffi::c_void);
        unsafe {
            PostMessageW(
                Some(hwnd),
                WM_TRANSLATION_COMPLETE,
                WPARAM(request_id as usize),
                LPARAM(0),
            )
        }
        .map_err(|error| error.to_string())
    }
}

static DISPATCH: OnceLock<TranslationDispatch> = OnceLock::new();

fn dispatch() -> &'static TranslationDispatch {
    DISPATCH.get_or_init(|| TranslationDispatch::spawn(Arc::new(WindowMessageNotifier)))
}

fn target(hwnd: HWND) -> TargetId {
    TargetId::new(hwnd.0 as usize)
}

pub(crate) fn request_translation(
    hwnd: HWND,
    text: String,
    engine: TranslationEngine,
    source_lang: Language,
    target_lang: Language,
    credentials: EngineCredentials,
) -> Result<u64, TranslationRequestError> {
    dispatch().request(
        target(hwnd),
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

pub(crate) fn take_response(request_id: u64) -> Option<TranslationResponse> {
    dispatch().take_response(request_id)
}

pub(crate) fn unregister_translation_hwnd(hwnd: HWND) {
    dispatch().unregister(target(hwnd));
}

pub(crate) fn cancel_translation(hwnd: HWND) {
    dispatch().cancel(target(hwnd));
}

pub(crate) fn shutdown() {
    if let Some(dispatch) = DISPATCH.get() {
        dispatch.shutdown();
    }
}

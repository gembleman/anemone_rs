use std::sync::Arc;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::constants::WM_TRANSLATION_COMPLETE;
use crate::translation::PreparedJob;
use crate::translation::worker::{
    CompletionNotifier, TargetId, TranslationDispatch, TranslationRequest, TranslationRequestError,
    TranslationResponse,
};

struct WindowMessageNotifier;

impl CompletionNotifier for WindowMessageNotifier {
    fn notify(&self, target: TargetId, _request_id: u64) -> Result<(), String> {
        let hwnd = HWND(target.get() as *mut std::ffi::c_void);
        unsafe { PostMessageW(Some(hwnd), WM_TRANSLATION_COMPLETE, WPARAM(0), LPARAM(0)) }
            .map_err(|error| error.to_string())
    }
}

fn target(hwnd: HWND) -> TargetId {
    TargetId::new(hwnd.0 as usize)
}

pub(crate) struct GuiTranslationHost {
    _service: crate::translation::TranslationService,
    dispatch: TranslationDispatch,
}

impl GuiTranslationHost {
    pub(crate) fn new(service: crate::translation::TranslationService) -> Self {
        let http_client = service.http_client();
        Self {
            _service: service,
            dispatch: TranslationDispatch::spawn(Arc::new(WindowMessageNotifier), http_client),
        }
    }

    pub(crate) fn request(
        &self,
        hwnd: HWND,
        text: Arc<str>,
        job: PreparedJob,
    ) -> Result<u64, TranslationRequestError> {
        self.dispatch
            .request(target(hwnd), TranslationRequest { id: 0, text, job })
    }

    pub(crate) fn take_response(&self, hwnd: HWND) -> Option<(u64, TranslationResponse)> {
        self.dispatch.take_response_for_target(target(hwnd))
    }

    pub(crate) fn unregister(&self, hwnd: HWND) {
        self.dispatch.unregister(target(hwnd));
    }

    pub(crate) fn cancel(&self, hwnd: HWND) {
        self.dispatch.cancel(target(hwnd));
    }

    pub(crate) fn shutdown(&self) {
        self.dispatch.shutdown();
    }
}

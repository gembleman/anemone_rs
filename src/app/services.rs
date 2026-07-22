use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::file_trans::FileTranslationSupervisor;
use crate::translation::worker::{
    CompletionNotifier, TargetId, TranslationDispatch, TranslationRequest, TranslationRequestError,
    TranslationResponse,
};
use crate::translation::{PreparedJob, TranslationService};

use super::messages::WM_TRANSLATION_COMPLETE;
use super::translation_cache::TranslationCacheStore;

pub(crate) struct AppServices {
    pub translation_ui: Rc<GuiTranslationHost>,
    pub file_translation: Rc<FileTranslationSupervisor>,
    pub translation_cache: Rc<TranslationCacheStore>,
}

impl AppServices {
    pub fn new() -> Self {
        let translation = TranslationService::new();
        let http_client = translation.http_client();
        let translation_ui = Rc::new(GuiTranslationHost::new(http_client.clone()));
        let file_translation = Rc::new(FileTranslationSupervisor::with_http_client(http_client));
        let translation_cache =
            Rc::new(TranslationCacheStore::open(&crate::runtime::cache_db_file()));
        Self {
            translation_ui,
            file_translation,
            translation_cache,
        }
    }

    pub fn shutdown(&self) {
        self.translation_ui.shutdown();
        let report = self.file_translation.shutdown(Duration::from_secs(2));
        if report.detached > 0 {
            tracing::warn!(
                detached_tasks = report.detached,
                "file translation tasks exceeded shutdown grace"
            );
        }
    }
}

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
    dispatch: TranslationDispatch,
}

impl GuiTranslationHost {
    fn new(http_client: reqwest::Client) -> Self {
        Self {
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

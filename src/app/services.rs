use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::PostMessageW};

use crate::file_trans::FileTranslationSupervisor;
use crate::hook::HookWorker;
use crate::translation::worker::{
    CompletionNotifier, TargetId, TranslationDispatch, TranslationRequest, TranslationRequestError,
    TranslationResponse,
};
use crate::translation::{PreparedJob, TranslationService};
use crate::update::worker::{
    CheckTrigger, UpdateOutcome, UpdateRequest, UpdateRequestError, UpdateWorker,
};

use super::backlog::BACKLOG_EXPORTS;
use super::config_save::ConfigSaveWorker;
use super::messages::{
    WM_APP_HOOK_STATE, WM_TRANSLATION_COMPLETE, WM_UPDATE_PROGRESS, WM_UPDATE_RESULT,
};
use super::translation_cache::TranslationCacheStore;

const PENDING_WRITES_SHUTDOWN_LIMIT: Duration = Duration::from_secs(5);

pub(crate) struct AppServices {
    pub translation_ui: Rc<GuiTranslationHost>,
    pub file_translation: Rc<FileTranslationSupervisor>,
    pub translation_cache: Rc<TranslationCacheStore>,
    pub update: Rc<UpdateWorker>,
    pub hook: Rc<HookWorker>,
    pub(super) config_save: ConfigSaveWorker,
}

impl AppServices {
    pub fn new(hwnd: HWND) -> Self {
        let translation = TranslationService::new();
        let http_client = translation.http_client();
        let translation_ui = Rc::new(GuiTranslationHost::new(http_client.clone()));
        let file_translation = Rc::new(FileTranslationSupervisor::with_http_client(http_client));
        let translation_cache =
            Rc::new(TranslationCacheStore::open(&crate::runtime::cache_db_file()));
        let update = Rc::new(UpdateWorker::spawn(
            hwnd,
            WM_UPDATE_RESULT,
            WM_UPDATE_PROGRESS,
        ));
        let hook = Rc::new(HookWorker::spawn(hwnd, WM_APP_HOOK_STATE));
        let config_save = ConfigSaveWorker::spawn();
        Self {
            translation_ui,
            file_translation,
            translation_cache,
            update,
            hook,
            config_save,
        }
    }

    pub fn shutdown(&self) {
        let cache_flushed = self.translation_cache.flush();
        self.config_save.shutdown();
        self.translation_ui.shutdown();
        let report = self.file_translation.shutdown(Duration::from_secs(2));
        if report.detached > 0 {
            tracing::warn!(
                detached_tasks = report.detached,
                "file translation tasks exceeded shutdown grace"
            );
        }
        self.update.shutdown();
        self.hook.shutdown();
        let deadline = Instant::now() + PENDING_WRITES_SHUTDOWN_LIMIT;
        let unfinished = BACKLOG_EXPORTS.wait(PENDING_WRITES_SHUTDOWN_LIMIT);
        if unfinished > 0 {
            tracing::warn!(unfinished, "backlog export exceeded shutdown grace");
        }
        if let Some(cache_flushed) = cache_flushed
            && let Err(error) =
                cache_flushed.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            tracing::warn!("translation cache writes did not finish before shutdown: {error}");
        }
    }
}

impl AppServices {
    pub(crate) fn request_update_check(
        &self,
        current: crate::update::Version,
        trigger: CheckTrigger,
    ) -> Result<(), UpdateRequestError> {
        self.update
            .request(UpdateRequest::Check { current, trigger })
    }

    pub(crate) fn request_update_download(
        &self,
        update: crate::update::AvailableUpdate,
        destination: std::path::PathBuf,
    ) -> Result<(), UpdateRequestError> {
        self.update.request(UpdateRequest::Download {
            update,
            destination,
        })
    }

    pub(crate) fn drain_update_results(&self) -> Vec<UpdateOutcome> {
        self.update.drain_results()
    }

    pub(crate) fn update_download_progress(&self) -> crate::update::download::DownloadProgress {
        self.update.progress()
    }
}

struct WindowMessageNotifier;

impl CompletionNotifier for WindowMessageNotifier {
    fn notify(&self, target: TargetId, _request_id: u64) -> Result<(), String> {
        let hwnd = target.get() as *mut std::ffi::c_void;
        unsafe {
            if PostMessageW(hwnd, WM_TRANSLATION_COMPLETE, 0, 0) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        Ok(())
    }
}

fn target(hwnd: HWND) -> TargetId {
    TargetId::new(hwnd as usize)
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

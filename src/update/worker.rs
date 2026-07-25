use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::check::UpdateCheck;
use super::download::{DownloadProgress, StagedUpdate};
use super::{AvailableUpdate, UpdateError, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckTrigger {
    Auto,
    Manual,
}

pub(crate) enum UpdateRequest {
    Check {
        current: Version,
        trigger: CheckTrigger,
    },
    Download {
        update: AvailableUpdate,
        destination: PathBuf,
    },
}

pub(crate) enum UpdateOutcome {
    Check {
        result: Result<UpdateCheck, UpdateError>,
        trigger: CheckTrigger,
    },
    Download(Result<StagedUpdate, UpdateError>),
}

type ResultSlot = Arc<Mutex<Vec<UpdateOutcome>>>;

#[derive(Debug)]
pub(crate) struct ProgressSlot {
    received: AtomicU64,
    total: AtomicU64,
}

const TOTAL_UNKNOWN: u64 = u64::MAX;

impl ProgressSlot {
    fn new() -> Self {
        Self {
            received: AtomicU64::new(0),
            total: AtomicU64::new(TOTAL_UNKNOWN),
        }
    }

    fn store(&self, progress: DownloadProgress) {
        self.total
            .store(progress.total.unwrap_or(TOTAL_UNKNOWN), Ordering::Relaxed);
        self.received.store(progress.received, Ordering::Relaxed);
    }

    pub(crate) fn load(&self) -> DownloadProgress {
        let total = match self.total.load(Ordering::Relaxed) {
            TOTAL_UNKNOWN => None,
            value => Some(value),
        };
        DownloadProgress {
            received: self.received.load(Ordering::Relaxed),
            total,
        }
    }

    fn reset(&self) {
        self.received.store(0, Ordering::Relaxed);
        self.total.store(TOTAL_UNKNOWN, Ordering::Relaxed);
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum UpdateRequestError {
    #[error("업데이트 워커가 종료되어 요청을 받을 수 없습니다.")]
    WorkerUnavailable,
}

pub(crate) struct UpdateWorker {
    sender: Mutex<Option<Sender<UpdateRequest>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    results: ResultSlot,
    progress: Arc<ProgressSlot>,
}

impl UpdateWorker {
    pub(crate) fn spawn(hwnd: HWND, message: u32, progress_message: u32) -> Self {
        let (tx, rx) = mpsc::channel::<UpdateRequest>();
        let results: ResultSlot = Arc::new(Mutex::new(Vec::new()));
        let worker_results = results.clone();
        let progress = Arc::new(ProgressSlot::new());
        let worker_progress = progress.clone();
        let hwnd_raw = hwnd.0 as usize;

        let handle = thread::Builder::new()
            .name("anemone-update".to_string())
            .spawn(move || {
                Self::worker_thread(
                    rx,
                    worker_results,
                    worker_progress,
                    hwnd_raw,
                    message,
                    progress_message,
                );
            })
            .map_err(|error| {
                tracing::error!("업데이트 워커 스레드를 시작하지 못했습니다: {error}");
            })
            .ok();

        Self {
            sender: Mutex::new(Some(tx)),
            handle: Mutex::new(handle),
            results,
            progress,
        }
    }

    pub(crate) fn progress(&self) -> DownloadProgress {
        self.progress.load()
    }

    pub(crate) fn request(&self, request: UpdateRequest) -> Result<(), UpdateRequestError> {
        let sender = self.sender.lock().expect("update sender poisoned");
        match sender.as_ref() {
            Some(tx) => tx
                .send(request)
                .map_err(|_| UpdateRequestError::WorkerUnavailable),
            None => Err(UpdateRequestError::WorkerUnavailable),
        }
    }

    pub(crate) fn drain_results(&self) -> Vec<UpdateOutcome> {
        let mut results = self.results.lock().expect("update results poisoned");
        std::mem::take(&mut *results)
    }

    pub(crate) fn shutdown(&self) {
        {
            let mut sender = self.sender.lock().expect("update sender poisoned");
            *sender = None;
        }
        let handle = {
            let mut handle = self.handle.lock().expect("update worker handle poisoned");
            handle.take()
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
                tracing::warn!("update worker did not finish in {MAX_WAIT:?}, leaving detached");
            }
        }
    }

    fn worker_thread(
        rx: Receiver<UpdateRequest>,
        results: ResultSlot,
        progress: Arc<ProgressSlot>,
        hwnd_raw: usize,
        message: u32,
        progress_message: u32,
    ) {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(error) => {
                tracing::error!("업데이트 워커의 tokio 런타임을 만들지 못했습니다: {error}");
                return;
            }
        };

        while let Ok(request) = rx.recv() {
            let outcome = rt.block_on(Self::handle_request(
                request,
                &progress,
                hwnd_raw,
                progress_message,
            ));
            {
                let mut results = results.lock().expect("update results poisoned");
                results.push(outcome);
            }
            Self::notify(hwnd_raw, message);
        }
    }

    async fn handle_request(
        request: UpdateRequest,
        progress: &ProgressSlot,
        hwnd_raw: usize,
        progress_message: u32,
    ) -> UpdateOutcome {
        match request {
            UpdateRequest::Check { current, trigger } => UpdateOutcome::Check {
                result: super::check::fetch_latest(&current).await,
                trigger,
            },
            UpdateRequest::Download {
                update,
                destination,
            } => {
                progress.reset();
                const NOTIFY_INTERVAL: Duration = Duration::from_millis(100);
                let mut last_notify: Option<std::time::Instant> = None;
                let on_progress = |value: super::download::DownloadProgress| {
                    progress.store(value);
                    let now = std::time::Instant::now();
                    let due = last_notify
                        .is_none_or(|previous| now.duration_since(previous) >= NOTIFY_INTERVAL);
                    if due {
                        last_notify = Some(now);
                        Self::notify(hwnd_raw, progress_message);
                    }
                };

                let result = super::download::download(&update, destination, on_progress).await;
                Self::notify(hwnd_raw, progress_message);
                UpdateOutcome::Download(result)
            }
        }
    }

    fn notify(hwnd_raw: usize, message: u32) {
        let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
        let result = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) };
        if let Err(error) = result {
            tracing::warn!("업데이트 결과 알림을 게시하지 못했습니다: {error}");
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/update/worker.rs"]
mod tests;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::check::UpdateCheck;
use super::download::StagedUpdate;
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

#[derive(Debug, thiserror::Error)]
pub(crate) enum UpdateRequestError {
    #[error("업데이트 워커가 종료되어 요청을 받을 수 없습니다.")]
    WorkerUnavailable,
}

pub(crate) struct UpdateWorker {
    sender: Mutex<Option<Sender<UpdateRequest>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    results: ResultSlot,
}

impl UpdateWorker {
    pub(crate) fn spawn(hwnd: HWND, message: u32) -> Self {
        let (tx, rx) = mpsc::channel::<UpdateRequest>();
        let results: ResultSlot = Arc::new(Mutex::new(Vec::new()));
        let worker_results = results.clone();
        let hwnd_raw = hwnd.0 as usize;

        let handle = thread::Builder::new()
            .name("anemone-update".to_string())
            .spawn(move || {
                Self::worker_thread(rx, worker_results, hwnd_raw, message);
            })
            .map_err(|error| {
                tracing::error!("업데이트 워커 스레드를 시작하지 못했습니다: {error}");
            })
            .ok();

        Self {
            sender: Mutex::new(Some(tx)),
            handle: Mutex::new(handle),
            results,
        }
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
        hwnd_raw: usize,
        message: u32,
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
            let outcome = rt.block_on(Self::handle_request(request));
            {
                let mut results = results.lock().expect("update results poisoned");
                results.push(outcome);
            }
            Self::notify(hwnd_raw, message);
        }
    }

    async fn handle_request(request: UpdateRequest) -> UpdateOutcome {
        match request {
            UpdateRequest::Check { current, trigger } => UpdateOutcome::Check {
                result: super::check::fetch_latest(&current).await,
                trigger,
            },
            UpdateRequest::Download {
                update,
                destination,
            } => UpdateOutcome::Download(super::download::download(&update, destination).await),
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

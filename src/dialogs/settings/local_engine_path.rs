use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::sync_util::lock_or_recover;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use super::{SettingsDialog, ctrl_id};
use crate::translation::settings::TranslationSettingsEditor;

pub(super) const WM_LOCAL_ENGINE_PATH_RESULT: u32 = WM_APP + 0x34;

struct PathResult {
    folder: String,
    invalid: bool,
}

type ResultSlot = Arc<Mutex<Vec<PathResult>>>;

pub(super) struct LocalEnginePathWorker {
    sender: Mutex<Option<Sender<String>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    results: ResultSlot,
    active: Arc<AtomicBool>,
}

impl LocalEnginePathWorker {
    pub(super) fn spawn(hwnd: HWND) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let results = Arc::new(Mutex::new(Vec::new()));
        let worker_results = Arc::clone(&results);
        let active = Arc::new(AtomicBool::new(true));
        let worker_active = Arc::clone(&active);
        let hwnd_raw = hwnd as usize;
        let handle = std::thread::Builder::new()
            .name("anemone-local-engine-path".to_string())
            .spawn(move || Self::worker_thread(rx, worker_results, worker_active, hwnd_raw))
            .map_err(|error| tracing::error!("로컬 엔진 폴더 검사 워커 시작 실패: {error}"))
            .ok()?;
        Some(Self {
            sender: Mutex::new(Some(tx)),
            handle: Mutex::new(Some(handle)),
            results,
            active,
        })
    }

    fn request(&self, folder: String) -> bool {
        lock_or_recover(&self.sender)
            .as_ref()
            .is_some_and(|tx| tx.send(folder).is_ok())
    }

    fn drain_results(&self) -> Vec<PathResult> {
        let mut results = lock_or_recover(&self.results);
        std::mem::take(&mut *results)
    }

    pub(super) fn shutdown(&self) {
        self.active.store(false, Ordering::Release);
        *lock_or_recover(&self.sender) = None;
        if let Some(handle) = lock_or_recover(&self.handle).take()
            && handle.is_finished()
        {
            let _ = handle.join();
        }
    }

    fn worker_thread(
        rx: Receiver<String>,
        results: ResultSlot,
        active: Arc<AtomicBool>,
        hwnd_raw: usize,
    ) {
        while let Ok(folder) = rx.recv() {
            let result = Self::validate(folder);
            if !active.load(Ordering::Acquire) {
                break;
            }
            lock_or_recover(&results).push(result);
            if unsafe { PostMessageW(hwnd_raw as HWND, WM_LOCAL_ENGINE_PATH_RESULT, 0, 0) } == 0 {
                tracing::warn!("로컬 엔진 폴더 검사 결과 알림 실패");
            }
        }
    }

    fn validate(folder: String) -> PathResult {
        let invalid = TranslationSettingsEditor::local_engine_folder_invalid(&folder);
        PathResult { folder, invalid }
    }
}

impl SettingsDialog {
    pub(super) fn request_local_engine_path_validation(&self) {
        if self.local_engine_path_validation_pending.get()
            || crate::engine_install::progress().is_some()
        {
            return;
        }
        let folder = self.draft.borrow().translation.local_engine_path.clone();
        let accepted = {
            let mut slot = self.local_engine_path_worker.borrow_mut();
            if slot.is_none() {
                *slot = LocalEnginePathWorker::spawn(self.hwnd);
            }
            slot.as_ref().is_some_and(|worker| worker.request(folder))
        };
        if accepted {
            self.local_engine_path_validation_pending.set(true);
            self.set_control_text(ctrl_id::LOCAL_ENGINE_WARNING_LABEL, "경로 확인 중...");
        }
    }

    pub(super) fn handle_local_engine_path_result(&self) {
        let results = {
            let slot = self.local_engine_path_worker.borrow();
            match slot.as_ref() {
                Some(worker) => worker.drain_results(),
                None => return,
            }
        };
        self.local_engine_path_validation_pending.set(false);
        if crate::engine_install::progress().is_some() {
            return;
        }
        let Some(result) = results.into_iter().last() else {
            return;
        };
        if self.draft.borrow().translation.local_engine_path != result.folder {
            self.request_local_engine_path_validation();
            return;
        }
        self.apply_local_engine_path_result(&result);
    }

    fn apply_local_engine_path_result(&self, result: &PathResult) {
        self.set_control_text(
            ctrl_id::LOCAL_ENGINE_WARNING_LABEL,
            if result.invalid {
                crate::translation::local_engine::FOLDER_WARNING
            } else {
                ""
            },
        );
    }

    #[cfg(test)]
    pub(super) fn refresh_local_engine_path_warning(&self) {
        let folder = self.draft.borrow().translation.local_engine_path.clone();
        self.apply_local_engine_path_result(&LocalEnginePathWorker::validate(folder));
    }
}

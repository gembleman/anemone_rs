use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(any(test, feature = "benchmark"))]
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::pipeline::{FilePipelineServices, run_with_services};
use super::{FileTranslationError, FileTranslationProgress, FileTranslationRequest};
use crate::sync_util::lock_or_recover;

#[derive(Clone)]
pub struct CancelHandle(pub(super) Arc<AtomicBool>);

impl CancelHandle {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub struct FileTranslationTask {
    cancel: CancelHandle,
    events: Receiver<FileTranslationProgress>,
    terminal_delivered: AtomicBool,
}

impl FileTranslationTask {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    #[cfg(any(test, feature = "benchmark"))]
    pub fn drain_events(&self) -> Vec<FileTranslationProgress> {
        self.events.try_iter().collect()
    }

    pub fn drain_events_budgeted(&self, budget: usize) -> Vec<FileTranslationProgress> {
        let mut events = Vec::new();
        let mut latest_file_progress = None;
        let mut latest_total_progress = None;
        let flush = |events: &mut Vec<FileTranslationProgress>,
                     file: &mut Option<i32>,
                     total: &mut Option<i32>| {
            events.extend(file.take().map(FileTranslationProgress::FileProgress));
            events.extend(total.take().map(FileTranslationProgress::TotalProgress));
        };
        for _ in 0..budget.max(1) {
            let event = match self.events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Disconnected)
                    if !self.terminal_delivered.load(Ordering::Relaxed) =>
                {
                    FileTranslationProgress::Finished(Err(FileTranslationError::Runtime(
                        "파일 번역 작업이 예기치 않게 중단되었습니다".into(),
                    )))
                }
                Err(_) => break,
            };
            match event {
                FileTranslationProgress::FileProgress(value) => {
                    latest_file_progress = Some(value);
                }
                FileTranslationProgress::TotalProgress(value) => {
                    latest_total_progress = Some(value);
                }
                other => {
                    flush(
                        &mut events,
                        &mut latest_file_progress,
                        &mut latest_total_progress,
                    );
                    let terminal = matches!(other, FileTranslationProgress::Finished(_));
                    events.push(other);
                    if terminal {
                        self.terminal_delivered.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
        }
        flush(
            &mut events,
            &mut latest_file_progress,
            &mut latest_total_progress,
        );
        events
    }

    #[cfg(any(test, feature = "benchmark"))]
    pub fn recv_event_timeout(
        &self,
        timeout: Duration,
    ) -> Result<FileTranslationProgress, RecvTimeoutError> {
        self.events.recv_timeout(timeout)
    }

    #[cfg(test)]
    pub fn cancel_handle(&self) -> CancelHandle {
        self.cancel.clone()
    }
}

impl Drop for FileTranslationTask {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct WorkerEntry {
    cancel: CancelHandle,
    handle: JoinHandle<()>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShutdownReport {
    pub joined: usize,
    pub detached: usize,
}

pub struct FileTranslationSupervisor {
    accepting: AtomicBool,
    next_id: AtomicU64,
    workers: Mutex<HashMap<u64, WorkerEntry>>,
    pipeline_services: FilePipelineServices,
}

impl Default for FileTranslationSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl FileTranslationSupervisor {
    pub fn new() -> Self {
        Self::with_http_client(crate::translation::http_common::create_client())
    }

    pub(crate) fn with_http_client(http_client: reqwest::Client) -> Self {
        Self {
            accepting: AtomicBool::new(true),
            next_id: AtomicU64::new(1),
            workers: Mutex::new(HashMap::new()),
            pipeline_services: FilePipelineServices::new(http_client),
        }
    }

    pub fn start(
        &self,
        mut job: FileTranslationRequest,
    ) -> Result<FileTranslationTask, FileTranslationError> {
        self.reap_finished();
        let mut workers = lock_or_recover(&self.workers);
        if !self.accepting.load(Ordering::Acquire) {
            return Err(FileTranslationError::Runtime(
                "파일 번역 서비스가 종료 중입니다".into(),
            ));
        }

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, events) = mpsc::channel();
        let cancel = CancelHandle(Arc::new(AtomicBool::new(false)));
        job.cancel_token = cancel.0.clone();
        let pipeline_services = self.pipeline_services.clone();
        let handle = std::thread::Builder::new()
            .name(format!("anemone-file-{id}"))
            .spawn(move || {
                run_with_services(&job, &pipeline_services, |event| {
                    let _ = sender.send(event);
                })
            })
            .map_err(|error| FileTranslationError::Runtime(error.to_string()))?;
        workers.insert(
            id,
            WorkerEntry {
                cancel: cancel.clone(),
                handle,
            },
        );
        Ok(FileTranslationTask {
            cancel,
            events,
            terminal_delivered: AtomicBool::new(false),
        })
    }

    #[cfg(test)]
    pub fn active_tasks(&self) -> usize {
        self.reap_finished()
    }

    pub fn shutdown(&self, timeout: Duration) -> ShutdownReport {
        self.accepting.store(false, Ordering::Release);
        let deadline = Instant::now() + timeout;
        let mut report = ShutdownReport::default();

        loop {
            let finished = {
                let mut workers = lock_or_recover(&self.workers);
                for entry in workers.values() {
                    entry.cancel.cancel();
                }
                let ids = workers
                    .iter()
                    .filter_map(|(&id, entry)| entry.handle.is_finished().then_some(id))
                    .collect::<Vec<_>>();
                ids.into_iter()
                    .filter_map(|id| workers.remove(&id))
                    .collect::<Vec<_>>()
            };
            for entry in finished {
                let _ = entry.handle.join();
                report.joined += 1;
            }

            let remaining = lock_or_recover(&self.workers).len();
            if remaining == 0 {
                return report;
            }
            if Instant::now() >= deadline {
                let mut workers = lock_or_recover(&self.workers);
                report.detached += workers.len();
                workers.clear();
                return report;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn reap_finished(&self) -> usize {
        let finished = {
            let mut workers = lock_or_recover(&self.workers);
            let ids = workers
                .iter()
                .filter_map(|(&id, entry)| entry.handle.is_finished().then_some(id))
                .collect::<Vec<_>>();
            ids.into_iter()
                .filter_map(|id| workers.remove(&id))
                .collect::<Vec<_>>()
        };
        for entry in finished {
            let _ = entry.handle.join();
        }
        lock_or_recover(&self.workers).len()
    }
}

impl Drop for FileTranslationSupervisor {
    fn drop(&mut self) {
        let report = self.shutdown(Duration::from_millis(500));
        if report.detached > 0 {
            tracing::warn!(
                detached_tasks = report.detached,
                "file translation shutdown grace elapsed"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budgeted_drain_coalesces_line_progress() {
        let (sender, events) = mpsc::channel();
        sender
            .send(FileTranslationProgress::FileProgress(1))
            .unwrap();
        sender
            .send(FileTranslationProgress::FileProgress(7))
            .unwrap();
        sender
            .send(FileTranslationProgress::TotalProgress(2))
            .unwrap();
        sender
            .send(FileTranslationProgress::TotalProgress(9))
            .unwrap();
        let task = FileTranslationTask {
            cancel: CancelHandle(Arc::new(AtomicBool::new(false))),
            events,
            terminal_delivered: AtomicBool::new(false),
        };

        assert_eq!(
            task.drain_events_budgeted(16),
            vec![
                FileTranslationProgress::FileProgress(7),
                FileTranslationProgress::TotalProgress(9),
            ]
        );
    }

    #[test]
    fn progress_of_a_file_is_reported_before_the_next_file_starts() {
        let (sender, events) = mpsc::channel();
        for event in [
            FileTranslationProgress::FileProgress(3),
            FileTranslationProgress::FileName("next".into()),
            FileTranslationProgress::FileProgress(1),
        ] {
            sender.send(event).unwrap();
        }
        let task = FileTranslationTask {
            cancel: CancelHandle(Arc::new(AtomicBool::new(false))),
            events,
            terminal_delivered: AtomicBool::new(false),
        };

        assert_eq!(
            task.drain_events_budgeted(16),
            vec![
                FileTranslationProgress::FileProgress(3),
                FileTranslationProgress::FileName("next".into()),
                FileTranslationProgress::FileProgress(1),
            ]
        );
    }

    #[test]
    fn a_dead_worker_ends_the_task_with_one_error() {
        let (sender, events) = mpsc::channel::<FileTranslationProgress>();
        drop(sender);
        let task = FileTranslationTask {
            cancel: CancelHandle(Arc::new(AtomicBool::new(false))),
            events,
            terminal_delivered: AtomicBool::new(false),
        };

        assert!(matches!(
            task.drain_events_budgeted(16)[..],
            [FileTranslationProgress::Finished(Err(_))]
        ));
        assert!(task.drain_events_budgeted(16).is_empty());
    }
}

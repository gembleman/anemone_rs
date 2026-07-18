mod error;
mod worker;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::translation::{EngineCredentials, EzTransProcessConfig, Language, TranslationEngine};

pub use error::FileTranslationError;
pub use worker::run;
pub(crate) use worker::split_eztrans_batch;

#[cfg(feature = "benchmark")]
pub mod benchmark_support {
    pub use super::worker::{
        BoundedTranslationCache, read_input_line, translate_eztrans_window,
        validate_and_count_reader,
    };
}

#[derive(Clone)]
pub struct CancelHandle(Arc<AtomicBool>);

impl CancelHandle {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub struct FileTransTask {
    cancel: CancelHandle,
    events: Receiver<ProgressEvent>,
    worker: Option<JoinHandle<()>>,
}

impl FileTransTask {
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
    pub fn drain_events(&self) -> Vec<ProgressEvent> {
        self.events.try_iter().collect()
    }

    pub fn recv_event_timeout(&self, timeout: Duration) -> Result<ProgressEvent, RecvTimeoutError> {
        self.events.recv_timeout(timeout)
    }

    pub fn cancel_handle(&self) -> CancelHandle {
        self.cancel.clone()
    }
}

impl Drop for FileTransTask {
    fn drop(&mut self) {
        self.cancel();
        self.worker.take();
    }
}

pub struct FileTransRunner;

impl FileTransRunner {
    pub fn start(mut job: FileTransJobData) -> FileTransTask {
        let (sender, events) = mpsc::channel();
        let cancel = CancelHandle(Arc::new(AtomicBool::new(false)));
        job.cancel_token = cancel.0.clone();
        let worker = std::thread::spawn(move || {
            run(&job, |event| {
                let _ = sender.send(event);
            })
        });
        FileTransTask {
            cancel,
            events,
            worker: Some(worker),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum WriteType {
    #[default]
    TranslationOnly,
    OriginalAndTrans,
    OriginalTransNewline,
}

pub struct FileTransJobData {
    pub input_files: Vec<PathBuf>,
    pub output_files: Vec<PathBuf>,
    pub write_type: WriteType,
    pub no_trans_linefeed: bool,
    pub cancel_token: Arc<AtomicBool>,
    pub engine: TranslationEngine,
    pub source_lang: Language,
    pub target_lang: Language,
    pub credentials: EngineCredentials,
    pub eztrans_process: Option<EzTransProcessConfig>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ProgressEvent {
    TotalFiles(i32),
    TotalLines(i32),
    FileIndex(i32),
    FileName(String),
    FileLines(i32),
    FileProgress(i32),
    TotalProgress(i32),
    Complete,
    Cancelled,
    Error(FileTranslationError),
}

fn normalized_path_key(path: &Path) -> Result<String, FileTranslationError> {
    let absolute = std::path::absolute(path).map_err(|e| {
        FileTranslationError::path(format!(
            "경로를 절대 경로로 변환할 수 없습니다: {}\n{e}",
            path.display()
        ))
    })?;
    let normalized = fs::canonicalize(&absolute).unwrap_or(absolute);
    let text = normalized.to_string_lossy();
    let text = text
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| text.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| text.into_owned());
    Ok(text.to_lowercase())
}

pub fn validate_job_paths(
    inputs: &[PathBuf],
    outputs: &[PathBuf],
) -> Result<(), FileTranslationError> {
    if inputs.len() != outputs.len() {
        return Err(FileTranslationError::InvalidRequest(
            "입력 파일과 출력 파일 수가 일치하지 않습니다.".to_string(),
        ));
    }

    let input_keys = inputs
        .iter()
        .map(|path| normalized_path_key(path).map(|key| (key, path)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut output_keys = HashSet::with_capacity(outputs.len());

    for output in outputs {
        let output_key = normalized_path_key(output)?;
        if let Some((_, input)) = input_keys.iter().find(|(key, _)| key == &output_key) {
            return Err(FileTranslationError::path(format!(
                "출력 파일이 입력 파일과 같습니다.\n입력: {}\n출력: {}",
                input.display(),
                output.display()
            )));
        }
        if !output_keys.insert(output_key) {
            return Err(FileTranslationError::path(format!(
                "출력 파일 경로가 중복됩니다.\n{}",
                output.display()
            )));
        }
    }

    Ok(())
}

pub fn default_output_paths(inputs: &[PathBuf]) -> Result<Vec<PathBuf>, FileTranslationError> {
    let input_keys = inputs
        .iter()
        .map(|path| normalized_path_key(path))
        .collect::<Result<HashSet<_>, _>>()?;
    let mut output_keys = HashSet::with_capacity(inputs.len());
    let mut outputs = Vec::with_capacity(inputs.len());

    for input in inputs {
        let stem = input.file_stem().unwrap_or_default().to_string_lossy();
        let parent = input.parent().unwrap_or(Path::new(""));
        let mut suffix = 1usize;
        loop {
            let filename = if suffix == 1 {
                format!("{stem}_번역.txt")
            } else {
                format!("{stem}_번역_{suffix}.txt")
            };
            let candidate = parent.join(filename);
            let key = normalized_path_key(&candidate)?;
            if !input_keys.contains(&key) && output_keys.insert(key) {
                outputs.push(candidate);
                break;
            }
            suffix += 1;
        }
    }

    Ok(outputs)
}

#[cfg(test)]
#[path = "../../tests/unit/file_trans/mod.rs"]
mod tests;

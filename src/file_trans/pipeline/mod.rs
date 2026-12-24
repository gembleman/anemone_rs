mod batch;
mod translate;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};

use batch::process_single_file;
#[cfg(test)]
pub use translate::translate_line;
#[cfg(test)]
use translate::translate_lines;

#[cfg(test)]
use super::input::InputLine;
use super::input::preflight_inputs;
use super::window::{BoundedTranslationCache, CACHE_MAX_ENTRIES};
use super::{
    FileTranslationError, FileTranslationProgress, FileTranslationRequest, FileTranslationSummary,
    validate_job_paths,
};
use crate::translation::{BatchTranslator, http_common::create_client};

const PROGRESS_REPORT_INTERVAL: usize = 256;
const FILE_HTTP_CONCURRENCY: usize = 8;
const FILE_HTTP_BATCH_LINES: usize = FILE_HTTP_CONCURRENCY * 4;

#[derive(Clone)]
pub(super) struct FilePipelineServices {
    http_client: reqwest::Client,
}

impl FilePipelineServices {
    pub(super) fn new(http_client: reqwest::Client) -> Self {
        Self { http_client }
    }
}

struct SleepBlocker;

impl SleepBlocker {
    fn new() -> Self {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        }
        Self
    }
}

impl Drop for SleepBlocker {
    fn drop(&mut self) {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

pub fn run(job_data: &FileTranslationRequest, report: impl Fn(FileTranslationProgress)) {
    let services = FilePipelineServices::new(create_client());
    run_with_services(job_data, &services, report);
}

pub(super) fn run_with_services(
    job_data: &FileTranslationRequest,
    services: &FilePipelineServices,
    report: impl Fn(FileTranslationProgress),
) {
    let _sleep_guard = SleepBlocker::new();
    let result = run_inner(job_data, services, &report);
    report(FileTranslationProgress::Finished(result));
}

fn validate_engine(job_data: &FileTranslationRequest) -> Result<(), FileTranslationError> {
    if job_data
        .translation
        .engine()
        .engine()
        .supports_file_translation()
    {
        return Ok(());
    }
    Err(FileTranslationError::InvalidRequest(
        "선택된 번역 엔진은 후킹된 게임에서만 쓸 수 있어 파일 번역에 사용할 수 없습니다."
            .to_string(),
    ))
}

fn run_inner(
    job_data: &FileTranslationRequest,
    services: &FilePipelineServices,
    report: &impl Fn(FileTranslationProgress),
) -> Result<FileTranslationSummary, FileTranslationError> {
    validate_engine(job_data)?;
    validate_job_paths(&job_data.input_files, &job_data.output_files)?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| FileTranslationError::Runtime(error.to_string()))?;
    let translation = TranslationContext {
        runtime: &runtime,
        http_client: &services.http_client,
        http_concurrency: Arc::new(tokio::sync::Semaphore::new(FILE_HTTP_CONCURRENCY)),
    };

    let file_line_counts = preflight_inputs(&job_data.input_files, &job_data.cancel_token)?;
    let total_lines = file_line_counts
        .iter()
        .try_fold(0i32, |total, &count| {
            i32::try_from(count)
                .ok()
                .and_then(|count| total.checked_add(count))
        })
        .ok_or(FileTranslationError::TooManyLines)?;

    let batch_translator = batch_translator_for(job_data)?;

    report(FileTranslationProgress::TotalFiles(
        job_data.input_files.len() as i32,
    ));
    report(FileTranslationProgress::TotalLines(total_lines));

    let mut global_current_line = 0;
    let mut file_runtime = FileRuntime {
        translation: &translation,
        batch_translator: batch_translator.as_deref(),
        window_cache: BoundedTranslationCache::new(CACHE_MAX_ENTRIES),
    };

    for (index, (input_path, output_path)) in job_data
        .input_files
        .iter()
        .zip(&job_data.output_files)
        .enumerate()
    {
        if job_data.cancel_token.load(Ordering::SeqCst) {
            return Err(FileTranslationError::Cancelled);
        }

        report(FileTranslationProgress::FileIndex((index + 1) as i32));
        send_filename(input_path, report);
        process_single_file(
            FileJob {
                input_path,
                output_path,
                job_data,
                line_count: file_line_counts[index],
            },
            &mut global_current_line,
            &mut file_runtime,
            report,
        )?;
    }

    Ok(FileTranslationSummary {
        total_files: job_data.input_files.len(),
        total_lines: total_lines as usize,
    })
}

fn batch_translator_for(
    job_data: &FileTranslationRequest,
) -> Result<Option<Arc<dyn BatchTranslator>>, FileTranslationError> {
    let engine = job_data.translation.engine();
    if let Some(config) = engine.local_engine() {
        let process = crate::translation::local_engine::shared(config)
            .map_err(FileTranslationError::backend)?;
        return Ok(Some(process));
    }
    Ok(None)
}

pub struct TranslationContext<'a> {
    runtime: &'a tokio::runtime::Runtime,
    http_client: &'a reqwest::Client,
    http_concurrency: Arc<tokio::sync::Semaphore>,
}

impl<'a> TranslationContext<'a> {
    #[cfg(test)]
    pub fn new(runtime: &'a tokio::runtime::Runtime, http_client: &'a reqwest::Client) -> Self {
        Self {
            runtime,
            http_client,
            http_concurrency: Arc::new(tokio::sync::Semaphore::new(FILE_HTTP_CONCURRENCY)),
        }
    }
}

struct FileRuntime<'a> {
    translation: &'a TranslationContext<'a>,
    batch_translator: Option<&'a dyn BatchTranslator>,
    window_cache: BoundedTranslationCache,
}

struct FileJob<'a> {
    input_path: &'a Path,
    output_path: &'a Path,
    job_data: &'a FileTranslationRequest,
    line_count: usize,
}

fn send_filename(path: &Path, report: &impl Fn(FileTranslationProgress)) {
    let filename = path.file_name().map_or_else(
        || "unknown".to_string(),
        |name| name.to_string_lossy().to_string(),
    );
    report(FileTranslationProgress::FileName(filename));
}

#[cfg(test)]
#[path = "../../../tests/unit/file_trans/pipeline.rs"]
mod tests;

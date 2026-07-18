use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use quick_cache::unsync::Cache;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};

use super::{FileTransJobData, FileTranslationError, ProgressEvent, WriteType, validate_job_paths};
use crate::translation::{
    EzTransBatchTranslator, TranslationEngine, global_eztrans_process_pool,
    http_common::shared_client,
    worker::{TranslationDispatch, TranslationRequest},
};

const EZTRANS_BATCH_MAX_LINES: usize = 256;
const EZTRANS_BATCH_MAX_CHARS: usize = 96 * 1024;
const EZTRANS_WINDOW_MAX_LINES: usize = 50_000;
const EZTRANS_WINDOW_MAX_CHARS: usize = 16 * 1024 * 1024;
const EZTRANS_CACHE_MAX_ENTRIES: usize = 100_000;
const PROGRESS_REPORT_INTERVAL: usize = 256;

struct SleepBlocker;

static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub struct PendingOutput {
    final_path: PathBuf,
    temp_path: PathBuf,
    writer: Option<BufWriter<File>>,
}

impl PendingOutput {
    pub fn create(final_path: &Path) -> Result<Self, FileTranslationError> {
        let parent = final_path.parent().unwrap_or(Path::new(""));
        let name = final_path.file_name().unwrap_or_default().to_string_lossy();

        for _ in 0..100 {
            let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let temp_path = parent.join(format!(
                ".{name}.anemone-{}-{sequence}.tmp",
                std::process::id()
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp_path)
            {
                Ok(file) => {
                    return Ok(Self {
                        final_path: final_path.to_path_buf(),
                        temp_path,
                        writer: Some(BufWriter::new(file)),
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(FileTranslationError::output(format!(
                        "임시 출력 파일을 생성할 수 없습니다: {}\n{error}",
                        temp_path.display()
                    )));
                }
            }
        }

        Err(FileTranslationError::output(format!(
            "고유한 임시 출력 파일을 생성할 수 없습니다: {}",
            final_path.display()
        )))
    }

    pub fn writer(&mut self) -> &mut BufWriter<File> {
        self.writer.as_mut().expect("writer exists until persist")
    }

    #[cfg(test)]
    pub fn temp_path(&self) -> &Path {
        &self.temp_path
    }

    pub fn persist(mut self) -> Result<(), FileTranslationError> {
        let mut writer = self.writer.take().expect("writer exists until persist");
        writer.flush().map_err(|error| {
            FileTranslationError::output(format!(
                "임시 출력 파일을 저장할 수 없습니다: {}\n{error}",
                self.temp_path.display()
            ))
        })?;
        writer.get_ref().sync_all().map_err(|error| {
            FileTranslationError::output(format!(
                "임시 출력 파일을 디스크에 반영할 수 없습니다: {}\n{error}",
                self.temp_path.display()
            ))
        })?;
        drop(writer);

        crate::fs_util::atomic_replace(&self.temp_path, &self.final_path).map_err(|error| {
            FileTranslationError::output(format!(
                "완성된 출력 파일을 최종 경로로 옮길 수 없습니다: {}\n{error}",
                self.final_path.display()
            ))
        })?;

        self.temp_path.clear();
        Ok(())
    }
}

impl Drop for PendingOutput {
    fn drop(&mut self) {
        if !self.temp_path.as_os_str().is_empty()
            && let Err(error) = std::fs::remove_file(&self.temp_path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                "임시 출력 파일 삭제 실패 ({}): {error}",
                self.temp_path.display()
            );
        }
    }
}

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

pub fn run(job_data: &FileTransJobData, report: impl Fn(ProgressEvent)) {
    let _sleep_guard = SleepBlocker::new();

    if let Err(error) = validate_job_paths(&job_data.input_files, &job_data.output_files) {
        report(ProgressEvent::Error(error));
        return;
    }

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            report(ProgressEvent::Error(FileTranslationError::Runtime(
                e.to_string(),
            )));
            return;
        }
    };
    let http_client = shared_client();
    let translation = TranslationContext {
        runtime: &rt,
        http_client: &http_client,
    };

    let file_line_counts = match preflight_inputs(&job_data.input_files, &job_data.cancel_token) {
        Ok(counts) => counts,
        Err(error) => {
            if error == FileTranslationError::Cancelled {
                report(ProgressEvent::Cancelled);
            } else {
                report(ProgressEvent::Error(error));
            }
            return;
        }
    };
    let total_lines = match file_line_counts.iter().try_fold(0i32, |total, &count| {
        i32::try_from(count)
            .ok()
            .and_then(|count| total.checked_add(count))
    }) {
        Some(total) => total,
        None => {
            report(ProgressEvent::Error(FileTranslationError::TooManyLines));
            return;
        }
    };

    let eztrans_pool = if job_data.engine == TranslationEngine::EzTrans {
        let Some(config) = job_data.eztrans_process.as_ref() else {
            report(ProgressEvent::Error(FileTranslationError::backend(
                "EzTrans 파일 번역 helper 설정이 없습니다.",
            )));
            return;
        };
        match global_eztrans_process_pool(config) {
            Ok(pool) => Some(pool),
            Err(error) => {
                report(ProgressEvent::Error(FileTranslationError::backend(error)));
                return;
            }
        }
    } else {
        None
    };

    report(ProgressEvent::TotalFiles(job_data.input_files.len() as i32));
    report(ProgressEvent::TotalLines(total_lines));

    let mut global_current_line = 0;
    let mut file_runtime = FileRuntime {
        translation: &translation,
        eztrans_pool: eztrans_pool
            .as_deref()
            .map(|pool| pool as &dyn EzTransBatchTranslator),
        eztrans_cache: BoundedTranslationCache::new(EZTRANS_CACHE_MAX_ENTRIES),
    };

    for (idx, (input_path, output_path)) in job_data
        .input_files
        .iter()
        .zip(job_data.output_files.iter())
        .enumerate()
    {
        if job_data.cancel_token.load(Ordering::SeqCst) {
            report(ProgressEvent::Cancelled);
            return;
        }

        report(ProgressEvent::FileIndex((idx + 1) as i32));

        send_filename(input_path, &report);

        match process_single_file(
            input_path,
            output_path,
            job_data,
            file_line_counts[idx],
            &mut global_current_line,
            &mut file_runtime,
            &report,
        ) {
            Ok(()) => {}
            Err(e) => {
                if e == FileTranslationError::Cancelled {
                    report(ProgressEvent::Cancelled);
                } else {
                    report(ProgressEvent::Error(e));
                }
                return;
            }
        }
    }

    report(ProgressEvent::Complete);
}

pub struct TranslationContext<'a> {
    runtime: &'a tokio::runtime::Runtime,
    http_client: &'a reqwest::Client,
}

impl<'a> TranslationContext<'a> {
    #[cfg(test)]
    pub fn new(runtime: &'a tokio::runtime::Runtime, http_client: &'a reqwest::Client) -> Self {
        Self {
            runtime,
            http_client,
        }
    }
}

struct FileRuntime<'a> {
    translation: &'a TranslationContext<'a>,
    eztrans_pool: Option<&'a dyn EzTransBatchTranslator>,
    eztrans_cache: BoundedTranslationCache,
}

fn preflight_inputs(
    files: &[PathBuf],
    cancel_token: &std::sync::atomic::AtomicBool,
) -> Result<Vec<usize>, FileTranslationError> {
    let mut counts = Vec::with_capacity(files.len());
    for path in files {
        let reader =
            crate::util::open_utf8_translation_input(path).map_err(FileTranslationError::input)?;
        counts.push(validate_and_count_reader(reader, path, cancel_token)?);
    }
    Ok(counts)
}

pub fn validate_and_count_reader<R: Read>(
    mut reader: R,
    path: &Path,
    cancel_token: &std::sync::atomic::AtomicBool,
) -> Result<usize, FileTranslationError> {
    const CHUNK_SIZE: usize = 64 * 1024;
    let mut buffer = [0u8; CHUNK_SIZE];
    let mut pending = Vec::with_capacity(4);
    let mut total_body_bytes = 0usize;
    let mut newline_count = 0usize;
    let mut last_was_newline = false;
    let mut first_chunk = true;

    loop {
        if cancel_token.load(Ordering::SeqCst) {
            return Err(FileTranslationError::Cancelled);
        }
        let read = reader.read(&mut buffer).map_err(|e| {
            FileTranslationError::input(format!(
                "입력 파일을 읽을 수 없습니다: {}\n{e}",
                path.display()
            ))
        })?;
        if read == 0 {
            break;
        }
        let mut chunk = &buffer[..read];
        if first_chunk {
            first_chunk = false;
            chunk = chunk.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(chunk);
        }
        total_body_bytes = total_body_bytes.saturating_add(chunk.len());
        newline_count = newline_count.saturating_add(chunk.iter().filter(|&&b| b == b'\n').count());
        if let Some(&last) = chunk.last() {
            last_was_newline = last == b'\n';
        }

        pending.extend_from_slice(chunk);
        match std::str::from_utf8(&pending) {
            Ok(_) => pending.clear(),
            Err(error) if error.error_len().is_none() => {
                let tail = pending.split_off(error.valid_up_to());
                pending = tail;
            }
            Err(error) => {
                let byte = total_body_bytes
                    .saturating_sub(pending.len())
                    .saturating_add(error.valid_up_to());
                return Err(FileTranslationError::encoding(format!(
                    "UTF-8 디코딩 실패(byte {byte}): UTF-8 또는 UTF-8 BOM 파일만 사용할 수 있습니다. ({})",
                    path.display()
                )));
            }
        }
    }
    if !pending.is_empty() {
        return Err(FileTranslationError::encoding(format!(
            "UTF-8 디코딩 실패(byte {}): UTF-8 또는 UTF-8 BOM 파일만 사용할 수 있습니다. ({})",
            total_body_bytes.saturating_sub(pending.len()),
            path.display()
        )));
    }
    Ok(newline_count + usize::from(total_body_bytes > 0 && !last_was_newline))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnding {
    None,
    Lf,
    CrLf,
}

impl LineEnding {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::None => b"",
            Self::Lf => b"\n",
            Self::CrLf => b"\r\n",
        }
    }

    fn separator(self) -> &'static [u8] {
        match self {
            Self::CrLf => b"\r\n",
            Self::None | Self::Lf => b"\n",
        }
    }
}

pub struct InputLine {
    pub text: String,
    pub ending: LineEnding,
}

pub struct BoundedTranslationCache {
    entries: Cache<Arc<str>, Arc<str>>,
}

impl BoundedTranslationCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Cache::new(capacity),
        }
    }

    fn get(&self, original: &str) -> Option<&str> {
        self.entries.get(original).map(AsRef::as_ref)
    }

    fn insert(&mut self, original: Arc<str>, translated: Arc<str>) {
        self.entries.insert(original, translated);
    }
}

pub fn read_input_line<R: BufRead>(
    reader: &mut R,
    path: &Path,
    first_line: bool,
) -> Result<Option<InputLine>, FileTranslationError> {
    const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().map_err(|e| {
            FileTranslationError::input(format!(
                "입력 파일을 읽을 수 없습니다: {}\n{e}",
                path.display()
            ))
        })?;
        if available.is_empty() {
            break;
        }
        let take = available
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(available.len(), |index| index + 1);
        if bytes.len().saturating_add(take) > MAX_LINE_BYTES {
            return Err(FileTranslationError::LineTooLong {
                path: path.to_path_buf(),
                limit: MAX_LINE_BYTES,
            });
        }
        let found_newline = available[take - 1] == b'\n';
        bytes.extend_from_slice(&available[..take]);
        reader.consume(take);
        if found_newline {
            break;
        }
    }
    if bytes.is_empty() {
        return Ok(None);
    }

    let ending = if bytes.ends_with(b"\r\n") {
        bytes.truncate(bytes.len() - 2);
        LineEnding::CrLf
    } else if bytes.ends_with(b"\n") {
        bytes.pop();
        LineEnding::Lf
    } else {
        LineEnding::None
    };
    if first_line && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        bytes.drain(..3);
    }
    if first_line && bytes.is_empty() && ending == LineEnding::None {
        return Ok(None);
    }
    let text = String::from_utf8(bytes).map_err(|error| {
        FileTranslationError::encoding(format!(
            "UTF-8 디코딩 실패: UTF-8 또는 UTF-8 BOM 파일만 사용할 수 있습니다. ({})\n{error}",
            path.display()
        ))
    })?;
    Ok(Some(InputLine { text, ending }))
}

fn process_single_file(
    input_path: &Path,
    output_path: &Path,
    job_data: &FileTransJobData,
    line_count: usize,
    global_current: &mut i32,
    runtime: &mut FileRuntime<'_>,
    report: &impl Fn(ProgressEvent),
) -> Result<(), FileTranslationError> {
    let mut reader = crate::util::open_utf8_translation_input(input_path)
        .map_err(FileTranslationError::input)?;

    let mut pending_output = PendingOutput::create(output_path)?;

    pending_output
        .writer()
        .write_all(&[0xEF, 0xBB, 0xBF])
        .map_err(|e| FileTranslationError::output(e.to_string()))?;

    report(ProgressEvent::FileLines(line_count as i32));

    let mut next_line = read_input_line(&mut reader, input_path, true)?;
    let mut idx: usize = 0;

    while next_line.is_some() {
        let mut lines = Vec::new();
        let mut window_chars = 0usize;

        while let Some(line) = next_line.take() {
            let separator_chars = usize::from(!lines.is_empty());
            let line_chars = line.text.chars().count();
            let exceeds_window = !lines.is_empty()
                && job_data.engine == TranslationEngine::EzTrans
                && (lines.len() >= EZTRANS_WINDOW_MAX_LINES
                    || window_chars
                        .saturating_add(separator_chars)
                        .saturating_add(line_chars)
                        > EZTRANS_WINDOW_MAX_CHARS);
            if exceeds_window {
                next_line = Some(line);
                break;
            }

            window_chars = window_chars
                .saturating_add(separator_chars)
                .saturating_add(line_chars);
            lines.push(line);
            next_line = read_input_line(&mut reader, input_path, false)?;

            if job_data.engine != TranslationEngine::EzTrans {
                break;
            }
        }

        if job_data.cancel_token.load(Ordering::SeqCst) {
            return Err(FileTranslationError::Cancelled);
        }
        let translated_lines = if job_data.engine == TranslationEngine::EzTrans {
            let pool = runtime.eztrans_pool.ok_or_else(|| {
                FileTranslationError::backend("EzTrans 파일 번역 helper 풀이 준비되지 않았습니다")
            })?;
            translate_eztrans_window(&lines, job_data, pool, &mut runtime.eztrans_cache)?
        } else {
            translate_lines(&lines, job_data, runtime.translation)?
        };

        let batch_len = lines.len();
        for (line_index, (line, translated)) in lines.into_iter().zip(translated_lines).enumerate()
        {
            write_output(
                pending_output.writer(),
                &line.text,
                &translated,
                job_data.write_type,
                line.ending,
                line_index + 1 < batch_len || next_line.is_some(),
            )?;

            idx += 1;
            *global_current += 1;
            if idx == 1 || idx == line_count || idx.is_multiple_of(PROGRESS_REPORT_INTERVAL) {
                report(ProgressEvent::FileProgress(idx as i32));
                report(ProgressEvent::TotalProgress(*global_current));
            }
        }
    }

    pending_output.persist()
}

fn translate_lines(
    lines: &[InputLine],
    job_data: &FileTransJobData,
    translation: &TranslationContext<'_>,
) -> Result<Vec<String>, FileTranslationError> {
    lines
        .iter()
        .map(|line| translate_line(&line.text, job_data, translation))
        .collect()
}

pub fn translate_eztrans_window(
    lines: &[InputLine],
    job_data: &FileTransJobData,
    translator: &dyn EzTransBatchTranslator,
    cache: &mut BoundedTranslationCache,
) -> Result<Vec<String>, FileTranslationError> {
    let mut results = lines
        .iter()
        .map(|line| line.text.clone())
        .collect::<Vec<_>>();
    let mut miss_by_text: HashMap<Arc<str>, usize> = HashMap::new();
    let mut misses = Vec::<Arc<str>>::new();
    let mut line_misses = vec![None; lines.len()];

    for (index, line) in lines.iter().enumerate() {
        if !should_translate_line(&line.text, job_data.no_trans_linefeed) {
            continue;
        }
        if let Some(translated) = cache.get(&line.text) {
            results[index] = translated.to_string();
            continue;
        }
        if let Some(&miss_index) = miss_by_text.get(line.text.as_str()) {
            line_misses[index] = Some(miss_index);
            continue;
        }
        let original: Arc<str> = Arc::from(line.text.as_str());
        let miss_index = misses.len();
        miss_by_text.insert(original.clone(), miss_index);
        misses.push(original);
        line_misses[index] = Some(miss_index);
    }

    if misses.is_empty() {
        return Ok(results);
    }
    let batches = partition_eztrans_batches(&misses, translator.process_count());
    let translated_batches = translator
        .translate_batches(batches, &job_data.cancel_token)
        .map_err(FileTranslationError::backend)?;
    let translated_misses = translated_batches.into_iter().flatten().collect::<Vec<_>>();
    if translated_misses.len() != misses.len() {
        return Err(FileTranslationError::backend(format!(
            "EzTrans helper 결과 수가 일치하지 않습니다: 요청 {}, 응답 {}",
            misses.len(),
            translated_misses.len()
        )));
    }

    for (original, translated) in misses.iter().cloned().zip(&translated_misses) {
        cache.insert(original, Arc::from(translated.as_str()));
    }
    for (index, miss_index) in line_misses.into_iter().enumerate() {
        if let Some(miss_index) = miss_index {
            results[index] = translated_misses[miss_index].clone();
        }
    }
    Ok(results)
}

pub fn partition_eztrans_batches(
    originals: &[Arc<str>],
    process_count: usize,
) -> Vec<Vec<Arc<str>>> {
    if originals.is_empty() {
        return Vec::new();
    }
    let process_count = process_count.max(1);
    let total_chars = originals
        .iter()
        .map(|text| text.chars().count().saturating_add(1))
        .sum::<usize>();
    let target_lines = originals
        .len()
        .div_ceil(process_count)
        .clamp(1, EZTRANS_BATCH_MAX_LINES);
    let target_chars = total_chars
        .div_ceil(process_count)
        .clamp(1, EZTRANS_BATCH_MAX_CHARS);
    let mut batches = Vec::new();
    let mut current = Vec::new();
    let mut current_chars = 0usize;

    for original in originals {
        let separator = usize::from(!current.is_empty());
        let chars = original.chars().count();
        let exceeds_target = !current.is_empty()
            && (current.len() >= target_lines
                || current_chars
                    .saturating_add(separator)
                    .saturating_add(chars)
                    > target_chars
                || current.len() >= EZTRANS_BATCH_MAX_LINES
                || current_chars
                    .saturating_add(separator)
                    .saturating_add(chars)
                    > EZTRANS_BATCH_MAX_CHARS);
        if exceeds_target {
            batches.push(std::mem::take(&mut current));
            current_chars = 0;
        }
        current_chars = current_chars
            .saturating_add(usize::from(!current.is_empty()))
            .saturating_add(chars);
        current.push(original.clone());
    }
    if !current.is_empty() {
        batches.push(current);
    }
    batches
}

fn should_translate_line(line: &str, no_trans_linefeed: bool) -> bool {
    !line.is_empty() && !(no_trans_linefeed && line.trim().is_empty())
}

pub fn split_eztrans_batch(translated: &str, originals: &[&str]) -> Option<Vec<String>> {
    let mut parts = translated
        .split('\n')
        .map(|part| part.strip_suffix('\r').unwrap_or(part).to_string())
        .collect::<Vec<_>>();
    if parts.len() != originals.len() {
        return None;
    }

    let last = parts.len().saturating_sub(1);
    for (index, (part, original)) in parts.iter_mut().zip(originals).enumerate() {
        if index > 0
            && !original.starts_with(char::is_whitespace)
            && let Some(stripped) = part.strip_prefix(' ')
        {
            *part = stripped.to_string();
        }
        if index < last
            && !original.ends_with(char::is_whitespace)
            && let Some(stripped) = part.strip_suffix(' ')
        {
            part.truncate(stripped.len());
        }
    }
    Some(parts)
}

pub fn translate_line(
    line: &str,
    job_data: &FileTransJobData,
    translation: &TranslationContext<'_>,
) -> Result<String, FileTranslationError> {
    if !should_translate_line(line, job_data.no_trans_linefeed) {
        return Ok(line.to_string());
    }

    let request = TranslationRequest {
        id: 0,
        text: std::sync::Arc::from(line),
        engine: job_data.engine,
        source_lang: job_data.source_lang,
        target_lang: job_data.target_lang,
        credentials: job_data.credentials.clone(),
    };

    let result = translation.runtime.block_on(async {
        tokio::select! {
            result = TranslationDispatch::translate_async(&request, translation.http_client) => Some(result),
            () = wait_for_cancellation(&job_data.cancel_token) => None,
        }
    });

    match result {
        None => Err(FileTranslationError::Cancelled),
        Some(Ok(translated)) => Ok(translated),
        Some(Err(e)) => {
            tracing::warn!(
                category = e.log_category(),
                status_code = ?e.log_status_code(),
                input_bytes = line.len(),
                "file translation line failed"
            );
            Ok(format!("[번역 실패: {}]", e))
        }
    }
}

async fn wait_for_cancellation(token: &std::sync::atomic::AtomicBool) {
    while !token.load(Ordering::SeqCst) {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

pub fn write_output<W: Write>(
    writer: &mut W,
    original: &str,
    translated: &str,
    write_type: WriteType,
    ending: LineEnding,
    has_more: bool,
) -> Result<(), FileTranslationError> {
    let separator = ending.separator();
    match write_type {
        WriteType::TranslationOnly => {
            writer
                .write_all(translated.as_bytes())
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
            writer
                .write_all(ending.bytes())
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
        }
        WriteType::OriginalAndTrans => {
            writer
                .write_all(original.as_bytes())
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
            writer
                .write_all(separator)
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
            writer
                .write_all(translated.as_bytes())
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
            writer
                .write_all(ending.bytes())
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
        }
        WriteType::OriginalTransNewline => {
            writer
                .write_all(original.as_bytes())
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
            writer
                .write_all(separator)
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
            writer
                .write_all(translated.as_bytes())
                .map_err(|e| FileTranslationError::output(e.to_string()))?;
            if has_more {
                writer
                    .write_all(separator)
                    .map_err(|e| FileTranslationError::output(e.to_string()))?;
                writer
                    .write_all(separator)
                    .map_err(|e| FileTranslationError::output(e.to_string()))?;
            } else {
                writer
                    .write_all(ending.bytes())
                    .map_err(|e| FileTranslationError::output(e.to_string()))?;
            }
        }
    }

    Ok(())
}

fn send_filename(path: &Path, report: &impl Fn(ProgressEvent)) {
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown".to_string());

    report(ProgressEvent::FileName(filename));
}

#[cfg(test)]
#[path = "../../tests/unit/file_trans/worker.rs"]
mod tests;

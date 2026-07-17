use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::{
    Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
    System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
};

use super::file_trans::{FileTransJobData, WriteType, validate_job_paths};
use super::file_trans_progress::ProgressEvent;
use crate::translation::{
    TranslationEngine, get_eztrans_manager,
    http_common::shared_client,
    worker::{TranslationDispatch, TranslationRequest},
};

struct SleepBlocker;

static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct PendingOutput {
    final_path: PathBuf,
    temp_path: PathBuf,
    writer: Option<BufWriter<File>>,
}

impl PendingOutput {
    fn create(final_path: &Path) -> Result<Self, String> {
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
                    return Err(format!(
                        "임시 출력 파일을 생성할 수 없습니다: {}\n{error}",
                        temp_path.display()
                    ));
                }
            }
        }

        Err(format!(
            "고유한 임시 출력 파일을 생성할 수 없습니다: {}",
            final_path.display()
        ))
    }

    fn writer(&mut self) -> &mut BufWriter<File> {
        self.writer.as_mut().expect("writer exists until persist")
    }

    fn persist(mut self) -> Result<(), String> {
        let mut writer = self.writer.take().expect("writer exists until persist");
        writer.flush().map_err(|error| {
            format!(
                "임시 출력 파일을 저장할 수 없습니다: {}\n{error}",
                self.temp_path.display()
            )
        })?;
        writer.get_ref().sync_all().map_err(|error| {
            format!(
                "임시 출력 파일을 디스크에 반영할 수 없습니다: {}\n{error}",
                self.temp_path.display()
            )
        })?;
        drop(writer);

        let source: Vec<u16> = self
            .temp_path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        let destination: Vec<u16> = self
            .final_path
            .as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect();
        unsafe {
            MoveFileExW(
                windows::core::PCWSTR(source.as_ptr()),
                windows::core::PCWSTR(destination.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|error| {
            format!(
                "완성된 출력 파일을 최종 경로로 옮길 수 없습니다: {}\n{error}",
                self.final_path.display()
            )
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

pub fn file_trans_thread(job_data: Arc<FileTransJobData>) {
    let _sleep_guard = SleepBlocker::new();

    if job_data.input_files.len() != job_data.output_files.len() {
        job_data.progress.send(ProgressEvent::Error(
            "입력 파일과 출력 파일 수가 일치하지 않습니다.".to_string(),
        ));
        return;
    }

    if let Err(message) = validate_job_paths(&job_data.input_files, &job_data.output_files) {
        job_data.progress.send(ProgressEvent::Error(message));
        return;
    }

    if job_data.engine == TranslationEngine::EzTrans {
        let manager = get_eztrans_manager();
        let init_result = match manager.lock() {
            Ok(mut mgr) => mgr.init(&job_data.eztrans_dll_path, &job_data.eztrans_dat_path),
            Err(_) => Err("EzTrans 매니저 잠금 실패".to_string()),
        };
        if let Err(e) = init_result {
            job_data
                .progress
                .send(ProgressEvent::Error(format!("EzTrans 초기화 실패: {e}")));
            return;
        }
    }

    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            job_data
                .progress
                .send(ProgressEvent::Error(format!("tokio 런타임 생성 실패: {e}")));
            return;
        }
    };
    let http_client = shared_client();

    if let Err(msg) = validate_inputs_utf8(&job_data.input_files) {
        job_data.progress.send(ProgressEvent::Error(msg));
        return;
    }

    let total_lines = match calculate_total_lines(&job_data.input_files) {
        Ok(total) => total,
        Err(error) => {
            job_data.progress.send(ProgressEvent::Error(error));
            return;
        }
    };

    job_data
        .progress
        .send(ProgressEvent::TotalFiles(job_data.input_files.len() as i32));
    job_data
        .progress
        .send(ProgressEvent::TotalLines(total_lines));

    let mut global_current_line = 0;

    for (idx, (input_path, output_path)) in job_data
        .input_files
        .iter()
        .zip(job_data.output_files.iter())
        .enumerate()
    {
        if job_data.cancel_token.load(Ordering::SeqCst) {
            job_data
                .progress
                .send(ProgressEvent::Error("사용자가 취소했습니다.".to_string()));
            return;
        }

        job_data
            .progress
            .send(ProgressEvent::FileIndex((idx + 1) as i32));

        send_filename(&job_data, input_path);

        match process_single_file(
            input_path,
            output_path,
            &job_data,
            &mut global_current_line,
            &rt,
            &http_client,
        ) {
            Ok(()) => {}
            Err(e) => {
                job_data.progress.send(ProgressEvent::Error(e));
                return;
            }
        }
    }

    job_data.progress.send(ProgressEvent::Complete);
}

fn validate_inputs_utf8(files: &[PathBuf]) -> Result<(), String> {
    for path in files {
        crate::util::read_utf8_translation_input(path)?;
    }
    Ok(())
}

fn calculate_total_lines(files: &[PathBuf]) -> Result<i32, String> {
    let mut total = 0i32;

    for path in files {
        let file = File::open(path)
            .map_err(|e| format!("입력 파일을 열 수 없습니다: {}\n{e}", path.display()))?;
        total += count_reader_lines(BufReader::new(file), path)? as i32;
    }

    Ok(total)
}

fn count_reader_lines<R: BufRead>(reader: R, path: &Path) -> Result<usize, String> {
    reader.lines().try_fold(0usize, |count, line| {
        line.map(|_| count + 1)
            .map_err(|e| format!("입력 파일을 읽을 수 없습니다: {}\n{e}", path.display()))
    })
}

fn count_lines(path: &Path) -> Result<usize, String> {
    let file = File::open(path)
        .map_err(|e| format!("입력 파일을 열 수 없습니다: {}\n{}", path.display(), e))?;
    count_reader_lines(BufReader::new(file), path)
}

fn process_single_file(
    input_path: &Path,
    output_path: &Path,
    job_data: &FileTransJobData,
    global_current: &mut i32,
    rt: &tokio::runtime::Runtime,
    http_client: &reqwest::Client,
) -> Result<(), String> {
    let input_file = File::open(input_path).map_err(|e| {
        format!(
            "입력 파일을 열 수 없습니다: {}\n{}",
            input_path.display(),
            e
        )
    })?;
    let reader = BufReader::new(input_file);

    let mut pending_output = PendingOutput::create(output_path)?;

    pending_output
        .writer()
        .write_all(&[0xEF, 0xBB, 0xBF])
        .map_err(|e| e.to_string())?;

    let line_count = count_lines(input_path)?;

    job_data
        .progress
        .send(ProgressEvent::FileLines(line_count as i32));

    let mut lines_iter = reader.lines();

    let mut prev = lines_iter.next().transpose().map_err(|e| {
        format!(
            "입력 파일을 읽을 수 없습니다: {}\n{e}",
            input_path.display()
        )
    })?;
    if let Some(first) = prev.as_mut()
        && let Some(stripped) = first.strip_prefix('\u{FEFF}')
    {
        *first = stripped.to_string();
    }
    let mut idx: usize = 0;

    for next in lines_iter {
        let next = next.map_err(|e| {
            format!(
                "입력 파일을 읽을 수 없습니다: {}\n{e}",
                input_path.display()
            )
        })?;
        if job_data.cancel_token.load(Ordering::SeqCst) {
            return Err("사용자가 취소했습니다.".to_string());
        }

        let line = prev.take().expect("prev primed above");
        let translated = translate_line(&line, job_data, rt, http_client);
        write_output(
            pending_output.writer(),
            &line,
            &translated,
            job_data.write_type,
            false,
        )?;

        idx += 1;
        *global_current += 1;
        job_data
            .progress
            .send(ProgressEvent::FileProgress(idx as i32));
        job_data
            .progress
            .send(ProgressEvent::TotalProgress(*global_current));

        prev = Some(next);
    }

    if let Some(line) = prev {
        if job_data.cancel_token.load(Ordering::SeqCst) {
            return Err("사용자가 취소했습니다.".to_string());
        }
        let translated = translate_line(&line, job_data, rt, http_client);
        write_output(
            pending_output.writer(),
            &line,
            &translated,
            job_data.write_type,
            true,
        )?;

        idx += 1;
        *global_current += 1;
        job_data
            .progress
            .send(ProgressEvent::FileProgress(idx as i32));
        job_data
            .progress
            .send(ProgressEvent::TotalProgress(*global_current));
    }

    pending_output.persist()
}

fn translate_line(
    line: &str,
    job_data: &FileTransJobData,
    rt: &tokio::runtime::Runtime,
    http_client: &reqwest::Client,
) -> String {
    if line.is_empty() {
        return line.to_string();
    }

    if job_data.no_trans_linefeed && line.trim().is_empty() {
        return line.to_string();
    }

    let request = TranslationRequest {
        id: 0,
        text: std::sync::Arc::from(line),
        engine: job_data.engine,
        source_lang: job_data.source_lang,
        target_lang: job_data.target_lang,
        credentials: job_data.credentials.clone(),
    };

    let result = rt.block_on(TranslationDispatch::translate_async(&request, http_client));

    match result {
        Ok(translated) => translated,
        Err(e) => {
            tracing::warn!("라인 번역 실패: {} (원문: {:.60})", e, line);
            format!("[번역 실패: {}]", e)
        }
    }
}

fn write_output(
    writer: &mut BufWriter<File>,
    original: &str,
    translated: &str,
    write_type: WriteType,
    is_last: bool,
) -> Result<(), String> {
    match write_type {
        WriteType::TranslationOnly => {
            writeln!(writer, "{}", translated).map_err(|e| e.to_string())?;
        }
        WriteType::OriginalAndTrans => {
            writeln!(writer, "{}", original).map_err(|e| e.to_string())?;
            if is_last {
                write!(writer, "{}", translated).map_err(|e| e.to_string())?;
            } else {
                writeln!(writer, "{}", translated).map_err(|e| e.to_string())?;
            }
        }
        WriteType::OriginalTransNewline => {
            writeln!(writer, "{}", original).map_err(|e| e.to_string())?;
            writeln!(writer, "{}", translated).map_err(|e| e.to_string())?;
            if !is_last {
                writeln!(writer).map_err(|e| e.to_string())?;
            }
        }
    }

    Ok(())
}

fn send_filename(job_data: &FileTransJobData, path: &Path) {
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown".to_string());

    job_data.progress.send(ProgressEvent::FileName(filename));
}

#[cfg(test)]
mod tests {
    use super::{PendingOutput, count_reader_lines};
    use std::io::{BufReader, Cursor, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "anemone-file-output-test-{}-{sequence}",
                std::process::id()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn dropped_pending_output_preserves_existing_file() {
        let directory = TestDirectory::new();
        let output = directory.0.join("result.txt");
        std::fs::write(&output, "기존 결과").unwrap();

        {
            let mut pending = PendingOutput::create(&output).unwrap();
            pending.writer().write_all(b"incomplete").unwrap();
        }

        assert_eq!(std::fs::read_to_string(output).unwrap(), "기존 결과");
        assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 1);
    }

    #[test]
    fn persisted_output_replaces_existing_file() {
        let directory = TestDirectory::new();
        let output = directory.0.join("result.txt");
        std::fs::write(&output, "기존 결과").unwrap();

        let mut pending = PendingOutput::create(&output).unwrap();
        pending.writer().write_all("완성 결과".as_bytes()).unwrap();
        pending.persist().unwrap();

        assert_eq!(std::fs::read_to_string(output).unwrap(), "완성 결과");
        assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 1);
    }

    #[test]
    fn line_read_error_is_returned_instead_of_skipped() {
        let reader = BufReader::new(Cursor::new(vec![0xFF, b'\n']));

        let error = count_reader_lines(reader, Path::new("invalid.txt")).unwrap_err();

        assert!(error.contains("invalid.txt"));
        assert!(error.contains("입력 파일을 읽을 수 없습니다"));
    }
}

use super::super::{FileJob, FileRuntime, TranslationContext};
use super::{
    BatchTranslations, BatchWrite, PendingOutput, collect_http_batch, collect_window,
    process_single_file, write_batch,
};
use crate::file_trans::input::{InputLine, LineEnding, read_input_line};
use crate::file_trans::window::{BoundedTranslationCache, WINDOW_MAX_LINES};
use crate::file_trans::{
    FileTranslationError, FileTranslationProgress, FileTranslationRequest, WriteType,
};
use crate::translation::{BatchError, BatchTranslator, PreparedJob};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "anemone-file-batch-test-{}-{sequence}",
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

fn reader_over(lines: &[&str]) -> BufReader<std::io::Cursor<Vec<u8>>> {
    BufReader::new(std::io::Cursor::new(lines.join("\n").into_bytes()))
}

fn job_data() -> FileTranslationRequest {
    FileTranslationRequest {
        input_files: Vec::new(),
        output_files: Vec::new(),
        write_type: WriteType::TranslationOnly,
        no_trans_linefeed: false,
        cancel_token: Arc::new(AtomicBool::new(false)),
        translation: PreparedJob::from_config(&crate::config::TranslationConfig {
            engine: "local_engine".into(),
            ..Default::default()
        })
        .unwrap(),
    }
}

#[test]
fn collect_http_batch_reads_every_line_until_eof_when_under_the_batch_size() {
    let mut reader = reader_over(&["a", "b", "c"]);
    let path = Path::new("in.txt");
    let first = read_input_line(&mut reader, path, true).unwrap().unwrap();

    let (lines, remaining) = collect_http_batch(&mut reader, path, first).unwrap();
    assert_eq!(
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    assert!(remaining.is_none());
}

#[test]
fn collect_http_batch_stops_at_the_configured_batch_size() {
    let source: Vec<String> = (0..40).map(|i| format!("l{i}")).collect();
    let refs: Vec<&str> = source.iter().map(String::as_str).collect();
    let mut reader = reader_over(&refs);
    let path = Path::new("in.txt");
    let first = read_input_line(&mut reader, path, true).unwrap().unwrap();

    let (lines, remaining) = collect_http_batch(&mut reader, path, first).unwrap();
    let batch_limit = super::FILE_HTTP_BATCH_LINES;
    assert_eq!(lines.len(), batch_limit);
    assert_eq!(remaining.unwrap().text, format!("l{batch_limit}"));
}

#[test]
fn collect_window_reads_every_line_until_eof_when_small() {
    let mut reader = reader_over(&["가", "나", "다"]);
    let path = Path::new("in.txt");
    let first = read_input_line(&mut reader, path, true).unwrap().unwrap();

    let (lines, remaining) = collect_window(&mut reader, path, first).unwrap();
    assert_eq!(
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["가", "나", "다"]
    );
    assert!(remaining.is_none());
}

#[test]
fn collect_window_stops_at_the_configured_line_count_limit() {
    let max_lines = WINDOW_MAX_LINES;
    let source: Vec<String> = (0..=max_lines).map(|i| format!("l{i}")).collect();
    let refs: Vec<&str> = source.iter().map(String::as_str).collect();
    let mut reader = reader_over(&refs);
    let path = Path::new("in.txt");
    let first = read_input_line(&mut reader, path, true).unwrap().unwrap();

    let (lines, remaining) = collect_window(&mut reader, path, first).unwrap();
    assert_eq!(lines.len(), max_lines);
    assert_eq!(remaining.unwrap().text, format!("l{max_lines}"));
}

fn batch_write<'a>(
    lines: Vec<InputLine>,
    translated: Vec<&str>,
    has_more_after: bool,
    job_data: &'a FileTranslationRequest,
) -> BatchWrite<'a> {
    BatchWrite {
        lines,
        translated_lines: BatchTranslations::Http(
            translated.into_iter().map(String::from).collect(),
        ),
        has_more_after,
        job_data,
    }
}

fn input_line(text: &str) -> InputLine {
    InputLine {
        text: text.to_string(),
        ending: LineEnding::Lf,
    }
}

#[test]
fn write_batch_reports_progress_on_the_first_line_and_the_batch_end_only() {
    let dir = TestDirectory::new();
    let output_path = dir.0.join("out.txt");
    let mut pending = PendingOutput::create(&output_path).unwrap();
    let job = job_data();

    let batch = batch_write(
        vec![input_line("one"), input_line("two"), input_line("three")],
        vec!["하나", "둘", "셋"],
        false,
        &job,
    );
    let mut line_index = 0usize;
    let mut global_current = 0i32;
    let events = std::cell::RefCell::new(Vec::new());
    let report = |event: FileTranslationProgress| events.borrow_mut().push(event);

    write_batch(
        &mut pending,
        batch,
        &mut line_index,
        &mut global_current,
        &report,
    )
    .unwrap();

    let recorded = events.into_inner();
    assert_eq!(
        recorded,
        vec![
            FileTranslationProgress::FileProgress(1),
            FileTranslationProgress::TotalProgress(1),
            FileTranslationProgress::FileProgress(3),
            FileTranslationProgress::TotalProgress(3),
        ]
    );
    assert_eq!(line_index, 3);
    assert_eq!(global_current, 3);
}

#[test]
fn write_batch_stops_immediately_on_cancellation_without_writing_remaining_lines() {
    let dir = TestDirectory::new();
    let output_path = dir.0.join("out.txt");
    let mut pending = PendingOutput::create(&output_path).unwrap();
    let job = job_data();

    let batch = batch_write(
        vec![input_line("one"), input_line("two")],
        vec!["하나", "둘"],
        false,
        &job,
    );
    let mut line_index = 0usize;
    let mut global_current = 0i32;

    let job_ref = &job;
    let report = |_event: FileTranslationProgress| {
        job_ref.cancel_token.store(true, Ordering::SeqCst);
    };

    let result = write_batch(
        &mut pending,
        batch,
        &mut line_index,
        &mut global_current,
        &report,
    );

    assert_eq!(result, Err(FileTranslationError::Cancelled));
    assert_eq!(line_index, 1, "취소 전까지 처리한 줄만 반영되어야 합니다");
}

#[test]
fn write_batch_preserves_original_lines_without_local_engine_results() {
    for (write_type, expected) in [
        (WriteType::TranslationOnly, "번역 😀\r\n \t\u{3000}\n"),
        (
            WriteType::OriginalAndTrans,
            "原文\r\n번역 😀\r\n \t\u{3000}\n \t\u{3000}\n\n",
        ),
        (
            WriteType::OriginalTransNewline,
            "原文\r\n번역 😀\r\n\r\n \t\u{3000}\n \t\u{3000}\n\n\n",
        ),
    ] {
        let dir = TestDirectory::new();
        let output_path = dir.0.join("out.txt");
        let mut pending = PendingOutput::create(&output_path).unwrap();
        let mut job = job_data();
        job.write_type = write_type;
        let batch = BatchWrite {
            lines: vec![
                InputLine {
                    text: "原文".into(),
                    ending: LineEnding::CrLf,
                },
                input_line(" \t\u{3000}"),
                InputLine {
                    text: String::new(),
                    ending: LineEnding::None,
                },
            ],
            translated_lines: BatchTranslations::Window(vec![
                Some(Arc::from("번역 😀")),
                None,
                None,
            ]),
            has_more_after: false,
            job_data: &job,
        };
        write_batch(&mut pending, batch, &mut 0, &mut 0, &|_| {}).unwrap();
        pending.persist().unwrap();
        assert_eq!(std::fs::read_to_string(output_path).unwrap(), expected);
    }
}

#[derive(Debug, PartialEq)]
enum Step {
    Requested(usize),
    Reported(i32),
}

struct RecordingTranslator(std::sync::Mutex<Vec<Step>>);

impl BatchTranslator for RecordingTranslator {
    fn translate(
        &self,
        lines: &[Arc<str>],
        _cancelled: &Arc<AtomicBool>,
    ) -> Result<Vec<Option<String>>, BatchError> {
        self.0.lock().unwrap().push(Step::Requested(lines.len()));
        Ok(lines.iter().map(|line| Some(line.to_string())).collect())
    }
}

#[test]
fn progress_is_reported_after_each_window_before_the_next_one_is_translated() {
    let dir = TestDirectory::new();
    let input_path = dir.0.join("in.txt");
    let output_path = dir.0.join("out.txt");
    let total = WINDOW_MAX_LINES * 2 + WINDOW_MAX_LINES / 2;
    let source: String = (0..total).map(|index| format!("line {index}\n")).collect();
    std::fs::write(&input_path, source).unwrap();

    let job = job_data();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let http_client = crate::translation::http_common::create_client();
    let context = TranslationContext::new(&runtime, &http_client);
    let translator = RecordingTranslator(Default::default());
    let mut file_runtime = FileRuntime {
        translation: &context,
        batch_translator: Some(&translator),
        window_cache: BoundedTranslationCache::new(total),
    };

    process_single_file(
        FileJob {
            input_path: &input_path,
            output_path: &output_path,
            job_data: &job,
            line_count: total,
        },
        &mut 0,
        &mut file_runtime,
        &|event| {
            if let FileTranslationProgress::FileProgress(line) = event {
                translator.0.lock().unwrap().push(Step::Reported(line));
            }
        },
    )
    .unwrap();

    let steps = translator.0.into_inner().unwrap();
    let mut requested = 0;
    let mut reported = 0;
    for step in &steps {
        match *step {
            Step::Requested(count) => {
                assert_eq!(reported, requested, "{steps:?}");
                requested += i32::try_from(count).unwrap();
            }
            Step::Reported(line) => reported = line,
        }
    }
    assert_eq!(reported, i32::try_from(total).unwrap());
    assert_eq!(
        steps
            .iter()
            .filter(|step| matches!(step, Step::Requested(_)))
            .count(),
        3
    );
}

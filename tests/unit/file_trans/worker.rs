use super::{
    BoundedTranslationCache, InputLine, LineEnding, PendingOutput, read_input_line,
    translate_window, validate_and_count_reader, write_output,
};
use crate::translation::BatchTranslator;
use std::io::{BufReader, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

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
        pending.write_all(b"incomplete").unwrap();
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
    pending.write_all("완성 결과".as_bytes()).unwrap();
    pending.persist().unwrap();

    assert_eq!(std::fs::read_to_string(output).unwrap(), "완성 결과");
    assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn failed_persist_removes_the_temporary_output() {
    let directory = TestDirectory::new();
    let output = directory.0.join("occupied");
    std::fs::create_dir(&output).unwrap();

    let mut pending = PendingOutput::create(&output).unwrap();
    let temporary = pending.temp_path().to_path_buf();
    pending.write_all(b"complete but cannot replace").unwrap();

    assert!(pending.persist().is_err());
    assert!(!temporary.exists());
    assert!(output.is_dir());
    assert_eq!(std::fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn line_read_error_is_returned_instead_of_skipped() {
    let reader = BufReader::new(Cursor::new(vec![0xFF, b'\n']));
    let cancel = std::sync::atomic::AtomicBool::new(false);

    let error = validate_and_count_reader(reader, Path::new("invalid.txt"), &cancel).unwrap_err();

    assert!(error.to_string().contains("invalid.txt"));
    assert!(error.to_string().contains("UTF-8 디코딩 실패"));
}

#[test]
fn input_line_preserves_lf_crlf_and_eof() {
    let mut reader = BufReader::new(Cursor::new(b"\xEF\xBB\xBFone\r\ntwo\nthree"));
    let one = read_input_line(&mut reader, Path::new("input.txt"), true)
        .unwrap()
        .unwrap();
    let two = read_input_line(&mut reader, Path::new("input.txt"), false)
        .unwrap()
        .unwrap();
    let three = read_input_line(&mut reader, Path::new("input.txt"), false)
        .unwrap()
        .unwrap();
    assert_eq!((one.text.as_str(), one.ending), ("one", LineEnding::CrLf));
    assert_eq!((two.text.as_str(), two.ending), ("two", LineEnding::Lf));
    assert_eq!(
        (three.text.as_str(), three.ending),
        ("three", LineEnding::None)
    );
}

#[test]
fn output_modes_preserve_final_newline_presence() {
    for write_type in [
        super::WriteType::TranslationOnly,
        super::WriteType::OriginalAndTrans,
        super::WriteType::OriginalTransNewline,
    ] {
        for ending in [LineEnding::None, LineEnding::Lf, LineEnding::CrLf] {
            let mut output = Vec::new();
            write_output(
                &mut output,
                "original",
                "translated",
                write_type,
                ending,
                false,
            )
            .unwrap();
            assert_eq!(output.ends_with(b"\n"), ending != LineEnding::None);
            if ending == LineEnding::CrLf {
                assert!(!output.windows(2).any(|window| window == b"d\n"));
            }
        }
    }
}

struct MockBatchTranslator {
    translated_lines: AtomicUsize,
}

impl MockBatchTranslator {
    fn new() -> Self {
        Self {
            translated_lines: AtomicUsize::new(0),
        }
    }
}

impl BatchTranslator for MockBatchTranslator {
    fn translate(
        &self,
        lines: &[Arc<str>],
        _cancelled: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Vec<Option<String>>, crate::translation::BatchError> {
        self.translated_lines
            .fetch_add(lines.len(), Ordering::Relaxed);
        Ok(lines
            .iter()
            .map(|text| Some(format!("번역:{text}")))
            .collect())
    }
}

fn local_engine_config() -> crate::config::TranslationConfig {
    crate::config::TranslationConfig {
        engine: "local_engine".into(),
        ..Default::default()
    }
}

fn local_engine_job() -> crate::file_trans::FileTranslationRequest {
    crate::file_trans::FileTranslationRequest {
        input_files: Vec::new(),
        output_files: Vec::new(),
        write_type: super::WriteType::TranslationOnly,
        no_trans_linefeed: true,
        cancel_token: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        translation: crate::translation::PreparedJob::from_config(&local_engine_config()).unwrap(),
    }
}

fn input_line(text: &str) -> InputLine {
    InputLine {
        text: text.into(),
        ending: LineEnding::Lf,
    }
}

fn translated_texts(results: &[Option<Arc<str>>]) -> Vec<Option<&str>> {
    results.iter().map(Option::as_deref).collect()
}

#[test]
fn translate_window_deduplicates_and_reuses_bounded_cache() {
    let translator = MockBatchTranslator::new();
    let job = local_engine_job();
    let mut cache = BoundedTranslationCache::new(100);
    let first = [input_line("同じ"), input_line("別"), input_line("同じ")];
    assert_eq!(
        translated_texts(&translate_window(&first, &job, &translator, &mut cache).unwrap()),
        [Some("번역:同じ"), Some("번역:別"), Some("번역:同じ")]
    );
    let second = [input_line("同じ"), input_line("新規")];
    assert_eq!(
        translated_texts(&translate_window(&second, &job, &translator, &mut cache).unwrap()),
        [Some("번역:同じ"), Some("번역:新規")]
    );
    assert_eq!(translator.translated_lines.load(Ordering::Relaxed), 3);
}

#[test]
fn translate_window_shares_translations_across_lines_and_cached_windows() {
    let translator = MockBatchTranslator::new();
    let job = local_engine_job();
    let mut cache = BoundedTranslationCache::new(2);
    let first = translate_window(
        &[input_line("同じ"), input_line("同じ")],
        &job,
        &translator,
        &mut cache,
    )
    .unwrap();
    let second = translate_window(
        &[input_line("同じ"), input_line("別")],
        &job,
        &translator,
        &mut cache,
    )
    .unwrap();

    assert!(Arc::ptr_eq(
        first[0].as_ref().unwrap(),
        first[1].as_ref().unwrap()
    ));
    assert!(Arc::ptr_eq(
        first[0].as_ref().unwrap(),
        second[0].as_ref().unwrap()
    ));
    drop(cache);
    assert_eq!(
        translated_texts(&first),
        [Some("번역:同じ"), Some("번역:同じ")]
    );
    assert_eq!(
        translated_texts(&second),
        [Some("번역:同じ"), Some("번역:別")]
    );
    assert_eq!(translator.translated_lines.load(Ordering::Relaxed), 2);
}

#[test]
fn translate_window_leaves_filtered_lines_for_the_writer() {
    let translator = MockBatchTranslator::new();
    let mut job = local_engine_job();
    let mut cache = BoundedTranslationCache::new(2);
    let lines = [
        input_line(""),
        input_line(" \t\u{3000}"),
        input_line("原文"),
    ];

    let results = translate_window(&lines, &job, &translator, &mut cache).unwrap();
    assert_eq!(translated_texts(&results), [None, None, Some("번역:原文")]);
    job.no_trans_linefeed = false;
    let results = translate_window(&lines, &job, &translator, &mut cache).unwrap();
    assert_eq!(
        translated_texts(&results),
        [None, Some("번역: \t\u{3000}"), Some("번역:原文")]
    );
    assert_eq!(translator.translated_lines.load(Ordering::Relaxed), 2);
}

#[test]
fn translate_window_applies_postprocess_dictionary_before_caching() {
    let translator = MockBatchTranslator::new();
    let mut config = local_engine_config();
    config.postprocess_dictionary = vec![crate::config::PostprocessEntry {
        source: "번역:".into(),
        target: "후처리:".into(),
    }];
    let mut job = local_engine_job();
    job.translation = crate::translation::PreparedJob::from_config(&config).unwrap();
    let mut cache = BoundedTranslationCache::new(10);

    assert_eq!(
        translated_texts(
            &translate_window(&[input_line("문장")], &job, &translator, &mut cache).unwrap()
        ),
        [Some("후처리:문장")]
    );
    assert_eq!(
        translated_texts(
            &translate_window(&[input_line("문장")], &job, &translator, &mut cache).unwrap()
        ),
        [Some("후처리:문장")]
    );
    assert_eq!(translator.translated_lines.load(Ordering::Relaxed), 1);
}

#[test]
fn window_cache_keeps_a_reused_entry_during_a_unique_scan() {
    let translator = MockBatchTranslator::new();
    let job = local_engine_job();
    let mut cache = BoundedTranslationCache::new(4);

    let initial = [
        input_line("반복"),
        input_line("고유-1"),
        input_line("고유-2"),
        input_line("고유-3"),
    ];
    translate_window(&initial, &job, &translator, &mut cache).unwrap();
    translate_window(&[input_line("반복")], &job, &translator, &mut cache).unwrap();
    translate_window(&[input_line("고유-4")], &job, &translator, &mut cache).unwrap();
    translate_window(&[input_line("반복")], &job, &translator, &mut cache).unwrap();

    assert_eq!(translator.translated_lines.load(Ordering::Relaxed), 5);
}

#[test]
fn cancellation_aborts_an_in_flight_file_http_request() {
    use crate::config::{LlmConfig, TranslationConfig};
    use crate::file_trans::FileTranslationRequest;
    use crate::translation::PreparedJob;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let _ = listener.accept();
        std::thread::sleep(Duration::from_secs(2));
    });

    let cancel_token = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let job = FileTranslationRequest {
        input_files: Vec::new(),
        output_files: Vec::new(),
        write_type: super::WriteType::TranslationOnly,
        no_trans_linefeed: false,
        cancel_token: cancel_token.clone(),
        translation: PreparedJob::from_config(&TranslationConfig {
            engine: "llm".into(),
            llm: LlmConfig {
                model: "test".into(),
                api_key: "test".into(),
                base_url: format!("http://{address}"),
                system_prompt: String::new(),
                temperature: 0.3,
                max_tokens: 10,
                glossary: Vec::new(),
                ..LlmConfig::default()
            },
            ..TranslationConfig::default()
        })
        .unwrap(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = crate::translation::http_common::create_client();
    let context = super::TranslationContext::new(&runtime, &client);
    let cancel = cancel_token.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        cancel.store(true, Ordering::SeqCst);
    });

    let started = Instant::now();
    let result = super::translate_line("source", &job, &context);

    assert!(result.is_err());
    assert!(started.elapsed() < Duration::from_secs(1));
}

struct FailingTranslator {
    failed_line: &'static str,
    requested: Mutex<Vec<String>>,
}

impl BatchTranslator for FailingTranslator {
    fn translate(
        &self,
        lines: &[Arc<str>],
        cancelled: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Vec<Option<String>>, crate::translation::BatchError> {
        if cancelled.load(Ordering::Relaxed) {
            return Err(crate::translation::BatchError::Cancelled);
        }
        Ok(lines
            .iter()
            .map(|text| {
                self.requested.lock().unwrap().push(text.to_string());
                (&**text != self.failed_line).then(|| format!("번역:{text}"))
            })
            .collect())
    }
}

#[test]
fn a_failed_line_stays_source_and_is_tried_again() {
    let translator = FailingTranslator {
        failed_line: "200",
        requested: Mutex::new(Vec::new()),
    };
    let mut config = crate::config::TranslationConfig::default();
    config.postprocess_dictionary = vec![crate::config::PostprocessEntry {
        source: "200".into(),
        target: "후처리".into(),
    }];
    let mut job = local_engine_job();
    job.translation = crate::translation::PreparedJob::from_config(&config).unwrap();
    let mut cache = BoundedTranslationCache::new(1000);
    let lines = (0..201)
        .map(|index| input_line(&index.to_string()))
        .collect::<Vec<_>>();

    let results = translate_window(&lines, &job, &translator, &mut cache).unwrap();
    assert_eq!(results[199].as_deref(), Some("번역:199"));
    assert_eq!(results[200].as_deref(), Some("200"));

    translator.requested.lock().unwrap().clear();
    translate_window(&lines, &job, &translator, &mut cache).unwrap();
    assert_eq!(*translator.requested.lock().unwrap(), ["200"]);
}

#[test]
fn a_cancelled_batch_is_reported_as_cancelled() {
    let translator = FailingTranslator {
        failed_line: "",
        requested: Mutex::new(Vec::new()),
    };
    let job = local_engine_job();
    job.cancel_token.store(true, Ordering::Relaxed);
    let mut cache = BoundedTranslationCache::new(10);

    let result = translate_window(&[input_line("原文")], &job, &translator, &mut cache);

    assert!(matches!(
        result,
        Err(crate::file_trans::FileTranslationError::Cancelled)
    ));
}

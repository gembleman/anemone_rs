use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

fn sample_entry() -> LogEntry {
    LogEntry {
        name: Some("화자".into()),
        original: "원문".into(),
        translation: Some("번역".into()),
    }
}

fn rendered_text(store: &BacklogStore, filter: BacklogFilter, add_linefeed: bool) -> String {
    store
        .render(filter, add_linefeed)
        .map(|part| part.text)
        .collect()
}

#[test]
fn filters_rendered_entries() {
    let mut store = BacklogStore::new();
    let _ = store.push(sample_entry());
    assert_eq!(
        rendered_text(&store, BacklogFilter::All, true),
        "[화자] 원문\r\n번역\r\n"
    );
    assert_eq!(
        rendered_text(&store, BacklogFilter::Original, false),
        "[화자] 원문"
    );
    assert_eq!(
        rendered_text(&store, BacklogFilter::Translation, true),
        "번역\r\n"
    );
}

#[test]
fn all_filter_does_not_add_blank_lines_between_entries() {
    let mut store = BacklogStore::new();
    let _ = store.push(sample_entry());
    let _ = store.push(LogEntry::new("다음 원문".into()).with_translation("다음 번역".into()));

    assert_eq!(
        rendered_text(&store, BacklogFilter::All, true),
        "[화자] 원문\r\n번역\r\n다음 원문\r\n다음 번역\r\n"
    );
}

#[test]
fn rendered_lengths_match_unicode_text_in_every_mode() {
    let mut store = BacklogStore::new();
    for entry in [
        LogEntry {
            name: Some("화자😀".into()),
            original: "日本語\r\n😀".into(),
            translation: Some("번역🌸\n".into()),
        },
        LogEntry {
            name: Some(String::new()),
            original: String::new(),
            translation: Some(String::new()),
        },
        LogEntry::new("끝😀".into()),
    ] {
        store.push(entry);
    }
    for (filter, expected) in [
        (BacklogFilter::All, [20, 5, 4]),
        (BacklogFilter::Original, [14, 4, 4]),
        (BacklogFilter::Translation, [6, 1, 0]),
    ] {
        assert_eq!(
            store.render_entry_lengths(filter, true).collect::<Vec<_>>(),
            expected,
        );
        for add_linefeed in [false, true] {
            let lengths = store
                .entries
                .iter()
                .map(|entry| {
                    BacklogStore::render_entry(entry, filter, add_linefeed)
                        .map(|segment| view_length(&segment.text))
                        .sum::<usize>()
                })
                .collect::<Vec<_>>();
            assert_eq!(
                store
                    .render_entry_lengths(filter, add_linefeed)
                    .collect::<Vec<_>>(),
                lengths,
            );
        }
    }
}

#[test]
fn view_length_counts_each_line_break_as_one_position() {
    assert_eq!(view_length("a\r\nb\rc\nd"), 7);
    assert_eq!(view_length("\n\r"), 2);
    assert_eq!(view_length("😀\r\n"), 3);
    assert_eq!(view_length("a\0b"), 1);
}

#[test]
fn export_replaces_the_target_instead_of_truncating_it() {
    let directory =
        std::env::temp_dir().join(format!("anemone-backlog-replace-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("backlog.txt");
    let previous = directory.join("previous.txt");
    std::fs::write(&path, "이전 내용").unwrap();
    std::fs::hard_link(&path, &previous).unwrap();

    let mut store = BacklogStore::new();
    let _ = store.push(sample_entry());
    store.export_utf8(&path).unwrap();

    assert_eq!(std::fs::read_to_string(&previous).unwrap(), "이전 내용");
    assert!(std::fs::read_to_string(&path).unwrap().contains("원문"));
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn shutdown_wait_covers_a_running_export_up_to_its_limit() {
    static TRACKER: ExportTracker = ExportTracker::new();
    let (release, released) = std::sync::mpsc::channel::<()>();
    TRACKER
        .spawn(move || {
            let _ = released.recv();
        })
        .unwrap();
    assert_eq!(TRACKER.wait(Duration::from_millis(20)), 1);
    release.send(()).unwrap();
    assert_eq!(TRACKER.wait(Duration::from_secs(5)), 0);
}

#[test]
fn rendered_segments_keep_text_styles_and_linefeeds() {
    let entry = sample_entry();
    let segments = BacklogStore::render_entry(&entry, BacklogFilter::All, true)
        .map(|segment| (segment.text, segment.kind))
        .collect::<Vec<_>>();
    assert_eq!(
        segments,
        [
            (Cow::Borrowed("[화자] "), TextKind::Name),
            (Cow::Borrowed("원문"), TextKind::Original),
            (Cow::Borrowed("\r\n"), TextKind::Original),
            (Cow::Borrowed("번역"), TextKind::Translation),
            (Cow::Borrowed("\r\n"), TextKind::Translation),
        ],
    );
}

#[test]
fn export_writes_utf8_bom_and_all_entries() {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "anemone-backlog-{}-{}.txt",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut store = BacklogStore::new();
    let _ = store.push(sample_entry());
    store.push(LogEntry::new("다음😀\r\n줄".into()));
    store.push(LogEntry::new(String::new()).with_translation(String::new()));
    store.export_utf8(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_eq!(
        String::from_utf8(bytes[3..].to_vec()).unwrap(),
        "[화자] 원문\r\n번역\r\n\r\n다음😀\r\n줄\r\n\r\n\r\n\r\n\r\n"
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn empty_export_contains_only_utf8_bom() {
    let mut output = Vec::new();
    BacklogStore::new().write_export(&mut output).unwrap();
    assert_eq!(output, [0xEF, 0xBB, 0xBF]);
}

#[test]
fn export_limits_writes_for_empty_named_and_large_entries() {
    #[derive(Default)]
    struct WriteCounter {
        writes: usize,
        bytes: usize,
    }
    impl Write for WriteCounter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.writes += 1;
            self.bytes += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut store = BacklogStore::new();
    for (entry, writes) in [
        (None, 1),
        (Some(sample_entry()), 1),
        (Some(LogEntry::new("😀".repeat(65_537))), 2),
        (
            Some(LogEntry::new("x".repeat(MAX_EXPORT_BUFFER_BYTES * 2 + 1))),
            3,
        ),
    ] {
        if let Some(entry) = entry {
            store.push(entry);
        }
        let mut expected = Vec::new();
        store.write_export(&mut expected).unwrap();
        let mut writer = WriteCounter::default();
        store.write_export(&mut writer).unwrap();
        assert_eq!(writer.writes, writes);
        assert_eq!(writer.bytes, expected.len());
    }
}

#[test]
fn fallback_buffer_preserves_large_unicode_output() {
    let mut store = BacklogStore::new();
    let original = "日本語😀\r\n".repeat(EXPORT_FALLBACK_BYTES);
    store.push(LogEntry::new(original.clone()));
    let mut buffer = BacklogStore::try_export_buffer(usize::MAX);
    assert!(buffer.is_none());
    let mut output = Vec::new();
    store
        .write_export_with_buffer(&mut output, buffer.as_deref_mut())
        .unwrap();
    assert_eq!(&output[..3], &[0xEF, 0xBB, 0xBF]);
    assert_eq!(&output[3..3 + original.len()], original.as_bytes());
    assert_eq!(&output[3 + original.len()..], b"\r\n\r\n");
}

#[test]
fn export_fills_each_buffer_before_writing() {
    struct RecordingWriter {
        chunks: Vec<usize>,
        output: Vec<u8>,
    }
    impl Write for RecordingWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.chunks.push(bytes.len());
            self.output.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut store = BacklogStore::new();
    store.push(sample_entry());
    for capacity in [1, 5, 7, 64] {
        let mut writer = RecordingWriter {
            chunks: Vec::new(),
            output: Vec::new(),
        };
        let mut buffer = vec![0; capacity];
        store
            .write_export_buffered(&mut writer, &mut buffer)
            .unwrap();
        let expected = "\u{feff}[화자] 원문\r\n번역\r\n\r\n".as_bytes();
        assert_eq!(writer.output, expected);
        assert_eq!(writer.chunks.len(), expected.len().div_ceil(capacity));
        assert!(
            writer.chunks[..writer.chunks.len() - 1]
                .iter()
                .all(|&len| len == capacity)
        );
    }
}

#[test]
fn saved_snapshot_survives_changes_to_the_live_store() {
    let mut store = BacklogStore::new();
    store.push(sample_entry());
    let snapshot = store.try_snapshot().unwrap();
    store.clear();
    store.push(LogEntry::new("새 원문".into()));
    assert_eq!(
        rendered_text(&snapshot, BacklogFilter::All, true),
        "[화자] 원문\r\n번역\r\n"
    );
    assert_eq!(
        rendered_text(&store, BacklogFilter::All, true),
        "새 원문\r\n"
    );
}

#[test]
fn export_reports_both_write_and_flush_errors() {
    struct FailingWriter {
        fail_on_flush: bool,
    }
    impl Write for FailingWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.fail_on_flush {
                Ok(bytes.len())
            } else {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::ErrorKind::PermissionDenied.into())
        }
    }
    let mut store = BacklogStore::new();
    store.push(sample_entry());
    for (fail_on_flush, expected) in [
        (false, std::io::ErrorKind::BrokenPipe),
        (true, std::io::ErrorKind::PermissionDenied),
    ] {
        let error = store
            .write_export(FailingWriter { fail_on_flush })
            .unwrap_err();
        assert_eq!(error.kind(), expected);
    }
}

#[test]
fn evicts_oldest_entries_and_resets_accounting_on_clear() {
    let mut store = BacklogStore::new();
    for index in 0..=MAX_BACKLOG_ENTRIES {
        let _ = store.push(LogEntry::new(format!("entry-{index}")));
    }

    assert_eq!(store.entries.len(), MAX_BACKLOG_ENTRIES);
    assert_eq!(store.entries.front().unwrap().original, "entry-1");
    assert!(store.text_bytes > 0);

    store.clear();
    assert!(store.entries.is_empty());
    assert_eq!(store.text_bytes, 0);
}

#[test]
fn text_budget_keeps_the_latest_entry_even_when_it_is_large() {
    let mut store = BacklogStore::new();
    let _ = store.push(LogEntry::new("old".into()));
    let latest = "x".repeat(MAX_BACKLOG_TEXT_BYTES + 1);
    assert!(store.push(LogEntry::new(latest.clone())));

    assert_eq!(store.entries.len(), 1);
    assert_eq!(store.entries.front().unwrap().original, latest);
}

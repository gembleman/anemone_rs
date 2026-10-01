#[path = "../src/app/backlog.rs"]
mod backlog;

use backlog::{BacklogFilter, BacklogStore, LogEntry, MAX_BACKLOG_ENTRIES};
use std::hint::black_box;
use std::io::Write;
use std::time::Instant;

use super::mem::MemSnapshot;

struct FileWriteCounter {
    file: std::fs::File,
    writes: usize,
}

impl Write for FileWriteCounter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.writes += 1;
        self.file.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

fn measure(label: &str, iterations: usize, mut action: impl FnMut() -> usize) {
    let before = MemSnapshot::now();
    let started = Instant::now();
    for _ in 0..iterations {
        black_box(action());
    }
    let elapsed = started.elapsed();
    let memory = MemSnapshot::now().delta(before);
    eprintln!(
        "[백로그 {label}] 회당 할당={}B 시간={:.1}us",
        memory.total_delta / iterations as u64,
        elapsed.as_secs_f64() * 1_000_000.0 / iterations as f64,
    );
}

#[test]
#[ignore = "백로그의 실행 시간과 할당량을 측정한다"]
fn measures_backlog_allocations() {
    assert!(!black_box(cfg!(debug_assertions)));

    for named in [false, true] {
        let mut store = BacklogStore::new();
        for _ in 0..MAX_BACKLOG_ENTRIES {
            let mut entry = LogEntry::new("日本語の台詞😀".repeat(64))
                .with_translation("한국어 번역문🌸".repeat(64));
            entry.name = named.then(|| "화자😀".into());
            store.push(entry);
        }
        assert_eq!(store.len(), MAX_BACKLOG_ENTRIES);
        black_box(
            BacklogStore::render_entry(store.entry_from_back(0).unwrap(), BacklogFilter::All, true)
                .count(),
        );
        let label = if named {
            "화자 있음"
        } else {
            "화자 없음"
        };
        measure(&format!("저장용 복사/{label}"), 50, || {
            store.try_snapshot().unwrap().len()
        });
        measure(&format!("표시/{label}"), 50, || {
            store
                .render(BacklogFilter::All, true)
                .map(|segment| {
                    black_box(segment.kind);
                    black_box(segment.text.len())
                })
                .sum()
        });
        measure(&format!("길이/{label}"), 50, || {
            store.render_entry_lengths(BacklogFilter::All, true).sum()
        });
        let path = std::env::temp_dir().join(format!(
            "anemone-backlog-bench-{}-{named}.txt",
            std::process::id()
        ));
        measure(&format!("저장/{label}"), 5, || {
            store.export_utf8(&path).unwrap();
            0
        });
        let mut writer = FileWriteCounter {
            file: std::fs::File::create(&path).unwrap(),
            writes: 0,
        };
        store.write_export(&mut writer).unwrap();
        assert_eq!(writer.writes, 2);
        let writes = writer.writes;
        drop(writer);
        let saved = std::fs::read(&path).unwrap();
        assert!(saved.starts_with(&[0xEF, 0xBB, 0xBF]));
        let mut previous = FileWriteCounter {
            file: std::fs::File::create(&path).unwrap(),
            writes: 0,
        };
        previous.write_all(&saved[..3]).unwrap();
        previous.write_all(&saved[3..]).unwrap();
        eprintln!(
            "[백로그 저장/{label}] 파일 쓰기={}회 -> {writes}회",
            previous.writes,
        );
        drop(previous);
        std::fs::remove_file(path).unwrap();
        store.clear();
        assert_eq!(store.len(), 0);
    }
}

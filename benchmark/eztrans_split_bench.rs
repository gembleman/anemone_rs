use super::mem::MemSnapshot;
use anemone_rs::file_trans::benchmark_support::split_eztrans_batch;
use std::time::Instant;

#[test]
#[ignore = "EzTrans 줄 분리의 실행 시간과 할당량을 측정한다"]
fn measures_eztrans_split_allocations() {
    assert!(!std::hint::black_box(cfg!(debug_assertions)));

    const LINES: usize = 256;
    const ITERATIONS: usize = 1_000;
    let originals = vec!["原文"; LINES];
    for (label, repeats) in [("split-short", 1), ("split-long", 8)] {
        let line = "번역된 😀 문장입니다.".repeat(repeats);
        let translated = (0..LINES)
            .map(|index| {
                format!(
                    "{}{}{}",
                    if index > 0 { " " } else { "" },
                    line,
                    if index + 1 < LINES { " " } else { "" },
                )
            })
            .collect::<Vec<_>>()
            .join("\r\n");
        assert_eq!(
            split_eztrans_batch(&translated, &originals).unwrap(),
            vec![line.clone(); LINES]
        );

        let memory_before = MemSnapshot::now();
        let started = Instant::now();
        let mut total_len = 0;
        for _ in 0..ITERATIONS {
            let parts = split_eztrans_batch(
                std::hint::black_box(&translated),
                std::hint::black_box(&originals),
            )
            .unwrap();
            total_len += std::hint::black_box(parts)
                .iter()
                .map(String::len)
                .sum::<usize>();
        }
        let elapsed = started.elapsed();
        let memory = MemSnapshot::now().delta(memory_before);
        let units = LINES * ITERATIONS;
        assert_eq!(total_len, line.len() * units);
        eprintln!(
            "[bench {label}] n={units} total={:.1}ms per={:.1}ns",
            elapsed.as_secs_f64() * 1000.0,
            elapsed.as_secs_f64() * 1_000_000_000.0 / units as f64,
        );
        memory.report_per(label, units);
    }
}

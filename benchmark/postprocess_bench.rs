use anemone_rs::BenchmarkEzTransPostprocessEntry as EzTransPostprocessEntry;
use anemone_rs::translation::{
    BenchmarkEzTransPostprocessMatcher as EzTransPostprocessMatcher,
    benchmark_apply_eztrans_dictionary,
};
use std::time::{Duration, Instant};

use super::mem::MemSnapshot;

fn entry(source: &str, target: &str) -> EzTransPostprocessEntry {
    EzTransPostprocessEntry {
        source: source.into(),
        target: target.into(),
    }
}

fn build_dictionary(size: usize) -> Vec<EzTransPostprocessEntry> {
    (0..size)
        .map(|i| {
            entry(
                &format!("これはテスト文{i:04}です"),
                &format!("이것은 테스트문{i:04}입니다"),
            )
        })
        .collect()
}

fn build_line(matching_entries: usize, line_len: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while parts.iter().map(std::string::String::len).sum::<usize>() < line_len {
        if i % 3 == 0 && matching_entries > 0 {
            parts.push(format!("これはテスト文{:04}です", i % matching_entries));
            i += 1;
        } else {
            parts.push("日本語の普通の文章が続きます。".to_string());
            i += 1;
        }
    }
    let mut text = parts.concat();
    while text.len() > line_len {
        text.pop();
    }
    text
}

fn report(label: &str, elapsed: Duration, units: usize) {
    let per_us = elapsed.as_secs_f64() * 1_000_000.0 / units as f64;
    eprintln!(
        "[bench {label}] n={units} total={:.1}ms per={:.1}us",
        elapsed.as_secs_f64() * 1000.0,
        per_us
    );
}

#[test]
#[ignore = "performance benchmark that measures postprocess dictionary scan cost"]
fn measures_postprocess_dictionary_scan() {
    assert!(
        !std::hint::black_box(cfg!(debug_assertions)),
        "performance measurements must run with cargo test --release"
    );

    const LINES: usize = 200;
    const REPEAT: usize = 20;

    for dict_size in [100usize, 1_000, 5_000] {
        let dictionary = build_dictionary(dict_size);
        let matcher = EzTransPostprocessMatcher::new(&dictionary)
            .expect("non-empty dictionary builds an automaton");
        let lines = [
            build_line(dict_size, 200),
            build_line(dict_size / 10, 200),
            build_line(0, 200),
        ];
        let labels = ["all-match", "partial", "no-match"];
        for (line, label) in lines.iter().zip(labels) {
            let started = Instant::now();
            let mut sink = 0usize;
            for _ in 0..REPEAT {
                for _ in 0..LINES {
                    let out = matcher.apply(line.clone());
                    sink += out.len();
                }
            }
            report(
                &format!("postprocess-{label}-dict{dict_size}"),
                started.elapsed(),
                LINES * REPEAT,
            );
            std::hint::black_box(sink);

            let started = Instant::now();
            let mut sink = 0usize;
            for _ in 0..REPEAT {
                for _ in 0..LINES {
                    let out = benchmark_apply_eztrans_dictionary(line.clone(), &dictionary);
                    sink += out.len();
                }
            }
            report(
                &format!("postprocess-rebuild-{label}-dict{dict_size}"),
                started.elapsed(),
                LINES * REPEAT,
            );
            std::hint::black_box(sink);
        }
    }
}

#[test]
#[ignore = "사전 후처리의 실행 시간과 할당량을 측정한다"]
fn measures_prepared_postprocess_allocations() {
    assert!(!std::hint::black_box(cfg!(debug_assertions)));

    const ITERATIONS: usize = 10_000;
    let dictionary = build_dictionary(1_000);
    let matcher = EzTransPostprocessMatcher::new(&dictionary).unwrap();
    for (label, line) in [
        ("no-match-short", build_line(0, 200)),
        ("no-match-long", build_line(0, 4_096)),
        ("matching", build_line(100, 200)),
    ] {
        let expected = matcher.apply(line.clone());
        let inputs = vec![line; ITERATIONS];
        let memory_before = MemSnapshot::now();
        let started = Instant::now();
        let mut total_len = 0;
        for input in inputs {
            total_len += std::hint::black_box(matcher.apply(std::hint::black_box(input))).len();
        }
        let elapsed = started.elapsed();
        let memory = MemSnapshot::now().delta(memory_before);
        assert_eq!(total_len, expected.len() * ITERATIONS);
        report(label, elapsed, ITERATIONS);
        memory.report_per(label, ITERATIONS);
    }
}

#[test]
#[ignore = "사전 후처리기 생성 시간과 보관 메모리를 측정한다"]
fn measures_prepared_postprocess_storage() {
    assert!(!std::hint::black_box(cfg!(debug_assertions)));

    for size in [100, 1_000, 5_000] {
        let dictionary = build_dictionary(size);
        let memory_before = MemSnapshot::now();
        let started = Instant::now();
        let matcher = EzTransPostprocessMatcher::new(std::hint::black_box(&dictionary)).unwrap();
        let elapsed = started.elapsed();
        let memory = MemSnapshot::now().delta(memory_before);
        report(&format!("postprocess-build-{size}"), elapsed, 1);
        eprintln!(
            "[storage postprocess-{size}] retained={}B",
            memory.live_delta
        );
        memory.report_per(&format!("postprocess-storage-{size}"), size);
        std::hint::black_box(matcher);
    }
}

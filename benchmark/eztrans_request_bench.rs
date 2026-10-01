use super::mem::{MemDelta, MemSnapshot};
use anemone_rs::translation::benchmark_write_eztrans_request;
use std::io::{BufWriter, Write};
use std::time::{Duration, Instant};

type RequestWriter = fn(&mut BufWriter<Vec<u8>>, &str) -> serde_json::Result<()>;

#[derive(serde::Serialize)]
struct OwnedRequest {
    text: String,
}

fn write_owned_request(writer: &mut BufWriter<Vec<u8>>, text: &str) -> serde_json::Result<()> {
    serde_json::to_writer(writer, &OwnedRequest { text: text.into() })
}

fn measure_request(
    output: &mut BufWriter<Vec<u8>>,
    input: &str,
    expected: &[u8],
    iterations: usize,
    write_request: RequestWriter,
) -> (Duration, MemDelta) {
    output.get_mut().clear();
    write_request(output, input).unwrap();
    output.write_all(b"\n").unwrap();
    output.flush().unwrap();
    assert_eq!(output.get_ref(), expected);
    let memory_before = MemSnapshot::now();
    let started = Instant::now();
    let mut total_len = 0;
    for _ in 0..iterations {
        output.get_mut().clear();
        write_request(
            std::hint::black_box(&mut *output),
            std::hint::black_box(input),
        )
        .unwrap();
        output.write_all(b"\n").unwrap();
        output.flush().unwrap();
        total_len += std::hint::black_box(output.get_ref()).len();
    }
    let elapsed = started.elapsed();
    let memory = MemSnapshot::now().delta(memory_before);
    assert_eq!(output.get_ref(), expected);
    assert_eq!(total_len, expected.len() * iterations);
    (elapsed, memory)
}

#[test]
#[ignore = "EzTrans 요청 직렬화의 실행 시간과 할당량을 측정한다"]
fn measures_eztrans_request_allocations() {
    assert!(!std::hint::black_box(cfg!(debug_assertions)));

    const ITERATIONS: usize = 2_000;
    const ROUNDS: usize = 5;
    for (label, input) in [
        ("request-short", "原文 😀 \"引用\" \\ 終端\r\n".to_string()),
        (
            "request-batch",
            vec!["これは引用\"と改行を含む原文です。😀"; 256].join("\n"),
        ),
        ("request-long", "原文 😀 \"引用\" \\ 終端\r\n".repeat(2_048)),
    ] {
        let mut expected = serde_json::to_vec(&serde_json::json!({ "text": input })).unwrap();
        expected.push(b'\n');
        let mut output = BufWriter::new(Vec::with_capacity(expected.len()));
        let writers: [RequestWriter; 2] = [write_owned_request, benchmark_write_eztrans_request];
        let mut samples = [Vec::with_capacity(ROUNDS), Vec::with_capacity(ROUNDS)];
        for round in 0..ROUNDS {
            for index in [round % 2, 1 - round % 2] {
                let (elapsed, memory) =
                    measure_request(&mut output, &input, &expected, ITERATIONS, writers[index]);
                assert_eq!(
                    memory.total_delta,
                    if index == 0 {
                        input.len() as u64 * ITERATIONS as u64
                    } else {
                        0
                    },
                );
                samples[index].push(elapsed);
                if round == 0 {
                    memory.report_per(
                        &format!("{label}-{}", ["owned", "borrowed"][index]),
                        ITERATIONS,
                    );
                }
            }
        }
        for (name, mut durations) in ["owned", "borrowed"].into_iter().zip(samples) {
            durations.sort_unstable();
            eprintln!(
                "[bench {label}-{name}] input={}B n={ITERATIONS} rounds={ROUNDS} median={:.1}ns",
                input.len(),
                durations[ROUNDS / 2].as_secs_f64() * 1_000_000_000.0 / ITERATIONS as f64,
            );
        }
    }
}

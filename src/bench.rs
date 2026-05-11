use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub struct QpcTimer {
    frequency: i64,
}

impl QpcTimer {
    pub fn new() -> Self {
        let mut freq: i64 = 0;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut freq);
        }
        Self { frequency: freq.max(1) }
    }

    #[inline]
    pub fn now(&self) -> i64 {
        let mut t: i64 = 0;
        unsafe {
            let _ = QueryPerformanceCounter(&mut t);
        }
        t
    }

    #[inline]
    pub fn to_micros(&self, ticks: i64) -> f64 {
        (ticks as f64) * 1_000_000.0 / (self.frequency as f64)
    }
}

pub struct BenchAccumulator {
    samples: Vec<i64>,
    timer: QpcTimer,
}

impl BenchAccumulator {
    pub fn with_capacity(n: usize) -> Self {
        Self {
            samples: Vec::with_capacity(n),
            timer: QpcTimer::new(),
        }
    }

    #[inline]
    pub fn timer(&self) -> &QpcTimer {
        &self.timer
    }

    #[inline]
    pub fn push(&mut self, ticks: i64) {
        self.samples.push(ticks);
    }

    pub fn report(&mut self, label: &str) {
        if self.samples.is_empty() {
            tracing::info!("[bench {label}] (샘플 없음)");
            return;
        }

        self.samples.sort_unstable();
        let n = self.samples.len();
        let sum: i64 = self.samples.iter().sum();
        let min = self.samples[0];
        let max = self.samples[n - 1];
        let p50 = self.samples[n / 2];
        let p99 = self.samples[(n * 99 / 100).min(n - 1)];
        let avg = sum / n as i64;

        let line = format!(
            "[bench {label}] n={n} avg={:.1}us p50={:.1}us p99={:.1}us min={:.1}us max={:.1}us",
            self.timer.to_micros(avg),
            self.timer.to_micros(p50),
            self.timer.to_micros(p99),
            self.timer.to_micros(min),
            self.timer.to_micros(max),
        );

        tracing::info!("{line}");

        if let Some(path) = bench_log_path() {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                let _ = writeln!(f, "{line}");
            }
        }
    }
}

fn bench_log_path() -> Option<std::path::PathBuf> {
    let mut p = std::env::current_exe().ok()?;
    p.pop();
    p.push("bench_paint.log");
    Some(p)
}

pub fn paint_bench_iters() -> Option<usize> {
    let raw = std::env::var("ANEMONE_BENCH_PAINT").ok()?;
    let n: usize = raw.trim().parse().ok()?;
    if n == 0 { None } else { Some(n) }
}

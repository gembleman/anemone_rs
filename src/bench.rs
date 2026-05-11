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

pub struct PhaseRecord {
    timer: QpcTimer,
    pub lazy_init: i64,
    pub swap_chain_wait: i64,
    pub setup: i64,
    pub begin_clear: i64,
    pub border: i64,
    pub text: i64,
    pub flush: i64,
    pub end_draw: i64,
    pub present: i64,
    pub hit_region: i64,
}

impl PhaseRecord {
    pub fn new() -> Self {
        Self {
            timer: QpcTimer::new(),
            lazy_init: 0,
            swap_chain_wait: 0,
            setup: 0,
            begin_clear: 0,
            border: 0,
            text: 0,
            flush: 0,
            end_draw: 0,
            present: 0,
            hit_region: 0,
        }
    }

    #[inline]
    pub fn add(&mut self, field: PhaseField, since: i64) -> i64 {
        let t = self.timer.now();
        let delta = t - since;
        match field {
            PhaseField::LazyInit => self.lazy_init += delta,
            PhaseField::SwapChainWait => self.swap_chain_wait += delta,
            PhaseField::Setup => self.setup += delta,
            PhaseField::BeginClear => self.begin_clear += delta,
            PhaseField::Border => self.border += delta,
            PhaseField::Text => self.text += delta,
            PhaseField::Flush => self.flush += delta,
            PhaseField::EndDraw => self.end_draw += delta,
            PhaseField::Present => self.present += delta,
            PhaseField::HitRegion => self.hit_region += delta,
        }
        t
    }

    #[inline]
    pub fn timer(&self) -> &QpcTimer {
        &self.timer
    }
}

#[derive(Copy, Clone)]
pub enum PhaseField {
    LazyInit,
    SwapChainWait,
    Setup,
    BeginClear,
    Border,
    Text,
    Flush,
    EndDraw,
    Present,
    HitRegion,
}

thread_local! {
    static PHASE_RECORDER: std::cell::RefCell<Option<PhaseRecord>> =
        const { std::cell::RefCell::new(None) };
}

pub fn phase_begin() {
    PHASE_RECORDER.with(|cell| {
        *cell.borrow_mut() = Some(PhaseRecord::new());
    });
}

pub fn phase_end() -> Option<PhaseRecord> {
    PHASE_RECORDER.with(|cell| cell.borrow_mut().take())
}

#[inline]
pub fn phase_now() -> i64 {
    PHASE_RECORDER.with(|cell| {
        let borrow = cell.borrow();
        match borrow.as_ref() {
            Some(rec) => rec.timer().now(),
            None => 0,
        }
    })
}

#[inline]
pub fn phase_record(field: PhaseField, since: i64) -> i64 {
    PHASE_RECORDER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        match borrow.as_mut() {
            Some(rec) => rec.add(field, since),
            None => 0,
        }
    })
}

pub struct PhasedBenchAccumulator {
    pub lazy_init: BenchAccumulator,
    pub swap_chain_wait: BenchAccumulator,
    pub setup: BenchAccumulator,
    pub begin_clear: BenchAccumulator,
    pub border: BenchAccumulator,
    pub text: BenchAccumulator,
    pub flush: BenchAccumulator,
    pub end_draw: BenchAccumulator,
    pub present: BenchAccumulator,
    pub hit_region: BenchAccumulator,
    pub total: BenchAccumulator,
}

impl PhasedBenchAccumulator {
    pub fn with_capacity(n: usize) -> Self {
        Self {
            lazy_init: BenchAccumulator::with_capacity(n),
            swap_chain_wait: BenchAccumulator::with_capacity(n),
            setup: BenchAccumulator::with_capacity(n),
            begin_clear: BenchAccumulator::with_capacity(n),
            border: BenchAccumulator::with_capacity(n),
            text: BenchAccumulator::with_capacity(n),
            flush: BenchAccumulator::with_capacity(n),
            end_draw: BenchAccumulator::with_capacity(n),
            present: BenchAccumulator::with_capacity(n),
            hit_region: BenchAccumulator::with_capacity(n),
            total: BenchAccumulator::with_capacity(n),
        }
    }

    pub fn push(&mut self, rec: &PhaseRecord, total_ticks: i64) {
        self.lazy_init.push(rec.lazy_init);
        self.swap_chain_wait.push(rec.swap_chain_wait);
        self.setup.push(rec.setup);
        self.begin_clear.push(rec.begin_clear);
        self.border.push(rec.border);
        self.text.push(rec.text);
        self.flush.push(rec.flush);
        self.end_draw.push(rec.end_draw);
        self.present.push(rec.present);
        self.hit_region.push(rec.hit_region);
        self.total.push(total_ticks);
    }

    pub fn report(&mut self) {
        self.total.report("paint_detailed_total");
        self.lazy_init.report("paint_detailed_lazy_init");
        self.swap_chain_wait.report("paint_detailed_swap_chain_wait");
        self.setup.report("paint_detailed_setup");
        self.begin_clear.report("paint_detailed_begin_clear");
        self.border.report("paint_detailed_border");
        self.text.report("paint_detailed_text");
        self.flush.report("paint_detailed_flush");
        self.end_draw.report("paint_detailed_end_draw");
        self.present.report("paint_detailed_present");
        self.hit_region.report("paint_detailed_hit_region");
    }
}

pub fn paint_bench_detailed_iters() -> Option<usize> {
    let raw = std::env::var("ANEMONE_BENCH_PAINT_DETAILED").ok()?;
    let n: usize = raw.trim().parse().ok()?;
    if n == 0 { None } else { Some(n) }
}

pub fn bench_disable_outline() -> bool {
    matches!(
        std::env::var("ANEMONE_BENCH_PAINT_NO_OUTLINE")
            .ok()
            .as_deref(),
        Some("1") | Some("true")
    )
}

pub fn bench_force_cache_miss() -> bool {
    matches!(
        std::env::var("ANEMONE_BENCH_PAINT_CACHE_MISS")
            .ok()
            .as_deref(),
        Some("1") | Some("true")
    )
}

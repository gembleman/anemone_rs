use std::time::{Duration, Instant};

pub struct BenchAccumulator {
    samples: Vec<Duration>,
}

impl BenchAccumulator {
    pub fn with_capacity(n: usize) -> Self {
        Self {
            samples: Vec::with_capacity(n),
        }
    }

    #[inline]
    pub fn push(&mut self, elapsed: Duration) {
        self.samples.push(elapsed);
    }

    pub fn report(&mut self, label: &str) {
        if self.samples.is_empty() {
            tracing::info!("[bench {label}] (샘플 없음)");
            return;
        }

        self.samples.sort_unstable();
        let n = self.samples.len();
        let min = self.samples[0];
        let max = self.samples[n - 1];
        let p50 = self.samples[n / 2];
        let p99 = self.samples[(n * 99 / 100).min(n - 1)];
        let avg_micros =
            self.samples.iter().map(Duration::as_secs_f64).sum::<f64>() * 1_000_000.0 / n as f64;

        let line = format!(
            "[bench {label}] n={n} avg={:.1}us p50={:.1}us p99={:.1}us min={:.1}us max={:.1}us",
            avg_micros,
            p50.as_secs_f64() * 1_000_000.0,
            p99.as_secs_f64() * 1_000_000.0,
            min.as_secs_f64() * 1_000_000.0,
            max.as_secs_f64() * 1_000_000.0,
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
    pub lazy_init: Duration,
    pub swap_chain_wait: Duration,
    pub setup: Duration,
    pub begin_clear: Duration,
    pub border: Duration,
    pub text: Duration,
    pub end_draw: Duration,
    pub present: Duration,
    pub hit_region: Duration,
}

impl PhaseRecord {
    pub fn new() -> Self {
        Self {
            lazy_init: Duration::ZERO,
            swap_chain_wait: Duration::ZERO,
            setup: Duration::ZERO,
            begin_clear: Duration::ZERO,
            border: Duration::ZERO,
            text: Duration::ZERO,
            end_draw: Duration::ZERO,
            present: Duration::ZERO,
            hit_region: Duration::ZERO,
        }
    }

    #[inline]
    pub fn add(&mut self, field: PhaseField, since: Instant) -> Instant {
        let now = Instant::now();
        let delta = now.duration_since(since);
        match field {
            PhaseField::LazyInit => self.lazy_init += delta,
            PhaseField::SwapChainWait => self.swap_chain_wait += delta,
            PhaseField::Setup => self.setup += delta,
            PhaseField::BeginClear => self.begin_clear += delta,
            PhaseField::Border => self.border += delta,
            PhaseField::Text => self.text += delta,
            PhaseField::EndDraw => self.end_draw += delta,
            PhaseField::Present => self.present += delta,
            PhaseField::HitRegion => self.hit_region += delta,
        }
        now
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
pub fn phase_now() -> Option<Instant> {
    PHASE_RECORDER.with(|cell| {
        let borrow = cell.borrow();
        match borrow.as_ref() {
            Some(_) => Some(Instant::now()),
            None => None,
        }
    })
}

#[inline]
pub fn phase_record(field: PhaseField, since: Option<Instant>) -> Option<Instant> {
    PHASE_RECORDER.with(|cell| {
        let mut borrow = cell.borrow_mut();
        match (borrow.as_mut(), since) {
            (Some(rec), Some(since)) => Some(rec.add(field, since)),
            _ => None,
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
            end_draw: BenchAccumulator::with_capacity(n),
            present: BenchAccumulator::with_capacity(n),
            hit_region: BenchAccumulator::with_capacity(n),
            total: BenchAccumulator::with_capacity(n),
        }
    }

    pub fn push(&mut self, rec: &PhaseRecord, total: Duration) {
        self.lazy_init.push(rec.lazy_init);
        self.swap_chain_wait.push(rec.swap_chain_wait);
        self.setup.push(rec.setup);
        self.begin_clear.push(rec.begin_clear);
        self.border.push(rec.border);
        self.text.push(rec.text);
        self.end_draw.push(rec.end_draw);
        self.present.push(rec.present);
        self.hit_region.push(rec.hit_region);
        self.total.push(total);
    }

    pub fn report(&mut self) {
        self.total.report("paint_detailed_total");
        self.lazy_init.report("paint_detailed_lazy_init");
        self.swap_chain_wait
            .report("paint_detailed_swap_chain_wait");
        self.setup.report("paint_detailed_setup");
        self.begin_clear.report("paint_detailed_begin_clear");
        self.border.report("paint_detailed_border");
        self.text.report("paint_detailed_text");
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

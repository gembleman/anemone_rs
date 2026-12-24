use super::{App, bench};
use crate::bench_mem::MemSnapshot;

fn arm_bench_watchdog(seconds: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(seconds));
        eprintln!("[bench] watchdog: 벤치가 {seconds}초 안에 끝나지 않아 강제 종료합니다");
        std::process::exit(1);
    });
}

impl App {
    pub(super) fn run_paint_bench(&mut self, iters: usize) {
        arm_bench_watchdog(90);
        let was_watching = self.clipboard.is_watching();
        if was_watching {
            let _ = self.clipboard.stop();
        }

        const WARMUP: usize = 16;
        for _ in 0..WARMUP {
            if let Err(e) = self.paint() {
                tracing::warn!("bench warmup paint failed: {e}");
                return;
            }
        }

        let mut acc = bench::BenchAccumulator::with_capacity(iters);
        let mem_before = MemSnapshot::now();
        for _ in 0..iters {
            let started = std::time::Instant::now();
            if let Err(e) = self.paint() {
                tracing::warn!("bench paint failed: {e}");
                if was_watching {
                    let _ = self.clipboard.start();
                }
                return;
            }
            acc.push(started.elapsed());
        }
        let mem = MemSnapshot::now().delta(mem_before);
        acc.report("paint");
        mem.report_per("paint", iters);

        if was_watching {
            let _ = self.clipboard.start();
        }
    }

    pub(super) fn run_paint_bench_detailed(&mut self, iters: usize) {
        arm_bench_watchdog(90);
        const WARMUP: usize = 16;

        let was_watching = self.clipboard.is_watching();
        if was_watching {
            let _ = self.clipboard.stop();
        }

        let no_outline = bench::bench_disable_outline();
        let saved_style = if no_outline {
            let original = self.model.config.effective().translation_style.clone();
            self.model.config.change(
                |config| {
                    let mut style = config.translation_style.clone();
                    style.outline1_size = 0;
                    style.outline2_size = 0;
                    style.shadow_enabled = false;
                    style
                },
                |target, style| target.translation_style = style,
            );
            Some(original)
        } else {
            None
        };

        let force_cache_miss = bench::bench_force_cache_miss();
        let saved_text = if force_cache_miss {
            Some(self.model.runtime.translated_text.clone())
        } else {
            None
        };

        for _ in 0..WARMUP {
            if let Err(e) = self.paint() {
                tracing::warn!("bench detailed warmup paint failed: {e}");
                if let Some(s) = saved_style {
                    self.model
                        .config
                        .change(|_| s, |target, style| target.translation_style = style);
                }
                if let Some(t) = saved_text {
                    self.model.runtime.translated_text = t;
                }
                if was_watching {
                    let _ = self.clipboard.start();
                }
                return;
            }
        }

        let mut phased = bench::PhasedBenchAccumulator::with_capacity(iters);
        let mem_before = MemSnapshot::now();
        for i in 0..iters {
            if let Some(orig) = saved_text.as_ref() {
                self.model.runtime.translated_text = format!("{orig}#{i}");
            }
            bench::phase_begin();
            let started = std::time::Instant::now();
            if let Err(e) = self.paint() {
                tracing::warn!("bench detailed paint failed: {e}");
                bench::phase_end();
                if let Some(s) = saved_style {
                    self.model
                        .config
                        .change(|_| s, |target, style| target.translation_style = style);
                }
                if let Some(t) = saved_text {
                    self.model.runtime.translated_text = t;
                }
                if was_watching {
                    let _ = self.clipboard.start();
                }
                return;
            }
            if let Some(rec) = bench::phase_end() {
                phased.push(&rec, started.elapsed());
            }
        }
        let mem = MemSnapshot::now().delta(mem_before);
        phased.report();
        mem.report_per("paint_detailed", iters);

        if let Some(s) = saved_style {
            self.model
                .config
                .change(|_| s, |target, style| target.translation_style = style);
        }
        if let Some(t) = saved_text {
            self.model.runtime.translated_text = t;
        }
        if was_watching {
            let _ = self.clipboard.start();
        }
    }
}

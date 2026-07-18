use super::{App, bench};

impl App {
    pub(super) fn run_paint_bench(&mut self, iters: usize) {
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
        acc.report("paint");

        if was_watching {
            let _ = self.clipboard.start();
        }
    }

    pub(super) fn run_paint_bench_detailed(&mut self, iters: usize) {
        const WARMUP: usize = 16;

        let was_watching = self.clipboard.is_watching();
        if was_watching {
            let _ = self.clipboard.stop();
        }

        let no_outline = bench::bench_disable_outline();
        let saved_style = if no_outline {
            let cfg = &mut self.model.config;
            let original = cfg.translation_style.clone();
            cfg.translation_style.outline1_size = 0;
            cfg.translation_style.outline2_size = 0;
            cfg.translation_style.shadow_enabled = false;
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
                    self.model.config.translation_style = s;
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
        for i in 0..iters {
            if let Some(orig) = saved_text.as_ref() {
                self.model.runtime.translated_text = format!("{}#{}", orig, i);
            }
            bench::phase_begin();
            let started = std::time::Instant::now();
            if let Err(e) = self.paint() {
                tracing::warn!("bench detailed paint failed: {e}");
                bench::phase_end();
                if let Some(s) = saved_style {
                    self.model.config.translation_style = s;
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
        phased.report();

        if let Some(s) = saved_style {
            self.model.config.translation_style = s;
        }
        if let Some(t) = saved_text {
            self.model.runtime.translated_text = t;
        }
        if was_watching {
            let _ = self.clipboard.start();
        }
    }
}

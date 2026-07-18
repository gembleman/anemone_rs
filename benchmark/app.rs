use super::{App, bench};

impl App {
    pub(super) fn run_paint_bench(&mut self, iters: usize) {
        let was_watching = self.clipboard.is_watching();
        if was_watching {
            self.clipboard.stop();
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
            let t0 = acc.timer().now();
            if let Err(e) = self.paint() {
                tracing::warn!("bench paint failed: {e}");
                if was_watching {
                    self.clipboard.start();
                }
                return;
            }
            let t1 = acc.timer().now();
            acc.push(t1 - t0);
        }
        acc.report("paint");

        if was_watching {
            self.clipboard.start();
        }
    }

    pub(super) fn run_paint_bench_detailed(&mut self, iters: usize) {
        const WARMUP: usize = 16;

        let was_watching = self.clipboard.is_watching();
        if was_watching {
            self.clipboard.stop();
        }

        let no_outline = bench::bench_disable_outline();
        let saved_style = if no_outline {
            let mut cfg = self.config.borrow_mut();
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
            Some(self.state.current_text.clone())
        } else {
            None
        };

        for _ in 0..WARMUP {
            if let Err(e) = self.paint() {
                tracing::warn!("bench detailed warmup paint failed: {e}");
                if let Some(s) = saved_style {
                    self.config.borrow_mut().translation_style = s;
                }
                if let Some(t) = saved_text {
                    self.state.current_text = t;
                }
                if was_watching {
                    self.clipboard.start();
                }
                return;
            }
        }

        let mut phased = bench::PhasedBenchAccumulator::with_capacity(iters);
        let outer_timer = bench::QpcTimer::new();
        for i in 0..iters {
            if let Some(orig) = saved_text.as_ref() {
                self.state.current_text = format!("{}#{}", orig, i);
            }
            bench::phase_begin();
            let t0 = outer_timer.now();
            if let Err(e) = self.paint() {
                tracing::warn!("bench detailed paint failed: {e}");
                bench::phase_end();
                if let Some(s) = saved_style {
                    self.config.borrow_mut().translation_style = s;
                }
                if let Some(t) = saved_text {
                    self.state.current_text = t;
                }
                if was_watching {
                    self.clipboard.start();
                }
                return;
            }
            let t1 = outer_timer.now();
            if let Some(rec) = bench::phase_end() {
                phased.push(&rec, t1 - t0);
            }
        }
        phased.report();

        if let Some(s) = saved_style {
            self.config.borrow_mut().translation_style = s;
        }
        if let Some(t) = saved_text {
            self.state.current_text = t;
        }
        if was_watching {
            self.clipboard.start();
        }
    }
}

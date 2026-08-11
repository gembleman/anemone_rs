use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

static ALLOC_TOTAL: AtomicU64 = AtomicU64::new(0);
static ALLOC_CURRENT: AtomicU64 = AtomicU64::new(0);
static ALLOC_PEAK: AtomicU64 = AtomicU64::new(0);

pub struct CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            track_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        ALLOC_CURRENT.fetch_sub(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            let old = layout.size() as i64;
            let new = new_size as i64;
            match new - old {
                0 => {}
                delta if delta > 0 => track_alloc(delta as usize),
                delta => {
                    ALLOC_CURRENT.fetch_sub((-delta) as u64, Ordering::Relaxed);
                }
            }
        }
        new_ptr
    }
}

fn track_alloc(size: usize) {
    ALLOC_TOTAL.fetch_add(size as u64, Ordering::Relaxed);
    let current =
        ALLOC_CURRENT.fetch_add(size as u64, Ordering::Relaxed) + size as u64;
    ALLOC_PEAK.fetch_max(current, Ordering::Relaxed);
}

#[derive(Clone, Copy, Default)]
pub struct MemSnapshot {
    pub total_bytes: u64,
    pub live_bytes: u64,
    pub peak_bytes: u64,
}

impl MemSnapshot {
    pub fn now() -> Self {
        Self {
            total_bytes: ALLOC_TOTAL.load(Ordering::Relaxed),
            live_bytes: ALLOC_CURRENT.load(Ordering::Relaxed),
            peak_bytes: ALLOC_PEAK.load(Ordering::Relaxed),
        }
    }

    pub fn delta(&self, start: MemSnapshot) -> MemDelta {
        MemDelta {
            total_delta: self.total_bytes - start.total_bytes,
            live_delta: self.live_bytes.saturating_sub(start.live_bytes),
            peak: self.peak_bytes.max(start.peak_bytes),
        }
    }
}

pub struct MemDelta {
    pub total_delta: u64,
    pub live_delta: u64,
    pub peak: u64,
}

impl MemDelta {
    pub fn report_per(&self, label: &str, units: usize) {
        let per = if units == 0 {
            0.0
        } else {
            self.total_delta as f64 / units as f64
        };
        let line = format!(
            "[mem {label}] churn={:.1}MB ({:.0}B/unit) live_delta={:.1}MB peak={:.1}MB",
            self.total_delta as f64 / 1_048_576.0,
            per,
            self.live_delta as f64 / 1_048_576.0,
            self.peak as f64 / 1_048_576.0,
        );
        eprintln!("{line}");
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

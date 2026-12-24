use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const RELEASE_LIMIT: Duration = Duration::from_secs(3);

pub(crate) struct TempPath(PathBuf);

impl TempPath {
    pub(crate) fn new(name: &str, extension: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        Self(std::env::temp_dir().join(format!(
            "anemone_{name}_{}_{}{extension}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        )))
    }

    fn remove(&self) -> std::io::Result<()> {
        if self.0.is_dir() {
            std::fs::remove_dir_all(&self.0)
        } else {
            std::fs::remove_file(&self.0)
        }
    }
}

impl Deref for TempPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        let deadline = Instant::now() + RELEASE_LIMIT;
        while self.remove().is_err() && self.0.exists() {
            if Instant::now() >= deadline {
                eprintln!("{} is still in use", self.0.display());
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tracing_subscriber::filter::{LevelFilter, filter_fn};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, fmt};

pub const LOG_FILE_BYTES: u64 = 1024 * 1024;
pub const LOG_FILE_COUNT: usize = 4;

pub const APP_LOG_NAME: &str = "anemone.log";

pub struct RollingLogWriter {
    directory: PathBuf,
    name: String,
    limit: u64,
    file: Option<File>,
    length: u64,
}

impl RollingLogWriter {
    pub fn open(directory: &Path) -> io::Result<Self> {
        Self::open_named(directory, APP_LOG_NAME, LOG_FILE_BYTES)
    }

    pub fn open_named(directory: &Path, name: &str, limit: u64) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let path = directory.join(name);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let length = file.metadata().map_or(0, |metadata| metadata.len());
        Ok(Self {
            directory: directory.to_path_buf(),
            name: name.to_string(),
            limit: limit.max(1),
            file: Some(file),
            length,
        })
    }

    fn generation_path(&self, generation: usize) -> PathBuf {
        self.directory.join(format!("{}.{generation}", self.name))
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file.take();
        let oldest = self.generation_path(LOG_FILE_COUNT - 1);
        if oldest.exists() {
            fs::remove_file(oldest)?;
        }
        for generation in (1..LOG_FILE_COUNT - 1).rev() {
            let source = self.generation_path(generation);
            if source.exists() {
                fs::rename(source, self.generation_path(generation + 1))?;
            }
        }
        let current = self.directory.join(&self.name);
        if current.exists() {
            fs::rename(&current, self.generation_path(1))?;
        }
        self.file = Some(
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(current)?,
        );
        self.length = 0;
        Ok(())
    }
}

impl Write for RollingLogWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.length > 0 && self.length.saturating_add(buffer.len() as u64) > self.limit {
            self.rotate()?;
        }
        let allowed = (self.limit - self.length).min(buffer.len() as u64) as usize;
        let written = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("log file is closed"))?
            .write(&buffer[..allowed])?;
        self.length += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("log file is closed"))?
            .flush()
    }
}

struct AsyncLogWriter {
    sender: std::sync::mpsc::SyncSender<Vec<u8>>,
}

static LOG_THREADS: std::sync::Mutex<Vec<LogThread>> = std::sync::Mutex::new(Vec::new());

struct LogThread {
    sender: std::sync::mpsc::SyncSender<Vec<u8>>,
    handle: std::thread::JoinHandle<()>,
}

pub fn flush_and_stop() {
    let threads = {
        let mut slot = LOG_THREADS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *slot)
    };
    for thread in &threads {
        let _ = thread.sender.try_send(Vec::new());
    }
    let start = std::time::Instant::now();
    const MAX_WAIT: std::time::Duration = std::time::Duration::from_millis(500);
    for thread in threads {
        while !thread.handle.is_finished() && start.elapsed() < MAX_WAIT {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if thread.handle.is_finished() {
            let _ = thread.handle.join();
        }
    }
}

const LOG_QUEUE_LINES: usize = 4096;

const LOG_BATCH_BYTES: usize = 64 * 1024;

impl AsyncLogWriter {
    fn spawn(mut writer: RollingLogWriter) -> Self {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<Vec<u8>>(LOG_QUEUE_LINES);
        let handle = std::thread::Builder::new()
            .name("anemone-log".to_string())
            .spawn(move || {
                while let Ok(first) = receiver.recv() {
                    if first.is_empty() {
                        break;
                    }
                    let mut batch = first;
                    let mut stopping = false;
                    while batch.len() < LOG_BATCH_BYTES {
                        match receiver.try_recv() {
                            Ok(next) if next.is_empty() => {
                                stopping = true;
                                break;
                            }
                            Ok(next) => batch.extend_from_slice(&next),
                            Err(_) => break,
                        }
                    }
                    let mut rest = &batch[..];
                    while !rest.is_empty() {
                        match writer.write(rest) {
                            Ok(0) | Err(_) => break,
                            Ok(written) => rest = &rest[written..],
                        }
                    }
                    let _ = writer.flush();
                    if stopping {
                        break;
                    }
                }
                let _ = writer.flush();
            })
            .expect("로그 스레드를 만들지 못했습니다");
        LOG_THREADS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(LogThread {
                sender: sender.clone(),
                handle,
            });
        Self { sender }
    }
}

impl Write for AsyncLogWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let _ = self.sender.try_send(buffer.to_vec());
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub const LUNAHOOK_TARGET: &str = "lunahook";

pub const HOOK_LOG_NAME: &str = "lunahook.log";

const HOOK_LOG_FILE_BYTES: u64 = 4 * 1024 * 1024;

pub fn init(hook_debug_log: bool) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    crate::runtime::ensure_data_directories()?;
    let logs = crate::runtime::logs_dir();

    let app_layer = fmt::layer()
        .with_target(false)
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(AsyncLogWriter::spawn(
            RollingLogWriter::open(&logs)?,
        )))
        .with_filter(LevelFilter::from_level(configured_level()))
        .with_filter(filter_fn(|metadata| metadata.target() != LUNAHOOK_TARGET));

    let hook_layer = hook_debug_log
        .then(|| {
            RollingLogWriter::open_named(&logs, HOOK_LOG_NAME, HOOK_LOG_FILE_BYTES).map(|writer| {
                fmt::layer()
                    .with_target(false)
                    .with_ansi(false)
                    .with_writer(std::sync::Mutex::new(AsyncLogWriter::spawn(writer)))
                    .with_filter(LevelFilter::INFO)
                    .with_filter(filter_fn(|metadata| metadata.target() == LUNAHOOK_TARGET))
            })
        })
        .transpose()?;

    tracing_subscriber::registry()
        .with(app_layer)
        .with(hook_layer)
        .try_init()?;
    Ok(())
}

fn configured_level() -> tracing::Level {
    let default = if cfg!(debug_assertions) {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    };
    match std::env::var("ANEMONE_LOG")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "trace" => tracing::Level::TRACE,
        "debug" => tracing::Level::DEBUG,
        "info" => tracing::Level::INFO,
        "warn" | "warning" => tracing::Level::WARN,
        "error" => tracing::Level::ERROR,
        _ => default,
    }
}

pub fn report_init_failure(error: &dyn std::fmt::Display) {
    let message = format!("로그 초기화 실패(애플리케이션은 계속 실행): {error}");
    eprintln!("{message}");
    use windows_sys::Win32::System::Diagnostics::Debug::OutputDebugStringW;
    let wide: Vec<u16> = message.encode_utf16().chain([0]).collect();
    unsafe { OutputDebugStringW(wide.as_ptr()) };
}

#[cfg(test)]
#[path = "../tests/unit/logging.rs"]
mod tests;

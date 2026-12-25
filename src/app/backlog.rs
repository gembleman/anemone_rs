use std::borrow::Cow;
use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::file_trans::{FileTranslationError, PendingOutput};
use crate::sync_util::lock_or_recover;

pub const MAX_BACKLOG_ENTRIES: usize = 1_000;
pub const MAX_BACKLOG_TEXT_BYTES: usize = 4 * 1024 * 1024;
const EXPORT_FALLBACK_BYTES: usize = 64 * 1024;
const MAX_EXPORT_BUFFER_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Name,
    Original,
    Translation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledText<'a> {
    pub text: Cow<'a, str>,
    pub kind: TextKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum BacklogFilter {
    Original,
    Translation,
    #[default]
    All,
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub name: Option<String>,
    pub original: String,
    pub translation: Option<String>,
}

impl LogEntry {
    pub fn new(original: String) -> Self {
        Self {
            name: None,
            original,
            translation: None,
        }
    }

    pub fn with_translation(mut self, translation: String) -> Self {
        self.translation = Some(translation);
        self
    }
}

#[derive(Clone, Default)]
pub struct BacklogStore {
    entries: VecDeque<Arc<LogEntry>>,
    text_bytes: usize,
}

impl BacklogStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_snapshot(&self) -> Result<Self, std::collections::TryReserveError> {
        let mut entries = VecDeque::new();
        entries.try_reserve(self.entries.len())?;
        entries.extend(self.entries.iter().cloned());
        Ok(Self {
            entries,
            text_bytes: self.text_bytes,
        })
    }

    pub fn push(&mut self, entry: LogEntry) -> bool {
        self.text_bytes = self.text_bytes.saturating_add(entry_text_bytes(&entry));
        self.entries.push_back(Arc::new(entry));

        let mut evicted = false;
        while self.entries.len() > MAX_BACKLOG_ENTRIES
            || (self.text_bytes > MAX_BACKLOG_TEXT_BYTES && self.entries.len() > 1)
        {
            let Some(removed) = self.entries.pop_front() else {
                tracing::warn!("backlog eviction loop found no entry to remove; stopping early");
                break;
            };
            self.text_bytes = self.text_bytes.saturating_sub(entry_text_bytes(&removed));
            evicted = true;
        }
        evicted
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.text_bytes = 0;
    }

    pub fn render(
        &self,
        filter: BacklogFilter,
        add_linefeed: bool,
    ) -> impl Iterator<Item = StyledText<'_>> {
        self.entries
            .iter()
            .flat_map(move |entry| Self::render_entry(entry, filter, add_linefeed))
    }

    pub fn render_entry(
        entry: &LogEntry,
        filter: BacklogFilter,
        add_linefeed: bool,
    ) -> impl Iterator<Item = StyledText<'_>> {
        let name = entry
            .name
            .as_deref()
            .filter(|_| filter != BacklogFilter::Translation)
            .map(|name| StyledText {
                text: format!("[{name}] ").into(),
                kind: TextKind::Name,
            });
        let original = (filter != BacklogFilter::Translation)
            .then_some((entry.original.as_str(), TextKind::Original));
        let translation = entry
            .translation
            .as_deref()
            .filter(|_| filter != BacklogFilter::Original)
            .map(|text| (text, TextKind::Translation));
        name.into_iter()
            .chain(
                original
                    .into_iter()
                    .chain(translation)
                    .flat_map(move |(text, kind)| {
                        [
                            Some(StyledText {
                                text: text.into(),
                                kind,
                            }),
                            add_linefeed.then_some(StyledText {
                                text: "\r\n".into(),
                                kind,
                            }),
                        ]
                        .into_iter()
                        .flatten()
                    }),
            )
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entry_from_back(&self, back_index: usize) -> Option<&LogEntry> {
        let index = self.entries.len().checked_sub(back_index + 1)?;
        self.entries.get(index).map(Arc::as_ref)
    }

    pub fn render_entry_lengths(
        &self,
        filter: BacklogFilter,
        add_linefeed: bool,
    ) -> impl Iterator<Item = usize> + '_ {
        self.entries.iter().map(move |entry| {
            Self::render_entry(entry, filter, add_linefeed)
                .map(|segment| view_length(&segment.text))
                .sum()
        })
    }

    pub fn export_utf8(&self, path: &Path) -> Result<(), BacklogExportError> {
        let mut output = PendingOutput::create(path)?;
        self.write_export(&mut output)
            .map_err(|source| BacklogExportError::Write {
                path: path.to_path_buf(),
                source,
            })?;
        output.persist()?;
        Ok(())
    }

    pub fn write_export(&self, writer: impl Write) -> std::io::Result<()> {
        let output_bytes = 3 + self
            .entries
            .iter()
            .map(|entry| {
                entry_text_bytes(entry)
                    + 4
                    + entry.name.as_ref().map_or(0, |_| 3)
                    + entry.translation.as_ref().map_or(0, |_| 2)
            })
            .sum::<usize>();
        let capacity = output_bytes.div_ceil(2).min(MAX_EXPORT_BUFFER_BYTES);
        let mut buffer = Self::try_export_buffer(capacity);
        self.write_export_with_buffer(writer, buffer.as_deref_mut())
    }

    fn try_export_buffer(capacity: usize) -> Option<Vec<u8>> {
        if capacity <= EXPORT_FALLBACK_BYTES {
            return None;
        }
        let mut buffer = Vec::new();
        buffer.try_reserve_exact(capacity).ok()?;
        buffer.resize(capacity, 0);
        Some(buffer)
    }

    fn write_export_with_buffer(
        &self,
        writer: impl Write,
        buffer: Option<&mut [u8]>,
    ) -> std::io::Result<()> {
        let mut fallback = [0; EXPORT_FALLBACK_BYTES];
        self.write_export_buffered(writer, buffer.unwrap_or(&mut fallback))
    }

    fn write_export_buffered(
        &self,
        mut writer: impl Write,
        buffer: &mut [u8],
    ) -> std::io::Result<()> {
        if buffer.is_empty() {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let mut used = 0;
        {
            let mut append = |mut bytes: &[u8]| -> std::io::Result<()> {
                while !bytes.is_empty() {
                    let count = bytes.len().min(buffer.len() - used);
                    buffer[used..used + count].copy_from_slice(&bytes[..count]);
                    used += count;
                    bytes = &bytes[count..];
                    if used == buffer.len() {
                        writer.write_all(buffer)?;
                        used = 0;
                    }
                }
                Ok(())
            };
            append(&[0xEF, 0xBB, 0xBF])?;
            for entry in &self.entries {
                if let Some(name) = &entry.name {
                    append(b"[")?;
                    append(name.as_bytes())?;
                    append(b"] ")?;
                }
                append(entry.original.as_bytes())?;
                append(b"\r\n")?;
                if let Some(translation) = &entry.translation {
                    append(translation.as_bytes())?;
                    append(b"\r\n")?;
                }
                append(b"\r\n")?;
            }
        }
        writer.write_all(&buffer[..used])?;
        writer.flush()
    }
}

pub(crate) fn view_length(text: &str) -> usize {
    let mut length = 0;
    let mut after_carriage_return = false;
    for character in text.chars().take_while(|&character| character != '\0') {
        if !(after_carriage_return && character == '\n') {
            length += character.len_utf16();
        }
        after_carriage_return = character == '\r';
    }
    length
}

pub(crate) struct ExportTracker {
    active: Mutex<usize>,
    finished: Condvar,
}

struct RunningExport(&'static ExportTracker);

impl Drop for RunningExport {
    fn drop(&mut self) {
        *lock_or_recover(&self.0.active) -= 1;
        self.0.finished.notify_all();
    }
}

impl ExportTracker {
    pub(crate) const fn new() -> Self {
        Self {
            active: Mutex::new(0),
            finished: Condvar::new(),
        }
    }

    pub(crate) fn spawn(&'static self, job: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
        *lock_or_recover(&self.active) += 1;
        let running = RunningExport(self);
        std::thread::Builder::new()
            .name("anemone-backlog-save".into())
            .spawn(move || {
                let _running = running;
                job();
            })
            .map(drop)
    }

    pub(crate) fn wait(&self, timeout: Duration) -> usize {
        let active = lock_or_recover(&self.active);
        let (active, _) = self
            .finished
            .wait_timeout_while(active, timeout, |active| *active > 0)
            .unwrap_or_else(PoisonError::into_inner);
        *active
    }
}

pub(crate) static BACKLOG_EXPORTS: ExportTracker = ExportTracker::new();

fn entry_text_bytes(entry: &LogEntry) -> usize {
    entry
        .name
        .as_ref()
        .map_or(0, String::len)
        .saturating_add(entry.original.len())
        .saturating_add(entry.translation.as_ref().map_or(0, String::len))
}

#[derive(Debug, thiserror::Error)]
pub enum BacklogExportError {
    #[error(transparent)]
    Output(#[from] FileTranslationError),
    #[error("백로그 파일을 쓸 수 없습니다: {path}: {source}")]
    Write {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
}

#[cfg(test)]
#[path = "../../tests/unit/backlog.rs"]
mod tests;

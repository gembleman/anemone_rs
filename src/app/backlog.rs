use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;

pub const MAX_BACKLOG_ENTRIES: usize = 1_000;
pub const MAX_BACKLOG_TEXT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind {
    Name,
    Original,
    Translation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledText {
    pub text: String,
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
    entries: VecDeque<LogEntry>,
    text_bytes: usize,
}

impl BacklogStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn push(&mut self, entry: LogEntry) -> bool {
        self.text_bytes = self.text_bytes.saturating_add(entry_text_bytes(&entry));
        self.entries.push_back(entry);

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

    pub fn render(&self, filter: BacklogFilter, add_linefeed: bool) -> Vec<StyledText> {
        self.entries
            .iter()
            .flat_map(|entry| format_entry(entry, filter, add_linefeed))
            .collect()
    }

    pub fn render_entry(
        entry: &LogEntry,
        filter: BacklogFilter,
        add_linefeed: bool,
    ) -> Vec<StyledText> {
        format_entry(entry, filter, add_linefeed)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn entry_from_back(&self, back_index: usize) -> Option<&LogEntry> {
        let index = self.entries.len().checked_sub(back_index + 1)?;
        self.entries.get(index)
    }

    pub fn render_entry_lengths(&self, filter: BacklogFilter, add_linefeed: bool) -> Vec<usize> {
        self.entries
            .iter()
            .map(|entry| {
                format_entry(entry, filter, add_linefeed)
                    .iter()
                    .map(|segment| segment.text.encode_utf16().count())
                    .sum()
            })
            .collect()
    }

    pub fn export_utf8(&self, path: &Path) -> Result<(), BacklogExportError> {
        let mut file =
            std::fs::File::create(path).map_err(|source| BacklogExportError::Create {
                path: path.to_path_buf(),
                source,
            })?;
        file.write_all(&[0xEF, 0xBB, 0xBF])
            .and_then(|_| file.write_all(self.export_text().as_bytes()))
            .map_err(|source| BacklogExportError::Write {
                path: path.to_path_buf(),
                source,
            })
    }

    fn export_text(&self) -> String {
        let mut content = String::new();
        for entry in &self.entries {
            if let Some(name) = &entry.name {
                content.push_str(&format!("[{name}] "));
            }
            content.push_str(&entry.original);
            content.push_str("\r\n");
            if let Some(translation) = &entry.translation {
                content.push_str(translation);
                content.push_str("\r\n");
            }
            content.push_str("\r\n");
        }
        content
    }
}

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
    #[error("백로그 파일을 만들 수 없습니다: {path}: {source}")]
    Create {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("백로그 파일을 쓸 수 없습니다: {path}: {source}")]
    Write {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn format_entry(entry: &LogEntry, filter: BacklogFilter, add_linefeed: bool) -> Vec<StyledText> {
    let mut segments = Vec::new();
    if let Some(name) = &entry.name
        && filter != BacklogFilter::Translation
    {
        segments.push(StyledText {
            text: format!("[{name}] "),
            kind: TextKind::Name,
        });
    }
    if filter != BacklogFilter::Translation {
        segments.push(StyledText {
            text: entry.original.clone(),
            kind: TextKind::Original,
        });
        if add_linefeed {
            segments.push(StyledText {
                text: "\r\n".into(),
                kind: TextKind::Original,
            });
        }
    }
    if let Some(translation) = &entry.translation
        && filter != BacklogFilter::Original
    {
        segments.push(StyledText {
            text: translation.clone(),
            kind: TextKind::Translation,
        });
        if add_linefeed {
            segments.push(StyledText {
                text: "\r\n".into(),
                kind: TextKind::Translation,
            });
        }
    }
    segments
}

#[cfg(test)]
#[path = "../../tests/unit/backlog.rs"]
mod tests;

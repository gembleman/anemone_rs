use super::FileTranslationError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTranslationSummary {
    pub total_files: usize,
    pub total_lines: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileTranslationProgress {
    TotalFiles(i32),
    TotalLines(i32),
    FileIndex(i32),
    FileName(String),
    FileLines(i32),
    FileProgress(i32),
    TotalProgress(i32),
    Finished(Result<FileTranslationSummary, FileTranslationError>),
}

impl FileTranslationProgress {
    #[cfg(any(test, feature = "benchmark"))]
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Finished(_))
    }
}

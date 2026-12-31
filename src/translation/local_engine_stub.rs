use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::{BatchError, BatchTranslator, LocalEngineConfig};
use crate::update::Version;
use crate::update::check::PublishedPackage;

pub(crate) const AVAILABLE: bool = false;
pub(crate) const DISPLAY_NAME: &str = "로컬 엔진";
pub(crate) const DEFAULT_FOLDER: &str = "local_engine";
pub(crate) const FOLDER_WARNING: &str = "⚠ 이 빌드에는 로컬 엔진이 들어 있지 않습니다.";
pub(crate) const USER_FOLDERS: &[&str] = &[];
const UNAVAILABLE: &str =
    "이 빌드에는 로컬 엔진이 들어 있지 않습니다. 다른 번역 엔진을 선택해 주세요.";

#[allow(dead_code)]
pub(crate) struct LiveTranslation {
    pub(crate) lines: Vec<String>,
    pub(crate) identity: Option<String>,
}

pub(crate) enum LocalEngineProcess {}

impl LocalEngineProcess {
    pub(crate) fn translate_lines(
        &self,
        _lines: &[&str],
        _cancelled: &AtomicBool,
    ) -> Result<LiveTranslation, BatchError> {
        match *self {}
    }
}

impl BatchTranslator for LocalEngineProcess {
    fn translate(
        &self,
        _lines: &[Arc<str>],
        _cancelled: &Arc<AtomicBool>,
    ) -> Result<Vec<Option<String>>, BatchError> {
        match *self {}
    }
}

pub(crate) fn serve_if_requested() -> bool {
    false
}

pub(crate) fn current_engine_name(_name: &str) -> Option<&'static str> {
    None
}

pub(crate) fn rename_former_keys(_table: &mut toml::Table) {}

pub(crate) fn package() -> Option<PublishedPackage> {
    None
}

pub(crate) fn folder_has_engine(_folder: &Path) -> bool {
    false
}

pub(crate) fn configured_files_inside(_folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(Vec::new())
}

pub(crate) fn installed_version(_folder: &Path) -> Option<Version> {
    None
}

pub(crate) fn try_out(_folder: &Path, _cancelled: &AtomicBool) -> Result<(), String> {
    Err(UNAVAILABLE.to_string())
}

pub(crate) fn while_stopped<R>(
    _cancelled: &AtomicBool,
    run: impl FnOnce() -> R,
) -> Result<R, String> {
    Ok(run())
}

pub(crate) fn shared(_config: &LocalEngineConfig) -> Result<Arc<LocalEngineProcess>, String> {
    Err(UNAVAILABLE.to_string())
}

pub(crate) fn recorded_identity(_config: &LocalEngineConfig) -> Option<String> {
    None
}

pub(crate) fn start_in_background(_config: &LocalEngineConfig) {}

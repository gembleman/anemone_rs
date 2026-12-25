use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::UpdateError;
use crate::fs_util::atomic_replace;

const BACKUP_SUFFIX: &str = ".old";

const REPLACE_RETRIES: usize = 5;
const REPLACE_RETRY_DELAY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    ReadyToRestart,
}

pub fn can_write_dir(dir: &Path) -> bool {
    let probe = dir.join(format!(".anemone-write-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn replace_file_in_use(current: &Path, staged: &Path) -> Result<Applied, UpdateError> {
    let directory = current
        .parent()
        .ok_or_else(|| UpdateError::Io(io::Error::other("바꿀 파일 경로에 부모가 없습니다")))?;
    if !can_write_dir(directory) {
        return Err(UpdateError::NotWritable(directory.to_path_buf()));
    }

    let backup = backup_path(current);

    if let Err(error) = std::fs::remove_file(&backup)
        && error.kind() != io::ErrorKind::NotFound
    {
        tracing::debug!("이전 백업을 미리 지우지 못했습니다(계속 진행): {error}");
    }

    replace_with_retry(current, &backup).map_err(|error| {
        tracing::error!("현재 파일을 백업으로 옮기지 못했습니다: {error}");
        UpdateError::Io(error)
    })?;

    if let Err(error) = replace_with_retry(staged, current) {
        tracing::error!("새 파일을 배치하지 못했습니다: {error}");
        return Err(rollback(&backup, current, error));
    }

    Ok(Applied::ReadyToRestart)
}

fn rollback(backup: &Path, current: &Path, cause: io::Error) -> UpdateError {
    match replace_with_retry(backup, current) {
        Ok(()) => {
            tracing::info!("이전 파일로 되돌렸습니다.");
            UpdateError::Io(cause)
        }
        Err(rollback_error) => {
            tracing::error!(
                "롤백에 실패했습니다. 이전 파일이 {}에 남아 있습니다: {rollback_error}",
                backup.display()
            );
            UpdateError::RollbackFailed {
                backup: backup.to_path_buf(),
                cause: cause.to_string(),
            }
        }
    }
}

fn replace_with_retry(source: &Path, destination: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match atomic_replace(source, destination) {
            Ok(()) => return Ok(()),
            Err(error) if attempt < REPLACE_RETRIES && is_transient(&error) => {
                attempt += 1;
                tracing::debug!(
                    "파일이 잠겨 있어 재시도합니다 ({attempt}/{REPLACE_RETRIES}): {error}"
                );
                std::thread::sleep(REPLACE_RETRY_DELAY);
            }
            Err(error) => return Err(error),
        }
    }
}

fn is_transient(error: &io::Error) -> bool {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;

    if let Some(code) = error.raw_os_error() {
        return matches!(
            code,
            ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION
        );
    }
    let text = error.to_string().to_ascii_lowercase();
    ["0x80070005", "0x80070020", "0x80070021"]
        .iter()
        .any(|code| text.contains(code))
}

pub fn backup_path(current: &Path) -> PathBuf {
    let mut name = current.as_os_str().to_owned();
    name.push(BACKUP_SUFFIX);
    PathBuf::from(name)
}

pub fn cleanup_backup() {
    if let Ok(current) = std::env::current_exe() {
        remove_backup_of(&current);
    }
}

pub(crate) fn remove_backup_of(current: &Path) {
    let backup = backup_path(current);
    match std::fs::remove_file(&backup) {
        Ok(()) => tracing::info!("이전 버전 파일을 정리했습니다: {}", backup.display()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            tracing::warn!("이전 버전 파일을 지우지 못했습니다(다음 실행에서 다시 시도): {error}");
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/update/apply.rs"]
mod tests;

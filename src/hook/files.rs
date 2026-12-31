use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use crate::fs_util::{atomic_replace, exclusive_lock, remove_dir_if_present};
use crate::sync_util::wait_for_cancel;
use crate::update::apply::{backup_path, can_write_dir, remove_backup_of, replace_file_in_use};
use crate::update::download::{PackageSource, download_package, parse_checksum};
use crate::update::sha256::{Digest, digest_file, digest_reader};
use crate::update::{GITHUB_OWNER, GITHUB_REPO, MAX_ASSET_BYTES, UpdateError};

pub(super) const X64_DLL: &str = "x64/lunahook_rs64.dll";
pub(super) const X86_DLL: &str = "x86/lunahook_rs32.dll";
pub(super) const X86_INJECTOR: &str = "x86/anemone_inject32.exe";

const FILES: [&str; 3] = [X64_DLL, X86_DLL, X86_INJECTOR];
const PUBLISHED_CHECKSUMS: &str = include_str!(concat!(env!("OUT_DIR"), "/hook_files.sha256"));
const FOLDER_IN_PACKAGE: &str = "hook";
const LOCK_FILE: &str = ".anemone-lock";
const WORKSPACE: &str = ".anemone-download";
const LOCK_POLL: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error)]
pub(crate) enum HookFilesError {
    #[error("후킹 파일 받기를 취소했습니다.")]
    Cancelled,
    #[error("이 버전에 맞는 후킹 파일을 받지 못했습니다.\n\n{0}")]
    Download(#[from] UpdateError),
    #[error("받은 후킹 파일의 압축을 풀 수 없습니다: {0}")]
    Archive(#[from] zip::result::ZipError),
    #[error("받은 후킹 파일이 이 버전의 파일과 다릅니다: {0}")]
    Unexpected(&'static str),
    #[error(
        "후킹 파일을 바꿀 수 없습니다. 후킹했던 게임을 닫고 다시 시도해 주세요.\n\n{path}\n({cause})"
    )]
    InUse { path: PathBuf, cause: String },
    #[error("후킹 파일을 확인할 수 없습니다: {0}")]
    Io(#[from] std::io::Error),
}

pub(crate) struct HookFiles {
    root: PathBuf,
    expected: Vec<(&'static str, Digest)>,
    package: PackageSource,
}

#[must_use]
#[derive(Default)]
pub(crate) struct HeldFiles(Vec<std::fs::File>);

#[derive(Default)]
struct Check {
    current: HeldFiles,
    outdated: Vec<(&'static str, Digest)>,
}

impl HookFiles {
    pub(crate) fn beside_app() -> Self {
        Self::published(
            super::hook_dir(),
            PUBLISHED_CHECKSUMS,
            env!("CARGO_PKG_VERSION"),
        )
    }

    fn published(root: PathBuf, checksums: &str, version: &str) -> Self {
        Self {
            root,
            expected: FILES
                .into_iter()
                .filter_map(|name| Some((name, parse_checksum(checksums, name).ok()?)))
                .collect(),
            package: PackageSource {
                version: version.to_string(),
                url: format!(
                    "https://github.com/{GITHUB_OWNER}/{GITHUB_REPO}/releases/download/v{version}/anemone_rs_hook_v{version}.zip"
                ),
                sha256: None,
                max_bytes: MAX_ASSET_BYTES,
            },
        }
    }

    pub(crate) fn refresh_in_background(self) {
        if self.expected.is_empty() {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("anemone-hook-files".into())
            .spawn(move || match self.ensure(&AtomicBool::new(false), &|| {}) {
                Ok(held) => {
                    drop(held);
                    self.remove_leftovers();
                }
                Err(error) => tracing::warn!(%error, "hook files were not updated"),
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "hook file check thread failed to start");
        }
    }

    pub(crate) fn ensure(
        &self,
        cancelled: &AtomicBool,
        on_update: &dyn Fn(),
    ) -> Result<HeldFiles, HookFilesError> {
        let installed = self.check()?;
        if installed.outdated.is_empty() {
            return Ok(installed.current);
        }
        drop(installed);
        on_update();
        let _lock = self.wait_for_lock(cancelled)?;
        self.update(cancelled)
    }

    fn check(&self) -> std::io::Result<Check> {
        let mut check = Check::default();
        for &(name, expected) in &self.expected {
            match open_unreplaceable(&installed_path(&self.root, name))? {
                Some(file) if digest_reader(&mut &file)? == expected => {
                    check.current.0.push(file);
                }
                _ => check.outdated.push((name, expected)),
            }
        }
        Ok(check)
    }

    fn wait_for_lock(&self, cancelled: &AtomicBool) -> Result<std::fs::File, HookFilesError> {
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err(HookFilesError::Cancelled);
            }
            if let Some(lock) = self.lock()? {
                return Ok(lock);
            }
            std::thread::sleep(LOCK_POLL);
        }
    }

    fn lock(&self) -> Result<Option<std::fs::File>, HookFilesError> {
        std::fs::create_dir_all(&self.root)
            .and_then(|()| exclusive_lock(&self.root.join(LOCK_FILE)))
            .map_err(|error| {
                if can_write_dir(&self.root) {
                    error.into()
                } else {
                    UpdateError::NotWritable(self.root.clone()).into()
                }
            })
    }

    fn update(&self, cancelled: &AtomicBool) -> Result<HeldFiles, HookFilesError> {
        let installed = self.check()?;
        if installed.outdated.is_empty() {
            return Ok(installed.current);
        }
        let workspace = self.root.join(WORKSPACE);
        remove_dir_if_present(&workspace)?;
        std::fs::create_dir_all(&workspace)?;
        let updated = self.fetch_and_replace(&installed.outdated, &workspace, cancelled);
        if let Err(error) = remove_dir_if_present(&workspace) {
            tracing::warn!(%error, "hook file download folder was not removed");
        }
        updated?;
        let updated = self.check()?;
        match updated.outdated.first() {
            Some(&(name, _)) => Err(HookFilesError::Unexpected(name)),
            None => Ok(updated.current),
        }
    }

    fn fetch_and_replace(
        &self,
        outdated: &[(&'static str, Digest)],
        workspace: &Path,
        cancelled: &AtomicBool,
    ) -> Result<(), HookFilesError> {
        tracing::info!(version = %self.package.version, files = outdated.len(), "downloading hook files");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let package = runtime.block_on(async {
            tokio::select! {
                package = download_package(&self.package, workspace.join("package.zip"), |_| {}) => {
                    package.map_err(HookFilesError::from)
                }
                () = wait_for_cancel(cancelled) => Err(HookFilesError::Cancelled),
            }
        })?;
        let mut archive = zip::ZipArchive::new(std::fs::File::open(package.path())?)?;
        let mut staged = Vec::with_capacity(outdated.len());
        for &(name, expected) in outdated {
            let path = workspace.join(name.replace('/', "_"));
            let entry = archive.by_name(&format!("{FOLDER_IN_PACKAGE}/{name}"))?;
            let mut file = std::fs::File::create_new(&path)?;
            std::io::copy(&mut entry.take(MAX_ASSET_BYTES), &mut file)?;
            file.sync_all()?;
            drop(file);
            if digest_file(&path)? != expected {
                return Err(HookFilesError::Unexpected(name));
            }
            staged.push((path, installed_path(&self.root, name)));
        }
        if cancelled.load(Ordering::SeqCst) {
            return Err(HookFilesError::Cancelled);
        }
        for (staged, target) in staged {
            place(&staged, &target)?;
        }
        Ok(())
    }

    fn remove_leftovers(&self) {
        let workspace = self.root.join(WORKSPACE);
        let installed: Vec<PathBuf> = self
            .expected
            .iter()
            .map(|(name, _)| installed_path(&self.root, name))
            .collect();
        if !workspace.exists() && !installed.iter().any(|path| backup_path(path).exists()) {
            return;
        }
        let Ok(Some(_lock)) = self.lock() else {
            return;
        };
        for path in &installed {
            remove_backup_of(path);
        }
        if let Err(error) = remove_dir_if_present(&workspace) {
            tracing::warn!(%error, "unfinished hook file download was not removed");
        }
    }
}

fn open_unreplaceable(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path);
    match opened {
        Ok(file) => Ok(Some(file)),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

pub(super) fn installed_path(root: &Path, name: &str) -> PathBuf {
    root.join(name.replace('/', "\\"))
}

fn place(staged: &Path, target: &Path) -> Result<(), HookFilesError> {
    if let Some(folder) = target.parent() {
        std::fs::create_dir_all(folder)?;
    }
    if !target.exists() {
        return Ok(atomic_replace(staged, target)?);
    }
    replace_file_in_use(target, staged)
        .map(|_| ())
        .map_err(|error| match error {
            UpdateError::NotWritable(_) => error.into(),
            UpdateError::RollbackFailed { cause, .. } => HookFilesError::InUse {
                path: target.to_path_buf(),
                cause,
            },
            other => HookFilesError::InUse {
                path: target.to_path_buf(),
                cause: other.to_string(),
            },
        })
}

#[cfg(test)]
#[path = "../../tests/unit/hook/files.rs"]
mod tests;

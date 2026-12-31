use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    SHFILEOPSTRUCTW, SHFileOperationW,
};

use crate::fs_util::{exclusive_lock, files_under, remove_dir_if_present};
use crate::sync_util::{lock_or_recover, wait_for_cancel};
use crate::translation::local_engine;
use crate::update::download::{DownloadProgress, PackageSource, download_package};
use crate::update::{UpdateError, Version};

const PACKAGE_FILE: &str = "package.zip";
const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;
const COPY_BUFFER_BYTES: usize = 256 * 1024;
const RENAME_LIMIT: Duration = Duration::from_secs(10);
const RENAME_RETRY: Duration = Duration::from_millis(200);

#[derive(Debug, thiserror::Error)]
enum InstallError {
    #[error("내려받기를 취소했습니다.")]
    Cancelled,
    #[error("로컬 엔진 배포 파일을 찾을 수 없습니다.")]
    NotPublished,
    #[error("내려받기 서버에 연결할 수 없습니다. 인터넷 연결을 확인해 주세요. ({0})")]
    Network(String),
    #[error("{0}")]
    Download(UpdateError),
    #[error("압축 파일을 풀 수 없습니다: {0}")]
    Archive(#[from] zip::result::ZipError),
    #[error("압축 파일에 허용되지 않는 경로가 있습니다: {0}")]
    UnsafeName(String),
    #[error("압축을 푼 크기가 상한을 넘습니다.")]
    TooLarge,
    #[error("내려받은 파일에 로컬 엔진이 없습니다.")]
    NoEngine,
    #[error("{0} 폴더에 다른 파일이 있어 설치할 수 없습니다. 폴더를 옮긴 뒤 다시 시도해 주세요.")]
    Occupied(PathBuf),
    #[error("다른 창에서 로컬 엔진을 설치하고 있습니다.")]
    AlreadyInstalling,
    #[error("이미 로컬 엔진이 설치되어 있습니다. 바꾸려면 [업데이트]를 다시 눌러 주세요.")]
    AlreadyInstalled,
    #[error("지금 엔진({0})이 최신 버전입니다.")]
    UpToDate(Version),
    #[error("사용자 사전과 엔진 설정을 읽을 수 없어 엔진을 바꾸지 않았습니다. ({0})")]
    UserFiles(std::io::Error),
    #[error("받은 엔진이 이 프로그램에서 동작하지 않아 설치하지 않았습니다. ({0})")]
    Unusable(String),
    #[error("{0}")]
    EngineBusy(String),
    #[error("{path} 폴더를 교체할 수 없습니다. 이 폴더를 쓰는 프로그램을 닫아 주세요. ({source})")]
    InUse {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("프로그램 폴더에 쓸 수 없습니다. 쓰기 권한과 남은 공간을 확인해 주세요. ({0})")]
    Io(#[from] std::io::Error),
}

impl From<UpdateError> for InstallError {
    fn from(error: UpdateError) -> Self {
        match error {
            UpdateError::Api { code: 404 } => Self::NotPublished,
            UpdateError::Network(cause) => Self::Network(cause),
            UpdateError::Io(error) => Self::Io(error),
            other => Self::Download(other),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    Downloading(DownloadProgress),
    Unpacking,
    Testing,
    WaitingForEngine,
    Replacing,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Installed,
    UpToDate(String),
    Cancelled,
    Failed(String),
}

struct Job {
    progress: Option<Progress>,
    outcome: Option<Outcome>,
}

static JOB: Mutex<Job> = Mutex::new(Job {
    progress: None,
    outcome: None,
});
static CANCELLED: AtomicBool = AtomicBool::new(false);

pub(crate) fn progress() -> Option<Progress> {
    lock_or_recover(&JOB).progress
}

pub(crate) fn has_outcome() -> bool {
    lock_or_recover(&JOB).outcome.is_some()
}

pub(crate) fn take_outcome() -> Option<Outcome> {
    lock_or_recover(&JOB).outcome.take()
}

pub(crate) fn cancel() {
    CANCELLED.store(true, Ordering::SeqCst);
}

pub(crate) fn target_has_engine() -> bool {
    local_engine::folder_has_engine(&InstallPaths::beside_app().target)
}

pub(crate) fn start(replace_existing: bool) {
    {
        let mut job = lock_or_recover(&JOB);
        if job.progress.is_some() {
            return;
        }
        job.progress = Some(Progress::Downloading(DownloadProgress {
            received: 0,
            total: None,
        }));
        job.outcome = None;
        CANCELLED.store(false, Ordering::SeqCst);
    }
    let spawned = std::thread::Builder::new()
        .name("anemone-engine-install".into())
        .spawn(move || {
            let Some(package) = local_engine::package() else {
                finish(Err(InstallError::NotPublished));
                return;
            };
            finish(install(
                package.latest(),
                &InstallPaths::beside_app(),
                replace_existing,
                &CANCELLED,
                &|progress| lock_or_recover(&JOB).progress = Some(progress),
            ));
        });
    if let Err(error) = spawned {
        finish(Err(error.into()));
    }
}

fn finish(result: Result<(), InstallError>) {
    let outcome = match result {
        Ok(()) => Outcome::Installed,
        Err(InstallError::Cancelled) => Outcome::Cancelled,
        Err(error @ InstallError::UpToDate(_)) => Outcome::UpToDate(error.to_string()),
        Err(error) => {
            tracing::warn!(%error, "local engine install failed");
            Outcome::Failed(error.to_string())
        }
    };
    let mut job = lock_or_recover(&JOB);
    job.progress = None;
    job.outcome = Some(outcome);
}

struct InstallPaths {
    target: PathBuf,
    previous: PathBuf,
    workspace: PathBuf,
    lock: PathBuf,
}

impl InstallPaths {
    fn beside_app() -> Self {
        Self::for_target(&crate::runtime::data_dir().join(local_engine::DEFAULT_FOLDER))
    }

    fn for_target(target: &Path) -> Self {
        let sibling = |suffix: &str| {
            let mut name = target.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        };
        Self {
            target: target.to_path_buf(),
            previous: sibling(".anemone-old"),
            workspace: sibling(".anemone-download"),
            lock: sibling(".anemone-lock"),
        }
    }

    fn acquire(&self) -> Result<std::fs::File, InstallError> {
        exclusive_lock(&self.lock)?.ok_or(InstallError::AlreadyInstalling)
    }

    fn restore_interrupted_swap(&self) -> std::io::Result<()> {
        if !self.previous.exists() {
            return Ok(());
        }
        if self.target_is_empty_folder()? {
            std::fs::remove_dir(&self.target)?;
        }
        if !self.target.exists() {
            std::fs::rename(&self.previous, &self.target)?;
        }
        Ok(())
    }

    fn remove_workspace(&self) -> std::io::Result<()> {
        remove_dir_if_present(&self.workspace)
    }

    fn target_is_empty_folder(&self) -> std::io::Result<bool> {
        Ok(self.target.is_dir() && std::fs::read_dir(&self.target)?.next().is_none())
    }

    fn ensure_replaceable(&self, replace_existing: bool) -> Result<(), InstallError> {
        if local_engine::folder_has_engine(&self.target) {
            return if replace_existing {
                Ok(())
            } else {
                Err(InstallError::AlreadyInstalled)
            };
        }
        if !self.target.exists() || self.target_is_empty_folder()? {
            Ok(())
        } else {
            Err(InstallError::Occupied(self.target.clone()))
        }
    }
}

pub(crate) fn recover_interrupted_install() {
    let paths = InstallPaths::beside_app();
    if !paths.previous.exists() && !paths.workspace.exists() {
        return;
    }
    let Ok(lock) = paths.acquire() else { return };
    if let Err(error) = paths.restore_interrupted_swap() {
        tracing::warn!(%error, "local engine folder was not restored");
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("anemone-engine-cleanup".into())
        .spawn(move || {
            let _lock = lock;
            if let Err(error) = paths.remove_workspace() {
                tracing::warn!(%error, "unfinished engine download was not removed");
            }
            discard_previous(&paths);
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "engine cleanup thread failed to start");
    }
}

fn install(
    source: impl Future<Output = Result<PackageSource, UpdateError>>,
    paths: &InstallPaths,
    replace_existing: bool,
    cancelled: &AtomicBool,
    report: &dyn Fn(Progress),
) -> Result<(), InstallError> {
    let _lock = paths.acquire()?;
    paths.restore_interrupted_swap()?;
    paths.ensure_replaceable(replace_existing)?;
    paths.remove_workspace()?;
    std::fs::create_dir_all(&paths.workspace)?;
    let installed = fetch_and_replace(source, paths, replace_existing, cancelled, report);
    if let Err(error) = paths.remove_workspace() {
        tracing::warn!(%error, "engine download folder was not removed");
    }
    installed?;
    discard_previous(paths);
    Ok(())
}

fn fetch_and_replace(
    source: impl Future<Output = Result<PackageSource, UpdateError>>,
    paths: &InstallPaths,
    replace_existing: bool,
    cancelled: &AtomicBool,
    report: &dyn Fn(Progress),
) -> Result<(), InstallError> {
    let archive = paths.workspace.join(PACKAGE_FILE);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let package = runtime.block_on(async {
        tokio::select! {
            package = async {
                let source = source.await?;
                refuse_older_package(&source, &paths.target)?;
                tracing::info!(version = %source.version, "downloading local engine");
                download_package(&source, archive, |progress| {
                    report(Progress::Downloading(progress));
                })
                .await
                .map_err(InstallError::from)
            } => package,
            () = wait_for_cancel(cancelled) => Err(InstallError::Cancelled),
        }
    })?;
    report(Progress::Unpacking);
    let unpacked = paths.workspace.join("files");
    unpack(package.path(), &unpacked, MAX_UNPACKED_BYTES, cancelled)?;
    let engine = engine_root(&unpacked)?;
    let shipped = files_under(&engine)?;
    copy_user_files(&paths.target, &engine, &shipped)?;
    report(Progress::Testing);
    local_engine::try_out(&engine, cancelled).map_err(|reason| {
        if cancelled.load(Ordering::SeqCst) {
            InstallError::Cancelled
        } else {
            InstallError::Unusable(reason)
        }
    })?;
    report(Progress::WaitingForEngine);
    let replaced = local_engine::while_stopped(cancelled, || {
        if cancelled.load(Ordering::SeqCst) {
            return Err(InstallError::Cancelled);
        }
        report(Progress::Replacing);
        paths.ensure_replaceable(replace_existing)?;
        copy_user_files(&paths.target, &engine, &shipped)?;
        replace_folder(&engine, paths)
    });
    replaced.unwrap_or_else(|reason| {
        Err(if cancelled.load(Ordering::SeqCst) {
            InstallError::Cancelled
        } else {
            InstallError::EngineBusy(reason)
        })
    })
}

fn refuse_older_package(source: &PackageSource, installed: &Path) -> Result<(), InstallError> {
    let (Some(installed), Ok(published)) = (
        local_engine::installed_version(installed),
        source.version.parse::<Version>(),
    ) else {
        return Ok(());
    };
    if published > installed {
        Ok(())
    } else {
        Err(InstallError::UpToDate(installed))
    }
}

fn safe_relative_path(name: &str) -> Result<PathBuf, InstallError> {
    let path = PathBuf::from(name.replace('\\', "/"));
    let safe = !name.contains(':')
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if safe {
        Ok(path)
    } else {
        Err(InstallError::UnsafeName(name.to_string()))
    }
}

fn unpack(
    archive: &Path,
    destination: &Path,
    max_bytes: u64,
    cancelled: &AtomicBool,
) -> Result<(), InstallError> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(archive)?)?;
    let mut buffer = vec![0; COPY_BUFFER_BYTES];
    let mut remaining = max_bytes;
    std::fs::create_dir_all(destination)?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let name = entry.name()?.into_owned();
        let path = destination.join(safe_relative_path(&name)?);
        if name.ends_with(['/', '\\']) {
            std::fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::File::create_new(&path)?;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err(InstallError::Cancelled);
            }
            let read = entry
                .read(&mut buffer)
                .map_err(|error| InstallError::Archive(error.into()))?;
            if read == 0 {
                break;
            }
            remaining = remaining
                .checked_sub(read as u64)
                .ok_or(InstallError::TooLarge)?;
            file.write_all(&buffer[..read])?;
        }
        file.sync_all()?;
    }
    Ok(())
}

fn engine_root(unpacked: &Path) -> Result<PathBuf, InstallError> {
    if local_engine::folder_has_engine(unpacked) {
        return Ok(unpacked.to_path_buf());
    }
    for entry in std::fs::read_dir(unpacked)? {
        let folder = entry?.path();
        if local_engine::folder_has_engine(&folder) {
            return Ok(folder);
        }
    }
    Err(InstallError::NoEngine)
}

fn is_shipped_example(file: &Path) -> bool {
    file.file_name()
        .is_some_and(|name| name.to_string_lossy().contains(".example."))
}

fn copy_user_files(
    installed: &Path,
    engine: &Path,
    shipped: &[PathBuf],
) -> Result<(), InstallError> {
    for user_folder in local_engine::USER_FOLDERS {
        let source = installed.join(user_folder);
        let destination = engine.join(user_folder);
        for file in files_under(&source)? {
            let Ok(name) = file.strip_prefix(&source) else {
                continue;
            };
            if is_shipped_example(&file) {
                continue;
            }
            copy_with_folders(&file, &destination.join(name))?;
        }
    }
    let configured =
        local_engine::configured_files_inside(installed).map_err(InstallError::UserFiles)?;
    for name in configured {
        let copy = engine.join(&name);
        if !shipped.contains(&copy) {
            copy_with_folders(&installed.join(&name), &copy)?;
        }
    }
    Ok(())
}

fn copy_with_folders(file: &Path, copy: &Path) -> std::io::Result<()> {
    if let Some(parent) = copy.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(file, copy).map(|_| ())
}

fn replace_folder(engine: &Path, paths: &InstallPaths) -> Result<(), InstallError> {
    discard_previous(paths);
    let had_target = paths.target.exists();
    if had_target {
        rename_when_free(&paths.target, &paths.previous)?;
    }
    let placed = rename_when_free(engine, &paths.target);
    if placed.is_err() && had_target {
        rename_when_free(&paths.previous, &paths.target)?;
    }
    placed
}

fn rename_when_free(from: &Path, to: &Path) -> Result<(), InstallError> {
    let deadline = Instant::now() + RENAME_LIMIT;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(_) if Instant::now() < deadline => std::thread::sleep(RENAME_RETRY),
            Err(source) => {
                return Err(InstallError::InUse {
                    path: from.to_path_buf(),
                    source,
                });
            }
        }
    }
}

fn discard_previous(paths: &InstallPaths) {
    if !paths.previous.exists() {
        return;
    }
    if !local_engine::folder_has_engine(&paths.target) || !move_to_recycle_bin(&paths.previous) {
        tracing::warn!(path = %paths.previous.display(), "previous engine folder was not removed");
    }
}

fn move_to_recycle_bin(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;

    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut operation: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    operation.wFunc = FO_DELETE;
    operation.pFrom = from.as_ptr();
    operation.fFlags =
        (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING)
            as u16;
    let result = unsafe { SHFileOperationW(&mut operation) };
    result == 0 && operation.fAnyOperationsAborted == 0
}

#[cfg(test)]
#[path = "../tests/unit/engine_install.rs"]
mod tests;

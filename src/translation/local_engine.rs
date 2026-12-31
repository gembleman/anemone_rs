use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::{FairMutex, FairMutexGuard};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_BASIC_INFO, FILE_READ_ATTRIBUTES, FileBasicInfo, GetFileInformationByHandleEx,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};

use super::{BatchError, BatchTranslator, LocalEngineConfig};
use crate::fs_util::{file_version, files_under, name_inside};
use crate::update::Version;
use crate::update::check::PublishedPackage;

#[path = "local_engine_host.rs"]
mod host;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub(crate) const DISPLAY_NAME: &str = "hdTrans (로컬)";
pub(crate) const DEFAULT_FOLDER: &str = "hdTrans";
pub(crate) const FOLDER_WARNING: &str =
    "⚠ 폴더에 hdTransEngine.dll이 없습니다. [업데이트]를 누르세요.";
pub(crate) const USER_FOLDERS: &[&str] = &["hdtrans-data/user", "hdtrans-data/ehnd"];
const USER_CONFIG: &str = "hdtrans-data/user/hdtrans.config.yaml";
const ENGINE_LIBRARY: &str = "hdTransEngine.dll";
const ENGINE_FILES: [&str; 2] = [ENGINE_LIBRARY, "hdtrans-data/dicts.hdsnap"];
const TRIAL_LINE: &str = "私は学生です。";
const HOST_ARGUMENT: &str = "--local-engine-host";
static HOST_PROGRAM: OnceLock<PathBuf> = OnceLock::new();
pub(crate) const PACKAGE: PublishedPackage = PublishedPackage {
    repository: "sokcuri/hdTrans",
    asset: "hdTrans-{version}-windows.zip",
    max_bytes: 512 * 1024 * 1024,
};
const READY_TIMEOUT: Duration = Duration::from_secs(180);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(600);
const REQUEST_MAX_LINES: usize = 1000;
const CANCEL_POLL: Duration = Duration::from_millis(50);
const STOP_LIMIT: Duration = Duration::from_secs(30);
static FOLDER_IN_USE: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
struct Request<'a> {
    id: u64,
    lines: &'a [&'a str],
}

#[derive(Serialize, Deserialize)]
struct Response {
    id: u64,
    lines: Option<Vec<String>>,
    identity: Option<String>,
    error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct ReadyLine {
    ready: bool,
    version: Option<String>,
    error: Option<String>,
}

pub(crate) fn serve_if_requested() -> bool {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|argument| argument == HOST_ARGUMENT)
    {
        if let Err(error) = host::serve() {
            eprintln!("{error}");
        }
        return true;
    }
    match std::env::current_exe() {
        Ok(program) => {
            let _ = HOST_PROGRAM.set(program);
        }
        Err(error) => eprintln!("current_exe failed: {error}"),
    }
    false
}

pub(crate) fn folder_has_engine(folder: &Path) -> bool {
    folder.join(ENGINE_LIBRARY).is_file()
}

pub(crate) fn installed_version(folder: &Path) -> Option<Version> {
    if !ENGINE_FILES.iter().all(|file| folder.join(file).is_file()) {
        return None;
    }
    let [major, minor, patch, _] = file_version(&folder.join(ENGINE_LIBRARY))?;
    format!("{major}.{minor}.{patch}").parse().ok()
}

pub(crate) fn try_out(folder: &Path, cancelled: &AtomicBool) -> Result<(), String> {
    let config = LocalEngineConfig {
        folder: folder.to_string_lossy().into_owned(),
    };
    let translated = Client::spawn(&config).and_then(|mut client| {
        client.wait_ready(cancelled)?;
        client.translate(1, &[TRIAL_LINE], cancelled)
    });
    match translated {
        Ok(reply)
            if reply
                .lines
                .iter()
                .all(|line| line != TRIAL_LINE && !line.is_empty()) =>
        {
            Ok(())
        }
        Ok(_) => Err("시험 문장을 번역하지 못했습니다".into()),
        Err(error) => Err(error.to_string()),
    }
}

fn missing_engine_message(folder: &str) -> String {
    format!(
        "{folder} 폴더에 {ENGINE_LIBRARY}이 없습니다. 설정 > 번역에서 [업데이트]를 누르거나 엔진 폴더를 선택하세요."
    )
}

fn file_stamp(path: &Path) -> std::io::Result<Option<(i64, i64, u64)>> {
    use std::os::windows::fs::OpenOptionsExt;

    let file = match std::fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .open(path)
    {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let mut times = FILE_BASIC_INFO::default();
    let read = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            std::ptr::from_mut(&mut times).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if read == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(Some((
        times.LastWriteTime,
        times.ChangeTime,
        file.metadata()?.len(),
    )))
}

#[derive(Default, Deserialize)]
struct UserConfig {
    dicts: Option<Value>,
    userdict: Option<Value>,
    ehnd: Option<Value>,
}

fn configured_paths(base: &Path, value: Option<Value>) -> Vec<PathBuf> {
    let values = match value {
        Some(Value::Array(values)) => values,
        value => value.into_iter().collect(),
    };
    values
        .iter()
        .filter_map(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(|path| base.join(path))
        .collect()
}

fn dictionary_files_in(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        let is_dictionary = path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("txt") || extension.eq_ignore_ascii_case("tsv")
        });
        if is_dictionary {
            files.push(path);
        }
    }
    Ok(files)
}

fn configured_files(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let file = folder.join(USER_CONFIG);
    let config = match std::fs::read_to_string(&file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        text => serde_saphyr::from_str::<Option<UserConfig>>(&text?)
            .map_err(std::io::Error::other)?
            .unwrap_or_default(),
    };
    let base = file.parent().unwrap_or(folder);
    let mut files = Vec::new();
    for path in [config.dicts, config.ehnd]
        .into_iter()
        .flat_map(|value| configured_paths(base, value))
    {
        if path.is_dir() {
            files.extend(files_under(&path)?);
        } else {
            files.push(path);
        }
    }
    for path in configured_paths(base, config.userdict) {
        if path.is_dir() {
            files.extend(dictionary_files_in(&path)?);
        } else {
            files.push(path);
        }
    }
    Ok(files)
}

pub(crate) fn configured_files_inside(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let root = std::path::absolute(folder)?;
    let mut inside = Vec::new();
    for file in configured_files(&root)? {
        let file = std::path::absolute(file)?;
        if let Some(name) = name_inside(&root, &file)
            && file.is_file()
        {
            inside.push(name);
        }
    }
    Ok(inside)
}

fn engine_identity(folder: &Path) -> std::io::Result<String> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut files: Vec<_> = ENGINE_FILES.iter().map(|name| folder.join(name)).collect();
    for name in USER_FOLDERS {
        files.extend(files_under(&folder.join(name))?);
    }
    files.extend(configured_files(folder)?);
    files.sort();
    let mut hasher = DefaultHasher::new();
    for file in &files {
        file.strip_prefix(folder).unwrap_or(file).hash(&mut hasher);
        file_stamp(file)?.hash(&mut hasher);
    }
    Ok(format!("hdTrans:{:016x}", hasher.finish()))
}

struct Reply {
    lines: Vec<String>,
    identity: Option<String>,
}

pub(crate) struct LiveTranslation {
    pub(crate) lines: Vec<String>,
    pub(crate) identity: Option<String>,
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), BatchError> {
    if cancelled.load(Ordering::SeqCst) {
        return Err(BatchError::Cancelled);
    }
    Ok(())
}

fn kill_on_close_job(child: &Child) -> std::io::Result<OwnedHandle> {
    let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if handle.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let configured = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if configured == 0
        || unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(job)
}

struct Client {
    child: Child,
    _job: Option<OwnedHandle>,
    requests: mpsc::Sender<Vec<u8>>,
    lines: mpsc::Receiver<String>,
    ready: bool,
    ready_deadline: Instant,
}

impl Client {
    fn spawn(config: &LocalEngineConfig) -> Result<Self, BatchError> {
        use std::os::windows::process::CommandExt;

        let _folder_in_use = crate::sync_util::lock_or_recover(&FOLDER_IN_USE);
        let folder = PathBuf::from(&config.folder);
        if !folder_has_engine(&folder) {
            return Err(BatchError::Engine(missing_engine_message(&config.folder)));
        }
        let program = HOST_PROGRAM.get().ok_or_else(|| {
            BatchError::Engine("로컬 엔진을 실행할 프로그램 경로를 알 수 없습니다".into())
        })?;
        let mut child = Command::new(program)
            .arg(HOST_ARGUMENT)
            .current_dir(&folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| {
                BatchError::Engine(format!(
                    "로컬 엔진 프로세스를 시작할 수 없습니다 ({}): {error}",
                    program.display()
                ))
            })?;
        let job = kill_on_close_job(&child)
            .inspect_err(|error| tracing::warn!(%error, "local engine job object failed"))
            .ok();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| BatchError::Engine("로컬 엔진 stdin을 열 수 없습니다".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| BatchError::Engine("로컬 엔진 stdout을 열 수 없습니다".into()))?;
        if let Some(stderr) = child.stderr.take() {
            drain_stderr(stderr);
        }
        Ok(Self {
            child,
            _job: job,
            requests: forward_requests(stdin),
            lines: forward_lines(stdout),
            ready: false,
            ready_deadline: Instant::now() + READY_TIMEOUT,
        })
    }

    fn receive(
        &self,
        deadline: Instant,
        cancelled: &AtomicBool,
    ) -> Result<String, RecvTimeoutError> {
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err(RecvTimeoutError::Timeout);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(remaining.min(CANCEL_POLL)) {
                Err(RecvTimeoutError::Timeout) if !remaining.is_zero() => {}
                received => return received,
            }
        }
    }

    fn wait_ready(&mut self, cancelled: &AtomicBool) -> Result<(), BatchError> {
        if self.ready {
            return Ok(());
        }
        let line = self
            .receive(self.ready_deadline, cancelled)
            .map_err(|error| {
                check_cancelled(cancelled).err().unwrap_or_else(|| {
                    BatchError::Engine(match error {
                        RecvTimeoutError::Timeout => "로컬 엔진 준비 시간이 초과되었습니다".into(),
                        RecvTimeoutError::Disconnected => {
                            "로컬 엔진이 준비 응답 없이 종료되었습니다".into()
                        }
                    })
                })
            })?;
        let ready: ReadyLine = serde_json::from_str(&line).map_err(|error| {
            BatchError::Engine(format!("로컬 엔진 준비 응답 파싱 실패: {error}"))
        })?;
        if !ready.ready {
            return Err(BatchError::Engine(format!(
                "로컬 엔진 초기화 실패: {}",
                ready.error.unwrap_or_default()
            )));
        }
        tracing::info!(
            version = ready.version.as_deref().unwrap_or(""),
            "local engine ready"
        );
        self.ready = true;
        Ok(())
    }

    fn translate(
        &mut self,
        id: u64,
        lines: &[&str],
        cancelled: &AtomicBool,
    ) -> Result<Reply, BatchError> {
        let transport = |message: String| BatchError::Transport(message);
        let mut payload = serde_json::to_vec(&Request { id, lines })
            .map_err(|error| transport(format!("로컬 엔진 요청 직렬화 실패: {error}")))?;
        payload.push(b'\n');
        self.requests
            .send(payload)
            .map_err(|_| transport("로컬 엔진 요청 전송 실패".into()))?;
        let deadline = Instant::now() + RESPONSE_TIMEOUT;
        let response = loop {
            let line = self.receive(deadline, cancelled).map_err(|error| {
                check_cancelled(cancelled).err().unwrap_or_else(|| {
                    transport(match error {
                        RecvTimeoutError::Timeout => "로컬 엔진 응답 시간이 초과되었습니다".into(),
                        RecvTimeoutError::Disconnected => {
                            "로컬 엔진이 응답 없이 종료되었습니다".into()
                        }
                    })
                })
            })?;
            let response: Response = serde_json::from_str(&line)
                .map_err(|error| transport(format!("로컬 엔진 응답 파싱 실패: {error}")))?;
            if response.id >= id {
                break response;
            }
        };
        if response.id != id {
            return Err(transport(format!(
                "로컬 엔진 응답 id가 어긋났습니다: 요청 {id}, 응답 {}",
                response.id
            )));
        }
        if let Some(error) = response.error {
            return Err(BatchError::Engine(error));
        }
        match response.lines {
            Some(translated) if translated.len() == lines.len() => Ok(Reply {
                lines: translated,
                identity: response.identity,
            }),
            Some(translated) => Err(transport(format!(
                "로컬 엔진 응답 줄 수가 어긋났습니다: 요청 {}, 응답 {}",
                lines.len(),
                translated.len()
            ))),
            None => Err(transport("로컬 엔진 응답에 lines가 없습니다".into())),
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn forward_requests(mut stdin: ChildStdin) -> mpsc::Sender<Vec<u8>> {
    let (sender, receiver) = mpsc::channel::<Vec<u8>>();
    let spawned = std::thread::Builder::new()
        .name("anemone-local-engine-stdin".into())
        .spawn(move || {
            for payload in receiver {
                if stdin
                    .write_all(&payload)
                    .and_then(|()| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        });
    if let Err(error) = spawned {
        tracing::error!(%error, "local engine stdin writer thread failed to start");
    }
    sender
}

fn forward_lines(stdout: std::process::ChildStdout) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("anemone-local-engine-stdout".into())
        .spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
    if let Err(error) = spawned {
        tracing::error!(%error, "local engine stdout reader thread failed to start");
    }
    receiver
}

fn drain_stderr(stderr: std::process::ChildStderr) {
    let spawned = std::thread::Builder::new()
        .name("anemone-local-engine-stderr".into())
        .spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                tracing::warn!(target: "local_engine", "{line}");
            }
        });
    if let Err(error) = spawned {
        tracing::error!(%error, "local engine stderr reader thread failed to start");
    }
}

struct Session {
    client: Option<Client>,
    next_id: u64,
}

pub(crate) struct LocalEngineProcess {
    config: LocalEngineConfig,
    session: FairMutex<Session>,
    started: AtomicBool,
}

impl LocalEngineProcess {
    fn new(config: LocalEngineConfig) -> Self {
        Self {
            config,
            session: FairMutex::new(Session {
                client: None,
                next_id: 1,
            }),
            started: AtomicBool::new(false),
        }
    }

    fn identity(&self) -> Option<String> {
        if !self.started.load(Ordering::SeqCst) {
            return None;
        }
        engine_identity(Path::new(&self.config.folder)).ok()
    }

    pub(crate) fn ensure_started(&self, cancelled: &AtomicBool) -> Result<(), BatchError> {
        let mut session = self.lock_session(cancelled)?;
        self.ready_client(&mut session, cancelled).map(|_| ())
    }

    pub(crate) fn translate_lines(
        &self,
        lines: &[&str],
        cancelled: &AtomicBool,
    ) -> Result<LiveTranslation, BatchError> {
        let (translated, mut identities) = self.send_in_requests(lines, cancelled)?;
        identities.dedup();
        let identity = match identities.as_mut_slice() {
            [identity] => identity.take(),
            _ => None,
        };
        Ok(LiveTranslation {
            lines: translated,
            identity,
        })
    }

    fn send_in_requests(
        &self,
        lines: &[&str],
        cancelled: &AtomicBool,
    ) -> Result<(Vec<String>, Vec<Option<String>>), BatchError> {
        let mut translated = Vec::with_capacity(lines.len());
        let mut identities = Vec::new();
        for chunk in lines.chunks(REQUEST_MAX_LINES) {
            let reply = self.send_chunk(chunk, cancelled)?;
            translated.extend(reply.lines);
            identities.push(reply.identity);
        }
        Ok((translated, identities))
    }

    fn send_chunk(&self, lines: &[&str], cancelled: &AtomicBool) -> Result<Reply, BatchError> {
        let mut session = self.lock_session(cancelled)?;
        match self.attempt(&mut session, lines, cancelled) {
            Err(BatchError::Transport(first_error)) => {
                tracing::warn!(error = %first_error, "local engine host failed; restarting");
                session.client = None;
                let retried = self.attempt(&mut session, lines, cancelled);
                if matches!(retried, Err(BatchError::Transport(_))) {
                    session.client = None;
                }
                retried
            }
            result => result,
        }
    }

    fn lock_session(
        &self,
        cancelled: &AtomicBool,
    ) -> Result<FairMutexGuard<'_, Session>, BatchError> {
        loop {
            check_cancelled(cancelled)?;
            if let Some(session) = self.session.try_lock_for(CANCEL_POLL) {
                return Ok(session);
            }
        }
    }

    fn attempt(
        &self,
        session: &mut Session,
        lines: &[&str],
        cancelled: &AtomicBool,
    ) -> Result<Reply, BatchError> {
        let id = session.next_id;
        session.next_id += 1;
        self.ready_client(session, cancelled)?
            .translate(id, lines, cancelled)
    }

    fn ready_client<'a>(
        &self,
        session: &'a mut Session,
        cancelled: &AtomicBool,
    ) -> Result<&'a mut Client, BatchError> {
        let mut client = match session.client.take() {
            Some(client) => client,
            None => Client::spawn(&self.config)?,
        };
        match client.wait_ready(cancelled) {
            Ok(()) => {
                self.started.store(true, Ordering::SeqCst);
                Ok(session.client.insert(client))
            }
            Err(BatchError::Cancelled) => {
                session.client = Some(client);
                Err(BatchError::Cancelled)
            }
            Err(error) => Err(error),
        }
    }
}

impl BatchTranslator for LocalEngineProcess {
    fn translate(
        &self,
        lines: &[Arc<str>],
        cancelled: &Arc<AtomicBool>,
    ) -> Result<Vec<Option<String>>, BatchError> {
        let lines = lines.iter().map(AsRef::as_ref).collect::<Vec<&str>>();
        let (translated, _) = self.send_in_requests(&lines, cancelled)?;
        Ok(translated.into_iter().map(Some).collect())
    }
}

static SHARED: Mutex<Option<Arc<LocalEngineProcess>>> = Mutex::new(None);

pub(crate) fn shared(config: &LocalEngineConfig) -> Result<Arc<LocalEngineProcess>, String> {
    let mut slot = SHARED
        .lock()
        .map_err(|_| "로컬 엔진 프로세스 상태가 손상되었습니다".to_string())?;
    if let Some(process) = slot.as_ref()
        && process.config == *config
    {
        return Ok(process.clone());
    }
    let process = Arc::new(LocalEngineProcess::new(config.clone()));
    *slot = Some(process.clone());
    Ok(process)
}

pub(crate) fn while_stopped<R>(
    cancelled: &AtomicBool,
    run: impl FnOnce() -> R,
) -> Result<R, String> {
    let run_alone = || {
        let _folder_in_use = crate::sync_util::lock_or_recover(&FOLDER_IN_USE);
        run()
    };
    let Some(process) = crate::sync_util::lock_or_recover(&SHARED).clone() else {
        return Ok(run_alone());
    };
    let deadline = Instant::now() + STOP_LIMIT;
    let mut session = loop {
        if let Some(session) = process.session.try_lock_for(CANCEL_POLL) {
            break session;
        }
        if cancelled.load(Ordering::SeqCst) || Instant::now() >= deadline {
            return Err(
                "번역이 진행 중이라 엔진을 바꾸지 못했습니다. 번역이 끝난 뒤 다시 시도해 주세요."
                    .into(),
            );
        }
    };
    session.client = None;
    process.started.store(false, Ordering::SeqCst);
    Ok(run_alone())
}

pub(crate) fn recorded_identity(config: &LocalEngineConfig) -> Option<String> {
    let process = crate::sync_util::lock_or_recover(&SHARED)
        .as_ref()
        .filter(|process| process.config == *config)
        .cloned()?;
    process.identity()
}

pub(crate) fn start_in_background(config: &LocalEngineConfig) {
    let Ok(process) = shared(config) else { return };
    let spawned = std::thread::Builder::new()
        .name("anemone-local-engine-start".into())
        .spawn(move || {
            if let Err(error) = process.ensure_started(&AtomicBool::new(false)) {
                tracing::warn!(%error, "local engine background start failed");
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "local engine start thread failed to spawn");
    }
}

#[cfg(test)]
#[path = "../../tests/unit/translation/local_engine.rs"]
pub(crate) mod tests;

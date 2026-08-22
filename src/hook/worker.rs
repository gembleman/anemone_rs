use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use lunahook_rs::params::RawHookParam;
use lunahook_rs::protocol::{MESSAGE_SIZE, SearchParam, TEXT_BUFFER_SIZE};

use super::inject;
use super::pipe_client::{self, FoundHook, Notification, PipeError, PipeServer};
use super::text_bridge::{self, DecodeError, HookText};
use super::{Arch, dll_path, inject32_helper_path};

pub enum HookRequest {
    Attach { pid: u32, process_name: String },
    Detach,
    NewHook(Box<RawHookParam>),
    RemoveHook(u64),
    FindHook(Box<SearchParam>),
}

#[derive(Debug)]
pub enum HookEvent {
    Attached {
        pid: u32,
        arch: Arch,
        process_name: String,
    },
    AttachFailed {
        pid: u32,
        error: String,
    },
    Detached {
        pid: u32,
        by_user: bool,
    },
    Text(HookText),
    FoundHook(FoundHook),
    Info(String),
}

type EventSlot = Arc<Mutex<Vec<HookEvent>>>;

struct SessionShared {
    server: Mutex<Option<Arc<PipeServer>>>,
    stop: AtomicBool,
}

impl SessionShared {
    fn new() -> Self {
        Self {
            server: Mutex::new(None),
            stop: AtomicBool::new(false),
        }
    }

    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

pub struct HookWorker {
    sender: Mutex<Option<Sender<HookRequest>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    events: EventSlot,
}

impl HookWorker {
    pub fn spawn(hwnd: HWND, message: u32) -> Self {
        let (tx, rx) = mpsc::channel::<HookRequest>();
        let events: EventSlot = Arc::new(Mutex::new(Vec::new()));
        let worker_events = Arc::clone(&events);
        let hwnd_raw = hwnd.0 as usize;

        let handle = std::thread::Builder::new()
            .name("anemone-hook".to_string())
            .spawn(move || Self::worker_thread(rx, worker_events, hwnd_raw, message))
            .map_err(|error| tracing::error!("후킹 워커 스레드를 시작하지 못했습니다: {error}"))
            .ok();

        Self {
            sender: Mutex::new(Some(tx)),
            handle: Mutex::new(handle),
            events,
        }
    }

    pub fn request(&self, request: HookRequest) -> Result<(), ()> {
        let sender = self.sender.lock().expect("hook sender poisoned");
        match sender.as_ref() {
            Some(tx) => tx.send(request).map_err(|_| ()),
            None => Err(()),
        }
    }

    pub fn drain_events(&self) -> Vec<HookEvent> {
        let mut events = self.events.lock().expect("hook events poisoned");
        std::mem::take(&mut *events)
    }

    pub fn shutdown(&self) {
        {
            let mut sender = self.sender.lock().expect("hook sender poisoned");
            *sender = None;
        }
        let handle = self.handle.lock().expect("hook handle poisoned").take();
        if let Some(handle) = handle {
            let start = std::time::Instant::now();
            const MAX_WAIT: Duration = Duration::from_millis(2000);
            while !handle.is_finished() && start.elapsed() < MAX_WAIT {
                std::thread::sleep(Duration::from_millis(10));
            }
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                tracing::warn!("hook worker did not finish in {MAX_WAIT:?}, leaving detached");
            }
        }
    }

    fn push_event(events: &EventSlot, hwnd_raw: usize, message: u32, event: HookEvent) {
        events.lock().expect("hook events poisoned").push(event);
        notify(hwnd_raw, message);
    }

    fn worker_thread(rx: Receiver<HookRequest>, events: EventSlot, hwnd_raw: usize, message: u32) {
        let mut session: Option<(u32, Arc<SessionShared>)> = None;

        while let Ok(request) = rx.recv() {
            match request {
                HookRequest::Attach { pid, process_name } => {
                    if let Some((old_pid, old_shared)) = session.take() {
                        stop_session(&old_shared);
                        emit_detached(&events, old_pid, true);
                    }
                    let shared = Arc::new(SessionShared::new());
                    session = Some((pid, Arc::clone(&shared)));
                    Self::run_session(pid, process_name, &shared, &events, hwnd_raw, message);
                }
                HookRequest::Detach => {
                    if let Some((pid, shared)) = session.take() {
                        stop_session(&shared);
                        emit_detached(&events, pid, true);
                    }
                }
                HookRequest::NewHook(hp) => {
                    send_command(&session, pipe_client::build_new_hook(&hp));
                }
                HookRequest::RemoveHook(address) => {
                    send_command(&session, pipe_client::build_remove_hook(address));
                }
                HookRequest::FindHook(sp) => {
                    send_command(&session, pipe_client::build_find_hook(&sp));
                }
            }
        }
        if let Some((_, shared)) = session.take() {
            stop_session(&shared);
        }
    }

    fn run_session(
        pid: u32,
        process_name: String,
        shared: &Arc<SessionShared>,
        events: &EventSlot,
        hwnd_raw: usize,
        message: u32,
    ) {
        let fail = |error: String| {
            Self::push_event(
                events,
                hwnd_raw,
                message,
                HookEvent::AttachFailed { pid, error },
            );
        };

        let arch = match unsafe { inject::detect_arch(pid) } {
            Ok(arch) => arch,
            Err(error) => {
                fail(error.to_string());
                return;
            }
        };
        let dll = dll_path(arch);
        if !dll.is_file() {
            fail(format!("후킹 DLL이 없습니다: {}", dll.display()));
            return;
        }

        let injected = match arch {
            Arch::X64 => unsafe { inject::inject_same_bitness(pid, &dll) },
            Arch::X86 => inject::inject_via_helper(&inject32_helper_path(), pid, &dll),
        };
        if let Err(error) = injected {
            fail(error.to_string());
            return;
        }

        let server = match PipeServer::create(pid).and_then(|server| {
            server.wait_connect()?;
            Ok(server)
        }) {
            Ok(server) => Arc::new(server),
            Err(error @ PipeError::Create(_)) => {
                fail(error.to_string());
                return;
            }
            Err(PipeError::ConnectTimeout) => {
                fail(
                    "게임이 후킹 DLL에 접속하지 않았습니다 (접속 대기 제한 시간 초과)".to_string(),
                );
                return;
            }
            Err(_) => {
                fail("게임이 후킹 DLL에 접속하지 않았습니다".to_string());
                return;
            }
        };
        *shared.server.lock().expect("server slot") = Some(Arc::clone(&server));

        let cwd = match server.handshake() {
            Ok(cwd) => cwd,
            Err(error) => {
                if !shared.is_stopped() {
                    fail(error.to_string());
                }
                return;
            }
        };
        tracing::info!(pid, ?arch, %cwd, "후킹 세션 연결됨");
        debug_assert_eq!(server.pid(), pid);

        Self::push_event(
            events,
            hwnd_raw,
            message,
            HookEvent::Attached {
                pid,
                arch,
                process_name,
            },
        );

        let gdi = pipe_client::build_insert_pc_hooks(0);
        if let Err(error) = server.write_command(&gdi) {
            tracing::warn!("GDI 폴백 후크 설치 명령 실패: {error}");
        }

        let mut buffer = vec![0u8; TEXT_BUFFER_SIZE + MAX_NOTIFICATION_OVERHEAD];
        loop {
            if shared.is_stopped() {
                break;
            }
            let Some(notification) = server.read_notification(&mut buffer) else {
                break;
            };
            match notification {
                Notification::Text(text) => {
                    tracing::trace!(
                        pid = text.process_id,
                        address = text.hook_address,
                        name = %text.hook_name,
                        ctx2 = text.thread_ctx2,
                        "텍스트 수신"
                    );
                    match text_bridge::decode_payload(text.hook_type_flags, 0, &text.payload) {
                        Ok(decoded) if decoded.is_empty() => {}
                        Ok(decoded) => Self::push_event(
                            events,
                            hwnd_raw,
                            message,
                            HookEvent::Text(HookText {
                                source: (text.thread_addr, text.thread_ctx),
                                text: decoded,
                            }),
                        ),
                        Err(DecodeError::NotString) => tracing::trace!(
                            address = text.hook_address,
                            "문자열이 아닌 payload 무시"
                        ),
                    }
                }
                Notification::FoundHook(found) => {
                    tracing::info!(
                        address = found.hook_address,
                        flags = found.hook_type_flags,
                        text = %found.text,
                        "후보 후크 발견"
                    );
                    Self::push_event(events, hwnd_raw, message, HookEvent::FoundHook(found));
                }
                Notification::Info {
                    warning,
                    message: info_message,
                } => {
                    if warning {
                        tracing::warn!(pid, "DLL 경고: {info_message}");
                    } else {
                        tracing::info!(pid, "DLL: {info_message}");
                    }
                    Self::push_event(events, hwnd_raw, message, HookEvent::Info(info_message));
                }
                Notification::Removed(address) => {
                    tracing::debug!(address, "후크 제거 통지")
                }
                Notification::Inserting { address } => {
                    tracing::debug!(address, "후크 설치 진행")
                }
                Notification::Ignored(kind) => tracing::trace!(kind, "무시된 알림"),
            }
        }

        let by_user = shared.is_stopped();
        drop(server);
        *shared.server.lock().expect("server slot") = None;
        if !by_user {
            emit_detached(events, pid, false);
        }
    }
}

const MAX_NOTIFICATION_OVERHEAD: usize = MESSAGE_SIZE * 2;

fn emit_detached(events: &EventSlot, pid: u32, by_user: bool) {
    events
        .lock()
        .expect("hook events poisoned")
        .push(HookEvent::Detached { pid, by_user });
}

fn stop_session(shared: &Arc<SessionShared>) {
    shared.stop.store(true, Ordering::SeqCst);
    if let Some(server) = shared.server.lock().expect("server slot").as_ref() {
        server.shutdown();
    }
}

fn send_command(session: &Option<(u32, Arc<SessionShared>)>, bytes: Vec<u8>) {
    let Some((_, shared)) = session else {
        return;
    };
    let guard = shared.server.lock().expect("server slot");
    if let Some(server) = guard.as_ref()
        && let Err(error) = server.write_command(&bytes)
    {
        tracing::warn!("후킹 명령 전송 실패: {error}");
    }
}

fn notify(hwnd_raw: usize, message: u32) {
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    let result = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) };
    if let Err(error) = result {
        tracing::warn!("후킹 이벤트 알림을 게시하지 못했습니다: {error}");
    }
}

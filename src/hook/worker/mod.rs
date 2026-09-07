mod session;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use lunahook_rs::params::RawHookParam;
use lunahook_rs::protocol::SearchParam;

use super::Arch;
use super::pipe_client::{self, FoundHook, PipeServer};
use super::text_bridge::HookText;

pub enum HookRequest {
    Attach {
        pid: u32,
        process_name: String,
    },
    Detach,
    NewHook(Box<RawHookParam>),
    RemoveHook(u64),
    FindHook {
        search: Box<SearchParam>,
        generation: u64,
    },
}

#[derive(Debug)]
pub enum HookEvent {
    Attached {
        pid: u32,
        arch: Arch,
        process_name: String,
        exe_sha256: Option<String>,
    },
    AttachFailed {
        pid: u32,
        error: String,
    },
    Detached {
        pid: u32,
        by_user: bool,
    },
    Text {
        text: HookText,
        received_at: std::time::Instant,
    },
    EngineDetected(String),
    FoundHook {
        found: Box<FoundHook>,
        generation: u64,
    },
    HookInserted {
        address: u64,
        hook_code: String,
    },
    Info(String),
}

pub(super) type EventSlot = Arc<EventQueue>;

pub(super) struct EventQueue {
    queue: Mutex<Vec<HookEvent>>,
    notification_pending: AtomicBool,
}

impl EventQueue {
    fn new() -> Self {
        Self {
            queue: Mutex::new(Vec::new()),
            notification_pending: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<HookEvent>> {
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

pub(super) struct SessionShared {
    server: Mutex<Option<Arc<PipeServer>>>,
    stop: AtomicBool,
    connected: AtomicBool,
    search_generation: std::sync::atomic::AtomicU64,
}

impl SessionShared {
    fn new() -> Self {
        Self {
            server: Mutex::new(None),
            stop: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            search_generation: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub(super) fn server_slot(&self) -> std::sync::MutexGuard<'_, Option<Arc<PipeServer>>> {
        self.server
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

struct ActiveSession {
    pid: u32,
    shared: Arc<SessionShared>,
    handle: JoinHandle<()>,
}

pub struct HookWorker {
    sender: Mutex<Option<Sender<HookRequest>>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    events: EventSlot,
}

impl HookWorker {
    pub fn spawn(hwnd: HWND, message: u32) -> Self {
        let (tx, rx) = mpsc::channel::<HookRequest>();
        let events = Arc::new(EventQueue::new());
        let worker_events = Arc::clone(&events);
        let hwnd_raw = hwnd as usize;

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
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match sender.as_ref() {
            Some(tx) => tx.send(request).map_err(|_| ()),
            None => Err(()),
        }
    }

    #[allow(dead_code)]
    pub fn drain_events(&self) -> Vec<HookEvent> {
        self.drain_events_batch(usize::MAX)
    }

    pub fn drain_events_batch(&self, limit: usize) -> Vec<HookEvent> {
        let mut events = self.events.lock();
        if limit >= events.len() {
            let drained = std::mem::take(&mut *events);
            self.events
                .notification_pending
                .store(false, Ordering::Release);
            return drained;
        }
        events.drain(..limit).collect()
    }

    pub fn has_pending_events(&self) -> bool {
        !self.events.lock().is_empty()
    }

    pub(crate) fn notify_pending_events(&self, hwnd_raw: usize, message: u32) {
        let queue = self.events.lock();
        if queue.is_empty() {
            self.events
                .notification_pending
                .store(false, Ordering::Release);
            return;
        }
        self.events
            .notification_pending
            .store(true, Ordering::Release);
        if notify(hwnd_raw, message).is_err() {
            self.events
                .notification_pending
                .store(false, Ordering::Release);
        }
    }

    pub fn shutdown(&self) {
        {
            let mut sender = self
                .sender
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *sender = None;
        }
        let handle = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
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

    fn worker_thread(rx: Receiver<HookRequest>, events: EventSlot, hwnd_raw: usize, message: u32) {
        let mut session: Option<ActiveSession> = None;

        while let Ok(request) = rx.recv() {
            match request {
                HookRequest::Attach { pid, process_name } => {
                    if let Some(old) = session.take() {
                        let old_pid = old.pid;
                        stop_and_join(old);
                        push_event(
                            &events,
                            hwnd_raw,
                            message,
                            HookEvent::Detached {
                                pid: old_pid,
                                by_user: true,
                            },
                        );
                    }
                    let shared = Arc::new(SessionShared::new());
                    let thread_shared = Arc::clone(&shared);
                    let thread_events = Arc::clone(&events);
                    let handle = std::thread::Builder::new()
                        .name(format!("anemone-hook-session-{pid}"))
                        .spawn(move || {
                            session::run_session(
                                pid,
                                process_name,
                                &thread_shared,
                                &thread_events,
                                hwnd_raw,
                                message,
                            )
                        });
                    match handle {
                        Ok(handle) => {
                            session = Some(ActiveSession {
                                pid,
                                shared,
                                handle,
                            })
                        }
                        Err(error) => push_event(
                            &events,
                            hwnd_raw,
                            message,
                            HookEvent::AttachFailed {
                                pid,
                                error: format!("후킹 세션 스레드를 시작하지 못했습니다: {error}"),
                            },
                        ),
                    }
                }
                HookRequest::Detach => {
                    if let Some(active) = session.take() {
                        let pid = active.pid;
                        stop_and_join(active);
                        push_event(
                            &events,
                            hwnd_raw,
                            message,
                            HookEvent::Detached { pid, by_user: true },
                        );
                    }
                }
                HookRequest::NewHook(hp) => {
                    send_command(&session, pipe_client::build_new_hook(&hp));
                }
                HookRequest::RemoveHook(address) => {
                    send_command(&session, pipe_client::build_remove_hook(address));
                }
                HookRequest::FindHook { search, generation } => {
                    if let Some(active) = session.as_ref() {
                        active
                            .shared
                            .search_generation
                            .store(generation, Ordering::Release);
                    }
                    send_command(&session, pipe_client::build_find_hook(&search));
                }
            }
        }
        if let Some(active) = session.take() {
            stop_and_join(active);
        }
    }
}

pub(super) fn push_event(events: &EventSlot, hwnd_raw: usize, message: u32, event: HookEvent) {
    let mut queue = events.lock();
    if !events.notification_pending.swap(true, Ordering::AcqRel) {
        queue.push(event);
        if notify(hwnd_raw, message).is_err() {
            events.notification_pending.store(false, Ordering::Release);
        }
    } else {
        queue.push(event);
    }
}

fn stop_session(shared: &Arc<SessionShared>) {
    shared.stop.store(true, Ordering::SeqCst);
    if let Some(server) = shared.server_slot().as_ref() {
        if shared.connected.load(Ordering::Acquire) {
            server.shutdown();
        } else {
            server.cancel_pending();
        }
    }
}

fn stop_and_join(active: ActiveSession) {
    stop_session(&active.shared);
    let start = std::time::Instant::now();
    while !active.handle.is_finished() && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    if active.handle.is_finished() {
        let _ = active.handle.join();
    } else {
        tracing::warn!(
            pid = active.pid,
            "hook session did not finish after stop request"
        );
    }
}

fn send_command(session: &Option<ActiveSession>, bytes: Vec<u8>) {
    let Some(active) = session else {
        return;
    };
    let guard = active.shared.server_slot();
    if let Some(server) = guard.as_ref()
        && let Err(error) = server.write_command(&bytes)
    {
        tracing::warn!("후킹 명령 전송 실패: {error}");
    }
}

fn notify(hwnd_raw: usize, message: u32) -> Result<(), ()> {
    let result = unsafe { PostMessageW(hwnd_raw as HWND, message, 0, 0) };
    if result == 0 {
        tracing::warn!("후킹 이벤트 알림을 게시하지 못했습니다");
        Err(())
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/worker/mod.rs"]
mod tests;

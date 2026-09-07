use std::sync::Mutex;
use std::sync::mpsc;

use windows_sys::Win32::Foundation::HWND;

use super::*;

fn null_hwnd() -> HWND {
    std::ptr::null_mut()
}

fn events_slot() -> EventSlot {
    Arc::new(EventQueue::new())
}

#[test]
fn a_fresh_session_shared_is_not_stopped_and_has_no_server() {
    let shared = SessionShared::new();
    assert!(!shared.is_stopped());
    assert!(shared.server_slot().is_none());
}

#[test]
fn server_slot_round_trips_a_stored_server() {
    let pid = 0x5EED_3000;
    let shared = SessionShared::new();
    let server = Arc::new(pipe_client::PipeServer::create(pid).expect("파이프 생성"));
    *shared.server_slot() = Some(Arc::clone(&server));
    assert!(shared.server_slot().is_some());
    assert_eq!(shared.server_slot().as_ref().unwrap().pid(), pid);
}

#[test]
fn drain_events_preserves_arrival_order_and_empties_the_slot() {
    let events = events_slot();
    push_event(&events, 1, 0, HookEvent::EngineDetected("A".to_string()));
    push_event(&events, 1, 0, HookEvent::EngineDetected("B".to_string()));

    let worker = HookWorker {
        sender: Mutex::new(None),
        handle: Mutex::new(None),
        events: events.clone(),
    };
    let drained = worker.drain_events();
    assert_eq!(drained.len(), 2);
    match (&drained[0], &drained[1]) {
        (HookEvent::EngineDetected(a), HookEvent::EngineDetected(b)) => {
            assert_eq!(a, "A");
            assert_eq!(b, "B");
        }
        other => panic!("unexpected events: {other:?}"),
    }
    assert!(
        worker.drain_events().is_empty(),
        "drain 이후에는 슬롯이 비어 있어야 한다"
    );
}

#[test]
fn drain_events_batch_leaves_remaining_events_in_order() {
    let events = events_slot();
    for name in ["A", "B", "C"] {
        push_event(&events, 0, 0, HookEvent::EngineDetected(name.to_string()));
    }
    let worker = HookWorker {
        sender: Mutex::new(None),
        handle: Mutex::new(None),
        events,
    };
    let first = worker.drain_events_batch(2);
    assert_eq!(first.len(), 2);
    assert!(matches!(&first[0], HookEvent::EngineDetected(name) if name == "A"));
    assert!(matches!(&first[1], HookEvent::EngineDetected(name) if name == "B"));
    let second = worker.drain_events_batch(2);
    assert_eq!(second.len(), 1);
    assert!(matches!(&second[0], HookEvent::EngineDetected(name) if name == "C"));
}

#[test]
fn failed_event_notification_is_rearmed_for_the_next_push() {
    let events = events_slot();
    push_event(&events, 1, 0, HookEvent::EngineDetected("A".to_string()));
    assert!(!events.notification_pending.load(Ordering::Acquire));
    push_event(&events, 1, 0, HookEvent::EngineDetected("B".to_string()));
    assert!(!events.notification_pending.load(Ordering::Acquire));
    assert_eq!(events.lock().len(), 2);
}

#[test]
fn shutdown_without_any_request_does_not_hang() {
    let worker = HookWorker::spawn(null_hwnd(), 0x9000);
    worker.shutdown();
}

#[test]
fn request_after_shutdown_reports_unavailable() {
    let worker = HookWorker::spawn(null_hwnd(), 0x9000);
    worker.shutdown();
    assert!(worker.request(HookRequest::Detach).is_err());
}

#[test]
fn drain_events_is_empty_when_nothing_has_completed_yet() {
    let worker = HookWorker::spawn(null_hwnd(), 0x9000);
    assert!(worker.drain_events().is_empty());
    worker.shutdown();
}

#[test]
fn detaching_with_no_active_session_is_a_safe_no_op() {
    let worker = HookWorker::spawn(null_hwnd(), 0x9000);
    worker
        .request(HookRequest::Detach)
        .expect("살아있는 워커는 요청을 받아야 한다");
    worker.shutdown();
    assert!(worker.drain_events().is_empty());
}

fn run_worker_thread_with(requests: Vec<HookRequest>) -> Vec<HookEvent> {
    let (tx, rx) = mpsc::channel::<HookRequest>();
    for request in requests {
        tx.send(request).expect("채널 전송");
    }
    drop(tx);
    let events = events_slot();
    HookWorker::worker_thread(rx, events.clone(), 0, 0);
    std::mem::take(&mut *events.lock())
}

#[test]
fn a_failed_attach_followed_by_detach_reports_attach_failed_then_detached() {
    let events = run_worker_thread_with(vec![
        HookRequest::Attach {
            pid: u32::MAX,
            process_name: "ghost.exe".to_string(),
        },
        HookRequest::Detach,
    ]);

    assert_eq!(events.len(), 2, "이벤트: {events:?}");
    match &events[0] {
        HookEvent::AttachFailed { pid, .. } => assert_eq!(*pid, u32::MAX),
        other => panic!("expected AttachFailed, got {other:?}"),
    }
    match &events[1] {
        HookEvent::Detached { pid, by_user } => {
            assert_eq!(*pid, u32::MAX);
            assert!(*by_user);
        }
        other => panic!("expected Detached, got {other:?}"),
    }
}

#[test]
fn a_second_attach_replaces_the_first_session() {
    let events = run_worker_thread_with(vec![
        HookRequest::Attach {
            pid: u32::MAX,
            process_name: "ghost-a.exe".to_string(),
        },
        HookRequest::Attach {
            pid: std::process::id(),
            process_name: "ghost-b.exe".to_string(),
        },
        HookRequest::Detach,
    ]);

    assert_eq!(events.len(), 4, "이벤트: {events:?}");
    assert!(matches!(
        &events[0],
        HookEvent::AttachFailed { pid, .. } if *pid == u32::MAX
    ));
    assert!(matches!(
        &events[1],
        HookEvent::Detached { pid, by_user: true } if *pid == u32::MAX
    ));
    assert!(matches!(
        &events[2],
        HookEvent::AttachFailed { pid, .. } if *pid == std::process::id()
    ));
    assert!(matches!(
        &events[3],
        HookEvent::Detached { pid, by_user: true } if *pid == std::process::id()
    ));
}

#[test]
fn hook_commands_with_no_active_session_do_not_panic() {
    let events = run_worker_thread_with(vec![
        HookRequest::RemoveHook(0x1234),
        HookRequest::FindHook {
            search: Box::new(pipe_client::build_general_search_param()),
            generation: 1,
        },
    ]);
    assert!(events.is_empty());
}

#[test]
fn stop_session_with_no_connected_server_returns_promptly() {
    let pid = 0x5EED_3001;
    let server = Arc::new(pipe_client::PipeServer::create(pid).expect("파이프 생성"));
    let shared = Arc::new(SessionShared::new());
    *shared.server_slot() = Some(server);

    let started = std::time::Instant::now();
    stop_session(&shared);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn stop_session_on_a_connected_server_sends_a_detach_command() {
    use std::io::Read;

    let pid = 0x5EED_3002;
    let server = Arc::new(pipe_client::PipeServer::create(pid).expect("파이프 생성"));

    let client = std::thread::spawn(move || {
        use std::fs::OpenOptions;
        use std::time::Duration;

        let mut hook_writer = None;
        let mut host_reader = None;
        while hook_writer.is_none() || host_reader.is_none() {
            if hook_writer.is_none() {
                hook_writer = OpenOptions::new()
                    .write(true)
                    .open(format!("{}{pid}", lunahook_rs::protocol::HOOK_PIPE))
                    .ok();
            }
            if host_reader.is_none() {
                host_reader = OpenOptions::new()
                    .read(true)
                    .open(format!("{}{pid}", lunahook_rs::protocol::HOST_PIPE))
                    .ok();
            }
            if hook_writer.is_none() || host_reader.is_none() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let _hook_writer = hook_writer.unwrap();
        let mut host_reader = host_reader.unwrap();

        let mut frame = [0u8; 8];
        host_reader
            .read_exact(&mut frame)
            .expect("DETACH 프레임을 읽어야 한다");
        frame
    });

    server.wait_connect().expect("접속은 성공해야 한다");
    let shared = Arc::new(SessionShared::new());
    *shared.server_slot() = Some(Arc::clone(&server));
    shared.connected.store(true, Ordering::Release);

    stop_session(&shared);

    let frame = client.join().expect("클라이언트 스레드");
    let id = u32::from_le_bytes(frame[0..4].try_into().unwrap());
    let payload_size = u32::from_le_bytes(frame[4..8].try_into().unwrap());
    assert_eq!(id, lunahook_rs::protocol::rpc_id::DETACH);
    assert_eq!(payload_size, 0);
}

#[test]
fn send_command_with_no_active_session_is_a_safe_no_op() {
    let session: Option<super::ActiveSession> = None;
    send_command(&session, vec![1, 2, 3]);
}

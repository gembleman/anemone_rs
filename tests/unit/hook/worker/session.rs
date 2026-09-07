use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lunahook_rs::params::{HookType, RawHookParam};
use lunahook_rs::protocol::{HOOK_PIPE, HOST_PIPE};

use super::*;
use crate::hook::pipe_client::FoundHook;

fn events_slot() -> EventSlot {
    Arc::new(super::super::EventQueue::new())
}

fn drain(events: &EventSlot) -> Vec<HookEvent> {
    std::mem::take(&mut *events.lock())
}

fn notify(notification: Notification, events: &EventSlot) {
    let shared = SessionShared::new();
    handle_notification(
        1,
        notification,
        &mut LeadBytes::default(),
        &shared,
        events,
        0,
        0,
    );
}

#[test]
fn engine_detected_notification_is_forwarded_as_an_event() {
    let events = events_slot();
    notify(
        Notification::EngineDetected("KiriKiri".to_string()),
        &events,
    );
    let drained = drain(&events);
    assert_eq!(drained.len(), 1);
    match &drained[0] {
        HookEvent::EngineDetected(name) => assert_eq!(name, "KiriKiri"),
        other => panic!("expected EngineDetected, got {other:?}"),
    }
}

#[test]
fn found_hook_notification_is_forwarded_as_an_event() {
    let events = events_slot();
    let found = FoundHook {
        hook_type_flags: HookType::USING_STRING.bits(),
        hook_address: 0x1000,
        hook_param: RawHookParam::default(),
        text: "candidate".to_string(),
    };
    notify(Notification::FoundHook(Box::new(found)), &events);
    let drained = drain(&events);
    assert_eq!(drained.len(), 1);
    match &drained[0] {
        HookEvent::FoundHook { found, generation } => {
            assert_eq!(found.text, "candidate");
            assert_eq!(*generation, 0);
        }
        other => panic!("expected FoundHook, got {other:?}"),
    }
}

#[test]
fn info_notifications_carry_the_message_regardless_of_warning_flag() {
    let events = events_slot();
    notify(
        Notification::Info {
            warning: true,
            message: "danger".to_string(),
        },
        &events,
    );
    notify(
        Notification::Info {
            warning: false,
            message: "info".to_string(),
        },
        &events,
    );
    let drained = drain(&events);
    assert_eq!(drained.len(), 2);
    for (event, expected) in drained.iter().zip(["danger", "info"]) {
        match event {
            HookEvent::Info(message) => assert_eq!(message, expected),
            other => panic!("expected Info, got {other:?}"),
        }
    }
}

#[test]
fn inserting_notification_preserves_the_reusable_hook_code() {
    let events = events_slot();
    notify(Notification::Removed(0x10), &events);
    notify(
        Notification::Inserting {
            address: 0x20,
            hook_code: "HQ0@20".into(),
        },
        &events,
    );
    notify(Notification::Ignored(99), &events);
    let drained = drain(&events);
    assert!(matches!(
        &drained[..],
        [HookEvent::HookInserted { address: 0x20, hook_code }] if hook_code == "HQ0@20"
    ));
}

fn text_notification(hook_type_flags: u64, payload: Vec<u8>) -> TextNotification {
    TextNotification {
        process_id: 7,
        thread_addr: 1,
        thread_ctx: 2,
        thread_ctx2: 3,
        hook_address: 0x1234,
        hook_type_flags,
        detected_codepage: 0,
        hook_name: "H1".to_string(),
        payload,
    }
}

#[test]
fn decodable_text_becomes_a_text_event_with_the_source_preserved() {
    let events = events_slot();
    let flags = (HookType::USING_STRING | HookType::CODEC_UTF8 | HookType::FULL_STRING).bits();
    let text = text_notification(flags, b"hello\0".to_vec());

    handle_text_notification(text, &mut LeadBytes::default(), &events, 0, 0);

    let drained = drain(&events);
    assert_eq!(drained.len(), 1);
    match &drained[0] {
        HookEvent::Text {
            text: hook_text, ..
        } => {
            assert_eq!(hook_text.text, "hello");
            assert_eq!(hook_text.hook_name, "H1");
            assert_eq!(hook_text.source.address, 1);
            assert_eq!(hook_text.source.context, 2);
            assert_eq!(hook_text.source.subcontext, 3);
            assert!(
                hook_text.full_string,
                "FULL_STRING 플래그가 전달되어야 한다"
            );
        }
        other => panic!("expected Text, got {other:?}"),
    }
}

#[test]
fn a_single_char_hook_type_still_produces_a_text_event() {
    let events = events_slot();
    let text = text_notification(
        HookType::CODEC_UTF16.bits(),
        0x3042u16.to_le_bytes().to_vec(),
    );
    handle_text_notification(text, &mut LeadBytes::default(), &events, 0, 0);

    let drained = drain(&events);
    assert_eq!(drained.len(), 1);
    match &drained[0] {
        HookEvent::Text {
            text: hook_text, ..
        } => {
            assert_eq!(hook_text.text, "あ");
            assert!(
                !hook_text.full_string,
                "문자 조각은 한 번에 문장을 내는 후크(FULL_STRING)가 아니다"
            );
        }
        other => panic!("expected Text, got {other:?}"),
    }
}

#[test]
fn a_double_byte_character_split_across_notifications_becomes_one_event() {
    let events = events_slot();
    let mut lead_bytes = LeadBytes::default();
    let flags = HookType::USING_CHAR.bits();

    handle_text_notification(
        text_notification(flags, vec![0x82]),
        &mut lead_bytes,
        &events,
        0,
        0,
    );
    assert!(
        drain(&events).is_empty(),
        "선행 바이트만으로는 보여줄 글자가 없다"
    );

    handle_text_notification(
        text_notification(flags, vec![0xa0]),
        &mut lead_bytes,
        &events,
        0,
        0,
    );
    let drained = drain(&events);
    assert_eq!(drained.len(), 1);
    match &drained[0] {
        HookEvent::Text {
            text: hook_text, ..
        } => assert_eq!(hook_text.text, "あ"),
        other => panic!("expected Text, got {other:?}"),
    }
}

#[test]
fn an_empty_decoded_string_produces_no_text_event() {
    let events = events_slot();
    let flags = (HookType::USING_STRING | HookType::CODEC_UTF8).bits();
    let text = text_notification(flags, vec![0]);
    handle_text_notification(text, &mut LeadBytes::default(), &events, 0, 0);
    assert!(
        drain(&events).is_empty(),
        "빈 문자열은 UI에 보여줄 것이 없으므로 이벤트를 만들지 않는다"
    );
}

fn connect_fake_client(pid: u32) -> (std::fs::File, std::fs::File) {
    use std::fs::OpenOptions;
    use std::time::Duration;

    let mut hook_writer = None;
    let mut host_reader = None;
    while hook_writer.is_none() || host_reader.is_none() {
        if hook_writer.is_none() {
            hook_writer = OpenOptions::new()
                .write(true)
                .open(format!("{HOOK_PIPE}{pid}"))
                .ok();
        }
        if host_reader.is_none() {
            host_reader = OpenOptions::new()
                .read(true)
                .open(format!("{HOST_PIPE}{pid}"))
                .ok();
        }
        if hook_writer.is_none() || host_reader.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    (hook_writer.unwrap(), host_reader.unwrap())
}

#[test]
fn run_notification_loop_dispatches_notifications_in_arrival_order_until_disconnect() {
    let pid = 0x5EED_2000;
    let server = PipeServer::create(pid).expect("파이프 생성");
    let shared = Arc::new(SessionShared::new());
    let events = events_slot();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();

    let client = std::thread::spawn(move || {
        let (mut hook_writer, _host_reader) = connect_fake_client(pid);
        let _ = ready_rx.recv();
        let engine =
            lunahook_rs::protocol::notify_engine_detected("KiriKiri").expect("engine frame");
        hook_writer.write_all(&engine).expect("엔진 알림 전송");
        let removed = lunahook_rs::protocol::notify_hook_removed(0x99).expect("removed frame");
        hook_writer.write_all(&removed).expect("제거 알림 전송");
        drop(hook_writer);
    });

    server
        .wait_connect()
        .expect("클라이언트가 양쪽 파이프에 접속해야 한다");
    ready_tx
        .send(())
        .expect("클라이언트에 신호를 보낼 수 있어야 한다");
    run_notification_loop(pid, &server, &shared, &events, 0, 0);
    client.join().unwrap();

    let drained = drain(&events);
    assert_eq!(drained.len(), 1);
    match &drained[0] {
        HookEvent::EngineDetected(name) => assert_eq!(name, "KiriKiri"),
        other => panic!("expected EngineDetected, got {other:?}"),
    }
}

#[test]
fn run_notification_loop_returns_immediately_when_already_stopped() {
    let pid = 0x5EED_2001;
    let server = PipeServer::create(pid).expect("파이프 생성");
    let shared = Arc::new(SessionShared::new());
    shared.stop.store(true, Ordering::SeqCst);
    let events = events_slot();

    run_notification_loop(pid, &server, &shared, &events, 0, 0);

    assert!(drain(&events).is_empty());
}

fn dummy_shared() -> Arc<SessionShared> {
    Arc::new(SessionShared::new())
}

#[test]
fn attaching_to_a_nonexistent_pid_reports_attach_failed_without_injecting() {
    let shared = dummy_shared();
    let events = events_slot();

    run_session(u32::MAX, "ghost.exe".to_string(), &shared, &events, 0, 0);

    let drained = drain(&events);
    assert_eq!(drained.len(), 1);
    match &drained[0] {
        HookEvent::AttachFailed { pid, error } => {
            assert_eq!(*pid, u32::MAX);
            assert!(!error.is_empty());
        }
        other => panic!("expected AttachFailed, got {other:?}"),
    }
}

#[test]
fn attaching_to_self_without_a_bundled_dll_reports_a_missing_dll_message() {
    let shared = dummy_shared();
    let events = events_slot();

    run_session(
        std::process::id(),
        "self-test.exe".to_string(),
        &shared,
        &events,
        0,
        0,
    );

    let drained = drain(&events);
    assert_eq!(drained.len(), 1);
    match &drained[0] {
        HookEvent::AttachFailed { error, .. } => {
            assert!(
                error.contains("후킹 DLL이 없습니다"),
                "실제 메시지: {error}"
            );
        }
        other => panic!("expected AttachFailed, got {other:?}"),
    }
}

#[test]
fn always_errors_are_reported_even_when_the_session_was_already_stopped() {
    let shared = dummy_shared();
    shared.stop.store(true, Ordering::SeqCst);
    let events = events_slot();

    run_session(
        std::process::id(),
        "self-test.exe".to_string(),
        &shared,
        &events,
        0,
        0,
    );

    assert_eq!(
        drain(&events).len(),
        1,
        "always 오류는 stop 여부와 무관하게 항상 보고되어야 한다"
    );
}

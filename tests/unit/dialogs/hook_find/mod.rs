use super::*;

static SESSION_STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock_session_state() -> std::sync::MutexGuard<'static, ()> {
    SESSION_STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn text_received_with_no_dialog_starts_a_saved_view() {
    let _guard = lock_session_state();
    reset_session();
    observe_text(&HookText {
        source: HookSource {
            address: 0x1000,
            context: 0x2000,
            subcontext: 0x3000,
        },
        hook_name: "test".to_string(),
        text: "보존되어야 할 문장".to_string(),
        full_string: false,
    });

    with_session(|session| {
        assert_eq!(session.streams.len(), 1);
        assert_eq!(session.streams[0].history, "보존되어야 할 문장");
    });

    reset_session();
}

#[test]
fn only_selected_stream_is_accepted() {
    let selected = HookSource {
        address: 1,
        context: 2,
        subcontext: 3,
    };
    let other = HookSource {
        address: 4,
        context: 5,
        subcontext: 6,
    };

    SELECTED_SOURCE.with(|slot| slot.set(None));
    assert!(!accepts(selected));

    SELECTED_SOURCE.with(|slot| slot.set(Some(selected)));
    assert!(accepts(selected));
    assert!(!accepts(other));

    SELECTED_SOURCE.with(|slot| slot.set(None));
}

#[test]
fn saved_hook_name_selects_the_first_matching_stream() {
    let _guard = lock_session_state();
    reset_session();
    prepare_auto_select("SavedHook".into());
    let source = HookSource {
        address: 10,
        context: 20,
        subcontext: 30,
    };

    observe_text(&HookText {
        source,
        hook_name: "savedhook".into(),
        text: "자동 선택".into(),
        full_string: false,
    });

    assert!(accepts(source));
    reset_session();
}

#[test]
fn the_selected_stream_is_visible_from_another_thread() {
    let _guard = lock_session_state();
    reset_session();
    let source = HookSource {
        address: 0x40,
        context: 0x41,
        subcontext: 0x42,
    };
    let other = HookSource {
        address: 0x50,
        context: 0x51,
        subcontext: 0x52,
    };

    prepare_auto_select("SavedHook".into());
    observe_text(&HookText {
        source,
        hook_name: "savedhook".into(),
        text: "고른 스레드".into(),
        full_string: false,
    });

    let seen = std::thread::spawn(move || {
        (
            crate::hook::is_selected_text_source(source),
            crate::hook::is_selected_text_source(other),
        )
    })
    .join()
    .expect("worker-thread view must not panic");
    assert_eq!(seen, (true, false));

    reset_session();
    let after_reset = std::thread::spawn(move || crate::hook::is_selected_text_source(source))
        .join()
        .expect("worker-thread view must not panic");
    assert!(!after_reset);
}

fn found_hook(address: u64) -> FoundHook {
    FoundHook {
        hook_type_flags: 0,
        hook_address: address,
        hook_param: unsafe { std::mem::zeroed() },
        text: String::new(),
    }
}

#[test]
fn search_started_before_the_window_closed_still_collects_results() {
    let mut session = session::HookSession::default();
    let now = std::time::Instant::now();
    let generation = session.begin_search(now).expect("first search starts");

    assert_eq!(session.begin_search(now), None);
    assert!(session.add_candidate(generation, found_hook(1)));
    assert!(!session.add_candidate(generation, found_hook(1)));
    assert!(!session.add_candidate(generation.wrapping_sub(1), found_hook(2)));

    session.clear_data();
    let next = session.begin_search(now).expect("a new session may search");
    assert!(next > generation);
}

#[test]
fn connection_changes_are_kept_without_a_window() {
    let _guard = lock_session_state();
    with_session(|session| session.connection = Connection::Connecting);
    notify_updating_files();
    assert_eq!(
        with_session(|session| session.connection.clone()),
        Connection::UpdatingFiles
    );
    notify_attached("game (PID 1, x86)".to_string());
    assert_eq!(
        with_session(|session| session.connection.clone()),
        Connection::Connected("game (PID 1, x86)".to_string())
    );
    notify_detaching();
    notify_updating_files();
    assert_eq!(
        with_session(|session| session.connection.clone()),
        Connection::Detaching
    );
    notify_detached();
    assert_eq!(
        with_session(|session| session.connection.clone()),
        Connection::Disconnected
    );
}

#[test]
fn preview_follows_the_clicked_stream_not_the_selected_one() {
    let selected = HookSource {
        address: 1,
        context: 0,
        subcontext: 0,
    };
    let clicked = HookSource {
        address: 2,
        context: 0,
        subcontext: 0,
    };
    let line = |source| HookText {
        source,
        hook_name: "h".into(),
        text: "a".into(),
        full_string: false,
    };
    let mut session = session::HookSession {
        previewed: Some(clicked),
        ..Default::default()
    };

    let other = session.observe(line(selected), Some(selected)).unwrap();
    assert_eq!(other.preview, session::PreviewUpdate::Keep);
    let first = session.observe(line(clicked), Some(selected)).unwrap();
    assert_eq!(first.preview, session::PreviewUpdate::Replace);
    let next = session.observe(line(clicked), Some(selected)).unwrap();
    assert_eq!(next.preview, session::PreviewUpdate::Append("\r\na".into()));
}

#[test]
fn search_text_longer_than_the_wire_field_is_rejected() {
    let limit = lunahook_rs::protocol::PATTERN_SIZE - 1;
    assert!(search::search_text_error(&"가".repeat(limit)).is_none());
    assert!(search::search_text_error(&"가".repeat(limit + 1)).is_some());
}

#[test]
fn candidate_install_requires_a_connection_and_a_selection() {
    assert!(!search::candidate_install_available(false, None));
    assert!(!search::candidate_install_available(true, None));
    assert!(!search::candidate_install_available(false, Some(0)));
    assert!(search::candidate_install_available(true, Some(0)));
}

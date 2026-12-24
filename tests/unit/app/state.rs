use super::{
    AppAction, AppCommand, AppModel, AppState, ClientSize, ClipboardDebounce, Effect,
    HookSessionInfo, MagneticAction, OverlayNotice, OverlayView, PendingTranslation,
    clipboard_capture_is_paused, correlate_translation, magnetic_action, should_watch_clipboard,
    waits_for_pending_translation,
};
use crate::app::backlog::{BacklogFilter, BacklogStore, LogEntry};
use crate::app::commands::{
    command_from_hotkey_id, command_from_menu_id, hotkey_registration_failure_message,
};
use crate::app::config_state::{ConfigState, SettingsSession};
use crate::config::Config;
use crate::hotkey;
use crate::menu;
use crate::translation::CacheKey;

fn test_cache_key() -> CacheKey {
    CacheKey {
        engine_id: "test".to_string(),
        source_lang: "ja",
        target_lang: "ko",
        original: "test".to_string(),
    }
}

#[test]
fn clipboard_debounce_keeps_only_the_last_submission() {
    let mut debounce = ClipboardDebounce::default();
    for index in 0..20 {
        debounce.submit(format!("text-{index}"));
    }
    assert_eq!(debounce.take().as_deref(), Some("text-19"));
    assert!(debounce.take().is_none());
}

#[test]
fn magnetic_notices_use_the_requested_copy() {
    assert_eq!(
        OverlayNotice::SelectMagneticTarget.text(),
        "따라다닐 창을 선택해주세요."
    );
    assert_eq!(
        OverlayNotice::MagneticTargetAttached.text(),
        "해당 창을 따라다닐게요! >.<"
    );
}

#[test]
fn manual_translation_dialog_temporarily_suspends_clipboard_capture() {
    assert!(should_watch_clipboard(true, false));
    assert!(!should_watch_clipboard(true, true));
    assert!(!should_watch_clipboard(false, false));
    assert!(!should_watch_clipboard(false, true));
}

#[test]
fn all_non_idle_ui_states_pause_clipboard_capture() {
    assert!(!clipboard_capture_is_paused(
        false, false, false, false, false, false
    ));
    for active_reason in 0..6 {
        let mut reasons = [false; 6];
        reasons[active_reason] = true;
        assert!(clipboard_capture_is_paused(
            reasons[0], reasons[1], reasons[2], reasons[3], reasons[4], reasons[5]
        ));
    }
}

#[test]
fn an_active_hook_session_pauses_clipboard_capture() {
    assert!(clipboard_capture_is_paused(
        false, false, false, false, false, true
    ));
}

#[test]
fn translate_dialog_close_is_forwarded_as_a_platform_effect() {
    let mut model = app_model();
    assert_eq!(
        model.update(AppAction::TranslateDialogClosed(17)),
        vec![Effect::TranslateDialogClosed(17)]
    );
    assert_eq!(
        model.update(AppAction::FileTransDialogClosed(23)),
        vec![Effect::FileTransDialogClosed(23)]
    );
}

#[test]
fn translation_windows_save_only_their_own_routes() {
    use crate::config::{TranslationRoute, TranslationRouteConfig};

    let mut model = app_model();
    let overlay_engine = model.config.committed().translation.engine.clone();
    let manual = TranslationRouteConfig {
        engine: "google".into(),
        source_lang: "en".into(),
        target_lang: "ko".into(),
        custom_api: String::new(),
    };
    let file = TranslationRouteConfig {
        engine: "deepl".into(),
        source_lang: "ja".into(),
        target_lang: "en".into(),
        custom_api: String::new(),
    };

    assert_eq!(
        model.update(AppAction::SetTranslationRoute {
            route: TranslationRoute::Manual,
            config: manual.clone(),
        }),
        vec![Effect::SaveConfig]
    );
    assert_eq!(model.config.committed().translation.manual, Some(manual));
    assert_eq!(model.config.committed().translation.file, None);
    assert_eq!(model.config.committed().translation.engine, overlay_engine);

    model.update(AppAction::SetTranslationRoute {
        route: TranslationRoute::File,
        config: file.clone(),
    });
    assert_eq!(
        model.config.committed().translation.file,
        Some(file.clone())
    );
    assert_eq!(
        model.update(AppAction::SetTranslationRoute {
            route: TranslationRoute::File,
            config: file,
        }),
        Vec::<Effect>::new()
    );
}

#[test]
fn settings_draft_does_not_overwrite_route_changes_made_by_other_windows() {
    use crate::config::{TranslationRoute, TranslationRouteConfig};

    let mut model = app_model();
    let session = model.config.begin_session();
    let manual = TranslationRouteConfig {
        engine: "google".into(),
        source_lang: "en".into(),
        target_lang: "ko".into(),
        custom_api: String::new(),
    };
    model.update(AppAction::SetTranslationRoute {
        route: TranslationRoute::Manual,
        config: manual.clone(),
    });

    assert!(session.apply());
    model.update(AppAction::SettingsApplied);

    assert_eq!(model.config.committed().translation.manual, Some(manual));
}

#[test]
fn menu_ids_map_to_distinct_commands() {
    let ids = [
        menu::id::WINDOW_SHOW,
        menu::id::CLICK_THROUGH,
        menu::id::CLIPBOARD_WATCH,
        menu::id::BACKGROUND_TOGGLE,
        menu::id::BORDER_TOGGLE,
        menu::id::MAGNETIC_MODE,
        menu::id::SETTINGS,
        menu::id::TRANSLATE,
        menu::id::BACKLOG,
        menu::id::FILE_TRANS,
        menu::id::TEXT_SIZE_UP,
        menu::id::TEXT_SIZE_DOWN,
        menu::id::EXIT,
    ];

    let mut commands = ids
        .into_iter()
        .map(|id| command_from_menu_id(id).expect("known menu id"))
        .collect::<Vec<_>>();
    commands.sort_by_key(|command| *command as u8);
    commands.dedup();
    assert_eq!(commands.len(), ids.len());
    assert_eq!(command_from_menu_id(u16::MAX), None);
}

#[test]
fn hotkey_ids_map_directly_to_app_commands() {
    assert_eq!(
        command_from_hotkey_id(hotkey::id::TOGGLE_WINDOW),
        Some(AppCommand::WindowShow)
    );
    assert_eq!(
        command_from_hotkey_id(hotkey::id::TEXT_SIZE_UP),
        Some(AppCommand::TextSizeUp)
    );
    assert_eq!(
        command_from_hotkey_id(hotkey::id::TEXT_SIZE_DOWN),
        Some(AppCommand::TextSizeDown)
    );
    assert_eq!(
        command_from_hotkey_id(hotkey::id::CLIPBOARD_WATCH),
        Some(AppCommand::ClipboardWatch)
    );
    assert_eq!(
        command_from_hotkey_id(hotkey::id::HISTORY_PREV),
        Some(AppCommand::HistoryPrev)
    );
    assert_eq!(
        command_from_hotkey_id(hotkey::id::HISTORY_NEXT),
        Some(AppCommand::HistoryNext)
    );
    assert_eq!(command_from_hotkey_id(i32::MAX), None);
}

#[test]
fn hotkey_failure_message_lists_only_the_failed_slots() {
    use crate::config::{HotkeyConfig, HotkeySlot};
    use crate::hotkey::HotkeyRegistrationFailure;

    let config = HotkeyConfig::default();
    let failures = [HotkeyRegistrationFailure {
        slot: HotkeySlot::HistoryPrev,
        spec: config.history_prev,
        error: windows_core::Error::empty(),
    }];

    let message = hotkey_registration_failure_message(&failures);
    assert!(message.contains("이전 번역문 보기 (Alt+Left)"));
    assert!(!message.contains(HotkeySlot::HistoryNext.label()));
}

#[test]
fn magnetic_transition_is_idempotent() {
    assert_eq!(magnetic_action(true, false), MagneticAction::Start);
    assert_eq!(magnetic_action(true, true), MagneticAction::Noop);
    assert_eq!(magnetic_action(false, true), MagneticAction::Stop);
    assert_eq!(magnetic_action(false, false), MagneticAction::Noop);
}

#[test]
fn stale_translation_cannot_take_latest_original() {
    let mut pending = Some(PendingTranslation::new(
        2,
        "latest".to_string(),
        test_cache_key(),
    ));
    let stale = correlate_translation(&mut pending, 1, Ok::<_, ()>("old result"));

    assert!(stale.is_none());
    assert_eq!(
        pending.as_ref().map(|p| p.original.as_ref()),
        Some("latest")
    );
}

#[test]
fn success_and_failure_keep_the_matching_original() {
    let mut success = Some(PendingTranslation::new(
        7,
        "first".to_string(),
        test_cache_key(),
    ));
    let completed = correlate_translation(&mut success, 7, Ok::<_, ()>("translated"))
        .expect("current response");
    assert_eq!(completed.original.as_ref(), "first");
    assert_eq!(completed.result, Ok("translated"));
    assert!(success.is_none());

    let mut failure = Some(PendingTranslation::new(
        8,
        "second".to_string(),
        test_cache_key(),
    ));
    let completed = correlate_translation(&mut failure, 8, Err::<String, _>("failed"))
        .expect("current response");
    assert_eq!(completed.original.as_ref(), "second");
    assert_eq!(completed.result, Err("failed"));
    assert!(failure.is_none());
}

#[test]
fn drawable_size_rejects_zero_and_keeps_small_valid_clients() {
    assert_eq!(ClientSize::drawable(0, 100), None);
    assert_eq!(ClientSize::drawable(100, 0), None);
    assert_eq!(ClientSize::drawable(-1, 100), None);
    assert_eq!(ClientSize::drawable(1, 1), Some(ClientSize::new(1, 1)));
    assert_eq!(
        ClientSize::drawable(100, 100),
        Some(ClientSize::new(100, 100))
    );
    assert_eq!(
        ClientSize::drawable(640, 480),
        Some(ClientSize::new(640, 480))
    );
}

fn app_model() -> AppModel {
    let config = Config::default();
    AppModel {
        config: ConfigState::new(config),
        backlog: BacklogStore::new(),
        runtime: AppState {
            client_size: ClientSize::new(400, 200),
            resizing: false,
            pending_resize: None,
            original_text: String::new(),
            translated_text: String::new(),
            overlay_notice: None,
            notice_shows_window: false,
            pending_translation: None,
            clipboard_debounce: ClipboardDebounce::default(),
            hook_session: None,
            hook_merger: crate::hook::text_bridge::TextMerger::default(),
            hook_text_queue: std::collections::VecDeque::new(),
            overlay_view: OverlayView::Live,
        },
    }
}

fn logged_model(lines: &[&str]) -> AppModel {
    let mut model = app_model();
    for line in lines {
        model
            .backlog
            .push(LogEntry::new((*line).to_string()).with_translation(format!("{line}-번역")));
    }
    if let Some(last) = lines.last() {
        model.runtime.original_text = (*last).to_string();
        model.runtime.translated_text = format!("{last}-번역");
    }
    model
}

#[test]
fn stepping_back_skips_the_line_already_on_screen() {
    let mut model = logged_model(&["첫째", "둘째", "셋째"]);

    let effects = model.update(AppAction::Command(AppCommand::HistoryPrev));

    assert_eq!(effects, vec![Effect::Repaint]);
    assert_eq!(model.display_text(), ("둘째", "둘째-번역"));
}

#[test]
fn stepping_back_while_translating_starts_at_the_newest_entry() {
    let mut model = logged_model(&["첫째", "둘째"]);
    model.runtime.pending_translation = Some(PendingTranslation::new(1, "셋째", test_cache_key()));
    model.runtime.original_text = "셋째".to_string();
    model.runtime.translated_text = "[번역 중...]".to_string();

    model.update(AppAction::Command(AppCommand::HistoryPrev));
    assert_eq!(model.display_text(), ("둘째", "둘째-번역"));

    model.update(AppAction::Command(AppCommand::HistoryNext));
    assert_eq!(model.runtime.overlay_view, OverlayView::Live);
    assert_eq!(model.display_text(), ("셋째", "[번역 중...]"));
}

#[test]
fn stepping_back_stops_at_the_oldest_entry() {
    let mut model = logged_model(&["첫째", "둘째"]);

    model.update(AppAction::Command(AppCommand::HistoryPrev));
    let effects = model.update(AppAction::Command(AppCommand::HistoryPrev));

    assert!(
        effects.is_empty(),
        "더 거슬러 갈 항목이 없으면 다시 그리지 않는다"
    );
    assert_eq!(model.display_text(), ("첫째", "첫째-번역"));
}

#[test]
fn stepping_forward_returns_to_the_live_line() {
    let mut model = logged_model(&["첫째", "둘째", "셋째"]);

    model.update(AppAction::Command(AppCommand::HistoryPrev));
    model.update(AppAction::Command(AppCommand::HistoryPrev));
    assert_eq!(model.display_text(), ("첫째", "첫째-번역"));

    model.update(AppAction::Command(AppCommand::HistoryNext));
    assert_eq!(model.display_text(), ("둘째", "둘째-번역"));

    model.update(AppAction::Command(AppCommand::HistoryNext));
    assert_eq!(model.runtime.overlay_view, OverlayView::Live);
    assert_eq!(model.display_text(), ("셋째", "셋째-번역"));

    assert!(
        model
            .update(AppAction::Command(AppCommand::HistoryNext))
            .is_empty(),
        "이미 최신 행이면 다시 그리지 않는다"
    );
}

#[test]
fn history_navigation_is_a_noop_without_a_backlog() {
    let mut model = app_model();

    assert!(
        model
            .update(AppAction::Command(AppCommand::HistoryPrev))
            .is_empty()
    );
    assert_eq!(model.runtime.overlay_view, OverlayView::Live);
}

#[test]
fn a_new_entry_keeps_the_history_view_on_the_same_line() {
    let mut model = logged_model(&["첫째", "둘째"]);
    model.update(AppAction::Command(AppCommand::HistoryPrev));
    assert_eq!(model.display_text(), ("첫째", "첫째-번역"));

    model
        .backlog
        .push(LogEntry::new("셋째".to_string()).with_translation("셋째-번역".to_string()));
    model.runtime.overlay_view = model
        .runtime
        .overlay_view
        .keep_anchored_after_push(model.backlog.len());

    assert_eq!(model.display_text(), ("첫째", "첫째-번역"));
}

#[test]
fn an_entry_without_a_translation_shows_only_the_original() {
    let mut model = app_model();
    model.backlog.push(LogEntry::new("실패한 줄".to_string()));
    model
        .backlog
        .push(LogEntry::new("최신".to_string()).with_translation("최신-번역".to_string()));

    model.update(AppAction::Command(AppCommand::HistoryPrev));

    assert_eq!(model.display_text(), ("실패한 줄", ""));
}

#[test]
fn command_reducer_mutates_model_and_returns_platform_effects() {
    let mut model = app_model();
    let previous = model.config.committed().click_through;

    let effects = model.update(AppAction::Command(AppCommand::ClickThrough));

    assert_eq!(model.config.committed().click_through, !previous);
    assert_eq!(
        effects,
        vec![Effect::SetClickThrough(!previous), Effect::RefreshSettings]
    );
}

fn preview_text_size(model: &mut AppModel, session: &SettingsSession, size: i32) {
    session.draft().borrow_mut().translation_style.size = size;
    model.update(AppAction::PreviewSettings(session.id()));
}

fn sizes(model: &AppModel) -> (i32, i32) {
    (
        model.config.effective().translation_style.size,
        model.config.committed().translation_style.size,
    )
}

fn model_with_text_size(size: i32) -> AppModel {
    let mut model = app_model();
    model.config.change(
        |_| size,
        |config, size| config.translation_style.size = size,
    );
    model
}

#[test]
fn settings_draft_distinguishes_preview_from_commit_effects() {
    let mut model = app_model();
    let session = model.config.begin_session();
    let topmost = !model.config.committed().window_topmost;
    session.draft().borrow_mut().window_topmost = topmost;

    let effects = model.update(AppAction::PreviewSettings(session.id()));
    assert_eq!(model.config.effective().window_topmost, topmost);
    assert_ne!(model.config.committed().window_topmost, topmost);
    assert!(effects.contains(&Effect::SyncWindowState));
    assert!(effects.contains(&Effect::Repaint));
    assert!(!effects.contains(&Effect::SaveConfig));

    assert!(session.apply());
    assert_eq!(model.config.committed().window_topmost, topmost);
    let effects = model.update(AppAction::SettingsApplied);
    assert!(effects.contains(&Effect::SaveConfig));
}

#[test]
fn a_hotkey_during_preview_builds_on_the_previewed_value() {
    let mut model = model_with_text_size(20);
    let session = model.config.begin_session();
    preview_text_size(&mut model, &session, 30);

    let effects = model.update(AppAction::Command(AppCommand::TextSizeUp));

    assert!(effects.contains(&Effect::RefreshSettings));
    assert_eq!(sizes(&model), (31, 31));
    assert_eq!(session.draft().borrow().translation_style.size, 31);

    model.update(AppAction::SettingsDialogClosed(session.id()));
    assert_eq!(sizes(&model), (31, 31));
}

#[test]
fn applying_after_a_hotkey_keeps_the_hotkey_value() {
    let mut model = model_with_text_size(20);
    let session = model.config.begin_session();
    preview_text_size(&mut model, &session, 30);
    model.update(AppAction::Command(AppCommand::TextSizeUp));

    assert!(session.apply());
    model.update(AppAction::SettingsApplied);
    model.update(AppAction::SettingsDialogClosed(session.id()));

    assert_eq!(sizes(&model), (31, 31));
}

#[test]
fn closing_after_apply_drops_only_the_later_preview() {
    let mut model = model_with_text_size(20);
    let session = model.config.begin_session();
    preview_text_size(&mut model, &session, 30);
    assert!(session.apply());
    model.update(AppAction::SettingsApplied);
    preview_text_size(&mut model, &session, 40);
    assert_eq!(sizes(&model), (40, 30));

    let effects = model.update(AppAction::SettingsDialogClosed(session.id()));

    assert!(effects.contains(&Effect::Repaint));
    assert_eq!(sizes(&model), (30, 30));
}

#[test]
fn a_stale_settings_session_is_ignored() {
    let mut model = model_with_text_size(20);
    let stale = model.config.begin_session();
    model.update(AppAction::SettingsDialogClosed(stale.id()));
    let session = model.config.begin_session();
    preview_text_size(&mut model, &session, 30);

    assert!(
        model
            .update(AppAction::PreviewSettings(stale.id()))
            .is_empty()
    );
    assert!(
        model
            .update(AppAction::SettingsDialogClosed(stale.id()))
            .is_empty()
    );
    assert!(!stale.apply());
    assert_eq!(sizes(&model), (30, 20));
}

#[test]
fn an_update_check_during_a_session_survives_apply() {
    let mut model = app_model();
    let session = model.config.begin_session();

    model.update(AppAction::UpdateCheckSettled(Some(1_700_000_000)));
    assert_eq!(model.config.effective().last_update_check, 1_700_000_000);
    assert!(session.apply());

    assert_eq!(model.config.committed().last_update_check, 1_700_000_000);
}

#[test]
fn applying_unchanged_settings_still_asks_to_sync_hotkey_registration() {
    let mut model = app_model();
    let session = model.config.begin_session();

    assert!(session.apply());
    let effects = model.update(AppAction::SettingsApplied);
    assert!(effects.contains(&Effect::ReregisterHotkeys));
}

#[test]
fn hotkey_capture_suspends_and_resumes_registration() {
    let mut model = app_model();
    assert_eq!(
        model.update(AppAction::HotkeyCaptureStarted),
        vec![Effect::SuspendHotkeys]
    );
    assert_eq!(
        model.update(AppAction::HotkeyCaptureEnded),
        vec![Effect::ResumeHotkeys]
    );
}

#[test]
fn previewing_settings_does_not_consume_hotkey_change_before_commit() {
    let mut model = app_model();
    let session = model.config.begin_session();
    session.draft().borrow_mut().hotkeys.toggle_window.vk = b'B' as u32;

    model.update(AppAction::PreviewSettings(session.id()));
    assert_ne!(
        model.config.committed().hotkeys.toggle_window.vk,
        b'B' as u32
    );

    assert!(session.apply());
    let effects = model.update(AppAction::SettingsApplied);
    assert!(effects.contains(&Effect::ReregisterHotkeys));
    assert_eq!(
        model.config.committed().hotkeys.toggle_window.vk,
        b'B' as u32
    );
}

#[test]
fn discarding_a_pending_translation_clears_the_progress_text() {
    let mut model = app_model();
    model.runtime.pending_translation = Some(PendingTranslation::new(1, "line", test_cache_key()));
    model.runtime.translated_text = super::TRANSLATING_TEXT.to_string();

    assert!(model.discard_pending_translation());

    assert!(model.runtime.pending_translation.is_none());
    assert!(model.runtime.translated_text.is_empty());
    assert!(!model.discard_pending_translation());
}

#[test]
fn clear_backlog_action_mutates_the_app_owned_store() {
    let mut model = logged_model(&["first", "second"]);
    model.update(AppAction::Command(AppCommand::HistoryPrev));

    assert_eq!(model.update(AppAction::ClearBacklog), vec![Effect::Repaint]);
    assert_eq!(model.runtime.overlay_view, OverlayView::Live);
    assert!(
        model
            .backlog
            .render(BacklogFilter::All, true)
            .next()
            .is_none()
    );
}

#[test]
fn hook_session_ignores_the_clipboard_watch_toggle_instead_of_flipping_it_silently() {
    let mut model = app_model();
    let configured = model.config.committed().clipboard_watch;
    model.runtime.hook_session = Some(HookSessionInfo {
        pid: 42,
        process_name: "game.exe".into(),
        exe_sha256: None,
        arch_label: "x64".into(),
        detected_engines: Vec::new(),
    });

    assert!(
        model
            .update(AppAction::Command(AppCommand::ClipboardWatch))
            .is_empty()
    );
    assert_eq!(model.config.committed().clipboard_watch, configured);

    model.runtime.hook_session = None;
    assert_eq!(
        model.update(AppAction::Command(AppCommand::ClipboardWatch)),
        vec![Effect::SetClipboardWatch(!configured)]
    );
    assert_eq!(model.config.committed().clipboard_watch, !configured);
}

#[test]
fn selecting_a_hook_stream_saves_a_game_profile() {
    let mut model = app_model();
    model.runtime.hook_session = Some(HookSessionInfo {
        pid: 42,
        process_name: "game.exe".into(),
        exe_sha256: Some("digest".into()),
        arch_label: "x64".into(),
        detected_engines: Vec::new(),
    });

    let effects = model.update(AppAction::SaveHookProfile {
        hook_name: "UserUI".into(),
        hook_code: Some("HQ0@1000:game.exe".into()),
    });

    assert_eq!(effects, vec![Effect::SaveConfig]);
    let committed = model.config.committed();
    let saved = committed
        .hook
        .saved_profile("game.exe", Some("digest"))
        .unwrap();
    assert_eq!(saved.hook_name, "UserUI");
    assert_eq!(saved.hook_code.as_deref(), Some("HQ0@1000:game.exe"));
}

#[test]
fn changing_the_merge_window_updates_the_config_and_the_live_merger() {
    let mut model = app_model();
    let effects = model.update(AppAction::SetHookMergeWindow(400));

    assert_eq!(effects, vec![Effect::SaveConfig]);
    assert_eq!(model.config.committed().hook.merge_window_ms, 400);
    assert_eq!(model.runtime.hook_merger.window_ms(), 400);
}

#[test]
fn the_merge_window_is_clamped_and_a_repeat_is_ignored() {
    let mut model = app_model();

    assert_eq!(
        model.update(AppAction::SetHookMergeWindow(1)),
        Vec::<Effect>::new(),
        "하한이 기본값과 같아 바뀌는 것이 없다"
    );
    assert_eq!(model.config.committed().hook.merge_window_ms, 100);

    model.update(AppAction::SetHookMergeWindow(u32::MAX));
    assert_eq!(model.config.committed().hook.merge_window_ms, 5_000);

    assert_eq!(
        model.update(AppAction::SetHookMergeWindow(5_000)),
        Vec::<Effect>::new()
    );
}

#[test]
fn a_hook_sentence_waits_for_the_request_in_flight() {
    assert!(!waits_for_pending_translation(None));
    assert!(waits_for_pending_translation(Some(
        std::time::Duration::from_secs(1)
    )));
}

#[test]
fn a_lost_response_stops_blocking_the_queue() {
    assert!(!waits_for_pending_translation(Some(
        std::time::Duration::from_secs(60)
    )));
}

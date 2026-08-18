use super::{EngineGroup, SettingsDialog, format_deepl_key, mask_secret};
use crate::translation::TranslationEngine;

#[test]
fn trackbar_thumb_notifications_apply_the_reported_position() {
    use windows::Win32::UI::Controls::{TB_ENDTRACK, TB_THUMBPOSITION, TB_THUMBTRACK};

    let wparam = 173usize << 16;
    assert_eq!(
        crate::dialogs::trackbar_thumb_position(TB_THUMBTRACK, wparam),
        Some(173)
    );
    assert_eq!(
        crate::dialogs::trackbar_thumb_position(TB_THUMBPOSITION, wparam),
        Some(173)
    );
    assert_eq!(
        crate::dialogs::trackbar_thumb_position(TB_ENDTRACK, wparam),
        None
    );
}

#[test]
fn secret_mask_never_contains_the_complete_secret() {
    let masked = mask_secret("super-secret-1234");
    assert_eq!(masked, "••••1234");
    assert!(!masked.contains("super-secret"));
    assert_eq!(mask_secret("abc"), "••••");
}

#[test]
fn deepl_key_labels_show_the_detected_api_tier() {
    assert_eq!(format_deepl_key("free-secret:fx"), "[무료] ••••t:fx");
    assert_eq!(format_deepl_key("pro-secret"), "[유료] ••••cret");
}

#[test]
fn settings_tabs_include_information_tab() {
    assert_eq!(super::TAB_INFO, 4);
    assert_eq!(super::TAB_COUNT, 5);
    assert_eq!(super::APP_VERSION, env!("CARGO_PKG_VERSION"));
    assert!(!super::APP_VERSION.is_empty());
}

fn declared_control_ids(rc: &str) -> std::collections::HashSet<u16> {
    let mut ids = std::collections::HashSet::new();
    for line in rc.lines() {
        let line = line.trim();
        if line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        for token in line.split([',', ' ', '\t']) {
            if let Ok(value) = token.trim().parse::<u16>() {
                ids.insert(value);
            }
        }
    }
    ids
}

#[test]
fn every_registered_control_id_exists_in_the_resource_script() {
    use super::ctrl_id;

    const SETTINGS_RC: &str = include_str!("../../../../resources/settings.rc");
    let declared = declared_control_ids(SETTINGS_RC);

    let groups: &[(&str, &[u16])] = &[
        ("APPEARANCE_STATIC_IDS", ctrl_id::APPEARANCE_STATIC_IDS),
        ("DISPLAY_STATIC_IDS", ctrl_id::DISPLAY_STATIC_IDS),
        ("TRANSLATION_COMMON_IDS", ctrl_id::TRANSLATION_COMMON_IDS),
        ("HOTKEYS_STATIC_IDS", ctrl_id::HOTKEYS_STATIC_IDS),
        ("INFO_STATIC_IDS", ctrl_id::INFO_STATIC_IDS),
        ("EZTRANS_STATIC_IDS", ctrl_id::EZTRANS_STATIC_IDS),
        ("DEEPL_STATIC_IDS", ctrl_id::DEEPL_STATIC_IDS),
        ("PAPAGO_STATIC_IDS", ctrl_id::PAPAGO_STATIC_IDS),
        ("LLM_STATIC_IDS", ctrl_id::LLM_STATIC_IDS),
        ("CUSTOM_STATIC_IDS", ctrl_id::CUSTOM_STATIC_IDS),
        ("APPEARANCE_IDS", super::init::APPEARANCE_IDS),
        ("DISPLAY_IDS", super::init::DISPLAY_IDS),
        ("HOTKEYS_IDS", super::init::HOTKEYS_IDS),
        ("INFO_IDS", super::init::INFO_IDS),
    ];

    let mut missing = Vec::new();
    for (name, ids) in groups {
        for &id in *ids {
            if !declared.contains(&id) {
                missing.push(format!("{name}: {id}"));
            }
        }
    }

    assert!(
        missing.is_empty(),
        "settings.rc에 없는 컨트롤 ID가 등록되어 설정 창이 열리지 않습니다: {missing:?}"
    );
}

#[test]
fn every_translation_tab_control_is_registered_for_show_hide() {
    use super::ctrl_id;

    const SETTINGS_RC: &str = include_str!("../../../../resources/settings.rc");

    let start = SETTINGS_RC
        .find("\", 2200,")
        .expect("settings.rc에 번역 탭의 첫 컨트롤이 있어야 한다");
    let end = SETTINGS_RC[start..]
        .find("\", 2304,")
        .map(|offset| start + offset)
        .expect("settings.rc에 단축키 탭의 첫 컨트롤이 있어야 한다");
    let section = &SETTINGS_RC[start..end];

    let is_control_id =
        |value: u16| (1200..=1599).contains(&value) || (2000..=2499).contains(&value);
    let declared: std::collections::BTreeSet<u16> = declared_control_ids(section)
        .into_iter()
        .filter(|&id| is_control_id(id))
        .collect();
    assert!(
        declared.len() > 30,
        "번역 탭 구획 파싱이 잘못되었습니다: {declared:?}"
    );

    let mut registered = std::collections::BTreeSet::new();
    registered.extend(ctrl_id::TRANSLATION_COMMON_IDS.iter().copied());
    for ids in [
        ctrl_id::EZTRANS_STATIC_IDS,
        ctrl_id::DEEPL_STATIC_IDS,
        ctrl_id::PAPAGO_STATIC_IDS,
        ctrl_id::LLM_STATIC_IDS,
        ctrl_id::CUSTOM_STATIC_IDS,
    ] {
        registered.extend(ids.iter().copied());
    }
    registered.extend(super::init::engine_control_ids());

    let unregistered: Vec<u16> = declared.difference(&registered).copied().collect();
    assert!(
        unregistered.is_empty(),
        "번역 탭 컨트롤이 어느 목록에도 등록되지 않아 탭 전환/스크롤에서 누락됩니다: {unregistered:?}"
    );
}

#[test]
fn translation_panel_and_height_follow_the_selected_engine() {
    assert_eq!(
        SettingsDialog::engine_group(TranslationEngine::DeepL),
        Some(EngineGroup::DeepL)
    );
    assert_eq!(
        SettingsDialog::engine_group(TranslationEngine::Papago),
        Some(EngineGroup::Papago)
    );
    assert_eq!(
        SettingsDialog::engine_group(TranslationEngine::Custom),
        Some(EngineGroup::Custom)
    );
    assert_eq!(
        SettingsDialog::engine_group(TranslationEngine::Google),
        None
    );

    assert!(
        SettingsDialog::translation_height_for_engine(TranslationEngine::Papago)
            < SettingsDialog::translation_height_for_engine(TranslationEngine::DeepL)
    );
    assert!(
        SettingsDialog::translation_height_for_engine(TranslationEngine::Papago)
            < SettingsDialog::translation_height_for_engine(TranslationEngine::EzTrans)
    );
    assert!(
        SettingsDialog::translation_height_for_engine(TranslationEngine::DeepL)
            < SettingsDialog::translation_height_for_engine(TranslationEngine::Llm)
    );
    assert_eq!(
        SettingsDialog::translation_height_for_engine(TranslationEngine::DeepL),
        365
    );
    assert!(
        SettingsDialog::translation_group_height_for_engine(TranslationEngine::Papago)
            < SettingsDialog::translation_group_height_for_engine(TranslationEngine::DeepL)
    );
    assert!(
        SettingsDialog::translation_group_height_for_engine(TranslationEngine::DeepL)
            < SettingsDialog::translation_group_height_for_engine(TranslationEngine::Llm)
    );
    assert_eq!(
        SettingsDialog::translation_group_height_for_engine(TranslationEngine::DeepL),
        136
    );
    assert_eq!(
        SettingsDialog::translation_height_for_engine(TranslationEngine::Custom),
        SettingsDialog::translation_height_for_engine(TranslationEngine::Papago)
    );
}

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_engine_transition_and_invalid_numeric_input_smoke() {
    use super::ctrl_id;
    use crate::config::Config;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::Controls::{BST_UNCHECKED, EM_GETPASSWORDCHAR};
    use windows::Win32::UI::WindowsAndMessaging::{
        BM_CLICK, BM_GETCHECK, CB_GETCURSEL, CB_SETCURSEL, DestroyWindow, GWL_STYLE,
        GetDesktopWindow, GetDlgItem, GetWindowLongPtrW, GetWindowRect, IsWindow, IsWindowVisible,
        SendMessageW, SetWindowTextW, WM_COMMAND, WS_THICKFRAME,
    };
    use windows::core::w;

    struct DialogGuard(Option<HWND>);

    impl DialogGuard {
        fn close(&mut self) {
            if let Some(hwnd) = self.0.take() {
                unsafe {
                    DestroyWindow(hwnd).unwrap();
                }
            }
        }
    }

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if let Some(hwnd) = self.0.take()
                && unsafe { IsWindow(Some(hwnd)).as_bool() }
            {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }

    fn control(dialog: HWND, id: u16) -> HWND {
        unsafe { GetDlgItem(Some(dialog), id as i32).unwrap() }
    }

    fn combo_index(dialog: HWND, id: u16) -> usize {
        unsafe { SendMessageW(control(dialog, id), CB_GETCURSEL, None, None).0 as usize }
    }

    fn select_combo(dialog: HWND, id: u16, index: usize) {
        let combo = control(dialog, id);
        unsafe {
            let _ = SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(index)), None);
            let command = usize::from(id) | (1usize << 16);
            let _ = SendMessageW(
                dialog,
                WM_COMMAND,
                Some(WPARAM(command)),
                Some(LPARAM(combo.0 as isize)),
            );
        }
    }

    fn send_killfocus(dialog: HWND, id: u16) {
        let edit = control(dialog, id);
        unsafe {
            let command = usize::from(id) | (0x0200usize << 16);
            let _ = SendMessageW(
                dialog,
                WM_COMMAND,
                Some(WPARAM(command)),
                Some(LPARAM(edit.0 as isize)),
            );
        }
    }

    let mut initial = Config::default();
    initial.translation.engine = "deepl".into();
    initial.translation.source_lang = "en".into();
    initial.translation.target_lang = "fr".into();
    initial.translation.eztrans_postprocess_dictionary =
        vec![crate::config::EzTransPostprocessEntry {
            source: "번역 결과".into(),
            target: "후처리 결과".into(),
        }];
    initial.translation.llm.api_key = "openai-key".into();
    initial.translation.llm.temperature = 0.21;
    initial
        .translation
        .llm
        .set_provider(crate::translation::LlmProvider::Anthropic);
    initial.translation.llm.model = "anthropic-model".into();
    initial.translation.llm.api_key = "anthropic-key".into();
    initial.translation.llm.system_prompt = "anthropic prompt".into();
    initial.translation.llm.temperature = 0.72;
    initial.translation.llm.max_tokens = 4_002;
    initial.translation.llm.reasoning_effort = Some(crate::translation::llm::ReasoningEffort::Low);
    initial.translation.llm.debounce_ms = 402;
    initial.translation.llm.glossary = vec![crate::config::LlmGlossaryEntry {
        source: "Claude".into(),
        target: "클로드".into(),
    }];
    initial
        .translation
        .llm
        .set_provider(crate::translation::LlmProvider::OpenAi);
    let config = initial;
    let parent = unsafe { GetDesktopWindow() };
    let hwnd = SettingsDialog::show(parent, config.clone(), None).unwrap();
    let mut dialog = DialogGuard(Some(hwnd));
    assert_ne!(
        unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 } & WS_THICKFRAME.0,
        0,
        "settings dialog must expose the standard resize border"
    );
    let apply = control(hwnd, ctrl_id::APPLY);
    let mut dialog_rect = Default::default();
    let mut apply_rect = Default::default();
    unsafe {
        GetWindowRect(hwnd, &mut dialog_rect).unwrap();
        GetWindowRect(apply, &mut apply_rect).unwrap();
    }
    assert!(unsafe { IsWindowVisible(apply).as_bool() });
    assert!(apply_rect.left >= dialog_rect.left);
    assert!(apply_rect.top >= dialog_rect.top);
    assert!(apply_rect.right <= dialog_rect.right);
    assert!(apply_rect.bottom <= dialog_rect.bottom);
    assert_eq!(combo_index(hwnd, ctrl_id::TRANS_SOURCE_LANG), 2);
    assert_eq!(combo_index(hwnd, ctrl_id::TRANS_TARGET_LANG), 5);

    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::MARGIN_X_EDIT)),
        config.text_margin_x.to_string()
    );
    unsafe {
        SetWindowTextW(control(hwnd, ctrl_id::MARGIN_X_EDIT), w!("999")).unwrap();
    }
    send_killfocus(hwnd, ctrl_id::MARGIN_X_EDIT);
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::MARGIN_X_EDIT)),
        "300"
    );
    super::with_settings_instance(|instance| {
        assert_eq!(instance.draft.borrow().text_margin_x, 300);
    });

    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_TRANSLATION);
    });
    assert!(unsafe { IsWindowVisible(control(hwnd, ctrl_id::DEEPL_KEYS_LIST)).as_bool() });
    assert!(unsafe { IsWindowVisible(control(hwnd, ctrl_id::DEEPL_KEY_TIER_COMBO)).as_bool() });
    assert_eq!(combo_index(hwnd, ctrl_id::DEEPL_KEY_TIER_COMBO), 0);
    assert!(!unsafe { IsWindowVisible(control(hwnd, ctrl_id::PAPAGO_ID_EDIT)).as_bool() });
    assert!(!unsafe { IsWindowVisible(control(hwnd, ctrl_id::LLM_API_KEY_EDIT)).as_bool() });
    let mut deepl_rect = Default::default();
    let mut deepl_group_rect = Default::default();
    let mut deepl_keys_rect = Default::default();
    let mut deepl_key_input_rect = Default::default();
    let mut deepl_last_control_rect = Default::default();
    unsafe {
        GetWindowRect(hwnd, &mut deepl_rect).unwrap();
        GetWindowRect(
            control(hwnd, ctrl_id::TRANSLATION_GROUP),
            &mut deepl_group_rect,
        )
        .unwrap();
        GetWindowRect(
            control(hwnd, ctrl_id::DEEPL_KEYS_LIST),
            &mut deepl_keys_rect,
        )
        .unwrap();
        GetWindowRect(
            control(hwnd, ctrl_id::DEEPL_KEY_ADD_EDIT),
            &mut deepl_key_input_rect,
        )
        .unwrap();
        GetWindowRect(control(hwnd, 2216), &mut deepl_last_control_rect).unwrap();
    }
    assert!(deepl_key_input_rect.top > deepl_keys_rect.bottom);
    assert!(deepl_last_control_rect.bottom < deepl_group_rect.bottom);

    select_combo(
        hwnd,
        ctrl_id::TRANS_ENGINE,
        TranslationEngine::Papago as usize,
    );
    assert!(!unsafe { IsWindowVisible(control(hwnd, ctrl_id::DEEPL_KEYS_LIST)).as_bool() });
    assert!(!unsafe { IsWindowVisible(control(hwnd, ctrl_id::DEEPL_KEY_TIER_COMBO)).as_bool() });
    assert!(unsafe { IsWindowVisible(control(hwnd, ctrl_id::PAPAGO_ID_EDIT)).as_bool() });
    let mut papago_rect = Default::default();
    let mut papago_group_rect = Default::default();
    unsafe {
        GetWindowRect(hwnd, &mut papago_rect).unwrap();
        GetWindowRect(
            control(hwnd, ctrl_id::TRANSLATION_GROUP),
            &mut papago_group_rect,
        )
        .unwrap();
    }
    assert!(papago_rect.bottom - papago_rect.top < deepl_rect.bottom - deepl_rect.top);
    assert!(
        papago_group_rect.bottom - papago_group_rect.top
            < deepl_group_rect.bottom - deepl_group_rect.top
    );

    select_combo(
        hwnd,
        ctrl_id::TRANS_ENGINE,
        TranslationEngine::Custom as usize,
    );
    assert!(unsafe { IsWindowVisible(control(hwnd, ctrl_id::CUSTOM_API_SELECT)).as_bool() });
    assert!(!unsafe { IsWindowVisible(control(hwnd, ctrl_id::PAPAGO_ID_EDIT)).as_bool() });
    let mut custom_group_rect = Default::default();
    let mut custom_last_control_rect = Default::default();
    unsafe {
        GetWindowRect(
            control(hwnd, ctrl_id::TRANSLATION_GROUP),
            &mut custom_group_rect,
        )
        .unwrap();
        GetWindowRect(control(hwnd, 2242), &mut custom_last_control_rect).unwrap();
    }
    assert_eq!(
        custom_group_rect.bottom - custom_group_rect.top,
        papago_group_rect.bottom - papago_group_rect.top
    );
    assert!(custom_last_control_rect.bottom < custom_group_rect.bottom);

    select_combo(hwnd, ctrl_id::TRANS_ENGINE, TranslationEngine::Llm as usize);
    assert!(unsafe { IsWindowVisible(control(hwnd, ctrl_id::LLM_API_KEY_EDIT)).as_bool() });
    assert!(unsafe { IsWindowVisible(control(hwnd, ctrl_id::LLM_API_KEY_VISIBLE)).as_bool() });
    assert_eq!(
        unsafe {
            SendMessageW(
                control(hwnd, ctrl_id::LLM_API_KEY_VISIBLE),
                BM_GETCHECK,
                None,
                None,
            )
            .0
        },
        BST_UNCHECKED.0 as isize
    );
    assert_ne!(
        unsafe {
            SendMessageW(
                control(hwnd, ctrl_id::LLM_API_KEY_EDIT),
                EM_GETPASSWORDCHAR,
                None,
                None,
            )
            .0
        },
        0
    );
    unsafe {
        let _ = SendMessageW(
            control(hwnd, ctrl_id::LLM_API_KEY_VISIBLE),
            BM_CLICK,
            None,
            None,
        );
    }
    assert_eq!(
        unsafe {
            SendMessageW(
                control(hwnd, ctrl_id::LLM_API_KEY_EDIT),
                EM_GETPASSWORDCHAR,
                None,
                None,
            )
            .0
        },
        0
    );
    unsafe {
        let _ = SendMessageW(
            control(hwnd, ctrl_id::LLM_API_KEY_VISIBLE),
            BM_CLICK,
            None,
            None,
        );
    }
    assert_ne!(
        unsafe {
            SendMessageW(
                control(hwnd, ctrl_id::LLM_API_KEY_EDIT),
                EM_GETPASSWORDCHAR,
                None,
                None,
            )
            .0
        },
        0
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_MODEL_EDIT)),
        crate::translation::LlmProvider::OpenAi.default_model()
    );
    assert_eq!(combo_index(hwnd, ctrl_id::LLM_REASONING_EFFORT), 0);
    select_combo(hwnd, ctrl_id::LLM_REASONING_EFFORT, 5);
    super::with_settings_instance(|instance| {
        assert_eq!(
            instance.draft.borrow().translation.llm.reasoning_effort,
            Some(crate::translation::llm::ReasoningEffort::High)
        );
    });

    select_combo(
        hwnd,
        ctrl_id::LLM_PROVIDER,
        crate::translation::LlmProvider::Anthropic as usize,
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_MODEL_EDIT)),
        "anthropic-model"
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_API_KEY_EDIT)),
        "anthropic-key"
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_SYSTEM_PROMPT_EDIT)),
        "anthropic prompt"
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_TEMPERATURE_EDIT)),
        "0.72"
    );
    assert_eq!(
        unsafe {
            SendMessageW(
                control(hwnd, ctrl_id::LLM_TEMPERATURE_TRACKBAR),
                crate::dialogs::TBM_GETPOS,
                None,
                None,
            )
            .0
        },
        72
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_MAX_TOKENS_EDIT)),
        "4002"
    );
    assert_eq!(combo_index(hwnd, ctrl_id::LLM_REASONING_EFFORT), 3);
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_DEBOUNCE_EDIT)),
        "402"
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_GLOSSARY_COUNT_LABEL)),
        "사전 항목: 1"
    );

    select_combo(
        hwnd,
        ctrl_id::LLM_PROVIDER,
        crate::translation::LlmProvider::OpenAi as usize,
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_API_KEY_EDIT)),
        "openai-key"
    );
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_TEMPERATURE_EDIT)),
        "0.21"
    );
    assert_eq!(combo_index(hwnd, ctrl_id::LLM_REASONING_EFFORT), 5);
    let mut llm_group_rect = Default::default();
    let mut llm_last_control_rect = Default::default();
    unsafe {
        GetWindowRect(
            control(hwnd, ctrl_id::TRANSLATION_GROUP),
            &mut llm_group_rect,
        )
        .unwrap();
        GetWindowRect(
            control(hwnd, ctrl_id::LLM_GLOSSARY_EDIT_BTN),
            &mut llm_last_control_rect,
        )
        .unwrap();
    }
    assert!(
        llm_group_rect.bottom - llm_group_rect.top > deepl_group_rect.bottom - deepl_group_rect.top
    );
    assert!(llm_last_control_rect.bottom < llm_group_rect.bottom);

    select_combo(hwnd, ctrl_id::TRANS_ENGINE, 0);

    assert_eq!(combo_index(hwnd, ctrl_id::TRANS_SOURCE_LANG), 0);
    assert_eq!(combo_index(hwnd, ctrl_id::TRANS_TARGET_LANG), 0);
    assert!(unsafe {
        IsWindowVisible(control(hwnd, ctrl_id::EZTRANS_DICTIONARY_EDIT_BTN)).as_bool()
    });
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(
            hwnd,
            ctrl_id::EZTRANS_DICTIONARY_COUNT_LABEL
        )),
        "후처리 사전: 1"
    );
    let max_tokens = config.translation.llm.max_tokens;
    unsafe {
        SetWindowTextW(control(hwnd, ctrl_id::LLM_MAX_TOKENS_EDIT), w!("invalid")).unwrap();
    }
    send_killfocus(hwnd, ctrl_id::LLM_MAX_TOKENS_EDIT);
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_MAX_TOKENS_EDIT)),
        max_tokens.to_string()
    );
    unsafe {
        SetWindowTextW(control(hwnd, ctrl_id::LLM_TEMPERATURE_EDIT), w!("0.73")).unwrap();
    }
    send_killfocus(hwnd, ctrl_id::LLM_TEMPERATURE_EDIT);
    assert_eq!(
        unsafe {
            SendMessageW(
                control(hwnd, ctrl_id::LLM_TEMPERATURE_TRACKBAR),
                crate::dialogs::TBM_GETPOS,
                None,
                None,
            )
            .0
        },
        73
    );
    unsafe {
        SetWindowTextW(control(hwnd, ctrl_id::LLM_TEMPERATURE_EDIT), w!("invalid")).unwrap();
    }
    send_killfocus(hwnd, ctrl_id::LLM_TEMPERATURE_EDIT);
    assert_eq!(
        crate::dialogs::helpers::get_window_text(control(hwnd, ctrl_id::LLM_TEMPERATURE_EDIT)),
        "0.73"
    );
    dialog.close();
}

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_eztrans_warning_labels_follow_tab_visibility() {
    use super::ctrl_id;
    use crate::config::Config;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetDesktopWindow, GetDlgItem, IsWindow, IsWindowVisible,
    };

    struct DialogGuard(HWND);

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if unsafe { IsWindow(Some(self.0)).as_bool() } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    fn control(dialog: HWND, id: u16) -> HWND {
        unsafe { GetDlgItem(Some(dialog), id as i32).unwrap() }
    }

    let mut config = Config::default();
    config.translation.engine = "eztrans".into();
    config.translation.eztrans_dictionary_path = "C:\\없는경로\\NotJisJK.flat.bin".into();
    config.translation.eztrans_ehnd_path = "C:\\없는경로\\NotEhnd".into();

    let hwnd = SettingsDialog::show(unsafe { GetDesktopWindow() }, config, None).unwrap();
    let _dialog = DialogGuard(hwnd);

    let dll_warning = control(hwnd, ctrl_id::EZTRANS_DICTIONARY_WARNING_LABEL);
    let ehnd_warning = control(hwnd, ctrl_id::EZTRANS_EHND_WARNING_LABEL);

    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_TRANSLATION);
        instance.refresh_eztrans_path_warnings();
    });
    assert!(
        crate::dialogs::helpers::get_window_text(dll_warning)
            .contains("EzTrans 평면 사전이 아닙니다"),
        "잘못된 평면 사전 경로인데 경고 문구가 비어 있습니다"
    );
    assert!(
        crate::dialogs::helpers::get_window_text(ehnd_warning).contains("필터 폴더가 아닙니다"),
        "잘못된 Ehnd 경로인데 경고 문구가 비어 있습니다"
    );
    assert!(unsafe { IsWindowVisible(dll_warning).as_bool() });
    assert!(unsafe { IsWindowVisible(ehnd_warning).as_bool() });

    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_APPEARANCE);
    });
    assert!(
        !unsafe { IsWindowVisible(dll_warning).as_bool() },
        "EzTrans 사전 경고 라벨이 외관 탭 위에 남아 있습니다"
    );
    assert!(
        !unsafe { IsWindowVisible(ehnd_warning).as_bool() },
        "EzTrans Ehnd 경고 라벨이 외관 탭 위에 남아 있습니다"
    );

    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_TRANSLATION);
        {
            let mut draft = instance.draft.borrow_mut();
            draft.translation.eztrans_dictionary_path = String::new();
            draft.translation.eztrans_ehnd_path = String::new();
        }
        instance.refresh_eztrans_path_warnings();
    });
    assert!(
        crate::dialogs::helpers::get_window_text(dll_warning)
            .contains("EzTrans 평면 사전이 아닙니다"),
        "경로가 비었는데도 사전 경고가 표시되지 않습니다"
    );
    assert!(
        crate::dialogs::helpers::get_window_text(ehnd_warning).contains("필터 폴더가 아닙니다"),
        "Ehnd 경로가 비었는데도 필수 설정 경고가 표시되지 않습니다"
    );
}

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_scrolling_moves_every_child_exactly_once() {
    use super::ctrl_id;
    use crate::config::Config;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetDesktopWindow, GetDlgItem, GetWindowRect, IsWindow,
    };

    struct DialogGuard(HWND);

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if unsafe { IsWindow(Some(self.0)).as_bool() } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    fn control(dialog: HWND, id: u16) -> HWND {
        unsafe { GetDlgItem(Some(dialog), id as i32).unwrap() }
    }

    fn top_of(dialog: HWND, id: u16) -> i32 {
        let mut rect = Default::default();
        unsafe {
            GetWindowRect(control(dialog, id), &mut rect).unwrap();
        }
        rect.top
    }

    let mut config = Config::default();
    config.translation.engine = "eztrans".into();
    let hwnd = SettingsDialog::show(unsafe { GetDesktopWindow() }, config, None).unwrap();
    let _dialog = DialogGuard(hwnd);

    let probes = [
        ctrl_id::TRANS_ENGINE,
        ctrl_id::TRANSLATION_GROUP,
        ctrl_id::EZTRANS_DICTIONARY_EDIT,
        ctrl_id::EZTRANS_DICTIONARY_WARNING_LABEL,
        ctrl_id::APPLY,
    ];

    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_TRANSLATION);
    });

    let before: Vec<i32> = probes.iter().map(|&id| top_of(hwnd, id)).collect();

    const DELTA: i32 = 40;
    super::with_settings_instance(|instance| {
        instance.scroll_max = 200;
        instance.scroll_to(DELTA);
    });

    let after: Vec<i32> = probes.iter().map(|&id| top_of(hwnd, id)).collect();
    for ((&id, &was), &now) in probes.iter().zip(&before).zip(&after) {
        assert_eq!(
            was - now,
            DELTA,
            "컨트롤 {id}이(가) {}px 이동했습니다(기대 {DELTA}px). \
             중복 등록이면 2배, 누락이면 0px가 됩니다.",
            was - now
        );
    }

    super::with_settings_instance(|instance| {
        instance.scroll_to(0);
    });
    let restored: Vec<i32> = probes.iter().map(|&id| top_of(hwnd, id)).collect();
    assert_eq!(
        restored, before,
        "스크롤 왕복 후 위치가 원래대로 돌아오지 않았습니다"
    );
}

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_reset_scroll_offset_restores_child_positions() {
    use super::ctrl_id;
    use crate::config::Config;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetDesktopWindow, GetDlgItem, GetWindowRect, IsWindow,
    };

    struct DialogGuard(HWND);

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if unsafe { IsWindow(Some(self.0)).as_bool() } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    fn top_of(dialog: HWND, id: u16) -> i32 {
        let mut rect = Default::default();
        unsafe {
            let control = GetDlgItem(Some(dialog), id as i32).unwrap();
            GetWindowRect(control, &mut rect).unwrap();
        }
        rect.top
    }

    let hwnd =
        SettingsDialog::show(unsafe { GetDesktopWindow() }, Config::default(), None).unwrap();
    let _dialog = DialogGuard(hwnd);

    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_HOTKEYS);
    });
    let baseline = top_of(hwnd, ctrl_id::HOTKEYS_LIST);

    super::with_settings_instance(|instance| {
        instance.scroll_max = 200;
        instance.scroll_to(60);
    });
    assert_eq!(
        baseline - top_of(hwnd, ctrl_id::HOTKEYS_LIST),
        60,
        "스크롤이 적용되지 않아 복원 검사가 무의미합니다"
    );

    super::with_settings_instance(|instance| {
        instance.reset_scroll_offset();
        assert_eq!(instance.scroll_pos, 0);
    });
    assert_eq!(
        top_of(hwnd, ctrl_id::HOTKEYS_LIST),
        baseline,
        "reset_scroll_offset이 자식 컨트롤을 원점으로 되돌리지 않았습니다"
    );
}

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_display_tab_keeps_cache_controls_visible() {
    use super::ctrl_id;
    use crate::config::Config;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetDesktopWindow, GetDlgItem, GetWindowRect, IsWindow, IsWindowVisible,
    };

    struct DialogGuard(HWND);

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if unsafe { IsWindow(Some(self.0)).as_bool() } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    fn control(dialog: HWND, id: u16) -> HWND {
        unsafe { GetDlgItem(Some(dialog), id as i32).unwrap() }
    }

    let hwnd =
        SettingsDialog::show(unsafe { GetDesktopWindow() }, Config::default(), None).unwrap();
    let _dialog = DialogGuard(hwnd);
    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_DISPLAY);
    });

    let cache_clear = control(hwnd, ctrl_id::CLIPBOARD_CACHE_CLEAR);
    let mut group_rect = Default::default();
    let mut cache_clear_rect = Default::default();
    let mut tab_rect = Default::default();
    let mut apply_rect = Default::default();
    unsafe {
        GetWindowRect(control(hwnd, 2101), &mut group_rect).unwrap();
        GetWindowRect(cache_clear, &mut cache_clear_rect).unwrap();
        GetWindowRect(control(hwnd, ctrl_id::TAB_CONTROL), &mut tab_rect).unwrap();
        GetWindowRect(control(hwnd, ctrl_id::APPLY), &mut apply_rect).unwrap();
    }

    assert!(unsafe { IsWindowVisible(cache_clear).as_bool() });
    assert!(cache_clear_rect.bottom < group_rect.bottom);
    assert!(cache_clear_rect.bottom < tab_rect.bottom);
    assert!(group_rect.bottom < apply_rect.top);
}

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_owner_draw_color_survives_tab_switch() {
    use super::ctrl_id;
    use crate::config::Config;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC, UpdateWindow};
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetDesktopWindow, GetDlgItem, IsWindow,
    };

    struct DialogGuard(HWND);

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if unsafe { IsWindow(Some(self.0)).as_bool() } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    let config = Config {
        background_color: 0xff_12_34_56,
        ..Config::default()
    };
    let hwnd = SettingsDialog::show(unsafe { GetDesktopWindow() }, config, None).unwrap();
    let _dialog = DialogGuard(hwnd);

    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_DISPLAY);
        instance.switch_tab(super::TAB_APPEARANCE);
    });

    let button =
        unsafe { GetDlgItem(Some(hwnd), ctrl_id::BACKGROUND_COLOR as i32).expect("color button") };
    unsafe {
        UpdateWindow(button).expect("owner-draw repaint");
        let hdc = GetDC(Some(button));
        assert!(!hdc.is_invalid());
        let pixel = GetPixel(hdc, 5, 5);
        let _ = ReleaseDC(Some(button), hdc);
        assert_eq!(
            pixel.0, 0x00_56_34_12,
            "탭 전환 후 배경색 owner-draw 버튼이 다시 그려지지 않았습니다"
        );
    }
}

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_hotkeys_tab_layout_smoke() {
    use super::ctrl_id;
    use crate::config::Config;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetDesktopWindow, GetDlgItem, GetWindowRect, IsWindow, IsWindowVisible,
        SendMessageW, WM_COMMAND,
    };

    struct DialogGuard(HWND);

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if unsafe { IsWindow(Some(self.0)).as_bool() } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    fn control(dialog: HWND, id: u16) -> HWND {
        unsafe { GetDlgItem(Some(dialog), id as i32).unwrap() }
    }

    let mut config = Config::default();
    config.hotkeys.toggle_window = "F8".parse().unwrap();
    let hwnd = SettingsDialog::show(unsafe { GetDesktopWindow() }, config, None).unwrap();
    let _dialog = DialogGuard(hwnd);
    super::with_settings_instance(|instance| {
        instance.switch_tab(super::TAB_HOTKEYS);
    });

    let mut list_rect = Default::default();
    let mut reset_rect = Default::default();
    let mut tab_rect = Default::default();
    let mut apply_rect = Default::default();
    unsafe {
        GetWindowRect(control(hwnd, ctrl_id::HOTKEYS_LIST), &mut list_rect).unwrap();
        GetWindowRect(control(hwnd, ctrl_id::HOTKEYS_RESET), &mut reset_rect).unwrap();
        GetWindowRect(control(hwnd, ctrl_id::TAB_CONTROL), &mut tab_rect).unwrap();
        GetWindowRect(control(hwnd, ctrl_id::APPLY), &mut apply_rect).unwrap();
    }

    assert!(unsafe { IsWindowVisible(control(hwnd, ctrl_id::HOTKEYS_LIST)).as_bool() });
    assert!(unsafe { IsWindowVisible(control(hwnd, ctrl_id::HOTKEYS_RESET)).as_bool() });
    assert!(list_rect.bottom <= tab_rect.bottom);
    assert!(reset_rect.top > list_rect.bottom);
    assert!(reset_rect.bottom <= tab_rect.bottom);
    assert!(list_rect.bottom < apply_rect.top);

    let reset = control(hwnd, ctrl_id::HOTKEYS_RESET);
    unsafe {
        let _ = SendMessageW(
            hwnd,
            WM_COMMAND,
            Some(WPARAM(usize::from(ctrl_id::HOTKEYS_RESET))),
            Some(LPARAM(reset.0 as isize)),
        );
    }
    super::with_settings_instance(|instance| {
        assert_eq!(instance.draft.borrow().hotkeys, Default::default());
        assert!(instance.has_unapplied_changes.get());
    });
}

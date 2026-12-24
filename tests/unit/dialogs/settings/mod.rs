#[test]
fn trackbar_thumb_notifications_apply_the_reported_position() {
    use windows_sys::Win32::UI::Controls::{TB_ENDTRACK, TB_THUMBPOSITION, TB_THUMBTRACK};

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
        ("LOCAL_ENGINE_STATIC_IDS", ctrl_id::LOCAL_ENGINE_STATIC_IDS),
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
        ctrl_id::LOCAL_ENGINE_STATIC_IDS,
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

#[cfg(test)]
#[path = "smoke_engine.rs"]
mod smoke_engine;

#[cfg(test)]
#[path = "smoke_scroll.rs"]
mod smoke_scroll;

#[cfg(test)]
#[path = "smoke_misc.rs"]
mod smoke_misc;

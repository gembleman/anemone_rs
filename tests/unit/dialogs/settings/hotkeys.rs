use super::*;

#[test]
fn modifier_keys_are_not_complete_hotkeys() {
    for key in [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ] {
        assert!(is_modifier_key(key as u32));
    }
    assert!(!is_modifier_key(VK_K as u32));
}

#[test]
fn main_key_keeps_all_pressed_modifiers() {
    let spec = hotkey_from_state(VK_K as u32, true, true, false, false);
    assert_eq!(spec.to_string(), "Ctrl+Shift+K");
    assert!(spec.ctrl);
    assert!(spec.shift);
    assert_eq!(spec.vk, VK_K as u32);
}

#[test]
fn list_rows_map_to_stable_hotkey_slots() {
    assert_eq!(slot_from_row(0), Some(HotkeySlot::ToggleWindow));
    assert_eq!(slot_from_row(3), Some(HotkeySlot::ClipboardWatch));
    assert_eq!(slot_from_row(5), Some(HotkeySlot::HistoryNext));
    assert_eq!(slot_from_row(6), None);
}

#[test]
fn reset_hotkeys_restores_defaults_only_when_needed() {
    let defaults = HotkeyConfig::default();
    let mut hotkeys = defaults.clone();
    hotkeys.toggle_window = HotkeySpec::new(false, false, false, false, VK_F8 as u32);

    assert!(reset_hotkeys(&mut hotkeys));
    assert_eq!(hotkeys, defaults);
    assert!(!reset_hotkeys(&mut hotkeys));
}

#[test]
fn modified_dialog_keys_are_captured_by_the_list() {
    for key in [VK_TAB, VK_RETURN, VK_ESCAPE] {
        for (ctrl, alt, win) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            assert_eq!(
                list_dialog_code(key as u32, ctrl, alt, win),
                DLGC_WANTMESSAGE
            );
        }
        assert_eq!(list_dialog_code(key as u32, false, false, false), 0);
        assert!(hotkey_from_state(key as u32, true, false, false, false).is_valid());
    }
    assert_eq!(list_dialog_code(u32::from(b'A'), true, false, false), 0);
}

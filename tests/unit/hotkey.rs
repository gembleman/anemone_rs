use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12,
};

fn unlikely_spec(vk: u16) -> HotkeySpec {
    HotkeySpec::new(true, true, true, false, vk as u32)
}

fn unlikely_config() -> HotkeyConfig {
    HotkeyConfig {
        toggle_window: unlikely_spec(VK_F7),
        text_size_up: unlikely_spec(VK_F8),
        text_size_down: unlikely_spec(VK_F9),
        clipboard_watch: unlikely_spec(VK_F10),
        history_prev: unlikely_spec(VK_F11),
        history_next: unlikely_spec(VK_F12),
    }
}

#[test]
fn slot_ids_roundtrip() {
    for (slot, _) in HotkeyConfig::default().entries() {
        assert_eq!(
            HotkeyManager::slot_for_id(HotkeyManager::id_for_slot(slot)),
            Some(slot)
        );
    }
}

#[test]
fn one_taken_hotkey_does_not_block_the_others() {
    let config = unlikely_config();
    let mut blocker = HotkeyManager::new(std::ptr::null_mut());
    blocker
        .register(
            100,
            config.text_size_down.modifiers(),
            config.text_size_down.vk,
        )
        .expect("차단용 단축키 등록");

    let mut manager = HotkeyManager::new(std::ptr::null_mut());
    let failures = manager.register_from_config(&config);

    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].slot, HotkeySlot::TextSizeDown);
    assert_eq!(failures[0].spec, config.text_size_down);
    assert_eq!(manager.registered.len(), 5);
    assert!(
        !manager
            .registered
            .contains(&HotkeyManager::id_for_slot(HotkeySlot::TextSizeDown))
    );

    manager.unregister_all();
    assert!(manager.registered.is_empty());
}

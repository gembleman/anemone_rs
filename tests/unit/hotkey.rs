use super::*;
use std::sync::Mutex;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_SHIFT, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12,
};

static SYSTEM_HOTKEYS: Mutex<()> = Mutex::new(());

fn lock_system_hotkeys() -> std::sync::MutexGuard<'static, ()> {
    SYSTEM_HOTKEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn blocker_for(spec: HotkeySpec) -> HotkeyManager {
    let mut blocker = HotkeyManager::new(std::ptr::null_mut());
    blocker
        .register(100, spec.modifiers(), spec.vk)
        .expect("차단용 단축키 등록");
    blocker
}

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
    let _guard = lock_system_hotkeys();
    let config = unlikely_config();
    let _blocker = blocker_for(config.text_size_down);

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

#[test]
fn toggles_ignore_key_repeat_but_stepping_commands_repeat() {
    let spec = unlikely_spec(VK_F7);
    let plain = MOD_CONTROL | MOD_SHIFT | MOD_ALT;
    for slot in [HotkeySlot::ToggleWindow, HotkeySlot::ClipboardWatch] {
        assert_eq!(
            HotkeyManager::modifiers_for(slot, spec),
            plain | MOD_NOREPEAT
        );
    }
    for slot in [
        HotkeySlot::TextSizeUp,
        HotkeySlot::TextSizeDown,
        HotkeySlot::HistoryPrev,
        HotkeySlot::HistoryNext,
    ] {
        assert_eq!(HotkeyManager::modifiers_for(slot, spec), plain);
    }
}

#[test]
fn apply_retries_failed_hotkeys_and_reports_each_failure_once() {
    let _guard = lock_system_hotkeys();
    let config = unlikely_config();
    let mut manager = HotkeyManager::new(std::ptr::null_mut());

    let blocker = blocker_for(config.history_prev);
    let failures = manager.apply(&config);
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].slot, HotkeySlot::HistoryPrev);

    assert!(manager.apply(&config).is_empty());
    assert_eq!(manager.registered.len(), 5);

    drop(blocker);
    assert!(manager.apply(&config).is_empty());
    assert_eq!(manager.registered.len(), 6);
    assert!(manager.failed.is_empty());
}

#[test]
fn suspend_releases_hotkeys_until_resume() {
    let _guard = lock_system_hotkeys();
    let config = unlikely_config();
    let mut manager = HotkeyManager::new(std::ptr::null_mut());
    assert!(manager.apply(&config).is_empty());

    manager.suspend();
    assert!(manager.registered.is_empty());
    let mut probe = HotkeyManager::new(std::ptr::null_mut());
    probe
        .register(
            100,
            config.toggle_window.modifiers(),
            config.toggle_window.vk,
        )
        .expect("일시 해제된 단축키는 다른 곳에서 등록할 수 있어야 한다");
    probe.unregister_all();

    let mut changed = config.clone();
    changed.toggle_window = unlikely_spec(VK_F6);
    assert!(manager.apply(&changed).is_empty());
    assert!(manager.registered.is_empty());

    assert!(manager.resume().is_empty());
    assert_eq!(manager.registered.len(), 6);
    assert_eq!(manager.applied.as_ref(), Some(&changed));
}

use windows_core::*;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
};

use crate::config::{HotkeyConfig, HotkeySlot};

pub mod id {
    pub const TOGGLE_WINDOW: i32 = 1;
    pub const TEXT_SIZE_UP: i32 = 2;
    pub const TEXT_SIZE_DOWN: i32 = 3;
    pub const CLIPBOARD_WATCH: i32 = 4;
    pub const HISTORY_PREV: i32 = 5;
    pub const HISTORY_NEXT: i32 = 6;
}

pub struct HotkeyManager {
    hwnd: HWND,
    registered: Vec<i32>,
}

impl HotkeyManager {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            registered: Vec::new(),
        }
    }

    pub fn register_from_config(&mut self, config: &HotkeyConfig) -> Result<()> {
        let registered_before = self.registered.len();
        let result = (|| {
            for (slot, spec) in config.entries() {
                let hotkey_id = match slot {
                    HotkeySlot::ToggleWindow => id::TOGGLE_WINDOW,
                    HotkeySlot::TextSizeUp => id::TEXT_SIZE_UP,
                    HotkeySlot::TextSizeDown => id::TEXT_SIZE_DOWN,
                    HotkeySlot::ClipboardWatch => id::CLIPBOARD_WATCH,
                    HotkeySlot::HistoryPrev => id::HISTORY_PREV,
                    HotkeySlot::HistoryNext => id::HISTORY_NEXT,
                };
                self.register(hotkey_id, spec.modifiers(), spec.vk)?;
            }
            Ok(())
        })();
        if result.is_err() {
            self.unregister_from(registered_before);
        }
        result
    }

    pub fn register(&mut self, id: i32, modifiers: HOT_KEY_MODIFIERS, vk: u32) -> Result<()> {
        unsafe {
            if RegisterHotKey(self.hwnd, id, modifiers, vk) == 0 {
                return Err(Error::from_thread());
            }
            self.registered.push(id);
            Ok(())
        }
    }

    pub fn unregister_all(&mut self) {
        self.unregister_from(0);
    }

    fn unregister_from(&mut self, start: usize) {
        for &id in self.registered[start..].iter().rev() {
            unsafe {
                let _ = UnregisterHotKey(self.hwnd, id);
            }
        }
        self.registered.truncate(start);
    }

    pub fn slot_for_id(hotkey_id: i32) -> Option<HotkeySlot> {
        match hotkey_id {
            id::TOGGLE_WINDOW => Some(HotkeySlot::ToggleWindow),
            id::TEXT_SIZE_UP => Some(HotkeySlot::TextSizeUp),
            id::TEXT_SIZE_DOWN => Some(HotkeySlot::TextSizeDown),
            id::CLIPBOARD_WATCH => Some(HotkeySlot::ClipboardWatch),
            id::HISTORY_PREV => Some(HotkeySlot::HistoryPrev),
            id::HISTORY_NEXT => Some(HotkeySlot::HistoryNext),
            _ => None,
        }
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        self.unregister_all();
    }
}

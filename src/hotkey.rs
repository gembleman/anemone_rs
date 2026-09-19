use windows_core::*;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};

use crate::config::{HotkeyConfig, HotkeySlot, HotkeySpec};

pub mod id {
    pub const TOGGLE_WINDOW: i32 = 1;
    pub const TEXT_SIZE_UP: i32 = 2;
    pub const TEXT_SIZE_DOWN: i32 = 3;
    pub const CLIPBOARD_WATCH: i32 = 4;
    pub const HISTORY_PREV: i32 = 5;
    pub const HISTORY_NEXT: i32 = 6;
}

#[derive(Debug)]
pub struct HotkeyRegistrationFailure {
    pub slot: HotkeySlot,
    pub spec: HotkeySpec,
    pub error: Error,
}

pub struct HotkeyManager {
    hwnd: HWND,
    registered: Vec<i32>,
    applied: Option<HotkeyConfig>,
    failed: Vec<(HotkeySlot, HotkeySpec)>,
    suspended: bool,
}

impl HotkeyManager {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            registered: Vec::new(),
            applied: None,
            failed: Vec::new(),
            suspended: false,
        }
    }

    pub fn apply(&mut self, config: &HotkeyConfig) -> Vec<HotkeyRegistrationFailure> {
        if self.applied.as_ref() == Some(config) && self.failed.is_empty() {
            return Vec::new();
        }
        self.applied = Some(config.clone());
        if self.suspended {
            return Vec::new();
        }
        self.register_applied()
    }

    pub fn suspend(&mut self) {
        if !self.suspended {
            self.suspended = true;
            self.unregister_all();
        }
    }

    pub fn resume(&mut self) -> Vec<HotkeyRegistrationFailure> {
        if !self.suspended {
            return Vec::new();
        }
        self.suspended = false;
        self.register_applied()
    }

    fn register_applied(&mut self) -> Vec<HotkeyRegistrationFailure> {
        self.unregister_all();
        let Some(config) = self.applied.clone() else {
            return Vec::new();
        };
        let failures = self.register_from_config(&config);
        let previously_failed = std::mem::replace(
            &mut self.failed,
            failures
                .iter()
                .map(|failure| (failure.slot, failure.spec))
                .collect(),
        );
        failures
            .into_iter()
            .filter(|failure| !previously_failed.contains(&(failure.slot, failure.spec)))
            .collect()
    }

    pub fn register_from_config(
        &mut self,
        config: &HotkeyConfig,
    ) -> Vec<HotkeyRegistrationFailure> {
        config
            .entries()
            .into_iter()
            .filter_map(|(slot, spec)| {
                self.register(
                    Self::id_for_slot(slot),
                    Self::modifiers_for(slot, spec),
                    spec.vk,
                )
                .err()
                .map(|error| HotkeyRegistrationFailure { slot, spec, error })
            })
            .collect()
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
        for &id in self.registered.iter().rev() {
            unsafe {
                let _ = UnregisterHotKey(self.hwnd, id);
            }
        }
        self.registered.clear();
    }

    fn modifiers_for(slot: HotkeySlot, spec: HotkeySpec) -> HOT_KEY_MODIFIERS {
        match slot {
            HotkeySlot::ToggleWindow | HotkeySlot::ClipboardWatch => {
                spec.modifiers() | MOD_NOREPEAT
            }
            HotkeySlot::TextSizeUp
            | HotkeySlot::TextSizeDown
            | HotkeySlot::HistoryPrev
            | HotkeySlot::HistoryNext => spec.modifiers(),
        }
    }

    pub fn id_for_slot(slot: HotkeySlot) -> i32 {
        match slot {
            HotkeySlot::ToggleWindow => id::TOGGLE_WINDOW,
            HotkeySlot::TextSizeUp => id::TEXT_SIZE_UP,
            HotkeySlot::TextSizeDown => id::TEXT_SIZE_DOWN,
            HotkeySlot::ClipboardWatch => id::CLIPBOARD_WATCH,
            HotkeySlot::HistoryPrev => id::HISTORY_PREV,
            HotkeySlot::HistoryNext => id::HISTORY_NEXT,
        }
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

#[cfg(test)]
#[path = "../tests/unit/hotkey.rs"]
mod tests;

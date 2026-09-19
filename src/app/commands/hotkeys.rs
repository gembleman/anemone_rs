use windows_core::Error;
use windows_sys::Win32::Foundation::HWND;

use super::Result;
use crate::app::{App, state};
use crate::config::HotkeySlot;
use crate::hotkey::HotkeyManager;

pub(crate) fn command_from_hotkey_id(id: i32) -> Option<state::AppCommand> {
    match HotkeyManager::slot_for_id(id)? {
        HotkeySlot::ToggleWindow => Some(state::AppCommand::WindowShow),
        HotkeySlot::TextSizeUp => Some(state::AppCommand::TextSizeUp),
        HotkeySlot::TextSizeDown => Some(state::AppCommand::TextSizeDown),
        HotkeySlot::ClipboardWatch => Some(state::AppCommand::ClipboardWatch),
        HotkeySlot::HistoryPrev => Some(state::AppCommand::HistoryPrev),
        HotkeySlot::HistoryNext => Some(state::AppCommand::HistoryNext),
    }
}

impl App {
    pub(in crate::app) fn handle_hotkey(&mut self, id: i32) -> Result<()> {
        if let Some(command) = command_from_hotkey_id(id) {
            let effects = self.model.update(state::AppAction::Command(command));
            self.run_effects(effects);
        }
        Ok(())
    }

    pub(in crate::app) fn reregister_hotkeys(&mut self) {
        let Some(hotkey) = self.hotkey.as_mut() else {
            return;
        };
        hotkey.unregister_all();
        if let Err(error) = hotkey.register_from_config(&self.model.config.hotkeys) {
            tracing::warn!("단축키를 다시 등록하지 못했습니다: {error}");
            show_hotkey_registration_error(self.hwnd, &error);
        }
    }
}

pub(in crate::app) fn show_hotkey_registration_error(hwnd: HWND, error: &Error) {
    crate::dialogs::helpers::show_error_message(
        hwnd,
        "단축키 등록 오류",
        &format!(
            "단축키를 등록하지 못했습니다. 다른 프로그램이 이미 사용 중일 수 있습니다.\n\n{error}"
        ),
    );
}

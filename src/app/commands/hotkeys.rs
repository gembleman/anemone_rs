use windows_sys::Win32::Foundation::HWND;

use super::Result;
use crate::app::{App, state};
use crate::config::HotkeySlot;
use crate::hotkey::{HotkeyManager, HotkeyRegistrationFailure};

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
        let failures = hotkey.apply(&self.model.config.committed().hotkeys);
        show_hotkey_registration_failures(self.hwnd, &failures);
    }

    pub(in crate::app) fn suspend_hotkeys(&mut self) {
        if let Some(hotkey) = self.hotkey.as_mut() {
            hotkey.suspend();
        }
    }

    pub(in crate::app) fn resume_hotkeys(&mut self) {
        let Some(hotkey) = self.hotkey.as_mut() else {
            return;
        };
        let failures = hotkey.resume();
        show_hotkey_registration_failures(self.hwnd, &failures);
    }
}

pub(in crate::app) fn show_hotkey_registration_failures(
    hwnd: HWND,
    failures: &[HotkeyRegistrationFailure],
) {
    if failures.is_empty() {
        return;
    }
    for failure in failures {
        tracing::warn!(
            "단축키를 등록하지 못했습니다: {} ({}): {}",
            failure.slot.label(),
            failure.spec,
            failure.error
        );
    }
    crate::dialogs::helpers::show_error_message(
        hwnd,
        "단축키 등록 오류",
        &hotkey_registration_failure_message(failures),
    );
}

pub(crate) fn hotkey_registration_failure_message(
    failures: &[HotkeyRegistrationFailure],
) -> String {
    let lines: Vec<String> = failures
        .iter()
        .map(|failure| {
            format!(
                "- {} ({}): {}",
                failure.slot.label(),
                failure.spec,
                failure.error.message()
            )
        })
        .collect();
    format!(
        "다음 단축키를 등록하지 못했습니다. 다른 프로그램이 이미 사용 중일 수 있습니다.\n나머지 단축키는 정상적으로 등록되었습니다.\n\n{}",
        lines.join("\n")
    )
}

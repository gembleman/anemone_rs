mod color_button;
mod ctrl_id;
mod engine_panel;
mod handlers;
mod handlers_dialogs;
mod handlers_input;
mod hotkeys;
mod init;
mod init_values;
mod layout;
mod local_engine_download;
mod local_engine_path;
mod model;
mod secret_format;
#[cfg_attr(not(server_private), path = "server_signup_stub.rs")]
mod server_signup;

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::Controls::*,
    UI::Input::KeyboardAndMouse::{EnableWindow, VK_RETURN},
    UI::WindowsAndMessaging::*,
};

use engine_panel::EngineGroup;

use super::TBM_GETPOS;
use super::host::{DialogHost, DialogResult, HostedDialog};
use super::models::SettingsDraft;
use crate::app::action::AppActionSender;
use crate::app::config_state::SettingsSession;
use crate::config::Config;
use crate::win32::to_wide;
type Result<T> = windows_core::Result<T>;

const TAB_APPEARANCE: usize = 0;
const TAB_DISPLAY: usize = 1;
const TAB_TRANSLATION: usize = 2;
const TAB_HOTKEYS: usize = 3;
const TAB_INFO: usize = 4;
const TAB_COUNT: usize = 5;
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct SettingsDialog {
    hwnd: HWND,
    draft: Rc<RefCell<SettingsDraft>>,
    session: SettingsSession,
    actions: Option<AppActionSender>,
    tab_controls: [Vec<HWND>; TAB_COUNT],
    current_tab: usize,
    applied_dpi: u32,
    scroll_pos: i32,
    scroll_max: i32,
    has_unapplied_changes: Cell<bool>,
    pub(super) engine_controls: [Vec<HWND>; EngineGroup::ServerEngine as usize + 1],
    server_signup_worker: RefCell<Option<server_signup::SignupWorker>>,
    server_signup_in_progress: Cell<bool>,
    server_usage_worker: RefCell<Option<engine_panel::ServerUsageWorker>>,
    server_usage_refresh_in_progress: Cell<bool>,
    local_engine_path_worker: RefCell<Option<local_engine_path::LocalEnginePathWorker>>,
    local_engine_path_validation_pending: Cell<bool>,
}

pub(crate) struct SettingsInit {
    session: SettingsSession,
    actions: Option<AppActionSender>,
}

impl HostedDialog for SettingsDialog {
    type Init = SettingsInit;
    const RESOURCE_ID: u16 = ctrl_id::DIALOG;

    fn create(hwnd: HWND, init: Self::Init) -> Result<Self> {
        let mut dialog = SettingsDialog {
            hwnd,
            draft: init.session.draft(),
            session: init.session,
            actions: init.actions,
            tab_controls: [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
            current_tab: TAB_APPEARANCE,
            applied_dpi: crate::dpi::dpi_for_window(hwnd),
            scroll_pos: 0,
            scroll_max: 0,
            has_unapplied_changes: Cell::new(false),
            engine_controls: std::array::from_fn(|_| Vec::new()),
            server_signup_worker: RefCell::new(None),
            server_signup_in_progress: Cell::new(false),
            server_usage_worker: RefCell::new(None),
            server_usage_refresh_in_progress: Cell::new(false),
            local_engine_path_worker: RefCell::new(None),
            local_engine_path_validation_pending: Cell::new(false),
        };
        dialog.initialize_controls()?;
        Ok(dialog)
    }

    fn handle_before_borrow(
        _hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<isize> {
        if msg != WM_CTLCOLORSTATIC {
            return None;
        }
        unsafe {
            let hdc = wparam as HDC;
            let _ = SetBkMode(hdc, TRANSPARENT as i32);
            let control_id = GetDlgCtrlID(lparam as HWND) as u16;
            if control_id == ctrl_id::LOCAL_ENGINE_WARNING_LABEL
                && super::helpers::get_window_text(lparam as HWND).starts_with('⚠')
            {
                SetTextColor(hdc, 0x00_00_00_CC);
            }
            Some(GetSysColorBrush(COLOR_WINDOW) as isize)
        }
    }

    unsafe fn pretranslate_message(hwnd: HWND, msg: &MSG) -> bool {
        if msg.message != WM_KEYDOWN
            || msg.wParam != VK_RETURN as usize
            || unsafe { GetParent(msg.hwnd) } != hwnd
        {
            return false;
        }

        let control_id = unsafe { GetDlgCtrlID(msg.hwnd) } as u16;
        if !handlers::commits_on_enter(control_id) {
            return false;
        }

        let command = usize::from(control_id) | ((EN_KILLFOCUS as usize) << 16);
        unsafe {
            let _ = SendMessageW(hwnd, WM_COMMAND, command, msg.hwnd as isize);
        }
        true
    }

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> DialogResult {
        if msg == crate::dialogs::glossary::WM_GLOSSARY_APPLIED {
            self.glossary_applied();
            return DialogResult::Handled(1);
        }
        if msg == crate::dialogs::glossary::WM_POSTPROCESS_APPLIED {
            self.postprocess_applied();
            return DialogResult::Handled(1);
        }
        if let Some(result) = self.handle_custom_message(msg, wparam, lparam) {
            return DialogResult::Handled(result);
        }
        match msg {
            WM_COMMAND if (wparam & 0xFFFF) as i32 == IDCANCEL => DialogResult::Close(1),
            WM_COMMAND => {
                let id = (wparam & 0xFFFF) as u16;
                let notify_code = ((wparam >> 16) & 0xFFFF) as u32;
                self.handle_command(id, notify_code);
                DialogResult::Handled(1)
            }
            WM_CLOSE => DialogResult::Close(1),
            _ => DialogResult::Unhandled,
        }
    }

    fn applied_dpi(&mut self) -> Option<&mut u32> {
        None
    }

    fn after_dpi_changed(&mut self, new_dpi: u32) {
        self.scroll_to(0);
        super::helpers::rescale_dialog_children_for_dpi(self.hwnd, self.applied_dpi, new_dpi);
        self.applied_dpi = new_dpi;
        self.adjust_dialog_size_for_tab(self.current_tab);
    }

    fn destroy(&mut self) {
        if let Some(worker) = self.server_signup_worker.borrow_mut().take() {
            worker.shutdown();
        }
        if let Some(worker) = self.server_usage_worker.borrow_mut().take() {
            worker.shutdown();
        }
        if let Some(worker) = self.local_engine_path_worker.borrow_mut().take() {
            worker.shutdown();
        }
        if let Some(actions) = &self.actions {
            actions.settings_dialog_closed(self.session.id());
        }
    }

    fn can_defer(msg: u32) -> bool {
        msg == WM_COMMAND
            || msg == hotkeys::WM_HOTKEY_LIST_FOCUS
            || msg == crate::dialogs::glossary::WM_GLOSSARY_APPLIED
            || msg == crate::dialogs::glossary::WM_POSTPROCESS_APPLIED
            || msg == server_signup::WM_SERVER_SIGNUP_RESULT
            || msg == engine_panel::WM_SERVER_USAGE_RESULT
            || msg == local_engine_path::WM_LOCAL_ENGINE_PATH_RESULT
    }
}

impl SettingsDialog {
    pub(crate) fn show(
        parent: HWND,
        session: SettingsSession,
        actions: Option<AppActionSender>,
    ) -> Result<HWND> {
        DialogHost::<Self>::show(parent, SettingsInit { session, actions })
    }

    pub(crate) fn current_hwnd() -> Option<HWND> {
        DialogHost::<Self>::current_hwnd()
    }

    pub(crate) fn refresh_external(dialog_hwnd: HWND, config: &Config) {
        for (id, checked) in init_values::checkbox_states(config) {
            unsafe {
                let _ = CheckDlgButton(
                    dialog_hwnd,
                    i32::from(id),
                    if checked { BST_CHECKED } else { BST_UNCHECKED },
                );
            }
        }
        handlers_input::sync_numeric_controls(dialog_hwnd, config);
    }

    pub(crate) fn update_status_text(text: &str) {
        let Some(hwnd) = Self::current_hwnd() else {
            return;
        };
        unsafe {
            let control = GetDlgItem(hwnd, ctrl_id::UPDATE_STATUS as i32);
            if !control.is_null() {
                let wide = to_wide(text);
                let _ = SetWindowTextW(control, wide.as_ptr());
            }
        }
    }

    pub(crate) fn set_update_button(applies_update: bool, enabled: bool) {
        let Some(hwnd) = Self::current_hwnd() else {
            return;
        };
        let label = if applies_update {
            "지금 업데이트"
        } else {
            "업데이트 확인"
        };
        unsafe {
            let control = GetDlgItem(hwnd, ctrl_id::UPDATE_CHECK_BTN as i32);
            if !control.is_null() {
                let wide = to_wide(label);
                let _ = SetWindowTextW(control, wide.as_ptr());
                let _ = EnableWindow(control, i32::from(enabled));
            }
        }
    }

    fn handle_custom_message(
        &mut self,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        match msg {
            hotkeys::WM_HOTKEY_CAPTURED => {
                self.handle_hotkey_capture(wparam, lparam as u32);
                Some(0)
            }
            hotkeys::WM_HOTKEY_LIST_FOCUS => {
                self.handle_hotkey_list_focus(wparam != 0);
                Some(0)
            }
            server_signup::WM_SERVER_SIGNUP_RESULT => {
                self.handle_server_signup_result();
                Some(0)
            }
            engine_panel::WM_SERVER_USAGE_RESULT => {
                self.handle_server_usage_result();
                Some(0)
            }
            local_engine_path::WM_LOCAL_ENGINE_PATH_RESULT => {
                self.handle_local_engine_path_result();
                Some(0)
            }
            WM_TIMER if wparam == local_engine_download::DOWNLOAD_TIMER => {
                self.refresh_local_engine_download();
                Some(0)
            }
            WM_GETMINMAXINFO => {
                unsafe {
                    let mm = &mut *(lparam as *mut MINMAXINFO);
                    let (min_width, min_height) = super::helpers::design_to_window_size(
                        self.hwnd,
                        Self::WIDTH,
                        Self::MIN_HEIGHT,
                    );
                    crate::window::set_min_track_size(mm, min_width, min_height);
                }
                Some(1)
            }
            WM_SIZE => {
                if wparam != SIZE_MINIMIZED as usize {
                    self.layout_for_current_size();
                }
                None
            }
            WM_DRAWITEM => {
                unsafe {
                    let dis = &*(lparam as *const DRAWITEMSTRUCT);
                    if dis.CtlType == ODT_BUTTON {
                        self.draw_color_button(dis);
                        return Some(1);
                    }
                }
                None
            }
            WM_VSCROLL => {
                self.handle_vertical_scroll(wparam);
                Some(0)
            }
            WM_MOUSEWHEEL => {
                if self.scroll_max > 0 {
                    let delta = ((wparam >> 16) & 0xffff) as u16 as i16 as i32;
                    let lines = delta / WHEEL_DELTA as i32;
                    let step = crate::dpi::scale(72, crate::dpi::dpi_for_window(self.hwnd));
                    self.scroll_to(self.scroll_pos - lines * step);
                    Some(0)
                } else {
                    None
                }
            }
            WM_HSCROLL => {
                unsafe {
                    let code = (wparam & 0xFFFF) as u32;
                    let trackbar_hwnd = lparam as HWND;

                    let id = GetDlgCtrlID(trackbar_hwnd) as u16;
                    let value = match super::trackbar_thumb_position(code, wparam) {
                        Some(value) => value,
                        None => match code {
                            TB_LINEUP | TB_LINEDOWN | TB_PAGEUP | TB_PAGEDOWN | TB_TOP
                            | TB_BOTTOM | TB_ENDTRACK => {
                                SendMessageW(trackbar_hwnd, TBM_GETPOS, 0, 0) as i32
                            }
                            _ => return Some(0),
                        },
                    };

                    self.handle_trackbar(id, value);
                }
                Some(0)
            }
            WM_NOTIFY => {
                unsafe {
                    let nmhdr = &*(lparam as *const NMHDR);
                    if nmhdr.code == TCN_SELCHANGE && {
                        let tab_hwnd = GetDlgItem(self.hwnd, ctrl_id::TAB_CONTROL as i32);
                        !tab_hwnd.is_null()
                    } {
                        let tab_hwnd = GetDlgItem(self.hwnd, ctrl_id::TAB_CONTROL as i32);
                        let sel = SendMessageW(tab_hwnd, TCM_GETCURSEL, 0, 0) as usize;
                        self.switch_tab(sel);
                    }
                }
                Some(0)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
pub(crate) fn with_settings_instance<R>(f: impl FnOnce(&mut SettingsDialog) -> R) -> R {
    let Some(result) = DialogHost::<SettingsDialog>::with_state_mut(f) else {
        panic!("settings instance is not open");
    };
    result
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/settings/mod.rs"]
mod tests;

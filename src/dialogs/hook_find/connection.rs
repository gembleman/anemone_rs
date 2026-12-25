use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetDlgItem, LB_RESETCONTENT, LB_SETCURSEL, SendMessageW, SetWindowTextW,
};

use crate::hook::process_list;
use crate::hook::{Arch, HookRequest};

use super::session::{Connection, with_session};
use super::view::{add_list_string, list_selection};
use super::{
    CONNECTING_TEXT, DETACHING_TEXT, DISCONNECTED_TEXT, HookFindDialog, UPDATING_FILES_TEXT,
    ctrl_id, set_enabled,
};
use crate::dialogs::helpers::show_error_message;

impl HookFindDialog {
    pub(super) fn refresh_targets(&mut self) {
        self.targets = process_list::visible_windows();
        unsafe {
            let _ = SendMessageW(self.targets_list, LB_RESETCONTENT, 0, 0);
        }
        for entry in &self.targets {
            let arch = entry.arch.map_or("?", Arch::label);
            let name = if entry.name.is_empty() {
                "?"
            } else {
                entry.name.as_str()
            };
            add_list_string(
                self.targets_list,
                &format!("{} — {} ({arch})", entry.title, name),
            );
        }
        unsafe {
            set_enabled(self.connect_btn, !self.targets.is_empty());
            if !self.targets.is_empty() {
                let _ = SendMessageW(self.targets_list, LB_SETCURSEL, 0, 0);
            }
        }
    }

    pub(super) fn connect_selected(&mut self) {
        let Some(entry) = list_selection(self.targets_list)
            .and_then(|index| self.targets.get(index))
            .cloned()
        else {
            return;
        };
        tracing::info!(pid = entry.pid, title = %entry.title, "후킹 연결 요청");
        if self
            .hook
            .request(HookRequest::Attach {
                pid: entry.pid,
                process_name: entry.name,
            })
            .is_err()
        {
            show_error_message(
                self.hwnd,
                "후킹 연결 실패",
                "후킹 워커가 이미 종료되었습니다.",
            );
            return;
        }
        with_session(|session| session.connection = Connection::Connecting);
        self.sync_connection_ui();
    }

    pub(super) fn detach(&mut self) {
        if self.hook.request(HookRequest::Detach).is_err() {
            show_error_message(
                self.hwnd,
                "후킹 중지 실패",
                "후킹 워커가 이미 종료되었습니다.",
            );
            return;
        }
        with_session(|session| session.connection = Connection::Detaching);
        self.sync_connection_ui();
    }

    pub(super) fn sync_connection_ui(&mut self) {
        let connection = with_session(|session| session.connection.clone());
        let (text, pending) = match &connection {
            Connection::Disconnected => (DISCONNECTED_TEXT, false),
            Connection::Connected(label) => (label.as_str(), false),
            Connection::Connecting => (CONNECTING_TEXT, true),
            Connection::UpdatingFiles => (UPDATING_FILES_TEXT, true),
            Connection::Detaching => (DETACHING_TEXT, true),
        };
        unsafe {
            let text = crate::win32::to_wide(text);
            let _ = SetWindowTextW(self.status, text.as_ptr());
            set_enabled(self.targets_list, !pending);
            set_enabled(self.refresh_btn, !pending);
            set_enabled(self.connect_btn, !pending && !self.targets.is_empty());
        }
        self.set_management_enabled(matches!(connection, Connection::Connected(_)));
        if connection == Connection::UpdatingFiles {
            set_enabled(self.detach_btn, true);
        }
    }

    pub(super) fn set_management_enabled(&mut self, enabled: bool) {
        const CONTROLS: [u16; 11] = [
            ctrl_id::GROUP_MANUAL,
            ctrl_id::MANUAL_CODE,
            ctrl_id::BTN_MANUAL_INSTALL,
            ctrl_id::GROUP_STREAMS,
            ctrl_id::STREAMS,
            ctrl_id::PREVIEW,
            ctrl_id::GROUP_SEARCH,
            ctrl_id::SEARCH_TEXT,
            ctrl_id::BTN_TEXT_SEARCH,
            ctrl_id::BTN_AUTO_SEARCH,
            ctrl_id::CANDIDATES,
        ];
        unsafe {
            for id in CONTROLS {
                let control = GetDlgItem(self.hwnd, id as i32);
                if !control.is_null() {
                    set_enabled(control, enabled);
                }
            }
            set_enabled(self.detach_btn, enabled);
            set_enabled(
                self.stream_select_btn,
                enabled && list_selection(self.streams_list).is_some(),
            );
            set_enabled(
                self.candidate_install_btn,
                super::search::candidate_install_available(
                    enabled,
                    list_selection(self.candidates_list),
                ),
            );
        }
    }
}

use windows_sys::Win32::UI::WindowsAndMessaging::{LB_GETCOUNT, LB_RESETCONTENT, SendMessageW};

use crate::hook::HookRequest;

use super::install::{HookInstallError, queue_hook_replacement};
use super::session::with_session;
use super::view::{add_list_string, candidate_label, list_selection, read_control_text};
use super::{HookFindDialog, ctrl_id, set_enabled};
use crate::dialogs::helpers::show_error_message;

pub(super) fn candidate_install_available(connected: bool, selection: Option<usize>) -> bool {
    connected && selection.is_some()
}

pub(super) fn search_text_error(text: &str) -> Option<String> {
    let limit = lunahook_rs::protocol::PATTERN_SIZE - 1;
    (text.encode_utf16().count() > limit)
        .then(|| format!("검색 문장이 너무 깁니다. {limit}자 이하로 입력해 주세요."))
}

impl HookFindDialog {
    pub(super) fn install_manual_hook(&mut self) {
        let code = read_control_text(self.hwnd, ctrl_id::MANUAL_CODE);
        let code = code.trim().to_string();
        let wide: Vec<u16> = code.encode_utf16().collect();
        let Some(mut hook_param) = lunahook_rs::hookcode::parse(&wide) else {
            show_error_message(
                self.hwnd,
                "후크 코드 오류",
                "LunaHook 형식의 올바른 후크 코드를 입력해 주세요.",
            );
            return;
        };
        hook_param.name[..6].copy_from_slice(b"UserUI");
        let previous = with_session(|session| session.installed_manual);
        let address = hook_param.address;
        match queue_hook_replacement(Box::new(hook_param), previous, |request| {
            self.hook.request(request).map_err(|_| ())
        }) {
            Ok(address) => {
                with_session(|session| session.installed_manual = Some(address));
            }
            Err(HookInstallError::InstallRequest) => show_error_message(
                self.hwnd,
                "후크 설치 실패",
                "후킹 워커가 이미 종료되었습니다.",
            ),
            Err(HookInstallError::RemoveRequest) => {
                with_session(|session| session.installed_manual = Some(address));
                show_error_message(
                    self.hwnd,
                    "기존 후크 정리 실패",
                    "새 수동 후크 설치 요청은 전달됐지만 기존 후크 제거 요청을 보내지 못했습니다.",
                );
            }
        }
    }

    pub(super) fn show_new_candidates(&mut self) {
        let shown =
            unsafe { SendMessageW(self.candidates_list, LB_GETCOUNT, 0, 0) }.max(0) as usize;
        with_session(|session| {
            for found in session.candidates.iter().skip(shown) {
                add_list_string(self.candidates_list, &candidate_label(found));
            }
        });
        self.sync_candidate_install_enabled();
    }

    pub(super) fn clear_candidates(&mut self) {
        unsafe {
            let _ = SendMessageW(self.candidates_list, LB_RESETCONTENT, 0, 0);
            set_enabled(self.candidate_install_btn, false);
        }
    }

    pub(super) fn sync_candidate_install_enabled(&self) {
        set_enabled(
            self.candidate_install_btn,
            candidate_install_available(
                with_session(|session| session.is_connected()),
                list_selection(self.candidates_list),
            ),
        );
    }

    pub(super) fn start_text_search(&mut self) {
        let text = read_control_text(self.hwnd, ctrl_id::SEARCH_TEXT);
        if text.trim().is_empty() {
            self.start_auto_search();
            return;
        }
        if let Some(message) = search_text_error(&text) {
            show_error_message(self.hwnd, "후크 검색 실패", &message);
            return;
        }
        let Some(generation) = self.next_search_generation() else {
            return;
        };
        self.clear_candidates();
        self.send_search(
            crate::hook::pipe_client::build_text_search_param(&text),
            generation,
        );
    }

    pub(super) fn start_auto_search(&mut self) {
        let Some(generation) = self.next_search_generation() else {
            return;
        };
        self.clear_candidates();
        self.send_search(
            crate::hook::pipe_client::build_general_search_param(),
            generation,
        );
    }

    fn next_search_generation(&mut self) -> Option<u64> {
        let generation = with_session(|session| session.begin_search(std::time::Instant::now()));
        if generation.is_none() {
            tracing::debug!("후크 검색이 진행 중이어서 중복 검색을 무시합니다");
        }
        generation
    }

    fn send_search(&self, search: lunahook_rs::protocol::SearchParam, generation: u64) {
        if self
            .hook
            .request(HookRequest::FindHook {
                search: Box::new(search),
                generation,
            })
            .is_err()
        {
            show_error_message(
                self.hwnd,
                "후크 검색 실패",
                "후킹 워커가 이미 종료되었습니다.",
            );
        }
    }

    pub(super) fn install_candidate(&mut self) {
        let Some(found) = list_selection(self.candidates_list)
            .and_then(|index| with_session(|session| session.candidates.get(index).cloned()))
        else {
            return;
        };

        let mut hook_param = found.hook_param;
        hook_param.name[..6].copy_from_slice(b"UserUI");

        let previous = with_session(|session| session.installed_candidate);
        match queue_hook_replacement(Box::new(hook_param), previous, |request| {
            self.hook.request(request).map_err(|_| ())
        }) {
            Ok(address) => {
                with_session(|session| session.installed_candidate = Some(address));
            }
            Err(HookInstallError::InstallRequest) => show_error_message(
                self.hwnd,
                "후크 설치 실패",
                "후킹 워커가 이미 종료되었습니다. 기존 후크는 유지됩니다.",
            ),
            Err(HookInstallError::RemoveRequest) => {
                with_session(|session| session.installed_candidate = Some(found.hook_address));
                show_error_message(
                    self.hwnd,
                    "기존 후크 정리 실패",
                    "새 후보 후크 설치 요청은 전달됐지만 기존 후크 제거 요청을 보내지 못했습니다.",
                );
            }
        }
    }
}

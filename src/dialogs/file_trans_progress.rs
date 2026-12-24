use std::cell::Cell;

use windows_core::{Error, HRESULT};
use windows_sys::Win32::{
    Foundation::*, UI::Controls::*, UI::Input::KeyboardAndMouse::EnableWindow,
    UI::WindowsAndMessaging::*,
};

use super::helpers::{get_dialog_control, set_window_text};
use super::host::{DialogHost, DialogResult, HostedDialog, ReopenPolicy};
use crate::file_trans::{FileTranslationProgress, FileTranslationTask};
type Result<T> = windows_core::Result<T>;

mod ctrl_id {
    pub const DIALOG: u16 = 103;
    pub const NAME_TEXT: u16 = 5001;
    pub const PROGRESS_BAR: u16 = 5002;
    pub const PROGRESS_TEXT: u16 = 5003;
    pub const INDEX_TEXT: u16 = 5004;
    pub const TOTAL_TEXT: u16 = 5005;
    pub const BTN_CANCEL: u16 = 5010;
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ProgressState {
    total_files: i32,
    current_file_index: i32,
    total_lines: i32,
    current_line: i32,
    list_size: i32,
    terminal: bool,
}

const PROGRESS_POLL_TIMER: usize = 1;
const WM_PROGRESS_FINISH: u32 = WM_APP + 30;

impl ProgressState {
    fn apply(&mut self, event: &FileTranslationProgress) {
        if self.terminal {
            return;
        }
        match event {
            FileTranslationProgress::TotalFiles(value) => self.total_files = *value,
            FileTranslationProgress::TotalLines(value) => self.total_lines = *value,
            FileTranslationProgress::FileIndex(value) => self.current_file_index = *value,
            FileTranslationProgress::FileLines(value) => self.list_size = *value,
            FileTranslationProgress::FileProgress(_) => {}
            FileTranslationProgress::TotalProgress(value) => self.current_line = *value,
            FileTranslationProgress::Finished(_) => {
                self.terminal = true;
            }
            FileTranslationProgress::FileName(_) => {}
        }
    }
}

thread_local! {
    static CLOSE_NOTICE: Cell<Option<(HWND, u32)>> = const { Cell::new(None) };
}

pub struct FileTransProgressDialog {
    hwnd: HWND,
    task: FileTranslationTask,
    applied_dpi: u32,
    name_text: HWND,
    progress_bar: HWND,
    progress_text: HWND,
    index_text: HWND,
    total_text: HWND,
    cancel_btn: HWND,
    state: ProgressState,
}

pub(crate) struct ProgressInit {
    task: FileTranslationTask,
}

impl HostedDialog for FileTransProgressDialog {
    type Init = ProgressInit;
    const RESOURCE_ID: u16 = ctrl_id::DIALOG;
    const DISABLE_PARENT: bool = true;
    const REOPEN: ReopenPolicy = ReopenPolicy::Reject("파일 번역 진행률 창이 이미 열려 있습니다");

    fn create(hwnd: HWND, init: Self::Init) -> Result<Self> {
        let mut dialog = Self::new(hwnd, init.task);
        if let Err(error) = dialog.initialize_controls() {
            dialog.clear_taskbar_progress();
            return Err(error);
        }
        Ok(dialog)
    }

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, _lparam: LPARAM) -> DialogResult {
        match msg {
            WM_TIMER if wparam == PROGRESS_POLL_TIMER => {
                self.drain_progress_events();
                DialogResult::Handled(1)
            }
            WM_COMMAND => {
                let id = (wparam & 0xFFFF) as u16;
                if id == ctrl_id::BTN_CANCEL || id == IDCANCEL as u16 {
                    self.handle_cancel();
                }
                DialogResult::Handled(1)
            }
            WM_CLOSE => {
                self.handle_cancel();
                DialogResult::Handled(1)
            }
            WM_PROGRESS_FINISH => DialogResult::Close(1),
            _ => DialogResult::Unhandled,
        }
    }

    fn applied_dpi(&mut self) -> Option<&mut u32> {
        Some(&mut self.applied_dpi)
    }

    fn destroy(&mut self) {
        if let Some((owner, message)) = CLOSE_NOTICE.take()
            && unsafe { PostMessageW(owner, message, 0, 0) } == 0
        {
            tracing::warn!("파일 번역 종료 알림을 게시하지 못했습니다");
        }
        self.clear_taskbar_progress();
        unsafe {
            let _ = KillTimer(self.hwnd, PROGRESS_POLL_TIMER);
        }
    }

    fn can_defer(msg: u32) -> bool {
        msg == WM_COMMAND
    }
}

impl FileTransProgressDialog {
    fn new(hwnd: HWND, task: FileTranslationTask) -> Self {
        Self {
            hwnd,
            task,
            applied_dpi: crate::dpi::dpi_for_window(hwnd),
            name_text: std::ptr::null_mut(),
            progress_bar: std::ptr::null_mut(),
            progress_text: std::ptr::null_mut(),
            index_text: std::ptr::null_mut(),
            total_text: std::ptr::null_mut(),
            cancel_btn: std::ptr::null_mut(),
            state: ProgressState::default(),
        }
    }

    pub(crate) fn show(parent: HWND, task: FileTranslationTask) -> Result<HWND> {
        DialogHost::<Self>::show(parent, ProgressInit { task })
    }

    pub(crate) fn is_running() -> bool {
        DialogHost::<Self>::current_hwnd().is_some()
    }

    pub(crate) fn notify_when_closed(hwnd: HWND, message: u32) {
        CLOSE_NOTICE.set(Some((hwnd, message)));
    }

    pub(crate) fn activate_existing() -> bool {
        let Some(hwnd) = DialogHost::<Self>::current_hwnd() else {
            return false;
        };
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        true
    }

    fn initialize_controls(&mut self) -> Result<()> {
        let get_control = |id| get_dialog_control(self.hwnd, id, "파일 번역 진행률");

        self.name_text = get_control(ctrl_id::NAME_TEXT)?;
        self.progress_bar = get_control(ctrl_id::PROGRESS_BAR)?;
        self.progress_text = get_control(ctrl_id::PROGRESS_TEXT)?;
        self.index_text = get_control(ctrl_id::INDEX_TEXT)?;
        self.total_text = get_control(ctrl_id::TOTAL_TEXT)?;
        self.cancel_btn = get_control(ctrl_id::BTN_CANCEL)?;
        let timer = unsafe { SetTimer(self.hwnd, PROGRESS_POLL_TIMER, 50, None) };
        if timer == 0 {
            return Err(Error::new(
                HRESULT(0x80004005u32 as i32),
                "파일 번역 진행률 timer를 만들 수 없습니다",
            ));
        }
        Ok(())
    }

    fn clear_taskbar_progress(&self) {}

    fn drain_progress_events(&mut self) {
        const EVENT_BUDGET: usize = 128;
        let events = self.task.drain_events_budgeted(EVENT_BUDGET);
        for event in events {
            self.handle_progress_event(event);
        }
    }

    fn handle_progress_event(&mut self, event: FileTranslationProgress) {
        self.state.apply(&event);
        unsafe {
            match event {
                FileTranslationProgress::TotalLines(_) => {
                    let text = format!("전체: 0/{}", self.state.total_lines);
                    let _ = set_window_text(self.total_text, &text);
                }
                FileTranslationProgress::TotalFiles(_) => {
                    let text = format!("파일: 0/{}", self.state.total_files);
                    let _ = set_window_text(self.index_text, &text);
                }
                FileTranslationProgress::FileIndex(_) => {
                    let text = format!(
                        "파일: {}/{}",
                        self.state.current_file_index, self.state.total_files
                    );
                    let _ = set_window_text(self.index_text, &text);
                }
                FileTranslationProgress::FileName(filename) => {
                    let text = format!(
                        "{} ({}/{})",
                        filename, self.state.current_file_index, self.state.total_files
                    );
                    let _ = set_window_text(self.name_text, &text);
                    let _ = SendMessageW(self.progress_bar, PBM_SETPOS, 0, 0);
                }
                FileTranslationProgress::FileLines(_) => {
                    let _ = SendMessageW(
                        self.progress_bar,
                        PBM_SETRANGE32,
                        0,
                        self.state.list_size as isize,
                    );
                    let _ = SendMessageW(self.progress_bar, PBM_SETSTEP, 1, 0);
                    let text = format!("0/{}", self.state.list_size);
                    let _ = set_window_text(self.progress_text, &text);
                }
                FileTranslationProgress::FileProgress(current) => {
                    let _ = SendMessageW(self.progress_bar, PBM_SETPOS, current as usize, 0);
                    let text = format!("{}/{}", current, self.state.list_size);
                    let _ = set_window_text(self.progress_text, &text);
                }
                FileTranslationProgress::TotalProgress(_) => {
                    let text = format!(
                        "전체: {}/{}",
                        self.state.current_line, self.state.total_lines
                    );
                    let _ = set_window_text(self.total_text, &text);
                }
                FileTranslationProgress::Finished(Ok(_)) => {
                    let _ = set_window_text(self.name_text, "완료!");
                    let _ = set_window_text(self.progress_text, "번역 완료");
                    let _ = EnableWindow(self.cancel_btn, 0);

                    let _ = MessageBoxW(
                        self.hwnd,
                        crate::win32::to_wide("번역을 완료했습니다.").as_ptr(),
                        crate::win32::to_wide("알림").as_ptr(),
                        MB_ICONINFORMATION,
                    );

                    let _ = PostMessageW(self.hwnd, WM_PROGRESS_FINISH, 0, 0);
                }
                FileTranslationProgress::Finished(Err(
                    crate::file_trans::FileTranslationError::Cancelled,
                )) => {
                    let _ = set_window_text(self.name_text, "취소됨");
                    let _ = set_window_text(self.progress_text, "번역을 취소했습니다");
                    let _ = EnableWindow(self.cancel_btn, 0);
                    self.clear_taskbar_progress();
                    let _ = PostMessageW(self.hwnd, WM_PROGRESS_FINISH, 0, 0);
                }
                FileTranslationProgress::Finished(Err(error_msg)) => {
                    let _ = set_window_text(self.name_text, "오류 발생");
                    let _ = EnableWindow(self.cancel_btn, 0);

                    let message = crate::win32::to_wide(&error_msg.to_string());
                    let _ = MessageBoxW(
                        self.hwnd,
                        message.as_ptr(),
                        crate::win32::to_wide("오류").as_ptr(),
                        MB_ICONERROR,
                    );

                    self.clear_taskbar_progress();
                    let _ = PostMessageW(self.hwnd, WM_PROGRESS_FINISH, 0, 0);
                }
            }
        }
    }

    fn handle_cancel(&mut self) {
        self.task.cancel();
        unsafe {
            let _ = EnableWindow(self.cancel_btn, 0);
            let _ = set_window_text(self.progress_text, "취소 중...");
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/dialogs/file_trans_progress.rs"]
mod tests;

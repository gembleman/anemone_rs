use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::{
    Win32::{
        Foundation::*,
        System::Com::{CLSCTX_ALL, CoCreateInstance},
        UI::Controls::*,
        UI::Input::KeyboardAndMouse::EnableWindow,
        UI::Shell::{
            ITaskbarList3, TBPF_ERROR, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList,
        },
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

use super::helpers::{Dialog, DialogControls};
use crate::constants::{
    WM_PROGRESS_COMPLETE, WM_PROGRESS_CURRENT, WM_PROGRESS_ERROR, WM_PROGRESS_INDEX,
    WM_PROGRESS_LIST_SIZE, WM_PROGRESS_NAME, WM_PROGRESS_TOTAL_COUNT, WM_PROGRESS_TOTAL_SIZE,
    WM_PROGRESS_UPDATE,
};
use crate::define_dialog_instance;
use crate::util::to_wide;

mod ctrl_id {
    pub const NAME_TEXT: u16 = 5001;
    pub const PROGRESS_BAR: u16 = 5002;
    pub const PROGRESS_TEXT: u16 = 5003;
    pub const INDEX_TEXT: u16 = 5004;
    pub const TOTAL_TEXT: u16 = 5005;
    pub const BTN_CANCEL: u16 = 5010;
}

const PROGRESS_WIDTH: i32 = 450;
const PROGRESS_HEIGHT: i32 = 220;

struct ProgressState {
    total_files: i32,
    current_file_index: i32,
    total_lines: i32,
    current_line: i32,
    list_size: i32,
}

pub struct FileTransProgressDialog {
    hwnd: HWND,
    parent_hwnd: HWND,
    cancel_token: Arc<AtomicBool>,
    name_text: HWND,
    progress_bar: HWND,
    progress_text: HWND,
    index_text: HWND,
    total_text: HWND,
    cancel_btn: HWND,
    state: ProgressState,
    taskbar: Option<ITaskbarList3>,
}

impl DialogControls for FileTransProgressDialog {
    fn dialog_hwnd(&self) -> HWND {
        self.hwnd
    }
}

define_dialog_instance!(PROGRESS_INSTANCE: FileTransProgressDialog);

impl Dialog for FileTransProgressDialog {
    type Params = Arc<AtomicBool>;

    const CLASS_NAME: PCWSTR = w!("AnemoneFileTransProgressClass");
    const TITLE: PCWSTR = w!("파일 번역 진행 중");
    const WIDTH: i32 = PROGRESS_WIDTH;
    const HEIGHT: i32 = PROGRESS_HEIGHT;
    const EXTRA_STYLE: WINDOW_STYLE = WINDOW_STYLE(0);

    fn instance_slot() -> &'static std::thread::LocalKey<
        std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<Self>>>>,
    > {
        &PROGRESS_INSTANCE
    }

    fn use_parent_centered() -> bool {
        true
    }

    fn init(hwnd: HWND, parent: HWND, cancel_token: Self::Params) -> Self {
        let taskbar: Option<ITaskbarList3> = unsafe {
            match CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_ALL) {
                Ok(t) => match t.HrInit() {
                    Ok(()) => {
                        let _ = t.SetProgressState(parent, TBPF_NORMAL);
                        Some(t)
                    }
                    Err(e) => {
                        tracing::warn!("ITaskbarList3::HrInit failed: {e}");
                        None
                    }
                },
                Err(e) => {
                    tracing::warn!("CoCreateInstance(TaskbarList) failed: {e}");
                    None
                }
            }
        };

        FileTransProgressDialog {
            hwnd,
            parent_hwnd: parent,
            cancel_token,
            name_text: HWND::default(),
            progress_bar: HWND::default(),
            progress_text: HWND::default(),
            index_text: HWND::default(),
            total_text: HWND::default(),
            cancel_btn: HWND::default(),
            state: ProgressState {
                total_files: 0,
                current_file_index: 0,
                total_lines: 0,
                current_line: 0,
                list_size: 0,
            },
            taskbar,
        }
    }

    fn create_controls(&mut self) -> Result<()> {
        unsafe {
            self.create_group_box(10, 5, 425, 50, "현재 파일")?;
            self.name_text =
                self.create_label_with_id(20, 25, 405, 20, ctrl_id::NAME_TEXT, "대기 중...")?;

            self.create_group_box(10, 60, 425, 85, "진행률")?;

            self.progress_bar = self.create_progress_bar(20, 80, 405, 20, ctrl_id::PROGRESS_BAR)?;

            self.progress_text =
                self.create_label_with_id(20, 105, 200, 20, ctrl_id::PROGRESS_TEXT, "0/0")?;
            self.index_text =
                self.create_label_with_id(230, 105, 90, 20, ctrl_id::INDEX_TEXT, "파일: 0/0")?;
            self.total_text =
                self.create_label_with_id(330, 105, 95, 20, ctrl_id::TOTAL_TEXT, "전체: 0/0")?;

            self.cancel_btn = self.create_button(175, 150, 100, 30, ctrl_id::BTN_CANCEL, "취소")?;

            Ok(())
        }
    }

    fn handle_command(&mut self, cmd: u16, _notify_code: u32) {
        if cmd == ctrl_id::BTN_CANCEL {
            self.handle_cancel();
        }
    }

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if (WM_PROGRESS_TOTAL_SIZE..=WM_PROGRESS_ERROR).contains(&msg) {
            self.handle_progress_message(msg, wparam, lparam);
            return Some(LRESULT(0));
        }

        match msg {
            WM_CLOSE => Some(LRESULT(0)),
            WM_DESTROY => {
                if let Some(ref tb) = self.taskbar {
                    unsafe {
                        let _ = tb.SetProgressState(self.parent_hwnd, TBPF_NOPROGRESS);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn on_orphan_message(msg: u32, _w: WPARAM, lparam: LPARAM) {
        if (msg == WM_PROGRESS_NAME || msg == WM_PROGRESS_ERROR) && lparam.0 != 0 {
            unsafe {
                let _ = Box::from_raw(lparam.0 as *mut Vec<u16>);
            }
        }
    }
}

impl FileTransProgressDialog {
    unsafe fn create_progress_bar(&self, x: i32, y: i32, w: i32, h: i32, id: u16) -> Result<HWND> {
        unsafe {
            use windows::Win32::System::LibraryLoader::GetModuleHandleW;

            let hinst = GetModuleHandleW(None)?;
            let dpi = crate::dpi::dpi_for_window(self.hwnd);
            let s = |v: i32| crate::dpi::scale(v, dpi);

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("msctls_progress32"),
                w!(""),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                s(x),
                s(y),
                s(w),
                s(h),
                Some(self.hwnd),
                Some(HMENU(id as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;

            Ok(hwnd)
        }
    }

    unsafe fn set_text(hwnd: HWND, text: &str) {
        unsafe {
            let wide = to_wide(text);
            let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
        }
    }

    fn handle_progress_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) {
        unsafe {
            match msg {
                WM_PROGRESS_TOTAL_SIZE => {
                    self.state.total_lines = lparam.0 as i32;
                    let text = format!("전체: 0/{}", self.state.total_lines);
                    Self::set_text(self.total_text, &text);
                }
                WM_PROGRESS_TOTAL_COUNT => {
                    self.state.total_files = lparam.0 as i32;
                    let text = format!("파일: 0/{}", self.state.total_files);
                    Self::set_text(self.index_text, &text);
                }
                WM_PROGRESS_INDEX => {
                    self.state.current_file_index = lparam.0 as i32;
                    let text = format!(
                        "파일: {}/{}",
                        self.state.current_file_index, self.state.total_files
                    );
                    Self::set_text(self.index_text, &text);
                }
                WM_PROGRESS_NAME => {
                    if lparam.0 != 0 {
                        let boxed: Box<Vec<u16>> = Box::from_raw(lparam.0 as *mut Vec<u16>);
                        let end = boxed.iter().position(|&c| c == 0).unwrap_or(boxed.len());
                        let filename = String::from_utf16_lossy(&boxed[..end]);
                        let text = format!(
                            "{} ({}/{})",
                            filename, self.state.current_file_index, self.state.total_files
                        );
                        Self::set_text(self.name_text, &text);
                    }
                    let _ = SendMessageW(
                        self.progress_bar,
                        PBM_SETPOS,
                        Some(WPARAM(0)),
                        Some(LPARAM(0)),
                    );
                }
                WM_PROGRESS_LIST_SIZE => {
                    self.state.list_size = lparam.0 as i32;
                    let _ = SendMessageW(
                        self.progress_bar,
                        PBM_SETRANGE32,
                        Some(WPARAM(0)),
                        Some(LPARAM(self.state.list_size as isize)),
                    );
                    let _ = SendMessageW(
                        self.progress_bar,
                        PBM_SETSTEP,
                        Some(WPARAM(1)),
                        Some(LPARAM(0)),
                    );
                }
                WM_PROGRESS_UPDATE => {
                    let current = wparam.0 as i32;
                    let _ = SendMessageW(
                        self.progress_bar,
                        PBM_SETPOS,
                        Some(WPARAM(current as usize)),
                        Some(LPARAM(0)),
                    );
                    let text = format!("{}/{}", current, self.state.list_size);
                    Self::set_text(self.progress_text, &text);
                }
                WM_PROGRESS_CURRENT => {
                    self.state.current_line = lparam.0 as i32;
                    let text = format!(
                        "전체: {}/{}",
                        self.state.current_line, self.state.total_lines
                    );
                    Self::set_text(self.total_text, &text);

                    if let Some(ref tb) = self.taskbar
                        && self.state.total_lines > 0
                    {
                        let _ = tb.SetProgressValue(
                            self.parent_hwnd,
                            self.state.current_line.max(0) as u64,
                            self.state.total_lines as u64,
                        );
                    }
                }
                WM_PROGRESS_COMPLETE => {
                    Self::set_text(self.name_text, "완료!");
                    Self::set_text(self.progress_text, "번역 완료");
                    let _ = EnableWindow(self.cancel_btn, false);

                    if let Some(ref tb) = self.taskbar {
                        let _ = tb.SetProgressState(self.parent_hwnd, TBPF_NOPROGRESS);
                    }

                    let _ = MessageBoxW(
                        Some(self.hwnd),
                        w!("번역을 완료했습니다."),
                        w!("알림"),
                        MB_ICONINFORMATION,
                    );

                    let _ = DestroyWindow(self.hwnd);
                }
                WM_PROGRESS_ERROR => {
                    let error_msg = if lparam.0 != 0 {
                        let boxed: Box<Vec<u16>> = Box::from_raw(lparam.0 as *mut Vec<u16>);
                        let end = boxed.iter().position(|&c| c == 0).unwrap_or(boxed.len());
                        String::from_utf16_lossy(&boxed[..end])
                    } else {
                        "알 수 없는 오류가 발생했습니다.".to_string()
                    };

                    Self::set_text(self.name_text, "오류 발생");
                    let _ = EnableWindow(self.cancel_btn, false);

                    if let Some(ref tb) = self.taskbar {
                        let _ = tb.SetProgressState(self.parent_hwnd, TBPF_ERROR);
                    }

                    let msg_wide = to_wide(&error_msg);
                    let _ = MessageBoxW(
                        Some(self.hwnd),
                        PCWSTR(msg_wide.as_ptr()),
                        w!("오류"),
                        MB_ICONERROR,
                    );

                    let _ = DestroyWindow(self.hwnd);
                }
                _ => {}
            }
        }
    }

    fn handle_cancel(&mut self) {
        self.cancel_token.store(true, Ordering::SeqCst);
        unsafe {
            let _ = EnableWindow(self.cancel_btn, false);
            Self::set_text(self.progress_text, "취소 중...");
            if let Some(ref tb) = self.taskbar {
                let _ = tb.SetProgressState(self.parent_hwnd, TBPF_PAUSED);
            }
        }
    }
}

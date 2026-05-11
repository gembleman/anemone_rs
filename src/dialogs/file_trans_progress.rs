use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
        System::Com::{CLSCTX_ALL, CoCreateInstance},
        UI::Controls::*, UI::Input::KeyboardAndMouse::EnableWindow,
        UI::Shell::{
            ITaskbarList3, TBPF_ERROR, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList,
        },
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

use crate::constants::{
    WM_PROGRESS_COMPLETE, WM_PROGRESS_CURRENT, WM_PROGRESS_ERROR, WM_PROGRESS_INDEX,
    WM_PROGRESS_LIST_SIZE, WM_PROGRESS_NAME, WM_PROGRESS_TOTAL_COUNT, WM_PROGRESS_TOTAL_SIZE,
    WM_PROGRESS_UPDATE,
};
use windows::Win32::System::SystemServices::SS_LEFT;
use crate::util::to_wide;
use super::helpers::{self, DialogWindowOptions};

mod ctrl_id {
    pub const NAME_TEXT: u16 = 5001;
    pub const PROGRESS_BAR: u16 = 5002;
    pub const PROGRESS_TEXT: u16 = 5003;
    pub const INDEX_TEXT: u16 = 5004;
    pub const TOTAL_TEXT: u16 = 5005;
    pub const BTN_CANCEL: u16 = 5010;
}

const PROGRESS_CLASS_NAME: PCWSTR = w!("AnemoneFileTransProgressClass");
const PROGRESS_WIDTH: i32 = 450;
const PROGRESS_HEIGHT: i32 = 200;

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

thread_local! {
    static PROGRESS_INSTANCE: RefCell<Option<Box<FileTransProgressDialog>>> = const { RefCell::new(None) };
}

impl FileTransProgressDialog {
    pub fn show(parent_hwnd: HWND, cancel_token: Arc<AtomicBool>) -> Result<HWND> {
        unsafe { Self::show_impl(parent_hwnd, cancel_token) }
    }

    unsafe fn show_impl(parent_hwnd: HWND, cancel_token: Arc<AtomicBool>) -> Result<HWND> {
        unsafe {
            helpers::register_dialog_class(PROGRESS_CLASS_NAME, Self::wndproc)?;

            let hwnd = helpers::create_dialog_window_centered_on_parent(&DialogWindowOptions {
                class_name: PROGRESS_CLASS_NAME,
                title: w!("파일 번역 진행 중"),
                width: PROGRESS_WIDTH,
                height: PROGRESS_HEIGHT,
                parent: parent_hwnd,
                extra_style: WINDOW_STYLE::default(),
            })?;

            let taskbar: Option<ITaskbarList3> =
                match CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_ALL) {
                    Ok(t) => match t.HrInit() {
                        Ok(()) => {
                            let _ = t.SetProgressState(parent_hwnd, TBPF_NORMAL);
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
                };

            let mut dialog = Box::new(FileTransProgressDialog {
                hwnd,
                parent_hwnd,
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
            });

            dialog.create_controls()?;

            PROGRESS_INSTANCE.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut() {
                    *guard = Some(dialog);
                }
            });

            helpers::show_dialog_window(hwnd);

            Ok(hwnd)
        }
    }

    fn create_controls(&mut self) -> Result<()> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let hfont = GetStockObject(DEFAULT_GUI_FONT);
            let dpi = crate::dpi::dpi_for_window(self.hwnd);
            let s = |v: i32| crate::dpi::scale(v, dpi);

            self.create_group_box(10, 5, 425, 50, "현재 파일")?;

            self.name_text = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("대기 중..."),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | SS_LEFT.0),
                s(20),
                s(25),
                s(405),
                s(20),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::NAME_TEXT as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            let _ = SendMessageW(
                self.name_text,
                WM_SETFONT,
                Some(WPARAM(hfont.0 as usize)),
                Some(LPARAM(0)),
            );

            self.create_group_box(10, 60, 425, 85, "진행률")?;

            self.progress_bar = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("msctls_progress32"),
                w!(""),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
                s(20),
                s(80),
                s(405),
                s(20),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::PROGRESS_BAR as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;

            self.progress_text = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("0/0"),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | SS_LEFT.0),
                s(20),
                s(105),
                s(200),
                s(20),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::PROGRESS_TEXT as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            let _ = SendMessageW(
                self.progress_text,
                WM_SETFONT,
                Some(WPARAM(hfont.0 as usize)),
                Some(LPARAM(0)),
            );

            self.index_text = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("파일: 0/0"),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | SS_LEFT.0),
                s(230),
                s(105),
                s(90),
                s(20),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::INDEX_TEXT as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            let _ = SendMessageW(
                self.index_text,
                WM_SETFONT,
                Some(WPARAM(hfont.0 as usize)),
                Some(LPARAM(0)),
            );

            self.total_text = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("전체: 0/0"),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | SS_LEFT.0),
                s(330),
                s(105),
                s(95),
                s(20),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::TOTAL_TEXT as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            let _ = SendMessageW(
                self.total_text,
                WM_SETFONT,
                Some(WPARAM(hfont.0 as usize)),
                Some(LPARAM(0)),
            );

            self.cancel_btn = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("BUTTON"),
                w!("취소"),
                WINDOW_STYLE(BS_PUSHBUTTON as u32 | WS_CHILD.0 | WS_VISIBLE.0),
                s(175),
                s(150),
                s(100),
                s(30),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::BTN_CANCEL as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            let _ = SendMessageW(
                self.cancel_btn,
                WM_SETFONT,
                Some(WPARAM(hfont.0 as usize)),
                Some(LPARAM(0)),
            );

            Ok(())
        }
    }

    unsafe fn create_group_box(&self, x: i32, y: i32, w: i32, h: i32, text: &str) -> Result<HWND> {
        unsafe { helpers::create_group_box(self.hwnd, x, y, w, h, text) }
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

                    if let Some(ref tb) = self.taskbar {
                        if self.state.total_lines > 0 {
                            let _ = tb.SetProgressValue(
                                self.parent_hwnd,
                                self.state.current_line.max(0) as u64,
                                self.state.total_lines as u64,
                            );
                        }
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

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            if (WM_PROGRESS_TOTAL_SIZE..=WM_PROGRESS_ERROR).contains(&msg) {
                let mut handled = false;
                PROGRESS_INSTANCE.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut() {
                        if let Some(ref mut dialog) = *guard {
                            dialog.handle_progress_message(msg, wparam, lparam);
                            handled = true;
                        }
                    }
                });
                if !handled && lparam.0 != 0 && (msg == WM_PROGRESS_NAME || msg == WM_PROGRESS_ERROR) {
                    let _ = Box::from_raw(lparam.0 as *mut Vec<u16>);
                }
                return LRESULT(0);
            }

            match msg {
                WM_COMMAND => {
                    let id = (wparam.0 & 0xFFFF) as u16;
                    if id == ctrl_id::BTN_CANCEL {
                        PROGRESS_INSTANCE.with(|cell| {
                            if let Ok(mut guard) = cell.try_borrow_mut() {
                                if let Some(ref mut dialog) = *guard {
                                    dialog.handle_cancel();
                                }
                            }
                        });
                    }
                    return LRESULT(0);
                }

                WM_CLOSE => {
                    return LRESULT(0);
                }

                WM_DESTROY => {
                    PROGRESS_INSTANCE.with(|cell| {
                        if let Ok(mut guard) = cell.try_borrow_mut() {
                            if let Some(ref dialog) = *guard {
                                if let Some(ref tb) = dialog.taskbar {
                                    let _ = tb.SetProgressState(dialog.parent_hwnd, TBPF_NOPROGRESS);
                                }
                            }
                            *guard = None;
                        }
                    });
                    return LRESULT(0);
                }

                WM_LBUTTONDOWN => {
                    let _ = SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        Some(WPARAM(HTCAPTION as usize)),
                        Some(LPARAM(0)),
                    );
                    return LRESULT(0);
                }

                _ => {}
            }

            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

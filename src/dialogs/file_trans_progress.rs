use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::{
    Win32::{
        Foundation::*,
        System::Com::{CLSCTX_ALL, CoCreateInstance},
        System::LibraryLoader::GetModuleHandleW,
        UI::Controls::*,
        UI::Input::KeyboardAndMouse::EnableWindow,
        UI::Shell::{
            ITaskbarList3, TBPF_ERROR, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED, TaskbarList,
        },
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

use super::helpers::{
    register_resource_dialog, rescale_dialog_children_for_dpi, show_dialog_window,
    unregister_resource_dialog,
};
use crate::constants::WM_PROGRESS_EVENT;
use crate::define_dialog_instance;
use crate::util::to_wide;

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
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ProgressEvent {
    TotalFiles(i32),
    TotalLines(i32),
    FileIndex(i32),
    FileName(String),
    FileLines(i32),
    FileProgress(i32),
    TotalProgress(i32),
    Complete,
    Error(String),
}

#[derive(Default)]
pub(crate) struct ProgressEventQueue {
    events: Mutex<VecDeque<ProgressEvent>>,
}

impl ProgressEventQueue {
    fn push(&self, event: ProgressEvent) {
        self.events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(event);
    }

    fn drain(&self) -> Vec<ProgressEvent> {
        self.events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .drain(..)
            .collect()
    }
}

#[derive(Clone)]
pub(crate) struct ProgressReporter {
    hwnd: isize,
    queue: Arc<ProgressEventQueue>,
}

impl ProgressReporter {
    pub(crate) fn new(hwnd: HWND, queue: Arc<ProgressEventQueue>) -> Self {
        Self {
            hwnd: hwnd.0 as isize,
            queue,
        }
    }

    pub(crate) fn send(&self, event: ProgressEvent) {
        self.queue.push(event);
        let hwnd = HWND(self.hwnd as *mut std::ffi::c_void);
        if unsafe { PostMessageW(Some(hwnd), WM_PROGRESS_EVENT, WPARAM(0), LPARAM(0)) }.is_err() {
            tracing::warn!("진행률 이벤트 알림 전송 실패");
        }
    }
}

impl ProgressState {
    fn apply(&mut self, event: &ProgressEvent) {
        match event {
            ProgressEvent::TotalFiles(value) => self.total_files = *value,
            ProgressEvent::TotalLines(value) => self.total_lines = *value,
            ProgressEvent::FileIndex(value) => self.current_file_index = *value,
            ProgressEvent::FileLines(value) => self.list_size = *value,
            ProgressEvent::FileProgress(_) => {}
            ProgressEvent::TotalProgress(value) => self.current_line = *value,
            ProgressEvent::FileName(_) | ProgressEvent::Complete | ProgressEvent::Error(_) => {}
        }
    }
}

struct FileTransTask {
    cancel_token: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl FileTransTask {
    fn cancel(&self) {
        self.cancel_token.store(true, Ordering::SeqCst);
    }
}

impl Drop for FileTransTask {
    fn drop(&mut self) {
        self.cancel();
        self.worker.take();
    }
}

pub struct FileTransProgressDialog {
    hwnd: HWND,
    parent_hwnd: HWND,
    task: FileTransTask,
    event_queue: Arc<ProgressEventQueue>,
    applied_dpi: u32,
    name_text: HWND,
    progress_bar: HWND,
    progress_text: HWND,
    index_text: HWND,
    total_text: HWND,
    cancel_btn: HWND,
    state: ProgressState,
    taskbar: Option<ITaskbarList3>,
}

define_dialog_instance!(PROGRESS_INSTANCE: FileTransProgressDialog);

struct PendingProgress {
    parent: HWND,
    cancel_token: Arc<AtomicBool>,
    event_queue: Arc<ProgressEventQueue>,
}

thread_local! {
    static PROGRESS_PENDING: RefCell<Option<PendingProgress>> = const { RefCell::new(None) };
    static PROGRESS_INIT_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

unsafe extern "system" fn file_trans_progress_dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    if msg == WM_INITDIALOG {
        let pending = PROGRESS_PENDING.with(|slot| slot.borrow_mut().take());
        let Some(PendingProgress {
            parent,
            cancel_token,
            event_queue,
        }) = pending
        else {
            PROGRESS_INIT_ERROR.with(|slot| {
                *slot.borrow_mut() = Some("파일 번역 진행률 창 초기화 인자가 없습니다".into());
            });
            return 0;
        };

        let dialog = Rc::new(RefCell::new(FileTransProgressDialog::new(
            hwnd,
            parent,
            cancel_token,
            event_queue,
        )));
        PROGRESS_INSTANCE.with(|slot| {
            *slot.borrow_mut() = Some(dialog.clone());
        });

        let initialization = dialog.borrow_mut().initialize_controls();
        if let Err(error) = initialization {
            dialog.borrow().clear_taskbar_progress();
            PROGRESS_INSTANCE.with(|slot| {
                slot.borrow_mut().take();
            });
            PROGRESS_INIT_ERROR.with(|slot| {
                *slot.borrow_mut() = Some(error.to_string());
            });
            return 0;
        }
        register_resource_dialog(hwnd);
        return 1;
    }

    let instance = PROGRESS_INSTANCE.with(|slot| {
        let Ok(guard) = slot.try_borrow() else {
            return None;
        };
        guard.clone()
    });
    let Some(dialog) = instance else {
        return 0;
    };

    if msg == WM_PROGRESS_EVENT {
        if let Ok(mut dialog) = dialog.try_borrow_mut() {
            dialog.drain_progress_events();
        }
        return 1;
    }

    match msg {
        WM_DPICHANGED => {
            if let Ok(mut dialog) = dialog.try_borrow_mut() {
                dialog.handle_dpi_changed(wparam, lparam);
            }
            1
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as u16;
            if (id == ctrl_id::BTN_CANCEL || id == IDCANCEL.0 as u16)
                && let Ok(mut dialog) = dialog.try_borrow_mut()
            {
                dialog.handle_cancel();
            }
            1
        }
        WM_CLOSE => 1,
        WM_DESTROY => {
            if let Ok(dialog) = dialog.try_borrow() {
                dialog.clear_taskbar_progress();
            }
            unregister_resource_dialog(hwnd);
            PROGRESS_INSTANCE.with(|slot| {
                if let Ok(mut guard) = slot.try_borrow_mut() {
                    *guard = None;
                }
            });
            1
        }
        _ => 0,
    }
}

impl FileTransProgressDialog {
    fn new(
        hwnd: HWND,
        parent: HWND,
        cancel_token: Arc<AtomicBool>,
        event_queue: Arc<ProgressEventQueue>,
    ) -> Self {
        let taskbar = unsafe {
            match CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_ALL) {
                Ok(taskbar) => match taskbar.HrInit() {
                    Ok(()) => {
                        let _ = taskbar.SetProgressState(parent, TBPF_NORMAL);
                        Some(taskbar)
                    }
                    Err(error) => {
                        tracing::warn!("ITaskbarList3::HrInit failed: {error}");
                        None
                    }
                },
                Err(error) => {
                    tracing::warn!("CoCreateInstance(TaskbarList) failed: {error}");
                    None
                }
            }
        };

        Self {
            hwnd,
            parent_hwnd: parent,
            task: FileTransTask {
                cancel_token,
                worker: None,
            },
            event_queue,
            applied_dpi: crate::dpi::dpi_for_window(hwnd),
            name_text: HWND::default(),
            progress_bar: HWND::default(),
            progress_text: HWND::default(),
            index_text: HWND::default(),
            total_text: HWND::default(),
            cancel_btn: HWND::default(),
            state: ProgressState::default(),
            taskbar,
        }
    }

    pub(crate) fn show(
        parent: HWND,
        cancel_token: Arc<AtomicBool>,
        event_queue: Arc<ProgressEventQueue>,
    ) -> Result<HWND> {
        let existing = PROGRESS_INSTANCE
            .with(|slot| slot.borrow().as_ref().map(|dialog| dialog.borrow().hwnd));
        if let Some(hwnd) = existing
            && unsafe { IsWindow(Some(hwnd)).as_bool() }
        {
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
            return Err(Error::new(
                E_FAIL,
                "파일 번역 진행률 창이 이미 열려 있습니다",
            ));
        }

        let instance = unsafe { GetModuleHandleW(None)? };
        PROGRESS_INIT_ERROR.with(|slot| {
            slot.borrow_mut().take();
        });
        PROGRESS_PENDING.with(|slot| {
            *slot.borrow_mut() = Some(PendingProgress {
                parent,
                cancel_token,
                event_queue,
            });
        });

        let result = unsafe {
            CreateDialogParamW(
                Some(instance.into()),
                PCWSTR(ctrl_id::DIALOG as usize as *const u16),
                Some(parent),
                Some(file_trans_progress_dialog_proc),
                LPARAM(0),
            )
        };

        let hwnd = match result {
            Ok(hwnd) => hwnd,
            Err(error) => {
                PROGRESS_PENDING.with(|slot| {
                    slot.borrow_mut().take();
                });
                PROGRESS_INIT_ERROR.with(|slot| {
                    slot.borrow_mut().take();
                });
                return Err(error);
            }
        };

        if let Some(message) = PROGRESS_INIT_ERROR.with(|slot| slot.borrow_mut().take()) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Error::new(E_FAIL, message));
        }

        unsafe {
            Self::center_on_parent(hwnd, parent);
            show_dialog_window(hwnd);
        }
        Ok(hwnd)
    }

    pub(crate) fn attach_worker(worker: JoinHandle<()>) {
        PROGRESS_INSTANCE.with(|slot| {
            if let Some(dialog) = slot.borrow().as_ref()
                && let Ok(mut dialog) = dialog.try_borrow_mut()
            {
                dialog.task.worker = Some(worker);
            }
        });
    }

    fn initialize_controls(&mut self) -> Result<()> {
        let get_control = |id| {
            unsafe { GetDlgItem(Some(self.hwnd), id) }.map_err(|_| {
                Error::new(
                    E_FAIL,
                    format!("파일 번역 진행률 컨트롤 ID {id}를 찾을 수 없습니다"),
                )
            })
        };

        self.name_text = get_control(ctrl_id::NAME_TEXT as i32)?;
        self.progress_bar = get_control(ctrl_id::PROGRESS_BAR as i32)?;
        self.progress_text = get_control(ctrl_id::PROGRESS_TEXT as i32)?;
        self.index_text = get_control(ctrl_id::INDEX_TEXT as i32)?;
        self.total_text = get_control(ctrl_id::TOTAL_TEXT as i32)?;
        self.cancel_btn = get_control(ctrl_id::BTN_CANCEL as i32)?;
        Ok(())
    }

    unsafe fn center_on_parent(hwnd: HWND, parent: HWND) {
        unsafe {
            let mut dialog_rect = RECT::default();
            let mut parent_rect = RECT::default();
            if GetWindowRect(hwnd, &mut dialog_rect).is_err()
                || GetWindowRect(parent, &mut parent_rect).is_err()
            {
                return;
            }
            let width = dialog_rect.right - dialog_rect.left;
            let height = dialog_rect.bottom - dialog_rect.top;
            let x = parent_rect.left + (parent_rect.right - parent_rect.left - width) / 2;
            let y = parent_rect.top + (parent_rect.bottom - parent_rect.top - height) / 2;
            let _ = SetWindowPos(
                hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn handle_dpi_changed(&mut self, wparam: WPARAM, lparam: LPARAM) {
        let new_dpi = (wparam.0 & 0xFFFF) as u32;
        rescale_dialog_children_for_dpi(self.hwnd, self.applied_dpi, new_dpi);
        self.applied_dpi = new_dpi;

        if lparam.0 != 0 {
            unsafe {
                let rect = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn clear_taskbar_progress(&self) {
        if let Some(taskbar) = &self.taskbar {
            unsafe {
                let _ = taskbar.SetProgressState(self.parent_hwnd, TBPF_NOPROGRESS);
            }
        }
    }

    unsafe fn set_text(hwnd: HWND, text: &str) {
        unsafe {
            let wide = to_wide(text);
            let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
        }
    }

    fn drain_progress_events(&mut self) {
        let events = self.event_queue.drain();
        for event in events {
            self.handle_progress_event(event);
        }
    }

    fn handle_progress_event(&mut self, event: ProgressEvent) {
        self.state.apply(&event);
        unsafe {
            match event {
                ProgressEvent::TotalLines(_) => {
                    let text = format!("전체: 0/{}", self.state.total_lines);
                    Self::set_text(self.total_text, &text);
                }
                ProgressEvent::TotalFiles(_) => {
                    let text = format!("파일: 0/{}", self.state.total_files);
                    Self::set_text(self.index_text, &text);
                }
                ProgressEvent::FileIndex(_) => {
                    let text = format!(
                        "파일: {}/{}",
                        self.state.current_file_index, self.state.total_files
                    );
                    Self::set_text(self.index_text, &text);
                }
                ProgressEvent::FileName(filename) => {
                    let text = format!(
                        "{} ({}/{})",
                        filename, self.state.current_file_index, self.state.total_files
                    );
                    Self::set_text(self.name_text, &text);
                    let _ = SendMessageW(
                        self.progress_bar,
                        PBM_SETPOS,
                        Some(WPARAM(0)),
                        Some(LPARAM(0)),
                    );
                }
                ProgressEvent::FileLines(_) => {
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
                ProgressEvent::FileProgress(current) => {
                    let _ = SendMessageW(
                        self.progress_bar,
                        PBM_SETPOS,
                        Some(WPARAM(current as usize)),
                        Some(LPARAM(0)),
                    );
                    let text = format!("{}/{}", current, self.state.list_size);
                    Self::set_text(self.progress_text, &text);
                }
                ProgressEvent::TotalProgress(_) => {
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
                ProgressEvent::Complete => {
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
                ProgressEvent::Error(error_msg) => {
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

                    self.clear_taskbar_progress();
                    let _ = DestroyWindow(self.hwnd);
                }
            }
        }
    }

    fn handle_cancel(&mut self) {
        self.task.cancel();
        unsafe {
            let _ = EnableWindow(self.cancel_btn, false);
            Self::set_text(self.progress_text, "취소 중...");
            if let Some(ref tb) = self.taskbar {
                let _ = tb.SetProgressState(self.parent_hwnd, TBPF_PAUSED);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FileTransTask, ProgressEvent, ProgressEventQueue, ProgressState};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn progress_events_update_model_state() {
        let mut state = ProgressState::default();
        for event in [
            ProgressEvent::TotalFiles(3),
            ProgressEvent::TotalLines(120),
            ProgressEvent::FileIndex(2),
            ProgressEvent::FileLines(40),
            ProgressEvent::TotalProgress(75),
        ] {
            state.apply(&event);
        }

        assert_eq!(
            state,
            ProgressState {
                total_files: 3,
                current_file_index: 2,
                total_lines: 120,
                current_line: 75,
                list_size: 40,
            }
        );
    }

    #[test]
    fn event_queue_preserves_order_and_owns_strings() {
        let queue = ProgressEventQueue::default();
        queue.push(ProgressEvent::FileName("첫 파일.txt".to_string()));
        queue.push(ProgressEvent::Error("오류".to_string()));

        assert_eq!(
            queue.drain(),
            vec![
                ProgressEvent::FileName("첫 파일.txt".to_string()),
                ProgressEvent::Error("오류".to_string()),
            ]
        );
        assert!(queue.drain().is_empty());
    }

    #[test]
    fn dropping_task_requests_cancellation_without_joining() {
        let cancel_token = Arc::new(AtomicBool::new(false));
        let task = FileTransTask {
            cancel_token: cancel_token.clone(),
            worker: None,
        };

        drop(task);

        assert!(cancel_token.load(Ordering::SeqCst));
    }
}

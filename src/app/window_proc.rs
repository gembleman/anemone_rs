use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ptr::null_mut;
use std::rc::Rc;

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT},
    UI::WindowsAndMessaging::{
        DefWindowProcW, GetClientRect, GetWindowRect, HTCAPTION, HTTRANSPARENT, MINMAXINFO,
        PostMessageW, PostQuitMessage, SWP_NOACTIVATE, SWP_NOZORDER, SetTimer, SetWindowPos,
        WM_CLIPBOARDUPDATE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED,
        WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_HOTKEY, WM_KEYDOWN, WM_NCHITTEST,
        WM_NCRBUTTONUP, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_TIMER,
    },
};

use super::messages::{
    WM_APP_ACTION, WM_APP_DRAIN_DEFERRED, WM_APP_FILE_TRANSLATION_ENDED, WM_APP_HOOK_STATE,
    WM_APP_MAGNETIC_REPOSITION, WM_APP_MAGNETIC_TARGET_LOST, WM_APP_MAGNETIC_TARGET_SELECTED,
    WM_APP_REFRESH, WM_DEFERRED_PAINT, WM_DEFERRED_RESIZE, WM_TRANSLATION_COMPLETE, WM_TRAY_ICON,
    WM_UPDATE_PROGRESS, WM_UPDATE_RESULT,
};
use super::{APP, App, TRAY_RESTORE_TIMER};
use crate::window;

const TRAY_RESTORE_ATTEMPTS: u8 = 10;
const TRAY_RESTORE_DELAY_MS: u32 = 1_000;

pub(super) const MIN_WINDOW_SIZE: i32 = 100;
const RESIZE_BORDER_WIDTH: i32 = 8;

#[derive(Clone, Copy)]
struct DeferredMessage {
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
}

thread_local! {
    static DEFERRED_MESSAGES: RefCell<VecDeque<DeferredMessage>> =
        const { RefCell::new(VecDeque::new()) };
    static TASKBAR_CREATED_MESSAGE: Cell<u32> = const { Cell::new(0) };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReentryPolicy {
    DeferOwned,
    ApplyDpiThenResize,
    ValidatePaintThenRepaint,
    Quit,
    Default,
}

fn reentry_policy(msg: u32, taskbar_created_msg: u32) -> ReentryPolicy {
    if taskbar_created_msg != 0 && msg == taskbar_created_msg {
        return ReentryPolicy::DeferOwned;
    }

    match msg {
        WM_DESTROY => ReentryPolicy::Quit,
        WM_DPICHANGED => ReentryPolicy::ApplyDpiThenResize,
        WM_PAINT => ReentryPolicy::ValidatePaintThenRepaint,
        WM_CLOSE | WM_SIZE | WM_DISPLAYCHANGE | WM_RBUTTONUP | WM_NCRBUTTONUP | WM_COMMAND
        | WM_HOTKEY | WM_KEYDOWN | WM_TRAY_ICON | WM_CLIPBOARDUPDATE | WM_TIMER
        | WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => ReentryPolicy::DeferOwned,
        _ if matches!(
            msg,
            WM_APP_REFRESH
                | WM_APP_ACTION
                | WM_APP_DRAIN_DEFERRED
                | WM_APP_MAGNETIC_REPOSITION
                | WM_APP_MAGNETIC_TARGET_LOST
                | WM_APP_MAGNETIC_TARGET_SELECTED
                | WM_APP_HOOK_STATE
                | WM_DEFERRED_RESIZE
                | WM_DEFERRED_PAINT
                | WM_TRANSLATION_COMPLETE
                | WM_UPDATE_RESULT
                | WM_APP_FILE_TRANSLATION_ENDED
                | WM_UPDATE_PROGRESS
        ) =>
        {
            ReentryPolicy::DeferOwned
        }
        _ => ReentryPolicy::Default,
    }
}

impl App {
    unsafe fn dispatch_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        unsafe {
            if self.taskbar_created_msg != 0 && msg == self.taskbar_created_msg {
                self.tray_restore_attempts = 0;
                self.restore_tray_icon(hwnd);
                return Some(0);
            }
            if msg == WM_DESTROY {
                return Some(self.handle_wm_destroy(hwnd));
            }

            if let Some(result) = self.dispatch_size_message(hwnd, msg, wparam, lparam) {
                return Some(result);
            }
            if let Some(result) = self.dispatch_input_message(hwnd, msg, wparam, lparam) {
                return Some(result);
            }
            if let Some(result) = self.dispatch_timer_message(hwnd, msg, wparam, lparam) {
                return Some(result);
            }
            self.dispatch_app_message(hwnd, msg, wparam, lparam)
        }
    }

    fn handle_wm_destroy(&mut self, hwnd: HWND) -> LRESULT {
        DEFERRED_MESSAGES.with(|queue| queue.borrow_mut().clear());
        self.services.translation_ui.unregister(hwnd);
        if let Err(error) = self.clipboard.stop_for_window_destroy() {
            tracing::warn!("Failed to stop clipboard listener during window destruction: {error}");
        }
        unsafe {
            PostQuitMessage(0);
        }
        0
    }

    pub(super) unsafe fn apply_dpi_rect(hwnd: HWND, lparam: LPARAM) {
        if lparam == 0 {
            return;
        }
        let rect = unsafe { *(lparam as *const RECT) };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub(super) fn restore_tray_icon(&mut self, hwnd: HWND) {
        if !self.tray.restore() {
            self.schedule_tray_restore(hwnd);
        }
    }

    pub(super) fn schedule_tray_restore(&mut self, hwnd: HWND) {
        if self.tray_restore_attempts >= TRAY_RESTORE_ATTEMPTS {
            tracing::warn!("tray icon could not be restored");
            return;
        }
        self.tray_restore_attempts += 1;
        if unsafe { SetTimer(hwnd, TRAY_RESTORE_TIMER, TRAY_RESTORE_DELAY_MS, None) } == 0 {
            tracing::warn!("tray icon restore retry could not be scheduled");
        }
    }

    pub(super) fn remember_window_placement(&mut self, hwnd: HWND) {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
            tracing::warn!("GetWindowRect failed while recording window placement");
            return;
        }
        self.model.config.change(
            |_| {
                (
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                )
            },
            |target, (x, y, width, height)| {
                target.window_x = Some(x);
                target.window_y = Some(y);
                target.window_width = Some(width);
                target.window_height = Some(height);
            },
        );
    }

    pub(super) fn sync_client_size(&mut self, hwnd: HWND) -> bool {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut rect) } != 0 {
            let previous = self.model.runtime.client_size;
            if let Err(error) = self.resize(rect.right - rect.left, rect.bottom - rect.top) {
                tracing::warn!("client-size synchronization failed: {error}");
            }
            self.model.runtime.client_size != previous
        } else {
            tracing::warn!("GetClientRect failed after window resize");
            false
        }
    }

    pub(super) unsafe extern "system" fn parent_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub(super) fn set_taskbar_created_message(msg: u32) {
        TASKBAR_CREATED_MESSAGE.with(|slot| slot.set(msg));
    }

    fn enqueue_deferred(message: DeferredMessage) {
        tracing::debug!("Deferring reentrant app message: 0x{:04X}", message.msg);
        DEFERRED_MESSAGES.with(|queue| queue.borrow_mut().push_back(message));
    }

    pub(super) fn drain_deferred_messages(app: &Rc<RefCell<App>>) {
        const DEFERRED_BATCH_SIZE: usize = 32;
        for _ in 0..DEFERRED_BATCH_SIZE {
            let Some(message) = DEFERRED_MESSAGES.with(|queue| queue.borrow_mut().pop_front())
            else {
                return;
            };
            let Ok(mut app_ref) = app.try_borrow_mut() else {
                DEFERRED_MESSAGES.with(|queue| queue.borrow_mut().push_front(message));
                return;
            };
            let result = unsafe {
                app_ref.dispatch_message(message.hwnd, message.msg, message.wparam, message.lparam)
            };
            drop(app_ref);

            if result.is_none() {
                unsafe {
                    DefWindowProcW(message.hwnd, message.msg, message.wparam, message.lparam);
                }
            }
        }
        let has_more = DEFERRED_MESSAGES.with(|queue| !queue.borrow().is_empty());
        if has_more {
            let hwnd = app.borrow().hwnd;
            if unsafe { PostMessageW(hwnd, WM_APP_DRAIN_DEFERRED, 0, 0) } == 0 {
                tracing::warn!("보류 메시지의 다음 배치를 게시하지 못했습니다");
            }
        }
    }

    unsafe fn handle_reentry(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let taskbar_created_msg = TASKBAR_CREATED_MESSAGE.with(Cell::get);
        match reentry_policy(msg, taskbar_created_msg) {
            ReentryPolicy::DeferOwned => {
                Self::enqueue_deferred(DeferredMessage {
                    hwnd,
                    msg,
                    wparam,
                    lparam,
                });
                0
            }
            ReentryPolicy::ApplyDpiThenResize => {
                unsafe { Self::apply_dpi_rect(hwnd, lparam) };
                Self::enqueue_deferred(DeferredMessage {
                    hwnd,
                    msg: WM_DEFERRED_RESIZE,
                    wparam: 0,
                    lparam: 0,
                });
                0
            }
            ReentryPolicy::ValidatePaintThenRepaint => {
                let mut ps = PAINTSTRUCT::default();
                unsafe {
                    let _ = BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                }
                Self::enqueue_deferred(DeferredMessage {
                    hwnd,
                    msg: WM_DEFERRED_PAINT,
                    wparam: 0,
                    lparam: 0,
                });
                0
            }
            ReentryPolicy::Quit => {
                tracing::warn!("WM_DESTROY arrived during wndproc reentry; quitting safely");
                DEFERRED_MESSAGES.with(|queue| queue.borrow_mut().clear());
                unsafe { PostQuitMessage(0) };
                0
            }
            ReentryPolicy::Default => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub(super) unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let app = APP.with(|cell| cell.try_borrow().ok().and_then(|guard| guard.clone()));
        let Some(app) = app else {
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };

        unsafe {
            match msg {
                WM_NCHITTEST => {
                    let x = (lparam & 0xFFFF) as i16 as i32;
                    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
                    if let Ok(app_ref) = app.try_borrow() {
                        if app_ref.model.config.effective().click_through {
                            return HTTRANSPARENT as isize;
                        }
                    }
                    let dpi = crate::dpi::dpi_for_window(hwnd);
                    let resize_border = crate::dpi::scale(RESIZE_BORDER_WIDTH, dpi).max(1);
                    if let Some(hit) = window::hit_test_resize_border(hwnd, x, y, resize_border) {
                        return hit as isize;
                    }
                    return HTCAPTION as isize;
                }

                WM_GETMINMAXINFO => {
                    let mm = &mut *(lparam as *mut MINMAXINFO);
                    let dpi = crate::dpi::dpi_for_window(hwnd);
                    let min_size = crate::dpi::scale(MIN_WINDOW_SIZE, dpi).max(1);
                    window::set_min_track_size(mm, min_size, min_size);
                    return 0;
                }
                _ => {}
            }
        }

        let Ok(mut app_ref) = app.try_borrow_mut() else {
            return unsafe { Self::handle_reentry(hwnd, msg, wparam, lparam) };
        };
        let result = unsafe { app_ref.dispatch_message(hwnd, msg, wparam, lparam) };
        drop(app_ref);

        let result = match result {
            Some(result) => result,
            None => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        };
        Self::drain_deferred_messages(&app);
        result
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/window_proc.rs"]
mod tests;

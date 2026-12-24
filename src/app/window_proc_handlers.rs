use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT},
    UI::WindowsAndMessaging::{
        KillTimer, WM_CLIPBOARDUPDATE, WM_COMMAND, WM_DISPLAYCHANGE, WM_DPICHANGED,
        WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_HOTKEY, WM_NCRBUTTONUP, WM_PAINT, WM_RBUTTONUP,
        WM_SIZE, WM_TIMER,
    },
};

use super::messages::{
    WM_APP_ACTION, WM_APP_DRAIN_DEFERRED, WM_APP_FILE_TRANSLATION_ENDED, WM_APP_HOOK_STATE,
    WM_APP_MAGNETIC_REPOSITION, WM_APP_MAGNETIC_TARGET_LOST, WM_APP_MAGNETIC_TARGET_SELECTED,
    WM_APP_REFRESH, WM_DEFERRED_PAINT, WM_DEFERRED_RESIZE, WM_TRANSLATION_COMPLETE, WM_TRAY_ICON,
    WM_UPDATE_PROGRESS, WM_UPDATE_RESULT,
};
use super::{
    App, CLIPBOARD_DEBOUNCE_TIMER, CLIPBOARD_READ_RETRY_TIMER, COMPOSITION_RETRY_TIMER,
    FRAME_RETRY_TIMER, HOOK_MERGE_TIMER, MAGNETIC_NOTICE_TIMER, TRAY_RESTORE_TIMER,
};

impl App {
    pub(super) unsafe fn dispatch_size_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        _wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        unsafe {
            match msg {
                WM_SIZE => {
                    let width = (lparam & 0xFFFF) as i32;
                    let height = ((lparam >> 16) & 0xFFFF) as i32;
                    if let Err(e) = self.resize(width, height) {
                        tracing::warn!("resize failed: {e}");
                    }
                    Some(0)
                }

                WM_ENTERSIZEMOVE => {
                    self.model.runtime.resizing = true;
                    Some(0)
                }

                WM_EXITSIZEMOVE => {
                    self.model.runtime.resizing = false;
                    self.remember_window_placement(hwnd);
                    if let Some(magnetic) = self.magnetic.as_ref() {
                        magnetic.remember_offset();
                    }
                    if let Some(size) = self.model.runtime.pending_resize.take() {
                        if let Err(e) = self.resize(size.width, size.height) {
                            tracing::warn!("exit-resize failed: {e}");
                            self.sync_client_size(hwnd);
                        }
                    } else {
                        self.sync_client_size(hwnd);
                        if let Err(e) = self.paint() {
                            tracing::warn!("paint failed after size-move exit: {e}");
                        }
                    }
                    Some(0)
                }

                WM_DISPLAYCHANGE => {
                    super::lifecycle::move_onto_screen(hwnd);
                    if let Err(e) = self.paint() {
                        tracing::warn!("paint failed on display change: {e}");
                    }
                    Some(0)
                }

                WM_DPICHANGED => {
                    Self::apply_dpi_rect(hwnd, lparam);
                    if self.model.runtime.resizing {
                        return Some(0);
                    }
                    if !self.sync_client_size(hwnd)
                        && let Err(e) = self.paint()
                    {
                        tracing::warn!("paint failed on DPI change: {e}");
                    }
                    Some(0)
                }

                _ => None,
            }
        }
    }

    pub(super) unsafe fn dispatch_input_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        unsafe {
            match msg {
                WM_RBUTTONUP | WM_NCRBUTTONUP => {
                    self.handle_right_click(hwnd, msg, lparam);
                    Some(0)
                }

                WM_COMMAND => {
                    let cmd = (wparam & 0xFFFF) as u16;
                    if let Err(e) = self.handle_menu_command(cmd) {
                        tracing::warn!("handle_menu_command failed: {e}");
                    }
                    Some(0)
                }

                WM_HOTKEY => {
                    let id = wparam as i32;
                    if let Err(e) = self.handle_hotkey(id) {
                        tracing::warn!("handle_hotkey failed: {e}");
                    }
                    Some(0)
                }

                WM_TRAY_ICON => {
                    self.handle_tray_event(lparam);
                    Some(0)
                }

                _ => None,
            }
        }
    }

    pub(super) unsafe fn dispatch_timer_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        unsafe {
            match msg {
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    if let Err(e) = self.paint() {
                        tracing::warn!("paint failed on WM_PAINT: {e}");
                    }
                    let _ = EndPaint(hwnd, &ps);
                    Some(0)
                }

                WM_TIMER if wparam == COMPOSITION_RETRY_TIMER => {
                    let _ = KillTimer(hwnd, COMPOSITION_RETRY_TIMER);
                    self.composition_retry_scheduled = false;
                    if let Err(e) = self.paint() {
                        tracing::warn!("composition retry paint failed: {e}");
                    }
                    Some(0)
                }

                WM_TIMER if wparam == TRAY_RESTORE_TIMER => {
                    let _ = KillTimer(hwnd, TRAY_RESTORE_TIMER);
                    self.restore_tray_icon(hwnd);
                    Some(0)
                }

                WM_TIMER if wparam == FRAME_RETRY_TIMER => {
                    let _ = KillTimer(hwnd, FRAME_RETRY_TIMER);
                    self.frame_retry_scheduled = false;
                    if let Err(e) = self.paint() {
                        tracing::warn!("frame retry paint failed: {e}");
                    }
                    Some(0)
                }

                WM_TIMER if wparam == CLIPBOARD_DEBOUNCE_TIMER => {
                    self.handle_clipboard_debounce_timer();
                    Some(0)
                }

                WM_TIMER if wparam == CLIPBOARD_READ_RETRY_TIMER => {
                    let _ = KillTimer(hwnd, CLIPBOARD_READ_RETRY_TIMER);
                    self.handle_clipboard_change();
                    Some(0)
                }

                WM_TIMER if wparam == MAGNETIC_NOTICE_TIMER => {
                    self.handle_magnetic_notice_timer();
                    Some(0)
                }

                WM_TIMER if wparam == HOOK_MERGE_TIMER => {
                    self.handle_hook_merge_timer();
                    Some(0)
                }

                WM_CLIPBOARDUPDATE => {
                    self.handle_clipboard_change();
                    Some(0)
                }

                _ => None,
            }
        }
    }

    pub(super) unsafe fn dispatch_app_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<LRESULT> {
        match msg {
            _ if msg == WM_APP_REFRESH => {
                self.sync_window_state();
                if let Err(e) = self.paint() {
                    tracing::warn!("paint failed on refresh: {e}");
                }
                Some(0)
            }

            _ if msg == WM_APP_ACTION => {
                self.process_actions();
                Some(0)
            }

            _ if msg == WM_APP_DRAIN_DEFERRED => Some(0),

            _ if msg == WM_APP_MAGNETIC_TARGET_SELECTED => {
                self.handle_magnetic_target_selected(wparam as HWND);
                Some(0)
            }

            _ if msg == WM_APP_MAGNETIC_TARGET_LOST => {
                self.handle_magnetic_target_lost(wparam as HWND);
                Some(0)
            }

            _ if msg == WM_APP_MAGNETIC_REPOSITION => {
                if let Some(magnetic) = self.magnetic.as_mut() {
                    magnetic.apply_pending_reposition();
                }
                Some(0)
            }

            _ if msg == WM_DEFERRED_RESIZE => {
                self.sync_client_size(hwnd);
                Some(0)
            }

            _ if msg == WM_DEFERRED_PAINT => {
                if let Err(error) = self.paint() {
                    tracing::warn!("deferred paint failed: {error}");
                }
                Some(0)
            }

            _ if msg == WM_TRANSLATION_COMPLETE => {
                self.handle_translation_complete();
                Some(0)
            }

            _ if msg == WM_UPDATE_RESULT => {
                self.handle_update_result();
                Some(0)
            }

            _ if msg == WM_APP_FILE_TRANSLATION_ENDED => {
                self.apply_staged_update_when_idle();
                Some(0)
            }

            _ if msg == WM_UPDATE_PROGRESS => {
                self.handle_update_progress();
                Some(0)
            }

            _ if msg == WM_APP_HOOK_STATE => {
                self.handle_hook_state();
                Some(0)
            }

            _ => None,
        }
    }
}

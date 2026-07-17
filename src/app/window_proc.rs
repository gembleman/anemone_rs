use super::*;

impl App {
    unsafe fn dispatch_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        unsafe {
            match msg {
                WM_DESTROY => {
                    if let Err(e) = self.config.borrow().save() {
                        tracing::error!("설정 저장 실패: {}", e);
                    }
                    unregister_translation_hwnd(hwnd);
                    PostQuitMessage(0);
                    Some(LRESULT(0))
                }

                WM_SIZE => {
                    let width = (lparam.0 & 0xFFFF) as i32;
                    let height = ((lparam.0 >> 16) & 0xFFFF) as i32;
                    if let Err(e) = self.resize(width, height) {
                        tracing::warn!("resize failed: {e}");
                    }
                    Some(LRESULT(0))
                }

                WM_DISPLAYCHANGE => {
                    if let Err(e) = self.paint() {
                        tracing::warn!("paint failed on display change: {e}");
                    }
                    Some(LRESULT(0))
                }

                WM_DPICHANGED => {
                    if lparam.0 != 0 {
                        let rect = &*(lparam.0 as *const RECT);
                        let w = rect.right - rect.left;
                        let h = rect.bottom - rect.top;
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            rect.left,
                            rect.top,
                            w,
                            h,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                    Some(LRESULT(0))
                }

                WM_RBUTTONUP | WM_NCRBUTTONUP => {
                    self.handle_right_click(hwnd, msg, lparam);
                    Some(LRESULT(0))
                }

                WM_COMMAND => {
                    let cmd = (wparam.0 & 0xFFFF) as u16;
                    if let Err(e) = self.handle_menu_command(cmd) {
                        tracing::warn!("handle_menu_command failed: {e}");
                    }
                    Some(LRESULT(0))
                }

                WM_HOTKEY => {
                    let id = wparam.0 as i32;
                    if let Err(e) = self.handle_hotkey(id) {
                        tracing::warn!("handle_hotkey failed: {e}");
                    }
                    Some(LRESULT(0))
                }

                WM_TRAY_ICON => {
                    self.handle_tray_event(lparam);
                    Some(LRESULT(0))
                }

                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    if let Err(e) = self.paint() {
                        tracing::warn!("paint failed on WM_PAINT: {e}");
                    }
                    let _ = EndPaint(hwnd, &ps);
                    Some(LRESULT(0))
                }

                WM_CLIPBOARDUPDATE => {
                    self.handle_clipboard_change();
                    Some(LRESULT(0))
                }

                _ if msg == WM_DEFERRED_CLIPBOARD => {
                    self.handle_clipboard_change();
                    Some(LRESULT(0))
                }

                _ if msg == WM_APP_REFRESH => {
                    self.sync_window_state();
                    if let Err(e) = self.paint() {
                        tracing::warn!("paint failed on refresh: {e}");
                    }
                    Some(LRESULT(0))
                }

                _ if msg == WM_TRANSLATION_COMPLETE => {
                    self.handle_translation_complete(wparam.0 as u64);
                    Some(LRESULT(0))
                }

                _ => None,
            }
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

    pub(super) unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let app = APP.with(|cell| cell.try_borrow().ok().and_then(|g| g.clone()));

        if let Some(app) = app {
            if let Ok(app_ref) = app.try_borrow() {
                let taskbar_msg = app_ref.taskbar_created_msg;
                drop(app_ref);
                if msg == taskbar_msg {
                    if let Ok(mut app_ref) = app.try_borrow_mut() {
                        app_ref.tray.restore();
                    }
                    return LRESULT(0);
                }
            }

            unsafe {
                match msg {
                    WM_NCHITTEST => {
                        let x = (lparam.0 & 0xFFFF) as i16 as i32;
                        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                        if let Some(hit) =
                            window::hit_test_resize_border(hwnd, x, y, RESIZE_BORDER_WIDTH)
                        {
                            return LRESULT(hit as isize);
                        }
                        if let Ok(app_ref) = app.try_borrow()
                            && !app_ref.hit_region.is_empty()
                            && !window::point_in_any_rect(hwnd, x, y, &app_ref.hit_region)
                        {
                            return LRESULT(HTTRANSPARENT as isize);
                        }
                        return LRESULT(HTCAPTION as isize);
                    }
                    WM_GETMINMAXINFO => {
                        let mm = &mut *(lparam.0 as *mut MINMAXINFO);
                        window::set_min_track_size(mm, MIN_WINDOW_SIZE, MIN_WINDOW_SIZE);
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }

            if msg == WM_CLIPBOARDUPDATE {
                if let Ok(mut app_ref) = app.try_borrow_mut() {
                    if let Some(result) =
                        unsafe { app_ref.dispatch_message(hwnd, msg, wparam, lparam) }
                    {
                        return result;
                    }
                } else {
                    unsafe {
                        let _ =
                            PostMessageW(Some(hwnd), WM_DEFERRED_CLIPBOARD, WPARAM(0), LPARAM(0));
                    }
                    return LRESULT(0);
                }
            } else if let Ok(mut app_ref) = app.try_borrow_mut() {
                if let Some(result) = unsafe { app_ref.dispatch_message(hwnd, msg, wparam, lparam) }
                {
                    return result;
                }
            } else {
                if msg == WM_DESTROY {
                    tracing::warn!(
                        "WM_DESTROY arrived during wndproc reentry (App borrowed) — \
                         posting quit directly"
                    );
                    unsafe { PostQuitMessage(0) };
                    return LRESULT(0);
                }
            }
        }

        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

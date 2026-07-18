use std::cell::RefCell;
use std::ptr;

use windows::{
    Win32::{
        Foundation::*, System::Threading::GetCurrentProcessId, UI::Accessibility::*,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

struct MagneticState {
    main_hwnd: HWND,
    target_hwnd: HWND,
    is_minimized: bool,
    offset_x: i32,
    offset_y: i32,
    minimize_with_target: bool,
    window_visible: bool,
}

thread_local! {
    static MAGNETIC_INSTANCE: RefCell<Option<MagneticState>> = const { RefCell::new(None) };
}

pub struct MagneticManager {
    main_hwnd: HWND,
    event_hook: HWINEVENTHOOK,
    minimize_with_target: bool,
    window_visible: bool,
}

impl MagneticManager {
    pub fn new(main_hwnd: HWND, minimize_with_target: bool, window_visible: bool) -> Self {
        Self {
            main_hwnd,
            event_hook: HWINEVENTHOOK::default(),
            minimize_with_target,
            window_visible,
        }
    }

    pub fn update_policy(&mut self, minimize_with_target: bool, window_visible: bool) {
        self.minimize_with_target = minimize_with_target;
        self.window_visible = window_visible;
        MAGNETIC_INSTANCE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.minimize_with_target = minimize_with_target;
                state.window_visible = window_visible;
            }
        });
    }

    pub fn start(&mut self) -> Result<()> {
        if !self.event_hook.0.is_null() {
            return Ok(());
        }

        let Some(target) = find_external_target_window() else {
            return Err(Error::from_hresult(HRESULT::from_win32(
                ERROR_INVALID_WINDOW_HANDLE.0,
            )));
        };

        let (offset_x, offset_y) = self.calculate_offset(target)?;

        MAGNETIC_INSTANCE.with(|cell| {
            *cell.borrow_mut() = Some(MagneticState {
                main_hwnd: self.main_hwnd,
                target_hwnd: target,
                is_minimized: false,
                offset_x,
                offset_y,
                minimize_with_target: self.minimize_with_target,
                window_visible: self.window_visible,
            });
        });

        unsafe {
            self.event_hook = SetWinEventHook(
                EVENT_SYSTEM_MINIMIZESTART,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(Self::win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
        }

        if self.event_hook.0.is_null() {
            MAGNETIC_INSTANCE.with(|cell| *cell.borrow_mut() = None);
            return Err(Error::from_hresult(HRESULT::from_win32(unsafe {
                GetLastError().0
            })));
        }

        Ok(())
    }

    pub fn stop(&mut self) {
        if !self.event_hook.0.is_null() {
            unsafe {
                let _ = UnhookWinEvent(self.event_hook);
            }
            self.event_hook = HWINEVENTHOOK(ptr::null_mut());
        }

        MAGNETIC_INSTANCE.with(|cell| *cell.borrow_mut() = None);

        if self.window_visible {
            unsafe {
                let _ = ShowWindow(self.main_hwnd, SW_SHOW);
            }
        }
    }

    fn calculate_offset(&self, target: HWND) -> Result<(i32, i32)> {
        unsafe {
            let mut target_rect = RECT::default();
            let mut main_rect = RECT::default();

            GetWindowRect(target, &mut target_rect)?;
            GetWindowRect(self.main_hwnd, &mut main_rect)?;

            let offset_x = main_rect.left - target_rect.left;
            let offset_y = main_rect.top - target_rect.top;

            Ok((offset_x, offset_y))
        }
    }

    unsafe extern "system" fn win_event_proc(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        _id_child: i32,
        _id_event_thread: u32,
        _dwms_event_time: u32,
    ) {
        if id_object != 0 {
            return;
        }

        MAGNETIC_INSTANCE.with(|cell| {
            let Ok(mut state) = cell.try_borrow_mut() else {
                return;
            };
            let state = match state.as_mut() {
                Some(s) => s,
                None => return,
            };

            match event {
                EVENT_OBJECT_LOCATIONCHANGE if hwnd == state.target_hwnd && !state.is_minimized => {
                    let mut target_rect = RECT::default();
                    if unsafe { GetWindowRect(state.target_hwnd, &mut target_rect).is_ok() } {
                        let new_x = target_rect.left + state.offset_x;
                        let new_y = target_rect.top + state.offset_y;
                        unsafe {
                            let _ = SetWindowPos(
                                state.main_hwnd,
                                None,
                                new_x,
                                new_y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                }

                EVENT_SYSTEM_MINIMIZESTART
                    if hwnd == state.target_hwnd && state.minimize_with_target =>
                {
                    state.is_minimized = true;
                    unsafe {
                        let _ = ShowWindow(state.main_hwnd, SW_HIDE);
                    }
                }

                EVENT_SYSTEM_MINIMIZEEND if hwnd == state.target_hwnd && state.is_minimized => {
                    state.is_minimized = false;
                    if state.window_visible {
                        unsafe {
                            let _ = ShowWindow(state.main_hwnd, SW_SHOWNOACTIVATE);
                        }
                    }

                    let mut target_rect = RECT::default();
                    if unsafe { GetWindowRect(state.target_hwnd, &mut target_rect).is_ok() } {
                        let new_x = target_rect.left + state.offset_x;
                        let new_y = target_rect.top + state.offset_y;
                        unsafe {
                            let _ = SetWindowPos(
                                state.main_hwnd,
                                None,
                                new_x,
                                new_y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                }

                _ => {}
            }
        });
    }
}

fn find_external_target_window() -> Option<HWND> {
    unsafe {
        let own_pid = GetCurrentProcessId();
        let mut candidate = GetForegroundWindow();
        while !candidate.is_invalid() {
            let mut candidate_pid = 0;
            GetWindowThreadProcessId(candidate, Some(&mut candidate_pid));
            if candidate_pid != 0
                && candidate_pid != own_pid
                && IsWindowVisible(candidate).as_bool()
            {
                return Some(candidate);
            }
            candidate = GetWindow(candidate, GW_HWNDNEXT).ok()?;
        }
        None
    }
}

impl Drop for MagneticManager {
    fn drop(&mut self) {
        self.stop();
    }
}

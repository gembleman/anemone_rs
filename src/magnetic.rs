use std::cell::RefCell;
use std::io;
use std::ptr;

use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_WINDOW_HANDLE, GetLastError, HWND, LPARAM, RECT, WPARAM},
    System::Threading::GetCurrentProcessId,
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            EVENT_OBJECT_DESTROY, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, GWL_EXSTYLE, GetShellWindow,
            GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, PostMessageW,
            SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
            SetWindowPos, ShowWindow, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
    },
};

use crate::app::messages::{
    WM_APP_MAGNETIC_REPOSITION, WM_APP_MAGNETIC_TARGET_LOST, WM_APP_MAGNETIC_TARGET_SELECTED,
};

struct MagneticState {
    main_hwnd: HWND,
    target_hwnd: HWND,
    lost_target: HWND,
    selection_pending: bool,
    reposition_pending: bool,
    is_minimized: bool,
    shown_by_user: bool,
    moved_while_minimized: bool,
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
            event_hook: std::ptr::null_mut(),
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

    pub fn start(&mut self) -> io::Result<()> {
        if !self.event_hook.is_null() {
            return Ok(());
        }

        MAGNETIC_INSTANCE.with(|cell| {
            *cell.borrow_mut() = Some(MagneticState {
                main_hwnd: self.main_hwnd,
                target_hwnd: std::ptr::null_mut(),
                lost_target: std::ptr::null_mut(),
                selection_pending: false,
                reposition_pending: false,
                is_minimized: false,
                shown_by_user: false,
                moved_while_minimized: false,
                offset_x: 0,
                offset_y: 0,
                minimize_with_target: self.minimize_with_target,
                window_visible: self.window_visible,
            });
        });

        unsafe {
            self.event_hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_OBJECT_LOCATIONCHANGE,
                std::ptr::null_mut(),
                Some(Self::win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
        }

        if self.event_hook.is_null() {
            MAGNETIC_INSTANCE.with(|cell| *cell.borrow_mut() = None);
            return Err(io::Error::from_raw_os_error(
                unsafe { GetLastError() } as i32
            ));
        }

        Ok(())
    }

    pub fn attach(&mut self, target: HWND) -> io::Result<()> {
        if !is_external_target_window(target) {
            return Err(io::Error::from_raw_os_error(
                ERROR_INVALID_WINDOW_HANDLE as i32,
            ));
        }
        let (offset_x, offset_y) = calculate_offset(self.main_hwnd, target)?;
        MAGNETIC_INSTANCE.with(|cell| {
            let mut state = cell.borrow_mut();
            let state = state
                .as_mut()
                .ok_or_else(|| io::Error::from_raw_os_error(ERROR_INVALID_WINDOW_HANDLE as i32))?;
            state.target_hwnd = target;
            state.lost_target = std::ptr::null_mut();
            state.selection_pending = false;
            state.reposition_pending = false;
            state.is_minimized = false;
            state.shown_by_user = false;
            state.moved_while_minimized = false;
            state.offset_x = offset_x;
            state.offset_y = offset_y;
            Ok(())
        })
    }

    pub fn apply_pending_reposition(&mut self) {
        MAGNETIC_INSTANCE.with(|cell| {
            let mut state = cell.borrow_mut();
            let Some(state) = state.as_mut() else {
                return;
            };
            state.reposition_pending = false;
            if !state.is_minimized && !state.target_hwnd.is_null() {
                reposition_main_to_target(state);
            }
        });
    }

    pub fn show_until_next_minimize(&mut self) {
        MAGNETIC_INSTANCE.with(|cell| {
            if let Some(state) = cell.borrow_mut().as_mut() {
                state.shown_by_user = true;
            }
        });
    }

    pub fn hides_main_window(&self) -> bool {
        MAGNETIC_INSTANCE.with(|cell| {
            cell.borrow().as_ref().is_some_and(|state| {
                state.is_minimized && state.minimize_with_target && !state.shown_by_user
            })
        })
    }

    pub fn lost_target(&self, target: HWND) -> bool {
        MAGNETIC_INSTANCE.with(|cell| {
            cell.borrow()
                .as_ref()
                .is_some_and(|state| !target.is_null() && state.lost_target == target)
        })
    }

    pub fn remember_offset(&self) {
        MAGNETIC_INSTANCE.with(|cell| {
            let mut state = cell.borrow_mut();
            let Some(state) = state.as_mut().filter(|state| !state.target_hwnd.is_null()) else {
                return;
            };
            if state.is_minimized {
                state.moved_while_minimized = true;
            } else {
                store_current_offset(state);
            }
        });
    }

    pub fn stop(&mut self) {
        if !self.event_hook.is_null() {
            unsafe {
                let _ = UnhookWinEvent(self.event_hook);
            }
            self.event_hook = ptr::null_mut();
        }

        MAGNETIC_INSTANCE.with(|cell| *cell.borrow_mut() = None);

        if self.window_visible {
            unsafe {
                let _ = ShowWindow(self.main_hwnd, SW_SHOW);
            }
        }
    }

    unsafe extern "system" fn win_event_proc(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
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
            let Some(state) = state.as_mut() else {
                return;
            };

            match event {
                EVENT_SYSTEM_FOREGROUND => try_select_foreground_target(state, hwnd),
                EVENT_OBJECT_DESTROY if id_child == 0 => on_target_destroyed(state, hwnd),
                EVENT_OBJECT_LOCATIONCHANGE => on_target_location_changed(state, hwnd),
                EVENT_SYSTEM_MINIMIZESTART => on_target_minimize_start(state, hwnd),
                EVENT_SYSTEM_MINIMIZEEND => on_target_minimize_end(state, hwnd),
                _ => {}
            }
        });
    }
}

fn try_select_foreground_target(state: &mut MagneticState, hwnd: HWND) {
    if !state.target_hwnd.is_null() || state.selection_pending || !is_external_target_window(hwnd) {
        return;
    }

    state.selection_pending = true;
    if unsafe {
        PostMessageW(
            state.main_hwnd,
            WM_APP_MAGNETIC_TARGET_SELECTED,
            hwnd as WPARAM,
            0 as LPARAM,
        )
    } == 0
    {
        state.selection_pending = false;
    }
}

fn on_target_destroyed(state: &mut MagneticState, hwnd: HWND) {
    if hwnd.is_null() || hwnd != state.target_hwnd {
        return;
    }
    state.target_hwnd = std::ptr::null_mut();
    state.lost_target = hwnd;
    state.selection_pending = true;
    state.reposition_pending = false;
    if std::mem::take(&mut state.is_minimized) && state.window_visible {
        unsafe {
            let _ = ShowWindow(state.main_hwnd, SW_SHOWNOACTIVATE);
        }
    }
    if unsafe {
        PostMessageW(
            state.main_hwnd,
            WM_APP_MAGNETIC_TARGET_LOST,
            hwnd as WPARAM,
            0 as LPARAM,
        )
    } == 0
    {
        tracing::warn!("Failed to report the lost magnetic target");
    }
}

fn on_target_location_changed(state: &mut MagneticState, hwnd: HWND) {
    if hwnd != state.target_hwnd || state.is_minimized || state.reposition_pending {
        return;
    }
    state.reposition_pending = true;
    if unsafe { PostMessageW(state.main_hwnd, WM_APP_MAGNETIC_REPOSITION, 0, 0) } == 0 {
        state.reposition_pending = false;
    }
}

fn on_target_minimize_start(state: &mut MagneticState, hwnd: HWND) {
    if hwnd != state.target_hwnd {
        return;
    }
    state.is_minimized = true;
    state.shown_by_user = false;
    state.moved_while_minimized = false;
    if !state.minimize_with_target {
        return;
    }
    unsafe {
        let _ = ShowWindow(state.main_hwnd, SW_HIDE);
    }
}

fn on_target_minimize_end(state: &mut MagneticState, hwnd: HWND) {
    if hwnd != state.target_hwnd || !state.is_minimized {
        return;
    }
    state.is_minimized = false;
    if state.window_visible {
        unsafe {
            let _ = ShowWindow(state.main_hwnd, SW_SHOWNOACTIVATE);
        }
    }
    if state.moved_while_minimized {
        store_current_offset(state);
    } else {
        reposition_main_to_target(state);
    }
}

fn calculate_offset(main: HWND, target: HWND) -> io::Result<(i32, i32)> {
    unsafe {
        let mut target_rect: RECT = std::mem::zeroed();
        let mut main_rect: RECT = std::mem::zeroed();

        if GetWindowRect(target, &mut target_rect) == 0 {
            return Err(io::Error::last_os_error());
        }
        if GetWindowRect(main, &mut main_rect) == 0 {
            return Err(io::Error::last_os_error());
        }

        let offset_x = main_rect.left - target_rect.left;
        let offset_y = main_rect.top - target_rect.top;

        Ok((offset_x, offset_y))
    }
}

fn store_current_offset(state: &mut MagneticState) {
    match calculate_offset(state.main_hwnd, state.target_hwnd) {
        Ok((offset_x, offset_y)) => {
            state.offset_x = offset_x;
            state.offset_y = offset_y;
        }
        Err(error) => tracing::warn!("Failed to update the magnetic offset: {error}"),
    }
}

fn reposition_main_to_target(state: &MagneticState) {
    let mut target_rect = RECT::default();
    if unsafe { GetWindowRect(state.target_hwnd, &mut target_rect) != 0 } {
        let new_x = target_rect.left + state.offset_x;
        let new_y = target_rect.top + state.offset_y;
        unsafe {
            let _ = SetWindowPos(
                state.main_hwnd,
                std::ptr::null_mut(),
                new_x,
                new_y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

fn is_external_target_window(candidate: HWND) -> bool {
    unsafe {
        if candidate.is_null() {
            return false;
        }
        let own_pid = GetCurrentProcessId();
        let shell_hwnd = GetShellWindow();
        let mut candidate_pid = 0;
        GetWindowThreadProcessId(candidate, &mut candidate_pid);
        candidate_pid != 0
            && candidate_pid != own_pid
            && IsWindowVisible(candidate) != 0
            && candidate != shell_hwnd
            && is_targetable_extended_style(GetWindowLongW(candidate, GWL_EXSTYLE) as u32)
            && has_window_area(candidate)
    }
}

fn is_targetable_extended_style(style: u32) -> bool {
    style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0
}

fn has_window_area(hwnd: HWND) -> bool {
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    unsafe {
        GetWindowRect(hwnd, &mut rect) != 0 && rect.right > rect.left && rect.bottom > rect.top
    }
}

impl Drop for MagneticManager {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
#[path = "../tests/unit/magnetic.rs"]
mod tests;

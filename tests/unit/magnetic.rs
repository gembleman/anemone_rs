use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW, WS_EX_TOPMOST, WS_POPUP,
};

struct Hidden(HWND);

impl Hidden {
    fn at(x: i32, y: i32) -> Self {
        let class = crate::win32::to_wide("STATIC");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                ptr::null(),
                WS_POPUP,
                x,
                y,
                100,
                50,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        Self(hwnd)
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

fn follow(main: HWND, target: HWND) -> MagneticManager {
    MAGNETIC_INSTANCE.with(|cell| {
        *cell.borrow_mut() = Some(MagneticState {
            main_hwnd: main,
            target_hwnd: target,
            lost_target: ptr::null_mut(),
            selection_pending: false,
            reposition_pending: false,
            is_minimized: false,
            shown_by_user: false,
            moved_while_minimized: false,
            offset_x: 0,
            offset_y: 0,
            minimize_with_target: true,
            window_visible: false,
        });
    });
    MagneticManager::new(main, true, false)
}

#[test]
fn a_destroyed_target_is_cleared_and_reported() {
    let main = Hidden::at(10, 10);
    let target = Hidden::at(300, 300);
    let manager = follow(main.0, target.0);

    unsafe {
        MagneticManager::win_event_proc(
            ptr::null_mut(),
            EVENT_OBJECT_DESTROY,
            target.0,
            0,
            0,
            0,
            0,
        );
    }

    assert!(manager.lost_target(target.0));
    let mut message = MSG::default();
    let found = unsafe {
        PeekMessageW(
            &mut message,
            main.0,
            WM_APP_MAGNETIC_TARGET_LOST,
            WM_APP_MAGNETIC_TARGET_LOST,
            PM_REMOVE,
        )
    };
    assert_ne!(found, 0);
    assert_eq!(message.wParam, target.0 as WPARAM);
}

#[test]
fn moving_the_overlay_updates_the_offset() {
    let main = Hidden::at(40, 60);
    let target = Hidden::at(300, 300);
    let manager = follow(main.0, target.0);

    manager.remember_offset();

    let offset = MAGNETIC_INSTANCE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|state| (state.offset_x, state.offset_y))
    });
    assert_eq!(offset, Some((-260, -240)));
}

fn minimize(target: HWND) {
    send_event(EVENT_SYSTEM_MINIMIZESTART, target);
}

fn restore(target: HWND) {
    send_event(EVENT_SYSTEM_MINIMIZEEND, target);
}

fn send_event(event: u32, target: HWND) {
    unsafe {
        MagneticManager::win_event_proc(ptr::null_mut(), event, target, 0, 0, 0, 0);
    }
}

#[test]
fn an_overlay_moved_while_the_target_is_minimized_stays_there() {
    let main = Hidden::at(10, 10);
    let target = Hidden::at(300, 300);
    let mut manager = follow(main.0, target.0);
    manager.update_policy(false, false);

    minimize(target.0);
    unsafe {
        SetWindowPos(
            main.0,
            ptr::null_mut(),
            50,
            70,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    manager.remember_offset();
    restore(target.0);
    manager.apply_pending_reposition();

    let mut rect = RECT::default();
    assert_ne!(unsafe { GetWindowRect(main.0, &mut rect) }, 0);
    assert_eq!((rect.left, rect.top), (50, 70));
}

#[test]
fn a_minimized_target_hides_the_overlay_until_the_user_shows_it() {
    let main = Hidden::at(10, 10);
    let target = Hidden::at(300, 300);
    let mut manager = follow(main.0, target.0);
    assert!(!manager.hides_main_window());

    minimize(target.0);
    assert!(manager.hides_main_window());

    manager.show_until_next_minimize();
    assert!(!manager.hides_main_window());

    minimize(target.0);
    assert!(manager.hides_main_window());

    manager.update_policy(false, true);
    assert!(!manager.hides_main_window());
}

#[test]
fn a_minimized_target_does_not_drag_the_overlay_when_it_stays_visible() {
    let main = Hidden::at(10, 10);
    let target = Hidden::at(300, 300);
    let mut manager = follow(main.0, target.0);
    manager.update_policy(false, true);

    minimize(target.0);
    manager.apply_pending_reposition();

    let mut rect = RECT::default();
    assert_ne!(unsafe { GetWindowRect(main.0, &mut rect) }, 0);
    assert_eq!((rect.left, rect.top), (10, 10));
}

#[test]
fn target_style_rejects_shell_and_nonactivating_windows() {
    assert!(is_targetable_extended_style(0));
    assert!(!is_targetable_extended_style(WS_EX_TOOLWINDOW));
    assert!(!is_targetable_extended_style(WS_EX_NOACTIVATE));
    assert!(!is_targetable_extended_style(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW
    ));
}

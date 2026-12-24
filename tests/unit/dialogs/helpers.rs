use super::*;

unsafe fn unregister_during_pretranslation(hwnd: HWND, _msg: &MSG) -> bool {
    unregister_resource_dialog(hwnd);
    true
}

#[test]
fn dispatch_allows_a_dialog_to_unregister_during_pretranslation() {
    let hwnd = 1usize as HWND;
    register_resource_dialog(hwnd, unregister_during_pretranslation);

    let msg = MSG::default();
    assert!(unsafe { dispatch_resource_dialog_message(&msg) });
}

#[test]
fn centering_stays_inside_the_work_area() {
    let work = RECT {
        left: 0,
        top: 0,
        right: 1000,
        bottom: 800,
    };
    let owner = RECT {
        left: 900,
        top: -50,
        right: 1100,
        bottom: 50,
    };
    assert_eq!(centered_within(owner, 400, 300, work), (600, 0));
    assert_eq!(centered_within(work, 400, 300, work), (300, 250));
}

#[test]
fn design_sizes_are_scaled_to_the_window_dpi() {
    let (width, height) = window_size_for_client(500, 300, 192);
    assert!(width >= 1000 && height >= 600, "{width}x{height}");
}

unsafe extern "system" fn record_dpi_rect(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    _subclass_id: usize,
    record: usize,
) -> isize {
    unsafe {
        if msg == WM_DPICHANGED
            && let Some(rect) = (lparam as *const RECT).as_ref()
        {
            *(record as *mut RECT) = *rect;
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

#[test]
fn a_deferred_dpi_change_keeps_the_suggested_rect() {
    let class = crate::win32::to_wide("STATIC");
    let suggested = RECT {
        left: 10,
        top: 20,
        right: 310,
        bottom: 220,
    };
    let mut received = RECT::default();
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        SetWindowSubclass(
            hwnd,
            Some(record_dpi_rect),
            1,
            (&mut received as *mut RECT) as usize,
        );
        let mut system_rect = suggested;
        defer_dialog_dpi_change(hwnd, 144, (&mut system_rect as *mut RECT) as isize);
        system_rect = RECT::default();
        flush_deferred_dialog_messages(hwnd);
        DestroyWindow(hwnd);
        assert_eq!(system_rect.right, 0);
    }
    assert_eq!(
        (received.left, received.top, received.right, received.bottom),
        (10, 20, 310, 220)
    );
}

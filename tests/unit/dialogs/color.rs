use super::*;

fn channels(argb: u32) -> (u8, u8, u8, u8) {
    (
        ((argb >> 24) & 0xFF) as u8,
        ((argb >> 16) & 0xFF) as u8,
        ((argb >> 8) & 0xFF) as u8,
        (argb & 0xFF) as u8,
    )
}

#[test]
fn alpha_controls_sit_right_of_the_system_controls() {
    for percent in [100, 150, 200] {
        let content = RECT {
            left: 6,
            top: 4,
            right: 700 * percent / 100,
            bottom: 420 * percent / 100,
        };
        let layout = alpha_layout(content, |value| value * percent / 100);
        for rect in [layout.trackbar, layout.edit, layout.label] {
            assert!(rect.left >= content.right);
            assert!(rect.right <= layout.client_width);
            assert!(rect.top >= content.top && rect.bottom <= content.bottom);
            assert!(rect.bottom > rect.top);
        }
        assert!(layout.trackbar.bottom <= layout.edit.top);
        assert!(layout.edit.bottom <= layout.label.top);
    }
}

#[test]
fn test_color_result() {
    let color = ColorResult { argb: 0x80FF8040 };
    assert_eq!(channels(color.argb), (0x80, 0xFF, 0x80, 0x40));
}

#[test]
fn test_colorref_conversion() {
    let result = ColorResult::from_colorref(0x402080, 0xC0);
    assert_eq!(channels(result.argb), (0xC0, 0x80, 0x20, 0x40));
}

#[test]
fn a_shorter_channel_value_is_not_mixed_with_the_previous_one() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_CHILD, WS_POPUP,
    };

    let create = |class: &str, text: &str, style: u32, parent: HWND, id: u16| unsafe {
        CreateWindowExW(
            0,
            crate::win32::to_wide(class).as_ptr(),
            crate::win32::to_wide(text).as_ptr(),
            style,
            0,
            0,
            10,
            10,
            parent,
            usize::from(id) as *mut _,
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    let parent = create("STATIC", "", WS_POPUP, std::ptr::null_mut(), 0);
    for (id, text) in [
        (COLOR_RED_EDIT, "200"),
        (COLOR_GREEN_EDIT, "5"),
        (COLOR_BLUE_EDIT, "7"),
    ] {
        assert!(!create("EDIT", text, WS_CHILD, parent, id).is_null());
    }

    let argb = ColorDialog::read_dialog_argb(parent);
    unsafe {
        DestroyWindow(parent);
    }

    assert_eq!(channels(argb), (255, 200, 5, 7));
}

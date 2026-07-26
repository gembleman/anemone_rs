use std::collections::{HashMap, VecDeque};

use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, UI::HiDpi::AdjustWindowRectExForDpi,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

use crate::win32::to_wide;

pub fn show_error_message(owner: HWND, title: &str, message: &str) {
    let title = to_wide(title);
    let message = to_wide(message);
    unsafe {
        let _ = MessageBoxW(
            Some(owner),
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub unsafe fn defer_dialog_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) {
    DEFERRED_DIALOG_MESSAGES.with(|queue| {
        queue
            .borrow_mut()
            .push_back((hwnd.0 as isize, msg, wparam.0, lparam.0));
    });
}

pub fn flush_deferred_dialog_messages(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    let pending = DEFERRED_DIALOG_MESSAGES.with(|queue| {
        let mut queue = queue.borrow_mut();
        let mut pending = Vec::new();
        let mut retained = VecDeque::new();
        while let Some(message) = queue.pop_front() {
            if message.0 == raw {
                pending.push(message);
            } else {
                retained.push_back(message);
            }
        }
        *queue = retained;
        pending
    });
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    for (_, msg, wparam, lparam) in pending {
        if let Err(error) = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(lparam)) }
        {
            tracing::warn!("failed to post deferred dialog message 0x{msg:04X}: {error}");
        }
    }
}

pub unsafe fn defer_dialog_dpi_change(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    if lparam.0 != 0 {
        let rect = unsafe { *(lparam.0 as *const RECT) };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    unsafe { defer_dialog_message(hwnd, WM_DPICHANGED, wparam, LPARAM(0)) };
}

thread_local! {
    static RESOURCE_DIALOGS: std::cell::RefCell<Vec<ResourceDialogRegistration>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static DEFERRED_DIALOG_MESSAGES: std::cell::RefCell<VecDeque<(isize, u32, usize, isize)>> =
        const { std::cell::RefCell::new(VecDeque::new()) };
}

#[derive(Clone, Copy)]
struct ResourceDialogRegistration {
    hwnd: isize,
    pretranslate_message: unsafe fn(HWND, &MSG) -> bool,
}

pub fn register_resource_dialog(hwnd: HWND, pretranslate_message: unsafe fn(HWND, &MSG) -> bool) {
    if hwnd.is_invalid() {
        return;
    }
    RESOURCE_DIALOGS.with(|dialogs| {
        let mut dialogs = dialogs.borrow_mut();
        let raw = hwnd.0 as isize;
        if !dialogs.iter().any(|dialog| dialog.hwnd == raw) {
            dialogs.push(ResourceDialogRegistration {
                hwnd: raw,
                pretranslate_message,
            });
        }
    });
}

pub fn unregister_resource_dialog(hwnd: HWND) {
    RESOURCE_DIALOGS.with(|dialogs| {
        dialogs
            .borrow_mut()
            .retain(|dialog| dialog.hwnd != hwnd.0 as isize);
    });
    DEFERRED_DIALOG_MESSAGES.with(|queue| {
        queue
            .borrow_mut()
            .retain(|message| message.0 != hwnd.0 as isize);
    });
}

pub unsafe fn dispatch_resource_dialog_message(msg: &MSG) -> bool {
    let dialogs = RESOURCE_DIALOGS.with(|dialogs| {
        let mut dialogs = dialogs.borrow_mut();
        dialogs.retain(|dialog| unsafe { IsWindow(Some(HWND(dialog.hwnd as *mut _))).as_bool() });
        dialogs.clone()
    });

    dialogs.into_iter().any(|dialog| unsafe {
        let hwnd = HWND(dialog.hwnd as *mut _);
        (dialog.pretranslate_message)(hwnd, msg) || IsDialogMessageW(hwnd, msg).as_bool()
    })
}

pub unsafe fn center_dialog_on_monitor(hwnd: HWND, parent: HWND) {
    unsafe {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }
        let monitor = MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            }
        };
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let x = work.left + (work.right - work.left - width) / 2;
        let y = work.top + (work.bottom - work.top - height) / 2;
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

pub fn dialog_font_for_dpi(dpi: u32) -> HFONT {
    thread_local! {
        static CACHED: std::cell::RefCell<HashMap<u32, isize>> =
            std::cell::RefCell::new(HashMap::new());
    }
    let dpi = if dpi > 0 { dpi } else { crate::dpi::BASE_DPI };
    CACHED.with(|cache| {
        if let Some(&cur) = cache.borrow().get(&dpi) {
            return HFONT(cur as *mut _);
        }
        let height = crate::dpi::scale(-12, dpi);
        let hfont = unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                w!("맑은 고딕"),
            )
        };
        if hfont.0.is_null() {
            let stock = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
            return HFONT(stock.0 as *mut _);
        }
        cache.borrow_mut().insert(dpi, hfont.0 as isize);
        hfont
    })
}

fn client_size_to_window_size(
    width: i32,
    height: i32,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    dpi: u32,
) -> (i32, i32) {
    let w = crate::dpi::scale(width, dpi);
    let h = crate::dpi::scale(height, dpi);
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    let ok = unsafe { AdjustWindowRectExForDpi(&mut rect, style, false, ex_style, dpi).is_ok() };
    if ok {
        (rect.right - rect.left, rect.bottom - rect.top)
    } else {
        (w, h)
    }
}

pub fn design_to_window_size(hwnd: HWND, design_w: i32, design_h: i32) -> (i32, i32) {
    let dpi = crate::dpi::dpi_for_window(hwnd);
    let (style_val, ex_val) = unsafe {
        (
            GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
        )
    };
    client_size_to_window_size(
        design_w,
        design_h,
        WINDOW_STYLE(style_val),
        WINDOW_EX_STYLE(ex_val),
        dpi,
    )
}

struct DpiRescaleContext {
    parent: HWND,
    old_dpi: u32,
    new_dpi: u32,
    font: HFONT,
}

#[inline]
fn scale_between_dpi(value: i32, old_dpi: u32, new_dpi: u32) -> i32 {
    ((value as i64) * (new_dpi as i64) / (old_dpi as i64)) as i32
}

unsafe extern "system" fn rescale_child_for_dpi(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &*(lparam.0 as *const DpiRescaleContext) };

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return TRUE;
    }

    let mut top_left = POINT {
        x: rect.left,
        y: rect.top,
    };
    let mut bottom_right = POINT {
        x: rect.right,
        y: rect.bottom,
    };
    unsafe {
        let _ = ScreenToClient(ctx.parent, &mut top_left);
        let _ = ScreenToClient(ctx.parent, &mut bottom_right);
    }

    let x = scale_between_dpi(top_left.x, ctx.old_dpi, ctx.new_dpi);
    let y = scale_between_dpi(top_left.y, ctx.old_dpi, ctx.new_dpi);
    let w = scale_between_dpi(bottom_right.x - top_left.x, ctx.old_dpi, ctx.new_dpi).max(1);
    let h = scale_between_dpi(bottom_right.y - top_left.y, ctx.old_dpi, ctx.new_dpi).max(1);

    unsafe {
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(ctx.font.0 as usize)),
            Some(LPARAM(1)),
        );
    }

    TRUE
}

pub(super) fn rescale_dialog_children_for_dpi(hwnd: HWND, old_dpi: u32, new_dpi: u32) {
    if old_dpi == 0 || new_dpi == 0 || old_dpi == new_dpi {
        return;
    }

    let ctx = DpiRescaleContext {
        parent: hwnd,
        old_dpi,
        new_dpi,
        font: dialog_font_for_dpi(new_dpi),
    };

    unsafe {
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(rescale_child_for_dpi),
            LPARAM((&ctx as *const DpiRescaleContext) as isize),
        );
    }
}

pub unsafe fn show_dialog_window(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
    }
}

pub fn set_window_text(hwnd: HWND, text: &str) -> Result<()> {
    unsafe { SetWindowTextW(hwnd, &HSTRING::from(text)) }
}

pub fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buffer = vec![0; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buffer);
        String::from_utf16_lossy(&buffer[..copied as usize])
    }
}

pub fn set_dlg_item_text(hwnd: HWND, ctrl_id: u16, text: &str) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), ctrl_id as i32)
            && !control.is_invalid()
        {
            let _ = set_window_text(control, text);
        }
    }
}

pub fn get_dlg_item_text(hwnd: HWND, ctrl_id: u16) -> String {
    unsafe {
        let Ok(control) = GetDlgItem(Some(hwnd), ctrl_id as i32) else {
            return String::new();
        };
        if control.is_invalid() {
            return String::new();
        }
        get_window_text(control)
    }
}

pub fn listbox_add_item(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    unsafe {
        let _ = SendMessageW(
            hwnd,
            LB_ADDSTRING,
            Some(WPARAM(0)),
            Some(LPARAM(wide.as_ptr() as isize)),
        );
    }
}

pub fn listbox_reset(hwnd: HWND) {
    unsafe {
        let _ = SendMessageW(hwnd, LB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
    }
}

pub fn listbox_get_sel(hwnd: HWND) -> i32 {
    unsafe { SendMessageW(hwnd, LB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0 as i32 }
}

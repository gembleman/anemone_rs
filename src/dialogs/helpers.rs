use crate::translation::{Language, lang_utils};
use crate::win32::to_wide;
use std::collections::VecDeque;
use windows_core::{Error, HRESULT};
use windows_sys::Win32::{
    Foundation::{E_FAIL, HWND, POINT, RECT},
    Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, UpdateWindow,
    },
    UI::Controls::{TCHITTESTINFO, TCM_HITTEST},
    UI::HiDpi::AdjustWindowRectExForDpi,
    UI::Input::KeyboardAndMouse::ReleaseCapture,
    UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    UI::WindowsAndMessaging::*,
};
type Result<T> = windows_core::Result<T>;

pub fn show_error_message(owner: HWND, title: &str, message: &str) {
    let t = to_wide(title);
    let m = to_wide(message);
    unsafe {
        MessageBoxW(owner, m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

struct Deferred {
    hwnd: isize,
    msg: u32,
    wparam: usize,
    lparam: isize,
    suggested_rect: Option<RECT>,
}
type PretranslateFn = unsafe fn(HWND, &MSG) -> bool;
type ResourceDialog = (HWND, PretranslateFn);
thread_local! {
    static DEFERRED_DIALOG_MESSAGES: std::cell::RefCell<VecDeque<Deferred>> = const { std::cell::RefCell::new(VecDeque::new()) };
    static RESOURCE_DIALOGS: std::cell::RefCell<Vec<ResourceDialog>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub unsafe fn defer_dialog_message(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) {
    push_deferred(Deferred {
        hwnd: hwnd as isize,
        msg,
        wparam,
        lparam,
        suggested_rect: None,
    });
}
fn push_deferred(message: Deferred) {
    DEFERRED_DIALOG_MESSAGES.with(|q| q.borrow_mut().push_back(message));
}
pub fn flush_deferred_dialog_messages(hwnd: HWND) {
    let raw = hwnd as isize;
    let pending = DEFERRED_DIALOG_MESSAGES.with(|q| {
        let mut q = q.borrow_mut();
        let mut out = Vec::new();
        let mut keep = VecDeque::new();
        while let Some(v) = q.pop_front() {
            if v.hwnd == raw {
                out.push(v)
            } else {
                keep.push_back(v)
            }
        }
        *q = keep;
        out
    });
    for message in pending {
        unsafe {
            match message.suggested_rect {
                Some(rect) => {
                    SendMessageW(
                        hwnd,
                        message.msg,
                        message.wparam,
                        (&rect as *const RECT) as isize,
                    );
                }
                None => {
                    PostMessageW(hwnd, message.msg, message.wparam, message.lparam);
                }
            }
        }
    }
}
pub unsafe fn defer_dialog_dpi_change(hwnd: HWND, wparam: usize, lparam: isize) {
    let suggested_rect = unsafe { (lparam as *const RECT).as_ref() }.copied();
    push_deferred(Deferred {
        hwnd: hwnd as isize,
        msg: WM_DPICHANGED,
        wparam,
        lparam: 0,
        suggested_rect,
    });
}

pub fn register_resource_dialog(hwnd: HWND, pretranslate_message: PretranslateFn) {
    RESOURCE_DIALOGS.with(|v| v.borrow_mut().push((hwnd, pretranslate_message)));
}
pub fn unregister_resource_dialog(hwnd: HWND) {
    RESOURCE_DIALOGS.with(|v| v.borrow_mut().retain(|(h, _)| *h != hwnd));
    flush_deferred_dialog_messages(hwnd);
}
pub unsafe fn dispatch_resource_dialog_message(msg: &MSG) -> bool {
    let dialogs = RESOURCE_DIALOGS.with(|v| v.borrow().clone());
    dialogs
        .into_iter()
        .any(|(hwnd, f)| unsafe { f(hwnd, msg) || IsDialogMessageW(hwnd, msg) != 0 })
}

pub unsafe fn begin_client_drag(hwnd: HWND) {
    unsafe {
        let _ = ReleaseCapture();
        SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
    }
}

unsafe extern "system" fn tab_client_drag_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    subclass_id: usize,
    _ref_data: usize,
) -> isize {
    unsafe {
        match msg {
            WM_LBUTTONDOWN => {
                let mut hit = TCHITTESTINFO {
                    pt: POINT {
                        x: (lparam & 0xFFFF) as i16 as i32,
                        y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
                    },
                    flags: 0,
                };
                if SendMessageW(
                    hwnd,
                    TCM_HITTEST,
                    0,
                    &mut hit as *mut TCHITTESTINFO as isize,
                ) >= 0
                {
                    return DefSubclassProc(hwnd, msg, wparam, lparam);
                }
                let parent = GetParent(hwnd);
                if parent.is_null() {
                    return DefSubclassProc(hwnd, msg, wparam, lparam);
                }
                begin_client_drag(parent);
                0
            }
            WM_NCDESTROY => {
                let _ =
                    RemoveWindowSubclass(hwnd, Some(tab_client_drag_subclass_proc), subclass_id);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

pub fn enable_tab_client_drag(tab: HWND, subclass_id: usize) {
    unsafe {
        if SetWindowSubclass(tab, Some(tab_client_drag_subclass_proc), subclass_id, 0) == 0 {
            tracing::warn!("탭 여백 드래그 subclass 설치 실패");
        }
    }
}

fn centered_within(owner: RECT, width: i32, height: i32, work: RECT) -> (i32, i32) {
    let x = owner.left + (owner.right - owner.left - width) / 2;
    let y = owner.top + (owner.bottom - owner.top - height) / 2;
    (
        x.min(work.right - width).max(work.left),
        y.min(work.bottom - height).max(work.top),
    )
}

pub unsafe fn center_dialog_on_monitor(hwnd: HWND, parent: HWND) {
    let mut r = RECT::default();
    let mut p = RECT::default();
    unsafe {
        if GetWindowRect(hwnd, &mut r) == 0 || GetWindowRect(parent, &mut p) == 0 {
            return;
        }
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST);
        let work = if GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rcWork
        } else {
            p
        };
        let (x, y) = centered_within(p, w, h, work);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn window_size_for_client(design_w: i32, design_h: i32, dpi: u32) -> (i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: crate::dpi::scale(design_w, dpi),
        bottom: crate::dpi::scale(design_h, dpi),
    };
    unsafe {
        AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, 0, 0, dpi);
    }
    (r.right - r.left, r.bottom - r.top)
}

pub fn design_to_window_size(hwnd: HWND, design_w: i32, design_h: i32) -> (i32, i32) {
    window_size_for_client(design_w, design_h, crate::dpi::dpi_for_window(hwnd))
}
pub fn rescale_dialog_children_for_dpi(_hwnd: HWND, _old_dpi: u32, _new_dpi: u32) {}
pub unsafe fn show_dialog_window(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
    }
}

fn failed() -> Error {
    Error::new(HRESULT(0x80004005u32 as i32), "Win32 operation failed")
}
pub(crate) fn get_dialog_control(hwnd: HWND, id: u16, dialog: &str) -> Result<HWND> {
    let control = unsafe { GetDlgItem(hwnd, id as i32) };
    if control.is_null() {
        Err(Error::new(
            HRESULT(E_FAIL),
            format!("{dialog} 컨트롤 ID {id}를 찾을 수 없습니다"),
        ))
    } else {
        Ok(control)
    }
}

pub fn set_window_text(hwnd: HWND, text: &str) -> Result<()> {
    let w = to_wide(text);
    if unsafe { SetWindowTextW(hwnd, w.as_ptr()) } == 0 {
        Err(failed())
    } else {
        Ok(())
    }
}
pub fn get_window_text(hwnd: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(hwnd);
        if n <= 0 {
            return String::new();
        }
        let mut b = vec![0u16; n as usize + 1];
        let n = GetWindowTextW(hwnd, b.as_mut_ptr(), b.len() as i32);
        String::from_utf16_lossy(&b[..n.max(0) as usize])
    }
}
pub fn set_dlg_item_text(hwnd: HWND, ctrl_id: u16, text: &str) {
    let _ = set_window_text(unsafe { GetDlgItem(hwnd, ctrl_id as i32) }, text);
}
pub fn get_dlg_item_text(hwnd: HWND, ctrl_id: u16) -> String {
    get_window_text(unsafe { GetDlgItem(hwnd, ctrl_id as i32) })
}
pub(crate) fn combobox_input_text(combo: HWND, notify_code: u32) -> String {
    if notify_code == CBN_SELCHANGE {
        unsafe {
            let selected = SendMessageW(combo, CB_GETCURSEL, 0, 0);
            if selected >= 0 {
                let length = SendMessageW(combo, CB_GETLBTEXTLEN, selected as usize, 0);
                if length >= 0 {
                    let mut buffer = vec![0u16; length as usize + 1];
                    let copied = SendMessageW(
                        combo,
                        CB_GETLBTEXT,
                        selected as usize,
                        buffer.as_mut_ptr() as isize,
                    );
                    if copied >= 0 {
                        return String::from_utf16_lossy(&buffer[..copied as usize]);
                    }
                }
            }
        }
    }
    get_window_text(combo)
}
pub(crate) fn combobox_add_item(hwnd: HWND, text: &str) {
    let wide = to_wide(text);
    unsafe {
        let _ = SendMessageW(hwnd, CB_ADDSTRING, 0, wide.as_ptr() as isize);
    }
}
pub(crate) fn combobox_reset_items<'a>(hwnd: HWND, items: impl IntoIterator<Item = &'a str>) {
    unsafe {
        let _ = SendMessageW(hwnd, CB_RESETCONTENT, 0, 0);
    }
    for item in items {
        combobox_add_item(hwnd, item);
    }
}
pub(crate) fn combobox_select_item(hwnd: HWND, selected: usize) {
    unsafe {
        let _ = SendMessageW(hwnd, CB_SETCURSEL, selected, 0);
    }
}
pub(crate) fn combobox_reset_languages(hwnd: HWND, languages: &[Language]) {
    combobox_reset_items(
        hwnd,
        languages.iter().copied().map(lang_utils::to_korean_name),
    );
}
pub fn listbox_add_item(hwnd: HWND, text: &str) {
    let w = to_wide(text);
    unsafe {
        SendMessageW(hwnd, LB_ADDSTRING, 0, w.as_ptr() as isize);
    }
}
pub fn listbox_reset(hwnd: HWND) {
    unsafe {
        SendMessageW(hwnd, LB_RESETCONTENT, 0, 0);
    }
}
pub fn listbox_get_sel(hwnd: HWND) -> i32 {
    unsafe { SendMessageW(hwnd, LB_GETCURSEL, 0, 0) as i32 }
}

#[cfg(test)]
#[path = "../../tests/unit/dialogs/helpers.rs"]
mod tests;

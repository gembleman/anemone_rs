use std::cell::RefCell;
use std::mem::zeroed;

use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::Controls::Dialogs::*, UI::Controls::*, UI::WindowsAndMessaging::*,
};

use super::TBM_GETPOS;

const COLOR_RED_EDIT: u16 = 0x2C2;
const COLOR_GREEN_EDIT: u16 = 0x2C3;
const COLOR_BLUE_EDIT: u16 = 0x2C4;

const IDC_ALPHA_TRACKBAR: u16 = 10001;
const IDC_ALPHA_EDIT: u16 = 10002;

#[derive(Debug, Clone, Copy)]
pub struct ColorResult {
    pub argb: u32,
}

impl ColorResult {
    pub fn from_colorref(colorref: u32, alpha: u8) -> Self {
        let r = (colorref & 0xFF) as u8;
        let g = ((colorref >> 8) & 0xFF) as u8;
        let b = ((colorref >> 16) & 0xFF) as u8;
        Self {
            argb: ((alpha as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32),
        }
    }
}

pub type ColorChangeCallback = Box<dyn Fn(u32)>;

pub struct ColorDialogConfig {
    pub initial_color: u32,
    pub on_color_change: Option<ColorChangeCallback>,
    pub no_activate: bool,
    pub show_alpha: bool,
}

impl Default for ColorDialogConfig {
    fn default() -> Self {
        Self {
            initial_color: 0xFF000000,
            on_color_change: None,
            no_activate: true,
            show_alpha: true,
        }
    }
}

struct HookContext {
    alpha: i32,
    callback: Option<ColorChangeCallback>,
    no_activate: bool,
    show_alpha: bool,
}

thread_local! {
    static HOOK_CONTEXT: RefCell<Option<HookContext>> = const { RefCell::new(None) };
    static CUSTOM_COLORS: RefCell<[COLORREF; 16]> = const { RefCell::new([0xFFFFFF; 16]) };
}

struct AlphaLayout {
    trackbar: RECT,
    edit: RECT,
    label: RECT,
    client_width: i32,
}

fn alpha_layout(content: RECT, scale: impl Fn(i32) -> i32) -> AlphaLayout {
    let gap = scale(6);
    let spacing = scale(3);
    let column_left = content.right + gap;
    let column_width = scale(60);
    let centered = |width: i32, top: i32, bottom: i32| {
        let left = column_left + (column_width - width) / 2;
        RECT {
            left,
            top,
            right: left + width,
            bottom,
        }
    };
    let label = centered(column_width, content.bottom - scale(15), content.bottom);
    let edit_bottom = label.top - spacing;
    let edit = centered(scale(25), edit_bottom - scale(18), edit_bottom);
    let trackbar = centered(scale(25), content.top, edit.top - spacing);
    AlphaLayout {
        trackbar,
        edit,
        label,
        client_width: column_left + column_width + gap,
    }
}

fn visible_children_extent(parent: HWND) -> Option<RECT> {
    let mut extent: Option<RECT> = None;
    unsafe {
        let mut child = GetWindow(parent, GW_CHILD);
        while !child.is_null() {
            let style = GetWindowLongW(child, GWL_STYLE) as u32;
            let mut rect: RECT = zeroed();
            if style & WS_VISIBLE != 0 && GetWindowRect(child, &mut rect) != 0 {
                let mut origin = POINT {
                    x: rect.left,
                    y: rect.top,
                };
                let _ = ScreenToClient(parent, &mut origin);
                let rect = RECT {
                    left: origin.x,
                    top: origin.y,
                    right: origin.x + rect.right - rect.left,
                    bottom: origin.y + rect.bottom - rect.top,
                };
                extent = Some(extent.map_or(rect, |all| RECT {
                    left: all.left.min(rect.left),
                    top: all.top.min(rect.top),
                    right: all.right.max(rect.right),
                    bottom: all.bottom.max(rect.bottom),
                }));
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    extent
}

pub struct ColorDialog;

impl ColorDialog {
    pub fn show(hwnd: HWND, config: ColorDialogConfig) -> Option<ColorResult> {
        unsafe { Self::show_impl(hwnd, config) }
    }

    unsafe fn show_impl(hwnd: HWND, config: ColorDialogConfig) -> Option<ColorResult> {
        unsafe {
            let alpha = ((config.initial_color >> 24) & 0xFF) as i32;
            let r = ((config.initial_color >> 16) & 0xFF) as u8;
            let g = ((config.initial_color >> 8) & 0xFF) as u8;
            let b = (config.initial_color & 0xFF) as u8;
            let initial_colorref = ((b as u32) << 16) | ((g as u32) << 8) | (r as u32);

            HOOK_CONTEXT.with(|ctx| {
                if let Ok(mut guard) = ctx.try_borrow_mut() {
                    *guard = Some(HookContext {
                        alpha,
                        callback: config.on_color_change,
                        no_activate: config.no_activate,
                        show_alpha: config.show_alpha,
                    });
                }
            });

            let mut custom_colors =
                CUSTOM_COLORS.with(|c| c.try_borrow().map_or([0xFFFFFF; 16], |g| *g));

            let mut cc: CHOOSECOLORW = zeroed();
            cc.lStructSize = size_of::<CHOOSECOLORW>() as u32;
            cc.hwndOwner = hwnd;
            cc.lpCustColors = custom_colors.as_mut_ptr();
            cc.rgbResult = initial_colorref;
            cc.lCustData = alpha as isize;
            cc.Flags = CC_FULLOPEN | CC_RGBINIT | CC_ENABLEHOOK;
            cc.lpfnHook = Some(Self::hook_proc);

            let result = ChooseColorW(&mut cc);

            CUSTOM_COLORS.with(|c| {
                if let Ok(mut guard) = c.try_borrow_mut() {
                    *guard = custom_colors;
                }
            });

            let final_alpha = HOOK_CONTEXT.with(|ctx| {
                ctx.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|c| c.alpha as u8))
                    .unwrap_or(alpha as u8)
            });

            HOOK_CONTEXT.with(|ctx| {
                if let Ok(mut guard) = ctx.try_borrow_mut() {
                    *guard = None;
                }
            });

            if result != 0 {
                Some(ColorResult::from_colorref(cc.rgbResult, final_alpha))
            } else {
                None
            }
        }
    }

    fn scale_for_dpi(value: i32, hwnd: HWND) -> i32 {
        crate::dpi::scale_for_window(value, hwnd)
    }

    fn read_dialog_argb(hdlg: HWND) -> u32 {
        unsafe {
            let alpha = HOOK_CONTEXT.with(|ctx| {
                ctx.try_borrow()
                    .ok()
                    .and_then(|guard| guard.as_ref().map(|context| context.alpha as u32))
                    .unwrap_or(255)
            });

            let channel = |id: u16| -> u32 {
                let mut buf = [0u16; 32];
                let length = GetDlgItemTextW(hdlg, id as i32, buf.as_mut_ptr(), buf.len() as i32);
                String::from_utf16_lossy(&buf[..length as usize])
                    .parse()
                    .unwrap_or(0)
            };
            let r = channel(COLOR_RED_EDIT);
            let g = channel(COLOR_GREEN_EDIT);
            let b = channel(COLOR_BLUE_EDIT);

            ((alpha & 0xFF) << 24) | ((r & 0xFF) << 16) | ((g & 0xFF) << 8) | (b & 0xFF)
        }
    }

    fn notify_color_change(hdlg: HWND) {
        let color = Self::read_dialog_argb(hdlg);
        HOOK_CONTEXT.with(|ctx| {
            if let Ok(guard) = ctx.try_borrow()
                && let Some(ref context) = *guard
                && let Some(ref callback) = context.callback
            {
                callback(color);
            }
        });
    }

    unsafe fn handle_init_dialog(hdlg: HWND) -> usize {
        unsafe {
            let (no_activate, show_alpha) = HOOK_CONTEXT.with(|ctx| {
                ctx.try_borrow()
                    .ok()
                    .and_then(|guard| {
                        guard
                            .as_ref()
                            .map(|context| (context.no_activate, context.show_alpha))
                    })
                    .unwrap_or((true, true))
            });

            if no_activate {
                let ex_style = GetWindowLongW(hdlg, GWL_EXSTYLE);
                SetWindowLongW(hdlg, GWL_EXSTYLE, ex_style | WS_EX_NOACTIVATE as i32);
            }

            if !show_alpha {
                return 1;
            }

            let Some(content) = visible_children_extent(hdlg) else {
                return 1;
            };
            let layout = alpha_layout(content, |value| Self::scale_for_dpi(value, hdlg));

            let mut rect: RECT = zeroed();
            let mut client: RECT = zeroed();
            let _ = GetWindowRect(hdlg, &mut rect);
            let _ = GetClientRect(hdlg, &mut client);
            let extra_width = (layout.client_width - client.right).max(0);
            let _ = SetWindowPos(
                hdlg,
                std::ptr::null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left + extra_width,
                rect.bottom - rect.top,
                SWP_NOZORDER,
            );

            let hfont = GetStockObject(DEFAULT_GUI_FONT);
            let hinst = GetModuleHandleW(std::ptr::null());

            let trackbar = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                crate::win32::to_wide("msctls_trackbar32").as_ptr(),
                crate::win32::to_wide("").as_ptr(),
                TBS_VERT | TBS_BOTH | TBS_NOTICKS | WS_CHILD | WS_VISIBLE | WS_TABSTOP,
                layout.trackbar.left,
                layout.trackbar.top,
                layout.trackbar.right - layout.trackbar.left,
                layout.trackbar.bottom - layout.trackbar.top,
                hdlg,
                IDC_ALPHA_TRACKBAR as usize as *mut _,
                hinst,
                std::ptr::null(),
            );

            let label = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                crate::win32::to_wide("STATIC").as_ptr(),
                crate::win32::to_wide("불투명도").as_ptr(),
                WS_CHILD | WS_VISIBLE | 0x1,
                layout.label.left,
                layout.label.top,
                layout.label.right - layout.label.left,
                layout.label.bottom - layout.label.top,
                hdlg,
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );

            let edit = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                crate::win32::to_wide("EDIT").as_ptr(),
                crate::win32::to_wide("").as_ptr(),
                ES_CENTER as u32
                    | ES_AUTOHSCROLL as u32
                    | WS_CHILD
                    | WS_VISIBLE
                    | WS_BORDER
                    | WS_TABSTOP,
                layout.edit.left,
                layout.edit.top,
                layout.edit.right - layout.edit.left,
                layout.edit.bottom - layout.edit.top,
                hdlg,
                IDC_ALPHA_EDIT as usize as *mut _,
                hinst,
                std::ptr::null(),
            );

            let initial_alpha = HOOK_CONTEXT.with(|ctx| {
                ctx.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|c| c.alpha))
                    .unwrap_or(255)
            });

            let _ = SendDlgItemMessageW(
                hdlg,
                IDC_ALPHA_TRACKBAR as i32,
                TBM_SETRANGE,
                1,
                (255 << 16) as isize,
            );

            let _ = SendDlgItemMessageW(
                hdlg,
                IDC_ALPHA_TRACKBAR as i32,
                TBM_SETPOS,
                1,
                initial_alpha as isize,
            );

            let alpha = crate::win32::to_wide(&initial_alpha.to_string());
            let _ = SetDlgItemTextW(hdlg, IDC_ALPHA_EDIT as i32, alpha.as_ptr());

            if !trackbar.is_null() {
                let _ = SendMessageW(trackbar, WM_SETFONT, hfont as usize, 0);
            }
            if !label.is_null() {
                let _ = SendMessageW(label, WM_SETFONT, hfont as usize, 0);
            }
            if !edit.is_null() {
                let _ = SendMessageW(edit, WM_SETFONT, hfont as usize, 0);
            }

            1
        }
    }

    unsafe fn handle_alpha_scroll(hdlg: HWND, wparam: WPARAM) -> usize {
        unsafe {
            let code = (wparam & 0xFFFF) as u32;
            let alpha = match super::trackbar_thumb_position(code, wparam) {
                Some(alpha) => alpha,
                None => match code {
                    TB_LINEUP | TB_LINEDOWN | TB_PAGEUP | TB_PAGEDOWN | TB_TOP | TB_BOTTOM
                    | TB_ENDTRACK => {
                        SendDlgItemMessageW(hdlg, IDC_ALPHA_TRACKBAR as i32, TBM_GETPOS, 0, 0)
                            as i32
                    }
                    _ => return 0,
                },
            };

            let alpha_text = crate::win32::to_wide(&alpha.to_string());
            let _ = SetDlgItemTextW(hdlg, IDC_ALPHA_EDIT as i32, alpha_text.as_ptr());

            HOOK_CONTEXT.with(|ctx| {
                if let Ok(mut guard) = ctx.try_borrow_mut()
                    && let Some(ref mut c) = *guard
                {
                    c.alpha = alpha;
                }
            });

            Self::notify_color_change(hdlg);
            0
        }
    }

    unsafe fn handle_command(hdlg: HWND, wparam: WPARAM) -> usize {
        unsafe {
            let id = (wparam & 0xFFFF) as u16;
            let notification = ((wparam >> 16) & 0xFFFF) as u32;
            if id == IDC_ALPHA_EDIT && matches!(notification, EN_CHANGE | EN_KILLFOCUS) {
                let mut buffer = [0u16; 16];
                GetDlgItemTextW(
                    hdlg,
                    IDC_ALPHA_EDIT as i32,
                    buffer.as_mut_ptr(),
                    buffer.len() as i32,
                );
                let text = String::from_utf16_lossy(&buffer);
                if let Ok(value) = text.trim_end_matches('\0').parse::<i32>() {
                    let alpha = value.clamp(0, 255);
                    let _ = SendDlgItemMessageW(
                        hdlg,
                        IDC_ALPHA_TRACKBAR as i32,
                        TBM_SETPOS,
                        1,
                        alpha as isize,
                    );
                    HOOK_CONTEXT.with(|ctx| {
                        if let Ok(mut guard) = ctx.try_borrow_mut()
                            && let Some(ref mut context) = *guard
                        {
                            context.alpha = alpha;
                        }
                    });
                    if notification == EN_KILLFOCUS && value != alpha {
                        let value = crate::win32::to_wide(&alpha.to_string());
                        let _ = SetDlgItemTextW(hdlg, IDC_ALPHA_EDIT as i32, value.as_ptr());
                    }
                    Self::notify_color_change(hdlg);
                }
            } else if matches!(id, COLOR_RED_EDIT | COLOR_GREEN_EDIT | COLOR_BLUE_EDIT)
                && notification == EN_CHANGE
            {
                Self::notify_color_change(hdlg);
            }
            0
        }
    }

    unsafe fn handle_moving_or_sizing(hdlg: HWND, lparam: LPARAM) -> usize {
        unsafe {
            let prc = lparam as *mut RECT;
            if !prc.is_null() {
                let rc = &*prc;
                let _ = SetWindowPos(
                    hdlg,
                    std::ptr::null_mut(),
                    rc.left,
                    rc.top,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SWP_NOZORDER,
                );
            }
            0
        }
    }

    unsafe extern "system" fn hook_proc(
        hdlg: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> usize {
        unsafe {
            match msg {
                WM_INITDIALOG => Self::handle_init_dialog(hdlg),
                WM_HSCROLL | WM_VSCROLL => Self::handle_alpha_scroll(hdlg, wparam),
                WM_COMMAND => Self::handle_command(hdlg, wparam),
                WM_MOVING | WM_SIZING => Self::handle_moving_or_sizing(hdlg, lparam),
                _ => 0,
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/dialogs/color.rs"]
mod tests;

use std::collections::HashMap;

use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::Controls::*,
        UI::HiDpi::AdjustWindowRectExForDpi, UI::WindowsAndMessaging::*,
    },
    core::*,
};

use crate::util::to_wide;

thread_local! {
    static DIALOG_APPLIED_DPI: std::cell::RefCell<HashMap<isize, u32>> =
        std::cell::RefCell::new(HashMap::new());
}

pub fn dialog_font() -> HFONT {
    dialog_font_for_dpi(crate::dpi::dpi_for_window(HWND::default()))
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
            let face = to_wide("맑은 고딕");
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
                PCWSTR(face.as_ptr()),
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

fn remember_dialog_dpi(hwnd: HWND, dpi: u32) {
    let dpi = if dpi > 0 { dpi } else { crate::dpi::BASE_DPI };
    DIALOG_APPLIED_DPI.with(|m| {
        m.borrow_mut().insert(hwnd.0 as isize, dpi);
    });
}

fn take_remembered_dialog_dpi(hwnd: HWND) {
    DIALOG_APPLIED_DPI.with(|m| {
        m.borrow_mut().remove(&(hwnd.0 as isize));
    });
}

fn remembered_dialog_dpi(hwnd: HWND) -> u32 {
    DIALOG_APPLIED_DPI.with(|m| {
        m.borrow()
            .get(&(hwnd.0 as isize))
            .copied()
            .unwrap_or_else(|| crate::dpi::dpi_for_window(hwnd))
    })
}

pub unsafe fn register_dialog_class(
    class_name: PCWSTR,
    wndproc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance.into(),
            hIcon: LoadIconW(None, IDI_APPLICATION)?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as *mut _),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: class_name,
            hIconSm: HICON::default(),
        };

        let atom = RegisterClassExW(&wc);
        if atom == 0 {
            let err = GetLastError();
            if err != ERROR_CLASS_ALREADY_EXISTS {
                return Err(Error::from_hresult(HRESULT::from_win32(err.0)));
            }
        }

        Ok(())
    }
}

pub struct DialogWindowOptions {
    pub class_name: PCWSTR,
    pub title: PCWSTR,
    pub width: i32,
    pub height: i32,
    pub parent: HWND,
    pub extra_style: WINDOW_STYLE,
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

fn rescale_dialog_children_for_dpi(hwnd: HWND, old_dpi: u32, new_dpi: u32) {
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

pub unsafe fn create_dialog_window(opts: &DialogWindowOptions) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;

        let dpi = crate::dpi::dpi_for_window(opts.parent);
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | opts.extra_style;
        let (w, h) =
            client_size_to_window_size(opts.width, opts.height, style, WS_EX_TOOLWINDOW, dpi);

        let monitor = MonitorFromWindow(opts.parent, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(monitor, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            }
        };
        let x = work.left + (work.right - work.left - w) / 2;
        let y = work.top + (work.bottom - work.top - h) / 2;

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            opts.class_name,
            opts.title,
            style,
            x,
            y,
            w,
            h,
            Some(opts.parent),
            None,
            Some(instance.into()),
            None,
        )?;

        Ok(hwnd)
    }
}

pub unsafe fn create_dialog_window_centered_on_parent(opts: &DialogWindowOptions) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;

        let dpi = crate::dpi::dpi_for_window(opts.parent);
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU | opts.extra_style;
        let (w, h) =
            client_size_to_window_size(opts.width, opts.height, style, WS_EX_TOOLWINDOW, dpi);

        let mut parent_rect = RECT::default();
        let _ = GetWindowRect(opts.parent, &mut parent_rect);
        let x = parent_rect.left + (parent_rect.right - parent_rect.left - w) / 2;
        let y = parent_rect.top + (parent_rect.bottom - parent_rect.top - h) / 2;

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            opts.class_name,
            opts.title,
            style,
            x,
            y,
            w,
            h,
            Some(opts.parent),
            None,
            Some(instance.into()),
            None,
        )?;

        Ok(hwnd)
    }
}

pub unsafe fn show_dialog_window(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = UpdateWindow(hwnd);
    }
}

struct ChildSpec {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
}

unsafe fn create_child(
    parent: HWND,
    class: PCWSTR,
    text: PCWSTR,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
    spec: ChildSpec,
) -> Result<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(None)?;

        let dpi = crate::dpi::dpi_for_window(parent);
        let sx = crate::dpi::scale(spec.x, dpi);
        let sy = crate::dpi::scale(spec.y, dpi);
        let sw = crate::dpi::scale(spec.w, dpi);
        let sh = crate::dpi::scale(spec.h, dpi);

        let hwnd = CreateWindowExW(
            ex_style,
            class,
            text,
            style,
            sx,
            sy,
            sw,
            sh,
            Some(parent),
            Some(HMENU(spec.id as isize as *mut _)),
            Some(hinst.into()),
            None,
        )?;

        let hfont = dialog_font();
        let _ = SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(hfont.0 as usize)),
            Some(LPARAM(0)),
        );

        Ok(hwnd)
    }
}

pub unsafe fn create_group_box(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &str,
) -> Result<HWND> {
    let text_wide = to_wide(text);
    unsafe {
        create_child(
            parent,
            w!("BUTTON"),
            PCWSTR(text_wide.as_ptr()),
            WINDOW_STYLE(BS_GROUPBOX as u32 | WS_CHILD.0 | WS_VISIBLE.0),
            WINDOW_EX_STYLE::default(),
            ChildSpec { x, y, w, h, id: 0 },
        )
    }
}

pub unsafe fn create_label(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    text: &str,
) -> Result<HWND> {
    let text_wide = to_wide(text);
    unsafe {
        create_child(
            parent,
            w!("STATIC"),
            PCWSTR(text_wide.as_ptr()),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
            WINDOW_EX_STYLE::default(),
            ChildSpec { x, y, w, h, id },
        )
    }
}

pub unsafe fn create_button(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    text: &str,
) -> Result<HWND> {
    let text_wide = to_wide(text);
    unsafe {
        create_child(
            parent,
            w!("BUTTON"),
            PCWSTR(text_wide.as_ptr()),
            WINDOW_STYLE(BS_PUSHBUTTON as u32 | WS_CHILD.0 | WS_VISIBLE.0),
            WINDOW_EX_STYLE::default(),
            ChildSpec { x, y, w, h, id },
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn create_checkbox(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    text: &str,
    checked: bool,
) -> Result<HWND> {
    let text_wide = to_wide(text);
    unsafe {
        let hwnd = create_child(
            parent,
            w!("BUTTON"),
            PCWSTR(text_wide.as_ptr()),
            WINDOW_STYLE(BS_AUTOCHECKBOX as u32 | WS_CHILD.0 | WS_VISIBLE.0),
            WINDOW_EX_STYLE::default(),
            ChildSpec { x, y, w, h, id },
        )?;

        if checked {
            let _ = SendMessageW(
                hwnd,
                BM_SETCHECK,
                Some(WPARAM(BST_CHECKED.0 as usize)),
                Some(LPARAM(0)),
            );
        }

        Ok(hwnd)
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn create_radio(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    text: &str,
    checked: bool,
) -> Result<HWND> {
    let text_wide = to_wide(text);
    unsafe {
        let hwnd = create_child(
            parent,
            w!("BUTTON"),
            PCWSTR(text_wide.as_ptr()),
            WINDOW_STYLE(BS_AUTORADIOBUTTON as u32 | WS_CHILD.0 | WS_VISIBLE.0),
            WINDOW_EX_STYLE::default(),
            ChildSpec { x, y, w, h, id },
        )?;

        if checked {
            let _ = SendMessageW(
                hwnd,
                BM_SETCHECK,
                Some(WPARAM(BST_CHECKED.0 as usize)),
                Some(LPARAM(0)),
            );
        }

        Ok(hwnd)
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn create_combobox(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    items: &[&str],
    selected: usize,
) -> Result<HWND> {
    unsafe {
        let hwnd = create_child(
            parent,
            w!("COMBOBOX"),
            w!(""),
            WINDOW_STYLE(
                CBS_DROPDOWNLIST as u32
                    | CBS_HASSTRINGS as u32
                    | WS_CHILD.0
                    | WS_VISIBLE.0
                    | WS_VSCROLL.0,
            ),
            WINDOW_EX_STYLE::default(),
            ChildSpec { x, y, w, h, id },
        )?;

        for item in items {
            let item_wide = to_wide(item);
            let _ = SendMessageW(
                hwnd,
                CB_ADDSTRING,
                Some(WPARAM(0)),
                Some(LPARAM(item_wide.as_ptr() as isize)),
            );
        }

        let _ = SendMessageW(hwnd, CB_SETCURSEL, Some(WPARAM(selected)), Some(LPARAM(0)));

        Ok(hwnd)
    }
}

pub unsafe fn create_edit(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    text: &str,
) -> Result<HWND> {
    let text_wide = to_wide(text);
    unsafe {
        create_child(
            parent,
            w!("EDIT"),
            PCWSTR(text_wide.as_ptr()),
            WINDOW_STYLE(ES_AUTOHSCROLL as u32 | WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0),
            WS_EX_CLIENTEDGE,
            ChildSpec { x, y, w, h, id },
        )
    }
}

pub unsafe fn create_edit_numeric(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    text: &str,
) -> Result<HWND> {
    let text_wide = to_wide(text);
    unsafe {
        create_child(
            parent,
            w!("EDIT"),
            PCWSTR(text_wide.as_ptr()),
            WINDOW_STYLE(
                ES_AUTOHSCROLL as u32 | ES_NUMBER as u32 | WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0,
            ),
            WS_EX_CLIENTEDGE,
            ChildSpec { x, y, w, h, id },
        )
    }
}

pub unsafe fn create_multiline_edit(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    text: &str,
) -> Result<HWND> {
    let text_wide = to_wide(text);
    unsafe {
        create_child(
            parent,
            w!("EDIT"),
            PCWSTR(text_wide.as_ptr()),
            WINDOW_STYLE(
                ES_MULTILINE as u32
                    | ES_AUTOVSCROLL as u32
                    | ES_WANTRETURN as u32
                    | WS_CHILD.0
                    | WS_VISIBLE.0
                    | WS_VSCROLL.0
                    | WS_TABSTOP.0,
            ),
            WS_EX_CLIENTEDGE,
            ChildSpec { x, y, w, h, id },
        )
    }
}

pub unsafe fn create_listbox(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
) -> Result<HWND> {
    unsafe {
        create_child(
            parent,
            w!("LISTBOX"),
            w!(""),
            WINDOW_STYLE(
                LBS_NOTIFY as u32
                    | LBS_NOINTEGRALHEIGHT as u32
                    | WS_CHILD.0
                    | WS_VISIBLE.0
                    | WS_VSCROLL.0
                    | WS_TABSTOP.0,
            ),
            WS_EX_CLIENTEDGE,
            ChildSpec { x, y, w, h, id },
        )
    }
}

pub trait DialogControls {
    fn dialog_hwnd(&self) -> HWND;

    unsafe fn create_group_box(&self, x: i32, y: i32, w: i32, h: i32, text: &str) -> Result<HWND> {
        unsafe { create_group_box(self.dialog_hwnd(), x, y, w, h, text) }
    }

    unsafe fn create_label(&self, x: i32, y: i32, w: i32, h: i32, text: &str) -> Result<HWND> {
        unsafe { create_label(self.dialog_hwnd(), x, y, w, h, 0, text) }
    }

    unsafe fn create_label_with_id(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        text: &str,
    ) -> Result<HWND> {
        unsafe { create_label(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_button(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        text: &str,
    ) -> Result<HWND> {
        unsafe { create_button(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn create_checkbox(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        text: &str,
        checked: bool,
    ) -> Result<HWND> {
        unsafe { create_checkbox(self.dialog_hwnd(), x, y, w, h, id, text, checked) }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn create_radio(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        text: &str,
        checked: bool,
    ) -> Result<HWND> {
        unsafe { create_radio(self.dialog_hwnd(), x, y, w, h, id, text, checked) }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn create_combobox(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        items: &[&str],
        selected: usize,
    ) -> Result<HWND> {
        unsafe { create_combobox(self.dialog_hwnd(), x, y, w, h, id, items, selected) }
    }

    unsafe fn create_edit(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        text: &str,
    ) -> Result<HWND> {
        unsafe { create_edit(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_edit_numeric(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        text: &str,
    ) -> Result<HWND> {
        unsafe { create_edit_numeric(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_multiline_edit(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        text: &str,
    ) -> Result<HWND> {
        unsafe { create_multiline_edit(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_listbox(&self, x: i32, y: i32, w: i32, h: i32, id: u16) -> Result<HWND> {
        unsafe { create_listbox(self.dialog_hwnd(), x, y, w, h, id) }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn create_trackbar(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        min: i32,
        max: i32,
    ) -> Result<HWND> {
        unsafe { create_trackbar(self.dialog_hwnd(), x, y, w, h, id, min, max) }
    }

    unsafe fn create_tab_control(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        id: u16,
        tabs: &[&str],
    ) -> Result<HWND> {
        unsafe { create_tab_control(self.dialog_hwnd(), x, y, w, h, id, tabs) }
    }
}

pub trait Dialog: Sized + 'static {
    type Params;

    const CLASS_NAME: PCWSTR;
    const TITLE: PCWSTR;
    const WIDTH: i32;
    const HEIGHT: i32;
    const EXTRA_STYLE: WINDOW_STYLE;

    #[allow(clippy::type_complexity)]
    fn instance_slot() -> &'static std::thread::LocalKey<
        std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<Self>>>>,
    >;

    fn init(hwnd: HWND, parent: HWND, params: Self::Params) -> Self;

    fn create_controls(&mut self) -> Result<()>;

    fn handle_command(&mut self, id: u16, notify_code: u32);

    fn handle_message(&mut self, _msg: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        None
    }

    fn on_orphan_message(_msg: u32, _w: WPARAM, _l: LPARAM) {}

    fn use_parent_centered() -> bool {
        false
    }

    fn show(parent: HWND, params: Self::Params) -> Result<HWND> {
        let opts = DialogWindowOptions {
            class_name: Self::CLASS_NAME,
            title: Self::TITLE,
            width: Self::WIDTH,
            height: Self::HEIGHT,
            parent,
            extra_style: Self::EXTRA_STYLE,
        };

        let hwnd = unsafe {
            register_dialog_class(opts.class_name, Self::wndproc_thunk)?;
            if Self::use_parent_centered() {
                create_dialog_window_centered_on_parent(&opts)?
            } else {
                create_dialog_window(&opts)?
            }
        };

        let this = Self::init(hwnd, parent, params);
        let dialog = std::rc::Rc::new(std::cell::RefCell::new(this));

        Self::instance_slot().with(|cell| {
            *cell.borrow_mut() = Some(dialog.clone());
        });

        dialog.borrow_mut().create_controls()?;
        remember_dialog_dpi(hwnd, crate::dpi::dpi_for_window(hwnd));

        unsafe {
            show_dialog_window(hwnd);
        }

        Ok(hwnd)
    }

    unsafe extern "system" fn wndproc_thunk(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            let instance = Self::instance_slot().with(|cell| {
                let Ok(guard) = cell.try_borrow() else {
                    return None;
                };
                guard.clone()
            });

            if let Some(dialog) = instance {
                if let Ok(mut d) = dialog.try_borrow_mut()
                    && let Some(result) = d.handle_message(msg, wparam, lparam)
                {
                    return result;
                }

                match msg {
                    WM_DPICHANGED => {
                        let old_dpi = remembered_dialog_dpi(hwnd);
                        let new_dpi = (wparam.0 & 0xFFFF) as u32;
                        rescale_dialog_children_for_dpi(hwnd, old_dpi, new_dpi);
                        remember_dialog_dpi(hwnd, new_dpi);
                        if lparam.0 != 0 {
                            let rect = &*(lparam.0 as *const RECT);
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
                        return LRESULT(0);
                    }
                    WM_COMMAND => {
                        let id = (wparam.0 & 0xFFFF) as u16;
                        let notify_code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                        if let Ok(mut d) = dialog.try_borrow_mut() {
                            d.handle_command(id, notify_code);
                        }
                        return LRESULT(0);
                    }
                    WM_CLOSE => {
                        let _ = DestroyWindow(hwnd);
                        return LRESULT(0);
                    }
                    WM_DESTROY => {
                        take_remembered_dialog_dpi(hwnd);
                        Self::instance_slot().with(|cell| {
                            if let Ok(mut guard) = cell.try_borrow_mut() {
                                *guard = None;
                            }
                        });
                        return LRESULT(0);
                    }
                    WM_LBUTTONDOWN => {
                        let _ = SendMessageW(
                            hwnd,
                            WM_NCLBUTTONDOWN,
                            Some(WPARAM(HTCAPTION as usize)),
                            Some(LPARAM(0)),
                        );
                        return LRESULT(0);
                    }
                    _ => {
                        Self::on_orphan_message(msg, wparam, lparam);
                    }
                }
            } else {
                Self::on_orphan_message(msg, wparam, lparam);
            }

            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

#[macro_export]
macro_rules! define_dialog_instance {
    ($name:ident : $Dialog:ty) => {
        thread_local! {
            #[allow(non_upper_case_globals)]
            static $name: std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<$Dialog>>>>
                = const { std::cell::RefCell::new(None) };
        }
    };
}

pub unsafe fn create_tab_control(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    tabs: &[&str],
) -> Result<HWND> {
    unsafe {
        let hwnd = create_child(
            parent,
            w!("SysTabControl32"),
            w!(""),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPSIBLINGS.0),
            WINDOW_EX_STYLE::default(),
            ChildSpec { x, y, w, h, id },
        )?;

        for (i, tab_text) in tabs.iter().enumerate() {
            let mut text_wide = to_wide(tab_text);
            let item = TCITEMW {
                mask: TCIF_TEXT,
                pszText: PWSTR(text_wide.as_mut_ptr()),
                iImage: -1,
                ..Default::default()
            };
            let _ = SendMessageW(
                hwnd,
                TCM_INSERTITEMW,
                Some(WPARAM(i)),
                Some(LPARAM(&item as *const TCITEMW as isize)),
            );
        }

        Ok(hwnd)
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn create_trackbar(
    parent: HWND,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: u16,
    min: i32,
    max: i32,
) -> Result<HWND> {
    unsafe {
        let hwnd = create_child(
            parent,
            w!("msctls_trackbar32"),
            w!(""),
            WINDOW_STYLE(TBS_HORZ | TBS_NOTICKS | WS_CHILD.0 | WS_VISIBLE.0),
            WINDOW_EX_STYLE::default(),
            ChildSpec { x, y, w, h, id },
        )?;

        let packed = ((max & 0xFFFF) << 16) | (min & 0xFFFF);
        let _ = SendMessageW(
            hwnd,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(packed as isize)),
        );

        Ok(hwnd)
    }
}

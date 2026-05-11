use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::Controls::*,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

use crate::util::to_wide;

pub fn dialog_font() -> HFONT {
    thread_local! {
        static CACHED: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    }
    CACHED.with(|c| {
        let cur = c.get();
        if cur != 0 {
            return HFONT(cur as *mut _);
        }
        let height = crate::dpi::scale_font_for_system(-12);
        let hfont = unsafe {
            let face = to_wide("맑은 고딕");
            CreateFontW(
                height, 0, 0, 0,
                FW_NORMAL.0 as i32, 0, 0, 0,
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
        c.set(hfont.0 as isize);
        hfont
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

pub unsafe fn create_dialog_window(opts: &DialogWindowOptions) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;

        let dpi = crate::dpi::dpi_for_window(opts.parent);
        let w = crate::dpi::scale(opts.width, dpi);
        let h = crate::dpi::scale(opts.height, dpi);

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
            WS_POPUP | WS_CAPTION | WS_SYSMENU | opts.extra_style,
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

pub unsafe fn create_dialog_window_centered_on_parent(
    opts: &DialogWindowOptions,
) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;

        let dpi = crate::dpi::dpi_for_window(opts.parent);
        let w = crate::dpi::scale(opts.width, dpi);
        let h = crate::dpi::scale(opts.height, dpi);

        let mut parent_rect = RECT::default();
        let _ = GetWindowRect(opts.parent, &mut parent_rect);
        let x = parent_rect.left + (parent_rect.right - parent_rect.left - w) / 2;
        let y = parent_rect.top + (parent_rect.bottom - parent_rect.top - h) / 2;

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            opts.class_name,
            opts.title,
            WS_POPUP | WS_CAPTION | WS_SYSMENU | opts.extra_style,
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
                CBS_DROPDOWNLIST as u32 | CBS_HASSTRINGS as u32
                    | WS_CHILD.0 | WS_VISIBLE.0 | WS_VSCROLL.0,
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

        let _ = SendMessageW(
            hwnd,
            CB_SETCURSEL,
            Some(WPARAM(selected)),
            Some(LPARAM(0)),
        );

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
                ES_AUTOHSCROLL as u32 | ES_NUMBER as u32
                    | WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0,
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
                LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32
                    | WS_CHILD.0 | WS_VISIBLE.0 | WS_VSCROLL.0 | WS_TABSTOP.0,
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

    unsafe fn create_label_with_id(&self, x: i32, y: i32, w: i32, h: i32, id: u16, text: &str) -> Result<HWND> {
        unsafe { create_label(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_button(&self, x: i32, y: i32, w: i32, h: i32, id: u16, text: &str) -> Result<HWND> {
        unsafe { create_button(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_checkbox(&self, x: i32, y: i32, w: i32, h: i32, id: u16, text: &str, checked: bool) -> Result<HWND> {
        unsafe { create_checkbox(self.dialog_hwnd(), x, y, w, h, id, text, checked) }
    }

    unsafe fn create_radio(&self, x: i32, y: i32, w: i32, h: i32, id: u16, text: &str, checked: bool) -> Result<HWND> {
        unsafe { create_radio(self.dialog_hwnd(), x, y, w, h, id, text, checked) }
    }

    unsafe fn create_combobox(&self, x: i32, y: i32, w: i32, h: i32, id: u16, items: &[&str], selected: usize) -> Result<HWND> {
        unsafe { create_combobox(self.dialog_hwnd(), x, y, w, h, id, items, selected) }
    }

    unsafe fn create_edit(&self, x: i32, y: i32, w: i32, h: i32, id: u16, text: &str) -> Result<HWND> {
        unsafe { create_edit(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_edit_numeric(&self, x: i32, y: i32, w: i32, h: i32, id: u16, text: &str) -> Result<HWND> {
        unsafe { create_edit_numeric(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_multiline_edit(&self, x: i32, y: i32, w: i32, h: i32, id: u16, text: &str) -> Result<HWND> {
        unsafe { create_multiline_edit(self.dialog_hwnd(), x, y, w, h, id, text) }
    }

    unsafe fn create_listbox(&self, x: i32, y: i32, w: i32, h: i32, id: u16) -> Result<HWND> {
        unsafe { create_listbox(self.dialog_hwnd(), x, y, w, h, id) }
    }

    unsafe fn create_trackbar(&self, x: i32, y: i32, w: i32, h: i32, id: u16, min: i32, max: i32) -> Result<HWND> {
        unsafe { create_trackbar(self.dialog_hwnd(), x, y, w, h, id, min, max) }
    }

    unsafe fn create_tab_control(&self, x: i32, y: i32, w: i32, h: i32, id: u16, tabs: &[&str]) -> Result<HWND> {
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
    fn instance_slot()
        -> &'static std::thread::LocalKey<
            std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<Self>>>>,
        >;

    fn init(hwnd: HWND, parent: HWND, params: Self::Params) -> Self;

    fn create_controls(&mut self) -> Result<()>;

    fn handle_command(&mut self, id: u16, notify_code: u32);

    fn handle_message(&mut self, _msg: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        None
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
            create_dialog_window(&opts)?
        };

        let this = Self::init(hwnd, parent, params);
        let dialog = std::rc::Rc::new(std::cell::RefCell::new(this));

        Self::instance_slot().with(|cell| {
            *cell.borrow_mut() = Some(dialog.clone());
        });

        dialog.borrow_mut().create_controls()?;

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
                    _ => {}
                }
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

#[macro_export]
macro_rules! impl_dialog {
    (
        dialog: $Dialog:ident,
        instance: $INSTANCE:ident,
        class_name: $class_name:expr,
        title: $title:expr,
        width: $width:expr,
        height: $height:expr,
        extra_style: $extra_style:expr,
        params: ($parent_ident:ident : $parent_type:ty $(, $param_name:ident : $param_type:ty)*),
        init: |$hwnd_arg:ident, $parent_arg:ident $(, $init_param:ident)*| $init_body:expr,
    ) => {
        thread_local! {
            static $INSTANCE: std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<$Dialog>>>> = const { std::cell::RefCell::new(None) };
        }

        #[allow(dead_code)]
        impl $Dialog {
            pub fn show($parent_arg: $parent_type $(, $param_name: $param_type)*) -> windows::core::Result<windows::Win32::Foundation::HWND> {
                Self::show_impl($parent_arg $(, $param_name)*)
            }

            fn show_impl($parent_arg: $parent_type $(, $param_name: $param_type)*) -> windows::core::Result<windows::Win32::Foundation::HWND> {
                use $crate::dialogs::helpers::{self, DialogWindowOptions};

                let opts = DialogWindowOptions {
                    class_name: $class_name,
                    title: $title,
                    width: $width,
                    height: $height,
                    parent: $parent_arg,
                    extra_style: $extra_style,
                };
                let wndproc_fn = Self::wndproc;

                let $hwnd_arg = unsafe {
                    helpers::register_dialog_class(opts.class_name, wndproc_fn)?;
                    helpers::create_dialog_window(&opts)?
                };

                let dialog = std::rc::Rc::new(std::cell::RefCell::new($init_body));

                $INSTANCE.with(|cell| {
                    *cell.borrow_mut() = Some(dialog.clone());
                });

                dialog.borrow_mut().create_controls()?;

                let __hwnd_for_show = $hwnd_arg;
                unsafe {
                    helpers::show_dialog_window(__hwnd_for_show);
                }

                Ok($hwnd_arg)
            }

            unsafe extern "system" fn wndproc(
                hwnd: windows::Win32::Foundation::HWND,
                msg: u32,
                wparam: windows::Win32::Foundation::WPARAM,
                lparam: windows::Win32::Foundation::LPARAM,
            ) -> windows::Win32::Foundation::LRESULT {
                unsafe {
                    use windows::Win32::Foundation::{WPARAM, LPARAM, LRESULT};
                    use windows::Win32::UI::WindowsAndMessaging::*;

                    let instance = $INSTANCE.with(|cell| {
                        let Ok(guard) = cell.try_borrow() else { return None; };
                        guard.clone()
                    });

                    if let Some(dialog) = instance {
                        if let Ok(mut d) = dialog.try_borrow_mut() {
                            if let Some(result) = d.handle_message(msg, wparam, lparam) {
                                return result;
                            }
                        }

                        match msg {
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
                                $INSTANCE.with(|cell| {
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

                            _ => {}
                        }
                    }

                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            }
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

        let _ = SendMessageW(
            hwnd,
            TBM_SETRANGE,
            Some(WPARAM(1)),
            Some(LPARAM(((max << 16) | min) as isize)),
        );

        Ok(hwnd)
    }
}

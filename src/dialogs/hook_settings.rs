use std::cell::RefCell;
use std::rc::Rc;

use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::*,
};

use super::helpers::{Dialog, DialogControls};
use crate::config::Config;
use crate::define_dialog_instance;
use crate::util::to_wide;

mod ctrl_id {
    pub const ACTIVE_LIST: u16 = 6001;
    pub const INACTIVE_LIST: u16 = 6002;
    pub const BTN_TO_INACTIVE: u16 = 6010;
    pub const BTN_TO_ACTIVE: u16 = 6011;
    pub const BTN_UP: u16 = 6020;
    pub const BTN_DOWN: u16 = 6021;
    pub const BTN_APPLY: u16 = 6030;
    pub const BTN_CLOSE: u16 = 6031;
}

pub struct HookSettingsDialog {
    hwnd: HWND,
    config: Rc<RefCell<Config>>,
    active_hooks: Vec<String>,
    inactive_hooks: Vec<String>,
}

impl DialogControls for HookSettingsDialog {
    fn dialog_hwnd(&self) -> HWND {
        self.hwnd
    }
}

define_dialog_instance!(HOOK_SETTINGS_INSTANCE: HookSettingsDialog);

impl Dialog for HookSettingsDialog {
    type Params = Rc<RefCell<Config>>;

    const CLASS_NAME: PCWSTR = w!("AnemoneHookSettingsClass");
    const TITLE: PCWSTR = w!("후크 설정");
    const WIDTH: i32 = 450;
    const HEIGHT: i32 = 350;
    const EXTRA_STYLE: WINDOW_STYLE = WINDOW_STYLE(0);

    fn instance_slot() -> &'static std::thread::LocalKey<
        std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<Self>>>>,
    > {
        &HOOK_SETTINGS_INSTANCE
    }

    fn init(hwnd: HWND, _parent: HWND, config: Self::Params) -> Self {
        let (active, inactive) = {
            let cfg = config.borrow();
            (
                cfg.hook.active_hooks.clone(),
                cfg.hook.inactive_hooks.clone(),
            )
        };
        HookSettingsDialog {
            hwnd,
            config,
            active_hooks: active,
            inactive_hooks: inactive,
        }
    }

    fn create_controls(&mut self) -> Result<()> {
        unsafe {
            self.create_group_box(10, 10, 180, 240, "활성 후크")?;
            self.create_listbox(20, 30, 160, 180, ctrl_id::ACTIVE_LIST)?;

            self.create_button(20, 215, 75, 25, ctrl_id::BTN_UP, "위로")?;
            self.create_button(105, 215, 75, 25, ctrl_id::BTN_DOWN, "아래로")?;

            self.create_button(200, 80, 50, 30, ctrl_id::BTN_TO_INACTIVE, "->")?;
            self.create_button(200, 120, 50, 30, ctrl_id::BTN_TO_ACTIVE, "<-")?;

            self.create_group_box(260, 10, 180, 240, "비활성 후크")?;
            self.create_listbox(270, 30, 160, 180, ctrl_id::INACTIVE_LIST)?;

            self.create_label(
                10,
                285,
                430,
                18,
                "→/← 로 후크를 이동, 위/아래로 활성 후크 순서 조정. '적용' 으로 저장.",
            )?;

            self.create_button(230, 315, 100, 30, ctrl_id::BTN_APPLY, "적용")?;
            self.create_button(340, 315, 100, 30, ctrl_id::BTN_CLOSE, "닫기")?;

            self.populate_listboxes();

            Ok(())
        }
    }

    fn handle_message(&mut self, _msg: u32, _wparam: WPARAM, _lparam: LPARAM) -> Option<LRESULT> {
        None
    }

    fn handle_command(&mut self, cmd: u16, _notify_code: u32) {
        use ctrl_id::*;

        match cmd {
            BTN_CLOSE => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },

            BTN_APPLY => {
                self.sync_from_listboxes();
                {
                    let mut cfg = self.config.borrow_mut();
                    cfg.hook.active_hooks = self.active_hooks.clone();
                    cfg.hook.inactive_hooks = self.inactive_hooks.clone();
                }
            }

            BTN_TO_INACTIVE => unsafe {
                let active_lb = match GetDlgItem(Some(self.hwnd), ACTIVE_LIST as i32) {
                    Ok(h) => h,
                    Err(_) => return,
                };
                let inactive_lb = match GetDlgItem(Some(self.hwnd), INACTIVE_LIST as i32) {
                    Ok(h) => h,
                    Err(_) => return,
                };
                let sel = self.listbox_get_sel(active_lb);
                if sel == LB_ERR {
                    return;
                }
                if let Some(text) = self.listbox_get_text(active_lb, sel) {
                    self.listbox_delete_item(active_lb, sel);
                    self.listbox_add_item(inactive_lb, &text);
                    let count = self.listbox_get_count(active_lb);
                    if count > 0 {
                        let new_sel = if sel >= count { count - 1 } else { sel };
                        self.listbox_set_sel(active_lb, new_sel);
                    }
                }
            },

            BTN_TO_ACTIVE => unsafe {
                let active_lb = match GetDlgItem(Some(self.hwnd), ACTIVE_LIST as i32) {
                    Ok(h) => h,
                    Err(_) => return,
                };
                let inactive_lb = match GetDlgItem(Some(self.hwnd), INACTIVE_LIST as i32) {
                    Ok(h) => h,
                    Err(_) => return,
                };
                let sel = self.listbox_get_sel(inactive_lb);
                if sel == LB_ERR {
                    return;
                }
                if let Some(text) = self.listbox_get_text(inactive_lb, sel) {
                    self.listbox_delete_item(inactive_lb, sel);
                    self.listbox_add_item(active_lb, &text);
                    let count = self.listbox_get_count(inactive_lb);
                    if count > 0 {
                        let new_sel = if sel >= count { count - 1 } else { sel };
                        self.listbox_set_sel(inactive_lb, new_sel);
                    }
                }
            },

            BTN_UP => unsafe {
                let active_lb = match GetDlgItem(Some(self.hwnd), ACTIVE_LIST as i32) {
                    Ok(h) => h,
                    Err(_) => return,
                };
                let sel = self.listbox_get_sel(active_lb);
                if sel == LB_ERR || sel == 0 {
                    return;
                }
                if let Some(text) = self.listbox_get_text(active_lb, sel) {
                    self.listbox_delete_item(active_lb, sel);
                    self.listbox_insert_item(active_lb, sel - 1, &text);
                    self.listbox_set_sel(active_lb, sel - 1);
                }
            },

            BTN_DOWN => unsafe {
                let active_lb = match GetDlgItem(Some(self.hwnd), ACTIVE_LIST as i32) {
                    Ok(h) => h,
                    Err(_) => return,
                };
                let sel = self.listbox_get_sel(active_lb);
                let count = self.listbox_get_count(active_lb);
                if sel == LB_ERR || sel >= count - 1 {
                    return;
                }
                if let Some(text) = self.listbox_get_text(active_lb, sel) {
                    self.listbox_delete_item(active_lb, sel);
                    self.listbox_insert_item(active_lb, sel + 1, &text);
                    self.listbox_set_sel(active_lb, sel + 1);
                }
            },

            _ => {}
        }
    }
}

impl HookSettingsDialog {
    fn populate_listboxes(&self) {
        unsafe {
            if let Ok(active_lb) = GetDlgItem(Some(self.hwnd), ctrl_id::ACTIVE_LIST as i32) {
                for hook in &self.active_hooks {
                    self.listbox_add_item(active_lb, hook);
                }
            }

            if let Ok(inactive_lb) = GetDlgItem(Some(self.hwnd), ctrl_id::INACTIVE_LIST as i32) {
                for hook in &self.inactive_hooks {
                    self.listbox_add_item(inactive_lb, hook);
                }
            }
        }
    }

    unsafe fn listbox_add_item(&self, hwnd: HWND, text: &str) {
        unsafe {
            let text_wide = to_wide(text);
            let _ = SendMessageW(
                hwnd,
                LB_ADDSTRING,
                Some(WPARAM(0)),
                Some(LPARAM(text_wide.as_ptr() as isize)),
            );
        }
    }

    unsafe fn listbox_insert_item(&self, hwnd: HWND, index: i32, text: &str) {
        unsafe {
            let text_wide = to_wide(text);
            let _ = SendMessageW(
                hwnd,
                LB_INSERTSTRING,
                Some(WPARAM(index as usize)),
                Some(LPARAM(text_wide.as_ptr() as isize)),
            );
        }
    }

    unsafe fn listbox_delete_item(&self, hwnd: HWND, index: i32) {
        unsafe {
            let _ = SendMessageW(
                hwnd,
                LB_DELETESTRING,
                Some(WPARAM(index as usize)),
                Some(LPARAM(0)),
            );
        }
    }

    unsafe fn listbox_get_sel(&self, hwnd: HWND) -> i32 {
        unsafe { SendMessageW(hwnd, LB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0 as i32 }
    }

    unsafe fn listbox_set_sel(&self, hwnd: HWND, index: i32) {
        unsafe {
            let _ = SendMessageW(
                hwnd,
                LB_SETCURSEL,
                Some(WPARAM(index as usize)),
                Some(LPARAM(0)),
            );
        }
    }

    unsafe fn listbox_get_count(&self, hwnd: HWND) -> i32 {
        unsafe { SendMessageW(hwnd, LB_GETCOUNT, Some(WPARAM(0)), Some(LPARAM(0))).0 as i32 }
    }

    unsafe fn listbox_get_text(&self, hwnd: HWND, index: i32) -> Option<String> {
        unsafe {
            let len = SendMessageW(
                hwnd,
                LB_GETTEXTLEN,
                Some(WPARAM(index as usize)),
                Some(LPARAM(0)),
            )
            .0 as i32;
            if len == LB_ERR || len <= 0 {
                return None;
            }

            let mut buffer: Vec<u16> = vec![0; (len + 1) as usize];
            let result = SendMessageW(
                hwnd,
                LB_GETTEXT,
                Some(WPARAM(index as usize)),
                Some(LPARAM(buffer.as_mut_ptr() as isize)),
            );

            if result.0 as i32 == LB_ERR {
                return None;
            }

            String::from_utf16(&buffer[..len as usize]).ok()
        }
    }

    fn sync_from_listboxes(&mut self) {
        unsafe {
            if let Ok(active_lb) = GetDlgItem(Some(self.hwnd), ctrl_id::ACTIVE_LIST as i32) {
                self.active_hooks.clear();
                let count = self.listbox_get_count(active_lb);
                for i in 0..count {
                    if let Some(text) = self.listbox_get_text(active_lb, i) {
                        self.active_hooks.push(text);
                    }
                }
            }

            if let Ok(inactive_lb) = GetDlgItem(Some(self.hwnd), ctrl_id::INACTIVE_LIST as i32) {
                self.inactive_hooks.clear();
                let count = self.listbox_get_count(inactive_lb);
                for i in 0..count {
                    if let Some(text) = self.listbox_get_text(inactive_lb, i) {
                        self.inactive_hooks.push(text);
                    }
                }
            }
        }
    }
}

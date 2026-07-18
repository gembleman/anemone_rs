use std::cell::RefCell;
use std::rc::Rc;

use windows::{
    Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*},
    core::*,
};

use super::helpers::{
    center_dialog_on_monitor, get_window_text, listbox_add_item, listbox_get_sel, listbox_reset,
    register_resource_dialog, set_window_text, show_dialog_window, unregister_resource_dialog,
};
use super::models::GlossaryDraft;
use crate::config::Config;
use crate::define_dialog_instance;

mod ctrl_id {
    pub const DIALOG: u16 = 102;
    pub const LIST: u16 = 7001;
    pub const SOURCE_EDIT: u16 = 7002;
    pub const TARGET_EDIT: u16 = 7003;
    pub const BTN_ADD: u16 = 7010;
    pub const BTN_REMOVE: u16 = 7011;
    pub const BTN_APPLY: u16 = 7020;
    pub const BTN_CLOSE: u16 = 7021;
}

pub struct GlossaryDialog {
    hwnd: HWND,
    owner: HWND,
    config: Rc<RefCell<Config>>,
    applied_dpi: u32,
    draft: GlossaryDraft,
}

define_dialog_instance!(GLOSSARY_INSTANCE: GlossaryDialog);

struct PendingGlossary {
    owner: HWND,
    config: Rc<RefCell<Config>>,
}

thread_local! {
    static GLOSSARY_PENDING: RefCell<Option<PendingGlossary>> = const { RefCell::new(None) };
    static GLOSSARY_INIT_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

unsafe extern "system" fn glossary_dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            let pending = GLOSSARY_PENDING.with(|slot| slot.borrow_mut().take());
            let Some(PendingGlossary { owner, config }) = pending else {
                GLOSSARY_INIT_ERROR.with(|slot| {
                    *slot.borrow_mut() = Some("글로서리 초기화 인자가 없습니다".to_string());
                });
                return 0;
            };

            let draft = GlossaryDraft::from_config(&config.borrow());
            let dialog = Rc::new(RefCell::new(GlossaryDialog {
                hwnd,
                owner,
                config,
                applied_dpi: crate::dpi::dpi_for_window(hwnd),
                draft,
            }));
            GLOSSARY_INSTANCE.with(|slot| {
                *slot.borrow_mut() = Some(dialog.clone());
            });

            if let Err(error) = dialog.borrow().initialize_controls() {
                GLOSSARY_INSTANCE.with(|slot| {
                    slot.borrow_mut().take();
                });
                GLOSSARY_INIT_ERROR.with(|slot| {
                    *slot.borrow_mut() = Some(error.to_string());
                });
                return 0;
            }
            register_resource_dialog(hwnd);
            return 1;
        }

        let instance = GLOSSARY_INSTANCE.with(|slot| {
            let Ok(guard) = slot.try_borrow() else {
                return None;
            };
            guard.clone()
        });
        let Some(dialog) = instance else {
            return 0;
        };

        let mut can_flush = false;
        let result = match msg {
            WM_DPICHANGED => {
                if let Ok(mut dialog) = dialog.try_borrow_mut() {
                    dialog.handle_dpi_changed(wparam, lparam);
                    can_flush = true;
                } else {
                    super::helpers::defer_dialog_dpi_change(hwnd, wparam, lparam);
                }
                1
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as u16;
                let notify_code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if id == IDCANCEL.0 as u16 {
                    let _ = DestroyWindow(hwnd);
                } else if let Ok(mut dialog) = dialog.try_borrow_mut() {
                    dialog.handle_command(id, notify_code);
                    can_flush = true;
                } else {
                    super::helpers::defer_dialog_message(hwnd, msg, wparam, lparam);
                }
                1
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                1
            }
            WM_DESTROY => {
                unregister_resource_dialog(hwnd);
                GLOSSARY_INSTANCE.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        *guard = None;
                    }
                });
                1
            }
            _ => 0,
        };
        if can_flush {
            super::helpers::flush_deferred_dialog_messages(hwnd);
        }
        result
    }
}

impl GlossaryDialog {
    pub fn show(parent: HWND, config: Rc<RefCell<Config>>) -> Result<HWND> {
        let existing = GLOSSARY_INSTANCE
            .with(|slot| slot.borrow().as_ref().map(|dialog| dialog.borrow().hwnd));
        if let Some(hwnd) = existing
            && unsafe { IsWindow(Some(hwnd)).as_bool() }
        {
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
            return Ok(hwnd);
        }

        let instance = unsafe { GetModuleHandleW(None)? };
        GLOSSARY_INIT_ERROR.with(|slot| {
            slot.borrow_mut().take();
        });
        GLOSSARY_PENDING.with(|slot| {
            *slot.borrow_mut() = Some(PendingGlossary {
                owner: parent,
                config,
            });
        });

        let result = unsafe {
            CreateDialogParamW(
                Some(instance.into()),
                PCWSTR(ctrl_id::DIALOG as usize as *const u16),
                Some(parent),
                Some(glossary_dialog_proc),
                LPARAM(0),
            )
        };

        let hwnd = match result {
            Ok(hwnd) => hwnd,
            Err(error) => {
                GLOSSARY_PENDING.with(|slot| {
                    slot.borrow_mut().take();
                });
                GLOSSARY_INIT_ERROR.with(|slot| {
                    slot.borrow_mut().take();
                });
                return Err(error);
            }
        };

        if let Some(message) = GLOSSARY_INIT_ERROR.with(|slot| slot.borrow_mut().take()) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Error::new(E_FAIL, message));
        }

        unsafe {
            center_dialog_on_monitor(hwnd, parent);
            show_dialog_window(hwnd);
        }
        Ok(hwnd)
    }

    fn initialize_controls(&self) -> Result<()> {
        for id in [
            ctrl_id::LIST,
            ctrl_id::SOURCE_EDIT,
            ctrl_id::TARGET_EDIT,
            ctrl_id::BTN_ADD,
            ctrl_id::BTN_REMOVE,
            ctrl_id::BTN_APPLY,
            ctrl_id::BTN_CLOSE,
        ] {
            unsafe { GetDlgItem(Some(self.hwnd), id as i32) }.map_err(|_| {
                Error::new(
                    E_FAIL,
                    format!("글로서리 컨트롤 ID {id}를 찾을 수 없습니다"),
                )
            })?;
        }
        self.populate_listbox();
        Ok(())
    }

    fn handle_dpi_changed(&mut self, wparam: WPARAM, lparam: LPARAM) {
        let new_dpi = (wparam.0 & 0xFFFF) as u32;
        super::helpers::rescale_dialog_children_for_dpi(self.hwnd, self.applied_dpi, new_dpi);
        self.applied_dpi = new_dpi;

        if lparam.0 != 0 {
            unsafe {
                let rect = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn handle_command(&mut self, cmd: u16, _notify_code: u32) {
        use ctrl_id::*;
        match cmd {
            BTN_CLOSE => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            BTN_APPLY => {
                self.draft.clone().commit(&mut self.config.borrow_mut());
                if let Err(e) = self.config.borrow().save() {
                    tracing::error!("글로서리 저장 실패: {}", e);
                    super::helpers::show_error_message(
                        self.hwnd,
                        "사전 저장 오류",
                        &format!("사전을 디스크에 저장하지 못했습니다.\n\n{e}"),
                    );
                    return;
                }
                let _ = unsafe {
                    PostMessageW(Some(self.owner), WM_GLOSSARY_APPLIED, WPARAM(0), LPARAM(0))
                };
            }
            BTN_ADD => self.add_or_update_entry(),
            BTN_REMOVE => self.remove_selected(),
            LIST => {
                let sel = self.listbox_get_sel();
                if sel >= 0 && (sel as usize) < self.draft.entries().len() {
                    let e = &self.draft.entries()[sel as usize];
                    self.set_control_text(SOURCE_EDIT, &e.source);
                    self.set_control_text(TARGET_EDIT, &e.target);
                }
            }
            _ => {}
        }
    }
    fn add_or_update_entry(&mut self) {
        let src = self
            .get_control_text(ctrl_id::SOURCE_EDIT)
            .trim()
            .to_string();
        let tgt = self
            .get_control_text(ctrl_id::TARGET_EDIT)
            .trim()
            .to_string();
        if self.draft.add_or_update(src, tgt).is_none() {
            return;
        }
        self.refresh_listbox();
        self.set_control_text(ctrl_id::SOURCE_EDIT, "");
        self.set_control_text(ctrl_id::TARGET_EDIT, "");
    }

    fn remove_selected(&mut self) {
        let sel = self.listbox_get_sel();
        if sel < 0 || !self.draft.remove(sel as usize) {
            return;
        }
        self.refresh_listbox();
    }

    fn populate_listbox(&self) {
        unsafe {
            let Ok(lb) = GetDlgItem(Some(self.hwnd), ctrl_id::LIST as i32) else {
                return;
            };
            if lb.is_invalid() {
                return;
            }
            for e in self.draft.entries() {
                let line = format!("{} → {}", e.source, e.target);
                listbox_add_item(lb, &line);
            }
        }
    }

    fn refresh_listbox(&self) {
        unsafe {
            let Ok(lb) = GetDlgItem(Some(self.hwnd), ctrl_id::LIST as i32) else {
                return;
            };
            if lb.is_invalid() {
                return;
            }
            listbox_reset(lb);
            for e in self.draft.entries() {
                let line = format!("{} → {}", e.source, e.target);
                listbox_add_item(lb, &line);
            }
        }
    }

    fn listbox_get_sel(&self) -> i32 {
        unsafe {
            let Ok(lb) = GetDlgItem(Some(self.hwnd), ctrl_id::LIST as i32) else {
                return LB_ERR;
            };
            if lb.is_invalid() {
                return LB_ERR;
            }
            listbox_get_sel(lb)
        }
    }

    fn set_control_text(&self, ctrl_id: u16, text: &str) {
        unsafe {
            if let Ok(ctrl) = GetDlgItem(Some(self.hwnd), ctrl_id as i32)
                && !ctrl.is_invalid()
            {
                let _ = set_window_text(ctrl, text);
            }
        }
    }

    fn get_control_text(&self, ctrl_id: u16) -> String {
        unsafe {
            let Ok(ctrl) = GetDlgItem(Some(self.hwnd), ctrl_id as i32) else {
                return String::new();
            };
            if ctrl.is_invalid() {
                return String::new();
            }
            get_window_text(ctrl)
        }
    }
}

pub(crate) const WM_GLOSSARY_APPLIED: u32 = WM_APP + 20;

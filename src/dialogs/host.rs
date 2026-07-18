use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::rc::Rc;

use windows::{
    Win32::{
        Foundation::{E_FAIL, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateDialogParamW, DWL_USER, DestroyWindow, GetWindowLongPtrW, IsWindow,
            SetForegroundWindow, SetWindowLongPtrW, WINDOW_LONG_PTR_INDEX, WM_CLOSE, WM_DESTROY,
            WM_DPICHANGED,
        },
    },
    core::{Error, PCWSTR, Result},
};

use super::helpers::{
    center_dialog_on_monitor, defer_dialog_dpi_change, defer_dialog_message,
    flush_deferred_dialog_messages, register_resource_dialog, show_dialog_window,
    unregister_resource_dialog,
};

const DWLP_USER_INDEX: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(DWL_USER as i32);

#[cfg(target_pointer_width = "64")]
unsafe fn set_dialog_user(hwnd: HWND, value: isize) {
    unsafe { SetWindowLongPtrW(hwnd, DWLP_USER_INDEX, value) };
}

#[cfg(target_pointer_width = "32")]
unsafe fn set_dialog_user(hwnd: HWND, value: isize) {
    unsafe { SetWindowLongPtrW(hwnd, DWLP_USER_INDEX, value as i32) };
}

thread_local! {
    static HOSTED_DIALOGS: RefCell<HashMap<TypeId, HWND>> = RefCell::new(HashMap::new());
}

pub(crate) enum DialogResult {
    Handled(LRESULT),
    Close(LRESULT),
    Unhandled,
}

pub(crate) trait HostedDialog: Sized + 'static {
    type Init: 'static;
    const RESOURCE_ID: u16;

    fn create(hwnd: HWND, init: Self::Init) -> Result<Self>;

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> DialogResult;

    fn handle_dpi_changed(&mut self, _wparam: WPARAM, _lparam: LPARAM) {}

    fn destroy(&mut self) {}

    fn can_defer(_msg: u32) -> bool {
        false
    }
}

struct InitEnvelope<T: HostedDialog> {
    init: Option<T::Init>,
    error: Rc<RefCell<Option<String>>>,
    consumed: Rc<Cell<bool>>,
}

pub(crate) struct DialogHost<T>(PhantomData<T>);

impl<T: HostedDialog> DialogHost<T> {
    pub(crate) fn show(parent: HWND, init: T::Init) -> Result<HWND> {
        if let Some(hwnd) = Self::current_hwnd() {
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
            return Ok(hwnd);
        }

        let error = Rc::new(RefCell::new(None));
        let consumed = Rc::new(Cell::new(false));
        let envelope = Box::new(InitEnvelope::<T> {
            init: Some(init),
            error: error.clone(),
            consumed: consumed.clone(),
        });
        let raw = Box::into_raw(envelope);
        let created = unsafe {
            let instance = GetModuleHandleW(None)?;
            CreateDialogParamW(
                Some(instance.into()),
                PCWSTR(T::RESOURCE_ID as usize as *const u16),
                Some(parent),
                Some(Self::dialog_proc),
                LPARAM(raw as isize),
            )
        };

        let hwnd = match created {
            Ok(hwnd) => hwnd,
            Err(create_error) => {
                if !consumed.get() {
                    unsafe { drop(Box::from_raw(raw)) };
                }
                return Err(create_error);
            }
        };

        if let Some(message) = error.borrow_mut().take() {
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

    pub(crate) fn current_hwnd() -> Option<HWND> {
        let hwnd =
            HOSTED_DIALOGS.with(|dialogs| dialogs.borrow().get(&TypeId::of::<T>()).copied())?;
        unsafe { IsWindow(Some(hwnd)).as_bool().then_some(hwnd) }
    }

    unsafe extern "system" fn dialog_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        if msg == windows::Win32::UI::WindowsAndMessaging::WM_INITDIALOG {
            if lparam.0 == 0 {
                return 0;
            }
            let mut envelope = unsafe { Box::from_raw(lparam.0 as *mut InitEnvelope<T>) };
            envelope.consumed.set(true);
            let init = envelope
                .init
                .take()
                .expect("hosted dialog init is consumed once");
            match T::create(hwnd, init) {
                Ok(dialog) => {
                    let state = Box::into_raw(Box::new(RefCell::new(dialog)));
                    unsafe { set_dialog_user(hwnd, state as isize) };
                    HOSTED_DIALOGS.with(|dialogs| {
                        dialogs.borrow_mut().insert(TypeId::of::<T>(), hwnd);
                    });
                    register_resource_dialog(hwnd);
                    return 1;
                }
                Err(create_error) => {
                    *envelope.error.borrow_mut() = Some(create_error.to_string());
                    return 0;
                }
            }
        }

        let state_ptr = unsafe { GetWindowLongPtrW(hwnd, DWLP_USER_INDEX) } as *mut RefCell<T>;
        if state_ptr.is_null() {
            return 0;
        }

        if msg == WM_DESTROY {
            unsafe { set_dialog_user(hwnd, 0) };
            HOSTED_DIALOGS.with(|dialogs| {
                dialogs.borrow_mut().remove(&TypeId::of::<T>());
            });
            unregister_resource_dialog(hwnd);
            let state = unsafe { Box::from_raw(state_ptr) };
            if let Ok(mut dialog) = state.try_borrow_mut() {
                dialog.destroy();
            }
            return 1;
        }

        if msg == WM_CLOSE {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return 1;
        }

        let state = unsafe { &*state_ptr };
        if msg == WM_DPICHANGED {
            match state.try_borrow_mut() {
                Ok(mut dialog) => {
                    dialog.handle_dpi_changed(wparam, lparam);
                    drop(dialog);
                    flush_deferred_dialog_messages(hwnd);
                }
                Err(_) => unsafe { defer_dialog_dpi_change(hwnd, wparam, lparam) },
            }
            return 1;
        }

        let response = match state.try_borrow_mut() {
            Ok(mut dialog) => dialog.handle_message(msg, wparam, lparam),
            Err(_) => {
                if T::can_defer(msg) {
                    unsafe { defer_dialog_message(hwnd, msg, wparam, lparam) };
                    return 1;
                }
                return 0;
            }
        };
        flush_deferred_dialog_messages(hwnd);
        match response {
            DialogResult::Handled(result) => result.0,
            DialogResult::Close(result) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                result.0
            }
            DialogResult::Unhandled => 0,
        }
    }
}

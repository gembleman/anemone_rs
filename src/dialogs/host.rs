use std::any::TypeId;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::marker::PhantomData;
use std::rc::Rc;

use windows_core::{Error, HRESULT};
type Result<T> = windows_core::Result<T>;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::Input::KeyboardAndMouse::EnableWindow,
    UI::WindowsAndMessaging::{
        CreateDialogParamW, DestroyWindow, GetWindowLongPtrW, GetWindowRect, IsWindow, MSG,
        SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW,
        SetWindowPos, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_LBUTTONDOWN,
    },
};

use super::helpers::{
    begin_client_drag, center_dialog_on_monitor, defer_dialog_dpi_change, defer_dialog_message,
    flush_deferred_dialog_messages, register_resource_dialog, rescale_dialog_children_for_dpi,
    show_dialog_window, unregister_resource_dialog,
};

const DWLP_USER_INDEX: i32 = (2 * size_of::<isize>()) as i32;

unsafe fn set_dialog_user(hwnd: HWND, value: isize) {
    unsafe { SetWindowLongPtrW(hwnd, DWLP_USER_INDEX, value) };
}

thread_local! {
    static HOSTED_DIALOGS: RefCell<HashMap<TypeId, HWND>> = RefCell::new(HashMap::new());
    static DISABLED_PARENTS: RefCell<HashMap<TypeId, HWND>> = RefCell::new(HashMap::new());
}

pub(crate) enum DialogResult {
    Handled(LRESULT),
    Close(LRESULT),
    Unhandled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogPlacement {
    MonitorCenter,
    ParentCenter,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReopenPolicy {
    Activate,
    Reject(&'static str),
}

pub(crate) trait HostedDialog: Sized + 'static {
    type Init: 'static;
    const RESOURCE_ID: u16;

    const PLACEMENT: DialogPlacement = DialogPlacement::MonitorCenter;

    const DISABLE_PARENT: bool = false;

    const REOPEN: ReopenPolicy = ReopenPolicy::Activate;

    const CLIENT_DRAG: bool = true;

    fn create(hwnd: HWND, init: Self::Init) -> Result<Self>;

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> DialogResult;

    fn applied_dpi(&mut self) -> Option<&mut u32> {
        None
    }

    fn after_dpi_changed(&mut self, _new_dpi: u32) {}

    fn destroy(&mut self) {}

    fn can_defer(_msg: u32) -> bool {
        false
    }

    fn handle_before_borrow(
        _hwnd: HWND,
        _msg: u32,
        _wparam: WPARAM,
        _lparam: LPARAM,
    ) -> Option<isize> {
        None
    }

    unsafe fn pretranslate_message(_hwnd: HWND, _msg: &MSG) -> bool {
        false
    }
}

fn apply_dpi_change<T: HostedDialog>(dialog: &mut T, hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let new_dpi = (wparam & 0xffff) as u32;
    if let Some(applied) = dialog.applied_dpi() {
        rescale_dialog_children_for_dpi(hwnd, *applied, new_dpi);
        *applied = new_dpi;
    }

    if lparam != 0 {
        unsafe {
            let rect = &*(lparam as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    dialog.after_dpi_changed(new_dpi);
}

unsafe fn center_dialog_on_parent(hwnd: HWND, parent: HWND) {
    unsafe {
        let mut dialog_rect = RECT::default();
        let mut parent_rect = RECT::default();
        if GetWindowRect(hwnd, &mut dialog_rect) == 0
            || GetWindowRect(parent, &mut parent_rect) == 0
        {
            return;
        }
        let width = dialog_rect.right - dialog_rect.left;
        let height = dialog_rect.bottom - dialog_rect.top;
        let x = parent_rect.left + (parent_rect.right - parent_rect.left - width) / 2;
        let y = parent_rect.top + (parent_rect.bottom - parent_rect.top - height) / 2;
        let _ = SetWindowPos(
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
            return match T::REOPEN {
                ReopenPolicy::Activate => Ok(hwnd),
                ReopenPolicy::Reject(message) => {
                    Err(Error::new(HRESULT(0x80004005u32 as i32), message))
                }
            };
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
            let instance = GetModuleHandleW(std::ptr::null());
            if instance.is_null() {
                return Err(Error::new(
                    HRESULT(0x80070000u32 as i32),
                    "GetModuleHandleW failed",
                ));
            }
            let template = T::RESOURCE_ID as usize as *const u16;
            let hwnd = CreateDialogParamW(
                instance,
                template,
                parent,
                Some(Self::dialog_proc),
                raw as isize,
            );
            if hwnd.is_null() {
                Err(Error::new(
                    HRESULT(0x80070000u32 as i32),
                    "CreateDialogParamW failed",
                ))
            } else {
                Ok(hwnd)
            }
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
            return Err(Error::new(HRESULT(0x80004005u32 as i32), message));
        }

        unsafe {
            match T::PLACEMENT {
                DialogPlacement::MonitorCenter => center_dialog_on_monitor(hwnd, parent),
                DialogPlacement::ParentCenter => center_dialog_on_parent(hwnd, parent),
            }
            if T::DISABLE_PARENT {
                let _ = EnableWindow(parent, 0);
                DISABLED_PARENTS.with(|parents| {
                    parents.borrow_mut().insert(TypeId::of::<T>(), parent);
                });
            }
            show_dialog_window(hwnd);
        }
        Ok(hwnd)
    }

    pub(crate) fn with_state<R>(f: impl FnOnce(&T) -> R) -> Option<R> {
        let hwnd = Self::current_hwnd()?;
        let state_ptr = unsafe { GetWindowLongPtrW(hwnd, DWLP_USER_INDEX) } as *mut RefCell<T>;
        if state_ptr.is_null() {
            return None;
        }
        let state = unsafe { &*state_ptr };
        let dialog = state.try_borrow().ok()?;
        Some(f(&dialog))
    }

    pub(crate) fn with_state_mut<R>(f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let hwnd = Self::current_hwnd()?;
        let state_ptr = unsafe { GetWindowLongPtrW(hwnd, DWLP_USER_INDEX) } as *mut RefCell<T>;
        if state_ptr.is_null() {
            return None;
        }
        let state = unsafe { &*state_ptr };
        let mut dialog = state.try_borrow_mut().ok()?;
        Some(f(&mut dialog))
    }

    pub(crate) fn current_hwnd() -> Option<HWND> {
        let hwnd =
            HOSTED_DIALOGS.with(|dialogs| dialogs.borrow().get(&TypeId::of::<T>()).copied())?;
        unsafe { (IsWindow(hwnd) != 0).then_some(hwnd) }
    }

    unsafe fn handle_init_dialog(hwnd: HWND, lparam: LPARAM) -> isize {
        if lparam == 0 {
            return 0;
        }
        let mut envelope = unsafe { Box::from_raw(lparam as *mut InitEnvelope<T>) };
        envelope.consumed.set(true);
        let Some(init) = envelope.init.take() else {
            tracing::error!("hosted dialog init이 이미 소비되었습니다");
            return 0;
        };
        match T::create(hwnd, init) {
            Ok(dialog) => {
                let state = Box::into_raw(Box::new(RefCell::new(dialog)));
                unsafe { set_dialog_user(hwnd, state as isize) };
                HOSTED_DIALOGS.with(|dialogs| {
                    dialogs.borrow_mut().insert(TypeId::of::<T>(), hwnd);
                });
                register_resource_dialog(hwnd, T::pretranslate_message);
                1
            }
            Err(create_error) => {
                *envelope.error.borrow_mut() = Some(create_error.to_string());
                0
            }
        }
    }

    unsafe fn handle_destroy(hwnd: HWND, state_ptr: *mut RefCell<T>) -> isize {
        unsafe { set_dialog_user(hwnd, 0) };
        HOSTED_DIALOGS.with(|dialogs| {
            dialogs.borrow_mut().remove(&TypeId::of::<T>());
        });
        unregister_resource_dialog(hwnd);
        let state = unsafe { Box::from_raw(state_ptr) };
        if let Ok(mut dialog) = state.try_borrow_mut() {
            dialog.destroy();
        }
        drop(state);
        if T::DISABLE_PARENT {
            let parent =
                DISABLED_PARENTS.with(|parents| parents.borrow_mut().remove(&TypeId::of::<T>()));
            if let Some(parent) = parent {
                unsafe {
                    let _ = EnableWindow(parent, 1);
                    let _ = SetForegroundWindow(parent);
                }
            }
        }
        1
    }

    fn handle_dpi_changed(state: &RefCell<T>, hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> isize {
        match state.try_borrow_mut() {
            Ok(mut dialog) => {
                apply_dpi_change(&mut *dialog, hwnd, wparam, lparam);
                drop(dialog);
                flush_deferred_dialog_messages(hwnd);
            }
            Err(_) => unsafe { defer_dialog_dpi_change(hwnd, wparam, lparam) },
        }
        1
    }

    fn dispatch_message(
        state: &RefCell<T>,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        let response = match state.try_borrow_mut() {
            Ok(mut dialog) => dialog.handle_message(msg, wparam, lparam),
            Err(_) => {
                if msg == WM_CLOSE {
                    unsafe { defer_dialog_message(hwnd, msg, wparam, lparam) };
                    return 1;
                }
                if T::can_defer(msg) {
                    unsafe { defer_dialog_message(hwnd, msg, wparam, lparam) };
                    return 1;
                }
                return 0;
            }
        };
        flush_deferred_dialog_messages(hwnd);
        match response {
            DialogResult::Handled(result) => result,
            DialogResult::Close(result) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                result
            }
            DialogResult::Unhandled if msg == WM_CLOSE => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                1
            }
            DialogResult::Unhandled => 0,
        }
    }

    unsafe extern "system" fn dialog_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        if let Some(result) = T::handle_before_borrow(hwnd, msg, wparam, lparam) {
            return result;
        }

        if msg == WM_LBUTTONDOWN && T::CLIENT_DRAG {
            unsafe { begin_client_drag(hwnd) };
            return 1;
        }

        if msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_INITDIALOG {
            return unsafe { Self::handle_init_dialog(hwnd, lparam) };
        }

        let state_ptr = unsafe { GetWindowLongPtrW(hwnd, DWLP_USER_INDEX) } as *mut RefCell<T>;
        if state_ptr.is_null() {
            return 0;
        }

        if msg == WM_DESTROY {
            return unsafe { Self::handle_destroy(hwnd, state_ptr) };
        }

        let state = unsafe { &*state_ptr };
        if msg == WM_DPICHANGED {
            return Self::handle_dpi_changed(state, hwnd, wparam, lparam);
        }

        Self::dispatch_message(state, hwnd, msg, wparam, lparam)
    }
}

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
        CreateDialogParamW, DestroyWindow, GetWindowLongPtrW, IsWindow, MSG, SWP_NOACTIVATE,
        SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, WM_CLOSE, WM_DESTROY,
        WM_DPICHANGED, WM_LBUTTONDOWN,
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
pub(crate) enum ReopenPolicy {
    Activate,
    Reject(&'static str),
}

pub(crate) trait HostedDialog: Sized + 'static {
    type Init: 'static;
    const RESOURCE_ID: u16;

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

pub(crate) struct StateCell<T: HostedDialog> {
    state: RefCell<T>,
    window_destroyed: Cell<bool>,
    cleaned_up: Cell<bool>,
}

impl<T: HostedDialog> StateCell<T> {
    pub(crate) fn new(state: T) -> Self {
        Self {
            state: RefCell::new(state),
            window_destroyed: Cell::new(false),
            cleaned_up: Cell::new(false),
        }
    }

    pub(crate) fn with_mut<R>(&self, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let result = f(&mut *self.state.try_borrow_mut().ok()?);
        self.finish_destroy();
        Some(result)
    }

    pub(crate) fn window_destroyed(&self) {
        self.window_destroyed.set(true);
        self.finish_destroy();
    }

    fn finish_destroy(&self) {
        if !self.window_destroyed.get() || self.cleaned_up.get() {
            return;
        }
        if let Ok(mut state) = self.state.try_borrow_mut() {
            self.cleaned_up.set(true);
            state.destroy();
        }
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
        if let Some(hwnd) = Self::activate() {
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
            center_dialog_on_monitor(hwnd, parent);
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

    pub(crate) fn with_state_mut<R>(f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let hwnd = Self::current_hwnd()?;
        let result = Self::state_cell(hwnd)?.with_mut(f)?;
        flush_deferred_dialog_messages(hwnd);
        Some(result)
    }

    fn state_cell(hwnd: HWND) -> Option<Rc<StateCell<T>>> {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, DWLP_USER_INDEX) } as *const StateCell<T>;
        if ptr.is_null() {
            return None;
        }
        unsafe {
            Rc::increment_strong_count(ptr);
            Some(Rc::from_raw(ptr))
        }
    }

    pub(crate) fn activate() -> Option<HWND> {
        let hwnd = Self::current_hwnd()?;
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
        Some(hwnd)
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
                let state = Rc::into_raw(Rc::new(StateCell::new(dialog)));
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

    unsafe fn handle_destroy(hwnd: HWND, state: &StateCell<T>) -> isize {
        unsafe {
            let ptr = GetWindowLongPtrW(hwnd, DWLP_USER_INDEX) as *const StateCell<T>;
            set_dialog_user(hwnd, 0);
            drop(Rc::from_raw(ptr));
        }
        HOSTED_DIALOGS.with(|dialogs| {
            dialogs.borrow_mut().remove(&TypeId::of::<T>());
        });
        unregister_resource_dialog(hwnd);
        state.window_destroyed();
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

    fn handle_dpi_changed(
        state: &StateCell<T>,
        hwnd: HWND,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        match state.with_mut(|dialog| apply_dpi_change(dialog, hwnd, wparam, lparam)) {
            Some(()) => flush_deferred_dialog_messages(hwnd),
            None => unsafe { defer_dialog_dpi_change(hwnd, wparam, lparam) },
        }
        1
    }

    fn dispatch_message(
        state: &StateCell<T>,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        let response = match state.with_mut(|dialog| dialog.handle_message(msg, wparam, lparam)) {
            Some(response) => response,
            None => {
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

        let Some(state) = Self::state_cell(hwnd) else {
            return 0;
        };

        if msg == WM_DESTROY {
            return unsafe { Self::handle_destroy(hwnd, &state) };
        }

        if msg == WM_DPICHANGED {
            return Self::handle_dpi_changed(&state, hwnd, wparam, lparam);
        }

        Self::dispatch_message(&state, hwnd, msg, wparam, lparam)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/dialogs/host.rs"]
mod tests;

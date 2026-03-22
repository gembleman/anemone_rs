use std::cell::RefCell;
use std::ptr;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::{
    Win32::{Foundation::*, UI::Accessibility::*, UI::WindowsAndMessaging::*},
    core::*,
};

use crate::config::Config;
use crate::constants::{
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

pub struct MagnetState {
    pub target_hwnd: HWND,
    pub is_attached: AtomicBool,
    pub is_minimized: AtomicBool,
    pub offset_x: i32,
    pub offset_y: i32,
    pub saved_x: i32,
    pub saved_y: i32,
}

impl Default for MagnetState {
    fn default() -> Self {
        Self {
            target_hwnd: HWND::default(),
            is_attached: AtomicBool::new(false),
            is_minimized: AtomicBool::new(false),
            offset_x: 0,
            offset_y: 0,
            saved_x: 0,
            saved_y: 0,
        }
    }
}

pub struct MagneticManager {
    main_hwnd: HWND,
    state: Rc<RefCell<MagnetState>>,
    event_hook: HWINEVENTHOOK,
    config: Rc<RefCell<Config>>,
}

thread_local! {
    static MAGNETIC_INSTANCE: RefCell<Option<MagneticManagerData>> = const { RefCell::new(None) };
}

struct MagneticManagerData {
    main_hwnd: HWND,
    target_hwnd: HWND,
    is_attached: bool,
    is_minimized: bool,
    offset_x: i32,
    offset_y: i32,
    saved_x: i32,
    saved_y: i32,
    minimize_with_target: bool,
}

impl MagneticManager {
    pub fn new(main_hwnd: HWND, config: Rc<RefCell<Config>>) -> Self {
        Self {
            main_hwnd,
            state: Rc::new(RefCell::new(MagnetState::default())),
            event_hook: HWINEVENTHOOK::default(),
            config,
        }
    }

    pub fn start(&mut self) -> Result<()> {
        if !self.event_hook.0.is_null() {
            return Ok(());
        }

        let target = unsafe { GetForegroundWindow() };
        if target.is_invalid() || target == self.main_hwnd {
            return Err(Error::from_hresult(HRESULT::from_win32(
                ERROR_INVALID_WINDOW_HANDLE.0,
            )));
        }

        let (offset_x, offset_y) = self.calculate_offset(target)?;

        {
            let mut state = self.state.borrow_mut();
            state.target_hwnd = target;
            state.is_attached.store(true, Ordering::SeqCst);
            state.is_minimized.store(false, Ordering::SeqCst);
            state.offset_x = offset_x;
            state.offset_y = offset_y;
        }

        let minimize_with_target = self.config.borrow().magnetic_minimize;
        MAGNETIC_INSTANCE.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                *guard = Some(MagneticManagerData {
                    main_hwnd: self.main_hwnd,
                    target_hwnd: target,
                    is_attached: true,
                    is_minimized: false,
                    offset_x,
                    offset_y,
                    saved_x: 0,
                    saved_y: 0,
                    minimize_with_target,
                });
            }
        });

        unsafe {
            self.event_hook = SetWinEventHook(
                EVENT_SYSTEM_MINIMIZESTART,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(Self::win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            );
        }

        if self.event_hook.0.is_null() {
            return Err(Error::from_hresult(HRESULT::from_win32(unsafe {
                GetLastError().0
            })));
        }

        Ok(())
    }

    pub fn stop(&mut self) {
        if !self.event_hook.0.is_null() {
            unsafe {
                let _ = UnhookWinEvent(self.event_hook);
            }
            self.event_hook = HWINEVENTHOOK(ptr::null_mut());
        }

        {
            let mut state = self.state.borrow_mut();
            state.is_attached.store(false, Ordering::SeqCst);
            state.target_hwnd = HWND::default();
        }

        MAGNETIC_INSTANCE.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                *guard = None;
            }
        });

        unsafe {
            let _ = ShowWindow(self.main_hwnd, SW_SHOW);
        }
    }

    pub fn is_attached(&self) -> bool {
        self.state.borrow().is_attached.load(Ordering::SeqCst)
    }

    pub fn target_hwnd(&self) -> HWND {
        self.state.borrow().target_hwnd
    }

    fn calculate_offset(&self, target: HWND) -> Result<(i32, i32)> {
        unsafe {
            let mut target_rect = RECT::default();
            let mut main_rect = RECT::default();

            GetWindowRect(target, &mut target_rect)?;
            GetWindowRect(self.main_hwnd, &mut main_rect)?;

            let offset_x = main_rect.left - target_rect.left;
            let offset_y = main_rect.top - target_rect.top;

            Ok((offset_x, offset_y))
        }
    }

    pub fn sync_position(&self) {
        let state = self.state.borrow();
        if !state.is_attached.load(Ordering::SeqCst) {
            return;
        }

        unsafe {
            let mut target_rect = RECT::default();
            if GetWindowRect(state.target_hwnd, &mut target_rect).is_ok() {
                let new_x = target_rect.left + state.offset_x;
                let new_y = target_rect.top + state.offset_y;

                let _ = SetWindowPos(
                    self.main_hwnd,
                    None,
                    new_x,
                    new_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    unsafe extern "system" fn win_event_proc(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        _id_child: i32,
        _id_event_thread: u32,
        _dwms_event_time: u32,
    ) {
        if id_object != 0 {
            return;
        }

        MAGNETIC_INSTANCE.with(|cell| {
            let Ok(mut data) = cell.try_borrow_mut() else { return; };
            let data = match data.as_mut() {
                Some(d) => d,
                None => return,
            };

            if !data.is_attached {
                return;
            }

            match event {
                EVENT_OBJECT_LOCATIONCHANGE => {
                    if hwnd == data.target_hwnd && !data.is_minimized {
                        let mut target_rect = RECT::default();
                        if unsafe { GetWindowRect(data.target_hwnd, &mut target_rect).is_ok() } {
                            let new_x = target_rect.left + data.offset_x;
                            let new_y = target_rect.top + data.offset_y;

                            unsafe {
                                let _ = SetWindowPos(
                                    data.main_hwnd,
                                    None,
                                    new_x,
                                    new_y,
                                    0,
                                    0,
                                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                                );
                            }
                        }
                    }
                }

                EVENT_SYSTEM_MINIMIZESTART => {
                    if hwnd == data.target_hwnd && data.minimize_with_target {
                        data.is_minimized = true;

                        let mut rect = RECT::default();
                        if unsafe { GetWindowRect(data.main_hwnd, &mut rect).is_ok() } {
                            data.saved_x = rect.left;
                            data.saved_y = rect.top;
                        }

                        unsafe {
                            let _ = ShowWindow(data.main_hwnd, SW_HIDE);
                        }
                    }
                }

                EVENT_SYSTEM_MINIMIZEEND => {
                    if hwnd == data.target_hwnd && data.is_minimized {
                        data.is_minimized = false;

                        unsafe {
                            let _ = ShowWindow(data.main_hwnd, SW_SHOWNOACTIVATE);
                        }

                        let mut target_rect = RECT::default();
                        if unsafe { GetWindowRect(data.target_hwnd, &mut target_rect).is_ok() } {
                            let new_x = target_rect.left + data.offset_x;
                            let new_y = target_rect.top + data.offset_y;

                            unsafe {
                                let _ = SetWindowPos(
                                    data.main_hwnd,
                                    None,
                                    new_x,
                                    new_y,
                                    0,
                                    0,
                                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                                );
                            }
                        }
                    }
                }

                EVENT_SYSTEM_FOREGROUND => {
                }

                _ => {}
            }
        });
    }
}

impl Drop for MagneticManager {
    fn drop(&mut self) {
        self.stop();
    }
}

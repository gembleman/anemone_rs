use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::rc::Rc;

use windows_core::{Error, HRESULT};
use windows_sys::Win32::{
    Foundation::{GetLastError, HMODULE, HWND, POINT, RECT},
    Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
        MonitorFromPoint, MonitorFromRect, UpdateWindow,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetWindowRect, IDC_ARROW, IsWindow, LWA_ALPHA, LoadCursorW, LoadIconW, MSG,
        PostQuitMessage, RegisterClassExW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        SetLayeredWindowAttributes, SetWindowPos, TranslateMessage, WNDCLASSEXW, WNDPROC,
        WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    },
};
use windows_sys::core::PCWSTR;
type Result<T> = windows_core::Result<T>;

use super::commands::show_hotkey_registration_failures;
use super::{
    APP, App, CLASS_NAME, PARENT_CLASS_NAME, WINDOW_TITLE, backlog::BacklogStore,
    services::AppServices, state, window_proc::MIN_WINDOW_SIZE,
};
use crate::clipboard::ClipboardWatcher;
use crate::config::{Config, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH};
use crate::d2d::D2DRenderer;
use crate::dialogs::helpers::dispatch_resource_dialog_message;
use crate::hotkey::HotkeyManager;
use crate::menu::ContextMenu;
use crate::tray::{self, TrayIcon};

const APP_ICON_ID: u32 = 1;

#[cfg(feature = "benchmark")]
use super::bench;

struct AppCleanupGuard;

impl Drop for AppCleanupGuard {
    fn drop(&mut self) {
        APP.with(|cell| {
            let Ok(mut slot) = cell.try_borrow_mut() else {
                tracing::error!("APP remained borrowed during cleanup");
                return;
            };
            if let Some(app) = slot.take()
                && let Ok(app) = app.try_borrow()
            {
                app.services.translation_ui.unregister(app.hwnd);
                app.services.config_save.shutdown();
                if let Err(error) = app.model.config.committed().save() {
                    tracing::error!("설정 저장 실패: {error}");
                }
                app.services.shutdown();
            }
        });
    }
}

struct CreatedWindows {
    parent: HWND,
    main: Option<HWND>,
}

impl Drop for CreatedWindows {
    fn drop(&mut self) {
        unsafe {
            if let Some(hwnd) = self.main
                && IsWindow(hwnd) != 0
            {
                let _ = DestroyWindow(hwnd);
            }
            if IsWindow(self.parent) != 0 {
                let _ = DestroyWindow(self.parent);
            }
        }
    }
}

impl App {
    pub fn run() -> Result<()> {
        let _cleanup = AppCleanupGuard;
        unsafe { Self::run_inner() }
    }

    unsafe fn run_inner() -> Result<()> {
        unsafe {
            let instance = GetModuleHandleW(null());
            if instance.is_null() {
                return Err(last_win_error());
            }

            Self::register_class(instance, PARENT_CLASS_NAME, Some(Self::parent_wndproc))?;
            Self::register_class(instance, CLASS_NAME, Some(Self::wndproc))?;

            let mut created_windows = Self::create_parent_window(instance)?;

            let config = Config::load_or_default();
            let (hwnd, initial_client_width, initial_client_height, taskbar_created_msg) =
                Self::create_main_window(instance, created_windows.parent, &config)?;
            created_windows.main = Some(hwnd);

            let app = Self::build_app(
                hwnd,
                taskbar_created_msg,
                config,
                initial_client_width,
                initial_client_height,
            )?;

            APP.with(|cell| {
                *cell.borrow_mut() = Some(app.clone());
            });

            Self::start_runtime(&app, hwnd)?;

            Self::run_message_loop()
        }
    }

    unsafe fn create_parent_window(instance: HMODULE) -> Result<CreatedWindows> {
        unsafe {
            let hwnd_parent = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                PARENT_CLASS_NAME,
                WINDOW_TITLE,
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd_parent.is_null() {
                return Err(last_win_error());
            }
            Ok(CreatedWindows {
                parent: hwnd_parent,
                main: None,
            })
        }
    }

    unsafe fn create_main_window(
        instance: HMODULE,
        hwnd_parent: HWND,
        config: &Config,
    ) -> Result<(HWND, i32, i32, u32)> {
        unsafe {
            let saved_position = config.window_x.zip(config.window_y);
            let saved_size = config
                .window_width
                .zip(config.window_height)
                .filter(|&(width, height)| width > 0 && height > 0);

            let (create_width, create_height) =
                saved_size.unwrap_or((DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT));
            let default_monitor = primary_monitor_rect();
            let (create_x, create_y) = saved_position.unwrap_or_else(|| {
                default_monitor
                    .map(|rect| centered_position(rect, create_width, create_height))
                    .unwrap_or((0, 0))
            });
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                CLASS_NAME,
                WINDOW_TITLE,
                WS_POPUP,
                create_x,
                create_y,
                create_width,
                create_height,
                hwnd_parent,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err(last_win_error());
            }

            let initial_dpi = crate::dpi::dpi_for_window(hwnd);
            let min_size = crate::dpi::scale(MIN_WINDOW_SIZE, initial_dpi).max(1);
            let (initial_width, initial_height) = saved_size.map_or_else(
                || {
                    (
                        crate::dpi::scale(DEFAULT_WINDOW_WIDTH, initial_dpi).max(1),
                        crate::dpi::scale(DEFAULT_WINDOW_HEIGHT, initial_dpi).max(1),
                    )
                },
                |(width, height)| (width.max(min_size), height.max(min_size)),
            );
            let (initial_x, initial_y) =
                on_screen_position(saved_position, initial_width, initial_height);
            if SetWindowPos(
                hwnd,
                null_mut(),
                initial_x,
                initial_y,
                initial_width,
                initial_height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            ) == 0
            {
                return Err(last_win_error());
            }
            let mut client_rect = RECT::default();
            if GetClientRect(hwnd, &mut client_rect) == 0 {
                return Err(last_win_error());
            }
            let initial_client_width = (client_rect.right - client_rect.left).max(1);
            let initial_client_height = (client_rect.bottom - client_rect.top).max(1);

            if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
                return Err(last_win_error());
            }

            let taskbar_created_msg = tray::register_taskbar_created_message();
            Self::set_taskbar_created_message(taskbar_created_msg);

            Ok((
                hwnd,
                initial_client_width,
                initial_client_height,
                taskbar_created_msg,
            ))
        }
    }

    fn build_app(
        hwnd: HWND,
        taskbar_created_msg: u32,
        config: Config,
        initial_client_width: i32,
        initial_client_height: i32,
    ) -> Result<Rc<RefCell<App>>> {
        let d2d_renderer = D2DRenderer::new()?;
        tracing::info!("Direct2D renderer initialized");

        let services = AppServices::new(hwnd);
        let action_queue = Rc::new(RefCell::new(VecDeque::new()));
        let hook_merge_ms = super::config_hook_merge_ms(&config);

        Ok(Rc::new(RefCell::new(App {
            hwnd,
            model: state::AppModel {
                config: super::config_state::ConfigState::new(config),
                backlog: BacklogStore::new(),
                runtime: state::AppState {
                    client_size: state::ClientSize::new(
                        initial_client_width,
                        initial_client_height,
                    ),
                    resizing: false,
                    pending_resize: None,
                    original_text: String::new(),
                    translated_text: "아네모네 시작됨 - 클립보드를 복사해보세요".to_string(),
                    overlay_notice: None,
                    notice_shows_window: false,
                    pending_translation: None,
                    clipboard_debounce: state::ClipboardDebounce::default(),
                    hook_session: None,
                    hook_merger: crate::hook::text_bridge::TextMerger::new(hook_merge_ms),
                    hook_text_queue: std::collections::VecDeque::new(),
                    overlay_view: state::OverlayView::Live,
                },
            },
            action_queue: action_queue.clone(),
            services,
            tray: TrayIcon::new(),
            tray_restore_attempts: 0,
            menu: ContextMenu::new()?,
            hotkey: None,
            clipboard: ClipboardWatcher::new(hwnd),
            translate_dialog_session: None,
            file_trans_dialog_session: None,
            settings_dialog_active: false,
            context_menu_active: false,
            next_clipboard_pause_session: 1,
            taskbar_created_msg,
            magnetic: None,
            d2d_renderer: Some(d2d_renderer),
            composition: None,
            composition_init_failures: 0,
            composition_retry_scheduled: false,
            frame_retry_scheduled: false,
            hook_merge_timer_active: false,
            last_render_diagnostic: None,
            window_region: Default::default(),
            pending_update: None,
            update_operation: None,
            staged_update: None,
        })))
    }

    unsafe fn start_runtime(app: &Rc<RefCell<App>>, hwnd: HWND) -> Result<()> {
        unsafe {
            let (should_start_clipboard, hotkey_failures) = {
                let mut app_ref = app.borrow_mut();

                if !app_ref.tray.create(hwnd, APP_ICON_ID) {
                    app_ref.schedule_tray_restore(hwnd);
                }

                let mut hotkey = HotkeyManager::new(hwnd);
                let hotkey_failures = hotkey.apply(&app_ref.model.config.committed().hotkeys);
                app_ref.hotkey = Some(hotkey);

                (
                    app_ref.model.config.effective().clipboard_watch,
                    hotkey_failures,
                )
            };
            Self::drain_deferred_messages(app);

            if should_start_clipboard {
                let mut app_ref = app.borrow_mut();
                if let Err(error) = app_ref.clipboard.start() {
                    app_ref.model.config.reconcile(
                        |config| &mut config.clipboard_watch,
                        true,
                        false,
                    );
                    tracing::error!("Failed to start clipboard listener: {error}");
                }
            }
            Self::drain_deferred_messages(app);

            {
                let mut app_ref = app.borrow_mut();
                app_ref.sync_window_state();
                if let Err(e) = app_ref.paint() {
                    tracing::warn!("initial paint failed: {e}");
                }
                #[cfg(feature = "benchmark")]
                {
                    let ran_bench = if let Some(iters) = bench::paint_bench_detailed_iters() {
                        app_ref.run_paint_bench_detailed(iters);
                        true
                    } else if let Some(iters) = bench::paint_bench_iters() {
                        app_ref.run_paint_bench(iters);
                        true
                    } else {
                        false
                    };

                    if ran_bench {
                        PostQuitMessage(0);
                    }
                }
            }
            Self::drain_deferred_messages(app);

            {
                let app_ref = app.borrow();
                app_ref.maybe_start_auto_update_check();
            }

            let _ = UpdateWindow(hwnd);

            if std::env::var_os("ANEMONE_SMOKE_EXIT").as_deref() == Some(std::ffi::OsStr::new("1"))
            {
                PostQuitMessage(0);
            }

            show_hotkey_registration_failures(hwnd, &hotkey_failures);

            Ok(())
        }
    }

    unsafe fn run_message_loop() -> Result<()> {
        unsafe {
            let mut msg: MSG = zeroed();
            loop {
                let status = GetMessageW(&mut msg, null_mut(), 0, 0);
                if status == 0 {
                    break;
                }
                if status == -1 {
                    let error = Error::from_hresult(HRESULT::from_win32(GetLastError()));
                    tracing::error!("GetMessageW failed: {error}");
                    return Err(error);
                }
                if dispatch_resource_dialog_message(&msg) {
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            Ok(())
        }
    }

    fn register_class(instance: HMODULE, class_name: PCWSTR, wndproc: WNDPROC) -> Result<()> {
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: wndproc,
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: LoadIconW(instance, APP_ICON_ID as usize as *const u16),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class_name,
                hIconSm: null_mut(),
            };

            if wc.hIcon.is_null() || wc.hCursor.is_null() {
                return Err(last_win_error());
            }

            let atom = RegisterClassExW(&wc);
            if atom == 0 {
                return Err(Error::from_hresult(HRESULT::from_win32(GetLastError())));
            }
            Ok(())
        }
    }
}

fn on_screen_position(saved: Option<(i32, i32)>, width: i32, height: i32) -> (i32, i32) {
    saved
        .filter(|&(x, y)| rect_intersects_monitor(x, y, width, height))
        .unwrap_or_else(|| {
            primary_monitor_rect()
                .map(|rect| centered_position(rect, width, height))
                .unwrap_or((0, 0))
        })
}

pub(super) fn move_onto_screen(hwnd: HWND) {
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        tracing::warn!("GetWindowRect failed while checking the window position");
        return;
    }
    let position = on_screen_position(
        Some((rect.left, rect.top)),
        rect.right - rect.left,
        rect.bottom - rect.top,
    );
    if position == (rect.left, rect.top) {
        return;
    }
    let moved = unsafe {
        SetWindowPos(
            hwnd,
            null_mut(),
            position.0,
            position.1,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
    if moved == 0 {
        tracing::warn!("SetWindowPos failed while moving the window onto a monitor");
    }
}

fn rect_intersects_monitor(x: i32, y: i32, width: i32, height: i32) -> bool {
    let rect = RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    !unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_null()
}

fn primary_monitor_rect() -> Option<RECT> {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info.rcMonitor)
    }
}

fn centered_position(monitor: RECT, width: i32, height: i32) -> (i32, i32) {
    (
        monitor.left + (monitor.right - monitor.left - width) / 2,
        monitor.top + (monitor.bottom - monitor.top - height) / 2,
    )
}

fn last_win_error() -> Error {
    Error::from_hresult(HRESULT::from_win32(unsafe { GetLastError() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_left_off_every_monitor_is_moved_back() {
        let class = crate::win32::to_wide("STATIC");
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                null(),
                WS_POPUP,
                1_000_000,
                1_000_000,
                200,
                100,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            )
        };
        assert!(!hwnd.is_null());

        move_onto_screen(hwnd);
        let mut rect = RECT::default();
        assert_ne!(unsafe { GetWindowRect(hwnd, &mut rect) }, 0);
        let on_screen = rect_intersects_monitor(rect.left, rect.top, 200, 100);
        unsafe {
            DestroyWindow(hwnd);
        }
        assert!(on_screen);
    }

    #[test]
    fn centered_position_handles_monitor_origin() {
        let monitor = RECT {
            left: -1920,
            top: -100,
            right: 0,
            bottom: 980,
        };
        assert_eq!(centered_position(monitor, 400, 200), (-1160, 340));
    }
}

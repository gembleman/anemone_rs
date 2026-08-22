use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::zeroed;
use std::ptr::null_mut;
use std::rc::Rc;

use windows::{
    Win32::{
        Foundation::{COLORREF, GetLastError, HMODULE, HWND, RECT},
        Graphics::Gdi::{HBRUSH, UpdateWindow},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DestroyWindow, DispatchMessageW,
            GetClientRect, GetMessageW, HICON, IDC_ARROW, IsWindow, LWA_ALPHA, LoadCursorW,
            LoadIconW, MSG, PostQuitMessage, RegisterClassExW, SWP_NOACTIVATE, SWP_NOZORDER,
            SetLayeredWindowAttributes, SetWindowPos, TranslateMessage, WNDCLASSEXW, WNDPROC,
            WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        },
    },
    core::{Error, HRESULT, PCWSTR, Result},
};

use super::{
    APP, App, CLASS_NAME, PARENT_CLASS_NAME, WINDOW_TITLE, backlog::BacklogStore,
    services::AppServices, state,
};
use crate::clipboard::ClipboardWatcher;
use crate::config::Config;
use crate::d2d::D2DRenderer;
use crate::dialogs::helpers::dispatch_resource_dialog_message;
use crate::hotkey::HotkeyManager;
use crate::menu::ContextMenu;
use crate::tray::{self, TrayIcon};

const APP_ICON_ID: u32 = 1;
const INITIAL_WINDOW_WIDTH: i32 = 400;
const INITIAL_WINDOW_HEIGHT: i32 = 200;
const INITIAL_WINDOW_X: i32 = 100;
const INITIAL_WINDOW_Y: i32 = 100;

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
                if let Err(error) = app.model.config.save() {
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
                && IsWindow(Some(hwnd)).as_bool()
            {
                let _ = DestroyWindow(hwnd);
            }
            if IsWindow(Some(self.parent)).as_bool() {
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
            let instance = GetModuleHandleW(None)?;

            Self::register_class(instance, PARENT_CLASS_NAME, Some(Self::parent_wndproc))?;
            Self::register_class(instance, CLASS_NAME, Some(Self::wndproc))?;

            let hwnd_parent = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                PARENT_CLASS_NAME,
                WINDOW_TITLE,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let mut created_windows = CreatedWindows {
                parent: hwnd_parent,
                main: None,
            };

            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                CLASS_NAME,
                WINDOW_TITLE,
                WS_POPUP,
                INITIAL_WINDOW_X,
                INITIAL_WINDOW_Y,
                INITIAL_WINDOW_WIDTH,
                INITIAL_WINDOW_HEIGHT,
                Some(hwnd_parent),
                None,
                Some(instance.into()),
                None,
            )?;
            created_windows.main = Some(hwnd);

            let initial_dpi = crate::dpi::dpi_for_window(hwnd);
            let initial_x = crate::dpi::scale(INITIAL_WINDOW_X, initial_dpi);
            let initial_y = crate::dpi::scale(INITIAL_WINDOW_Y, initial_dpi);
            let initial_width = crate::dpi::scale(INITIAL_WINDOW_WIDTH, initial_dpi).max(1);
            let initial_height = crate::dpi::scale(INITIAL_WINDOW_HEIGHT, initial_dpi).max(1);
            SetWindowPos(
                hwnd,
                None,
                initial_x,
                initial_y,
                initial_width,
                initial_height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            let mut client_rect = RECT::default();
            GetClientRect(hwnd, &mut client_rect)?;
            let initial_client_width = (client_rect.right - client_rect.left).max(1);
            let initial_client_height = (client_rect.bottom - client_rect.top).max(1);

            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;

            let taskbar_created_msg = tray::register_taskbar_created_message();
            Self::set_taskbar_created_message(taskbar_created_msg);

            let d2d_renderer = D2DRenderer::new()?;
            tracing::info!("Direct2D renderer initialized");

            let config = Config::load_or_default();
            let services = AppServices::new(hwnd);
            let action_queue = Rc::new(RefCell::new(VecDeque::new()));
            let hook_merge_ms = super::config_hook_merge_ms(&config);

            let app = Rc::new(RefCell::new(App {
                hwnd,
                model: state::AppModel {
                    config,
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
                        pending_translation: None,
                        clipboard_debounce: state::ClipboardDebounce::default(),
                        hook_session: None,
                        hook_merger: crate::hook::text_bridge::TextMerger::new(hook_merge_ms),
                    },
                },
                action_queue: action_queue.clone(),
                services,
                tray: TrayIcon::new(),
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
                hit_region: Vec::new(),
                full_hit_region: true,
                pending_update: None,
                update_operation_in_progress: false,
            }));

            APP.with(|cell| {
                *cell.borrow_mut() = Some(app.clone());
            });

            let should_start_clipboard = {
                let mut app_ref = app.borrow_mut();

                app_ref.tray.create(hwnd, APP_ICON_ID)?;

                let mut hotkey = HotkeyManager::new(hwnd);
                if let Err(e) = hotkey.register_from_config(&app_ref.model.config.hotkeys) {
                    tracing::warn!("Failed to register hotkeys: {e}");
                }
                app_ref.hotkey = Some(hotkey);

                app_ref.model.config.clipboard_watch
            };
            Self::drain_deferred_messages(&app);

            if should_start_clipboard {
                let mut app_ref = app.borrow_mut();
                if let Err(error) = app_ref.clipboard.start() {
                    app_ref.model.config.clipboard_watch = false;
                    tracing::error!("Failed to start clipboard listener: {error}");
                }
            }
            Self::drain_deferred_messages(&app);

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
            Self::drain_deferred_messages(&app);

            {
                let app_ref = app.borrow();
                app_ref.maybe_start_auto_update_check();
            }

            let _ = UpdateWindow(hwnd);

            if std::env::var_os("ANEMONE_SMOKE_EXIT").as_deref() == Some(std::ffi::OsStr::new("1"))
            {
                PostQuitMessage(0);
            }

            let mut msg: MSG = zeroed();
            loop {
                let status = GetMessageW(&mut msg, None, 0, 0).0;
                if status == 0 {
                    break;
                }
                if status == -1 {
                    let error = Error::from_hresult(HRESULT::from_win32(GetLastError().0));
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
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: wndproc,
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance.into(),
                hIcon: LoadIconW(
                    Some(instance.into()),
                    PCWSTR(APP_ICON_ID as usize as *const u16),
                )?,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH(null_mut()),
                lpszMenuName: PCWSTR::null(),
                lpszClassName: class_name,
                hIconSm: HICON::default(),
            };

            let atom = RegisterClassExW(&wc);
            if atom == 0 {
                return Err(Error::from_hresult(HRESULT::from_win32(GetLastError().0)));
            }
            Ok(())
        }
    }
}

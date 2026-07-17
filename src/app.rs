use std::cell::RefCell;
use std::mem::zeroed;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::Arc;

use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET},
            Gdi::{BeginPaint, ClientToScreen, EndPaint, HBRUSH, PAINTSTRUCT, UpdateWindow},
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

use crate::clipboard::ClipboardWatcher;
use crate::config::Config;
use crate::constants::{
    INITIAL_WINDOW_HEIGHT, INITIAL_WINDOW_WIDTH, INITIAL_WINDOW_X, INITIAL_WINDOW_Y,
    MIN_WINDOW_SIZE, RESIZE_BORDER_WIDTH,
    WM_APP_REFRESH, WM_DEFERRED_CLIPBOARD, WM_TRANSLATION_COMPLETE, WM_TRAY_ICON,
};
use crate::d2d::D2DRenderer;
use crate::d2d_composition::CompositionRenderer;
use crate::dialogs::helpers::Dialog;
use crate::dialogs::{
    BacklogDialog, FileTransDialog, HookSettingsDialog, LogEntry, SettingsDialog,
    TranslateDialog, add_to_backlog,
};
use crate::hotkey::HotkeyManager;
use crate::magnetic::MagneticManager;
use crate::menu::{self, ContextMenu};
use crate::translation::{request_translation, take_response, unregister_translation_hwnd};
use crate::tray::{self, TrayIcon};
use crate::window::{self, TextRenderStyle};

const CLASS_NAME: PCWSTR = w!("AnemoneWindowClass");
const PARENT_CLASS_NAME: PCWSTR = w!("AnemoneParentClass");
const WINDOW_TITLE: PCWSTR = w!("아네모네");

fn should_translate_clipboard_text(
    text: &str,
    auto_detect: bool,
    source_lang: isolang::Language,
) -> bool {
    !auto_detect || crate::translation::is_source_language(text, source_lang)
}

pub struct App {
    hwnd: HWND,
    width: i32,
    height: i32,
    config: Rc<RefCell<Config>>,
    tray: TrayIcon,
    menu: ContextMenu,
    hotkey: Option<HotkeyManager>,
    clipboard: ClipboardWatcher,
    taskbar_created_msg: u32,
    settings_hwnd: Option<HWND>,
    translate_hwnd: Option<HWND>,
    backlog_hwnd: Option<HWND>,
    file_trans_hwnd: Option<HWND>,
    hook_settings_hwnd: Option<HWND>,
    magnetic: Option<MagneticManager>,
    current_text: String,
    d2d_renderer: Option<D2DRenderer>,
    composition: Option<CompositionRenderer>,
    pending_original_text: Option<String>,
    hit_region: Vec<RECT>,
}

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
}

impl App {
    pub fn run() -> Result<()> {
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

            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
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

            let taskbar_created_msg = tray::register_taskbar_created_message();

            let d2d_renderer = D2DRenderer::new()?;
            tracing::info!("Direct2D renderer initialized");

            let config = Rc::new(RefCell::new(Config::load_or_default()));

            let app = Rc::new(RefCell::new(App {
                hwnd,
                width: INITIAL_WINDOW_WIDTH,
                height: INITIAL_WINDOW_HEIGHT,
                config,
                tray: TrayIcon::new(),
                menu: ContextMenu::new()?,
                hotkey: None,
                clipboard: ClipboardWatcher::new(hwnd),
                taskbar_created_msg,
                settings_hwnd: None,
                translate_hwnd: None,
                backlog_hwnd: None,
                file_trans_hwnd: None,
                hook_settings_hwnd: None,
                magnetic: None,
                current_text: "아네모네 시작됨 - 클립보드를 복사해보세요".to_string(),
                d2d_renderer: Some(d2d_renderer),
                composition: None,
                pending_original_text: None,
                hit_region: Vec::new(),
            }));

            APP.with(|cell| {
                *cell.borrow_mut() = Some(app.clone());
            });

            let should_start_clipboard = {
                let mut app_ref = app.borrow_mut();

                app_ref.tray.create(hwnd, 0)?;

                let mut hotkey = HotkeyManager::new(hwnd);
                if let Err(e) = hotkey.register_defaults() {
                    tracing::warn!("Failed to register hotkeys: {e}");
                }
                app_ref.hotkey = Some(hotkey);

                app_ref.config.borrow().clipboard_watch
            };

            if should_start_clipboard {
                let mut app_ref = app.borrow_mut();
                app_ref.clipboard.start();
            }

            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = UpdateWindow(hwnd);

            {
                let mut app_ref = app.borrow_mut();
                app_ref.sync_window_state();
                if let Err(e) = app_ref.paint() {
                    tracing::warn!("initial paint failed: {e}");
                }
                let ran_bench = if let Some(iters) = crate::bench::paint_bench_detailed_iters() {
                    app_ref.run_paint_bench_detailed(iters);
                    true
                } else if let Some(iters) = crate::bench::paint_bench_iters() {
                    app_ref.run_paint_bench(iters);
                    true
                } else {
                    false
                };

                if ran_bench {
                    PostQuitMessage(0);
                }
            }

            let mut msg: MSG = zeroed();
            while GetMessageW(&mut msg, None, 0, 0).into() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            APP.with(|cell| {
                *cell.borrow_mut() = None;
            });
            crate::translation::shutdown();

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
                hIcon: LoadIconW(None, IDI_APPLICATION)?,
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

    fn text_layout_extent(size: i32, margin: i32) -> f32 {
        size.saturating_sub(margin.saturating_mul(2)).max(1) as f32
    }

    fn paint(&mut self) -> Result<()> {
        use crate::bench::{phase_now, phase_record, PhaseField};

        let t = phase_now();
        if self.composition.is_none() {
            let Some(d2d_renderer) = self.d2d_renderer.as_ref() else {
                tracing::warn!("paint: d2d_renderer 미초기화 — 합성 렌더러 부착 보류");
                return Ok(());
            };
            match CompositionRenderer::new(self.hwnd, d2d_renderer.factory()) {
                Ok(c) => {
                    tracing::info!("DComp composition renderer initialized");
                    self.composition = Some(c);
                }
                Err(e) => {
                    tracing::error!("CompositionRenderer init failed: {e}");
                    return Ok(());
                }
            }
        }
        let t = phase_record(PhaseField::LazyInit, t);

        let cfg = self.config.borrow();

        let background_visible = cfg.background_visible;
        let background_color = cfg.background_color;
        let border_visible = cfg.border_visible;
        let border_width = cfg.border_width;
        let border_color = cfg.border_color;

        let text_style = &cfg.translation_style;
        let render_style = TextRenderStyle {
            font_size: text_style.size,
            font_face: Arc::from(text_style.font_face.as_str()),
            font_style: text_style.font_style,
            color: text_style.color_primary,
            outline1_size: text_style.outline1_size,
            outline1_color: text_style.color_outline1,
            outline2_size: text_style.outline2_size,
            outline2_color: text_style.color_outline2,
            shadow_enabled: text_style.shadow_enabled,
            shadow_color: text_style.color_shadow,
            shadow_offset_x: cfg.shadow_offset_x,
            shadow_offset_y: cfg.shadow_offset_y,
        };
        let margin_x = cfg.text_margin_x;
        let margin_y = cfg.text_margin_y;

        drop(cfg);

        let composition = match self.composition.as_ref() {
            Some(c) => c,
            None => return Ok(()),
        };
        let renderer = match self.d2d_renderer.as_mut() {
            Some(r) => r,
            None => return Ok(()),
        };
        let t = phase_record(PhaseField::Setup, t);

        if !composition.wait_for_back_buffer(1000) {
            tracing::warn!("DComp wait_for_back_buffer timed out or failed; skipping paint");
            return Ok(());
        }
        let t = phase_record(PhaseField::SwapChainWait, t);

        let ctx = composition.begin_draw();

        renderer.configure_frame(ctx);

        let clear_color = if background_visible { background_color } else { 0 };
        renderer.clear(ctx, clear_color);
        let t = phase_record(PhaseField::BeginClear, t);

        if border_visible
            && let Err(e) = renderer.draw_border(ctx, self.width, self.height, border_width, border_color)
        {
            tracing::error!("D2D draw_border failed: {e}");
        }
        let t = phase_record(PhaseField::Border, t);

        if !self.current_text.is_empty() {
            let max_width = Self::text_layout_extent(self.width, margin_x);
            let max_height = Self::text_layout_extent(self.height, margin_y);
            if let Err(e) = renderer.draw_text(
                ctx,
                &self.current_text,
                crate::d2d::TextBox {
                    x: margin_x as f32,
                    y: margin_y as f32,
                    max_width,
                    max_height,
                },
                &render_style,
            ) {
                tracing::error!("D2D draw_text failed: {e}");
            }
        }
        let t = phase_record(PhaseField::Text, t);

        if let Err(e) = composition.end_draw() {
            if Self::is_device_lost(&e) {
                tracing::warn!("DComp end_draw: device lost ({e}), recreating stack");
                self.handle_device_lost();
                return Ok(());
            }
            tracing::error!("DComp end_draw failed: {e}");
        }
        let t = phase_record(PhaseField::EndDraw, t);

        if let Err(e) = composition.present(0) {
            if Self::is_device_lost(&e) {
                tracing::warn!("DComp present: device lost ({e}), recreating stack");
                self.handle_device_lost();
                return Ok(());
            }
            tracing::error!("DComp present failed: {e}");
        }
        let t = phase_record(PhaseField::Present, t);

        self.hit_region.clear();
        if !background_visible && !self.current_text.is_empty() {
            let max_width = Self::text_layout_extent(self.width, margin_x);
            let max_height = Self::text_layout_extent(self.height, margin_y);
            let shadow_inflate = if render_style.shadow_enabled {
                render_style
                    .shadow_offset_x
                    .saturating_abs()
                    .saturating_add(render_style.shadow_offset_y.saturating_abs())
            } else {
                0
            };
            let inflate = (render_style.outline1_size
                + render_style.outline2_size
                + shadow_inflate
                + 1) as f32;
            if let Some(d2d) = self.d2d_renderer.as_mut() {
                match d2d.compute_text_line_rects(
                    &self.current_text,
                    &render_style,
                    crate::d2d::TextBox {
                        x: margin_x as f32,
                        y: margin_y as f32,
                        max_width,
                        max_height,
                    },
                    inflate,
                ) {
                    Ok(rects) => self.hit_region = rects,
                    Err(e) => tracing::warn!("compute_text_line_rects failed: {e}"),
                }
            }
        }
        let _ = phase_record(PhaseField::HitRegion, t);

        Ok(())
    }

    fn is_device_lost(e: &Error) -> bool {
        let code = e.code();
        code == D2DERR_RECREATE_TARGET
            || code == DXGI_ERROR_DEVICE_REMOVED
            || code == DXGI_ERROR_DEVICE_RESET
    }

    fn handle_device_lost(&mut self) {
        self.composition = None;
        if let Some(d2d) = self.d2d_renderer.as_mut() {
            d2d.invalidate_device_caches();
        }
    }

    fn run_paint_bench(&mut self, iters: usize) {
        let was_watching = self.clipboard.is_watching();
        if was_watching {
            self.clipboard.stop();
        }

        const WARMUP: usize = 16;
        for _ in 0..WARMUP {
            if let Err(e) = self.paint() {
                tracing::warn!("bench warmup paint failed: {e}");
                return;
            }
        }

        let mut acc = crate::bench::BenchAccumulator::with_capacity(iters);
        for _ in 0..iters {
            let t0 = acc.timer().now();
            if let Err(e) = self.paint() {
                tracing::warn!("bench paint failed: {e}");
                if was_watching {
                    self.clipboard.start();
                }
                return;
            }
            let t1 = acc.timer().now();
            acc.push(t1 - t0);
        }
        acc.report("paint");

        if was_watching {
            self.clipboard.start();
        }
    }

    fn run_paint_bench_detailed(&mut self, iters: usize) {
        const WARMUP: usize = 16;

        let was_watching = self.clipboard.is_watching();
        if was_watching {
            self.clipboard.stop();
        }

        let no_outline = crate::bench::bench_disable_outline();
        let saved_style = if no_outline {
            let mut cfg = self.config.borrow_mut();
            let original = cfg.translation_style.clone();
            cfg.translation_style.outline1_size = 0;
            cfg.translation_style.outline2_size = 0;
            cfg.translation_style.shadow_enabled = false;
            Some(original)
        } else {
            None
        };

        let force_cache_miss = crate::bench::bench_force_cache_miss();
        let saved_text = if force_cache_miss {
            Some(self.current_text.clone())
        } else {
            None
        };

        for _ in 0..WARMUP {
            if let Err(e) = self.paint() {
                tracing::warn!("bench detailed warmup paint failed: {e}");
                if let Some(s) = saved_style {
                    self.config.borrow_mut().translation_style = s;
                }
                if let Some(t) = saved_text {
                    self.current_text = t;
                }
                if was_watching {
                    self.clipboard.start();
                }
                return;
            }
        }

        let mut phased = crate::bench::PhasedBenchAccumulator::with_capacity(iters);
        let outer_timer = crate::bench::QpcTimer::new();
        for i in 0..iters {
            if let Some(orig) = saved_text.as_ref() {
                self.current_text = format!("{}#{}", orig, i);
            }
            crate::bench::phase_begin();
            let t0 = outer_timer.now();
            if let Err(e) = self.paint() {
                tracing::warn!("bench detailed paint failed: {e}");
                crate::bench::phase_end();
                if let Some(s) = saved_style {
                    self.config.borrow_mut().translation_style = s;
                }
                if let Some(t) = saved_text {
                    self.current_text = t;
                }
                if was_watching {
                    self.clipboard.start();
                }
                return;
            }
            let t1 = outer_timer.now();
            if let Some(rec) = crate::bench::phase_end() {
                phased.push(&rec, t1 - t0);
            }
        }
        phased.report();

        if let Some(s) = saved_style {
            self.config.borrow_mut().translation_style = s;
        }
        if let Some(t) = saved_text {
            self.current_text = t;
        }
        if was_watching {
            self.clipboard.start();
        }
    }

    fn resize(&mut self, width: i32, height: i32) -> Result<()> {
        if width <= 0 || height <= 0 {
            return Ok(());
        }

        self.width = width;
        self.height = height;

        let resize_failed = if let Some(composition) = self.composition.as_mut() {
            match composition.resize(width as u32, height as u32) {
                Ok(()) => false,
                Err(e) => {
                    tracing::error!("CompositionRenderer.resize failed: {e}");
                    true
                }
            }
        } else {
            false
        };
        if resize_failed {
            self.handle_device_lost();
        }

        self.paint()
    }

    fn show_context_menu(&mut self, x: i32, y: i32) -> Result<()> {
        self.menu.build(&self.config.borrow())?;
        self.menu.show(self.hwnd, x, y)
    }

    fn handle_menu_command(&mut self, cmd: u16) -> Result<()> {
        match cmd {
            menu::id::WINDOW_SHOW => {
                let mut cfg = self.config.borrow_mut();
                cfg.toggle_window_visible();
                let visible = cfg.window_visible;
                drop(cfg);
                window::set_window_visible(self.hwnd, visible);
            }
            menu::id::CLICK_THROUGH => {
                let mut cfg = self.config.borrow_mut();
                cfg.toggle_click_through();
                let click_through = cfg.click_through;
                drop(cfg);
                window::set_click_through(self.hwnd, click_through);
            }
            menu::id::CLIPBOARD_WATCH => {
                let mut cfg = self.config.borrow_mut();
                cfg.toggle_clipboard_watch();
                let watch = cfg.clipboard_watch;
                drop(cfg);
                if watch {
                    self.clipboard.start();
                } else {
                    self.clipboard.stop();
                }
            }
            menu::id::BACKGROUND_TOGGLE => {
                self.config.borrow_mut().toggle_background_visible();
                self.paint()?;
            }
            menu::id::BORDER_TOGGLE => {
                self.config.borrow_mut().toggle_border_visible();
                self.paint()?;
            }
            menu::id::MAGNETIC_MODE => {
                self.toggle_magnetic_mode();
            }
            menu::id::SETTINGS => {
                self.open_settings_dialog();
            }
            menu::id::TRANSLATE => {
                self.open_translate_dialog();
            }
            menu::id::BACKLOG => {
                self.open_backlog_dialog();
            }
            menu::id::FILE_TRANS => {
                self.open_file_trans_dialog();
            }
            menu::id::HOOK_SETTINGS => {
                self.open_hook_settings_dialog();
            }
            menu::id::TEXT_SIZE_UP => {
                let mut cfg = self.config.borrow_mut();
                let new_size = (cfg.translation_style.size + 1).min(100);
                cfg.translation_style.size = new_size;
                cfg.name_style.size = new_size;
                cfg.original_style.size = new_size;
                drop(cfg);
                self.paint()?;
            }
            menu::id::TEXT_SIZE_DOWN => {
                let mut cfg = self.config.borrow_mut();
                let new_size = (cfg.translation_style.size - 1).max(6);
                cfg.translation_style.size = new_size;
                cfg.name_style.size = new_size;
                cfg.original_style.size = new_size;
                drop(cfg);
                self.paint()?;
            }
            menu::id::EXIT => unsafe {
                if let Err(e) = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) {
                    tracing::error!("PostMessageW(WM_CLOSE) failed: {e}");
                }
            },
            _ => {}
        }
        Ok(())
    }

    fn open_dialog_generic<F, E>(
        hwnd_storage: &mut Option<HWND>,
        dialog_name: &str,
        create_fn: F,
    ) where
        F: FnOnce() -> std::result::Result<HWND, E>,
        E: std::fmt::Display,
    {
        if let Some(hwnd) = *hwnd_storage {
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() {
                    let _ = SetForegroundWindow(hwnd);
                    return;
                }
            }
        }

        match create_fn() {
            Ok(hwnd) => {
                *hwnd_storage = Some(hwnd);
            }
            Err(e) => {
                tracing::error!("Failed to open {} dialog: {}", dialog_name, e);
            }
        }
    }

    fn open_settings_dialog(&mut self) {
        let main_hwnd = self.hwnd;
        let config = self.config.clone();
        Self::open_dialog_generic(
            &mut self.settings_hwnd,
            "settings",
            || SettingsDialog::show(main_hwnd, config, None),
        );
    }

    fn open_translate_dialog(&mut self) {
        let main_hwnd = self.hwnd;
        let config = self.config.clone();
        Self::open_dialog_generic(
            &mut self.translate_hwnd,
            "translate",
            || TranslateDialog::show(main_hwnd, config),
        );
    }

    fn open_backlog_dialog(&mut self) {
        let main_hwnd = self.hwnd;
        let config = self.config.clone();
        Self::open_dialog_generic(
            &mut self.backlog_hwnd,
            "backlog",
            || BacklogDialog::show(main_hwnd, config),
        );
    }

    fn open_file_trans_dialog(&mut self) {
        let main_hwnd = self.hwnd;
        let config = self.config.clone();
        Self::open_dialog_generic(
            &mut self.file_trans_hwnd,
            "file_trans",
            || FileTransDialog::show(main_hwnd, config),
        );
    }

    fn open_hook_settings_dialog(&mut self) {
        let main_hwnd = self.hwnd;
        let config = self.config.clone();
        Self::open_dialog_generic(
            &mut self.hook_settings_hwnd,
            "hook_settings",
            || HookSettingsDialog::show(main_hwnd, config),
        );
    }

    fn sync_window_state(&mut self) {
        let cfg = self.config.borrow();
        let click_through = cfg.click_through;
        let topmost = cfg.window_topmost;
        let visible = cfg.window_visible;
        let watch = cfg.clipboard_watch;
        drop(cfg);

        window::set_click_through(self.hwnd, click_through);
        window::set_topmost(self.hwnd, topmost);
        window::set_window_visible(self.hwnd, visible);

        if watch && !self.clipboard.is_watching() {
            self.clipboard.start();
        } else if !watch && self.clipboard.is_watching() {
            self.clipboard.stop();
        }
    }

    fn toggle_magnetic_mode(&mut self) {
        let mut cfg = self.config.borrow_mut();
        let was_enabled = cfg.magnetic_mode;
        cfg.toggle_magnetic_mode();
        let is_enabled = cfg.magnetic_mode;
        drop(cfg);

        if is_enabled && !was_enabled {
            let mut magnetic = MagneticManager::new(self.hwnd, self.config.clone());
            if let Err(e) = magnetic.start() {
                tracing::error!("Failed to start magnetic mode: {e}");
                self.config.borrow_mut().toggle_magnetic_mode();
                return;
            }
            self.magnetic = Some(magnetic);
        } else if !is_enabled && was_enabled {
            if let Some(ref mut magnetic) = self.magnetic {
                magnetic.stop();
            }
            self.magnetic = None;
        }
    }

    fn handle_hotkey(&mut self, id: i32) -> Result<()> {
        if let Some(cmd) = HotkeyManager::to_menu_command(id) {
            self.handle_menu_command(cmd)?;
        }
        Ok(())
    }

    fn handle_clipboard_change(&mut self) {
        if let Some(text) = self.clipboard.on_clipboard_update() {
            let max_len = self.config.borrow().clipboard_max_length as usize;
            if max_len > 0 {
                let text_len = text.chars().count();
                if text_len > max_len {
                    tracing::debug!(
                        "Clipboard text skipped: length {} exceeds clipboard_max_length {}",
                        text_len,
                        max_len
                    );
                    return;
                }
            }

            tracing::debug!("Clipboard: {}", text);

            self.process_clipboard_text_async(&text);
        }
    }

    fn process_clipboard_text_async(&mut self, text: &str) {
        let config = self.config.borrow();
        let auto_detect = config.translation.auto_detect;
        let source_lang = config.translation.get_source_language();
        drop(config);

        if !should_translate_clipboard_text(text, auto_detect, source_lang) {
            self.current_text = text.to_string();
            if let Err(e) = self.paint() {
                tracing::warn!("paint failed after non-source text: {e}");
            }

            let entry = LogEntry::new(text.to_string());
            add_to_backlog(entry);
            return;
        }

        self.request_translation_async(text);
    }

    fn request_translation_async(&mut self, text: &str) {
        use crate::translation::{get_eztrans_manager, EngineCredentials, TranslationEngine};

        let config = self.config.borrow();
        let engine = config.translation.get_engine();
        let source_lang = config.translation.get_source_language();
        let target_lang = config.translation.get_target_language();
        let credentials = match engine {
            TranslationEngine::DeepL => EngineCredentials::DeepL {
                keys: config.translation.deepl_effective_keys(),
                strategy: config.translation.deepl_strategy(),
            },
            TranslationEngine::Papago => EngineCredentials::Papago {
                client_id: config.translation.papago_client_id.clone(),
                client_secret: config.translation.papago_client_secret.clone(),
            },
            TranslationEngine::Llm => {
                EngineCredentials::Llm(config.translation.llm.to_call_params())
            }
            _ => EngineCredentials::None,
        };

        if engine == TranslationEngine::EzTrans
            && !config.translation.eztrans_dll_path.is_empty()
        {
            let manager = get_eztrans_manager();
            if let Ok(mut mgr) = manager.lock()
                && let Err(e) = mgr.init(
                    &config.translation.eztrans_dll_path,
                    &config.translation.eztrans_dat_path,
                )
            {
                tracing::warn!("EzTrans init failed: {e}");
            }
        }

        drop(config);

        self.pending_original_text = Some(text.to_string());

        self.current_text = format!("[번역 중...]\n{}", text);
        if let Err(e) = self.paint() {
            tracing::warn!("paint failed during translation: {e}");
        }

        request_translation(
            self.hwnd,
            text.to_string(),
            engine,
            source_lang,
            target_lang,
            credentials,
        );
    }

    fn handle_translation_complete(&mut self, req_id: u64) {
        let Some(response) = take_response(req_id) else {
            return;
        };

        let translation = match response.result {
            Ok(translated) => {
                self.current_text = translated.clone();
                Some(translated)
            }
            Err(err) => {
                tracing::error!("Translation error: {}", err);
                if let Some(ref original) = self.pending_original_text {
                    self.current_text = original.clone();
                }
                None
            }
        };

        if let Some(original) = self.pending_original_text.take() {
            let mut entry = LogEntry::new(original);
            if let Some(trans) = translation {
                entry = entry.with_translation(trans);
            }
            add_to_backlog(entry);
        }

        if let Err(e) = self.paint() {
            tracing::warn!("paint failed after translation complete: {e}");
        }
    }

    unsafe fn handle_tray_event(&mut self, lparam: LPARAM) {
        unsafe {
            match lparam.0 as u32 {
                WM_LBUTTONUP => {
                    self.config.borrow_mut().window_visible = true;
                    window::set_window_visible(self.hwnd, true);
                }
                WM_RBUTTONUP => {
                    let mut pt: POINT = zeroed();
                    GetCursorPos(&mut pt).ok();
                    if let Err(e) = self.show_context_menu(pt.x, pt.y) {
                        tracing::warn!("tray show_context_menu failed: {e}");
                    }
                }
                _ => {}
            }
        }
    }

    unsafe fn handle_right_click(&mut self, hwnd: HWND, msg: u32, lparam: LPARAM) {
        unsafe {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            if msg == WM_RBUTTONUP {
                let _ = ClientToScreen(hwnd, &mut pt);
            }
            if let Err(e) = self.show_context_menu(pt.x, pt.y) {
                tracing::warn!("show_context_menu failed: {e}");
            }
        }
    }

    unsafe fn dispatch_message(
        &mut self,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        unsafe {
            match msg {
                WM_DESTROY => {
                    if let Err(e) = self.config.borrow().save() {
                        tracing::error!("설정 저장 실패: {}", e);
                    }
                    unregister_translation_hwnd(hwnd);
                    PostQuitMessage(0);
                    Some(LRESULT(0))
                }

                WM_SIZE => {
                    let width = (lparam.0 & 0xFFFF) as i32;
                    let height = ((lparam.0 >> 16) & 0xFFFF) as i32;
                    if let Err(e) = self.resize(width, height) {
                        tracing::warn!("resize failed: {e}");
                    }
                    Some(LRESULT(0))
                }

                WM_DISPLAYCHANGE => {
                    if let Err(e) = self.paint() {
                        tracing::warn!("paint failed on display change: {e}");
                    }
                    Some(LRESULT(0))
                }

                WM_DPICHANGED => {
                    if lparam.0 != 0 {
                        let rect = &*(lparam.0 as *const RECT);
                        let w = rect.right - rect.left;
                        let h = rect.bottom - rect.top;
                        let _ = SetWindowPos(
                            hwnd,
                            None,
                            rect.left,
                            rect.top,
                            w,
                            h,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                    Some(LRESULT(0))
                }

                WM_RBUTTONUP | WM_NCRBUTTONUP => {
                    self.handle_right_click(hwnd, msg, lparam);
                    Some(LRESULT(0))
                }

                WM_COMMAND => {
                    let cmd = (wparam.0 & 0xFFFF) as u16;
                    if let Err(e) = self.handle_menu_command(cmd) {
                        tracing::warn!("handle_menu_command failed: {e}");
                    }
                    Some(LRESULT(0))
                }

                WM_HOTKEY => {
                    let id = wparam.0 as i32;
                    if let Err(e) = self.handle_hotkey(id) {
                        tracing::warn!("handle_hotkey failed: {e}");
                    }
                    Some(LRESULT(0))
                }

                WM_TRAY_ICON => {
                    self.handle_tray_event(lparam);
                    Some(LRESULT(0))
                }

                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(hwnd, &mut ps);
                    if let Err(e) = self.paint() {
                        tracing::warn!("paint failed on WM_PAINT: {e}");
                    }
                    let _ = EndPaint(hwnd, &ps);
                    Some(LRESULT(0))
                }

                WM_CLIPBOARDUPDATE => {
                    self.handle_clipboard_change();
                    Some(LRESULT(0))
                }

                _ if msg == WM_DEFERRED_CLIPBOARD => {
                    self.handle_clipboard_change();
                    Some(LRESULT(0))
                }

                _ if msg == WM_APP_REFRESH => {
                    self.sync_window_state();
                    if let Err(e) = self.paint() {
                        tracing::warn!("paint failed on refresh: {e}");
                    }
                    Some(LRESULT(0))
                }

                _ if msg == WM_TRANSLATION_COMPLETE => {
                    self.handle_translation_complete(wparam.0 as u64);
                    Some(LRESULT(0))
                }

                _ => None,
            }
        }
    }

    unsafe extern "system" fn parent_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let app = APP.with(|cell| {
            cell.try_borrow().ok().and_then(|g| g.clone())
        });

        if let Some(app) = app {
            if let Ok(app_ref) = app.try_borrow() {
                let taskbar_msg = app_ref.taskbar_created_msg;
                drop(app_ref);
                if msg == taskbar_msg {
                    if let Ok(mut app_ref) = app.try_borrow_mut() {
                        app_ref.tray.restore();
                    }
                    return LRESULT(0);
                }
            }

            unsafe {
                match msg {
                    WM_NCHITTEST => {
                        let x = (lparam.0 & 0xFFFF) as i16 as i32;
                        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                        if let Some(hit) = window::hit_test_resize_border(hwnd, x, y, RESIZE_BORDER_WIDTH) {
                            return LRESULT(hit as isize);
                        }
                        if let Ok(app_ref) = app.try_borrow()
                            && !app_ref.hit_region.is_empty()
                            && !window::point_in_any_rect(hwnd, x, y, &app_ref.hit_region)
                        {
                            return LRESULT(HTTRANSPARENT as isize);
                        }
                        return LRESULT(HTCAPTION as isize);
                    }
                    WM_GETMINMAXINFO => {
                        let mm = &mut *(lparam.0 as *mut MINMAXINFO);
                        window::set_min_track_size(mm, MIN_WINDOW_SIZE, MIN_WINDOW_SIZE);
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }

            if msg == WM_CLIPBOARDUPDATE {
                if let Ok(mut app_ref) = app.try_borrow_mut() {
                    if let Some(result) = unsafe { app_ref.dispatch_message(hwnd, msg, wparam, lparam) } {
                        return result;
                    }
                } else {
                    unsafe {
                        let _ = PostMessageW(
                            Some(hwnd),
                            WM_DEFERRED_CLIPBOARD,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                    return LRESULT(0);
                }
            } else if let Ok(mut app_ref) = app.try_borrow_mut() {
                if let Some(result) = unsafe { app_ref.dispatch_message(hwnd, msg, wparam, lparam) } {
                    return result;
                }
            } else {
                if msg == WM_DESTROY {
                    tracing::warn!(
                        "WM_DESTROY arrived during wndproc reentry (App borrowed) — \
                         posting quit directly"
                    );
                    unsafe { PostQuitMessage(0) };
                    return LRESULT(0);
                }
            }
        }

        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(test)]
mod tests {
    use super::should_translate_clipboard_text;
    use isolang::Language;

    #[test]
    fn clipboard_translation_skips_detection_when_auto_detect_is_disabled() {
        assert!(should_translate_clipboard_text(
            "언어 감지 결과와 관계없이 번역",
            false,
            Language::Jpn,
        ));
    }
}

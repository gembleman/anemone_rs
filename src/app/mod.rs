use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use windows_sys::Win32::Foundation::HWND;

use crate::clipboard::ClipboardWatcher;
use crate::d2d::{CompositionRenderer, D2DRenderer};
use crate::hotkey::HotkeyManager;
use crate::magnetic::MagneticManager;
use crate::menu::ContextMenu;
use crate::tray::TrayIcon;

#[cfg(feature = "benchmark")]
#[path = "../../benchmark/bench.rs"]
mod bench;
#[cfg(feature = "benchmark")]
#[path = "../../benchmark/app.rs"]
mod bench_app;

pub(crate) mod action;
pub(crate) mod backlog;
mod commands;
mod config_save;
pub(crate) mod config_state;
pub(crate) mod hook_text;
mod lifecycle;
pub(crate) mod messages;
mod paint;
mod rendering;
pub(crate) mod services;
mod state;
mod translation;
pub(crate) mod translation_cache;
mod update;
mod window_proc;
mod window_proc_handlers;

pub(crate) use update::{open_release_page, restart_after_update_if_requested};

pub(super) const CLASS_NAME: *const u16 = windows_sys::core::w!("AnemoneWindowClass");
pub(super) const PARENT_CLASS_NAME: *const u16 = windows_sys::core::w!("AnemoneParentClass");
pub(super) const WINDOW_TITLE: *const u16 = windows_sys::core::w!("아네모네");
pub(super) const COMPOSITION_RETRY_TIMER: usize = 0xD2D0;
pub(super) const CLIPBOARD_DEBOUNCE_TIMER: usize = 0xD2D1;
pub(super) const CLIPBOARD_READ_RETRY_TIMER: usize = 0xD2D2;
pub(super) const MAGNETIC_NOTICE_TIMER: usize = 0xD2D3;
pub(super) const MAGNETIC_NOTICE_DURATION_MS: u32 = 2_000;
pub(super) const HOOK_MERGE_TIMER: usize = 0xD2D4;
pub(super) const FRAME_RETRY_TIMER: usize = 0xD2D5;
pub(super) const TRAY_RESTORE_TIMER: usize = 0xD2D6;

fn config_hook_merge_ms(config: &crate::config::Config) -> u64 {
    u64::from(config.hook.merge_window_ms).max(1)
}

pub struct App {
    hwnd: HWND,
    model: state::AppModel,
    action_queue: Rc<RefCell<VecDeque<state::AppAction>>>,
    services: services::AppServices,
    tray: TrayIcon,
    menu: ContextMenu,
    hotkey: Option<HotkeyManager>,
    clipboard: ClipboardWatcher,
    translate_dialog_session: Option<u64>,
    file_trans_dialog_session: Option<u64>,
    settings_dialog_active: bool,
    context_menu_active: bool,
    next_clipboard_pause_session: u64,
    taskbar_created_msg: u32,
    tray_restore_attempts: u8,
    magnetic: Option<MagneticManager>,
    d2d_renderer: Option<D2DRenderer>,
    composition: Option<CompositionRenderer>,
    composition_init_failures: u32,
    composition_retry_scheduled: bool,
    frame_retry_scheduled: bool,
    hook_merge_timer_active: bool,
    last_render_diagnostic: Option<String>,
    window_region: crate::window::WindowRegion,
    pending_update: Option<crate::update::AvailableUpdate>,
    update_operation: Option<update::UpdateOperation>,
    staged_update: Option<crate::update::download::StagedUpdate>,
}

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
}

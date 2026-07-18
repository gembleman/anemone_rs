use std::cell::RefCell;
use std::rc::Rc;

use windows::{
    Win32::Foundation::{HWND, RECT},
    core::{PCWSTR, w},
};

use crate::clipboard::ClipboardWatcher;
use crate::config::Config;
use crate::d2d::{CompositionRenderer, D2DRenderer};
use crate::dialogs::BacklogStore;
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

mod commands;
mod lifecycle;
mod rendering;
mod state;
mod translation;
mod window_proc;

const CLASS_NAME: PCWSTR = w!("AnemoneWindowClass");
const PARENT_CLASS_NAME: PCWSTR = w!("AnemoneParentClass");
const WINDOW_TITLE: PCWSTR = w!("아네모네");
pub(super) const COMPOSITION_RETRY_TIMER: usize = 0xD2D0;
pub(super) const CLIPBOARD_TRANSLATION_TIMER: usize = 0xD2D1;

pub struct App {
    hwnd: HWND,
    state: state::AppState,
    config: Rc<RefCell<Config>>,
    tray: TrayIcon,
    menu: ContextMenu,
    hotkey: Option<HotkeyManager>,
    clipboard: ClipboardWatcher,
    taskbar_created_msg: u32,
    dialogs: DialogWindows,
    backlog_store: Rc<RefCell<BacklogStore>>,
    magnetic: Option<MagneticManager>,
    d2d_renderer: Option<D2DRenderer>,
    composition: Option<CompositionRenderer>,
    composition_init_failures: u32,
    composition_retry_scheduled: bool,
    pending_clipboard_translation: Option<String>,
    hit_region: Vec<RECT>,
}

#[derive(Default)]
struct DialogWindows {
    settings: Option<HWND>,
    translate: Option<HWND>,
    backlog: Option<HWND>,
    file_trans: Option<HWND>,
    hook_settings: Option<HWND>,
}

thread_local! {
    static APP: RefCell<Option<Rc<RefCell<App>>>> = const { RefCell::new(None) };
}

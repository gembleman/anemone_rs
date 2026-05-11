#![windows_subsystem = "windows"]

mod app;
mod clipboard;
mod config;
mod constants;
mod d2d;
mod dialogs;
mod dpi;
mod hotkey;
mod magnetic;
mod menu;
mod translation;
mod tray;
mod util;
mod window;

use app::App;

fn harden_dll_search_path() {
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_USER_DIRS, SetDefaultDllDirectories,
    };
    unsafe {
        if let Err(e) = SetDefaultDllDirectories(
            LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS,
        ) {
            eprintln!("SetDefaultDllDirectories failed: {e}");
        }
    }
}

fn main() {
    harden_dll_search_path();

    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_target(false)
        .init();

    if let Err(e) = App::run() {
        tracing::error!("Error: {e}");
    }
}

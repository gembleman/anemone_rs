mod app;
mod bench;
mod cli;
mod clipboard;
mod config;
mod constants;
mod d2d;
mod d2d_composition;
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

fn init_com_sta() {
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
    };
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if hr.is_err() {
            tracing::warn!("CoInitializeEx returned {hr:?}");
        }
    }
}

fn main() {
    harden_dll_search_path();

    match cli::run() {
        cli::CliOutcome::Done(code) => {
            std::process::exit(code);
        }
        cli::CliOutcome::Gui => {}
    }

    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_target(false)
        .init();

    init_com_sta();

    if let Err(e) = App::run() {
        tracing::error!("Error: {e}");
    }
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod backlog;
mod cli;
mod clipboard;
mod config;
mod constants;
mod d2d;
mod dialogs;
mod dpi;
mod file_trans;
mod fs_util;
mod hotkey;
mod logging;
mod magnetic;
mod menu;
mod runtime;
mod settings_model;
mod translation;
mod translation_ui;
mod tray;
mod util;
mod window;

use app::App;

fn harden_dll_search_path() {
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_USER_DIRS, SetDefaultDllDirectories,
    };
    unsafe {
        if let Err(e) =
            SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
        {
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

    if let Err(error) = logging::init() {
        logging::report_init_failure(error.as_ref());
    }

    init_com_sta();

    if let Err(e) = App::run() {
        tracing::error!("Error: {e}");
        let message = util::to_wide(&format!("아네모네를 시작할 수 없습니다.\n\n{e}"));
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                None,
                windows::core::PCWSTR(message.as_ptr()),
                windows::core::w!("아네모네 오류"),
                windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
        }
        std::process::exit(1);
    }
}

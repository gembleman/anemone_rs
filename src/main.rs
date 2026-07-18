mod app;
mod backlog;
mod cli;
mod clipboard;
mod config;
mod constants;
mod d2d;
mod dialog_models;
mod dialogs;
mod dpi;
mod file_trans;
mod hotkey;
mod magnetic;
mod menu;
mod settings_model;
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

fn init_tracing() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let exe_path = std::env::current_exe()?;
    let exe_dir = exe_path
        .parent()
        .ok_or_else(|| std::io::Error::other("실행파일 폴더를 확인할 수 없습니다"))?;
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(exe_dir.join("anemone.log"))?;

    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_target(false)
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(log_file))
        .try_init()?;

    Ok(())
}

fn main() {
    harden_dll_search_path();

    match cli::run() {
        cli::CliOutcome::Done(code) => {
            std::process::exit(code);
        }
        cli::CliOutcome::Gui => {}
    }

    if let Err(e) = init_tracing() {
        eprintln!("로그 초기화 실패: {e}");
        return;
    }

    init_com_sta();

    if let Err(e) = App::run() {
        tracing::error!("Error: {e}");
    }
}

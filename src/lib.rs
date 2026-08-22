mod app;
#[cfg(feature = "benchmark")]
#[path = "../benchmark/mem.rs"]
pub mod bench_mem;
#[cfg(feature = "benchmark")]
pub use app::translation_cache::TranslationCacheStore as BenchmarkTranslationCacheStore;
#[cfg(feature = "benchmark")]
pub use translation::BenchmarkCacheKey;
mod cli;
mod clipboard;
mod config;
#[cfg(feature = "benchmark")]
pub use config::Config as BenchmarkConfig;
#[cfg(feature = "benchmark")]
pub use config::CustomApiConfig as BenchmarkCustomApiConfig;
#[cfg(feature = "benchmark")]
pub use config::EzTransPostprocessEntry as BenchmarkEzTransPostprocessEntry;
mod d2d;
mod dialogs;
mod dpi;
pub mod file_trans;
mod fs_util;
mod hook;
mod hotkey;
mod logging;
mod magnetic;
mod menu;
mod runtime;
pub mod translation;
mod tray;
mod update;
mod win32;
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

pub fn run() {
    harden_dll_search_path();

    if let Err(error) = runtime::initialize() {
        eprintln!("Anemone 데이터 경로 초기화 실패: {error}");
        std::process::exit(1);
    }

    match cli::run() {
        cli::CliOutcome::Done(code) => {
            std::process::exit(code);
        }
        cli::CliOutcome::Gui => {}
    }

    if let Err(error) = logging::init() {
        logging::report_init_failure(error.as_ref());
    }

    update::apply::cleanup_backup();

    init_com_sta();

    if let Err(e) = App::run() {
        tracing::error!("Error: {e}");
        let message =
            windows::core::HSTRING::from(format!("아네모네를 시작할 수 없습니다.\n\n{e}"));
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::MessageBoxW(
                None,
                &message,
                windows::core::w!("아네모네 오류"),
                windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
        }
        std::process::exit(1);
    }

    app::restart_after_update_if_requested();
}

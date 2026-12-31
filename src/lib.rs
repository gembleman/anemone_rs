#![deny(unsafe_op_in_unsafe_fn)]

mod app;
#[cfg(feature = "benchmark")]
#[path = "../benchmark/mem.rs"]
pub mod bench_mem;
#[cfg(feature = "benchmark")]
pub use app::translation_cache::TranslationCacheStore as BenchmarkTranslationCacheStore;
#[cfg(feature = "benchmark")]
pub use translation::BenchmarkCacheKey;
#[cfg(feature = "benchmark")]
pub mod benchmark_backlog {
    pub use crate::app::backlog::{BacklogFilter, BacklogStore, LogEntry, MAX_BACKLOG_ENTRIES};
}
mod cli;
mod clipboard;
mod config;
#[cfg(feature = "benchmark")]
pub use config::Config as BenchmarkConfig;
#[cfg(feature = "benchmark")]
pub use config::CustomApiConfig as BenchmarkCustomApiConfig;
#[cfg(feature = "benchmark")]
pub use config::PostprocessEntry as BenchmarkPostprocessEntry;
mod d2d;
mod dialogs;
mod dpi;
mod engine_install;
#[cfg(feature = "benchmark")]
pub mod file_trans;
#[cfg(not(feature = "benchmark"))]
pub(crate) mod file_trans;
mod fs_util;
mod hook;
mod hotkey;
mod logging;
mod magnetic;
mod menu;
#[cfg(test)]
#[path = "../tests/unit/package_server.rs"]
mod package_server;
mod runtime;
mod sync_util;
#[cfg(test)]
#[path = "../tests/unit/temp_path.rs"]
mod temp_path;
#[cfg(feature = "benchmark")]
pub mod translation;
#[cfg(not(feature = "benchmark"))]
pub(crate) mod translation;
mod tray;
mod update;
mod win32;
mod window;

use app::App;

fn harden_dll_search_path() {
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_USER_DIRS, SetDefaultDllDirectories,
    };
    unsafe {
        if SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
            == 0
        {
            eprintln!("SetDefaultDllDirectories failed");
        }
    }
}

fn init_com_sta() {
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
    };
    unsafe {
        let hr = CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        if hr < 0 {
            tracing::warn!("CoInitializeEx returned HRESULT 0x{hr:08X}");
        }
    }
}

pub fn run() {
    harden_dll_search_path();

    if translation::local_engine::serve_if_requested() {
        return;
    }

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

    if let Err(error) = logging::init(config::Config::peek_hook_debug_log()) {
        logging::report_init_failure(error.as_ref());
    }

    update::apply::cleanup_backup();
    engine_install::recover_interrupted_install();
    hook::HookFiles::beside_app().refresh_in_background();

    init_com_sta();

    if let Err(e) = App::run() {
        tracing::error!("Error: {e}");
        let message: Vec<u16> = format!("아네모네를 시작할 수 없습니다.\n\n{e}")
            .encode_utf16()
            .chain([0])
            .collect();
        let caption: Vec<u16> = "아네모네 오류".encode_utf16().chain([0]).collect();
        unsafe {
            let _ = windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                caption.as_ptr(),
                windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONERROR,
            );
        }
        logging::flush_and_stop();
        std::process::exit(1);
    }

    app::restart_after_update_if_requested();

    logging::flush_and_stop();
}

mod app;
mod bench;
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
use config::Config;
use translation::{EzTransTranslator, Language};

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

enum CliMode {
    Gui,
    Translate(String),
    Help,
}

fn parse_cli() -> Result<CliMode, String> {
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else {
        return Ok(CliMode::Gui);
    };

    match first.as_str() {
        "-h" | "--help" => Ok(CliMode::Help),
        "--translate" => match args.next() {
            Some(text) => Ok(CliMode::Translate(text)),
            None => Err("--translate 뒤에 번역할 텍스트가 필요합니다.".to_string()),
        },
        other if other.starts_with("--translate=") => {
            Ok(CliMode::Translate(other["--translate=".len()..].to_string()))
        }
        other => Err(format!("알 수 없는 인자: {other}")),
    }
}

fn print_usage() {
    println!("anemone_rs — Windows 오버레이 번역 도구");
    println!();
    println!("USAGE:");
    println!("    anemone_rs.exe                       GUI 모드로 실행 (기본)");
    println!("    anemone_rs.exe --translate <TEXT>    EzTrans로 번역 후 결과만 출력");
    println!("    anemone_rs.exe -h, --help            이 도움말 출력");
    println!();
    println!("NOTE:");
    println!("    --translate는 config.toml의 eztrans_dll_path/eztrans_dat_path를 사용합니다.");
    println!("    config.toml은 실행 파일과 같은 폴더에서 읽거나 생성됩니다.");
}

fn run_translate_cli(text: &str) -> Result<(), String> {
    let config = Config::load_or_default();
    let defaults = config::TranslationConfig::default();
    let dll = if config.translation.eztrans_dll_path.is_empty() {
        defaults.eztrans_dll_path.as_str()
    } else {
        config.translation.eztrans_dll_path.as_str()
    };
    let dat = if config.translation.eztrans_dat_path.is_empty() {
        defaults.eztrans_dat_path.as_str()
    } else {
        config.translation.eztrans_dat_path.as_str()
    };

    if dll.is_empty() || dat.is_empty() {
        return Err(
            "eztrans 경로를 확인할 수 없습니다. config.toml의 eztrans_dll_path/eztrans_dat_path를 설정하세요."
                .to_string(),
        );
    }

    let translator = EzTransTranslator::new(dll, dat)
        .map_err(|e| format!("EzTrans 초기화 실패: {e}"))?;

    let translated = translator
        .translate(text, Language::Jpn, Language::Kor)
        .map_err(|e| format!("번역 실패: {e}"))?;

    println!("{translated}");
    Ok(())
}

fn main() {
    harden_dll_search_path();

    let mode = match parse_cli() {
        Ok(m) => m,
        Err(msg) => {
            eprintln!("{msg}");
            print_usage();
            std::process::exit(2);
        }
    };

    match mode {
        CliMode::Help => {
            print_usage();
            return;
        }
        CliMode::Translate(text) => {
            if let Err(e) = run_translate_cli(&text) {
                eprintln!("{e}");
                std::process::exit(1);
            }
            return;
        }
        CliMode::Gui => {}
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

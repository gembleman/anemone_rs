mod config;
mod file_trans;
mod list;
mod translate;

use std::ffi::OsString;

use clap::{Parser, Subcommand, ValueEnum};

use crate::translation::TranslationEngine;

const AFTER_HELP: &str = r#"인자 없이 실행하면 GUI 모드로 시작합니다.

ENGINE: eztrans | google | deepl | papago | llm | custom
LANG:   ISO 639-1 (예: ja, ko, en, zh)

CONFIG KEYS (대표):
    translation.engine, translation.source_lang, translation.target_lang
    translation.eztrans_dll_path, translation.eztrans_dat_path
    translation.eztrans_process_count (파일 번역 helper 프로세스 수, 1..16)
    translation.llm.provider, translation.llm.model
    translation.llm.base_url, translation.llm.temperature, translation.llm.max_tokens
    translation.custom.url, translation.custom.request_template, translation.custom.response_path
    clipboard_watch, click_through, magnetic_mode, background_visible
    border_visible, window_topmost, window_visible

비밀값은 `config set-secret <key>`로만 입력합니다."#;

#[derive(Parser)]
#[command(
    name = "anemone_rs",
    about = "Windows 오버레이 번역 도구",
    after_help = AFTER_HELP
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "텍스트 번역")]
    Translate(translate::Args),
    #[command(about = "파일을 한 줄씩 번역해 출력 파일에 기록")]
    FileTrans(file_trans::Args),
    #[command(about = "지원하는 번역 엔진 출력")]
    ListEngines,
    #[command(about = "엔진이 지원하는 언어 출력")]
    ListLangs(list::LanguagesArgs),
    #[command(about = "config.toml 조회 및 변경")]
    Config {
        #[command(subcommand)]
        command: config::Command,
    },
    #[command(about = "config.toml 절대 경로 출력")]
    ConfigPath,
    #[command(about = "내부 EzTrans helper 프로세스. 직접 호출하지 않는다")]
    #[command(hide = true)]
    EztransWorker {
        #[arg(long)]
        dll: String,
        #[arg(long)]
        dat: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(super) enum Engine {
    #[value(name = "eztrans")]
    EzTrans,
    #[value(name = "google")]
    Google,
    #[value(name = "deepl")]
    DeepL,
    #[value(name = "papago")]
    Papago,
    #[value(name = "llm")]
    Llm,
    #[value(name = "custom")]
    Custom,
}

impl From<Engine> for TranslationEngine {
    fn from(value: Engine) -> Self {
        match value {
            Engine::EzTrans => Self::EzTrans,
            Engine::Google => Self::Google,
            Engine::DeepL => Self::DeepL,
            Engine::Papago => Self::Papago,
            Engine::Llm => Self::Llm,
            Engine::Custom => Self::Custom,
        }
    }
}

pub enum CliOutcome {
    Done(i32),
    Gui,
}

pub fn run() -> CliOutcome {
    let argv: Vec<OsString> = std::env::args_os().collect();
    if argv.len() <= 1 {
        return CliOutcome::Gui;
    }

    let cli = match Cli::try_parse_from(argv) {
        Ok(cli) => cli,
        Err(error) => {
            let code = error.exit_code();
            let _ = error.print();
            return CliOutcome::Done(code);
        }
    };

    let result = match cli.command {
        Command::Translate(args) => translate::run(args),
        Command::FileTrans(args) => file_trans::run(args),
        Command::ListEngines => list::engines(),
        Command::ListLangs(args) => list::languages(args),
        Command::Config { command } => config::run(command),
        Command::ConfigPath => config::print_path(),
        Command::EztransWorker { dll, dat } => crate::translation::run_eztrans_worker(&dll, &dat),
    };

    match result {
        Ok(()) => CliOutcome::Done(0),
        Err(msg) => {
            eprintln!("error: {msg}");
            CliOutcome::Done(1)
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cli/mod.rs"]
mod tests;

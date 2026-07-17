mod config;
mod file_trans;
mod helpers;
mod list;
mod translate;
mod usage;

pub use usage::print_usage;

pub enum CliOutcome {
    Done(i32),
    Gui,
}

pub fn run() -> CliOutcome {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.is_empty() {
        return CliOutcome::Gui;
    }

    let mut json = false;
    let mut rest: Vec<String> = Vec::with_capacity(argv.len());
    for a in argv {
        if a == "--json" {
            json = true;
        } else {
            rest.push(a);
        }
    }

    let cmd = rest.remove(0);
    let args = rest;

    let result: Result<(), String> = match cmd.as_str() {
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        "translate" => translate::run(&args, json),
        "file-trans" => file_trans::run(&args, json),
        "list-engines" => list::engines(json),
        "list-langs" => list::languages(&args, json),
        "config" => config::run(&args, json),
        "config-path" => config::print_path(json),
        other => Err(format!("알 수 없는 명령: {other}")),
    };

    match result {
        Ok(()) => CliOutcome::Done(0),
        Err(msg) => {
            eprintln!("error: {msg}");
            CliOutcome::Done(1)
        }
    }
}

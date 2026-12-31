use std::path::Path;

use super::*;
use crate::temp_path::TempPath;

const FAKE_ENGINE_SOURCE: &str = r##"
use std::io::{BufRead, Write};

fn note(file: &str, text: &str) {
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .unwrap();
    log.write_all(text.as_bytes()).unwrap();
}

fn pause(millis: u64) {
    std::thread::sleep(std::time::Duration::from_millis(millis));
}

fn main() {
    let mut out = std::io::stdout();
    note("spawns.log", "s");
    if let Ok(delay) = std::fs::read_to_string("ready_delay") {
        pause(delay.parse().unwrap());
    }
    if std::path::Path::new("refuse").exists() {
        writeln!(out, r#"{{"ready":false,"version":null,"error":"refused"}}"#).unwrap();
        return;
    }
    writeln!(out, r#"{{"ready":true,"version":"fake","error":null}}"#).unwrap();
    out.flush().unwrap();
    for request in std::io::stdin().lock().lines() {
        let request = request.unwrap();
        let id: String = request
            .split_once("\"id\":")
            .unwrap()
            .1
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let array = request.split_once("\"lines\":[").unwrap().1;
        let (mut lines, mut identity) = (Vec::new(), "\"fake\"");
        let (mut current, mut inside, mut escaped) = (String::new(), false, false);
        for c in array.chars() {
            if !inside {
                match c {
                    '"' => inside = true,
                    ']' => break,
                    _ => {}
                }
            } else if escaped || c == '\\' {
                escaped = !escaped;
                current.push(c);
            } else if c == '"' {
                inside = false;
                let line = std::mem::take(&mut current);
                if line.starts_with("SLOW") {
                    pause(1500);
                }
                if line.starts_with("DIEONCE") && !std::path::Path::new("died").exists() {
                    note("died", "d");
                    std::process::exit(1);
                } else if line.starts_with("DIE") && !line.starts_with("DIEONCE") {
                    std::process::exit(1);
                }
                if line.starts_with("UNSETTLED") {
                    identity = "null";
                }
                lines.push(format!("\"t:{line}\""));
            } else {
                current.push(c);
            }
        }
        note("requests.log", &format!("{}\n", lines.len()));
        writeln!(
            out,
            "{{\"id\":{id},\"lines\":[{}],\"identity\":{identity},\"error\":null}}",
            lines.join(",")
        )
        .unwrap();
        out.flush().unwrap();
    }
}
"##;

static SHARED_HELPER_TESTS: Mutex<()> = Mutex::new(());

pub(crate) fn exclusive_shared_helper() -> std::sync::MutexGuard<'static, ()> {
    crate::sync_util::lock_or_recover(&SHARED_HELPER_TESTS)
}

pub(crate) fn release_shared_helper() {
    crate::sync_util::lock_or_recover(&SHARED).take();
}

pub(crate) fn fresh_dir(case: &str) -> TempPath {
    let directory = TempPath::new(&format!("local_engine_{case}"), "");
    std::fs::create_dir_all(&*directory).unwrap();
    directory
}

pub(crate) fn build_fake_engine(directory: &Path) {
    std::fs::write(directory.join(ENGINE_LIBRARY), b"library").unwrap();
    use_fake_host_program();
}

pub(crate) fn use_fake_host_program() {
    HOST_PROGRAM.get_or_init(fake_host_program);
}

pub(crate) fn use_built_host_program() {
    let program = std::env::var_os("ANEMONE_HOST_PROGRAM").expect("ANEMONE_HOST_PROGRAM");
    assert_eq!(
        HOST_PROGRAM.get_or_init(|| program.clone().into()),
        &program
    );
}

fn fake_host_program() -> PathBuf {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    FAKE_ENGINE_SOURCE.hash(&mut hasher);
    let program = std::env::current_exe()
        .unwrap()
        .with_file_name(format!("fake_local_engine_{:016x}.exe", hasher.finish()));
    if program.is_file() {
        return program;
    }
    let build = fresh_dir("fake_host");
    let source = build.join("fake.rs");
    let built = build.join("fake.exe");
    std::fs::write(&source, FAKE_ENGINE_SOURCE).unwrap();
    let status = Command::new("rustc")
        .args([
            "--edition",
            "2021",
            "--crate-name",
            "fake_local_engine",
            "-o",
        ])
        .arg(&built)
        .arg(&source)
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::copy(&built, &program).unwrap();
    program
}

fn process_in(folder: &Path) -> LocalEngineProcess {
    LocalEngineProcess::new(LocalEngineConfig {
        folder: folder.to_string_lossy().into_owned(),
    })
}

fn with_fake_engine(case: &str, run: impl FnOnce(&Path, LocalEngineProcess)) {
    let directory = fresh_dir(case);
    build_fake_engine(&directory);
    run(&directory, process_in(&directory));
}

fn log_of(directory: &Path, file: &str) -> String {
    std::fs::read_to_string(directory.join(file)).unwrap_or_default()
}

fn texts(process: &LocalEngineProcess, lines: &[&str]) -> Vec<String> {
    process
        .translate_lines(lines, &AtomicBool::new(false))
        .unwrap()
        .lines
}

fn cancel_after(delay: Duration) -> Arc<AtomicBool> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        flag.store(true, Ordering::SeqCst);
    });
    cancelled
}

fn assert_cancelled_quickly(process: &LocalEngineProcess, lines: &[&str]) {
    assert_cancelled_within(process, lines, Duration::from_secs(1));
}

fn assert_cancelled_within(process: &LocalEngineProcess, lines: &[&str], limit: Duration) {
    let cancelled = cancel_after(Duration::from_millis(200));
    let started = Instant::now();
    let result = process.translate_lines(lines, &cancelled);
    assert!(matches!(result, Err(BatchError::Cancelled)));
    assert!(started.elapsed() < limit, "{:?}", started.elapsed());
}

#[test]
fn missing_engine_folder_is_reported_by_name_with_guidance() {
    let directory = fresh_dir("missing");
    let folder = directory.to_string_lossy().into_owned();

    let error = process_in(&directory)
        .translate_lines(&["原文"], &AtomicBool::new(false))
        .err()
        .unwrap();

    assert_eq!(error, BatchError::Engine(missing_engine_message(&folder)));
    let message = error.to_string();
    assert!(message.contains(&folder) && message.contains("설정 > 번역"));
}

#[test]
fn a_result_has_an_identity_only_when_every_part_was_made_with_the_same_files() {
    with_fake_engine("lines", |_, process| {
        let cancelled = AtomicBool::new(false);
        let complete = process.translate_lines(&["a", "b"], &cancelled).unwrap();
        assert_eq!(complete.lines, ["t:a", "t:b"]);
        assert_eq!(complete.identity.as_deref(), Some("fake"));

        let mut lines = vec!["a"; REQUEST_MAX_LINES];
        lines.push("UNSETTLED b");
        let unsettled = process.translate_lines(&lines, &cancelled).unwrap();
        assert_eq!(unsettled.lines.last().unwrap(), "t:UNSETTLED b");
        assert_eq!(unsettled.identity, None);
    });
}

#[test]
fn every_path_sends_at_most_the_request_limit() {
    with_fake_engine("split", |directory, process| {
        let lines = vec!["a"; REQUEST_MAX_LINES + 1];
        assert_eq!(texts(&process, &lines).len(), REQUEST_MAX_LINES + 1);
        assert_eq!(
            log_of(directory, "requests.log"),
            format!("{REQUEST_MAX_LINES}\n1\n")
        );

        let batch = (0..=REQUEST_MAX_LINES)
            .map(|index| Arc::<str>::from(index.to_string()))
            .collect::<Vec<_>>();
        let translated = process
            .translate(&batch, &Arc::new(AtomicBool::new(false)))
            .unwrap();
        assert_eq!(translated[0].as_deref(), Some("t:0"));
        assert_eq!(
            translated[REQUEST_MAX_LINES],
            Some(format!("t:{REQUEST_MAX_LINES}"))
        );
        assert_eq!(
            log_of(directory, "requests.log"),
            format!("{REQUEST_MAX_LINES}\n1\n").repeat(2)
        );
    });
}

#[test]
fn cancelled_request_leaves_the_helper_running_and_the_next_one_gets_its_own_answer() {
    with_fake_engine("cancel_response", |directory, process| {
        texts(&process, &["warm"]);
        assert_cancelled_quickly(&process, &["SLOW a"]);
        assert_eq!(texts(&process, &["b"]), ["t:b"]);
        assert_eq!(log_of(directory, "spawns.log"), "s");
    });
}

#[test]
fn cancelled_start_keeps_the_helper_for_the_next_request() {
    with_fake_engine("cancel_ready", |directory, process| {
        texts(
            &process_in(directory),
            &["first launch of a new executable is slow"],
        );
        std::fs::remove_file(directory.join("spawns.log")).unwrap();
        std::fs::write(directory.join("ready_delay"), "4000").unwrap();
        assert_cancelled_within(&process, &["a"], Duration::from_secs(3));
        assert_eq!(texts(&process, &["b"]), ["t:b"]);
        assert_eq!(log_of(directory, "spawns.log"), "s");
    });
}

#[test]
fn a_request_waiting_for_the_session_can_be_cancelled() {
    with_fake_engine("cancel_session", |_, process| {
        texts(&process, &["warm"]);
        std::thread::scope(|scope| {
            let slow = scope.spawn(|| texts(&process, &["SLOW a"]));
            std::thread::sleep(Duration::from_millis(200));
            assert_cancelled_quickly(&process, &["b"]);
            assert_eq!(slow.join().unwrap(), ["t:SLOW a"]);
        });
    });
}

#[test]
fn a_helper_that_failed_twice_is_replaced_on_the_next_request() {
    with_fake_engine("dies", |_, process| {
        let error = process
            .translate_lines(&["DIE"], &AtomicBool::new(false))
            .err()
            .unwrap();
        assert!(matches!(error, BatchError::Transport(_)), "{error}");
        assert!(process.session.lock().client.is_none());
        assert_eq!(texts(&process, &["DIEONCE x"]), ["t:DIEONCE x"]);
    });
}

#[test]
fn closing_the_job_handle_ends_the_helper() {
    with_fake_engine("job_object", |_, process| {
        process.ensure_started(&AtomicBool::new(false)).unwrap();
        let mut session = process.session.lock();
        let client = session.client.as_mut().unwrap();
        assert!(client.child.try_wait().unwrap().is_none());
        drop(client._job.take().expect("job object"));
        let started = Instant::now();
        while client.child.try_wait().unwrap().is_none() {
            assert!(started.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(20));
        }
    });
}

#[test]
fn identity_follows_the_engine_files_and_the_user_files() {
    let directory = fresh_dir("identity");
    build_fake_engine(&directory);
    let process = process_in(&directory);
    assert_eq!(process.identity(), None);
    process.ensure_started(&AtomicBool::new(false)).unwrap();
    let original = process.identity().unwrap();
    assert_eq!(process.identity().unwrap(), original);

    let mut seen = vec![original];
    for name in [
        "hdtrans-data/dicts.hdsnap",
        "hdtrans-data/user/words.txt",
        "hdtrans-data/ehnd/nested/rules.txt",
    ] {
        let file = directory.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "one").unwrap();
        let written = process.identity().unwrap();
        assert!(!seen.contains(&written), "{name}");
        seen.push(written);
    }
    let words = directory.join("hdtrans-data/user/words.txt");
    let modified = std::fs::metadata(&words).unwrap().modified().unwrap();
    std::fs::write(&words, "two").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&words)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let same_size_and_time = process.identity().unwrap();
    assert!(!seen.contains(&same_size_and_time));
    seen.push(same_size_and_time);

    std::fs::File::options()
        .write(true)
        .open(directory.join(ENGINE_LIBRARY))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    assert!(!seen.contains(&process.identity().unwrap()));
}

#[test]
fn identity_follows_the_dictionaries_named_in_the_user_config() {
    let directory = fresh_dir("configured");
    build_fake_engine(&directory);
    let user = directory.join("hdtrans-data/user");
    std::fs::create_dir_all(&user).unwrap();
    for name in ["one", "extra", "filters/nested", "base"] {
        std::fs::create_dir_all(directory.join("outside").join(name)).unwrap();
    }
    std::fs::write(
        user.join("hdtrans.config.yaml"),
        "dicts: ../../outside/base\nuserdict:\n  - .\n  - ../../outside/one/words.txt\n  - ../../outside/extra\nehnd: ../../outside/filters\nspeech: strict\ncg: true\n",
    )
    .unwrap();
    let process = process_in(&directory);
    process.ensure_started(&AtomicBool::new(false)).unwrap();

    let mut seen = vec![process.identity().unwrap()];
    for name in [
        "one/words.txt",
        "extra/userdict.tsv",
        "filters/nested/rules.txt",
        "base/base.tsv",
    ] {
        for text in ["a", "longer"] {
            std::fs::write(directory.join("outside").join(name), text).unwrap();
            let written = process.identity().unwrap();
            assert!(!seen.contains(&written), "{name}");
            seen.push(written);
        }
    }

    for (text, readable) in [
        ("ehnd: true\n", true),
        ("# userdict: .\n", true),
        ("", true),
        ("userdict: [unclosed\n", false),
    ] {
        std::fs::write(user.join("hdtrans.config.yaml"), text).unwrap();
        assert_eq!(process.identity().is_some(), readable, "{text}");
    }
}

#[test]
fn cache_id_exists_only_after_the_shared_helper_has_started() {
    let _exclusive = exclusive_shared_helper();
    let directory = fresh_dir("shared_identity");
    build_fake_engine(&directory);
    let config = crate::config::TranslationConfig {
        local_engine_path: directory.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let job = crate::translation::PreparedJob::from_config(&config).unwrap();
    assert_eq!(job.engine().cache_engine_id(), None);

    let process = shared(&LocalEngineConfig::from_config(&config)).unwrap();
    assert_eq!(job.engine().cache_engine_id(), None);
    process.ensure_started(&AtomicBool::new(false)).unwrap();

    assert_eq!(
        job.engine().cache_engine_id(),
        Some(format!("local_engine:{}", process.identity().unwrap()))
    );
    release_shared_helper();
}

#[test]
fn engine_folder_is_valid_only_with_the_engine_library() {
    let directory = fresh_dir("folder_check");
    assert!(!folder_has_engine(&directory));
    std::fs::create_dir(directory.join(ENGINE_LIBRARY)).unwrap();
    assert!(!folder_has_engine(&directory));
    std::fs::remove_dir(directory.join(ENGINE_LIBRARY)).unwrap();
    std::fs::write(directory.join(ENGINE_LIBRARY), b"stub").unwrap();
    assert!(folder_has_engine(&directory));
}

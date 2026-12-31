#![cfg(windows)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

const FAKE_LIBRARY_SOURCE: &str = r##"
use std::ffi::{c_char, c_int, c_void};
use std::sync::Mutex;

static PREFIX: Mutex<String> = Mutex::new(String::new());
static ERRORS: Mutex<String> = Mutex::new(String::new());

fn load() -> c_int {
    ERRORS.lock().unwrap().clear();
    let text = match std::fs::read_to_string("hdtrans-data/user/words.txt") {
        Ok(text) if text != "broken" => text,
        _ => {
            *ERRORS.lock().unwrap() = "words.txt: cannot read the file".into();
            return 1;
        }
    };
    *PREFIX.lock().unwrap() = text;
    0
}

unsafe fn give(text: String, out: *mut *mut c_char, length: *mut usize) -> c_int {
    let bytes = text.into_bytes().into_boxed_slice();
    unsafe {
        *length = bytes.len();
        *out = Box::into_raw(bytes).cast();
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn hdTrans_Initialize(_: *const c_char) -> c_int {
    println!("noise on stdout");
    if std::path::Path::new("refuse").exists() {
        return 1;
    }
    load();
    0
}

#[no_mangle]
pub unsafe extern "C" fn hdTrans_Reload() -> c_int {
    load()
}

#[no_mangle]
pub unsafe extern "C" fn hdTrans_Translate(
    text: *const c_char,
    size: usize,
    out: *mut *mut c_char,
    length: *mut usize,
) -> c_int {
    let text = unsafe { std::slice::from_raw_parts(text.cast::<u8>(), size) };
    let text = std::str::from_utf8(text).unwrap();
    let prefix = PREFIX.lock().unwrap().clone();
    let mut lines: Vec<_> = text.split('\n').map(|line| format!("{prefix}{line}")).collect();
    if text.contains("LOSE") {
        lines.pop();
    }
    unsafe { give(lines.join("\n"), out, length) }
}

#[no_mangle]
pub unsafe extern "C" fn hdTrans_UserDictError(out: *mut *mut c_char, length: *mut usize) -> c_int {
    unsafe { give(ERRORS.lock().unwrap().clone(), out, length) }
}

#[no_mangle]
pub unsafe extern "C" fn hdTrans_FreeMem(_: *mut c_void) {}

#[no_mangle]
pub extern "C" fn hdTrans_Version() -> *const c_char {
    b"fake\0".as_ptr().cast()
}
"##;

struct EngineFolder(PathBuf);

impl EngineFolder {
    fn new(case: &str) -> Self {
        let folder =
            std::env::temp_dir().join(format!("anemone_host_{case}_{}", std::process::id()));
        std::fs::create_dir_all(folder.join("hdtrans-data/user")).unwrap();
        let source = folder.join("fake.rs");
        std::fs::write(&source, FAKE_LIBRARY_SOURCE).unwrap();
        let status = Command::new("rustc")
            .args(["--edition", "2021", "--crate-type", "cdylib"])
            .args(["--crate-name", "fake_engine", "-A", "warnings", "-o"])
            .arg(folder.join("hdTransEngine.dll"))
            .arg(&source)
            .status()
            .unwrap();
        assert!(status.success());
        Self(folder)
    }

    fn write_words(&self, text: &str) {
        std::fs::write(self.0.join("hdtrans-data/user/words.txt"), text).unwrap();
    }
}

impl Drop for EngineFolder {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            eprintln!("{}: {error}", self.0.display());
        }
    }
}

struct Host {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl Host {
    fn start(folder: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_anemone_rs"))
            .arg("--local-engine-host")
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("{line:?}: {error}"))
    }

    fn ask(&mut self, id: u64, lines: &[&str]) -> Value {
        let request = json!({"id": id, "lines": lines});
        writeln!(self.input.as_mut().unwrap(), "{request}").unwrap();
        let answer = self.read();
        assert_eq!(answer["id"], id);
        answer
    }

    fn finish(mut self) {
        drop(self.input.take());
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn the_host_keeps_lines_apart_and_follows_the_user_files() {
    let folder = EngineFolder::new("serve");
    folder.write_words("a:");
    let mut host = Host::start(&folder.0);
    let ready = host.read();
    assert_eq!(ready["ready"], true);
    assert_eq!(ready["version"], "fake");

    let first = host.ask(1, &["一", "", "二\n三", "四\r"]);
    assert_eq!(
        first["lines"],
        json!(["a:一", "a:", "a:二\na:三", "a:四\r"])
    );
    assert!(first["identity"].is_string());
    assert_eq!(host.ask(2, &["一"])["identity"], first["identity"]);

    folder.write_words("longer:");
    let changed = host.ask(3, &["一"]);
    assert_eq!(changed["lines"], json!(["longer:一"]));
    assert!(changed["identity"].is_string());
    assert_ne!(changed["identity"], first["identity"]);

    folder.write_words("broken");
    let refused = host.ask(4, &["一"]);
    assert_eq!(refused["lines"], json!(["longer:一"]));
    assert!(refused["identity"].is_null());

    let lost = host.ask(5, &["LOSE", "二"]);
    assert!(lost["lines"].is_null());
    assert!(lost["error"].is_string());
    assert_eq!(host.ask(6, &[])["lines"], json!([]));
    host.finish();
}

#[test]
fn a_user_file_that_was_locked_is_loaded_after_it_is_free() {
    use std::os::windows::fs::OpenOptionsExt;

    let folder = EngineFolder::new("locked");
    folder.write_words("a:");
    let lock = || {
        std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(folder.0.join("hdtrans-data/user/words.txt"))
            .unwrap()
    };
    let locked = lock();
    let mut host = Host::start(&folder.0);
    assert_eq!(host.read()["ready"], true);
    let without_words = host.ask(1, &["一"]);
    assert_eq!(without_words["lines"], json!(["一"]));
    assert!(without_words["identity"].is_null());

    drop(locked);
    std::thread::sleep(std::time::Duration::from_millis(5200));
    let with_words = host.ask(2, &["一"]);
    assert_eq!(with_words["lines"], json!(["a:一"]));
    assert!(with_words["identity"].is_string());
    host.finish();
}

#[test]
fn a_refused_start_is_reported_with_its_reason() {
    let folder = EngineFolder::new("refuse");
    std::fs::write(folder.0.join("refuse"), "").unwrap();
    let mut host = Host::start(&folder.0);
    let ready = host.read();
    assert_eq!(ready["ready"], false);
    assert!(ready["error"].is_string());
    host.finish();

    std::fs::remove_file(folder.0.join("hdTransEngine.dll")).unwrap();
    let mut host = Host::start(&folder.0);
    let ready = host.read();
    assert_eq!(ready["ready"], false);
    assert!(
        ready["error"]
            .as_str()
            .unwrap()
            .contains("hdTransEngine.dll")
    );
    host.finish();
}

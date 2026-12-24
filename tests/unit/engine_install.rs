use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use zip::write::SimpleFileOptions;

use super::{
    InstallError, InstallPaths, MAX_UNPACKED_BYTES, Progress, discard_previous, install,
    rename_when_free, safe_relative_path, unpack,
};
use crate::temp_path::TempPath;
use crate::update::download::PackageSource;
use crate::update::sha256;

const ZIP_NAME: &str = "local_engine.zip";

fn fresh_dir(case: &str) -> TempPath {
    let directory = TempPath::new(&format!("engine_install_{case}"), "");
    std::fs::create_dir_all(&*directory).unwrap();
    directory
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, body) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(body).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn unpack_bytes(
    directory: &Path,
    archive: &[u8],
    max_bytes: u64,
) -> (Result<(), InstallError>, PathBuf) {
    let path = directory.join(ZIP_NAME);
    let destination = directory.join("files");
    std::fs::write(&path, archive).unwrap();
    let result = unpack(&path, &destination, max_bytes, &AtomicBool::new(false));
    (result, destination)
}

struct Server {
    address: String,
    stop: Arc<AtomicBool>,
}

impl Server {
    fn start(package: Vec<u8>, checksum: String, missing: bool, stall: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let mut request = [0u8; 4096];
                let size = stream.read(&mut request).unwrap_or(0);
                let is_checksum = String::from_utf8_lossy(&request[..size]).contains(".sha256 ");
                let body = if is_checksum {
                    checksum.as_bytes()
                } else {
                    package.as_slice()
                };
                let status = if missing { "404 Not Found" } else { "200 OK" };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                if stall && !is_checksum {
                    let _ = stream.write_all(&body[..body.len() / 2]);
                    while !stopped.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    return;
                }
                let _ = stream.write_all(body);
            }
        });
        Self { address, stop }
    }

    fn serving(package: Vec<u8>) -> Self {
        let checksum = format!("{}  {ZIP_NAME}\n", sha256::digest(&package));
        Self::start(package, checksum, false, false)
    }

    fn install_into(
        &self,
        target: &Path,
        cancelled: &AtomicBool,
        report: &dyn Fn(Progress),
    ) -> Result<(), InstallError> {
        let url = format!("{}/{ZIP_NAME}", self.address);
        install(
            &PackageSource {
                url: &url,
                checksum_url: &format!("{url}.sha256"),
                name: ZIP_NAME,
                max_bytes: 512 * 1024 * 1024,
            },
            &InstallPaths::for_target(target),
            true,
            cancelled,
            report,
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(self.address.trim_start_matches("http://"));
    }
}

fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn unpacks_backslash_names_written_by_windows_powershell() {
    let directory = fresh_dir("backslash");
    let archive = zip_of(&[
        ("engine\\license\\a.txt", b"license"),
        ("engine/b.bin", b"data"),
    ]);
    let (result, files) = unpack_bytes(&directory, &archive, MAX_UNPACKED_BYTES);
    result.unwrap();
    assert_eq!(
        std::fs::read(files.join("engine").join("license").join("a.txt")).unwrap(),
        b"license"
    );
    assert_eq!(
        std::fs::read(files.join("engine").join("b.bin")).unwrap(),
        b"data"
    );
}

#[test]
fn refuses_names_that_leave_the_folder() {
    for name in [
        "../a",
        "engine\\..\\..\\a",
        "/a",
        "\\\\host\\share\\a",
        "C:\\a",
        "C:a",
        "a.txt:stream",
    ] {
        assert!(
            matches!(safe_relative_path(name), Err(InstallError::UnsafeName(_))),
            "{name}"
        );
    }
    let directory = fresh_dir("traversal");
    let (result, _) = unpack_bytes(
        &directory,
        &zip_of(&[("..\\outside.txt", b"x")]),
        MAX_UNPACKED_BYTES,
    );
    assert!(matches!(result, Err(InstallError::UnsafeName(_))));
    assert!(!directory.join("outside.txt").exists());
}

#[test]
fn stops_when_the_unpacked_size_passes_the_limit() {
    let directory = fresh_dir("limit");
    let archive = zip_of(&[("a", &[0; 600]), ("b", &[0; 600])]);
    let (result, _) = unpack_bytes(&directory, &archive, 1000);
    assert!(matches!(result, Err(InstallError::TooLarge)));
}

#[test]
fn a_missing_release_and_a_bad_checksum_leave_nothing_behind() {
    let directory = fresh_dir("rejected");
    let target = directory.join("engine");
    let run = |server: Server| server.install_into(&target, &AtomicBool::new(false), &|_| {});

    let missing = run(Server::start(Vec::new(), String::new(), true, false));
    assert!(matches!(missing, Err(InstallError::NotPublished)));

    let wrong = format!("{}  {ZIP_NAME}\n", sha256::digest(b"other"));
    let damaged = run(Server::start(zip_of(&[("a", b"x")]), wrong, false, false));
    assert!(matches!(damaged, Err(InstallError::Download(_))));

    let without_engine = run(Server::serving(zip_of(&[("engine/readme.txt", b"x")])));
    assert!(matches!(without_engine, Err(InstallError::NoEngine)));
    assert_eq!(names_in(&directory), Vec::<String>::new());
}

#[test]
fn cancel_ends_a_stalled_download() {
    let directory = fresh_dir("cancel");
    let package = zip_of(&[("a", b"x")]);
    let checksum = format!("{}  {ZIP_NAME}\n", sha256::digest(&package));
    let server = Server::start(package, checksum, false, true);
    let cancelled = AtomicBool::new(false);
    let started = Instant::now();
    let result = server.install_into(&directory.join("engine"), &cancelled, &|progress| {
        assert!(matches!(progress, Progress::Downloading(_)));
        cancelled.store(true, Ordering::SeqCst);
    });
    assert!(matches!(result, Err(InstallError::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(names_in(&directory), Vec::<String>::new());
}

#[test]
fn a_folder_with_other_files_is_refused_and_kept() {
    let directory = fresh_dir("occupied");
    let target = directory.join("engine");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("mine.txt"), b"mine").unwrap();
    let result = Server::serving(zip_of(&[("a", b"x")])).install_into(
        &target,
        &AtomicBool::new(false),
        &|_| {},
    );
    assert!(matches!(result, Err(InstallError::Occupied(_))));
    assert_eq!(std::fs::read(target.join("mine.txt")).unwrap(), b"mine");
}

#[test]
fn an_interrupted_swap_is_restored() {
    let directory = fresh_dir("restore");
    let paths = InstallPaths::for_target(&directory.join("engine"));
    std::fs::create_dir_all(&paths.previous).unwrap();
    std::fs::write(paths.previous.join("kept"), b"kept").unwrap();
    paths.restore_interrupted_swap().unwrap();
    assert_eq!(std::fs::read(paths.target.join("kept")).unwrap(), b"kept");
    assert!(!paths.previous.exists());
}

#[test]
fn an_empty_folder_does_not_displace_the_previous_engine() {
    let directory = fresh_dir("restore_over_empty");
    let paths = InstallPaths::for_target(&directory.join("engine"));
    std::fs::create_dir_all(&paths.previous).unwrap();
    std::fs::write(paths.previous.join("kept"), b"kept").unwrap();
    std::fs::create_dir_all(&paths.target).unwrap();
    paths.restore_interrupted_swap().unwrap();
    assert_eq!(std::fs::read(paths.target.join("kept")).unwrap(), b"kept");
}

#[test]
fn the_previous_engine_is_kept_while_the_target_has_none() {
    let directory = fresh_dir("keep_previous");
    let paths = InstallPaths::for_target(&directory.join("engine"));
    for folder in [&paths.previous, &paths.target] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("file"), b"x").unwrap();
    }
    paths.restore_interrupted_swap().unwrap();
    discard_previous(&paths);
    assert!(paths.previous.join("file").is_file());
}

#[test]
fn only_one_install_runs_at_a_time() {
    let directory = fresh_dir("lock");
    let paths = InstallPaths::for_target(&directory.join("engine"));
    let lock = paths.acquire().unwrap();
    assert!(matches!(
        paths.acquire(),
        Err(InstallError::AlreadyInstalling)
    ));
    drop(lock);
    assert!(!paths.lock.exists());
    paths.acquire().unwrap();
}

#[test]
fn a_rename_waits_until_the_folder_is_free() {
    let directory = fresh_dir("busy");
    let from = directory.join("from");
    let to = directory.join("to");
    std::fs::create_dir_all(&from).unwrap();
    let held = std::fs::File::create(from.join("held")).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(held);
        });
        rename_when_free(&from, &to).unwrap();
    });
    assert!(to.join("held").is_file());
}

#[cfg(server_private)]
#[path = "engine_install_private.rs"]
mod private;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

use super::{
    FILES, HookFiles, HookFilesError, LOCK_FILE, WORKSPACE, X64_DLL, X86_DLL, X86_INJECTOR,
    installed_path,
};
use crate::package_server::{Server, zip_of};
use crate::temp_path::TempPath;
use crate::update::UpdateError;
use crate::update::apply::backup_path;
use crate::update::sha256;

const NEW: [&[u8]; 3] = [b"new x64", b"new x86", b"new injector"];
const CLOSED_PORT: &str = "http://127.0.0.1:9";
const V0_3_0_CHECKSUMS: &str = "\
360b07dd06c1583b3d560841b4097b556d8ada974e751d6e9cfe37c3b570cc2d  x64/lunahook_rs64.dll
90126e4e05036a480ae28d913252a5c2b5687273b3e14280f9ad94d2375e3e59  x86/lunahook_rs32.dll
2c131a37a436e7ec0a21d5ae279f7c41639eee2cdc4e178a1309692de4fe0ad2  x86/anemone_inject32.exe
";

fn fresh_root(case: &str) -> TempPath {
    TempPath::new(&format!("hook_files_{case}"), "")
}

fn checksums(bodies: [&[u8]; 3]) -> String {
    FILES
        .iter()
        .zip(bodies)
        .map(|(name, body)| format!("{}  {name}\r\n", sha256::digest(body)))
        .collect()
}

fn package(bodies: [&[u8]; 3]) -> Vec<u8> {
    zip_of(&[
        ("anemone_rs.exe", b"app"),
        ("hook/x64/lunahook_rs64.dll", bodies[0]),
        ("hook/x86/lunahook_rs32.dll", bodies[1]),
        ("hook/x86/anemone_inject32.exe", bodies[2]),
    ])
}

fn files_in(root: &Path, address: &str) -> HookFiles {
    let mut files = HookFiles::published(root.to_path_buf(), &checksums(NEW), "0.0.0");
    files.package.url = address.to_string();
    files
}

fn install(root: &Path, name: &str, body: &[u8]) {
    let path = installed_path(root, name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn read(root: &Path, name: &str) -> Vec<u8> {
    std::fs::read(installed_path(root, name)).unwrap()
}

fn ensure(files: &HookFiles) -> Result<(), HookFilesError> {
    files.ensure(&AtomicBool::new(false), &|| {}).map(drop)
}

fn assert_all_new(root: &Path) {
    for (name, body) in FILES.into_iter().zip(NEW) {
        assert_eq!(read(root, name), body, "{name}");
    }
    assert!(!root.join(WORKSPACE).exists());
    assert!(!root.join(LOCK_FILE).exists());
}

#[test]
fn a_build_that_is_not_published_expects_no_files() {
    let root = fresh_root("unpublished");
    let mut files = HookFiles::published(root.to_path_buf(), "", "0.0.0");
    files.package.url = CLOSED_PORT.to_string();
    ensure(&files).unwrap();
    assert!(!root.exists());
}

#[test]
fn matching_files_need_no_download() {
    let root = fresh_root("matching");
    for (name, body) in FILES.into_iter().zip(NEW) {
        install(&root, name, body);
    }
    ensure(&files_in(&root, CLOSED_PORT)).unwrap();
    assert_all_new(&root);
}

#[test]
fn old_and_missing_files_are_replaced_and_backups_are_removed_later() {
    let root = fresh_root("old");
    install(&root, X64_DLL, b"old x64");
    install(&root, X86_INJECTOR, NEW[2]);
    let server = Server::serving(package(NEW));
    let files = files_in(&root, &server.address);
    let announced = AtomicUsize::new(0);
    files
        .ensure(&AtomicBool::new(false), &|| {
            announced.fetch_add(1, Ordering::SeqCst);
        })
        .map(drop)
        .unwrap();
    assert_all_new(&root);
    assert_eq!(announced.load(Ordering::SeqCst), 1);
    let backup = backup_path(&installed_path(&root, X64_DLL));
    assert_eq!(std::fs::read(&backup).unwrap(), b"old x64");
    std::fs::create_dir_all(root.join(WORKSPACE)).unwrap();
    let replacing = files.lock().unwrap().unwrap();
    files.remove_leftovers();
    assert!(backup.exists());
    drop(replacing);
    files.remove_leftovers();
    assert!(!backup.exists());
    assert_all_new(&root);
}

fn system_dll() -> Vec<u8> {
    let system = std::env::var_os("SystemRoot").unwrap();
    std::fs::read(Path::new(&system).join("System32").join("version.dll")).unwrap()
}

fn load(path: &Path) -> HMODULE {
    let module = unsafe { LoadLibraryW(crate::win32::to_wide(path.to_str().unwrap()).as_ptr()) };
    assert!(!module.is_null());
    module
}

#[test]
fn a_dll_that_a_process_has_loaded_is_replaced_once() {
    let root = fresh_root("loaded");
    install(&root, X64_DLL, &system_dll());
    let path = installed_path(&root, X64_DLL);
    let module = load(&path);
    let server = Server::serving(package(NEW));
    let files = files_in(&root, &server.address);
    let first = ensure(&files);
    files.remove_leftovers();
    let backup_kept = backup_path(&path).exists();
    let after_first = read(&root, X64_DLL);
    install(&root, X64_DLL, b"next version");
    let second = ensure(&files);
    let after_second = read(&root, X64_DLL);
    unsafe { FreeLibrary(module) };
    first.unwrap();
    assert!(backup_kept);
    assert_eq!(after_first, NEW[0]);
    assert!(matches!(second, Err(HookFilesError::InUse { .. })));
    assert_eq!(after_second, b"next version");
    ensure(&files).unwrap();
    assert_all_new(&root);
}

#[test]
fn checked_files_can_be_loaded_but_not_replaced_until_released() {
    let root = fresh_root("held");
    let dll = system_dll();
    let bodies = [dll.as_slice(), NEW[1], NEW[2]];
    for (name, body) in FILES.into_iter().zip(bodies) {
        install(&root, name, body);
    }
    let old = HookFiles::published(root.to_path_buf(), &checksums(bodies), "0.0.0");
    let held = old.ensure(&AtomicBool::new(false), &|| {}).unwrap();
    let server = Server::serving(package(NEW));
    let new = files_in(&root, &server.address);
    assert!(matches!(ensure(&new), Err(HookFilesError::InUse { .. })));
    assert_eq!(read(&root, X64_DLL), dll);
    let module = load(&installed_path(&root, X64_DLL));
    unsafe { FreeLibrary(module) };
    drop(held);
    ensure(&new).unwrap();
    assert_all_new(&root);
}

#[test]
fn a_failed_download_keeps_the_old_files() {
    let root = fresh_root("failed");
    install(&root, X64_DLL, b"old x64");
    let kept = || {
        assert_eq!(read(&root, X64_DLL), b"old x64");
        assert!(!installed_path(&root, X86_DLL).exists());
        assert!(!root.join(WORKSPACE).exists());
    };

    let offline = ensure(&files_in(&root, CLOSED_PORT));
    assert!(matches!(
        offline,
        Err(HookFilesError::Download(UpdateError::Network(_)))
    ));
    kept();

    let missing = Server::start(Vec::new(), String::new(), true, false);
    let missing = ensure(&files_in(&root, &missing.address));
    assert!(matches!(
        missing,
        Err(HookFilesError::Download(UpdateError::Api { code: 404 }))
    ));
    kept();

    let broken = Server::serving(b"not a zip".to_vec());
    let broken = ensure(&files_in(&root, &broken.address));
    assert!(matches!(broken, Err(HookFilesError::Archive(_))));
    kept();

    let other = Server::serving(package([NEW[0], b"another build", NEW[2]]));
    let other = ensure(&files_in(&root, &other.address));
    assert!(matches!(other, Err(HookFilesError::Unexpected(X86_DLL))));
    kept();
}

#[test]
fn stopping_ends_a_running_download() {
    let root = fresh_root("stopped");
    let body = package(NEW);
    let server = Server::start(body, String::new(), false, true);
    let files = files_in(&root, &server.address);
    let cancelled = AtomicBool::new(false);
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            cancelled.store(true, Ordering::SeqCst);
        });
        files.ensure(&cancelled, &|| {}).map(drop)
    });
    assert!(matches!(result, Err(HookFilesError::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!root.join(WORKSPACE).exists());
}

#[test]
fn a_second_check_waits_for_the_running_one() {
    let root = fresh_root("waiting");
    let files = files_in(&root, CLOSED_PORT);
    let lock = files.lock().unwrap().unwrap();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| ensure(&files));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!waiting.is_finished());
        for (name, body) in FILES.into_iter().zip(NEW) {
            install(&root, name, body);
        }
        drop(lock);
        waiting.join().unwrap().unwrap();
    });
    assert_all_new(&root);
}

#[test]
#[ignore = "downloads the published v0.3.0 package"]
fn the_published_package_replaces_old_files() {
    let root = fresh_root("published");
    install(&root, X64_DLL, b"old x64");
    let files = HookFiles::published(root.to_path_buf(), V0_3_0_CHECKSUMS, "0.3.0");
    let held = files.ensure(&AtomicBool::new(false), &|| {}).unwrap();
    assert_eq!(held.0.len(), FILES.len());
}

pub mod inject;
pub mod pipe_client;
pub mod process_list;
pub mod text_bridge;
mod worker;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};

pub use worker::{HookEvent, HookRequest, HookWorker};

use text_bridge::HookSource;

static SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_session_active(active: bool) {
    SESSION_ACTIVE.store(active, Ordering::Release);
}

pub(crate) fn session_active() -> bool {
    SESSION_ACTIVE.load(Ordering::Acquire)
}

static SELECTED_TEXT_SOURCE: RwLock<Option<HookSource>> = RwLock::new(None);

pub(crate) fn set_selected_text_source(source: Option<HookSource>) {
    *SELECTED_TEXT_SOURCE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = source;
}

pub(crate) fn is_selected_text_source(source: HookSource) -> bool {
    *SELECTED_TEXT_SOURCE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        == Some(source)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub name: String,
    pub sha256: Option<String>,
}

static SESSION_IDENTITY: Mutex<Option<ProcessIdentity>> = Mutex::new(None);

pub(crate) fn set_session_identity(identity: Option<ProcessIdentity>) {
    *SESSION_IDENTITY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = identity;
}

#[cfg_attr(not(mys_private), allow(dead_code))]
pub fn session_identity() -> Option<ProcessIdentity> {
    SESSION_IDENTITY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn compute_exe_digest(pid: u32) -> Option<String> {
    use std::io::Read;

    let path = process_list::process_image_full_path(pid)?;
    let file = std::fs::File::open(&path).ok()?;
    let mut hasher = crate::update::sha256::Hasher::new().ok()?;
    let mut reader = std::io::BufReader::with_capacity(256 * 1024, file);
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => hasher.update(&chunk[..read]).ok()?,
            Err(_) => return None,
        }
    }
    Some(hasher.finish().ok()?.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X64,
    X86,
}

impl Arch {
    pub fn folder(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
        }
    }
}

pub(crate) fn hook_dir(arch: Arch) -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default();
    exe_dir.join("hook").join(arch.folder())
}

pub(crate) fn dll_path(arch: Arch) -> PathBuf {
    hook_dir(arch).join(match arch {
        Arch::X64 => "lunahook_rs64.dll",
        Arch::X86 => "lunahook_rs32.dll",
    })
}

pub(crate) fn inject32_helper_path() -> PathBuf {
    hook_dir(Arch::X86).join("anemone_inject32.exe")
}

#[cfg(test)]
#[path = "../../tests/unit/hook/mod.rs"]
mod tests;

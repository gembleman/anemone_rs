mod files;
pub mod inject;
pub mod pipe_client;
pub mod process_list;
pub mod text_bridge;
mod worker;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};

pub(crate) use files::HookFiles;
pub use worker::{HookEvent, HookRequest, HookWorker};

use crate::sync_util::lock_or_recover;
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
    *lock_or_recover(&SESSION_IDENTITY) = identity;
}

#[allow(dead_code)]
pub fn session_identity() -> Option<ProcessIdentity> {
    lock_or_recover(&SESSION_IDENTITY).clone()
}

fn compute_exe_digest(pid: u32) -> Option<String> {
    let path = process_list::process_image_full_path(pid)?;
    let digest = crate::update::sha256::digest_file(path.as_ref()).ok()?;
    Some(digest.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X64,
    X86,
}

impl Arch {
    pub fn label(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::X86 => "x86",
        }
    }
}

pub(crate) fn hook_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_default();
    exe_dir.join("hook")
}

pub(crate) fn dll_path(arch: Arch) -> PathBuf {
    files::installed_path(
        &hook_dir(),
        match arch {
            Arch::X64 => files::X64_DLL,
            Arch::X86 => files::X86_DLL,
        },
    )
}

pub(crate) fn inject32_helper_path() -> PathBuf {
    files::installed_path(&hook_dir(), files::X86_INJECTOR)
}

#[cfg(test)]
#[path = "../../tests/unit/hook/mod.rs"]
mod tests;

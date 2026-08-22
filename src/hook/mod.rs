pub mod inject;
pub mod pipe_client;
pub mod process_list;
pub mod text_bridge;
mod worker;

use std::path::PathBuf;

pub use worker::{HookEvent, HookRequest, HookWorker};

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

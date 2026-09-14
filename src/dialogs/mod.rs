pub mod helpers;
pub(crate) mod host;
pub(crate) mod models;

pub mod backlog;
pub mod color;
pub mod file_dialog;
pub mod file_trans;
mod file_trans_preview;
pub mod file_trans_progress;
pub mod font;
pub mod glossary;
pub(crate) mod hook_find;
pub mod settings;
pub mod translate;
mod translation_route;

pub use backlog::BacklogDialog;
pub use file_trans::FileTransDialog;
pub use settings::SettingsDialog;
pub use translate::TranslateDialog;

pub(crate) const TBM_GETPOS: u32 = 1024;

fn trackbar_thumb_position(code: u32, wparam: usize) -> Option<i32> {
    use windows_sys::Win32::UI::Controls::{TB_THUMBPOSITION, TB_THUMBTRACK};

    match code {
        TB_THUMBPOSITION | TB_THUMBTRACK => Some(((wparam >> 16) & 0xffff) as i32),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/dialogs/resources.rs"]
mod resource_tests;

pub mod color;
pub mod font;
pub mod settings;
pub mod translate;
pub mod backlog;

pub use settings::SettingsDialog;
pub use translate::TranslateDialog;
pub use backlog::{BacklogDialog, LogEntry, add_to_backlog};

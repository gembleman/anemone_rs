mod decode;
mod kirikiri;
mod merger;

pub use decode::LeadBytes;
pub(crate) use kirikiri::{is_kirikiri_engine, postprocess_hook_text};
pub use merger::{HookSource, HookText, TextMerger};

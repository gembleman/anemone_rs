use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HookConfig {
    pub enabled: bool,
    pub auto_attach_last: bool,
    pub last_target_pid: u32,
    #[serde(default)]
    pub last_target_name: String,
    pub merge_window_ms: u32,
    pub max_text_length: u32,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_attach_last: true,
            last_target_pid: 0,
            last_target_name: String::new(),
            merge_window_ms: 50,
            max_text_length: 2000,
        }
    }
}

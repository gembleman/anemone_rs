use serde::{Deserialize, Serialize};

const MAX_SAVED_PROFILES: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedHookProfile {
    pub process_name: String,
    pub exe_sha256: Option<String>,
    pub hook_name: String,
    pub hook_code: Option<String>,
}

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
    #[serde(default)]
    pub debug_log: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub diag_token: String,
    #[serde(default)]
    pub saved_profiles: Vec<SavedHookProfile>,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_attach_last: true,
            last_target_pid: 0,
            last_target_name: String::new(),
            merge_window_ms: 100,
            max_text_length: 2000,
            debug_log: false,
            diag_token: String::new(),
            saved_profiles: Vec::new(),
        }
    }
}

pub(crate) const MIN_MERGE_WINDOW_MS: u32 = 100;

pub(crate) const MAX_MERGE_WINDOW_MS: u32 = 5_000;

impl HookConfig {
    pub(crate) fn normalize(&mut self) {
        self.merge_window_ms = self
            .merge_window_ms
            .clamp(MIN_MERGE_WINDOW_MS, MAX_MERGE_WINDOW_MS);
        self.saved_profiles.retain(|profile| {
            (!profile.process_name.is_empty() || profile.exe_sha256.is_some())
                && profile.process_name.chars().count() <= 260
                && profile.hook_name.chars().count() <= 128
                && profile
                    .hook_code
                    .as_ref()
                    .is_none_or(|code| code.chars().count() <= 2_048)
        });
        if self.saved_profiles.len() > MAX_SAVED_PROFILES {
            let excess = self.saved_profiles.len() - MAX_SAVED_PROFILES;
            self.saved_profiles.drain(..excess);
        }
    }

    pub fn saved_profile(
        &self,
        process_name: &str,
        exe_sha256: Option<&str>,
    ) -> Option<&SavedHookProfile> {
        if let Some(digest) = exe_sha256 {
            self.saved_profiles
                .iter()
                .find(|profile| profile.exe_sha256.as_deref() == Some(digest))
                .or_else(|| {
                    self.saved_profiles.iter().find(|profile| {
                        profile.exe_sha256.is_none()
                            && profile.process_name.eq_ignore_ascii_case(process_name)
                    })
                })
        } else {
            self.saved_profiles
                .iter()
                .find(|profile| profile.process_name.eq_ignore_ascii_case(process_name))
        }
    }

    pub fn save_profile(&mut self, profile: SavedHookProfile) {
        self.saved_profiles.retain(|saved| {
            let same_hash = profile.exe_sha256.is_some()
                && saved.exe_sha256.as_deref() == profile.exe_sha256.as_deref();
            !same_hash
                && !saved
                    .process_name
                    .eq_ignore_ascii_case(&profile.process_name)
        });
        self.saved_profiles.push(profile);
        if self.saved_profiles.len() > MAX_SAVED_PROFILES {
            let excess = self.saved_profiles.len() - MAX_SAVED_PROFILES;
            self.saved_profiles.drain(..excess);
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/config/hook.rs"]
mod tests;

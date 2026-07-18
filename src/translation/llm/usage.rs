use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

const DAILY_CALL_WARN_THRESHOLD: u32 = 500;

const RETAIN_DAYS: usize = 30;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DayStats {
    calls: u32,
    input_bytes: u64,
    output_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct UsageFile {
    #[serde(default)]
    days: BTreeMap<String, DayStats>,
}

fn usage_path() -> &'static PathBuf {
    static USAGE_PATH: OnceLock<PathBuf> = OnceLock::new();
    USAGE_PATH.get_or_init(|| crate::runtime::data_file("llm_usage.json"))
}

fn lock() -> &'static Mutex<UsageFile> {
    static FILE: OnceLock<Mutex<UsageFile>> = OnceLock::new();
    FILE.get_or_init(|| {
        let loaded = std::fs::read_to_string(usage_path())
            .ok()
            .and_then(|s| serde_json::from_str::<UsageFile>(&s).ok())
            .unwrap_or_default();
        Mutex::new(loaded)
    })
}

fn today_key() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    if st.wYear == 0 {
        return "1970-01-01".to_string();
    }
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

fn prune(file: &mut UsageFile) {
    if file.days.len() > RETAIN_DAYS {
        let to_remove: Vec<String> = file.days.keys().rev().skip(RETAIN_DAYS).cloned().collect();
        for k in to_remove {
            file.days.remove(&k);
        }
    }
}

fn save_locked(file: &UsageFile) {
    let path = usage_path();
    if let Err(error) = save_to_path(file, path) {
        tracing::warn!("llm_usage 저장 실패: {error}");
    }
}

fn save_to_path(file: &UsageFile, path: &std::path::Path) -> Result<(), String> {
    let serialized =
        serde_json::to_string_pretty(file).map_err(|error| format!("직렬화 실패: {error}"))?;
    let _: UsageFile =
        serde_json::from_str(&serialized).map_err(|error| format!("저장 전 검증 실패: {error}"))?;
    crate::fs_util::atomic_write(path, serialized.as_bytes()).map_err(|error| error.to_string())
}

pub fn record(input_bytes: usize, output_bytes: usize) {
    let key = today_key();
    let (today_calls, threshold_crossed) = {
        let mut g = match lock().lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let entry = g.days.entry(key.clone()).or_default();
        let prev_calls = entry.calls;
        entry.calls = entry.calls.saturating_add(1);
        entry.input_bytes = entry.input_bytes.saturating_add(input_bytes as u64);
        entry.output_bytes = entry.output_bytes.saturating_add(output_bytes as u64);
        let crossed =
            prev_calls < DAILY_CALL_WARN_THRESHOLD && entry.calls >= DAILY_CALL_WARN_THRESHOLD;
        let calls = entry.calls;
        prune(&mut g);
        save_locked(&g);
        (calls, crossed)
    };

    if threshold_crossed {
        static WARNED: AtomicBool = AtomicBool::new(false);
        if !WARNED.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                "LLM 일일 호출 수 임계({}) 초과 — 오늘({}) 현재 {} 회. \
                 비용 폭주에 주의. llm_usage.json 확인.",
                DAILY_CALL_WARN_THRESHOLD,
                key,
                today_calls,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_file_is_replaced_atomically_with_valid_json() {
        let root = std::env::temp_dir().join(format!(
            "anemone-usage-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = root.join("llm_usage.json");
        let mut file = UsageFile::default();
        file.days.insert(
            "2026-07-18".to_string(),
            DayStats {
                calls: 3,
                input_bytes: 20,
                output_bytes: 40,
            },
        );

        save_to_path(&file, &path).unwrap();

        let loaded: UsageFile =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.days["2026-07-18"].calls, 3);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
}

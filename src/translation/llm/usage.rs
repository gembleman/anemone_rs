use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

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
    USAGE_PATH.get_or_init(|| {
        if let Ok(exe_path) = std::env::current_exe()
            && let Some(exe_dir) = exe_path.parent()
        {
            return exe_dir.join("llm_usage.json");
        }
        PathBuf::from("llm_usage.json")
    })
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
        let to_remove: Vec<String> = file
            .days
            .keys()
            .rev()
            .skip(RETAIN_DAYS)
            .cloned()
            .collect();
        for k in to_remove {
            file.days.remove(&k);
        }
    }
}

fn save_locked(file: &UsageFile) {
    let path = usage_path();
    match serde_json::to_string_pretty(file) {
        Ok(s) => {
            if let Err(e) = std::fs::write(path, s) {
                tracing::warn!("llm_usage 저장 실패: {e}");
            }
        }
        Err(e) => tracing::warn!("llm_usage 직렬화 실패: {e}"),
    }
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
        let crossed = prev_calls < DAILY_CALL_WARN_THRESHOLD
            && entry.calls >= DAILY_CALL_WARN_THRESHOLD;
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

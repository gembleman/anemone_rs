mod pool;

use std::io::{BufRead, BufWriter, Write};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::{EzTransTranslator, Language};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EzTransProcessConfig {
    pub dictionary_path: String,
    pub ehnd_path: String,
    pub process_count: usize,
}

#[derive(Serialize, Deserialize)]
pub(super) struct WorkerRequest<T = String> {
    text: T,
}

#[derive(Serialize, Deserialize)]
pub(super) struct WorkerResponse {
    result: Result<String, String>,
}

pub fn write_worker_request(writer: &mut impl Write, text: &str) -> serde_json::Result<()> {
    serde_json::to_writer(writer, &WorkerRequest { text })
}

pub trait EzTransBatchTranslator: Send + Sync {
    fn process_count(&self) -> usize;

    fn translate_batches(
        &self,
        batches: Vec<Vec<Arc<str>>>,
        cancelled: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Vec<Vec<String>>, String>;
}

pub(crate) struct EzTransProcessPoolRegistry {
    slot: Mutex<Option<Arc<pool::EzTransProcessPool>>>,
}

impl EzTransProcessPoolRegistry {
    pub fn new() -> Self {
        Self {
            slot: Mutex::new(None),
        }
    }

    pub fn get(
        &self,
        config: &EzTransProcessConfig,
    ) -> Result<Arc<pool::EzTransProcessPool>, String> {
        let mut guard = self
            .slot
            .lock()
            .map_err(|_| "EzTrans helper 풀 상태가 손상되었습니다".to_string())?;
        if let Some(pool) = guard.as_ref()
            && pool.matches(config)
        {
            return Ok(pool.clone());
        }
        let pool = Arc::new(pool::EzTransProcessPool::new(config.clone())?);
        *guard = Some(pool.clone());
        Ok(pool)
    }
}

pub(crate) fn run_eztrans_worker(dictionary_path: &str, ehnd_path: &str) -> Result<(), String> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = BufWriter::new(stdout.lock());
    let mut translator = match EzTransTranslator::new(dictionary_path, ehnd_path) {
        Ok(translator) => {
            write_worker_response(&mut writer, Ok("ready".into()))?;
            translator
        }
        Err(error) => {
            write_worker_response(&mut writer, Err(error.clone()))?;
            return Err(error);
        }
    };

    let mut line = String::new();
    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .map_err(|error| format!("helper 요청 읽기 실패: {error}"))?;
        if read == 0 {
            return Ok(());
        }
        let request: WorkerRequest = match serde_json::from_str(&line) {
            Ok(request) => request,
            Err(error) => {
                write_worker_response(&mut writer, Err(format!("helper 요청 파싱 실패: {error}")))?;
                continue;
            }
        };
        let result = translator
            .translate(&request.text, Language::Jpn, Language::Kor)
            .map_err(|error| error.to_string());
        write_worker_response(&mut writer, result)?;
    }
}

fn write_worker_response(
    writer: &mut impl Write,
    result: Result<String, String>,
) -> Result<(), String> {
    serde_json::to_writer(&mut *writer, &WorkerResponse { result })
        .map_err(|error| format!("helper 응답 직렬화 실패: {error}"))?;
    writer
        .write_all(b"\n")
        .and_then(|_| writer.flush())
        .map_err(|error| format!("helper 응답 전송 실패: {error}"))
}

#[cfg(test)]
#[path = "../../../tests/unit/translation/eztrans_process.rs"]
mod tests;

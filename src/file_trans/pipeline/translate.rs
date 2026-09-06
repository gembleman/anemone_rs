use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::TranslationContext;
use crate::file_trans::eztrans::should_translate_line;
use crate::file_trans::input::InputLine;
use crate::file_trans::{FileTranslationError, FileTranslationRequest};
use crate::translation::PreparedJob;
use crate::translation::worker::{TranslationDispatch, TranslationRequest};

pub(super) fn translate_lines(
    lines: &[InputLine],
    job_data: &FileTranslationRequest,
    translation: &TranslationContext<'_>,
) -> Result<Vec<String>, FileTranslationError> {
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let originals: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    translation.runtime.block_on(translate_lines_async(
        &originals,
        job_data,
        translation.http_client,
        Arc::clone(&translation.http_concurrency),
    ))
}

async fn translate_lines_async(
    lines: &[&str],
    job_data: &FileTranslationRequest,
    client: &reqwest::Client,
    concurrency: std::sync::Arc<tokio::sync::Semaphore>,
) -> Result<Vec<String>, FileTranslationError> {
    let mut tasks = tokio::task::JoinSet::new();
    let mut task_indices: HashMap<tokio::task::Id, usize> = HashMap::new();
    for (index, &line) in lines.iter().enumerate() {
        if !should_translate_line(line, job_data.no_trans_linefeed) {
            continue;
        }
        let task_client = client.clone();
        let task_job = job_data.translation.clone();
        let task_cancel = Arc::clone(&job_data.cancel_token);
        let task_concurrency = Arc::clone(&concurrency);
        let text: Arc<str> = Arc::from(line);
        let abort_handle = tasks.spawn(async move {
            (
                index,
                translate_line_task(text, task_job, task_client, task_cancel, task_concurrency)
                    .await,
            )
        });
        task_indices.insert(abort_handle.id(), index);
    }

    let mut results: Vec<Option<String>> = vec![None; lines.len()];
    let outcome: Result<(), FileTranslationError> = tokio::select! {
        _ = wait_for_cancellation(&job_data.cancel_token) => Err(FileTranslationError::Cancelled),
        _ = async {
            while let Some(joined) = tasks.join_next_with_id().await {
                match joined {
                    Ok((_, (index, translated))) => results[index] = Some(translated),
                    Err(join_error) => {
                        tracing::warn!("file translation task panicked: {join_error}");
                        if let Some(&index) = task_indices.get(&join_error.id()) {
                            results[index] = Some(format!("[번역 실패: 작업 패닉: {join_error}]"));
                        }
                    }
                }
            }
        } => Ok(()),
    };
    outcome?;

    if job_data.cancel_token.load(Ordering::SeqCst) {
        return Err(FileTranslationError::Cancelled);
    }

    Ok(results
        .into_iter()
        .zip(lines)
        .map(|(result, &original)| match result {
            Some(translated) => translated,
            None => original.to_string(),
        })
        .collect())
}

async fn translate_line_task(
    text: Arc<str>,
    job: PreparedJob,
    client: reqwest::Client,
    cancel_token: Arc<std::sync::atomic::AtomicBool>,
    concurrency: Arc<tokio::sync::Semaphore>,
) -> String {
    let Ok(_permit) = concurrency.acquire_owned().await else {
        return "[번역 실패: 동시성 게이트가 닫혔습니다]".to_string();
    };
    if cancel_token.load(Ordering::SeqCst) {
        return "[번역 실패: 취소됨]".to_string();
    }
    let request = TranslationRequest { id: 0, text, job };
    match TranslationDispatch::translate_async(&request, &client).await {
        Ok(translated) => translated,
        Err(error) => {
            tracing::warn!(
                category = error.log_category(),
                status_code = ?error.log_status_code(),
                "file translation line failed"
            );
            format!("[번역 실패: {error}]")
        }
    }
}

#[cfg(test)]
pub fn translate_line(
    line: &str,
    job_data: &FileTranslationRequest,
    translation: &TranslationContext<'_>,
) -> Result<String, FileTranslationError> {
    if !should_translate_line(line, job_data.no_trans_linefeed) {
        return Ok(line.to_string());
    }

    let request = TranslationRequest {
        id: 0,
        text: std::sync::Arc::from(line),
        job: job_data.translation.clone(),
    };

    let result = translation.runtime.block_on(async {
        tokio::select! {
            result = TranslationDispatch::translate_async(&request, translation.http_client) => Some(result),
            () = wait_for_cancellation(&job_data.cancel_token) => None,
        }
    });

    match result {
        None => Err(FileTranslationError::Cancelled),
        Some(Ok(translated)) => Ok(translated),
        Some(Err(error)) => {
            tracing::warn!(
                category = error.log_category(),
                status_code = ?error.log_status_code(),
                input_bytes = line.len(),
                "file translation line failed"
            );
            Ok(format!("[번역 실패: {error}]"))
        }
    }
}

async fn wait_for_cancellation(token: &std::sync::atomic::AtomicBool) {
    while !token.load(Ordering::SeqCst) {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

use std::collections::HashMap;
use std::sync::Arc;

use quick_cache::unsync::Cache;

use super::input::InputLine;
use super::{FileTranslationError, FileTranslationRequest};
use crate::translation::{BatchError, BatchTranslator};

pub(super) const WINDOW_MAX_LINES: usize = 1_000;
pub(super) const WINDOW_MAX_CHARS: usize = 320 * 1024;
pub(super) const CACHE_MAX_ENTRIES: usize = 100_000;

pub struct BoundedTranslationCache {
    entries: Cache<Arc<str>, Arc<str>>,
}

impl BoundedTranslationCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Cache::new(capacity),
        }
    }

    fn get(&self, original: &str) -> Option<Arc<str>> {
        self.entries.get(original).cloned()
    }

    fn insert(&mut self, original: Arc<str>, translated: Arc<str>) {
        self.entries.insert(original, translated);
    }
}

pub fn translate_window(
    lines: &[InputLine],
    job_data: &FileTranslationRequest,
    translator: &dyn BatchTranslator,
    cache: &mut BoundedTranslationCache,
) -> Result<Vec<Option<Arc<str>>>, FileTranslationError> {
    let mut results = vec![None; lines.len()];
    let mut miss_by_text: HashMap<&str, usize> = HashMap::new();
    let mut misses = Vec::<Arc<str>>::new();
    let mut line_misses = vec![None; lines.len()];

    for (index, line) in lines.iter().enumerate() {
        if !should_translate_line(&line.text, job_data.no_trans_linefeed) {
            continue;
        }
        if let Some(translated) = cache.get(&line.text) {
            results[index] = Some(translated);
            continue;
        }
        if let Some(&miss_index) = miss_by_text.get(line.text.as_str()) {
            line_misses[index] = Some(miss_index);
            continue;
        }
        let original: Arc<str> = Arc::from(line.text.as_str());
        let miss_index = misses.len();
        miss_by_text.insert(&line.text, miss_index);
        misses.push(original);
        line_misses[index] = Some(miss_index);
    }
    drop(miss_by_text);

    if misses.is_empty() {
        return Ok(results);
    }
    let translated_misses = translator
        .translate(&misses, &job_data.cancel_token)
        .map_err(|error| match error {
            BatchError::Cancelled => FileTranslationError::Cancelled,
            error => FileTranslationError::backend(error.to_string()),
        })?;
    let translated_misses = translated_misses
        .into_iter()
        .map(|translated| {
            translated.map(|text| Arc::<str>::from(job_data.translation.postprocess(text)))
        })
        .collect::<Vec<_>>();
    if translated_misses.len() != misses.len() {
        return Err(FileTranslationError::backend(format!(
            "번역 helper 결과 수가 일치하지 않습니다: 요청 {}, 응답 {}",
            misses.len(),
            translated_misses.len()
        )));
    }

    for (original, translated) in misses.iter().cloned().zip(&translated_misses) {
        if let Some(translated) = translated {
            cache.insert(original, Arc::clone(translated));
        }
    }
    for (index, miss_index) in line_misses.into_iter().enumerate() {
        if let Some(miss_index) = miss_index {
            results[index] = Some(
                translated_misses[miss_index]
                    .clone()
                    .unwrap_or_else(|| Arc::clone(&misses[miss_index])),
            );
        }
    }
    Ok(results)
}

pub(super) fn should_translate_line(line: &str, no_trans_linefeed: bool) -> bool {
    !line.is_empty() && !(no_trans_linefeed && line.trim().is_empty())
}

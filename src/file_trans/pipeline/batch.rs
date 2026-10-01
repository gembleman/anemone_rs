use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::translate::translate_lines;
use super::{FILE_HTTP_BATCH_LINES, FileJob, FileRuntime, PROGRESS_REPORT_INTERVAL};
use crate::file_trans::eztrans::{
    EZTRANS_WINDOW_MAX_CHARS, EZTRANS_WINDOW_MAX_LINES, translate_eztrans_window,
};
use crate::file_trans::input::{InputLine, open_utf8_translation_input, read_input_line};
use crate::file_trans::output::{PendingOutput, write_output};
use crate::file_trans::{FileTranslationError, FileTranslationProgress, FileTranslationRequest};

pub(super) fn process_single_file(
    file: FileJob<'_>,
    global_current: &mut i32,
    runtime: &mut FileRuntime<'_>,
    report: &impl Fn(FileTranslationProgress),
) -> Result<(), FileTranslationError> {
    let mut reader =
        open_utf8_translation_input(file.input_path).map_err(FileTranslationError::input)?;
    let mut pending_output = PendingOutput::create(file.output_path)?;
    pending_output
        .write_all(&[0xEF, 0xBB, 0xBF])
        .map_err(|error| FileTranslationError::output(error.to_string()))?;

    report(FileTranslationProgress::FileLines(file.line_count as i32));
    let mut next_line = read_input_line(&mut reader, file.input_path, true)?;
    let mut line_index = 0usize;

    while let Some(line) = next_line.take() {
        let (lines, remaining) = collect_batch(&mut reader, file.input_path, file.job_data, line)?;
        next_line = remaining;

        if file.job_data.cancel_token.load(Ordering::SeqCst) {
            return Err(FileTranslationError::Cancelled);
        }
        let translated_lines = translate_batch(&lines, file.job_data, runtime)?;

        write_batch(
            &mut pending_output,
            BatchWrite {
                lines,
                translated_lines,
                has_more_after: next_line.is_some(),
                line_count: file.line_count,
                job_data: file.job_data,
            },
            &mut line_index,
            global_current,
            report,
        )?;
    }

    pending_output.persist()
}

fn collect_batch<R: BufRead>(
    reader: &mut R,
    input_path: &Path,
    job_data: &FileTranslationRequest,
    first_line: InputLine,
) -> Result<(Vec<InputLine>, Option<InputLine>), FileTranslationError> {
    if job_data.translation.engine().is_blocking() {
        collect_eztrans_window(reader, input_path, first_line)
    } else {
        collect_http_batch(reader, input_path, first_line)
    }
}

fn collect_http_batch<R: BufRead>(
    reader: &mut R,
    input_path: &Path,
    mut line: InputLine,
) -> Result<(Vec<InputLine>, Option<InputLine>), FileTranslationError> {
    let mut lines = Vec::new();
    loop {
        lines.push(line);
        let next = read_input_line(reader, input_path, false)?;
        if lines.len() >= FILE_HTTP_BATCH_LINES {
            return Ok((lines, next));
        }
        match next {
            Some(next_line) => line = next_line,
            None => return Ok((lines, None)),
        }
    }
}

fn collect_eztrans_window<R: BufRead>(
    reader: &mut R,
    input_path: &Path,
    mut line: InputLine,
) -> Result<(Vec<InputLine>, Option<InputLine>), FileTranslationError> {
    let mut lines = Vec::new();
    let mut window_chars = 0usize;
    loop {
        let separator_chars = usize::from(!lines.is_empty());
        let line_chars = line.text.chars().count();
        let exceeds_window = !lines.is_empty()
            && (lines.len() >= EZTRANS_WINDOW_MAX_LINES
                || window_chars
                    .saturating_add(separator_chars)
                    .saturating_add(line_chars)
                    > EZTRANS_WINDOW_MAX_CHARS);
        if exceeds_window {
            return Ok((lines, Some(line)));
        }

        window_chars = window_chars
            .saturating_add(separator_chars)
            .saturating_add(line_chars);
        lines.push(line);
        match read_input_line(reader, input_path, false)? {
            Some(next_line) => line = next_line,
            None => return Ok((lines, None)),
        }
    }
}

fn translate_batch(
    lines: &[InputLine],
    job_data: &FileTranslationRequest,
    runtime: &mut FileRuntime<'_>,
) -> Result<BatchTranslations, FileTranslationError> {
    if job_data.translation.engine().is_blocking() {
        let pool = runtime.eztrans_pool.ok_or_else(|| {
            FileTranslationError::backend("EzTrans 파일 번역 helper 풀이 준비되지 않았습니다")
        })?;
        translate_eztrans_window(lines, job_data, pool, &mut runtime.eztrans_cache)
            .map(BatchTranslations::EzTrans)
    } else {
        translate_lines(lines, job_data, runtime.translation).map(BatchTranslations::Http)
    }
}

enum BatchTranslations {
    EzTrans(Vec<Option<Arc<str>>>),
    Http(Vec<String>),
}

impl BatchTranslations {
    fn iter(&self) -> impl Iterator<Item = Option<&str>> {
        let (eztrans, http) = match self {
            Self::EzTrans(lines) => (lines.as_slice(), &[][..]),
            Self::Http(lines) => (&[][..], lines.as_slice()),
        };
        eztrans
            .iter()
            .map(|line| line.as_deref())
            .chain(http.iter().map(|line| Some(line.as_str())))
    }
}

struct BatchWrite<'a> {
    lines: Vec<InputLine>,
    translated_lines: BatchTranslations,
    has_more_after: bool,
    line_count: usize,
    job_data: &'a FileTranslationRequest,
}

fn write_batch(
    pending_output: &mut PendingOutput,
    batch: BatchWrite<'_>,
    line_index: &mut usize,
    global_current: &mut i32,
    report: &impl Fn(FileTranslationProgress),
) -> Result<(), FileTranslationError> {
    let batch_len = batch.lines.len();
    for (batch_index, (line, translated)) in batch
        .lines
        .into_iter()
        .zip(batch.translated_lines.iter())
        .enumerate()
    {
        write_output(
            pending_output,
            &line.text,
            translated.unwrap_or(&line.text),
            batch.job_data.write_type,
            line.ending,
            batch_index + 1 < batch_len || batch.has_more_after,
        )?;

        *line_index += 1;
        *global_current += 1;
        if *line_index == 1
            || *line_index == batch.line_count
            || line_index.is_multiple_of(PROGRESS_REPORT_INTERVAL)
        {
            report(FileTranslationProgress::FileProgress(*line_index as i32));
            report(FileTranslationProgress::TotalProgress(*global_current));
        }

        if batch.job_data.cancel_token.load(Ordering::SeqCst) {
            return Err(FileTranslationError::Cancelled);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/file_trans/batch.rs"]
mod tests;

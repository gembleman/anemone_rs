use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
    UI::WindowsAndMessaging::PostMessageW,
};

use crate::constants::{
    WM_PROGRESS_COMPLETE, WM_PROGRESS_CURRENT, WM_PROGRESS_ERROR, WM_PROGRESS_INDEX,
    WM_PROGRESS_LIST_SIZE, WM_PROGRESS_NAME, WM_PROGRESS_TOTAL_COUNT, WM_PROGRESS_TOTAL_SIZE,
    WM_PROGRESS_UPDATE,
};
use crate::util::to_wide;
use super::file_trans::{FileTransJobData, WriteType};

struct SleepBlocker;

impl SleepBlocker {
    fn new() -> Self {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        }
        Self
    }
}

impl Drop for SleepBlocker {
    fn drop(&mut self) {
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
    }
}

pub fn file_trans_thread(job_data: Arc<FileTransJobData>) {
    let _sleep_guard = SleepBlocker::new();

    let progress_hwnd = HWND(job_data.progress_hwnd as *mut std::ffi::c_void);

    if job_data.input_files.len() != job_data.output_files.len() {
        send_error(
            progress_hwnd,
            "입력 파일과 출력 파일 수가 일치하지 않습니다.",
        );
        return;
    }

    let total_lines = calculate_total_lines(&job_data.input_files);
    if total_lines < 0 {
        send_error(progress_hwnd, "파일을 읽을 수 없습니다.");
        return;
    }

    send_progress_message(
        progress_hwnd,
        WM_PROGRESS_TOTAL_COUNT,
        0,
        job_data.input_files.len() as isize,
    );
    send_progress_message(
        progress_hwnd,
        WM_PROGRESS_TOTAL_SIZE,
        0,
        total_lines as isize,
    );

    let mut global_current_line = 0;

    for (idx, (input_path, output_path)) in job_data
        .input_files
        .iter()
        .zip(job_data.output_files.iter())
        .enumerate()
    {
        if job_data.cancel_token.load(Ordering::SeqCst) {
            send_error(progress_hwnd, "사용자가 취소했습니다.");
            return;
        }

        send_progress_message(progress_hwnd, WM_PROGRESS_INDEX, 0, (idx + 1) as isize);

        send_filename(progress_hwnd, input_path);

        match process_single_file(
            input_path,
            output_path,
            &job_data,
            progress_hwnd,
            &mut global_current_line,
        ) {
            Ok(()) => {}
            Err(e) => {
                send_error(progress_hwnd, &e);
                return;
            }
        }
    }

    send_progress_message(progress_hwnd, WM_PROGRESS_COMPLETE, 0, 0);
}

fn calculate_total_lines(files: &[PathBuf]) -> i32 {
    let mut total = 0i32;

    for path in files {
        match File::open(path) {
            Ok(file) => {
                let reader = BufReader::new(file);
                total += reader.lines().count() as i32;
            }
            Err(e) => {
                tracing::error!("Failed to open file {}: {e}", path.display());
                return -1;
            }
        }
    }

    total
}

fn process_single_file(
    input_path: &PathBuf,
    output_path: &PathBuf,
    job_data: &FileTransJobData,
    progress_hwnd: HWND,
    global_current: &mut i32,
) -> Result<(), String> {
    let input_file = File::open(input_path).map_err(|e| {
        format!(
            "입력 파일을 열 수 없습니다: {}\n{}",
            input_path.display(),
            e
        )
    })?;
    let reader = BufReader::new(input_file);

    let output_file = File::create(output_path).map_err(|e| {
        format!(
            "출력 파일을 생성할 수 없습니다: {}\n{}",
            output_path.display(),
            e
        )
    })?;
    let mut writer = BufWriter::new(output_file);

    writer
        .write_all(&[0xEF, 0xBB, 0xBF])
        .map_err(|e| e.to_string())?;

    let lines: Vec<String> = reader.lines().filter_map(|l| {
        l.inspect_err(|e| tracing::warn!("Failed to read line: {e}")).ok()
    }).collect();

    let line_count = lines.len();

    send_progress_message(progress_hwnd, WM_PROGRESS_LIST_SIZE, 0, line_count as isize);

    for (i, line) in lines.iter().enumerate() {
        if job_data.cancel_token.load(Ordering::SeqCst) {
            return Err("사용자가 취소했습니다.".to_string());
        }

        let translated = translate_line(line, job_data.no_trans_linefeed);

        write_output(
            &mut writer,
            line,
            &translated,
            job_data.write_type,
            i == line_count - 1,
        )?;

        *global_current += 1;
        send_progress_message(progress_hwnd, WM_PROGRESS_UPDATE, (i + 1) as usize, 0);
        send_progress_message(
            progress_hwnd,
            WM_PROGRESS_CURRENT,
            0,
            *global_current as isize,
        );
    }

    writer.flush().map_err(|e| e.to_string())?;

    Ok(())
}

fn translate_line(line: &str, no_trans_linefeed: bool) -> String {
    if no_trans_linefeed && line.trim().is_empty() {
        return line.to_string();
    }

    if line.trim().is_empty() {
        line.to_string()
    } else {
        format!("[번역] {}", line)
    }
}

fn write_output(
    writer: &mut BufWriter<File>,
    original: &str,
    translated: &str,
    write_type: WriteType,
    is_last: bool,
) -> Result<(), String> {
    match write_type {
        WriteType::TranslationOnly => {
            writeln!(writer, "{}", translated).map_err(|e| e.to_string())?;
        }
        WriteType::OriginalAndTrans => {
            writeln!(writer, "{}", original).map_err(|e| e.to_string())?;
            if is_last {
                write!(writer, "{}", translated).map_err(|e| e.to_string())?;
            } else {
                writeln!(writer, "{}", translated).map_err(|e| e.to_string())?;
            }
        }
        WriteType::OriginalTransNewline => {
            writeln!(writer, "{}", original).map_err(|e| e.to_string())?;
            writeln!(writer, "{}", translated).map_err(|e| e.to_string())?;
            if !is_last {
                writeln!(writer).map_err(|e| e.to_string())?;
            }
        }
    }

    Ok(())
}

fn send_progress_message(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) {
    unsafe {
        let _ = PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(lparam));
    }
}

fn send_filename(hwnd: HWND, path: &PathBuf) {
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown".to_string());

    let wide = to_wide(&filename);

    static mut FILENAME_BUFFER: [u16; 260] = [0; 260];
    unsafe {
        let buffer_ptr = std::ptr::addr_of_mut!(FILENAME_BUFFER);
        let copy_len = wide.len().min(259);
        (&mut (*buffer_ptr))[..copy_len].copy_from_slice(&wide[..copy_len]);
        (&mut (*buffer_ptr))[copy_len] = 0;

        let _ = PostMessageW(
            Some(hwnd),
            WM_PROGRESS_NAME,
            WPARAM(0),
            LPARAM((&(*buffer_ptr)).as_ptr() as isize),
        );
    }
}

fn send_error(hwnd: HWND, message: &str) {
    let wide = to_wide(message);

    static mut ERROR_BUFFER: [u16; 512] = [0; 512];
    unsafe {
        let buffer_ptr = std::ptr::addr_of_mut!(ERROR_BUFFER);
        let copy_len = wide.len().min(511);
        (&mut (*buffer_ptr))[..copy_len].copy_from_slice(&wide[..copy_len]);
        (&mut (*buffer_ptr))[copy_len] = 0;

        let _ = PostMessageW(
            Some(hwnd),
            WM_PROGRESS_ERROR,
            WPARAM(0),
            LPARAM((&(*buffer_ptr)).as_ptr() as isize),
        );
    }
}

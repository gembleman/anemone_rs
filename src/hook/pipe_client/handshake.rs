use std::ffi::OsString;
use std::fs;
use std::mem::size_of;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use lunahook_rs::protocol::{
    COMPATIBLE_SIG_BYTES, PIPE_BUFFER_SIZE, RpcHeader, VERSION_WIRE_SIZE, rpc_frame, rpc_id,
};

use super::PipeError;
use super::notification::read_u32;
use super::server::PipeServer;

const MAX_CHECK_FILE_UNITS: usize = (PIPE_BUFFER_SIZE - size_of::<i32>()) / size_of::<u16>();

const MAX_CHECK_FILES: usize = 16_384;
const MAX_CHECK_FILE_TOTAL_UNITS: usize = 1 << 20;
const MAX_CHECK_DIRECTORY_ENTRIES: usize = 65_536;

pub(super) fn perform_handshake(server: &PipeServer) -> Result<String, PipeError> {
    let mut buffer = vec![0u8; 2048];

    server.read_exact(&mut buffer[..VERSION_WIRE_SIZE])?;
    server.read_exact(&mut buffer[..COMPATIBLE_SIG_BYTES.len()])?;
    if buffer[..COMPATIBLE_SIG_BYTES.len()] != COMPATIBLE_SIG_BYTES {
        return Err(PipeError::Handshake(
            "lunahook 버전 시그니처가 일치하지 않습니다".to_string(),
        ));
    }
    server.read_exact(&mut buffer[..4])?;
    let cwd_units = read_u32(&buffer, 0);
    if cwd_units > 1024 {
        return Err(PipeError::Handshake(format!(
            "비정상적인 작업 폴더 길이: {cwd_units}"
        )));
    }
    let mut cwd_bytes = vec![0u8; cwd_units as usize * 2];
    server.read_exact(&mut cwd_bytes)?;
    let cwd_units: Vec<u16> = cwd_bytes
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    let cwd = String::from_utf16_lossy(&cwd_units);

    let cwd_path = PathBuf::from(OsString::from_wide(&cwd_units));
    send_check_files(server, &cwd_path)?;

    finish_handshake(server)?;

    Ok(cwd)
}

fn finish_handshake(server: &PipeServer) -> Result<(), PipeError> {
    let mut frame = vec![0u8; PIPE_BUFFER_SIZE];
    loop {
        let frame_len = server.read_message(&mut frame)?;
        let (id, payload) = parse_rpc_frame(&frame[..frame_len])?;
        match id {
            rpc_id::REQUEST_I18N => {
                let (key, default_raw) = parse_i18n_request(payload)?;
                let key_bytes = key.to_le_bytes();
                let response = rpc_frame(rpc_id::RESPOND_I18N, &[&key_bytes, default_raw])
                    .ok_or_else(|| {
                        PipeError::Handshake(
                            "i18n 응답이 파이프 버퍼 크기를 초과했습니다".to_string(),
                        )
                    })?;
                server.write_command(&response).map_err(|error| {
                    PipeError::Handshake(format!("i18n 응답 전송 실패: {error}"))
                })?;
            }
            rpc_id::NOTIFY_PREPARED_OK if payload.is_empty() => return Ok(()),
            rpc_id::NOTIFY_PREPARED_OK => {
                return Err(PipeError::Handshake(format!(
                    "PreparedOk payload가 비어 있지 않습니다: {}바이트",
                    payload.len()
                )));
            }
            other => {
                return Err(PipeError::Handshake(format!(
                    "PreparedOk 또는 REQUEST_I18N 대신 RPC id={other}를 받았습니다"
                )));
            }
        }
    }
}

fn parse_rpc_frame(frame: &[u8]) -> Result<(u32, &[u8]), PipeError> {
    let header_size = size_of::<RpcHeader>();
    if frame.len() < header_size {
        return Err(PipeError::Handshake(format!(
            "RPC 헤더가 잘렸습니다: {}바이트",
            frame.len()
        )));
    }

    let id = read_u32(frame, 0);
    let payload_size = read_u32(frame, 4) as usize;
    let payload_end = header_size.checked_add(payload_size).ok_or_else(|| {
        PipeError::Handshake("RPC payload 길이 계산이 오버플로되었습니다".to_string())
    })?;
    if payload_end != frame.len() {
        return Err(PipeError::Handshake(format!(
            "RPC payload 길이 불일치: 헤더 {}, 실제 {}",
            payload_size,
            frame.len().saturating_sub(header_size)
        )));
    }
    Ok((id, &frame[header_size..payload_end]))
}

fn next_rpc_arg<'a>(payload: &'a [u8], cursor: &mut usize) -> Option<&'a [u8]> {
    let length_end = cursor.checked_add(4)?;
    if length_end > payload.len() {
        return None;
    }
    let length = read_u32(payload, *cursor) as usize;
    let value_end = length_end.checked_add(length)?;
    if value_end > payload.len() {
        return None;
    }
    *cursor = value_end;
    Some(&payload[length_end..value_end])
}

fn parse_i18n_request(payload: &[u8]) -> Result<(i32, &[u8]), PipeError> {
    let mut cursor = 0;
    let key = next_rpc_arg(payload, &mut cursor)
        .ok_or_else(|| PipeError::Handshake("REQUEST_I18N key 인자가 잘렸습니다".to_string()))?;
    if key.len() != size_of::<i32>() {
        return Err(PipeError::Handshake(format!(
            "REQUEST_I18N key 길이가 잘못되었습니다: {}바이트",
            key.len()
        )));
    }
    let default_raw = next_rpc_arg(payload, &mut cursor).ok_or_else(|| {
        PipeError::Handshake("REQUEST_I18N 기본 문자열 인자가 잘렸습니다".to_string())
    })?;
    if cursor != payload.len() {
        return Err(PipeError::Handshake(
            "REQUEST_I18N payload에 예상하지 못한 인자가 있습니다".to_string(),
        ));
    }
    let key =
        i32::from_le_bytes(key.try_into().map_err(|_| {
            PipeError::Handshake("REQUEST_I18N key를 읽을 수 없습니다".to_string())
        })?);
    Ok((key, default_raw))
}

fn send_check_files(server: &PipeServer, cwd: &Path) -> Result<(), PipeError> {
    let entries = collect_check_files(cwd);
    for units in entries {
        let Ok(size) = i32::try_from(units.len()) else {
            continue;
        };
        server
            .write_command(&size.to_le_bytes())
            .map_err(|error| PipeError::Handshake(format!("파일 목록 길이 전송 실패: {error}")))?;

        let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        server
            .write_command(&bytes)
            .map_err(|error| PipeError::Handshake(format!("파일 목록 본문 전송 실패: {error}")))?;
    }

    server
        .write_command(&(-1i32).to_le_bytes())
        .map_err(|error| PipeError::Handshake(format!("파일 목록 종료 전송 실패: {error}")))
}

fn collect_check_files(cwd: &Path) -> Vec<Vec<u16>> {
    let mut files = Vec::new();
    let mut total_units = 0usize;
    let mut visited_entries = 0usize;

    let Ok(root_entries) = fs::read_dir(cwd) else {
        return files;
    };
    for root_entry in root_entries {
        if visited_entries == MAX_CHECK_DIRECTORY_ENTRIES {
            return files;
        }
        visited_entries += 1;

        let Ok(root_entry) = root_entry else {
            continue;
        };
        let Ok(file_type) = root_entry.file_type() else {
            continue;
        };
        let relative = PathBuf::from(root_entry.file_name());
        if !append_check_file(&mut files, &mut total_units, &relative) {
            return files;
        }

        if !file_type.is_dir() {
            continue;
        }
        let Ok(children) = fs::read_dir(root_entry.path()) else {
            continue;
        };
        for child in children {
            if visited_entries == MAX_CHECK_DIRECTORY_ENTRIES {
                return files;
            }
            visited_entries += 1;

            let Ok(child) = child else {
                continue;
            };
            let relative_child = relative.join(child.file_name());
            if !append_check_file(&mut files, &mut total_units, &relative_child) {
                return files;
            }
        }
    }

    files
}

fn append_check_file(files: &mut Vec<Vec<u16>>, total_units: &mut usize, path: &Path) -> bool {
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.is_empty() || units.len() > MAX_CHECK_FILE_UNITS {
        return true;
    }
    let Some(next_total) = total_units.checked_add(units.len()) else {
        return false;
    };
    if files.len() == MAX_CHECK_FILES || next_total > MAX_CHECK_FILE_TOTAL_UNITS {
        return false;
    }
    *total_units = next_total;
    files.push(units);
    true
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/pipe_client/handshake.rs"]
mod tests;

use std::mem::{offset_of, size_of};
use std::sync::Mutex;
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError, HANDLE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND,
    ReadFile, WriteFile,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
    PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows::core::{Error as WinError, HRESULT, PCWSTR, Result as WinResult};

use lunahook_rs::protocol::{
    COMPATIBLE_SIG_BYTES, HOOK_PIPE, HOST_PIPE, HookFoundNotif, HookInsertingNotif,
    HookRemovedNotif, HostInfo, HostInfoNotif, HostNotificationType, MESSAGE_SIZE,
    TextOutputHeader, VERSION_WIRE_SIZE,
};

#[derive(Debug, thiserror::Error)]
pub enum PipeError {
    #[error("파이프 생성 실패: {0}")]
    Create(WinError),
    #[error("게임과의 연결이 끊겼습니다")]
    Disconnected,
    #[error("핸드셰이크 실패: {0}")]
    Handshake(String),
    #[error("DLL이 제한 시간 안에 파이프에 접속하지 않았습니다")]
    ConnectTimeout,
}

#[derive(Debug)]
pub enum Notification {
    Text(TextNotification),
    FoundHook(FoundHook),
    Removed(u64),
    Inserting { address: u64 },
    Info { warning: bool, message: String },
    Ignored(u32),
}

#[derive(Debug, Clone)]
pub struct TextNotification {
    pub process_id: u32,
    pub thread_addr: u64,
    pub thread_ctx: u64,
    pub thread_ctx2: u64,
    pub hook_address: u64,
    pub hook_type_flags: u64,
    pub hook_name: String,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FoundHook {
    pub hook_type_flags: u64,
    pub hook_address: u64,
    pub text: String,
}

pub(crate) struct PipeServer {
    pid: u32,
    hook_pipe: HANDLE,
    host_pipe: HANDLE,
    write_lock: Mutex<()>,
}

unsafe impl Send for PipeServer {}
unsafe impl Sync for PipeServer {}

impl Drop for PipeServer {
    fn drop(&mut self) {
        unsafe {
            let _ = CancelIoEx(self.hook_pipe, None);
            let _ = CancelIoEx(self.host_pipe, None);
            let _ = DisconnectNamedPipe(self.hook_pipe);
            let _ = DisconnectNamedPipe(self.host_pipe);
            let _ = CloseHandle(self.hook_pipe);
            let _ = CloseHandle(self.host_pipe);
        }
    }
}

fn pipe_name(prefix: &str, pid: u32) -> Vec<u16> {
    format!("{prefix}{pid}").encode_utf16().chain([0]).collect()
}

const CONNECT_TIMEOUT_MS: u32 = 15_000;

struct OverlappedOp {
    overlapped: OVERLAPPED,
}

impl OverlappedOp {
    fn new() -> Result<Self, WinError> {
        let event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }?;
        let overlapped = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        Ok(Self { overlapped })
    }

    fn wait(&self, timeout_ms: u32) -> Result<bool, ()> {
        match unsafe { WaitForSingleObject(self.overlapped.hEvent, timeout_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(()),
        }
    }

    fn cancel_and_settle(&self, pipe: HANDLE) {
        unsafe {
            let _ = CancelIoEx(pipe, Some(&self.overlapped));
            let mut transferred = 0u32;
            let _ = GetOverlappedResult(pipe, &self.overlapped, &mut transferred, true);
        }
    }
}

impl Drop for OverlappedOp {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.overlapped.hEvent);
        }
    }
}

fn start_io(result: WinResult<()>) -> Result<bool, PipeError> {
    match result {
        Ok(()) => Ok(false),
        Err(error) if error.code() == ERROR_IO_PENDING.to_hresult() => Ok(true),
        Err(_) => Err(PipeError::Disconnected),
    }
}

unsafe fn finish_io(pipe: HANDLE, op: &OverlappedOp) -> Result<u32, PipeError> {
    unsafe {
        op.wait(INFINITE).map_err(|()| PipeError::Disconnected)?;
        let mut transferred = 0u32;
        GetOverlappedResult(pipe, &op.overlapped, &mut transferred, true)
            .map_err(|_| PipeError::Disconnected)?;
        Ok(transferred)
    }
}

impl PipeServer {
    pub fn create(pid: u32) -> Result<Self, PipeError> {
        const BUFFER_SIZE: u32 = 50_000;

        let hook_pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(pipe_name(HOOK_PIPE, pid).as_ptr()),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                1,
                BUFFER_SIZE,
                BUFFER_SIZE,
                0,
                None,
            )
        };
        if hook_pipe.is_invalid() {
            return Err(PipeError::Create(last_win_error()));
        }

        let host_pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(pipe_name(HOST_PIPE, pid).as_ptr()),
                PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                1,
                BUFFER_SIZE,
                BUFFER_SIZE,
                0,
                None,
            )
        };
        if host_pipe.is_invalid() {
            let error = last_win_error();
            unsafe {
                let _ = CloseHandle(hook_pipe);
            }
            return Err(PipeError::Create(error));
        }

        let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) };
        let event = match event {
            Ok(event) => event,
            Err(error) => {
                unsafe {
                    let _ = CloseHandle(hook_pipe);
                    let _ = CloseHandle(host_pipe);
                }
                return Err(PipeError::Create(error));
            }
        };
        let set_result = unsafe { SetEvent(event) };
        unsafe {
            let _ = CloseHandle(event);
        }
        if let Err(error) = set_result {
            unsafe {
                let _ = CloseHandle(hook_pipe);
                let _ = CloseHandle(host_pipe);
            }
            return Err(PipeError::Create(error));
        }

        Ok(Self {
            pid,
            hook_pipe,
            host_pipe,
            write_lock: Mutex::new(()),
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    fn read_exact(&self, out: &mut [u8]) -> Result<(), PipeError> {
        let mut filled = 0usize;
        while filled < out.len() {
            let read_bytes = self.read_chunk(&mut out[filled..])?;
            if read_bytes == 0 {
                return Err(PipeError::Disconnected);
            }
            filled += read_bytes as usize;
        }
        Ok(())
    }

    fn read_chunk(&self, out: &mut [u8]) -> Result<u32, PipeError> {
        let mut op = OverlappedOp::new().map_err(PipeError::Create)?;
        unsafe {
            start_io(ReadFile(
                self.hook_pipe,
                Some(out),
                None,
                Some(&mut op.overlapped),
            ))?
        };
        unsafe { finish_io(self.hook_pipe, &op) }
    }

    pub fn wait_connect(&self) -> Result<(), PipeError> {
        self.wait_connect_within(Duration::from_millis(u64::from(CONNECT_TIMEOUT_MS)))
    }

    fn wait_connect_within(&self, timeout: Duration) -> Result<(), PipeError> {
        self.connect_one(self.hook_pipe, timeout)?;
        self.connect_one(self.host_pipe, timeout)
    }

    fn connect_one(&self, pipe: HANDLE, timeout: Duration) -> Result<(), PipeError> {
        let mut op = OverlappedOp::new().map_err(PipeError::Create)?;
        let started = unsafe { ConnectNamedPipe(pipe, Some(&mut op.overlapped)) };
        let pending = match started {
            Ok(()) => false,
            Err(error) if error.code() == ERROR_PIPE_CONNECTED.to_hresult() => false,
            Err(error) => start_io(Err(error))?,
        };
        if !pending {
            return Ok(());
        }
        match op.wait(timeout.as_millis().min(u32::MAX as u128) as u32) {
            Ok(true) => Ok(()),
            Ok(false) => {
                op.cancel_and_settle(pipe);
                Err(PipeError::ConnectTimeout)
            }
            Err(()) => {
                op.cancel_and_settle(pipe);
                Err(PipeError::Disconnected)
            }
        }
    }

    pub fn handshake(&self) -> Result<String, PipeError> {
        let mut buffer = vec![0u8; 2048];

        self.read_exact(&mut buffer[..VERSION_WIRE_SIZE])?;
        self.read_exact(&mut buffer[..COMPATIBLE_SIG_BYTES.len()])?;
        if buffer[..COMPATIBLE_SIG_BYTES.len()] != COMPATIBLE_SIG_BYTES {
            return Err(PipeError::Handshake(
                "lunahook 버전 시그니처가 일치하지 않습니다".to_string(),
            ));
        }
        self.read_exact(&mut buffer[..4])?;
        let cwd_units = u32::from_le_bytes(buffer[..4].try_into().expect("u32 length"));
        if cwd_units > 1024 {
            return Err(PipeError::Handshake(format!(
                "비정상적인 작업 폴더 길이: {cwd_units}"
            )));
        }
        let mut cwd_bytes = vec![0u8; cwd_units as usize * 2];
        self.read_exact(&mut cwd_bytes)?;
        let cwd_units: Vec<u16> = cwd_bytes
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        let cwd = String::from_utf16_lossy(&cwd_units);

        self.write_command(&(-1i32).to_le_bytes())
            .map_err(|error| PipeError::Handshake(error.to_string()))?;

        self.read_exact(&mut buffer[..4])?;
        let prepared = u32::from_le_bytes(buffer[..4].try_into().expect("u32 prepared"));
        if prepared != HostNotificationType::PreparedOk as u32 {
            return Err(PipeError::Handshake(format!(
                "PreparedOk 대신 {prepared}을 받았습니다"
            )));
        }

        Ok(cwd)
    }

    pub fn read_notification(&self, out: &mut [u8]) -> Option<Notification> {
        let read_bytes = match self.read_chunk(out) {
            Ok(bytes) => bytes as usize,
            Err(PipeError::Disconnected) => return None,
            Err(error) => {
                tracing::warn!("파이프 읽기 실패: {error}");
                return None;
            }
        };
        if read_bytes == 0 || read_bytes > out.len() {
            return None;
        }
        parse_notification(&out[..read_bytes])
    }

    pub fn write_command(&self, command: &[u8]) -> Result<(), PipeError> {
        let guard = self.write_lock.lock().expect("host pipe write lock");
        let mut op = OverlappedOp::new().map_err(PipeError::Create)?;
        unsafe {
            start_io(WriteFile(
                self.host_pipe,
                Some(command),
                None,
                Some(&mut op.overlapped),
            ))?;
            finish_io(self.host_pipe, &op)?;
        }
        drop(guard);
        Ok(())
    }
    pub fn shutdown(&self) {
        let detach = lunahook_rs::protocol::HostCommandType::Detach as u32;
        let _ = self.write_command(&detach.to_le_bytes());
        unsafe {
            let _ = CancelIoEx(self.hook_pipe, None);
            let _ = CancelIoEx(self.host_pipe, None);
        }
    }
}

fn last_win_error() -> WinError {
    let code = unsafe { GetLastError() };
    WinError::from(HRESULT::from_win32(code.0))
}

fn parse_notification(bytes: &[u8]) -> Option<Notification> {
    if bytes.len() < 4 {
        return None;
    }
    let kind = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let Some(kind) = HostNotificationType::try_from(kind).ok() else {
        return Some(Notification::Ignored(kind));
    };

    match kind {
        HostNotificationType::Text | HostNotificationType::TextW => {
            if bytes.len() == size_of::<HostInfoNotif>() {
                return Some(Notification::Info {
                    warning: read_u32(bytes, offset_of!(HostInfoNotif, kind))
                        != HostInfo::Console as u32,
                    message: read_fixed_utf8(
                        bytes,
                        offset_of!(HostInfoNotif, message),
                        MESSAGE_SIZE,
                    ),
                });
            }
            parse_text_output(bytes).map(Notification::Text)
        }
        HostNotificationType::FoundHook => parse_found_hook(bytes).map(Notification::FoundHook),
        HostNotificationType::RmvHook => {
            if bytes.len() < size_of::<HookRemovedNotif>() {
                return None;
            }
            let offset = offset_of!(HookRemovedNotif, address);
            Some(Notification::Removed(read_u64(bytes, offset)))
        }
        HostNotificationType::InsertingHook => {
            if bytes.len() < size_of::<HookInsertingNotif>() {
                return None;
            }
            let offset = offset_of!(HookInsertingNotif, addr);
            Some(Notification::Inserting {
                address: read_u64(bytes, offset),
            })
        }
        HostNotificationType::PreparedOk
        | HostNotificationType::EmuInfo
        | HostNotificationType::I18nResp => Some(Notification::Ignored(kind as u32)),
    }
}

fn parse_text_output(bytes: &[u8]) -> Option<TextNotification> {
    let header_len = size_of::<TextOutputHeader>();
    if bytes.len() <= header_len {
        return None;
    }
    let tp_base = offset_of!(TextOutputHeader, tp);
    let hp_base = offset_of!(TextOutputHeader, hp);

    Some(TextNotification {
        process_id: read_u32(bytes, tp_base),
        thread_addr: read_u64(
            bytes,
            tp_base + offset_of!(lunahook_rs::protocol::ThreadParam, addr),
        ),
        thread_ctx: read_u64(
            bytes,
            tp_base + offset_of!(lunahook_rs::protocol::ThreadParam, ctx),
        ),
        thread_ctx2: read_u64(
            bytes,
            tp_base + offset_of!(lunahook_rs::protocol::ThreadParam, ctx2),
        ),
        hook_address: read_u64(
            bytes,
            hp_base + offset_of!(lunahook_rs::params::RawHookParam, address),
        ),
        hook_type_flags: read_u64(
            bytes,
            hp_base + offset_of!(lunahook_rs::params::RawHookParam, hook_type),
        ),
        hook_name: read_fixed_utf8(
            bytes,
            hp_base + offset_of!(lunahook_rs::params::RawHookParam, name),
            lunahook_rs::params::RawHookParam::default().name.len(),
        ),
        payload: bytes[header_len..].to_vec(),
    })
}

fn parse_found_hook(bytes: &[u8]) -> Option<FoundHook> {
    if bytes.len() < size_of::<HookFoundNotif>() {
        return None;
    }
    let hp_base = offset_of!(HookFoundNotif, hp);
    Some(FoundHook {
        hook_address: read_u64(
            bytes,
            hp_base + offset_of!(lunahook_rs::params::RawHookParam, address),
        ),
        hook_type_flags: read_u64(
            bytes,
            hp_base + offset_of!(lunahook_rs::params::RawHookParam, hook_type),
        ),
        text: read_fixed_utf16(bytes, offset_of!(HookFoundNotif, text), MESSAGE_SIZE),
    })
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    let Some(chunk) = bytes.get(offset..offset + 4) else {
        return 0;
    };
    u32::from_le_bytes(chunk.try_into().expect("4 bytes"))
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    let Some(chunk) = bytes.get(offset..offset + 8) else {
        return 0;
    };
    u64::from_le_bytes(chunk.try_into().expect("8 bytes"))
}

unsafe fn pod_bytes<T>(value: &T) -> Vec<u8> {
    unsafe { std::slice::from_raw_parts(value as *const T as *const u8, size_of::<T>()).to_vec() }
}

pub fn build_new_hook(hp: &lunahook_rs::params::RawHookParam) -> Vec<u8> {
    unsafe {
        let mut cmd: lunahook_rs::protocol::InsertHookCmd = std::mem::zeroed();
        cmd.command = lunahook_rs::protocol::HostCommandType::NewHook as u32;
        cmd.hp = *hp;
        pod_bytes(&cmd)
    }
}

pub fn build_remove_hook(address: u64) -> Vec<u8> {
    unsafe {
        let mut cmd: lunahook_rs::protocol::RemoveHookCmd = std::mem::zeroed();
        cmd.command = lunahook_rs::protocol::HostCommandType::RemoveHook as u32;
        cmd.address = address;
        pod_bytes(&cmd)
    }
}

pub fn build_find_hook(sp: &lunahook_rs::protocol::SearchParam) -> Vec<u8> {
    unsafe {
        let mut cmd: lunahook_rs::protocol::FindHookCmd = std::mem::zeroed();
        cmd.command = lunahook_rs::protocol::HostCommandType::FindHook as u32;
        cmd.sp = *sp;
        pod_bytes(&cmd)
    }
}

pub fn build_insert_pc_hooks(which: i32) -> Vec<u8> {
    unsafe {
        let mut cmd: lunahook_rs::protocol::InsertPcHooksCmd = std::mem::zeroed();
        cmd.command = lunahook_rs::protocol::HostCommandType::InsertPcHooks as u32;
        cmd.which = which;
        pod_bytes(&cmd)
    }
}

pub fn build_text_search_param(text: &str) -> lunahook_rs::protocol::SearchParam {
    use lunahook_rs::protocol::{PATTERN_SIZE, SearchParam};
    unsafe {
        let mut sp: SearchParam = std::mem::zeroed();
        sp.search_time_ms = 30_000;
        sp.max_records = 20;
        sp.codepage = 932;
        let units: Vec<u16> = text.encode_utf16().take(PATTERN_SIZE - 1).collect();
        sp.text[..units.len()].copy_from_slice(&units);
        sp
    }
}

pub fn build_general_search_param() -> lunahook_rs::protocol::SearchParam {
    unsafe {
        let mut sp: lunahook_rs::protocol::SearchParam = std::mem::zeroed();
        sp.search_time_ms = 30_000;
        sp.max_records = 50;
        sp.codepage = 932;
        sp
    }
}

fn read_fixed_utf16(bytes: &[u8], offset: usize, units: usize) -> String {
    let end = (offset + units * 2).min(bytes.len());
    let slice = &bytes[offset.min(end)..end];
    let collected: Vec<u16> = slice
        .chunks_exact(2)
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&collected)
}

fn read_fixed_utf8(bytes: &[u8], offset: usize, len: usize) -> String {
    let end = (offset + len).min(bytes.len());
    let slice = &bytes[offset.min(end)..end];
    let stop = slice
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..stop]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lunahook_rs::params::HookType;
    use lunahook_rs::protocol::HostCommandType;
    use std::fs::OpenOptions;
    use std::time::Instant;

    #[test]
    fn wait_connect_times_out_without_client() {
        let server = PipeServer::create(0x5EED_C0DE).expect("파이프 생성");
        let started = Instant::now();
        let result = server.wait_connect_within(Duration::from_millis(300));
        assert!(
            matches!(result, Err(PipeError::ConnectTimeout)),
            "ConnectTimeout을 기대했는데 {result:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn wait_connect_accepts_clients_on_both_pipes() {
        let pid = 0x5EED_C0DF;
        let server = PipeServer::create(pid).expect("파이프 생성");

        let clients = std::thread::spawn(move || {
            for (prefix, write) in [(HOOK_PIPE, true), (HOST_PIPE, false)] {
                let name = format!("{prefix}{pid}");
                let mut options = OpenOptions::new();
                let file = loop {
                    let opened = if write {
                        options.read(false).write(true).open(&name)
                    } else {
                        options.read(true).write(false).open(&name)
                    };
                    match opened {
                        Ok(file) => break file,
                        Err(_) => std::thread::sleep(Duration::from_millis(10)),
                    }
                };
                std::mem::forget(file);
            }
        });

        server
            .wait_connect_within(Duration::from_secs(5))
            .expect("양쪽 파이프 모두 접속돼야 한다");
        clients.join().expect("클라이언트 스레드");
    }

    #[test]
    fn new_hook_round_trips_through_lunahook_parser() {
        let hp = lunahook_rs::params::RawHookParam {
            address: 0x0000_7FF6_1234_5678,
            hook_type: (HookType::USING_STRING | HookType::CODEC_UTF16).bits(),
            offset: -80,
            codepage: 932,
            ..lunahook_rs::params::RawHookParam::default()
        };
        let mut hp = hp;
        let name = b"UserH1";
        hp.name[..name.len()].copy_from_slice(name);

        let bytes = build_new_hook(&hp);
        let parsed = lunahook_rs::protocol::parse_host_command(&bytes)
            .expect("lunahook parser accepts our NEW_HOOK");
        let lunahook_rs::protocol::HostCommand::NewHook(cmd) = parsed else {
            panic!("expected NewHook command");
        };
        assert_eq!(cmd.command, HostCommandType::NewHook as u32);
        assert_eq!(cmd.hp.address, hp.address);
        assert_eq!(cmd.hp.hook_type, hp.hook_type);
        assert_eq!(cmd.hp.offset, hp.offset);
        assert_eq!(cmd.hp.codepage, hp.codepage);
        assert_eq!(&cmd.hp.name[..6], b"UserH1");
    }

    #[test]
    fn remove_hook_and_pc_hooks_round_trip() {
        let bytes = build_remove_hook(0x1234);
        match lunahook_rs::protocol::parse_host_command(&bytes).expect("remove parses") {
            lunahook_rs::protocol::HostCommand::RemoveHook(cmd) => {
                assert_eq!(cmd.address, 0x1234);
            }
            _ => panic!("expected RemoveHook"),
        }

        let bytes = build_insert_pc_hooks(0);
        match lunahook_rs::protocol::parse_host_command(&bytes).expect("pc hooks parse") {
            lunahook_rs::protocol::HostCommand::InsertPcHooks(cmd) => {
                assert_eq!(cmd.which, 0);
            }
            _ => panic!("expected InsertPcHooks"),
        }
    }

    #[test]
    fn find_hook_text_search_carries_user_text() {
        let sp = build_text_search_param("テスト");
        let bytes = build_find_hook(&sp);
        match lunahook_rs::protocol::parse_host_command(&bytes).expect("find parses") {
            lunahook_rs::protocol::HostCommand::FindHook(cmd) => {
                let units: Vec<u16> = cmd
                    .sp
                    .text
                    .iter()
                    .take_while(|unit| **unit != 0)
                    .copied()
                    .collect();
                assert_eq!(String::from_utf16_lossy(&units), "テスト");
                assert_eq!(cmd.sp.search_time_ms, 30_000);
            }
            _ => panic!("expected FindHook"),
        }
    }

    #[test]
    fn host_info_notification_is_distinguished_by_length() {
        let info_size = size_of::<HostInfoNotif>();
        assert!(size_of::<TextOutputHeader>() > info_size);

        let mut buffer = vec![0u8; info_size];
        buffer[0] = HostNotificationType::Text as u32 as u8;
        buffer[offset_of!(HostInfoNotif, kind)] =
            lunahook_rs::protocol::HostInfo::Warning as u32 as u8;
        let message = b"cannot install";
        buffer[offset_of!(HostInfoNotif, message)
            ..offset_of!(HostInfoNotif, message) + message.len()]
            .copy_from_slice(message);

        match parse_notification(&buffer).expect("parses") {
            Notification::Info { warning, message } => {
                assert!(warning);
                assert_eq!(message, "cannot install");
            }
            other => panic!("expected Info, got {other:?}"),
        }
    }
}

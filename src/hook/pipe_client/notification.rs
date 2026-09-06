use std::mem::offset_of;

use lunahook_rs::protocol::{HostInfo, RpcHeader, TextOutputHeader, rpc_id};

#[derive(Debug)]
pub enum Notification {
    Text(TextNotification),
    EngineDetected(String),
    FoundHook(Box<FoundHook>),
    Removed(u64),
    Inserting { address: u64, hook_code: String },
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
    pub detected_codepage: u32,
    pub hook_name: String,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FoundHook {
    pub hook_type_flags: u64,
    pub hook_address: u64,
    pub hook_param: lunahook_rs::params::RawHookParam,
    pub text: String,
}

pub(super) fn parse_notification(bytes: &[u8]) -> Option<Notification> {
    let (id, args) = parse_rpc_args(bytes)?;
    match id {
        rpc_id::OUTPUT_TEXT => args
            .first()
            .and_then(|blob| parse_text_output(blob))
            .map(Notification::Text),
        rpc_id::NOTIFY_TEXT => {
            let kind = args
                .first()
                .and_then(|arg| (arg.len() >= 4).then(|| read_u32(arg, 0)))?;
            let message = args
                .get(2)
                .map(|arg| String::from_utf8_lossy(arg).into_owned())?;
            Some(Notification::Info {
                warning: kind != HostInfo::Console as u32,
                message,
            })
        }
        rpc_id::NOTIFY_TEXT_W => {
            let kind = args
                .first()
                .and_then(|arg| (arg.len() >= 4).then(|| read_u32(arg, 0)))?;
            let message = args
                .get(1)
                .map(|arg| read_fixed_utf16(arg, 0, arg.len() / 2))?;
            Some(Notification::Info {
                warning: kind != HostInfo::Console as u32,
                message,
            })
        }
        rpc_id::NOTIFY_HOOK_FOUND => {
            parse_found_hook_args(&args).map(|found| Notification::FoundHook(Box::new(found)))
        }
        rpc_id::NOTIFY_HOOK_REMOVED => args
            .first()
            .and_then(|arg| (arg.len() >= 8).then(|| Notification::Removed(read_u64(arg, 0)))),
        rpc_id::NOTIFY_HOOK_INSERTING => {
            let address = args
                .first()
                .and_then(|arg| (arg.len() >= 8).then(|| read_u64(arg, 0)))?;
            let code_bytes = args.get(1)?;
            Some(Notification::Inserting {
                address,
                hook_code: read_fixed_utf16(code_bytes, 0, code_bytes.len() / 2),
            })
        }
        rpc_id::NOTIFY_ENGINE_DETECTED => args
            .first()
            .map(|name| Notification::EngineDetected(String::from_utf8_lossy(name).into_owned())),
        _ => Some(Notification::Ignored(id)),
    }
}

fn parse_rpc_args(bytes: &[u8]) -> Option<(u32, Vec<&[u8]>)> {
    if bytes.len() < size_of::<RpcHeader>() {
        return None;
    }
    let id = read_u32(bytes, 0);
    let payload_len = read_u32(bytes, 4) as usize;
    let payload_end = size_of::<RpcHeader>().checked_add(payload_len)?;
    if payload_end > bytes.len() {
        return None;
    }
    let payload = &bytes[size_of::<RpcHeader>()..payload_end];
    let mut args = Vec::new();
    let mut cursor = 0;
    while cursor < payload.len() {
        let end_len = cursor.checked_add(4)?;
        if end_len > payload.len() {
            return None;
        }
        let len = read_u32(payload, cursor) as usize;
        cursor = end_len;
        let end = cursor.checked_add(len)?;
        if end > payload.len() {
            return None;
        }
        args.push(&payload[cursor..end]);
        cursor = end;
    }
    Some((id, args))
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
        hook_type_flags: read_u64(bytes, offset_of!(TextOutputHeader, kind)),
        detected_codepage: read_u32(
            bytes,
            hp_base + offset_of!(lunahook_rs::params::RawHookParam, detected_codepage),
        ),
        hook_name: read_fixed_utf8(
            bytes,
            hp_base + offset_of!(lunahook_rs::params::RawHookParam, name),
            lunahook_rs::params::RawHookParam::default().name.len(),
        ),
        payload: bytes[header_len..].to_vec(),
    })
}

fn parse_found_hook_args(args: &[&[u8]]) -> Option<FoundHook> {
    let hp = args.first()?;
    let text = args.get(1)?;
    if hp.len() < size_of::<lunahook_rs::params::RawHookParam>() {
        return None;
    }
    type Raw = lunahook_rs::params::RawHookParam;
    let hook_param = Raw {
        address: read_u64(hp, offset_of!(Raw, address)),
        offset: read_i32(hp, offset_of!(Raw, offset)),
        index: read_i32(hp, offset_of!(Raw, index)),
        split: read_i32(hp, offset_of!(Raw, split)),
        split_index: read_i32(hp, offset_of!(Raw, split_index)),
        module: read_u16_array(hp, offset_of!(Raw, module)),
        function: read_u8_array(hp, offset_of!(Raw, function)),
        hook_type: read_u64(hp, offset_of!(Raw, hook_type)),
        codepage: read_u32(hp, offset_of!(Raw, codepage)),
        length_offset: read_i16(hp, offset_of!(Raw, length_offset)),
        padding: read_u64(hp, offset_of!(Raw, padding)),
        user_value: read_u64(hp, offset_of!(Raw, user_value)),
        line_separator: read_u64(hp, offset_of!(Raw, line_separator)),
        name: read_u8_array(hp, offset_of!(Raw, name)),
        hookcode: read_u16_array(hp, offset_of!(Raw, hookcode)),
        detected_codepage: read_u32(hp, offset_of!(Raw, detected_codepage)),
        emu_addr: read_u32(hp, offset_of!(Raw, emu_addr)),
        ..Default::default()
    };
    Some(FoundHook {
        hook_address: hook_param.address,
        hook_type_flags: hook_param.hook_type,
        hook_param,
        text: read_fixed_utf16(text, 0, text.len() / 2),
    })
}

pub(super) fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    let Some(chunk) = bytes.get(offset..offset + 4) else {
        return 0;
    };
    u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
}

fn read_i16(bytes: &[u8], offset: usize) -> i16 {
    let Some(chunk) = bytes.get(offset..offset + 2) else {
        return 0;
    };
    i16::from_le_bytes([chunk[0], chunk[1]])
}

fn read_i32(bytes: &[u8], offset: usize) -> i32 {
    let Some(chunk) = bytes.get(offset..offset + 4) else {
        return 0;
    };
    i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
}

fn read_u8_array<const N: usize>(bytes: &[u8], offset: usize) -> [u8; N] {
    let mut out = [0; N];
    if let Some(slice) = bytes.get(offset..offset + N) {
        out.copy_from_slice(slice);
    }
    out
}

fn read_u16_array<const N: usize>(bytes: &[u8], offset: usize) -> [u16; N] {
    let mut out = [0; N];
    let Some(slice) = bytes.get(offset..offset + N * 2) else {
        return out;
    };
    for (unit, chunk) in out.iter_mut().zip(slice.as_chunks::<2>().0) {
        *unit = u16::from_le_bytes(*chunk);
    }
    out
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    let Some(chunk) = bytes.get(offset..offset + 8) else {
        return 0;
    };
    u64::from_le_bytes([
        chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
    ])
}

fn read_fixed_utf16(bytes: &[u8], offset: usize, units: usize) -> String {
    let end = (offset + units * 2).min(bytes.len());
    let slice = &bytes[offset.min(end)..end];
    let collected: Vec<u16> = slice
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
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
#[path = "../../../tests/unit/hook/pipe_client/notification.rs"]
mod tests;

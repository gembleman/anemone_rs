use std::collections::HashMap;

use lunahook_rs::params::HookType;

use super::merger::HookSource;

#[derive(Debug, Default)]
pub struct LeadBytes {
    pending: HashMap<HookSource, u8>,
}

impl LeadBytes {
    pub fn decode(
        &mut self,
        source: HookSource,
        flags: u64,
        detected_codepage: u16,
        payload: &[u8],
    ) -> String {
        let [byte] = payload else {
            return decode_payload(flags, detected_codepage, payload);
        };
        if !is_ansi_codec(flags) {
            return decode_payload(flags, detected_codepage, payload);
        }
        if let Some(lead) = self.pending.remove(&source) {
            return decode_payload(flags, detected_codepage, &[lead, *byte]);
        }
        if is_dbcs_lead_byte(ansi_codepage(detected_codepage), *byte) {
            self.pending.insert(source, *byte);
            return String::new();
        }
        decode_payload(flags, detected_codepage, payload)
    }
}

fn is_ansi_codec(flags: u64) -> bool {
    !HookType::from_bits_truncate(flags).intersects(
        HookType::CODEC_UTF8
            .union(HookType::CODEC_UTF16)
            .union(HookType::CODEC_UTF32),
    )
}

fn is_dbcs_lead_byte(codepage: u32, byte: u8) -> bool {
    unsafe { windows_sys::Win32::Globalization::IsDBCSLeadByteEx(codepage, byte) != 0 }
}

fn ansi_codepage(detected_codepage: u16) -> u32 {
    if detected_codepage != 0 {
        u32::from(detected_codepage)
    } else {
        932
    }
}

pub fn decode_payload(flags: u64, detected_codepage: u16, payload: &[u8]) -> String {
    let flags = HookType::from_bits_truncate(flags);

    if flags.contains(HookType::CODEC_UTF16) {
        let units: Vec<u16> = payload
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .take_while(|unit| *unit != 0)
            .collect();
        return normalize(&String::from_utf16_lossy(&units));
    }
    if flags.contains(HookType::CODEC_UTF8) {
        let end = payload
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(payload.len());
        return normalize(&String::from_utf8_lossy(&payload[..end]));
    }
    if flags.contains(HookType::CODEC_UTF32) {
        let chars: Vec<char> = payload
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .take_while(|value| *value != 0)
            .filter_map(char::from_u32)
            .collect();
        return normalize(&chars.iter().collect::<String>());
    }

    normalize(&decode_ansi(payload, ansi_codepage(detected_codepage)))
}

fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\r' | '\u{b}' | '\u{c}' => {}
            '\n' => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn decode_ansi(bytes: &[u8], codepage: u32) -> String {
    use windows_sys::Win32::Globalization::{MB_ERR_INVALID_CHARS, MultiByteToWideChar};

    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    let bytes = &bytes[..end];
    if bytes.is_empty() {
        return String::new();
    }
    unsafe {
        let len = MultiByteToWideChar(
            codepage,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            bytes.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if len > 0 {
            let mut wide = vec![0u16; len as usize];
            let written = MultiByteToWideChar(
                codepage,
                MB_ERR_INVALID_CHARS,
                bytes.as_ptr(),
                bytes.len() as i32,
                wide.as_mut_ptr(),
                wide.len() as i32,
            );
            if written > 0 {
                return String::from_utf16_lossy(&wide[..written as usize]);
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/text_bridge/decode.rs"]
mod tests;

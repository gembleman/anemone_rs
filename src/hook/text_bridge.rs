use std::collections::HashMap;
use std::time::{Duration, Instant};

use lunahook_rs::params::HookType;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookText {
    pub source: (u64, u64),
    pub text: String,
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("문자열 후크가 아닌 payload입니다")]
    NotString,
}

pub fn decode_payload(
    flags: u64,
    detected_codepage: u16,
    payload: &[u8],
) -> Result<String, DecodeError> {
    let flags = HookType::from_bits_truncate(flags);
    if !flags.contains(HookType::USING_STRING) {
        return Err(DecodeError::NotString);
    }

    if flags.contains(HookType::CODEC_UTF16) {
        let units: Vec<u16> = payload
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .take_while(|unit| *unit != 0)
            .collect();
        return Ok(normalize(&String::from_utf16_lossy(&units)));
    }
    if flags.contains(HookType::CODEC_UTF8) {
        let end = payload
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(payload.len());
        return Ok(normalize(&String::from_utf8_lossy(&payload[..end])));
    }
    if flags.contains(HookType::CODEC_UTF32) {
        let chars: Vec<char> = payload
            .chunks_exact(4)
            .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
            .take_while(|value| *value != 0)
            .filter_map(char::from_u32)
            .collect();
        return Ok(normalize(&chars.iter().collect::<String>()));
    }

    let codepage = if detected_codepage != 0 {
        detected_codepage
    } else {
        932
    };
    Ok(normalize(&decode_ansi(payload, u32::from(codepage))))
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
    out.trim().to_string()
}

fn decode_ansi(bytes: &[u8], codepage: u32) -> String {
    use windows::Win32::Globalization::{MB_ERR_INVALID_CHARS, MultiByteToWideChar};

    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    let bytes = &bytes[..end];
    if bytes.is_empty() {
        return String::new();
    }
    unsafe {
        let len = MultiByteToWideChar(codepage, MB_ERR_INVALID_CHARS, bytes, None);
        if len > 0 {
            let mut wide = vec![0u16; len as usize];
            let written =
                MultiByteToWideChar(codepage, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide));
            if written > 0 {
                return String::from_utf16_lossy(&wide[..written as usize]);
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Debug, Default)]
pub struct TextMerger {
    window_ms: u64,
    pending: HashMap<(u64, u64), PendingText>,
}

#[derive(Debug)]
struct PendingText {
    text: String,
    first_seen: Instant,
}

impl TextMerger {
    pub fn new(window_ms: u64) -> Self {
        Self {
            window_ms,
            pending: HashMap::new(),
        }
    }

    pub fn submit(&mut self, event: HookText) -> Vec<HookText> {
        self.flush_expired();
        let now = Instant::now();
        let entry = self
            .pending
            .entry(event.source)
            .or_insert_with(|| PendingText {
                text: event.text.clone(),
                first_seen: now,
            });
        entry.text = event.text;
        Vec::new()
    }

    pub fn flush_expired(&mut self) -> Vec<HookText> {
        let now = Instant::now();
        let window = Duration::from_millis(self.window_ms);
        let expired: Vec<(u64, u64)> = self
            .pending
            .iter()
            .filter(|(_, pending)| now.duration_since(pending.first_seen) >= window)
            .map(|(source, _)| *source)
            .collect();
        expired
            .into_iter()
            .filter_map(|source| {
                self.pending.remove(&source).map(|pending| HookText {
                    source,
                    text: pending.text,
                })
            })
            .collect()
    }

    pub fn drain_all(&mut self) -> Vec<HookText> {
        self.pending
            .drain()
            .map(|(source, pending)| HookText {
                source,
                text: pending.text,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf16_with_nul_terminator() {
        let flags = (HookType::USING_STRING | HookType::CODEC_UTF16).bits();
        let text: Vec<u8> = "こんにちは"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .chain([0, 0])
            .collect();
        let decoded = decode_payload(flags, 0, &text).expect("utf16");
        assert_eq!(decoded, "こんにちは");
    }

    #[test]
    fn decodes_utf8_and_strips_control_chars() {
        let flags = (HookType::USING_STRING | HookType::CODEC_UTF8).bits();
        let decoded = decode_payload(flags, 0, b"\x93\x00garbage").expect("utf8");
        assert_eq!(decoded, "\u{fffd}");
    }

    #[test]
    fn rejects_char_hooks() {
        assert!(matches!(
            decode_payload(HookType::USING_CHAR.bits(), 0, &[0x41]),
            Err(DecodeError::NotString)
        ));
    }

    #[test]
    fn merger_collapses_same_source_within_window() {
        let mut merger = TextMerger::new(10);
        assert!(
            merger
                .submit(HookText {
                    source: (1, 2),
                    text: "a".into()
                })
                .is_empty()
        );
        assert!(
            merger
                .submit(HookText {
                    source: (1, 2),
                    text: "ab".into()
                })
                .is_empty()
        );
        std::thread::sleep(std::time::Duration::from_millis(15));
        let flushed = merger.flush_expired();
        assert_eq!(flushed.len(), 1);
        assert_eq!(flushed[0].text, "ab");
        assert!(merger.drain_all().is_empty());
    }

    #[test]
    fn merger_keeps_distinct_sources_apart() {
        let mut merger = TextMerger::new(5);
        merger.submit(HookText {
            source: (1, 2),
            text: "a".into(),
        });
        merger.submit(HookText {
            source: (3, 4),
            text: "b".into(),
        });
        std::thread::sleep(std::time::Duration::from_millis(8));
        let mut texts: Vec<String> = merger
            .flush_expired()
            .into_iter()
            .map(|event| event.text)
            .collect();
        texts.sort();
        assert_eq!(texts, ["a".to_string(), "b".to_string()]);
    }
}

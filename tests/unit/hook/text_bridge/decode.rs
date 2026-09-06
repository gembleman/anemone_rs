use super::*;

#[test]
fn decodes_utf16_with_nul_terminator() {
    let flags = (HookType::USING_STRING | HookType::CODEC_UTF16).bits();
    let text: Vec<u8> = "こんにちは"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .chain([0, 0])
        .collect();
    let decoded = decode_payload(flags, 0, &text);
    assert_eq!(decoded, "こんにちは");
}

#[test]
fn decodes_utf8_and_strips_control_chars() {
    let flags = (HookType::USING_STRING | HookType::CODEC_UTF8).bits();
    let decoded = decode_payload(flags, 0, b"\x93\x00garbage");
    assert_eq!(decoded, "\u{fffd}");
}

#[test]
fn decodes_single_char_hooks_without_the_string_flag() {
    let decoded = decode_payload(HookType::CODEC_UTF16.bits(), 0, &0x3042u16.to_le_bytes());
    assert_eq!(decoded, "あ");

    let decoded = decode_payload(HookType::USING_CHAR.bits(), 0, &[0x41]);
    assert_eq!(decoded, "A");
}

#[test]
fn decode_preserves_whitespace_payloads() {
    let flags = (HookType::USING_STRING | HookType::CODEC_UTF8).bits();
    let decoded = decode_payload(flags, 0, b" \0");
    assert_eq!(decoded, " ");
}

#[test]
fn decodes_utf32_with_nul_terminator() {
    let flags = (HookType::USING_STRING | HookType::CODEC_UTF32).bits();
    let mut bytes: Vec<u8> = "こんにちは"
        .chars()
        .flat_map(|ch| (ch as u32).to_le_bytes())
        .collect();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let decoded = decode_payload(flags, 0, &bytes);
    assert_eq!(decoded, "こんにちは");
}

#[test]
fn decodes_shift_jis_ansi_payload_by_default() {
    let flags = HookType::USING_STRING.bits();
    let decoded = decode_payload(flags, 0, &[0x82, 0xA0, 0x00]);
    assert_eq!(decoded, "あ");
}

#[test]
fn detected_codepage_overrides_the_default_ansi_codepage() {
    let flags = HookType::USING_STRING.bits();
    let decoded = decode_payload(flags, 1252, &[0xE9, 0x00]);
    assert_eq!(decoded, "é");
}

fn source(address: u64) -> HookSource {
    HookSource {
        address,
        context: 1,
        subcontext: 0,
    }
}

#[test]
fn a_split_double_byte_character_is_paired_before_decoding() {
    let mut lead = LeadBytes::default();
    let flags = HookType::USING_CHAR.bits();

    assert_eq!(lead.decode(source(1), flags, 0, &[0x82]), "");
    assert_eq!(lead.decode(source(1), flags, 0, &[0xa0]), "あ");
}

#[test]
fn pending_lead_bytes_do_not_cross_sources() {
    let mut lead = LeadBytes::default();
    let flags = HookType::USING_CHAR.bits();

    assert_eq!(lead.decode(source(1), flags, 0, &[0x82]), "");
    assert_eq!(lead.decode(source(2), flags, 0, &[0x82]), "");
    assert_eq!(lead.decode(source(1), flags, 0, &[0xa0]), "あ");
    assert_eq!(lead.decode(source(2), flags, 0, &[0xa2]), "い");
}

#[test]
fn a_single_ascii_byte_is_decoded_as_is() {
    let mut lead = LeadBytes::default();
    assert_eq!(
        lead.decode(source(1), HookType::USING_CHAR.bits(), 0, &[0x41]),
        "A"
    );
}

#[test]
fn wide_codec_payloads_skip_the_pairing() {
    let mut lead = LeadBytes::default();
    let flags = HookType::CODEC_UTF8.bits();
    assert_eq!(lead.decode(source(1), flags, 0, &[0x82]), "\u{fffd}");
}

#[test]
fn normalize_collapses_consecutive_newlines_and_strips_control_chars() {
    let flags = (HookType::USING_STRING | HookType::CODEC_UTF8).bits();
    let decoded = decode_payload(flags, 0, b"a\r\n\nb\x0b\x0cc\0");
    assert_eq!(decoded, "a\nbc");
}

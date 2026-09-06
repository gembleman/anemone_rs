pub(crate) fn is_kirikiri_engine(engine_name: &str) -> bool {
    matches!(
        engine_name.to_ascii_lowercase().as_str(),
        "kirikiri" | "kirikiri1" | "kirikiri2" | "kirikiriz" | "krkrz64" | "krkr2wcs"
    )
}

pub(crate) fn postprocess_hook_text(engine_name: &str, text: &mut String) {
    if is_kirikiri_engine(engine_name) {
        collapse_duplicate_speaker_prefix(text);
        break_after_speaker_prefix(text);
    }
}

fn speaker_prefix_end(text: &str) -> Option<usize> {
    let name_len = text.strip_prefix('【')?.find('】')?;
    if name_len == 0 {
        return None;
    }
    Some('【'.len_utf8() + name_len + '】'.len_utf8())
}

fn collapse_duplicate_speaker_prefix(text: &mut String) {
    let Some(prefix_end) = speaker_prefix_end(text) else {
        return;
    };

    let prefix = &text[..prefix_end];
    let mut remainder = &text[prefix_end..];
    while let Some(next) = remainder.strip_prefix(prefix) {
        remainder = next;
    }
    let remove_len = text.len() - (prefix.len() + remainder.len());
    if remove_len > 0 {
        text.drain(..remove_len);
    }
}

fn break_after_speaker_prefix(text: &mut String) {
    let Some(prefix_end) = speaker_prefix_end(text) else {
        return;
    };
    let remainder = &text[prefix_end..];
    let body_start = prefix_end + (remainder.len() - remainder.trim_start().len());
    if body_start == text.len() {
        return;
    }
    text.replace_range(prefix_end..body_start, "\n");
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/text_bridge/kirikiri.rs"]
mod tests;

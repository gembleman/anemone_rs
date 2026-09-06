use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Controls::{EM_SCROLLCARET, EM_SETSEL};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetDlgItem, GetWindowTextLengthW, GetWindowTextW, LB_ADDSTRING, LB_DELETESTRING, LB_GETCURSEL,
    LB_INSERTSTRING, LB_SETCURSEL, SendMessageW, SetWindowTextW,
};

use crate::hook::pipe_client::FoundHook;
use crate::hook::text_bridge::{HookSource, HookText};

#[derive(Debug)]
pub(super) struct StreamView {
    pub(super) source: HookSource,
    pub(super) hook_name: String,
    pub(super) history: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StreamLabel {
    Added,
    Changed,
    Unchanged,
}

#[derive(Debug, Default)]
pub(super) struct SavedView {
    pub(super) streams: Vec<StreamView>,
    pub(super) candidates: Vec<FoundHook>,
    pub(super) installed_candidate: Option<u64>,
    pub(super) installed_manual: Option<u64>,
    pub(super) manual_code: String,
    pub(super) search_text: String,
    pub(super) candidate_selection: Option<usize>,
}

fn display_hook_name(name: &str) -> &str {
    if name.is_empty() { "Unnamed" } else { name }
}

pub(super) fn stream_label(stream: &StreamView) -> String {
    format!(
        "{} [{:X}:{:X}:{:X}]",
        display_hook_name(&stream.hook_name),
        stream.source.address,
        stream.source.context,
        stream.source.subcontext
    )
}

pub(super) fn candidate_label(found: &FoundHook) -> String {
    format!(
        "[{:X}] flags={:X}  {}",
        found.hook_address,
        found.hook_type_flags,
        one_line_preview(&found.text, 64)
    )
}

pub(super) fn update_stream(streams: &mut Vec<StreamView>, text: HookText) -> (usize, StreamLabel) {
    let (index, added) = if let Some(index) = streams
        .iter()
        .position(|stream| stream.source == text.source)
    {
        (index, false)
    } else {
        streams.push(StreamView {
            source: text.source,
            hook_name: text.hook_name.clone(),
            history: String::new(),
        });
        (streams.len() - 1, true)
    };

    let stream = &mut streams[index];
    let renamed = !added && stream.hook_name != text.hook_name;
    stream.hook_name = text.hook_name;
    if !stream.history.is_empty() {
        stream.history.push_str("\r\n");
    }
    stream.history.push_str(&text.text.replace('\n', "\r\n"));
    trim_history(&mut stream.history, 16_000);

    let label = match (added, renamed) {
        (true, _) => StreamLabel::Added,
        (false, true) => StreamLabel::Changed,
        (false, false) => StreamLabel::Unchanged,
    };
    (index, label)
}

pub(super) fn add_list_string(list: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = SendMessageW(list, LB_ADDSTRING, 0, wide.as_ptr() as isize);
    }
}

pub(super) fn replace_list_string(list: HWND, index: usize, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let selected = SendMessageW(list, LB_GETCURSEL, 0, 0);
        let _ = SendMessageW(list, LB_DELETESTRING, index, 0);
        let _ = SendMessageW(list, LB_INSERTSTRING, index, wide.as_ptr() as isize);
        if selected >= 0 {
            let _ = SendMessageW(list, LB_SETCURSEL, selected as usize, 0);
        }
    }
}

pub(super) fn list_selection(list: HWND) -> Option<usize> {
    let selection = unsafe { SendMessageW(list, LB_GETCURSEL, 0, 0) };
    (selection >= 0).then_some(selection as usize)
}

pub(super) fn read_control_text(dialog: HWND, id: u16) -> String {
    unsafe {
        let control = GetDlgItem(dialog, id as i32);
        if control.is_null() {
            return String::new();
        }
        let len = GetWindowTextLengthW(control) as usize;
        let mut buffer = vec![0u16; len + 1];
        let written = GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..written.max(0) as usize])
    }
}

pub(super) fn set_control_text(dialog: HWND, id: u16, text: &str) {
    unsafe {
        let control = GetDlgItem(dialog, id as i32);
        if !control.is_null() {
            let wide = crate::win32::to_wide(text);
            let _ = SetWindowTextW(control, wide.as_ptr());
        }
    }
}

pub(super) fn set_log_text(control: HWND, text: &str) {
    let wide = crate::win32::to_wide(text);
    unsafe {
        let _ = SetWindowTextW(control, wide.as_ptr());
        let end = wide.len().saturating_sub(1);
        let _ = SendMessageW(control, EM_SETSEL, end, end as isize);
        let _ = SendMessageW(control, EM_SCROLLCARET, 0, 0);
    }
}

fn one_line_preview(text: &str, max_chars: usize) -> String {
    let mut preview: String = text
        .chars()
        .map(|ch| if ch == '\r' || ch == '\n' { ' ' } else { ch })
        .take(max_chars + 1)
        .collect();
    if preview.chars().count() > max_chars {
        preview = preview.chars().take(max_chars).collect();
        preview.push('…');
    }
    preview
}

fn trim_history(history: &mut String, max_chars: usize) {
    let count = history.chars().count();
    if count > max_chars {
        *history = history.chars().skip(count - max_chars).collect();
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/hook_find/view.rs"]
mod tests;

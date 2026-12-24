use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::format::{CharFormat2W, make_char_format};
use super::{BACKLOG_VIEW_DIRTY, BacklogDialog, drain_pending_entries};
use crate::app::backlog::{TextKind, view_length};
use crate::win32::to_wide;

const EM_SETCHARFORMAT: u32 = 0x0444;
const SCF_SELECTION: usize = 0x0001;
const EM_SETREDRAW: u32 = 0x000B;
const EM_GETSCROLLPOS: u32 = 0x04DD;
const EM_SETSCROLLPOS: u32 = 0x04DE;
const EM_GETTEXTLENGTHEX: u32 = 0x045F;
const GTL_PRECISE: u32 = 2;
const GTL_NUMCHARS: u32 = 8;
const CP_UNICODE: u32 = 1200;

#[repr(C)]
struct TextLengthQuery {
    flags: u32,
    codepage: u32,
}

pub(super) fn richedit_length(richedit: HWND) -> usize {
    let query = TextLengthQuery {
        flags: GTL_PRECISE | GTL_NUMCHARS,
        codepage: CP_UNICODE,
    };
    let length = unsafe {
        SendMessageW(
            richedit,
            EM_GETTEXTLENGTHEX,
            (&query as *const TextLengthQuery) as usize,
            0,
        )
    };
    length.max(0) as usize
}

pub(super) fn insert_at_end(richedit: HWND, text: &str) -> (usize, usize) {
    let start = richedit_length(richedit);
    let wide = to_wide(text);
    unsafe {
        let _ = SendMessageW(richedit, EM_SETSEL, start, start as isize);
        let _ = SendMessageW(richedit, EM_REPLACESEL, 0, wide.as_ptr() as isize);
    }
    (start, start + view_length(text))
}

#[derive(Clone, Copy)]
struct RichEditView {
    selection_start: usize,
    selection_end: usize,
    scroll_position: POINT,
    follows_tail: bool,
}

pub(super) fn view_follows_tail(
    at_bottom: bool,
    selection_start: usize,
    selection_end: usize,
    text_len: usize,
) -> bool {
    at_bottom && selection_start == text_len && selection_end == text_len
}

pub(super) fn selection_after_prefix_removal(
    start: usize,
    end: usize,
    removed: usize,
    text_len: usize,
) -> (usize, usize) {
    (
        start.saturating_sub(removed).min(text_len),
        end.saturating_sub(removed).min(text_len),
    )
}

impl BacklogDialog {
    pub(super) fn append_styled_texts_to_richedit<'a>(
        &self,
        segments: impl IntoIterator<Item = crate::app::backlog::StyledText<'a>>,
    ) -> usize {
        unsafe {
            let old_len = richedit_length(self.richedit);
            let view = self.capture_richedit_view(old_len);
            let _ = SendMessageW(self.richedit, EM_SETREDRAW, 0, 0);

            const COLOR_NAME: u32 = 0x00A00000;
            const COLOR_ORIGINAL: u32 = 0x00000000;
            const COLOR_TRANSLATE: u32 = 0x00008000;

            let mut chars = 0;
            for segment in segments {
                let (color, bold) = match segment.kind {
                    TextKind::Name => (COLOR_NAME, true),
                    TextKind::Original => (COLOR_ORIGINAL, false),
                    TextKind::Translation => (COLOR_TRANSLATE, false),
                };
                chars += self.append_styled_text(&segment.text, color, bold);
            }

            let new_len = richedit_length(self.richedit);
            self.restore_richedit_view(view, new_len);
            let _ = SendMessageW(self.richedit, EM_SETREDRAW, 1, 0);
            let _ = InvalidateRect(self.richedit, std::ptr::null(), 1);
            chars
        }
    }

    pub(super) fn remove_prefix_from_richedit(&self, chars: usize) {
        if chars == 0 {
            return;
        }
        unsafe {
            let old_len = richedit_length(self.richedit);
            let view = self.capture_richedit_view(old_len);
            let old_first_line = SendMessageW(self.richedit, EM_GETFIRSTVISIBLELINE, 0, 0);
            let removed_lines = SendMessageW(self.richedit, EM_LINEFROMCHAR, chars, 0);
            let _ = SendMessageW(self.richedit, EM_SETREDRAW, 0, 0);
            let _ = SendMessageW(self.richedit, EM_SETSEL, 0, chars as isize);
            let empty = [0u16];
            let _ = SendMessageW(self.richedit, EM_REPLACESEL, 0, empty.as_ptr() as isize);
            let new_len = richedit_length(self.richedit);
            if view.follows_tail {
                let _ = SendMessageW(self.richedit, EM_SETSEL, new_len, new_len as isize);
                let _ = SendMessageW(self.richedit, EM_SCROLLCARET, 0, 0);
            } else {
                let (start, end) = selection_after_prefix_removal(
                    view.selection_start,
                    view.selection_end,
                    chars,
                    new_len,
                );
                let _ = SendMessageW(self.richedit, EM_SETSEL, start, end as isize);
                let desired_first_line = old_first_line.saturating_sub(removed_lines);
                let current_first_line = SendMessageW(self.richedit, EM_GETFIRSTVISIBLELINE, 0, 0);
                let _ = SendMessageW(
                    self.richedit,
                    EM_LINESCROLL,
                    0,
                    desired_first_line.saturating_sub(current_first_line),
                );
            }
            let _ = SendMessageW(self.richedit, EM_SETREDRAW, 1, 0);
            let _ = InvalidateRect(self.richedit, std::ptr::null(), 1);
        }
    }

    unsafe fn capture_richedit_view(&self, text_len: usize) -> RichEditView {
        unsafe {
            let mut selection_start = 0u32;
            let mut selection_end = 0u32;
            let _ = SendMessageW(
                self.richedit,
                EM_GETSEL,
                (&mut selection_start as *mut u32) as usize,
                (&mut selection_end as *mut u32) as isize,
            );
            let mut scroll_position = POINT::default();
            let _ = SendMessageW(
                self.richedit,
                EM_GETSCROLLPOS,
                0,
                (&mut scroll_position as *mut POINT) as isize,
            );
            let mut scroll = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                ..Default::default()
            };
            let scroll_known = GetScrollInfo(self.richedit, SB_VERT, &mut scroll) != 0;
            let last_scroll_position = scroll
                .nMax
                .saturating_sub(scroll.nPage.saturating_sub(1) as i32);
            let at_bottom = !scroll_known || scroll.nPos >= last_scroll_position;
            let selection_start = selection_start as usize;
            let selection_end = selection_end as usize;
            RichEditView {
                selection_start,
                selection_end,
                scroll_position,
                follows_tail: view_follows_tail(
                    at_bottom,
                    selection_start,
                    selection_end,
                    text_len,
                ),
            }
        }
    }

    unsafe fn restore_richedit_view(&self, view: RichEditView, text_len: usize) {
        unsafe {
            if view.follows_tail {
                let _ = SendMessageW(self.richedit, EM_SETSEL, text_len, text_len as isize);
                let _ = SendMessageW(self.richedit, EM_SCROLLCARET, 0, 0);
            } else {
                let start = view.selection_start.min(text_len);
                let end = view.selection_end.min(text_len);
                let _ = SendMessageW(self.richedit, EM_SETSEL, start, end as isize);
                let _ = SendMessageW(
                    self.richedit,
                    EM_SETSCROLLPOS,
                    0,
                    (&view.scroll_position as *const POINT) as isize,
                );
            }
        }
    }

    unsafe fn append_styled_text(&self, text: &str, color: u32, bold: bool) -> usize {
        unsafe {
            if view_length(text) == 0 {
                return 0;
            }
            let (start, end) = insert_at_end(self.richedit, text);
            let _ = SendMessageW(self.richedit, EM_SETSEL, start, end as isize);
            let format = make_char_format(
                self.font_face.as_deref(),
                self.font_point_size,
                self.font_italic,
                color,
                bold || self.font_bold,
            );
            let _ = SendMessageW(
                self.richedit,
                EM_SETCHARFORMAT,
                SCF_SELECTION,
                (&format as *const CharFormat2W).cast::<u8>() as isize,
            );
            let _ = SendMessageW(self.richedit, EM_SETSEL, end, end as isize);
            end - start
        }
    }

    pub(super) fn clear_richedit(&mut self) {
        self.store.clear();
        self.rendered_lengths.clear();
        self.actions.clear_backlog();
        unsafe {
            let _ = SetWindowTextW(self.richedit, crate::win32::to_wide("").as_ptr());
        }
    }

    pub(super) fn refresh_richedit(&mut self) {
        unsafe {
            let _ = SendMessageW(self.richedit, EM_SETREDRAW, 0, 0);
            let _ = SetWindowTextW(self.richedit, crate::win32::to_wide("").as_ptr());
            let segments = self.store.render(self.filter, self.add_linefeed);
            for segment in segments {
                let (color, bold) = match segment.kind {
                    TextKind::Name => (0x00A00000, true),
                    TextKind::Original => (0x00000000, false),
                    TextKind::Translation => (0x00008000, false),
                };
                self.append_styled_text(&segment.text, color, bold);
            }
            let _ = SendMessageW(self.richedit, EM_SCROLLCARET, 0, 0);
            let _ = SendMessageW(self.richedit, EM_SETREDRAW, 1, 0);
            let _ = InvalidateRect(self.richedit, std::ptr::null(), 1);
        }
        self.rendered_lengths = self
            .store
            .render_entry_lengths(self.filter, self.add_linefeed)
            .collect();
    }

    pub(super) fn refresh_if_dirty(&mut self) {
        if BACKLOG_VIEW_DIRTY.with(|dirty| dirty.replace(false)) {
            drain_pending_entries(&mut self.store);
            self.refresh_richedit();
        }
    }
}

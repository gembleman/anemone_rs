use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::format::{CharFormat2W, make_char_format};
use super::{BACKLOG_VIEW_DIRTY, BacklogDialog, drain_pending_entries};
use crate::app::backlog::TextKind;
use crate::win32::to_wide;

const EM_SETCHARFORMAT: u32 = 0x0444;
const SCF_SELECTION: usize = 0x0001;

impl BacklogDialog {
    pub(super) fn append_styled_texts_to_richedit(
        &self,
        segments: impl IntoIterator<Item = crate::app::backlog::StyledText>,
    ) {
        unsafe {
            let _ = SendMessageW(self.richedit, EM_SETSEL, usize::MAX, -1);

            const COLOR_NAME: u32 = 0x00A00000;
            const COLOR_ORIGINAL: u32 = 0x00000000;
            const COLOR_TRANSLATE: u32 = 0x00008000;

            for segment in segments {
                let (color, bold) = match segment.kind {
                    TextKind::Name => (COLOR_NAME, true),
                    TextKind::Original => (COLOR_ORIGINAL, false),
                    TextKind::Translation => (COLOR_TRANSLATE, false),
                };
                self.append_styled_text(&segment.text, color, bold);
            }

            let _ = SendMessageW(self.richedit, EM_SCROLLCARET, 0, 0);
        }
    }

    unsafe fn append_styled_text(&self, text: &str, color: u32, bold: bool) {
        unsafe {
            let wide = to_wide(text);
            if wide.len() <= 1 {
                return;
            }
            let start = GetWindowTextLengthW(self.richedit).max(0) as usize;
            let _ = SendMessageW(self.richedit, EM_REPLACESEL, 0, wide.as_ptr() as isize);
            let end = start + wide.len() - 1;
            let _ = SendMessageW(self.richedit, EM_SETSEL, start, end as isize);
            let format = make_char_format(
                self.font_face.as_deref(),
                self.font_point_size,
                self.font_italic,
                color,
                bold,
            );
            let _ = SendMessageW(
                self.richedit,
                EM_SETCHARFORMAT,
                SCF_SELECTION,
                (&format as *const CharFormat2W).cast::<u8>() as isize,
            );
            let _ = SendMessageW(self.richedit, EM_SETSEL, end, end as isize);
        }
    }

    pub(super) fn clear_richedit(&mut self) {
        self.store.clear();
        self.actions.clear_backlog();
        unsafe {
            let _ = SetWindowTextW(self.richedit, crate::win32::to_wide("").as_ptr());
        }
    }

    pub(super) fn refresh_richedit(&self) {
        unsafe {
            let _ = SetWindowTextW(self.richedit, crate::win32::to_wide("").as_ptr());
        }
        let segments = self.store.render(self.filter, self.add_linefeed);
        self.append_styled_texts_to_richedit(segments);
    }

    pub(super) fn refresh_if_dirty(&mut self) {
        if BACKLOG_VIEW_DIRTY.with(|dirty| dirty.replace(false)) {
            drain_pending_entries(&mut self.store);
            self.refresh_richedit();
        }
    }
}

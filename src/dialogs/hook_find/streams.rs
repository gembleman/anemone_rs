use std::cell::Cell;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    LB_GETITEMRECT, LB_ITEMFROMPOINT, LB_SETCURSEL, SendMessageW,
};

use crate::dialogs::helpers::show_error_message;
use crate::dialogs::host::DialogHost;
use crate::hook::text_bridge::HookText;
use crate::menu::{ContextMenu, enabled_flag};

use super::view::{
    StreamLabel, add_list_string, append_fits, append_log_text, list_selection,
    replace_list_string, set_log_text, stream_label, update_stream_indexed,
};
use super::{
    AUTO_SELECT_HOOK_NAME, HookFindDialog, INSTALLED_HOOK_CODES, SELECTED_SOURCE, set_enabled,
    set_selected_source,
};

const MENU_COPY_HOOK_CODE: u16 = 1;

impl HookFindDialog {
    pub(super) fn observe_text(&mut self, text: HookText) {
        let source = text.source;
        let previous_chars = self
            .stream_indices
            .get(&source)
            .and_then(|&index| self.streams.get(index))
            .map(|stream| stream.history.chars().count());
        let Some((index, label)) =
            update_stream_indexed(&mut self.streams, &mut self.stream_indices, text.clone())
        else {
            return;
        };
        let stream = &self.streams[index];
        match label {
            StreamLabel::Added => add_list_string(self.streams_list, &stream_label(stream)),
            StreamLabel::Changed => {
                replace_list_string(self.streams_list, index, &stream_label(stream));
            }
            StreamLabel::Unchanged => {}
        }
        if SELECTED_SOURCE.with(Cell::get) == Some(stream.source) {
            if let Some(previous_chars) = previous_chars
                && append_fits(previous_chars, &text.text.replace('\n', "\r\n"))
            {
                let mut delta = String::new();
                if previous_chars != 0 {
                    delta.push_str("\r\n");
                }
                delta.push_str(&text.text.replace('\n', "\r\n"));
                append_log_text(self.preview, &delta);
            } else {
                set_log_text(self.preview, &stream.history);
            }
        }
    }

    pub(super) fn preview_selected_stream(&mut self) {
        let Some(stream) =
            list_selection(self.streams_list).and_then(|index| self.streams.get(index))
        else {
            return;
        };
        set_log_text(self.preview, &stream.history);
        set_enabled(self.stream_select_btn, self.target_label.is_some());
    }

    pub(super) fn select_stream(&mut self) {
        let Some(stream) =
            list_selection(self.streams_list).and_then(|index| self.streams.get(index))
        else {
            return;
        };
        set_selected_source(Some(stream.source));
        AUTO_SELECT_HOOK_NAME.with(|slot| *slot.borrow_mut() = None);
        let hook_code =
            INSTALLED_HOOK_CODES.with(|codes| codes.borrow().get(&stream.source.address).cloned());
        self.actions
            .save_hook_profile(stream.hook_name.clone(), hook_code);
    }
}

pub(super) fn show_context_menu(dialog: HWND, list: HWND, lparam: LPARAM) {
    let Some((index, x, y)) = context_menu_target(list, lparam) else {
        return;
    };
    unsafe {
        let _ = SendMessageW(list, LB_SETCURSEL, index, 0);
    }
    DialogHost::<HookFindDialog>::with_state_mut(HookFindDialog::preview_selected_stream);

    let hook_code = DialogHost::<HookFindDialog>::with_state(|state| {
        state.streams.get(index).map(|stream| stream.source.address)
    })
    .flatten()
    .and_then(|address| INSTALLED_HOOK_CODES.with(|codes| codes.borrow().get(&address).cloned()));

    let menu = match ContextMenu::new() {
        Ok(menu) => menu,
        Err(error) => {
            tracing::warn!("스레드 우클릭 메뉴를 만들지 못했습니다: {error}");
            return;
        }
    };
    if let Err(error) = menu.append(
        enabled_flag(hook_code.is_some()),
        MENU_COPY_HOOK_CODE,
        "후킹 코드 복사",
    ) {
        tracing::warn!("스레드 우클릭 메뉴 항목을 추가하지 못했습니다: {error}");
        return;
    }

    match menu.show(dialog, x, y) {
        Ok(Some(MENU_COPY_HOOK_CODE)) => copy_hook_code(dialog, hook_code),
        Ok(_) => {}
        Err(error) => tracing::warn!("스레드 우클릭 메뉴를 띄우지 못했습니다: {error}"),
    }
}

fn copy_hook_code(dialog: HWND, hook_code: Option<String>) {
    let Some(hook_code) = hook_code else {
        return;
    };
    match crate::clipboard::set_text(dialog, &hook_code) {
        Ok(()) => tracing::info!(hook_code = %hook_code, "후크 코드를 클립보드에 복사"),
        Err(error) => {
            tracing::warn!("후크 코드 클립보드 복사 실패: {error}");
            show_error_message(
                dialog,
                "복사 실패",
                "후크 코드를 클립보드에 복사하지 못했습니다. 다른 프로그램이 클립보드를 붙잡고 있는지 확인해 주세요.",
            );
        }
    }
}

fn context_menu_target(list: HWND, lparam: LPARAM) -> Option<(usize, i32, i32)> {
    if lparam == -1 {
        let index = list_selection(list)?;
        let mut rect = RECT::default();
        if unsafe { SendMessageW(list, LB_GETITEMRECT, index, &mut rect as *mut RECT as isize) } < 0
        {
            return None;
        }
        let mut point = POINT {
            x: rect.left,
            y: rect.bottom,
        };
        if unsafe { ClientToScreen(list, &mut point) } == 0 {
            return None;
        }
        return Some((index, point.x, point.y));
    }

    let x = (lparam & 0xffff) as i16 as i32;
    let y = ((lparam >> 16) & 0xffff) as i16 as i32;
    let mut point = POINT { x, y };
    if unsafe { ScreenToClient(list, &mut point) } == 0 {
        return None;
    }
    let hit = unsafe { SendMessageW(list, LB_ITEMFROMPOINT, 0, pack_point(point)) };
    if (hit >> 16) & 0xffff != 0 {
        return None;
    }
    Some(((hit & 0xffff) as usize, x, y))
}

fn pack_point(point: POINT) -> isize {
    let x = point.x as u32 & 0xffff;
    let y = point.y as u32 & 0xffff;
    ((y << 16) | x) as isize
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/hook_find/streams.rs"]
mod tests;

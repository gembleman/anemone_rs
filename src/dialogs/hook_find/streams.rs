use std::cell::Cell;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    LB_GETCOUNT, LB_GETITEMRECT, LB_ITEMFROMPOINT, LB_SETCURSEL, SendMessageW,
};

use crate::dialogs::helpers::show_error_message;
use crate::dialogs::host::DialogHost;
use crate::menu::{ContextMenu, enabled_flag};

use super::session::{PreviewUpdate, StreamUpdate, with_session};
use super::view::{
    StreamLabel, add_list_string, append_log_text, list_selection, replace_list_string,
    set_log_text, stream_label,
};
use super::{
    AUTO_SELECT_HOOK_NAME, HookFindDialog, INSTALLED_HOOK_CODES, SELECTED_SOURCE, set_enabled,
    set_selected_source,
};

const MENU_COPY_HOOK_CODE: u16 = 1;

impl HookFindDialog {
    pub(super) fn show_streams(&mut self) {
        self.append_new_streams();
        let selected = SELECTED_SOURCE.with(Cell::get);
        with_session(|session| {
            let shown = session.shown_index(selected);
            if let Some(index) = shown {
                unsafe {
                    let _ = SendMessageW(self.streams_list, LB_SETCURSEL, index, 0);
                }
            }
            let history = shown.map_or("", |index| session.streams[index].history.as_str());
            set_log_text(self.preview, history);
        });
    }

    fn append_new_streams(&mut self) {
        let shown = unsafe { SendMessageW(self.streams_list, LB_GETCOUNT, 0, 0) }.max(0) as usize;
        with_session(|session| {
            for stream in session.streams.iter().skip(shown) {
                add_list_string(self.streams_list, &stream_label(stream));
            }
        });
    }

    pub(super) fn apply_stream_update(&mut self, update: &StreamUpdate) {
        self.append_new_streams();
        with_session(|session| {
            let Some(stream) = session.streams.get(update.index) else {
                return;
            };
            if update.label == StreamLabel::Changed {
                replace_list_string(self.streams_list, update.index, &stream_label(stream));
            }
            match &update.preview {
                PreviewUpdate::Keep => {}
                PreviewUpdate::Append(delta) => append_log_text(self.preview, delta),
                PreviewUpdate::Replace => set_log_text(self.preview, &stream.history),
            }
        });
    }

    pub(super) fn preview_selected_stream(&mut self) {
        let Some(index) = list_selection(self.streams_list) else {
            return;
        };
        let connected = with_session(|session| {
            let stream = session.streams.get(index)?;
            set_log_text(self.preview, &stream.history);
            session.previewed = Some(stream.source);
            Some(session.is_connected())
        });
        if let Some(connected) = connected {
            set_enabled(self.stream_select_btn, connected);
        }
    }

    pub(super) fn select_stream(&mut self) {
        let Some(index) = list_selection(self.streams_list) else {
            return;
        };
        let Some((source, hook_name)) = with_session(|session| {
            session
                .streams
                .get(index)
                .map(|stream| (stream.source, stream.hook_name.clone()))
        }) else {
            return;
        };
        with_session(|session| session.previewed = Some(source));
        set_selected_source(Some(source));
        AUTO_SELECT_HOOK_NAME.with(|slot| *slot.borrow_mut() = None);
        let hook_code =
            INSTALLED_HOOK_CODES.with(|codes| codes.borrow().get(&source.address).cloned());
        self.actions.save_hook_profile(hook_name, hook_code);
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

    let hook_code = with_session(|session| {
        session
            .streams
            .get(index)
            .map(|stream| stream.source.address)
    })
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

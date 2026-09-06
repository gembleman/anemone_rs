use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use windows_core::{Error, HRESULT};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    UI::WindowsAndMessaging::*,
};

use super::host::{DialogHost, DialogResult, HostedDialog};
use crate::app::action::AppActionSender;
type Result<T> = windows_core::Result<T>;

mod actions;
mod format;
mod richedit;

mod ctrl_id {
    pub const DIALOG: u16 = 106;
    pub const RICHEDIT: u16 = 3001;
    pub const CHK_LINEFEED: u16 = 3002;
    pub const RADIO_ORIGINAL: u16 = 3010;
    pub const RADIO_TRANSLATION: u16 = 3011;
    pub const RADIO_ALL: u16 = 3012;
    pub const BTN_CLEAR: u16 = 3020;
    pub const BTN_SAVE: u16 = 3021;
    pub const BTN_FONT: u16 = 3022;
    pub const GROUP_FILTER: u16 = 3030;
    pub const GROUP_ACTION: u16 = 3031;
}

use crate::app::backlog::{BacklogFilter, BacklogStore, LogEntry};

pub struct BacklogDialog {
    hwnd: HWND,
    richedit: HWND,
    group_filter: HWND,
    group_action: HWND,
    applied_dpi: u32,
    filter: BacklogFilter,
    add_linefeed: bool,
    store: BacklogStore,
    actions: AppActionSender,
    font_face: Option<String>,
    font_point_size: i32,
    font_italic: bool,
}

thread_local! {
    static RICHEDIT_LOADED: RefCell<bool> = const { RefCell::new(false) };
    static BACKLOG_VIEW_DIRTY: Cell<bool> = const { Cell::new(false) };
    static PENDING_BACKLOG_ENTRIES: RefCell<VecDeque<LogEntry>> =
        const { RefCell::new(VecDeque::new()) };
}

pub(crate) struct BacklogInit {
    store: BacklogStore,
    actions: AppActionSender,
}

impl HostedDialog for BacklogDialog {
    type Init = BacklogInit;
    const RESOURCE_ID: u16 = ctrl_id::DIALOG;

    fn create(hwnd: HWND, init: Self::Init) -> Result<Self> {
        PENDING_BACKLOG_ENTRIES.with(|pending| pending.borrow_mut().clear());
        BACKLOG_VIEW_DIRTY.with(|dirty| dirty.set(false));
        let mut dialog = Self::new(hwnd, init.store, init.actions);
        dialog.initialize_controls()?;
        Ok(dialog)
    }

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> DialogResult {
        match msg {
            WM_SIZE => {
                self.on_size((lparam & 0xFFFF) as i32, ((lparam >> 16) & 0xFFFF) as i32);
                DialogResult::Handled(1)
            }
            WM_COMMAND => {
                let id = (wparam & 0xFFFF) as u16;
                if id == IDCANCEL as u16 {
                    return DialogResult::Close(1);
                }
                self.handle_command(id);
                DialogResult::Handled(1)
            }
            _ => DialogResult::Unhandled,
        }
    }

    fn applied_dpi(&mut self) -> Option<&mut u32> {
        Some(&mut self.applied_dpi)
    }

    fn can_defer(msg: u32) -> bool {
        matches!(msg, WM_SIZE | WM_COMMAND)
    }
}

impl BacklogDialog {
    fn new(hwnd: HWND, store: BacklogStore, actions: AppActionSender) -> Self {
        Self {
            hwnd,
            richedit: HWND::default(),
            group_filter: HWND::default(),
            group_action: HWND::default(),
            applied_dpi: crate::dpi::dpi_for_window(hwnd),
            filter: BacklogFilter::All,
            add_linefeed: true,
            store,
            actions,
            font_face: None,
            font_point_size: 10,
            font_italic: false,
        }
    }

    pub fn show(parent: HWND, store: BacklogStore, actions: AppActionSender) -> Result<HWND> {
        RICHEDIT_LOADED.with(|loaded| -> Result<()> {
            if !*loaded.borrow() {
                unsafe {
                    let module = LoadLibraryExW(
                        crate::win32::to_wide("Msftedit.dll").as_ptr(),
                        std::ptr::null_mut(),
                        LOAD_LIBRARY_SEARCH_SYSTEM32,
                    );
                    if module.is_null() {
                        return Err(Error::new(
                            HRESULT(E_FAIL),
                            "Msftedit.dll을 로드할 수 없습니다",
                        ));
                    }
                }
                *loaded.borrow_mut() = true;
            }
            Ok(())
        })?;

        DialogHost::<Self>::show(parent, BacklogInit { store, actions })
    }
}

pub(crate) fn append_entry(entry: LogEntry, model_evicted: bool) {
    if DialogHost::<BacklogDialog>::current_hwnd().is_none() {
        return;
    }
    let entry_for_render = entry.clone();
    let applied = DialogHost::<BacklogDialog>::with_state_mut(|dialog| {
        let had_pending = drain_pending_entries(&mut dialog.store);
        let view_evicted = dialog.store.push(entry);
        if model_evicted
            || view_evicted
            || had_pending
            || BACKLOG_VIEW_DIRTY.with(|dirty| dirty.replace(false))
        {
            dialog.refresh_richedit();
        } else {
            dialog.append_styled_texts_to_richedit(BacklogStore::render_entry(
                &entry_for_render,
                dialog.filter,
                dialog.add_linefeed,
            ));
        }
    });
    if applied.is_none() {
        PENDING_BACKLOG_ENTRIES.with(|pending| pending.borrow_mut().push_back(entry_for_render));
        BACKLOG_VIEW_DIRTY.with(|dirty| dirty.set(true));
    }
}

fn drain_pending_entries(store: &mut BacklogStore) -> bool {
    let pending =
        PENDING_BACKLOG_ENTRIES.with(|pending| std::mem::take(&mut *pending.borrow_mut()));
    let had_pending = !pending.is_empty();
    for entry in pending {
        store.push(entry);
    }
    had_pending
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/backlog/mod.rs"]
mod tests;

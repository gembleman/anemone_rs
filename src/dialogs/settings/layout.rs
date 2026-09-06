use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, UI::Controls::*, UI::WindowsAndMessaging::*,
};
use windows_sys::core::BOOL;

use super::{SettingsDialog, TAB_TRANSLATION, ctrl_id};
use crate::translation::TranslationEngine;

unsafe extern "system" fn collect_direct_child(child: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        if let Some(children) = (lparam as *mut Vec<HWND>).as_mut() {
            children.push(child);
        }
    }
    TRUE
}

impl SettingsDialog {
    pub(super) const WIDTH: i32 = 492;
    pub(super) const MIN_HEIGHT: i32 = 180;

    pub(super) fn switch_tab(&mut self, new_tab: usize) {
        if new_tab == self.current_tab || new_tab >= self.tab_controls.len() {
            return;
        }
        let engine = if new_tab == TAB_TRANSLATION {
            self.draft.borrow().translation.get_engine().ok()
        } else {
            None
        };
        if let Some(engine) = engine {
            self.resize_translation_group(engine);
        }

        unsafe {
            for &hwnd in &self.tab_controls[self.current_tab] {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            for &hwnd in &self.tab_controls[new_tab] {
                if new_tab == TAB_TRANSLATION
                    && self
                        .engine_controls
                        .iter()
                        .any(|group| group.contains(&hwnd))
                {
                    continue;
                }
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }
        self.current_tab = new_tab;
        if let Ok(engine) = self.draft.borrow().translation.get_engine() {
            self.update_engine_controls(engine);
        }
        self.adjust_dialog_size_for_tab(new_tab);
    }

    pub(super) fn translation_height_for_engine(engine: TranslationEngine) -> i32 {
        match engine {
            TranslationEngine::EzTrans => 312,
            TranslationEngine::Google | TranslationEngine::Papago | TranslationEngine::Custom => {
                245
            }
            TranslationEngine::MysTranslater => 300,
            TranslationEngine::DeepL => 365,
            TranslationEngine::Llm => 490,
        }
    }

    pub(super) fn translation_group_height_for_engine(engine: TranslationEngine) -> i32 {
        match engine {
            TranslationEngine::DeepL => 136,
            TranslationEngine::Llm => 204,
            TranslationEngine::EzTrans => 110,
            TranslationEngine::Google | TranslationEngine::Papago | TranslationEngine::Custom => 69,
            TranslationEngine::MysTranslater => 100,
        }
    }

    #[cfg(test)]
    const TRANSLATION_GROUP_TOP_DLU: i32 = 19;
    #[cfg(test)]
    const DLU_Y_PER_PX_MILLI: i32 = 1815;

    #[cfg(test)]
    pub(super) fn translation_group_bottom_margin(engine: TranslationEngine) -> i32 {
        let group_bottom_dlu =
            Self::TRANSLATION_GROUP_TOP_DLU + Self::translation_group_height_for_engine(engine);
        let group_bottom_px = group_bottom_dlu * Self::DLU_Y_PER_PX_MILLI / 1000;
        Self::translation_height_for_engine(engine) - 65 - group_bottom_px
    }

    pub(super) fn resize_translation_group(&self, engine: TranslationEngine) {
        let group = unsafe { GetDlgItem(self.hwnd, ctrl_id::TRANSLATION_GROUP as i32) };
        if group.is_null() {
            return;
        }
        let mut current = RECT::default();
        if unsafe { GetWindowRect(group, &mut current) } == 0 {
            return;
        }
        let mut size = RECT {
            bottom: Self::translation_group_height_for_engine(engine),
            ..Default::default()
        };
        unsafe {
            let _ = MapDialogRect(self.hwnd, &mut size);
            let _ = SetWindowPos(
                group,
                std::ptr::null_mut(),
                0,
                0,
                current.right - current.left,
                size.bottom,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    pub(super) fn target_height_for_tab(&self, tab: usize) -> i32 {
        match tab {
            super::TAB_APPEARANCE => 505,
            super::TAB_DISPLAY => 367,
            TAB_TRANSLATION => self
                .draft
                .borrow()
                .translation
                .get_engine()
                .map_or(245, Self::translation_height_for_engine),
            super::TAB_HOTKEYS => 360,
            super::TAB_INFO => 487,
            _ => 505,
        }
    }

    pub(super) fn adjust_dialog_size_for_tab(&mut self, tab: usize) {
        let target_height = self.target_height_for_tab(tab);
        unsafe {
            self.reset_scroll_offset();
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let work = if GetMonitorInfoW(monitor, &mut info) != 0 {
                info.rcWork
            } else {
                RECT {
                    left: 0,
                    top: 0,
                    right: GetSystemMetrics(SM_CXSCREEN),
                    bottom: GetSystemMetrics(SM_CYSCREEN),
                }
            };
            let work_width = work.right - work.left;
            let work_height = work.bottom - work.top;

            let (_, desired_height) = crate::dialogs::helpers::design_to_window_size(
                self.hwnd,
                Self::WIDTH,
                target_height,
            );
            let needs_scroll = desired_height > work_height;
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
            let new_style = if needs_scroll {
                style | WS_VSCROLL
            } else {
                style & !WS_VSCROLL
            };
            if style != new_style {
                let _ = SetWindowLongPtrW(self.hwnd, GWL_STYLE, new_style as _);
            }

            let (desired_width, desired_height) = crate::dialogs::helpers::design_to_window_size(
                self.hwnd,
                Self::WIDTH,
                target_height,
            );
            let win_width = desired_width.min(work_width);
            let win_height = desired_height.min(work_height);
            let mut rect = RECT::default();
            let _ = GetWindowRect(self.hwnd, &mut rect);
            let x = if win_width >= work_width {
                work.left
            } else {
                rect.left.clamp(work.left, work.right - win_width)
            };
            let y = if win_height >= work_height {
                work.top
            } else {
                rect.top.clamp(work.top, work.bottom - win_height)
            };
            let _ = SetWindowPos(
                self.hwnd,
                std::ptr::null_mut(),
                x,
                y,
                win_width,
                win_height,
                SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOCOPYBITS,
            );
        }
        self.layout_for_current_size();
        self.redraw_all();
    }

    pub(super) fn redraw_all(&self) {
        unsafe {
            let _ = RedrawWindow(
                self.hwnd,
                std::ptr::null(),
                std::ptr::null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }

    pub(super) fn layout_for_current_size(&mut self) {
        unsafe {
            let mut client = RECT::default();
            if GetClientRect(self.hwnd, &mut client) == 0 {
                return;
            }
            let height = (client.bottom - client.top).max(1);
            let dpi = crate::dpi::dpi_for_window(self.hwnd);
            let s = |v: i32| crate::dpi::scale(v, dpi);
            let content_height = s(self.target_height_for_tab(self.current_tab));
            let scroll_max = (content_height - height).max(0);
            let new_scroll_pos = self.scroll_pos.clamp(0, scroll_max);

            let _ = ShowScrollBar(self.hwnd, SB_VERT, if scroll_max > 0 { 1 } else { 0 });
            let _ = GetClientRect(self.hwnd, &mut client);
            let width = (client.right - client.left).max(1);
            let height = (client.bottom - client.top).max(1);

            if new_scroll_pos != self.scroll_pos {
                let delta = self.scroll_pos - new_scroll_pos;
                self.offset_scroll_children(delta);
            }
            self.scroll_pos = new_scroll_pos;
            self.scroll_max = scroll_max;

            let tab_hwnd = GetDlgItem(self.hwnd, ctrl_id::TAB_CONTROL as i32);
            if !tab_hwnd.is_null() {
                let _ = SetWindowPos(
                    tab_hwnd,
                    std::ptr::null_mut(),
                    s(5),
                    s(5) - new_scroll_pos,
                    (width - s(10)).max(1),
                    (content_height.max(height) - s(70)).max(1),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }

            let button_y = if scroll_max == 0 {
                height - s(65)
            } else {
                content_height - s(65) - new_scroll_pos
            };
            let mut button_right = width - s(15);
            for id in [ctrl_id::CLOSE, ctrl_id::APPLY] {
                let button = GetDlgItem(self.hwnd, id as i32);
                if !button.is_null() {
                    let mut button_rect = RECT::default();
                    if GetWindowRect(button, &mut button_rect) == 0 {
                        continue;
                    }
                    let button_width = button_rect.right - button_rect.left;
                    let button_height = button_rect.bottom - button_rect.top;
                    button_right -= button_width;
                    let _ = SetWindowPos(
                        button,
                        std::ptr::null_mut(),
                        button_right,
                        button_y,
                        button_width,
                        button_height,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    button_right -= s(5);
                }
            }

            let scroll_info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                nMin: 0,
                nMax: content_height.saturating_sub(1),
                nPage: height as u32,
                nPos: new_scroll_pos,
                ..Default::default()
            };
            SetScrollInfo(self.hwnd, SB_VERT, &scroll_info, 1);
        }
    }

    pub(super) fn reset_scroll_offset(&mut self) {
        if self.scroll_pos == 0 {
            return;
        }
        unsafe {
            self.offset_scroll_children(self.scroll_pos);
        }
        self.scroll_pos = 0;
    }

    pub(super) fn scroll_to(&mut self, position: i32) {
        let new_pos = position.clamp(0, self.scroll_max);
        if new_pos == self.scroll_pos {
            return;
        }

        unsafe {
            let delta = self.scroll_pos - new_pos;
            self.offset_scroll_children(delta);
            self.scroll_pos = new_pos;
            let scroll_info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_POS,
                nPos: new_pos,
                ..Default::default()
            };
            SetScrollInfo(self.hwnd, SB_VERT, &scroll_info, 1);
            let _ = InvalidateRect(self.hwnd, std::ptr::null(), 1);
            let _ = UpdateWindow(self.hwnd);
        }
    }

    pub(super) unsafe fn offset_scroll_children(&self, delta: i32) {
        unsafe fn offset(parent: HWND, child: HWND, delta: i32) {
            let mut rect = RECT::default();
            if unsafe { GetWindowRect(child, &mut rect) } == 0 {
                return;
            }
            let mut top_left = POINT {
                x: rect.left,
                y: rect.top,
            };
            unsafe {
                let _ = ScreenToClient(parent, &mut top_left);
                let _ = SetWindowPos(
                    child,
                    std::ptr::null_mut(),
                    top_left.x,
                    top_left.y + delta,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }

        unsafe {
            let mut children: Vec<HWND> = Vec::new();
            let _ = EnumChildWindows(
                self.hwnd,
                Some(collect_direct_child),
                &mut children as *mut Vec<HWND> as isize,
            );
            for child in children {
                if GetParent(child) == self.hwnd {
                    offset(self.hwnd, child, delta);
                }
            }
        }
    }

    pub(super) fn handle_vertical_scroll(&mut self, wparam: WPARAM) {
        if self.scroll_max == 0 {
            return;
        }

        let command = (wparam & 0xffff) as i32;
        let dpi = crate::dpi::dpi_for_window(self.hwnd);
        let line = crate::dpi::scale(24, dpi);
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let page = (client.bottom - client.top - line).max(line);
        let target = match command {
            value if value == SB_LINEUP => self.scroll_pos - line,
            value if value == SB_LINEDOWN => self.scroll_pos + line,
            value if value == SB_PAGEUP => self.scroll_pos - page,
            value if value == SB_PAGEDOWN => self.scroll_pos + page,
            value if value == SB_TOP => 0,
            value if value == SB_BOTTOM => self.scroll_max,
            value if value == SB_THUMBTRACK || value == SB_THUMBPOSITION => {
                let mut info = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                if unsafe { GetScrollInfo(self.hwnd, SB_VERT, &mut info) } != 0 {
                    info.nTrackPos
                } else {
                    ((wparam >> 16) & 0xffff) as i32
                }
            }
            _ => return,
        };
        self.scroll_to(target);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/settings/layout.rs"]
mod tests;

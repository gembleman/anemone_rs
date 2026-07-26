mod ctrl_id;
mod handlers;
mod hotkeys;
mod init;
mod model;

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW, UI::Controls::*,
        UI::Input::KeyboardAndMouse::EnableWindow, UI::WindowsAndMessaging::*,
    },
    core::*,
};

use super::TBM_GETPOS;
use super::helpers::{
    center_dialog_on_monitor, register_resource_dialog, show_dialog_window,
    unregister_resource_dialog,
};
use super::models::SettingsDraft;
use crate::app::action::AppActionSender;
use crate::config::{Config, TextAlign};
use crate::define_dialog_instance;
use crate::translation::{TranslationEngine, lang_utils};
use crate::win32::to_wide;

const TAB_APPEARANCE: usize = 0;
const TAB_DISPLAY: usize = 1;
const TAB_TRANSLATION: usize = 2;
const TAB_HOTKEYS: usize = 3;
const TAB_INFO: usize = 4;
const TAB_COUNT: usize = 5;
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EngineGroup {
    EzTrans = 0,
    DeepL = 1,
    Papago = 2,
    Llm = 3,
    Custom = 4,
}

pub(super) fn mask_secret(secret: &str) -> String {
    if secret.is_empty() {
        return String::new();
    }
    if secret.chars().count() <= 4 {
        return "••••".to_string();
    }
    let suffix: String = secret
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("••••{suffix}")
}

pub(super) fn format_deepl_key(secret: &str) -> String {
    let tier = crate::translation::DeepLApiTier::from_api_key(secret);
    format!("[{}] {}", tier.display_name(), mask_secret(secret))
}

unsafe extern "system" fn collect_direct_child(child: HWND, lparam: LPARAM) -> BOOL {
    unsafe {
        if let Some(children) = (lparam.0 as *mut Vec<HWND>).as_mut() {
            children.push(child);
        }
    }
    TRUE
}

pub struct SettingsDialog {
    hwnd: HWND,
    draft: Rc<RefCell<SettingsDraft>>,
    last_applied: RefCell<SettingsDraft>,
    actions: Option<AppActionSender>,
    tab_controls: [Vec<HWND>; TAB_COUNT],
    current_tab: usize,
    applied_dpi: u32,
    scroll_pos: i32,
    scroll_max: i32,
    has_unapplied_changes: Cell<bool>,
    pub(super) engine_controls: [Vec<HWND>; 5],
    update_available: Cell<bool>,
}

define_dialog_instance!(SETTINGS_INSTANCE: SettingsDialog);

struct PendingSettings {
    draft: Rc<RefCell<SettingsDraft>>,
    actions: Option<AppActionSender>,
}

thread_local! {
    static SETTINGS_PENDING: RefCell<Option<PendingSettings>> = const { RefCell::new(None) };
    static SETTINGS_INIT_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

unsafe extern "system" fn settings_dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        if msg == WM_CTLCOLORSTATIC {
            let hdc = HDC(wparam.0 as *mut _);
            let _ = SetBkMode(hdc, TRANSPARENT);
            let control_id = GetDlgCtrlID(HWND(lparam.0 as *mut _)) as u16;
            if control_id == ctrl_id::EZTRANS_DLL_WARNING_LABEL
                || control_id == ctrl_id::EZTRANS_DAT_WARNING_LABEL
            {
                SetTextColor(hdc, COLORREF(0x00_00_00_CC));
            }
            return GetSysColorBrush(COLOR_WINDOW).0 as isize;
        }

        if msg == WM_INITDIALOG {
            let pending = SETTINGS_PENDING.with(|slot| slot.borrow_mut().take());
            let Some(PendingSettings { draft, actions }) = pending else {
                SETTINGS_INIT_ERROR.with(|slot| {
                    *slot.borrow_mut() = Some("설정창 초기화 인자가 없습니다".to_string());
                });
                return 0;
            };

            let last_applied = RefCell::new(draft.borrow().clone());
            let dialog = Rc::new(RefCell::new(SettingsDialog {
                hwnd,
                draft,
                last_applied,
                actions,
                tab_controls: [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
                current_tab: TAB_APPEARANCE,
                applied_dpi: crate::dpi::dpi_for_window(hwnd),
                scroll_pos: 0,
                scroll_max: 0,
                has_unapplied_changes: Cell::new(false),
                engine_controls: [Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()],
                update_available: Cell::new(false),
            }));
            SETTINGS_INSTANCE.with(|slot| {
                *slot.borrow_mut() = Some(dialog.clone());
            });

            if let Err(error) = dialog.borrow_mut().initialize_controls() {
                SETTINGS_INSTANCE.with(|slot| {
                    slot.borrow_mut().take();
                });
                SETTINGS_INIT_ERROR.with(|slot| {
                    *slot.borrow_mut() = Some(error.to_string());
                });
                return 0;
            }
            register_resource_dialog(hwnd);
            return 1;
        }

        let instance = SETTINGS_INSTANCE.with(|slot| {
            let Ok(guard) = slot.try_borrow() else {
                return None;
            };
            guard.clone()
        });
        let Some(dialog) = instance else {
            return 0;
        };

        if msg == WM_DPICHANGED {
            let mut can_flush = false;
            if let Ok(mut dialog) = dialog.try_borrow_mut() {
                dialog.handle_dpi_changed(wparam, lparam);
                can_flush = true;
            } else {
                super::helpers::defer_dialog_dpi_change(hwnd, wparam, lparam);
            }
            if can_flush {
                super::helpers::flush_deferred_dialog_messages(hwnd);
            }
            return 1;
        }

        if msg == crate::dialogs::glossary::WM_GLOSSARY_APPLIED {
            if let Ok(dialog) = dialog.try_borrow() {
                dialog.glossary_applied();
                drop(dialog);
                super::helpers::flush_deferred_dialog_messages(hwnd);
            } else {
                super::helpers::defer_dialog_message(hwnd, msg, wparam, lparam);
            }
            return 1;
        }

        if msg == crate::dialogs::glossary::WM_EZTRANS_DICTIONARY_APPLIED {
            if let Ok(dialog) = dialog.try_borrow() {
                dialog.eztrans_dictionary_applied();
                drop(dialog);
                super::helpers::flush_deferred_dialog_messages(hwnd);
            } else {
                super::helpers::defer_dialog_message(hwnd, msg, wparam, lparam);
            }
            return 1;
        }

        if let Ok(mut dialog) = dialog.try_borrow_mut()
            && let Some(result) = dialog.handle_message(msg, wparam, lparam)
        {
            drop(dialog);
            super::helpers::flush_deferred_dialog_messages(hwnd);
            return result.0;
        }

        let mut can_flush = false;
        let result = match msg {
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as u16;
                let notify_code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if let Ok(mut dialog) = dialog.try_borrow_mut() {
                    dialog.handle_command(id, notify_code);
                    can_flush = true;
                } else {
                    super::helpers::defer_dialog_message(hwnd, msg, wparam, lparam);
                }
                1
            }
            WM_CLOSE => {
                if let Ok(dialog) = dialog.try_borrow() {
                    dialog.discard_unapplied_changes();
                    drop(dialog);
                    let _ = DestroyWindow(hwnd);
                } else {
                    super::helpers::defer_dialog_message(hwnd, msg, wparam, lparam);
                }
                1
            }
            WM_DESTROY => {
                unregister_resource_dialog(hwnd);
                if let Ok(dialog) = dialog.try_borrow()
                    && let Some(actions) = &dialog.actions
                {
                    actions.settings_dialog_closed();
                }
                SETTINGS_INSTANCE.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        *guard = None;
                    }
                });
                1
            }
            _ => 0,
        };
        if can_flush {
            super::helpers::flush_deferred_dialog_messages(hwnd);
        }
        result
    }
}

impl SettingsDialog {
    const WIDTH: i32 = 492;
    const MIN_HEIGHT: i32 = 180;

    pub fn show(parent: HWND, config: Config, actions: Option<AppActionSender>) -> Result<HWND> {
        if let Some(hwnd) = Self::current_hwnd() {
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
            return Ok(hwnd);
        }
        let instance = unsafe { GetModuleHandleW(None)? };
        SETTINGS_INIT_ERROR.with(|slot| {
            slot.borrow_mut().take();
        });
        SETTINGS_PENDING.with(|slot| {
            *slot.borrow_mut() = Some(PendingSettings {
                draft: Rc::new(RefCell::new(SettingsDraft::new(config))),
                actions,
            });
        });

        let result = unsafe {
            CreateDialogParamW(
                Some(instance.into()),
                PCWSTR(ctrl_id::DIALOG as usize as *const u16),
                Some(parent),
                Some(settings_dialog_proc),
                LPARAM(0),
            )
        };

        let hwnd = match result {
            Ok(hwnd) => hwnd,
            Err(error) => {
                SETTINGS_PENDING.with(|slot| {
                    slot.borrow_mut().take();
                });
                SETTINGS_INIT_ERROR.with(|slot| {
                    slot.borrow_mut().take();
                });
                return Err(error);
            }
        };

        if let Some(message) = SETTINGS_INIT_ERROR.with(|slot| slot.borrow_mut().take()) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Error::new(E_FAIL, message));
        }

        unsafe {
            center_dialog_on_monitor(hwnd, parent);
            show_dialog_window(hwnd);
        }
        Ok(hwnd)
    }

    pub(crate) fn current_hwnd() -> Option<HWND> {
        let hwnd = SETTINGS_INSTANCE.with(|slot| {
            slot.borrow()
                .as_ref()
                .and_then(|dialog| dialog.try_borrow().ok().map(|dialog| dialog.hwnd))
        })?;
        unsafe { IsWindow(Some(hwnd)).as_bool().then_some(hwnd) }
    }

    pub(crate) fn set_magnetic_checked(dialog_hwnd: HWND, enabled: bool) {
        SETTINGS_INSTANCE.with(|slot| {
            if let Some(dialog) = slot.borrow().as_ref()
                && let Ok(dialog) = dialog.try_borrow()
                && dialog.hwnd == dialog_hwnd
            {
                dialog.draft.borrow_mut().magnetic_mode = enabled;
            }
        });
        unsafe {
            let _ = CheckDlgButton(
                dialog_hwnd,
                ctrl_id::USE_MAGNETIC as i32,
                if enabled { BST_CHECKED } else { BST_UNCHECKED },
            );
        }
    }

    pub(crate) fn set_clipboard_checked(dialog_hwnd: HWND, enabled: bool) {
        SETTINGS_INSTANCE.with(|slot| {
            if let Some(dialog) = slot.borrow().as_ref()
                && let Ok(dialog) = dialog.try_borrow()
                && dialog.hwnd == dialog_hwnd
            {
                dialog.draft.borrow_mut().clipboard_watch = enabled;
            }
        });
        unsafe {
            let _ = CheckDlgButton(
                dialog_hwnd,
                ctrl_id::CLIPBOARD_WATCH as i32,
                if enabled { BST_CHECKED } else { BST_UNCHECKED },
            );
        }
    }

    pub(crate) fn update_status_text(text: &str) {
        let Some(hwnd) = Self::current_hwnd() else {
            return;
        };
        unsafe {
            if let Ok(control) = GetDlgItem(Some(hwnd), ctrl_id::UPDATE_STATUS as i32) {
                let _ = SetWindowTextW(control, &HSTRING::from(text));
            }
        }
    }

    pub(crate) fn set_update_check_button_enabled(enabled: bool) {
        let Some(hwnd) = Self::current_hwnd() else {
            return;
        };
        unsafe {
            if let Ok(control) = GetDlgItem(Some(hwnd), ctrl_id::UPDATE_CHECK_BTN as i32) {
                let _ = EnableWindow(control, enabled);
            }
        }
    }

    pub(crate) fn set_update_available(available: bool) {
        SETTINGS_INSTANCE.with(|slot| {
            if let Some(dialog) = slot.borrow().as_ref()
                && let Ok(dialog) = dialog.try_borrow()
            {
                dialog.update_available.set(available);
            }
        });

        let Some(hwnd) = Self::current_hwnd() else {
            return;
        };
        let label = if available {
            "지금 업데이트"
        } else {
            "업데이트 확인"
        };
        unsafe {
            if let Ok(control) = GetDlgItem(Some(hwnd), ctrl_id::UPDATE_CHECK_BTN as i32) {
                let _ = SetWindowTextW(control, &HSTRING::from(label));
            }
        }
    }

    fn color_for_button(&self, id: u16) -> Option<u32> {
        use crate::config::{ColorType, TextType};
        let cfg = self.draft.borrow();
        let argb = match id {
            ctrl_id::BACKGROUND_COLOR => cfg.background_color,
            ctrl_id::BORDER_COLOR => cfg.border_color,
            ctrl_id::NAME_COLOR => cfg.get_text_color(TextType::Name, ColorType::Primary),
            ctrl_id::NAME_OUTLINE1 => cfg.get_text_color(TextType::Name, ColorType::Outline1),
            ctrl_id::NAME_OUTLINE2 => cfg.get_text_color(TextType::Name, ColorType::Outline2),
            ctrl_id::NAME_SHADOW_COLOR => cfg.get_text_color(TextType::Name, ColorType::Shadow),
            ctrl_id::ORG_COLOR => cfg.get_text_color(TextType::Original, ColorType::Primary),
            ctrl_id::ORG_OUTLINE1 => cfg.get_text_color(TextType::Original, ColorType::Outline1),
            ctrl_id::ORG_OUTLINE2 => cfg.get_text_color(TextType::Original, ColorType::Outline2),
            ctrl_id::ORG_SHADOW_COLOR => cfg.get_text_color(TextType::Original, ColorType::Shadow),
            ctrl_id::TRANS_COLOR => cfg.get_text_color(TextType::Translation, ColorType::Primary),
            ctrl_id::TRANS_OUTLINE1 => {
                cfg.get_text_color(TextType::Translation, ColorType::Outline1)
            }
            ctrl_id::TRANS_OUTLINE2 => {
                cfg.get_text_color(TextType::Translation, ColorType::Outline2)
            }
            ctrl_id::TRANS_SHADOW_COLOR => {
                cfg.get_text_color(TextType::Translation, ColorType::Shadow)
            }
            _ => return None,
        };
        Some(argb)
    }

    fn draw_color_button(&self, dis: &DRAWITEMSTRUCT) {
        let id = dis.CtlID as u16;
        let Some(argb) = self.color_for_button(id) else {
            return;
        };
        unsafe {
            let hdc = dis.hDC;
            let rc = dis.rcItem;

            let bg_brush = GetSysColorBrush(COLOR_BTNFACE);
            let _ = FillRect(hdc, &rc, bg_brush);

            let pressed = (dis.itemState.0 & ODS_SELECTED.0) != 0;
            if pressed {
                let _ = DrawEdge(hdc, &mut { rc }, EDGE_SUNKEN, BF_RECT);
            } else {
                let _ = DrawEdge(hdc, &mut { rc }, EDGE_RAISED, BF_RECT);
            }

            let pad = 4;
            let swatch_w = ((rc.right - rc.left - pad * 3) / 3).max(12);
            let swatch_rc = RECT {
                left: rc.left + pad,
                top: rc.top + pad,
                right: rc.left + pad + swatch_w,
                bottom: rc.bottom - pad,
            };
            let r = (argb >> 16) & 0xFF;
            let g = (argb >> 8) & 0xFF;
            let b = argb & 0xFF;
            let colorref = COLORREF((b << 16) | (g << 8) | r);
            let brush = CreateSolidBrush(colorref);
            let _ = FillRect(hdc, &swatch_rc, brush);
            let pen_color = COLORREF(0x00808080);
            let pen = CreatePen(PS_SOLID, 1, pen_color);
            let old_pen = SelectObject(hdc, pen.into());
            let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
            let _ = Rectangle(
                hdc,
                swatch_rc.left,
                swatch_rc.top,
                swatch_rc.right,
                swatch_rc.bottom,
            );
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            let _ = DeleteObject(pen.into());
            let _ = DeleteObject(brush.into());

            let mut text_rc = RECT {
                left: swatch_rc.right + pad,
                top: rc.top,
                right: rc.right - pad,
                bottom: rc.bottom,
            };
            let mut buf = [0u16; 64];
            let len = GetWindowTextW(dis.hwndItem, &mut buf);
            if len > 0 {
                let _ = SetBkMode(hdc, TRANSPARENT);
                let _ = DrawTextW(
                    hdc,
                    &mut buf[..len as usize],
                    &mut text_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
            }

            if (dis.itemState.0 & ODS_FOCUS.0) != 0 {
                let _ = DrawFocusRect(hdc, &rc);
            }
        }
    }

    pub(super) fn invalidate_color_button(&self, id: u16) {
        Self::invalidate_color_button_for(self.hwnd, id);
    }

    fn invalidate_color_button_for(hwnd: HWND, id: u16) {
        unsafe {
            if let Ok(h) = GetDlgItem(Some(hwnd), id as i32) {
                let _ = InvalidateRect(Some(h), None, true);
            }
        }
    }

    fn handle_dpi_changed(&mut self, wparam: WPARAM, lparam: LPARAM) {
        let new_dpi = (wparam.0 & 0xffff) as u32;
        self.scroll_to(0);
        super::helpers::rescale_dialog_children_for_dpi(self.hwnd, self.applied_dpi, new_dpi);
        self.applied_dpi = new_dpi;

        if lparam.0 != 0 {
            unsafe {
                let rect = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        self.adjust_dialog_size_for_tab(self.current_tab);
    }

    fn switch_tab(&mut self, new_tab: usize) {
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
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
        }
        self.current_tab = new_tab;
        if let Ok(engine) = self.draft.borrow().translation.get_engine() {
            self.update_engine_controls(engine);
        }
        self.adjust_dialog_size_for_tab(new_tab);
    }

    fn translation_height_for_engine(engine: TranslationEngine) -> i32 {
        match engine {
            TranslationEngine::EzTrans => 312,
            TranslationEngine::Google | TranslationEngine::Papago | TranslationEngine::Custom => {
                245
            }
            TranslationEngine::DeepL => 365,
            TranslationEngine::Llm => 490,
        }
    }

    fn translation_group_height_for_engine(engine: TranslationEngine) -> i32 {
        match engine {
            TranslationEngine::DeepL => 136,
            TranslationEngine::Llm => 204,
            TranslationEngine::EzTrans => 110,
            TranslationEngine::Google | TranslationEngine::Papago | TranslationEngine::Custom => 69,
        }
    }

    fn resize_translation_group(&self, engine: TranslationEngine) {
        let Ok(group) = (unsafe { GetDlgItem(Some(self.hwnd), ctrl_id::TRANSLATION_GROUP as i32) })
        else {
            return;
        };
        let mut current = RECT::default();
        if unsafe { GetWindowRect(group, &mut current) }.is_err() {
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
                None,
                0,
                0,
                current.right - current.left,
                size.bottom,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn target_height_for_tab(&self, tab: usize) -> i32 {
        match tab {
            TAB_APPEARANCE => 505,
            TAB_DISPLAY => 330,
            TAB_TRANSLATION => self
                .draft
                .borrow()
                .translation
                .get_engine()
                .map(Self::translation_height_for_engine)
                .unwrap_or(245),
            TAB_HOTKEYS => 360,
            TAB_INFO => 417,
            _ => 505,
        }
    }

    fn adjust_dialog_size_for_tab(&mut self, tab: usize) {
        let target_height = self.target_height_for_tab(tab);
        unsafe {
            self.reset_scroll_offset();
            let monitor = MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let work = if GetMonitorInfoW(monitor, &mut info).as_bool() {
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

            let (_, desired_height) =
                super::helpers::design_to_window_size(self.hwnd, Self::WIDTH, target_height);
            let needs_scroll = desired_height > work_height;
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
            let new_style = if needs_scroll {
                style | WS_VSCROLL.0
            } else {
                style & !WS_VSCROLL.0
            };
            if style != new_style {
                let _ = SetWindowLongPtrW(self.hwnd, GWL_STYLE, new_style as _);
            }

            let (desired_width, desired_height) =
                super::helpers::design_to_window_size(self.hwnd, Self::WIDTH, target_height);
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
                None,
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

    fn redraw_all(&self) {
        unsafe {
            let _ = RedrawWindow(
                Some(self.hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
            );
        }
    }

    fn layout_for_current_size(&mut self) {
        unsafe {
            let mut client = RECT::default();
            if GetClientRect(self.hwnd, &mut client).is_err() {
                return;
            }
            let height = (client.bottom - client.top).max(1);
            let dpi = crate::dpi::dpi_for_window(self.hwnd);
            let s = |v: i32| crate::dpi::scale(v, dpi);
            let content_height = s(self.target_height_for_tab(self.current_tab));
            let scroll_max = (content_height - height).max(0);
            let new_scroll_pos = self.scroll_pos.clamp(0, scroll_max);

            let _ = ShowScrollBar(self.hwnd, SB_VERT, scroll_max > 0);
            let _ = GetClientRect(self.hwnd, &mut client);
            let width = (client.right - client.left).max(1);
            let height = (client.bottom - client.top).max(1);

            if new_scroll_pos != self.scroll_pos {
                let delta = self.scroll_pos - new_scroll_pos;
                self.offset_scroll_children(delta);
            }
            self.scroll_pos = new_scroll_pos;
            self.scroll_max = scroll_max;

            if let Ok(tab_hwnd) = GetDlgItem(Some(self.hwnd), ctrl_id::TAB_CONTROL as i32) {
                let _ = SetWindowPos(
                    tab_hwnd,
                    None,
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
                if let Ok(button) = GetDlgItem(Some(self.hwnd), id as i32) {
                    let mut button_rect = RECT::default();
                    if GetWindowRect(button, &mut button_rect).is_err() {
                        continue;
                    }
                    let button_width = button_rect.right - button_rect.left;
                    let button_height = button_rect.bottom - button_rect.top;
                    button_right -= button_width;
                    let _ = SetWindowPos(
                        button,
                        None,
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
                cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                nMin: 0,
                nMax: content_height.saturating_sub(1),
                nPage: height as u32,
                nPos: new_scroll_pos,
                ..Default::default()
            };
            SetScrollInfo(self.hwnd, SB_VERT, &scroll_info, true);
        }
    }

    fn reset_scroll_offset(&mut self) {
        if self.scroll_pos == 0 {
            return;
        }
        unsafe {
            self.offset_scroll_children(self.scroll_pos);
        }
        self.scroll_pos = 0;
    }

    fn scroll_to(&mut self, position: i32) {
        let new_pos = position.clamp(0, self.scroll_max);
        if new_pos == self.scroll_pos {
            return;
        }

        unsafe {
            let delta = self.scroll_pos - new_pos;
            self.offset_scroll_children(delta);
            self.scroll_pos = new_pos;
            let scroll_info = SCROLLINFO {
                cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                fMask: SIF_POS,
                nPos: new_pos,
                ..Default::default()
            };
            SetScrollInfo(self.hwnd, SB_VERT, &scroll_info, true);
            let _ = InvalidateRect(Some(self.hwnd), None, true);
            let _ = UpdateWindow(self.hwnd);
        }
    }

    unsafe fn offset_scroll_children(&self, delta: i32) {
        unsafe fn offset(parent: HWND, child: HWND, delta: i32) {
            let mut rect = RECT::default();
            if unsafe { GetWindowRect(child, &mut rect) }.is_err() {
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
                    None,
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
                Some(self.hwnd),
                Some(collect_direct_child),
                LPARAM(&mut children as *mut Vec<HWND> as isize),
            );
            for child in children {
                if GetParent(child).ok() == Some(self.hwnd) {
                    offset(self.hwnd, child, delta);
                }
            }
        }
    }

    fn handle_vertical_scroll(&mut self, wparam: WPARAM) {
        if self.scroll_max == 0 {
            return;
        }

        let command = (wparam.0 & 0xffff) as i32;
        let dpi = crate::dpi::dpi_for_window(self.hwnd);
        let line = crate::dpi::scale(24, dpi);
        let mut client = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut client);
        }
        let page = (client.bottom - client.top - line).max(line);
        let target = match command {
            value if value == SB_LINEUP.0 => self.scroll_pos - line,
            value if value == SB_LINEDOWN.0 => self.scroll_pos + line,
            value if value == SB_PAGEUP.0 => self.scroll_pos - page,
            value if value == SB_PAGEDOWN.0 => self.scroll_pos + page,
            value if value == SB_TOP.0 => 0,
            value if value == SB_BOTTOM.0 => self.scroll_max,
            value if value == SB_THUMBTRACK.0 || value == SB_THUMBPOSITION.0 => {
                let mut info = SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_TRACKPOS,
                    ..Default::default()
                };
                if unsafe { GetScrollInfo(self.hwnd, SB_VERT, &mut info) }.is_ok() {
                    info.nTrackPos
                } else {
                    ((wparam.0 >> 16) & 0xffff) as i32
                }
            }
            _ => return,
        };
        self.scroll_to(target);
    }

    fn engine_group(engine: TranslationEngine) -> Option<EngineGroup> {
        match engine {
            TranslationEngine::EzTrans => Some(EngineGroup::EzTrans),
            TranslationEngine::DeepL => Some(EngineGroup::DeepL),
            TranslationEngine::Papago => Some(EngineGroup::Papago),
            TranslationEngine::Llm => Some(EngineGroup::Llm),
            TranslationEngine::Custom => Some(EngineGroup::Custom),
            TranslationEngine::Google => None,
        }
    }

    fn update_engine_controls(&self, engine: TranslationEngine) {
        let active = Self::engine_group(engine).map(|group| group as usize);
        let translation_tab_visible = self.current_tab == TAB_TRANSLATION;
        unsafe {
            for (idx, group) in self.engine_controls.iter().enumerate() {
                let visible = translation_tab_visible && active == Some(idx);
                for &h in group {
                    let _ = EnableWindow(h, visible);
                    let _ = ShowWindow(h, if visible { SW_SHOW } else { SW_HIDE });
                }
            }
        }
    }

    pub(super) fn refresh_language_combos(&self, engine: TranslationEngine) {
        unsafe {
            let src_combo = GetDlgItem(Some(self.hwnd), ctrl_id::TRANS_SOURCE_LANG as i32);
            let tgt_combo = GetDlgItem(Some(self.hwnd), ctrl_id::TRANS_TARGET_LANG as i32);
            let (Ok(src), Ok(tgt)) = (src_combo, tgt_combo) else {
                return;
            };

            let _ = SendMessageW(src, CB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
            for &lang in engine.supported_source_languages() {
                let w = to_wide(lang_utils::to_korean_name(lang));
                let _ = SendMessageW(
                    src,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(w.as_ptr() as isize)),
                );
            }
            let src_sel = match self.draft.borrow().translation.source_lang_index(engine) {
                Ok(index) => index,
                Err(error) => {
                    tracing::error!("번역 언어 설정 오류: {error}");
                    return;
                }
            };
            let _ = SendMessageW(src, CB_SETCURSEL, Some(WPARAM(src_sel)), Some(LPARAM(0)));

            let source = engine
                .supported_source_languages()
                .get(src_sel)
                .copied()
                .or_else(|| engine.supported_source_languages().first().copied());
            let Some(source) = source else {
                return;
            };
            let targets = engine.supported_targets_for(source);

            let _ = SendMessageW(tgt, CB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
            for &lang in &targets {
                let w = to_wide(lang_utils::to_korean_name(lang));
                let _ = SendMessageW(
                    tgt,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(w.as_ptr() as isize)),
                );
            }
            let configured_target = self.draft.borrow().translation.get_target_language().ok();
            let tgt_sel = configured_target
                .and_then(|target| targets.iter().position(|&language| language == target))
                .unwrap_or(0);
            let _ = SendMessageW(tgt, CB_SETCURSEL, Some(WPARAM(tgt_sel)), Some(LPARAM(0)));
        }
    }

    pub(super) fn apply_engine_state(&mut self, engine: TranslationEngine) {
        self.resize_translation_group(engine);
        self.update_engine_controls(engine);
        self.refresh_language_combos(engine);
        if self.current_tab == TAB_TRANSLATION {
            self.adjust_dialog_size_for_tab(TAB_TRANSLATION);
        }
    }

    fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            hotkeys::WM_HOTKEY_CAPTURED => {
                self.handle_hotkey_capture(wparam.0, lparam.0 as u32);
                Some(LRESULT(0))
            }
            WM_GETMINMAXINFO => {
                unsafe {
                    let mm = &mut *(lparam.0 as *mut MINMAXINFO);
                    let (min_width, min_height) = super::helpers::design_to_window_size(
                        self.hwnd,
                        Self::WIDTH,
                        Self::MIN_HEIGHT,
                    );
                    crate::window::set_min_track_size(mm, min_width, min_height);
                }
                Some(LRESULT(1))
            }
            WM_SIZE => {
                if wparam.0 != SIZE_MINIMIZED as usize {
                    self.layout_for_current_size();
                }
                None
            }
            WM_DRAWITEM => {
                unsafe {
                    let dis = &*(lparam.0 as *const DRAWITEMSTRUCT);
                    if dis.CtlType == ODT_BUTTON {
                        self.draw_color_button(dis);
                        return Some(LRESULT(1));
                    }
                }
                None
            }
            WM_VSCROLL => {
                self.handle_vertical_scroll(wparam);
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                if self.scroll_max > 0 {
                    let delta = ((wparam.0 >> 16) & 0xffff) as u16 as i16 as i32;
                    let lines = delta / WHEEL_DELTA as i32;
                    let step = crate::dpi::scale(72, crate::dpi::dpi_for_window(self.hwnd));
                    self.scroll_to(self.scroll_pos - lines * step);
                    Some(LRESULT(0))
                } else {
                    None
                }
            }
            WM_HSCROLL => {
                unsafe {
                    let code = (wparam.0 & 0xFFFF) as u32;
                    let trackbar_hwnd = HWND(lparam.0 as *mut _);

                    let id = GetDlgCtrlID(trackbar_hwnd) as u16;
                    let value = match super::trackbar_thumb_position(code, wparam.0) {
                        Some(value) => value,
                        None => match code {
                            TB_LINEUP | TB_LINEDOWN | TB_PAGEUP | TB_PAGEDOWN | TB_TOP
                            | TB_BOTTOM | TB_ENDTRACK => {
                                SendMessageW(
                                    trackbar_hwnd,
                                    TBM_GETPOS,
                                    Some(WPARAM(0)),
                                    Some(LPARAM(0)),
                                )
                                .0 as i32
                            }
                            _ => return Some(LRESULT(0)),
                        },
                    };

                    self.handle_trackbar(id, value);
                }
                Some(LRESULT(0))
            }
            WM_NOTIFY => {
                unsafe {
                    let nmhdr = &*(lparam.0 as *const NMHDR);
                    if nmhdr.code == TCN_SELCHANGE
                        && let Ok(tab_hwnd) =
                            GetDlgItem(Some(self.hwnd), ctrl_id::TAB_CONTROL as i32)
                    {
                        let sel =
                            SendMessageW(tab_hwnd, TCM_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0)))
                                .0 as usize;
                        self.switch_tab(sel);
                    }
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/settings/mod.rs"]
mod tests;

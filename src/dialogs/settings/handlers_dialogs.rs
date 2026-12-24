use windows_sys::Win32::{
    Graphics::Gdi::InvalidateRect, UI::Controls::*, UI::WindowsAndMessaging::*,
};

use super::handlers_input::sync_numeric_controls;
use super::model::{NumericSetting, SettingsChange, SettingsEditor};
use super::secret_format::format_deepl_key;
use super::{SettingsDialog, ctrl_id};
use crate::config::{ColorType, TextType};
use crate::dialogs::color::{ColorDialog, ColorDialogConfig};
use crate::dialogs::font::{FontDialog, FontDialogConfig, FontStyle};
use crate::translation::settings::TranslationSettingChange;
use crate::win32::to_wide;
type Result<T> = windows_core::Result<T>;

fn font_size_change(shown: i32, chosen: i32) -> Option<SettingsChange> {
    (shown != chosen).then_some(SettingsChange::Numeric {
        setting: NumericSetting::TextSize(ColorType::Primary),
        value: chosen,
    })
}

impl SettingsDialog {
    pub(super) fn toggle_secret_visibility(&self, checkbox_id: u16, secret_edit_id: u16) {
        let Ok(checkbox) = self.control(checkbox_id) else {
            return;
        };
        let Ok(secret_edit) = self.control(secret_edit_id) else {
            return;
        };
        unsafe {
            let visible = SendMessageW(checkbox, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
            let password_char = if visible { 0 } else { '●' as usize };
            let _ = SendMessageW(secret_edit, EM_SETPASSWORDCHAR, password_char, 0);
            let _ = InvalidateRect(secret_edit, std::ptr::null(), 1);
        }
    }

    pub(super) fn deepl_keys_add(&mut self) {
        let key = self.get_control_text(ctrl_id::DEEPL_KEY_ADD_EDIT);
        let key = key.trim().to_string();
        if key.is_empty() {
            return;
        }
        let tier = unsafe {
            let combo = GetDlgItem(self.hwnd, ctrl_id::DEEPL_KEY_TIER_COMBO as i32);
            if combo.is_null() {
                return;
            }
            match SendMessageW(combo, CB_GETCURSEL, 0, 0) {
                1 => crate::translation::DeepLApiTier::Pro,
                _ => crate::translation::DeepLApiTier::Free,
            }
        };
        match self.apply_translation_change(TranslationSettingChange::AddDeepLKey {
            tier,
            key: key.clone(),
        }) {
            Ok(true) => {}
            Ok(_) => return,
            Err(error) => {
                crate::dialogs::helpers::show_error_message(
                    self.hwnd,
                    "DeepL 키 유형 오류",
                    &error.to_string(),
                );
                return;
            }
        }
        unsafe {
            let listbox = GetDlgItem(self.hwnd, ctrl_id::DEEPL_KEYS_LIST as i32);
            if listbox.is_null() {
                return;
            }
            let key_wide = to_wide(&format_deepl_key(&key));
            let _ = SendMessageW(listbox, LB_ADDSTRING, 0, key_wide.as_ptr() as isize);
        }
        self.set_control_text(ctrl_id::DEEPL_KEY_ADD_EDIT, "");
    }

    pub(super) fn deepl_keys_remove(&mut self) {
        let sel = unsafe {
            let listbox = GetDlgItem(self.hwnd, ctrl_id::DEEPL_KEYS_LIST as i32);
            if listbox.is_null() {
                return;
            }
            let sel = SendMessageW(listbox, LB_GETCURSEL, 0, 0) as i32;
            if sel == LB_ERR {
                return;
            }
            let _ = SendMessageW(listbox, LB_DELETESTRING, sel as usize, 0);
            sel
        };
        let _ =
            self.apply_translation_change(TranslationSettingChange::RemoveDeepLKey(sel as usize));
    }

    pub(super) fn clear_translation_cache(&self) {
        let confirmed = unsafe {
            MessageBoxW(
                self.hwnd,
                crate::win32::to_wide("저장된 번역 캐시를 모두 지우시겠습니까?").as_ptr(),
                crate::win32::to_wide("캐시 비우기").as_ptr(),
                MB_ICONQUESTION | MB_YESNO,
            )
        };
        if confirmed != IDYES {
            return;
        }
        if let Some(actions) = &self.actions {
            actions.clear_translation_cache();
        }
    }

    pub(super) fn handle_update_button(&mut self) {
        if let Some(actions) = &self.actions {
            actions.press_update_button();
        }
    }

    pub(super) fn open_glossary_editor(&mut self) {
        let draft = self.draft.clone();
        let _ = crate::dialogs::glossary::GlossaryDialog::show(self.hwnd, draft);
    }

    pub(super) fn open_postprocess_editor(&mut self) {
        let draft = self.draft.clone();
        let _ = crate::dialogs::glossary::GlossaryDialog::show_postprocess(self.hwnd, draft);
    }

    pub(super) fn refresh_glossary_count(&self) {
        let count = self.draft.borrow().translation.llm.glossary.len();
        self.set_control_text(
            ctrl_id::LLM_GLOSSARY_COUNT_LABEL,
            &format!("사전 항목: {count}"),
        );
    }

    pub(super) fn refresh_postprocess_count(&self) {
        let count = self.draft.borrow().translation.postprocess_dictionary.len();
        self.set_control_text(
            ctrl_id::POSTPROCESS_COUNT_LABEL,
            &format!("후처리 사전: {count}"),
        );
    }

    pub(super) fn handle_color_button(
        &mut self,
        ctrl_id: u16,
        text_type: TextType,
        color_type: ColorType,
    ) {
        let initial = self.draft.borrow().get_text_color(text_type, color_type);
        self.show_live_color_dialog(ctrl_id, initial, true, move |argb| {
            SettingsChange::TextColor {
                text_type,
                color_type,
                argb,
            }
        });
    }

    pub(super) fn show_live_color_dialog<F>(
        &self,
        ctrl_id: u16,
        initial: u32,
        show_alpha: bool,
        make_change: F,
    ) where
        F: Fn(u32) -> SettingsChange + Copy + 'static,
    {
        let draft = self.draft.clone();
        let actions = self.actions.clone();
        let session = self.session.id();
        let settings_hwnd = self.hwnd;
        let preview_change = make_change;
        let had_unapplied_changes = self.has_unapplied_changes.get();

        let result = ColorDialog::show(
            self.hwnd,
            ColorDialogConfig {
                initial_color: initial,
                on_color_change: Some(Box::new(move |argb| {
                    let result =
                        SettingsEditor::apply(&mut draft.borrow_mut(), preview_change(argb));
                    if result.preview_refresh_required
                        && let Some(actions) = &actions
                    {
                        actions.preview_settings(session);
                    }
                    SettingsDialog::invalidate_color_button_for(settings_hwnd, ctrl_id);
                })),
                no_activate: false,
                show_alpha,
            },
        );

        let final_color = result.map_or(initial, |result| result.argb);
        self.apply_settings_change(make_change(final_color));
        self.has_unapplied_changes
            .set(had_unapplied_changes || (result.is_some() && final_color != initial));
        self.invalidate_color_button(ctrl_id);
    }

    pub(super) fn handle_font_button(&mut self, text_type: TextType) {
        let (face, style_bits, size) = {
            let cfg = self.draft.borrow();
            let style = cfg.get_text_style(text_type);
            (style.font_face.clone(), style.font_style, style.size)
        };

        let font_config = FontDialogConfig {
            initial_face: Some(face),
            initial_style: FontStyle::from_bits(style_bits),
            initial_point_size: size,
            no_activate: true,
        };

        if let Some(result) = FontDialog::show(self.hwnd, font_config) {
            self.apply_settings_change(SettingsChange::Font {
                text_type,
                face_name: result.face_name,
                style_bits: result.style.to_bits(),
            });
            if let Some(change) = font_size_change(size, result.point_size) {
                self.apply_settings_change(change);
                let config = self.draft.borrow().clone();
                sync_numeric_controls(self.hwnd, &config);
            }
        }
    }

    pub(super) fn browse_folder_with_title(&self, title: &str) -> Result<Option<String>> {
        crate::dialogs::file_dialog::pick_folder(self.hwnd, title)
            .map(|path| path.map(|p| p.to_string_lossy().into_owned()))
    }

    pub(super) fn show_file_dialog_error(&self, error: &windows_core::Error) {
        tracing::error!("설정 파일 대화상자 오류: {error}");
        let message = to_wide(&format!("파일 대화상자를 열 수 없습니다.\n{error}"));
        unsafe {
            let _ = MessageBoxW(
                self.hwnd,
                message.as_ptr(),
                crate::win32::to_wide("오류").as_ptr(),
                MB_ICONERROR,
            );
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/settings/handlers_dialogs.rs"]
mod tests;

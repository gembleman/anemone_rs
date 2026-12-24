use windows_sys::Win32::{UI::Controls::*, UI::WindowsAndMessaging::*};

use super::handlers::{
    numeric_binding_for_edit, numeric_binding_for_trackbar, numeric_setting_value,
};
use super::model::SettingsChange;
use super::{SettingsDialog, ctrl_id};
use crate::translation::settings::TranslationSettingChange;

impl SettingsDialog {
    pub(super) fn handle_trackbar(&mut self, id: u16, value: i32) {
        use ctrl_id::*;

        if id == LLM_TEMPERATURE_TRACKBAR {
            let _ = self
                .apply_translation_change(TranslationSettingChange::LlmTemperatureSlider(value));
            let temp = self.draft.borrow().translation.llm.temperature;
            self.set_control_text(LLM_TEMPERATURE_EDIT, &format!("{temp:.2}"));
            return;
        }

        let Some(binding) = numeric_binding_for_trackbar(id) else {
            return;
        };
        self.apply_settings_change(SettingsChange::Numeric {
            setting: binding.setting,
            value,
        });
        let actual = numeric_setting_value(&self.draft.borrow(), binding.setting);
        self.set_control_text(binding.edit_id, &actual.to_string());
    }

    pub(super) fn handle_combobox(&mut self, id: u16) {
        use ctrl_id::*;

        let sel = unsafe {
            let combo = GetDlgItem(self.hwnd, id as i32);
            if combo.is_null() {
                return;
            }
            SendMessageW(combo, CB_GETCURSEL, 0, 0) as usize
        };

        match id {
            TRANS_ENGINE => self.handle_trans_engine_combo(sel),
            CUSTOM_API_SELECT => self.handle_custom_api_select_combo(sel),
            TRANS_SOURCE_LANG => self.handle_trans_source_lang_combo(sel),
            TRANS_TARGET_LANG => self.handle_trans_target_lang_combo(sel),
            LLM_PROVIDER => self.handle_llm_provider_combo(sel),
            LLM_MODEL_EDIT => self.handle_llm_model_edit_combo(),
            LLM_REASONING_EFFORT => self.handle_llm_reasoning_effort_combo(sel),
            DEEPL_STRATEGY_COMBO => self.handle_deepl_strategy_combo(sel),
            _ => {}
        }
    }

    fn handle_trans_engine_combo(&mut self, sel: usize) {
        use crate::translation::TranslationEngine;
        let Some(engine) = TranslationEngine::from_u8(sel as u8) else {
            return;
        };
        if self
            .apply_translation_change(TranslationSettingChange::Engine(engine))
            .is_err()
        {
            return;
        }
        self.apply_engine_state(engine);
        if engine.requires_hook_session() && !crate::hook::session_active() {
            self.show_server_engine_hook_notice();
        }
    }

    fn handle_custom_api_select_combo(&mut self, sel: usize) {
        let custom_name = {
            let config = self.draft.borrow();
            if config.translation.custom_apis.is_empty() {
                None
            } else {
                config
                    .translation
                    .custom_apis
                    .get(sel)
                    .map(|api| api.name.clone())
            }
        };
        let Some(custom_name) = custom_name else {
            return;
        };
        let _ =
            self.apply_translation_change(TranslationSettingChange::SelectCustomApi(custom_name));
    }

    fn handle_trans_source_lang_combo(&mut self, sel: usize) {
        let Ok(engine) = self.draft.borrow().translation.get_engine() else {
            return;
        };
        if let Some(&language) = engine.supported_source_languages().get(sel)
            && self
                .apply_translation_change(TranslationSettingChange::SourceLanguage(language))
                .is_ok()
        {
            self.refresh_language_combos(engine);
        }
    }

    fn handle_trans_target_lang_combo(&mut self, sel: usize) {
        let Ok(engine) = self.draft.borrow().translation.get_engine() else {
            return;
        };
        let Ok(source) = self.draft.borrow().translation.get_source_language() else {
            return;
        };
        let targets = engine.supported_targets_for(source);
        if let Some(&language) = targets.get(sel) {
            let _ =
                self.apply_translation_change(TranslationSettingChange::TargetLanguage(language));
        }
    }

    fn handle_llm_provider_combo(&mut self, sel: usize) {
        use crate::translation::LlmProvider;
        let Some(provider) = LlmProvider::from_u8(sel as u8) else {
            return;
        };
        let _ = self.apply_translation_change(TranslationSettingChange::LlmProvider(provider));
        if let Err(error) = self.refresh_llm_provider_controls(provider) {
            tracing::warn!("LLM 제공자 설정 UI를 갱신할 수 없습니다: {error}");
        }
    }

    fn handle_llm_model_edit_combo(&mut self) {
        let model = self.get_control_text(ctrl_id::LLM_MODEL_EDIT);
        let _ = self.apply_translation_change(TranslationSettingChange::LlmModel(model));
    }

    fn handle_llm_reasoning_effort_combo(&mut self, sel: usize) {
        let effort = sel.checked_sub(1).and_then(|index| {
            crate::translation::llm::ReasoningEffort::ALL
                .get(index)
                .copied()
        });
        let _ = self.apply_translation_change(TranslationSettingChange::LlmReasoningEffort(effort));
    }

    fn handle_deepl_strategy_combo(&mut self, sel: usize) {
        let _ = self
            .apply_translation_change(TranslationSettingChange::DeepLStrategyRoundRobin(sel == 1));
    }

    fn show_server_engine_hook_notice(&self) {
        unsafe {
            let _ = MessageBoxW(
                self.hwnd,
                crate::win32::to_wide("서버 엔진은 게임 텍스트를 후킹해 번역하는 엔진입니다.\n먼저 메뉴의 '후킹 관리…'에서 게임을 후킹해 주세요.").as_ptr(),
                crate::win32::to_wide("서버 엔진").as_ptr(),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }

    pub(super) fn handle_edit_killfocus(&mut self, ctrl_id: u16) {
        let text = self.get_control_text(ctrl_id);
        if let Some(binding) = numeric_binding_for_edit(ctrl_id) {
            if let Ok(value) = text.trim().parse::<i32>() {
                self.apply_settings_change(SettingsChange::Numeric {
                    setting: binding.setting,
                    value,
                });
            }
            let actual = numeric_setting_value(&self.draft.borrow(), binding.setting);
            self.update_numeric_ui(binding.trackbar_id, binding.edit_id, actual);
            return;
        }

        use ctrl_id::*;
        let change = match ctrl_id {
            PAPAGO_ID_EDIT => TranslationSettingChange::PapagoClientId(text),
            PAPAGO_SECRET_EDIT => TranslationSettingChange::PapagoClientSecret(text),
            LOCAL_ENGINE_THREADS_EDIT => TranslationSettingChange::LocalEngineThreadsText(text),
            LLM_MODEL_EDIT => TranslationSettingChange::LlmModel(text),
            LLM_API_KEY_EDIT => TranslationSettingChange::LlmApiKey(text),
            LLM_SYSTEM_PROMPT_EDIT => TranslationSettingChange::LlmSystemPrompt(text),
            LLM_MAX_TOKENS_EDIT => TranslationSettingChange::LlmMaxTokensText(text),
            LLM_TEMPERATURE_EDIT => TranslationSettingChange::LlmTemperatureText(text),
            LLM_DEBOUNCE_EDIT => TranslationSettingChange::LlmDebounceText(text),
            _ => return,
        };
        if let Err(error) = self.apply_translation_change(change) {
            tracing::warn!("번역 설정 입력을 적용할 수 없습니다: {error}");
            match ctrl_id {
                LOCAL_ENGINE_THREADS_EDIT => {
                    let value = self.draft.borrow().translation.local_engine_threads;
                    self.set_control_text(ctrl_id, &value.to_string());
                }
                LLM_MAX_TOKENS_EDIT => {
                    let value = self.draft.borrow().translation.llm.max_tokens;
                    self.set_control_text(ctrl_id, &value.to_string());
                }
                LLM_TEMPERATURE_EDIT => {
                    let value = self.draft.borrow().translation.llm.temperature;
                    self.set_control_text(ctrl_id, &format!("{value:.2}"));
                }
                LLM_DEBOUNCE_EDIT => {
                    let value = self.draft.borrow().translation.llm.debounce_ms;
                    self.set_control_text(ctrl_id, &value.to_string());
                }
                _ => {}
            }
        } else if ctrl_id == LOCAL_ENGINE_THREADS_EDIT {
            let value = self.draft.borrow().translation.local_engine_threads;
            self.set_control_text(ctrl_id, &value.to_string());
        } else if ctrl_id == LLM_TEMPERATURE_EDIT {
            let value = self.draft.borrow().translation.llm.temperature;
            self.update_trackbar_pos(
                LLM_TEMPERATURE_TRACKBAR,
                crate::config::limits::llm_temperature_to_slider(value),
            );
            self.set_control_text(ctrl_id, &format!("{value:.2}"));
        }
    }

    fn update_trackbar_pos(&self, trackbar_id: u16, value: i32) {
        unsafe {
            let trackbar = GetDlgItem(self.hwnd, trackbar_id as i32);
            if !trackbar.is_null() {
                let _ = SendMessageW(trackbar, TBM_SETPOS, 1, value as isize);
            }
        }
    }

    fn update_numeric_ui(&self, trackbar_id: u16, edit_id: u16, value: i32) {
        self.update_trackbar_pos(trackbar_id, value);
        self.set_control_text(edit_id, &value.to_string());
    }
}

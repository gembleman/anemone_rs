use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

use super::helpers::combobox_add_item;
use crate::config::TranslationConfig;
use crate::translation::TranslationEngine;

pub(crate) const ENGINES: [TranslationEngine; 6] = [
    TranslationEngine::LocalEngine,
    TranslationEngine::Google,
    TranslationEngine::DeepL,
    TranslationEngine::Papago,
    TranslationEngine::Llm,
    TranslationEngine::Custom,
];

pub(crate) const CUSTOM_INDEX: usize = ENGINES.len() - 1;

pub(crate) fn populate_engine_combo(combo: HWND, config: &TranslationConfig) {
    for engine in &ENGINES[..CUSTOM_INDEX] {
        combobox_add_item(combo, engine.display_name());
    }
    if config.custom_apis.is_empty() {
        combobox_add_item(combo, &config.custom.name);
    } else {
        for api in &config.custom_apis {
            combobox_add_item(combo, &api.name);
        }
    }
    unsafe {
        let _ = SendMessageW(combo, CB_SETDROPPEDWIDTH, 220, 0);
    }
}

pub(crate) fn engine_from_index(index: usize) -> Option<TranslationEngine> {
    if index >= CUSTOM_INDEX {
        Some(TranslationEngine::Custom)
    } else {
        ENGINES.get(index).copied()
    }
}

pub(crate) fn index_from_engine(engine: TranslationEngine) -> Option<usize> {
    ENGINES.iter().position(|&candidate| candidate == engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_only_engine_is_not_in_non_overlay_dialogs() {
        assert!(!ENGINES.contains(&TranslationEngine::ServerEngine));
        assert_eq!(index_from_engine(TranslationEngine::ServerEngine), None);
    }

    #[test]
    fn every_custom_api_row_maps_to_custom_engine() {
        assert_eq!(
            engine_from_index(CUSTOM_INDEX),
            Some(TranslationEngine::Custom)
        );
        assert_eq!(
            engine_from_index(CUSTOM_INDEX + 3),
            Some(TranslationEngine::Custom)
        );
    }
}

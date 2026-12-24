use super::*;

#[test]
fn plain_string_fields_are_stored_verbatim_and_report_the_change() {
    let mut config = TranslationConfig::default();

    let changes = [
        TranslationSettingChange::PapagoClientId("client-id".into()),
        TranslationSettingChange::PapagoClientSecret("client-secret".into()),
        TranslationSettingChange::ServerEngineApiKey("token".into()),
        TranslationSettingChange::LlmApiKey("llm-key".into()),
        TranslationSettingChange::LlmSystemPrompt("system".into()),
    ];
    for change in changes {
        let result = TranslationSettingsEditor::apply(&mut config, change).unwrap();
        assert!(result);
    }

    assert_eq!(config.papago_client_id, "client-id");
    assert_eq!(config.papago_client_secret, "client-secret");
    assert_eq!(config.server_engine_api_key, "token");
    assert_eq!(config.llm.api_key, "llm-key");
    assert_eq!(config.llm.system_prompt, "system");
}

#[test]
fn local_engine_changes_are_stored() {
    let mut config = TranslationConfig::default();

    let result = TranslationSettingsEditor::apply(
        &mut config,
        TranslationSettingChange::LocalEnginePath("C:/engines/local_engine".into()),
    )
    .unwrap();
    assert!(result);
    assert_eq!(config.local_engine_path, "C:/engines/local_engine");

    let result = TranslationSettingsEditor::apply(
        &mut config,
        TranslationSettingChange::LocalEngineThreadsText("4".into()),
    )
    .unwrap();
    assert!(result);
    assert_eq!(config.local_engine_threads, 4);
}

#[test]
fn deepl_strategy_toggle_switches_between_round_robin_and_failover() {
    let mut config = TranslationConfig::default();

    let result = TranslationSettingsEditor::apply(
        &mut config,
        TranslationSettingChange::DeepLStrategyRoundRobin(true),
    )
    .unwrap();
    assert!(result);
    assert_eq!(config.deepl_strategy, "round-robin");

    let result = TranslationSettingsEditor::apply(
        &mut config,
        TranslationSettingChange::DeepLStrategyRoundRobin(false),
    )
    .unwrap();
    assert!(result);
    assert_eq!(config.deepl_strategy, "failover");
}

#[test]
fn llm_temperature_slider_clamps_and_stores_the_quantized_value() {
    let mut config = TranslationConfig::default();

    let result = TranslationSettingsEditor::apply(
        &mut config,
        TranslationSettingChange::LlmTemperatureSlider(999),
    )
    .unwrap();
    assert!(result);
    assert_eq!(config.llm.temperature, 2.0);
}

#[test]
fn llm_debounce_text_parses_and_clamps_like_max_tokens() {
    let mut config = TranslationConfig::default();

    let result = TranslationSettingsEditor::apply(
        &mut config,
        TranslationSettingChange::LlmDebounceText("50".into()),
    )
    .unwrap();
    assert!(result);
    assert_eq!(
        config.llm.debounce_ms,
        crate::config::limits::llm_debounce_ms(50)
    );
}

#[test]
fn source_language_change_rejects_a_language_the_engine_does_not_support() {
    let mut config = TranslationConfig {
        engine: "papago".into(),
        source_lang: "ko".into(),
        target_lang: "en".into(),
        ..TranslationConfig::default()
    };

    assert_eq!(
        TranslationSettingsEditor::apply(
            &mut config,
            TranslationSettingChange::SourceLanguage(Language::Por),
        ),
        Err(TranslationSettingsError::UnsupportedSourceLanguage)
    );
    assert_eq!(config.source_lang, "ko");
}

#[test]
fn source_language_change_renormalizes_the_target_when_the_pair_is_unsupported() {
    let mut config = TranslationConfig {
        engine: "papago".into(),
        source_lang: "ko".into(),
        target_lang: "it".into(),
        ..TranslationConfig::default()
    };

    let result = TranslationSettingsEditor::apply(
        &mut config,
        TranslationSettingChange::SourceLanguage(Language::Deu),
    )
    .unwrap();

    assert!(result);
    assert_eq!(config.source_lang, "de");
    assert_eq!(config.target_lang, "ko");
}

#[test]
fn target_language_change_rejects_a_language_the_pair_does_not_support() {
    let mut config = TranslationConfig {
        engine: "papago".into(),
        source_lang: "ko".into(),
        target_lang: "en".into(),
        ..TranslationConfig::default()
    };

    assert_eq!(
        TranslationSettingsEditor::apply(
            &mut config,
            TranslationSettingChange::TargetLanguage(Language::Por),
        ),
        Err(TranslationSettingsError::UnsupportedTargetLanguage)
    );
    assert_eq!(config.target_lang, "en");
}

#[test]
fn target_language_change_accepts_a_supported_pair() {
    let mut config = TranslationConfig {
        engine: "papago".into(),
        source_lang: "ko".into(),
        target_lang: "en".into(),
        ..TranslationConfig::default()
    };

    let result = TranslationSettingsEditor::apply(
        &mut config,
        TranslationSettingChange::TargetLanguage(Language::Jpn),
    )
    .unwrap();
    assert!(result);
    assert_eq!(config.target_lang, "ja");
}

#[test]
fn language_changes_report_invalid_current_config_when_the_engine_string_is_unparseable() {
    let mut config = TranslationConfig {
        engine: "not-a-real-engine".into(),
        ..TranslationConfig::default()
    };

    assert!(matches!(
        TranslationSettingsEditor::apply(
            &mut config,
            TranslationSettingChange::SourceLanguage(Language::Jpn),
        ),
        Err(TranslationSettingsError::InvalidCurrentConfig(_))
    ));
    assert!(matches!(
        TranslationSettingsEditor::apply(
            &mut config,
            TranslationSettingChange::TargetLanguage(Language::Kor),
        ),
        Err(TranslationSettingsError::InvalidCurrentConfig(_))
    ));
}

#[test]
fn llm_provider_change_reports_invalid_current_config_when_the_provider_string_is_unparseable() {
    let mut config = TranslationConfig::default();
    config.llm.provider = "not-a-real-provider".into();

    assert!(matches!(
        TranslationSettingsEditor::apply(
            &mut config,
            TranslationSettingChange::LlmProvider(LlmProvider::Anthropic),
        ),
        Err(TranslationSettingsError::InvalidCurrentConfig(_))
    ));
}

#[test]
fn selecting_a_missing_custom_api_reports_invalid_current_config() {
    let mut config = TranslationConfig {
        custom_api: "first".into(),
        custom_apis: vec![crate::config::CustomApiConfig {
            name: "first".into(),
            ..Default::default()
        }],
        ..TranslationConfig::default()
    };

    assert!(matches!(
        TranslationSettingsEditor::apply(
            &mut config,
            TranslationSettingChange::SelectCustomApi("missing".into()),
        ),
        Err(TranslationSettingsError::InvalidCurrentConfig(_))
    ));
}

use super::*;
use crate::translation::TranslationError;

#[cfg(server_private)]
#[path = "job_server.rs"]
mod server;

static CACHED_JOB_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn exclusive_job_cache() -> std::sync::MutexGuard<'static, ()> {
    crate::sync_util::lock_or_recover(&CACHED_JOB_TESTS)
}

#[test]
fn rejects_missing_credentials_without_exposing_values() {
    let mut config = TranslationConfig {
        engine: "deepl".into(),
        ..TranslationConfig::default()
    };
    config.deepl_api_key.clear();
    config.deepl_keys.clear();
    assert_eq!(
        PreparedJob::from_config(&config).err(),
        Some(TranslationConfigError::MissingCredential("DeepL API 키"))
    );
}

#[test]
fn from_config_cached_reuses_the_job_for_unchanged_config() {
    let _cache = exclusive_job_cache();
    let config = TranslationConfig {
        engine: "local_engine".into(),
        postprocess_dictionary: vec![PostprocessEntry {
            source: "foo".into(),
            target: "bar".into(),
        }],
        ..TranslationConfig::default()
    };
    let first = PreparedJob::from_config_cached(&config).unwrap();
    let second = PreparedJob::from_config_cached(&config).unwrap();
    assert!(
        Arc::ptr_eq(&first, &second),
        "같은 설정은 같은 PreparedJob 인스턴스를 재사용해야 합니다"
    );
    let id = first.engine().local_engine_cache_id("helper");
    assert_eq!(second.engine().local_engine_cache_id("helper"), id);
    assert_ne!(id, "local_engine:helper");
}

#[test]
fn from_config_cached_rebuilds_when_the_dictionary_changes() {
    let _cache = exclusive_job_cache();
    let mut config = TranslationConfig {
        engine: "local_engine".into(),
        ..TranslationConfig::default()
    };
    config.postprocess_dictionary = vec![PostprocessEntry {
        source: "A".into(),
        target: "B".into(),
    }];

    let with_dictionary_a = PreparedJob::from_config_cached(&config).unwrap();
    config.postprocess_dictionary = vec![PostprocessEntry {
        source: "C".into(),
        target: "D".into(),
    }];
    let with_dictionary_b = PreparedJob::from_config_cached(&config).unwrap();

    assert!(
        !Arc::ptr_eq(&with_dictionary_a, &with_dictionary_b),
        "사전이 바뀌면 새로 빌드해야 합니다"
    );
    assert_ne!(
        with_dictionary_a.engine().local_engine_cache_id("helper"),
        with_dictionary_b.engine().local_engine_cache_id("helper")
    );
}

#[test]
fn from_config_cached_rebuilds_when_llm_model_changes() {
    let _cache = exclusive_job_cache();
    let mut config = TranslationConfig {
        engine: "llm".into(),
        llm: crate::config::LlmConfig {
            model: "model-a".into(),
            api_key: "key".into(),
            ..crate::config::LlmConfig::default()
        },
        ..TranslationConfig::default()
    };

    let model_a = PreparedJob::from_config_cached(&config).unwrap();
    config.llm.model = "model-b".into();
    let model_b = PreparedJob::from_config_cached(&config).unwrap();

    assert!(!Arc::ptr_eq(&model_a, &model_b));
    assert!(
        model_a
            .engine()
            .cache_engine_id()
            .unwrap()
            .starts_with("llm:model-a:")
    );
    assert!(
        model_b
            .engine()
            .cache_engine_id()
            .unwrap()
            .starts_with("llm:model-b:")
    );
}

#[test]
fn local_engine_rejects_unsupported_language_pair() {
    let result = PreparedJob::with_engine_languages(
        &TranslationConfig::default(),
        TranslationEngine::LocalEngine,
        Language::Kor,
        Language::Jpn,
    );
    assert_eq!(
        result.err(),
        Some(TranslationConfigError::UnsupportedLanguagePair {
            engine: "local_engine"
        })
    );
}

#[test]
fn builds_deepl_credentials_from_the_effective_key_list() {
    let config = TranslationConfig {
        engine: "deepl".into(),
        deepl_keys: vec!["first".into(), "second".into()],
        ..TranslationConfig::default()
    };
    let spec = PreparedJob::from_config(&config).unwrap();
    assert_eq!(spec.engine().engine(), TranslationEngine::DeepL);
    assert!(
        matches!(spec.engine().kind(), PreparedEngineKind::DeepL { keys, .. }
            if keys.iter().map(String::as_str).eq(["first", "second"]))
    );
}

#[test]
fn runtime_llm_params_redact_api_key_from_debug_output() {
    let secret = "debug-output-must-not-contain-this-key";
    let config = TranslationConfig {
        engine: "llm".into(),
        llm: crate::config::LlmConfig {
            api_key: secret.into(),
            ..crate::config::LlmConfig::default()
        },
        ..TranslationConfig::default()
    };

    let job = PreparedJob::from_config(&config).unwrap();
    let job_debug = format!("{job:?}");
    assert!(!job_debug.contains(secret));
    assert!(job_debug.contains("Llm"));
    let PreparedEngineKind::Llm(params) = job.engine().kind() else {
        panic!("expected LLM credentials");
    };
    let debug = format!("{params:?}");

    assert!(!debug.contains(secret));
    assert!(debug.contains("[REDACTED]"));
}

#[test]
fn prepared_engine_exposes_capabilities_without_credentials() {
    let google = PreparedJob::google(Language::Jpn, Language::Kor).unwrap();
    assert!(!google.engine().is_blocking());
    assert_eq!(
        google.languages(),
        LanguagePair::new(Language::Jpn, Language::Kor)
    );

    let local_engine = PreparedJob::from_config(&TranslationConfig {
        engine: "local_engine".into(),
        local_engine_threads: 99,
        ..TranslationConfig::default()
    })
    .unwrap();
    assert!(local_engine.engine().is_blocking());
    assert_eq!(local_engine.engine().local_engine().unwrap().threads, 8);
}

#[test]
fn local_engine_job_carries_and_applies_its_own_postprocess_dictionary() {
    let mut config = TranslationConfig {
        engine: "local_engine".into(),
        ..TranslationConfig::default()
    };
    config.postprocess_dictionary = vec![crate::config::PostprocessEntry {
        source: "번역 전".into(),
        target: "번역 후".into(),
    }];
    let job = PreparedJob::from_config(&config).unwrap();

    assert_eq!(job.postprocess("번역 전 문장".into()), "번역 후 문장");

    config.postprocess_dictionary.clear();
    let without_dictionary = PreparedJob::from_config(&config).unwrap();
    assert_eq!(without_dictionary.postprocess("번역 전".into()), "번역 전");
    assert_ne!(
        job.engine().local_engine_cache_id("helper"),
        without_dictionary.engine().local_engine_cache_id("helper")
    );
    assert_eq!(
        without_dictionary.engine().local_engine_cache_id("helper"),
        "local_engine:helper"
    );
}

#[test]
fn editing_a_middle_dictionary_entry_rebuilds_the_job() {
    let _cache = exclusive_job_cache();
    let entry = |source: &str, target: &str| PostprocessEntry {
        source: source.into(),
        target: target.into(),
    };
    let mut config = TranslationConfig {
        engine: "local_engine".into(),
        postprocess_dictionary: vec![entry("a", "1"), entry("b", "2"), entry("c", "3")],
        ..TranslationConfig::default()
    };
    assert_eq!(
        PreparedJob::from_config_cached(&config)
            .unwrap()
            .postprocess("b".into()),
        "2"
    );

    config.postprocess_dictionary[1]
        .target
        .replace_range(.., "9");

    assert_eq!(
        PreparedJob::from_config_cached(&config)
            .unwrap()
            .postprocess("b".into()),
        "9"
    );
}

#[test]
fn relative_local_engine_path_resolves_from_the_executable_data_directory() {
    let config = TranslationConfig {
        engine: "local_engine".into(),
        local_engine_path: r"engines\local_engine".into(),
        ..TranslationConfig::default()
    };

    let job = PreparedJob::from_config(&config).unwrap();
    let process = job.engine().local_engine().unwrap();

    assert_eq!(
        process.folder,
        crate::runtime::data_dir()
            .join(r"engines\local_engine")
            .to_string_lossy()
    );
    assert_eq!(config.local_engine_path, r"engines\local_engine");
}

#[test]
fn builds_and_validates_custom_api_credentials() {
    let mut config = TranslationConfig {
        engine: "custom".into(),
        ..TranslationConfig::default()
    };
    config.custom.url = "https://example.com/translate".into();
    config.custom.api_key = "secret".into();
    config.custom.headers = r#"{"X-Source":"{source}"}"#.into();
    config.custom.request_template = r#"{"q":"{text}"}"#.into();
    let spec = PreparedJob::from_config(&config).unwrap();
    assert_eq!(spec.engine().engine(), TranslationEngine::Custom);
    assert!(matches!(
        spec.engine().kind(),
        PreparedEngineKind::Custom(_)
    ));

    config.custom.request_template = "invalid json".into();
    assert!(matches!(
        PreparedJob::from_config(&config),
        Err(TranslationConfigError::InvalidSetting(_))
    ));
}

#[test]
fn builds_credentials_from_the_selected_named_custom_api() {
    let primary = crate::config::CustomApiConfig {
        name: "primary".into(),
        url: "https://primary.example/translate".into(),
        ..Default::default()
    };
    let backup = crate::config::CustomApiConfig {
        name: "backup".into(),
        url: "https://backup.example/translate".into(),
        ..Default::default()
    };

    let config = TranslationConfig {
        engine: "custom".into(),
        custom_api: "backup".into(),
        custom_apis: vec![primary, backup],
        ..TranslationConfig::default()
    };
    let spec = PreparedJob::from_config(&config).unwrap();
    assert!(matches!(
        spec.engine().kind(),
        PreparedEngineKind::Custom(params)
            if params.url == "https://backup.example/translate"
    ));
}

#[test]
fn rejects_ambiguous_or_missing_named_custom_api_selection() {
    let first = crate::config::CustomApiConfig {
        name: "same".into(),
        url: "https://first.example/translate".into(),
        ..Default::default()
    };
    let mut second = first.clone();
    second.url = "https://second.example/translate".into();

    let mut config = TranslationConfig {
        engine: "custom".into(),
        custom_api: "same".into(),
        custom_apis: vec![first, second],
        ..TranslationConfig::default()
    };
    assert!(matches!(
        PreparedJob::from_config(&config),
        Err(TranslationConfigError::InvalidSetting(message)) if message.contains("중복")
    ));

    config.custom_apis[1].name = "other".into();
    config.custom_api = "missing".into();
    assert!(matches!(
        PreparedJob::from_config(&config),
        Err(TranslationConfigError::InvalidSetting(message)) if message.contains("찾을 수 없습니다")
    ));
}

#[test]
fn cloned_prepared_jobs_share_credentials_without_reallocating() {
    let mut config = TranslationConfig {
        engine: "llm".into(),
        ..TranslationConfig::default()
    };
    config.llm.api_key = "secret".repeat(32);
    config.llm.system_prompt = "prompt".repeat(256);

    let spec = PreparedJob::from_config(&config).unwrap();
    let prompt_ptr = match spec.engine().kind() {
        PreparedEngineKind::Llm(parameters) => parameters.system_prompt.as_ptr(),
        _ => panic!("expected LLM credentials"),
    };
    let cloned = spec.clone();
    let moved_ptr = match cloned.engine().kind() {
        PreparedEngineKind::Llm(parameters) => parameters.system_prompt.as_ptr(),
        _ => panic!("expected LLM credentials"),
    };

    assert_eq!(prompt_ptr, moved_ptr);
}

#[test]
fn validates_papago_pairs_from_the_ncloud_contract() {
    let config = TranslationConfig {
        papago_client_id: "id".into(),
        papago_client_secret: "secret".into(),
        ..TranslationConfig::default()
    };

    for (source, target) in [
        (Language::Kor, Language::Ita),
        (Language::Eng, Language::Deu),
        (Language::Jpn, Language::Vie),
    ] {
        assert!(
            PreparedJob::with_engine_languages(&config, TranslationEngine::Papago, source, target,)
                .is_ok()
        );
        assert!(
            PreparedJob::with_engine_languages(&config, TranslationEngine::Papago, target, source,)
                .is_ok()
        );
    }

    for (source, target) in [
        (Language::Deu, Language::Ita),
        (Language::Rus, Language::Spa),
        (Language::Eng, Language::Eng),
    ] {
        assert_eq!(
            PreparedJob::with_engine_languages(&config, TranslationEngine::Papago, source, target,)
                .err(),
            Some(TranslationConfigError::UnsupportedLanguagePair { engine: "papago" })
        );
    }
}

#[test]
fn papago_contract_contains_exactly_29_unordered_pairs() {
    let languages = TranslationEngine::Papago.supported_source_languages();
    let count = languages
        .iter()
        .enumerate()
        .flat_map(|(index, &source)| {
            languages[index + 1..]
                .iter()
                .copied()
                .map(move |target| (source, target))
        })
        .filter(|&(source, target)| TranslationEngine::Papago.supports_pair(source, target))
        .count();
    assert_eq!(count, 29);
}

#[test]
fn retries_anthropic_overload_status() {
    let error = TranslationError::Api {
        code: 529,
        message: "overloaded".into(),
        retry_after: None,
    };
    assert!(error.is_retryable());
}

#[test]
fn preserves_chinese_script_tags_and_papago_pair() {
    assert_eq!(
        crate::translation::lang_utils::from_code("zh-Hans"),
        Some(Language::ZhoHans)
    );
    assert_eq!(
        crate::translation::lang_utils::from_code("zh-TW"),
        Some(Language::ZhoHant)
    );
    assert_eq!(
        crate::translation::lang_utils::to_papago_code(Language::ZhoHant).unwrap(),
        "zh-TW"
    );

    let config = TranslationConfig {
        papago_client_id: "id".into(),
        papago_client_secret: "secret".into(),
        ..TranslationConfig::default()
    };
    assert!(
        PreparedJob::with_engine_languages(
            &config,
            TranslationEngine::Papago,
            Language::ZhoHans,
            Language::ZhoHant,
        )
        .is_ok()
    );
}

#[test]
fn job_spec_rejects_invalid_config_values() {
    let _cache = exclusive_job_cache();
    for config in [
        TranslationConfig {
            engine: "typo-engine".into(),
            ..TranslationConfig::default()
        },
        TranslationConfig {
            source_lang: "not-a-language".into(),
            ..TranslationConfig::default()
        },
        TranslationConfig {
            engine: "llm".into(),
            llm: crate::config::LlmConfig {
                provider: "typo-provider".into(),
                api_key: "key".into(),
                ..crate::config::LlmConfig::default()
            },
            ..TranslationConfig::default()
        },
    ] {
        assert!(matches!(
            PreparedJob::from_config(&config),
            Err(TranslationConfigError::InvalidSetting(_))
        ));
    }
}

fn engine_id_after(base: &TranslationConfig, change: impl Fn(&mut TranslationConfig)) -> String {
    let mut config = base.clone();
    change(&mut config);
    let job = PreparedJob::from_config_cached(&config).unwrap();
    job.engine().cache_engine_id().unwrap()
}

#[test]
fn every_llm_output_setting_changes_the_cache_id_and_the_api_key_does_not() {
    let base = TranslationConfig {
        engine: "llm".into(),
        llm: crate::config::LlmConfig {
            api_key: "first-key".into(),
            ..crate::config::LlmConfig::default()
        },
        ..TranslationConfig::default()
    };
    let changes: [fn(&mut crate::config::LlmConfig); 11] = [
        |llm| llm.provider = "anthropic".into(),
        |llm| llm.model = "another-model".into(),
        |llm| llm.base_url = "http://127.0.0.1:1".into(),
        |llm| llm.system_prompt = "another prompt".into(),
        |llm| llm.temperature += 0.1,
        |llm| llm.top_p -= 0.1,
        |llm| llm.frequency_penalty += 0.1,
        |llm| llm.presence_penalty += 0.1,
        |llm| llm.max_tokens += 1,
        |llm| {
            llm.reasoning_effort = Some(crate::translation::llm::ReasoningEffort::Low);
        },
        |llm| {
            llm.glossary.push(crate::config::LlmGlossaryEntry {
                source: "a".into(),
                target: "b".into(),
            });
        },
    ];

    let original = engine_id_after(&base, |_| {});
    for (index, change) in changes.into_iter().enumerate() {
        let changed = engine_id_after(&base, |config| change(&mut config.llm));
        assert_ne!(changed, original, "setting #{index}");
    }
    assert_eq!(
        engine_id_after(&base, |config| config.llm.api_key = "second-key".into()),
        original
    );
}

#[test]
fn every_custom_api_output_setting_changes_the_cache_id_and_secrets_stay_out() {
    let base = TranslationConfig {
        engine: "custom".into(),
        custom_api: "first".into(),
        custom_apis: vec![crate::config::CustomApiConfig {
            name: "first".into(),
            url: "http://127.0.0.1:1/translate".into(),
            api_key: "first-key".into(),
            headers: r#"{"x-token":"header-secret"}"#.into(),
            ..crate::config::CustomApiConfig::default()
        }],
        ..TranslationConfig::default()
    };
    let changes: [fn(&mut crate::config::CustomApiConfig); 4] = [
        |custom| custom.url = "http://127.0.0.1:2/translate".into(),
        |custom| custom.headers = "{}".into(),
        |custom| custom.request_template = r#"{"q":"{text}","v":2}"#.into(),
        |custom| custom.response_path = "another.path".into(),
    ];

    let original = engine_id_after(&base, |_| {});
    assert!(!original.contains("header-secret") && !original.contains("first-key"));
    for (index, change) in changes.into_iter().enumerate() {
        let changed = engine_id_after(&base, |config| change(&mut config.custom_apis[0]));
        assert_ne!(changed, original, "setting #{index}");
    }
    assert_eq!(
        engine_id_after(&base, |config| {
            config.custom_apis[0].api_key = "second-key".into();
        }),
        original
    );
}

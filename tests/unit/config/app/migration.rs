use super::*;

const OLD_NAMES: [&str; 5] = [
    "eztrans",
    "mys_translater",
    "\nmys_",
    "eztrans_dictionary_path",
    "eztrans_process_count",
];

fn old_config(main: &str, manual: &str, file: &str) -> String {
    format!(
        r#"
[translation]
engine = "{main}"
eztrans_dictionary_path = 'C:\old\JisJK.flat.bin'
eztrans_dll_path = 'C:\old\legacy.dll'
eztrans_ehnd_path = 'C:\old\Ehnd'
eztrans_dat_path = 'C:\old\Dat'
eztrans_process_count = 16
mys_translater_url = "https://server.example"
mys_translater_api_key = "legacy-server-token"

[[translation.eztrans_postprocess_dictionary]]
source = "before"
target = "after"

[translation.manual]
engine = "{manual}"
source_lang = "ja"
target_lang = "ko"

[translation.file]
engine = "{file}"
source_lang = "ja"
target_lang = "ko"
"#
    )
}

#[test]
fn old_engine_names_and_keys_load_without_quarantine_and_save_under_new_names() {
    let engines = [
        ("eztrans", "local_engine"),
        ("mys_translater", "server_engine"),
    ];
    for index in 0..engines.len() {
        let (main, expected_main) = engines[index];
        let (manual, expected_manual) = engines[(index + 1) % engines.len()];
        let (file, expected_file) = engines[(index + 2) % engines.len()];
        let root = unique_test_dir("old-names");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("config.toml");
        std::fs::write(&path, old_config(main, manual, file)).unwrap();

        let loaded = Config::load_or_default_from(&path);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        loaded.save_to_file(&path).unwrap();
        let persisted = std::fs::read_to_string(&path).unwrap();
        let reloaded = Config::load_from_file(&path).unwrap();

        for translation in [&loaded.translation, &reloaded.translation] {
            assert_eq!(translation.engine, expected_main);
            assert_eq!(translation.manual.as_ref().unwrap().engine, expected_manual);
            assert_eq!(translation.file.as_ref().unwrap().engine, expected_file);
            assert_eq!(translation.server_engine_url, "https://server.example");
            assert_eq!(translation.server_engine_api_key, "legacy-server-token");
            assert_eq!(translation.postprocess_dictionary.len(), 1);
            assert_eq!(translation.postprocess_dictionary[0].source, "before");
            assert_eq!(translation.postprocess_dictionary[0].target, "after");
        }
        for old in OLD_NAMES {
            assert!(!persisted.contains(old), "{old} 이름이 저장되었습니다");
        }
        assert!(persisted.contains("[[translation.postprocess_dictionary]]"));
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn new_keys_win_over_legacy_keys() {
    let loaded = Config::from_toml_str(
        r#"
[translation]
mys_translater_url = "https://old.example"
server_engine_url = "https://new.example"
mys_translater_api_key = "old-token"
server_engine_api_key = "new-token"
eztrans_postprocess_dictionary = [{ source = "old", target = "old" }]
postprocess_dictionary = [{ source = "new", target = "new" }]
"#,
    )
    .unwrap();

    assert_eq!(
        loaded.translation.server_engine_url,
        "https://new.example"
    );
    assert_eq!(loaded.translation.server_engine_api_key, "new-token");
    assert_eq!(loaded.translation.postprocess_dictionary.len(), 1);
    assert_eq!(loaded.translation.postprocess_dictionary[0].source, "new");
}

#[test]
fn named_custom_api_list_round_trips_and_selects_by_name() {
    let text = r#"
[translation]
engine = "custom"
custom_api = "backup"

[[translation.custom_apis]]
name = "primary"
url = "https://primary.example/translate"

[[translation.custom_apis]]
name = "backup"
url = "https://backup.example/translate"
request_template = '{"q":"{text}"}'
response_path = "result.text"
"#;

    let loaded = Config::from_toml_str(text).unwrap();
    assert_eq!(loaded.schema_version, CURRENT_SCHEMA_VERSION);
    assert_eq!(loaded.translation.custom_apis.len(), 2);
    assert_eq!(
        loaded.translation.active_custom_api().unwrap().url,
        "https://backup.example/translate"
    );

    let serialized = toml::to_string_pretty(&loaded).unwrap();
    assert!(serialized.contains("[[translation.custom_apis]]"));
    assert!(!serialized.contains("[translation.custom]\n"));
}

#[test]
fn legacy_single_custom_api_is_migrated_to_the_named_list() {
    let text = r#"
[translation]
engine = "custom"

[translation.custom]
url = "https://legacy.example/translate"
"#;

    let loaded = Config::from_toml_str(text).unwrap();
    assert_eq!(loaded.translation.custom_api, "Custom");
    assert_eq!(loaded.translation.custom_apis.len(), 1);
    assert_eq!(
        loaded.translation.active_custom_api().unwrap().url,
        "https://legacy.example/translate"
    );
}

fn unique_test_dir(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "anemone-config-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

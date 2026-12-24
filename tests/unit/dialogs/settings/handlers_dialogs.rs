use super::*;

#[test]
fn a_new_font_size_becomes_a_text_size_change() {
    assert!(matches!(
        font_size_change(20, 30),
        Some(SettingsChange::Numeric {
            setting: NumericSetting::TextSize(ColorType::Primary),
            value: 30,
        })
    ));
}

#[test]
fn an_unchanged_font_size_is_not_a_change() {
    assert!(font_size_change(20, 20).is_none());
}

#[test]
fn worker_results_survive_a_modal_child() {
    use crate::dialogs::host::HostedDialog;

    for msg in [
        crate::dialogs::settings::server_signup::WM_SERVER_SIGNUP_RESULT,
        crate::dialogs::settings::engine_panel::WM_SERVER_USAGE_RESULT,
        crate::dialogs::settings::local_engine_path::WM_LOCAL_ENGINE_PATH_RESULT,
    ] {
        assert!(SettingsDialog::can_defer(msg));
    }
}

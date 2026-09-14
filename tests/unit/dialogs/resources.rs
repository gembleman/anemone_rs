fn default_buttons(resource: &str) -> Vec<&str> {
    resource
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("DEFPUSHBUTTON"))
        .collect()
}

#[test]
fn enter_does_not_close_settings_or_cancel_progress() {
    assert!(default_buttons(include_str!("../../../resources/settings.rc")).is_empty());
    assert!(default_buttons(include_str!("../../../resources/file_trans_progress.rc")).is_empty());
}

#[test]
fn glossary_enter_adds_an_entry_instead_of_closing() {
    let buttons = default_buttons(include_str!("../../../resources/glossary.rc"));
    assert_eq!(buttons.len(), 1);
    assert!(buttons[0].contains("추가/수정"));
}

#[test]
fn hook_management_has_no_ambiguous_default_button() {
    assert!(default_buttons(include_str!("../../../resources/hook_find.rc")).is_empty());
}

use super::*;

fn state() -> ConfigState {
    ConfigState::new(Config::default())
}

#[test]
fn a_save_during_preview_sees_committed_values_only() {
    let mut state = state();
    let session = state.begin_session();
    session.draft().borrow_mut().translation_style.size = 30;

    state.change(|_| 7, |config, width| config.text_margin_x = width);

    assert_eq!(state.committed().text_margin_x, 7);
    assert_eq!(state.effective().text_margin_x, 7);
    assert_eq!(state.effective().translation_style.size, 30);
    assert_ne!(state.committed().translation_style.size, 30);
}

#[test]
fn reconciling_a_previewed_value_leaves_committed_untouched() {
    let mut state = state();
    state.change(|_| false, |config, value| config.magnetic_mode = value);
    let session = state.begin_session();
    session.draft().borrow_mut().magnetic_mode = true;

    assert!(!state.reconcile(|config| &mut config.magnetic_mode, true, false));

    assert!(!session.draft().borrow().magnetic_mode);
    assert!(!state.committed().magnetic_mode);
}

#[test]
fn reconciling_a_committed_value_reports_the_change() {
    let mut state = state();
    state.change(|_| true, |config, value| config.clipboard_watch = value);

    assert!(state.reconcile(|config| &mut config.clipboard_watch, true, false));
    assert!(!state.committed().clipboard_watch);
}

#[test]
fn only_the_current_session_can_end() {
    let mut state = state();
    let first = state.begin_session();
    let second = state.begin_session();

    assert!(!state.end_session(first.id()));
    assert!(state.is_current(second.id()));
    assert!(state.end_session(second.id()));
    assert!(state.current_session().is_none());
    assert!(!second.apply());
}

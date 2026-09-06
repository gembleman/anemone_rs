use super::*;

#[test]
fn hook_session_grays_out_clipboard_watch_without_clearing_its_check() {
    let flags = clipboard_watch_flag(true, true);
    assert_ne!(flags & MF_GRAYED, 0);
    assert_ne!(flags & MF_CHECKED, 0);

    let flags = clipboard_watch_flag(false, true);
    assert_ne!(flags & MF_GRAYED, 0);
    assert_eq!(flags & MF_CHECKED, 0);
}

#[test]
fn clipboard_watch_stays_clickable_without_a_hook_session() {
    assert_eq!(clipboard_watch_flag(true, false), checked_flag(true));
    assert_eq!(clipboard_watch_flag(false, false), checked_flag(false));
    assert_eq!(clipboard_watch_flag(true, false) & MF_GRAYED, 0);
}

#[test]
fn popup_returns_commands_without_notifying_owner() {
    let flags = popup_flags();
    assert_ne!(flags & TPM_RETURNCMD, 0);
    assert_ne!(flags & TPM_NONOTIFY, 0);
}

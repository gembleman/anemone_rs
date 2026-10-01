use super::*;

#[test]
fn deferred_entries_are_preserved_in_the_open_view_snapshot() {
    PENDING_BACKLOG_ENTRIES.with(|pending| {
        let mut pending = pending.borrow_mut();
        pending.clear();
        pending.push_back(LogEntry::new("first".into()).with_translation("첫째".into()));
        pending.push_back(LogEntry::new("second".into()).with_translation("둘째".into()));
    });

    let mut store = BacklogStore::new();
    assert!(drain_pending_entries(&mut store));
    let rendered = store
        .render(BacklogFilter::All, true)
        .into_iter()
        .map(|segment| segment.text)
        .collect::<String>();

    assert!(rendered.contains("first"));
    assert!(rendered.contains("첫째"));
    assert!(rendered.contains("second"));
    assert!(rendered.contains("둘째"));
    assert!(!drain_pending_entries(&mut store));
}

#[test]
fn backlog_minimum_width_keeps_the_bottom_groups_apart() {
    let filter_right = 10 + 250;
    let action_left = MIN_CLIENT_WIDTH - 220;
    let action_right = action_left + 210;

    assert!(filter_right < action_left);
    assert!(action_right <= MIN_CLIENT_WIDTH - 10);
    const {
        assert!(MIN_CLIENT_HEIGHT - 120 > 0);
    }
}

#[test]
fn backlog_only_follows_an_unselected_tail() {
    assert!(richedit::view_follows_tail(true, 20, 20, 20));
    assert!(!richedit::view_follows_tail(false, 20, 20, 20));
    assert!(!richedit::view_follows_tail(true, 10, 10, 20));
    assert!(!richedit::view_follows_tail(true, 10, 20, 20));
}

#[test]
fn backlog_selection_survives_prefix_removal() {
    assert_eq!(
        richedit::selection_after_prefix_removal(30, 40, 10, 90),
        (20, 30)
    );
    assert_eq!(
        richedit::selection_after_prefix_removal(5, 15, 10, 90),
        (0, 5)
    );
}

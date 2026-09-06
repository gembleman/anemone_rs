use super::advance_pause_session_counter;

#[test]
fn advance_pause_session_counter_issues_the_current_value_and_increments() {
    assert_eq!(advance_pause_session_counter(1), (1, 2));
    assert_eq!(advance_pause_session_counter(41), (41, 42));
}

#[test]
fn advance_pause_session_counter_never_issues_or_lands_on_zero() {
    assert_eq!(advance_pause_session_counter(u64::MAX), (u64::MAX, 1));
}

#[test]
fn advance_pause_session_counter_can_still_issue_zero_as_a_starting_value() {
    assert_eq!(advance_pause_session_counter(0), (0, 1));
}

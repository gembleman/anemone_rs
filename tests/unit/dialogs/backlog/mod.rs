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
        .map(|segment| segment.text)
        .collect::<String>();

    assert!(rendered.contains("first"));
    assert!(rendered.contains("첫째"));
    assert!(rendered.contains("second"));
    assert!(rendered.contains("둘째"));
    assert!(!drain_pending_entries(&mut store));
}

#[test]
fn backlog_minimum_width_keeps_the_bottom_controls_apart() {
    let row = actions::filter_row(MIN_CLIENT_WIDTH, |value| value);
    let filter_right = 10 + row.filter_width;
    let action_left = MIN_CLIENT_WIDTH - 220;
    let action_right = action_left + 210;

    assert!(filter_right <= action_left);
    assert!(action_right <= MIN_CLIENT_WIDTH - 10);
    for pair in row.controls.windows(2) {
        assert!(pair[0].0 + pair[0].1 <= pair[1].0, "{:?}", row.controls);
    }
    let last = row.controls[3];
    assert!(last.0 + last.1 <= filter_right);
    const {
        assert!(MIN_CLIENT_HEIGHT - 120 > 0);
    }
}

#[test]
fn eviction_drops_only_the_entries_that_left_the_store() {
    let mut lengths = VecDeque::from([3, 4, 5]);
    assert_eq!(evicted_prefix_length(&mut lengths, 3), 3);
    assert_eq!(lengths, [4, 5]);
    assert_eq!(evicted_prefix_length(&mut lengths, 3), 0);
    assert_eq!(evicted_prefix_length(&mut lengths, 0), 9);
    assert!(lengths.is_empty());
}

#[test]
fn richedit_positions_match_view_length_and_appends_go_to_the_end() {
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;
    use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, ES_MULTILINE, SendMessageW, WS_POPUP,
    };

    let library = crate::win32::to_wide("Msftedit.dll");
    let class = crate::win32::to_wide("RICHEDIT50W");
    unsafe {
        assert!(!LoadLibraryW(library.as_ptr()).is_null());
        let edit = CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP | ES_MULTILINE as u32,
            0,
            0,
            200,
            200,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!edit.is_null());

        let mut expected = 0;
        for text in ["[화자] ", "원문\r\n둘째 줄", "\r\n", "번역😀\n끝\r", "\r\n"] {
            let (start, end) = richedit::insert_at_end(edit, text);
            assert_eq!(start, expected, "{text:?}");
            expected += crate::app::backlog::view_length(text);
            assert_eq!(end, expected, "{text:?}");
            assert_eq!(richedit::richedit_length(edit), expected, "{text:?}");
            SendMessageW(edit, EM_SETSEL, 1, 1);
        }

        richedit::insert_at_end(edit, "tail");
        let (mut start, mut end) = (0u32, 0u32);
        SendMessageW(
            edit,
            EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        );
        assert_eq!(end as usize, expected + 4);
        DestroyWindow(edit);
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

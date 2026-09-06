use std::collections::VecDeque;

use super::state::{MAX_QUEUED_HOOK_TEXTS, QueuedHookText};
use super::{queue_hook_text, take_queued_hook_text};

fn sentence(text: &str) -> QueuedHookText {
    QueuedHookText {
        text: text.to_string(),
        full_string: true,
    }
}

fn fragment(text: &str) -> QueuedHookText {
    QueuedHookText {
        text: text.to_string(),
        full_string: false,
    }
}

#[test]
fn queued_sentences_leave_together_in_order() {
    let mut queue = VecDeque::new();
    assert_eq!(
        queue_hook_text(&mut queue, sentence("「お早う、我が花畑学園の生徒諸君！")),
        None
    );
    assert_eq!(
        queue_hook_text(&mut queue, sentence("ふふふ……みんな、")),
        None
    );

    assert_eq!(
        take_queued_hook_text(&mut queue).as_deref(),
        Some("「お早う、我が花畑学園の生徒諸君！\nふふふ……みんな、")
    );
    assert!(queue.is_empty());
    assert_eq!(take_queued_hook_text(&mut queue), None);
}

#[test]
fn queued_fragments_rejoin_without_a_line_break() {
    let mut queue = VecDeque::new();
    queue_hook_text(&mut queue, fragment("「お早う、我が花畑学園の生徒諸君！ふ"));
    queue_hook_text(&mut queue, fragment("ふふ…"));
    queue_hook_text(&mut queue, fragment("…みんな、"));

    assert_eq!(
        take_queued_hook_text(&mut queue).as_deref(),
        Some("「お早う、我が花畑学園の生徒諸君！ふふふ……みんな、")
    );
}

#[test]
fn an_overfull_queue_drops_its_oldest_sentence() {
    let mut queue = VecDeque::new();
    for index in 0..MAX_QUEUED_HOOK_TEXTS {
        assert_eq!(
            queue_hook_text(&mut queue, sentence(&index.to_string())),
            None
        );
    }

    assert_eq!(
        queue_hook_text(&mut queue, sentence("overflow")),
        Some(sentence("0"))
    );
    assert_eq!(queue.len(), MAX_QUEUED_HOOK_TEXTS);
    let joined = take_queued_hook_text(&mut queue).expect("대기열이 비어 있지 않다");
    assert!(joined.starts_with("1\n2\n"));
    assert!(joined.ends_with("\noverflow"));
}

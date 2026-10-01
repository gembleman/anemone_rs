use super::*;

fn entry(source: &str, target: &str) -> EzTransPostprocessEntry {
    EzTransPostprocessEntry {
        source: source.into(),
        target: target.into(),
    }
}

#[test]
fn replaces_longest_match_without_cascading() {
    let dictionary = [
        entry("아네모네", "Anemone"),
        entry("아네모네 씨", "아네모네 님"),
        entry("Anemone", "잘못된 재치환"),
    ];

    assert_eq!(
        apply_eztrans_dictionary("아네모네 씨와 아네모네".into(), &dictionary),
        "아네모네 님와 Anemone"
    );
}

#[test]
fn ignores_empty_sources_and_allows_deletion() {
    let dictionary = [entry("", "무시"), entry("삭제", "")];
    assert_eq!(
        apply_eztrans_dictionary("문구 삭제".into(), &dictionary),
        "문구 "
    );
}

#[test]
fn empty_source_in_the_middle_does_not_shift_pattern_indexes() {
    let dictionary = [entry("알파", "A"), entry("", "빈 항목"), entry("베타", "B")];
    assert_eq!(
        apply_eztrans_dictionary("알파 베타".into(), &dictionary),
        "A B"
    );
}

#[test]
fn prefers_longest_match_at_the_same_offset() {
    let dictionary = [entry("テスト", "테스트"), entry("テスト文", "테스트문")];
    assert_eq!(
        apply_eztrans_dictionary("テスト文です".into(), &dictionary),
        "테스트문です"
    );
}

#[test]
fn later_offset_wins_over_longer_match() {
    let dictionary = [entry("文", "문장"), entry("テスト文", "테스트문")];
    assert_eq!(
        apply_eztrans_dictionary("あテスト文".into(), &dictionary),
        "あ테스트문"
    );
}

#[test]
fn returns_the_original_buffer_when_nothing_matches() {
    let matcher = EzTransPostprocessMatcher::new(&[entry("치환", "결과")]).unwrap();
    let translated = String::from("그대로 유지할 😀 문장");
    let original_buffer = translated.as_ptr();
    let original_capacity = translated.capacity();

    let output = matcher.apply(translated);

    assert_eq!(output, "그대로 유지할 😀 문장");
    assert_eq!(output.as_ptr(), original_buffer);
    assert_eq!(output.capacity(), original_capacity);
}

#[test]
fn duplicate_sources_keep_dictionary_order() {
    let dictionary = [entry("같다", "첫째"), entry("같다", "둘째")];

    assert_eq!(
        apply_eztrans_dictionary("같다같다".into(), &dictionary),
        "첫째첫째"
    );
}

#[test]
fn prepared_matcher_agrees_with_dictionary_search() {
    let dictionary = [
        entry("", "무시"),
        entry("a", "가"),
        entry("ab", "😀"),
        entry("abc", ""),
        entry("ab", "둘째"),
        entry("b", "abc"),
        entry("가", "나"),
        entry("😀가", "끝"),
    ];
    let matcher = EzTransPostprocessMatcher::new(&dictionary).unwrap();
    let alphabet = ["a", "b", "c", "가", "😀"];

    for length in 0..=4 {
        for mut value in 0..alphabet.len().pow(length) {
            let mut text = String::new();
            for _ in 0..length {
                text.push_str(alphabet[value % alphabet.len()]);
                value /= alphabet.len();
            }
            let expected = dictionary_search(&text, &dictionary);
            assert_eq!(matcher.apply(text.clone()), expected, "{text:?}");
        }
    }
}

fn dictionary_search(text: &str, dictionary: &[EzTransPostprocessEntry]) -> String {
    let mut output = String::new();
    let mut remaining = text;
    loop {
        let next = dictionary
            .iter()
            .filter(|entry| !entry.source.is_empty())
            .filter_map(|entry| remaining.find(&entry.source).map(|offset| (offset, entry)))
            .min_by_key(|(offset, entry)| (*offset, std::cmp::Reverse(entry.source.len())));
        let Some((offset, entry)) = next else {
            output.push_str(remaining);
            return output;
        };
        output.push_str(&remaining[..offset]);
        output.push_str(&entry.target);
        remaining = &remaining[offset + entry.source.len()..];
    }
}

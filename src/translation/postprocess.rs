use aho_corasick::{AhoCorasick, MatchKind};

use crate::config::EzTransPostprocessEntry;

#[cfg(feature = "benchmark")]
pub use self::apply_eztrans_dictionary as benchmark_apply_eztrans_dictionary;

pub struct EzTransPostprocessMatcher {
    dictionary: Vec<EzTransPostprocessEntry>,
    automaton: AhoCorasick,
    pattern_to_entry: Vec<usize>,
}

impl EzTransPostprocessMatcher {
    pub fn new(dictionary: &[EzTransPostprocessEntry]) -> Option<Self> {
        let mut pattern_to_entry = Vec::new();
        let patterns = dictionary
            .iter()
            .enumerate()
            .filter(|(_, entry)| !entry.source.is_empty())
            .map(|(index, entry)| {
                pattern_to_entry.push(index);
                entry.source.as_str()
            })
            .collect::<Vec<_>>();
        if patterns.is_empty() {
            return None;
        }
        let automaton = AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .build(&patterns)
            .expect("빈 패턴은 제외했으므로 automaton 구성은 항상 성공한다");
        Some(Self {
            dictionary: dictionary.to_vec(),
            automaton,
            pattern_to_entry,
        })
    }

    pub fn apply(&self, translated: String) -> String {
        if translated.is_empty() {
            return translated;
        }

        let mut output = String::with_capacity(translated.len());
        let mut cursor = 0;

        while cursor < translated.len() {
            let remaining = &translated[cursor..];
            let Some(matched) = self.automaton.find(remaining) else {
                output.push_str(remaining);
                break;
            };
            let entry = &self.dictionary[self.pattern_to_entry[matched.pattern().as_usize()]];
            output.push_str(&remaining[..matched.start()]);
            output.push_str(&entry.target);
            cursor += matched.end();
        }

        output
    }
}

pub fn apply_eztrans_dictionary(
    translated: String,
    dictionary: &[EzTransPostprocessEntry],
) -> String {
    match EzTransPostprocessMatcher::new(dictionary) {
        Some(matcher) => matcher.apply(translated),
        None => translated,
    }
}

#[cfg(test)]
mod tests {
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
        let dictionary = [
            entry("알파", "A"),
            entry("", "빈 항목"),
            entry("베타", "B"),
        ];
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
}

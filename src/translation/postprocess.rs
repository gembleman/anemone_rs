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
        let automaton = match AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .build(&patterns)
        {
            Ok(automaton) => automaton,
            Err(error) => {
                tracing::warn!("EzTrans 후처리 automaton 구성 실패: {error}");
                return None;
            }
        };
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

#[cfg(any(test, feature = "benchmark"))]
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
#[path = "../../tests/unit/translation/postprocess.rs"]
mod tests;

use aho_corasick::{AhoCorasick, MatchKind};

use crate::config::PostprocessEntry;

#[cfg(feature = "benchmark")]
pub use self::apply_postprocess_dictionary as benchmark_apply_postprocess_dictionary;

pub struct PostprocessMatcher {
    replacements: Vec<String>,
    automaton: AhoCorasick,
}

impl PostprocessMatcher {
    pub fn new(dictionary: &[PostprocessEntry]) -> Option<Self> {
        let entries = dictionary
            .iter()
            .filter(|entry| !entry.source.is_empty())
            .collect::<Vec<_>>();
        if entries.is_empty() {
            return None;
        }
        let automaton = match AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .build(entries.iter().map(|entry| entry.source.as_str()))
        {
            Ok(automaton) => automaton,
            Err(error) => {
                tracing::warn!("로컬 엔진 후처리 automaton 구성 실패: {error}");
                return None;
            }
        };
        Some(Self {
            replacements: entries
                .into_iter()
                .map(|entry| entry.target.clone())
                .collect(),
            automaton,
        })
    }

    pub fn apply(&self, translated: String) -> String {
        let mut matches = self.automaton.find_iter(&translated);
        let Some(first) = matches.next() else {
            return translated;
        };

        let mut output = String::with_capacity(translated.len());
        let mut cursor = 0;

        for matched in std::iter::once(first).chain(matches) {
            output.push_str(&translated[cursor..matched.start()]);
            output.push_str(&self.replacements[matched.pattern().as_usize()]);
            cursor = matched.end();
        }
        output.push_str(&translated[cursor..]);

        output
    }
}

#[cfg(any(test, feature = "benchmark"))]
pub fn apply_postprocess_dictionary(translated: String, dictionary: &[PostprocessEntry]) -> String {
    match PostprocessMatcher::new(dictionary) {
        Some(matcher) => matcher.apply(translated),
        None => translated,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/translation/postprocess.rs"]
mod tests;

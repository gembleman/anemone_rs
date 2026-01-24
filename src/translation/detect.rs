use super::Language;

pub fn detect_language(text: &str) -> Option<Language> {
    if let Some(info) = whatlang::detect(text) {
        let lang = match info.lang() {
            whatlang::Lang::Jpn => Language::Japanese,
            whatlang::Lang::Kor => Language::Korean,
            whatlang::Lang::Eng => Language::English,
            whatlang::Lang::Cmn => Language::ChineseSimplified,
            _ => return detect_language_heuristic(text),
        };
        return Some(lang);
    }

    detect_language_heuristic(text)
}

pub fn detect_language_heuristic(text: &str) -> Option<Language> {
    let mut hiragana_katakana = 0;
    let mut hangul = 0;
    let mut cjk = 0;
    let mut latin = 0;
    let mut total = 0;

    for ch in text.chars() {
        if !ch.is_whitespace() && !ch.is_ascii_punctuation() {
            total += 1;

            match ch {
                '\u{3040}'..='\u{309F}' => hiragana_katakana += 1,
                '\u{30A0}'..='\u{30FF}' => hiragana_katakana += 1,
                '\u{FF65}'..='\u{FF9F}' => hiragana_katakana += 1,
                '\u{AC00}'..='\u{D7AF}' => hangul += 1,
                '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}' => hangul += 1,
                '\u{4E00}'..='\u{9FFF}' => cjk += 1,
                '\u{3400}'..='\u{4DBF}' => cjk += 1,
                'a'..='z' | 'A'..='Z' => latin += 1,
                _ => {}
            }
        }
    }

    if total == 0 {
        return None;
    }

    let threshold = total / 5;

    if hiragana_katakana > threshold {
        return Some(Language::Japanese);
    }

    if hangul > threshold {
        return Some(Language::Korean);
    }

    if cjk > threshold && hiragana_katakana == 0 && hangul == 0 {
        return Some(Language::ChineseSimplified);
    }

    if latin > total / 2 {
        return Some(Language::English);
    }

    None
}

pub fn is_source_language(text: &str, source_lang: Language) -> bool {
    if let Some(detected) = detect_language(text) {
        detected == source_lang
    } else {
        if let Some(detected) = detect_language_heuristic(text) {
            detected == source_lang
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_japanese() {
        let text = "こんにちは世界";
        assert_eq!(detect_language(text), Some(Language::Japanese));
    }

    #[test]
    fn test_detect_korean() {
        let text = "안녕하세요 세계";
        assert_eq!(detect_language(text), Some(Language::Korean));
    }

    #[test]
    fn test_detect_english() {
        let text = "Hello World";
        assert_eq!(detect_language(text), Some(Language::English));
    }

    #[test]
    fn test_detect_chinese() {
        let text = "你好世界";
        assert_eq!(detect_language(text), Some(Language::ChineseSimplified));
    }

    #[test]
    fn test_is_source_language() {
        assert!(is_source_language("こんにちは", Language::Japanese));
        assert!(!is_source_language("안녕하세요", Language::Japanese));
    }
}

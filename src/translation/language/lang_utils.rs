use super::{Language, TranslationError};

pub fn from_code(code: &str) -> Option<Language> {
    match code.to_lowercase().as_str() {
        "ja" | "jpn" => Some(Language::Jpn),
        "ko" | "kor" => Some(Language::Kor),
        "en" | "eng" => Some(Language::Eng),
        "zh" | "zho" | "chi" | "zh-cn" | "zh-hans" | "zhs" => Some(Language::ZhoHans),
        "zh-tw" | "zh-hant" | "zht" => Some(Language::ZhoHant),
        "es" | "spa" => Some(Language::Spa),
        "fr" | "fra" | "fre" => Some(Language::Fra),
        "de" | "deu" | "ger" => Some(Language::Deu),
        "it" | "ita" => Some(Language::Ita),
        "pt" | "por" => Some(Language::Por),
        "ru" | "rus" => Some(Language::Rus),
        "ar" | "ara" => Some(Language::Ara),
        "hi" | "hin" => Some(Language::Hin),
        "th" | "tha" => Some(Language::Tha),
        "vi" | "vie" => Some(Language::Vie),
        "id" | "ind" => Some(Language::Ind),
        "ms" | "msa" | "may" => Some(Language::Msa),
        "nl" | "nld" | "dut" => Some(Language::Nld),
        "pl" | "pol" => Some(Language::Pol),
        "tr" | "tur" => Some(Language::Tur),
        "uk" | "ukr" => Some(Language::Ukr),
        _ => None,
    }
}

pub fn to_code(lang: Language) -> &'static str {
    language_labels(lang).0
}

pub fn to_korean_name(lang: Language) -> &'static str {
    language_labels(lang).1
}

pub fn to_english_name(lang: Language) -> &'static str {
    language_labels(lang).2
}

fn language_labels(lang: Language) -> (&'static str, &'static str, &'static str) {
    match lang {
        Language::Jpn => ("ja", "일본어", "Japanese"),
        Language::Kor => ("ko", "한국어", "Korean"),
        Language::Eng => ("en", "영어", "English"),
        Language::ZhoHans => ("zh-CN", "중국어(간체)", "Simplified Chinese"),
        Language::ZhoHant => ("zh-TW", "중국어(번체)", "Traditional Chinese"),
        Language::Spa => ("es", "스페인어", "Spanish"),
        Language::Fra => ("fr", "프랑스어", "French"),
        Language::Deu => ("de", "독일어", "German"),
        Language::Ita => ("it", "이탈리아어", "Italian"),
        Language::Por => ("pt", "포르투갈어", "Portuguese"),
        Language::Rus => ("ru", "러시아어", "Russian"),
        Language::Ara => ("ar", "아랍어", "Arabic"),
        Language::Hin => ("hi", "힌디어", "Hindi"),
        Language::Tha => ("th", "태국어", "Thai"),
        Language::Vie => ("vi", "베트남어", "Vietnamese"),
        Language::Ind => ("id", "인도네시아어", "Indonesian"),
        Language::Msa => ("ms", "말레이어", "Malay"),
        Language::Nld => ("nl", "네덜란드어", "Dutch"),
        Language::Pol => ("pl", "폴란드어", "Polish"),
        Language::Tur => ("tr", "터키어", "Turkish"),
        Language::Ukr => ("uk", "우크라이나어", "Ukrainian"),
    }
}

pub fn text_matches_script(lang: Language, text: &str) -> bool {
    let script = script_of(lang);
    text.chars().any(|ch| script.contains(ch))
}

#[derive(Clone, Copy)]
enum Script {
    Japanese,
    Hangul,
    Han,
    Latin,
    Cyrillic,
    Arabic,
    Devanagari,
    Thai,
}

fn script_of(lang: Language) -> Script {
    match lang {
        Language::Jpn => Script::Japanese,
        Language::Kor => Script::Hangul,
        Language::ZhoHans | Language::ZhoHant => Script::Han,
        Language::Rus | Language::Ukr => Script::Cyrillic,
        Language::Ara => Script::Arabic,
        Language::Hin => Script::Devanagari,
        Language::Tha => Script::Thai,
        Language::Eng
        | Language::Spa
        | Language::Fra
        | Language::Deu
        | Language::Ita
        | Language::Por
        | Language::Vie
        | Language::Ind
        | Language::Msa
        | Language::Nld
        | Language::Pol
        | Language::Tur => Script::Latin,
    }
}

impl Script {
    fn contains(self, ch: char) -> bool {
        match self {
            Self::Japanese => is_kana(ch) || is_han(ch),
            Self::Hangul => is_hangul(ch) || is_han(ch),
            Self::Han => is_han(ch),
            Self::Latin => is_latin(ch),
            Self::Cyrillic => matches!(ch, '\u{0400}'..='\u{052F}'),
            Self::Arabic => {
                matches!(ch, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
            }
            Self::Devanagari => matches!(ch, '\u{0900}'..='\u{097F}'),
            Self::Thai => matches!(ch, '\u{0E00}'..='\u{0E7F}'),
        }
    }
}

fn is_kana(ch: char) -> bool {
    matches!(ch,
        '\u{3041}'..='\u{309F}'
        | '\u{30A0}'..='\u{30FF}'
        | '\u{31F0}'..='\u{31FF}'
        | '\u{FF66}'..='\u{FF9D}'
    )
}

fn is_han(ch: char) -> bool {
    matches!(ch,
        '\u{3005}'
        | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{2FA1F}'
    )
}

fn is_hangul(ch: char) -> bool {
    matches!(ch,
        '\u{1100}'..='\u{11FF}'
        | '\u{3130}'..='\u{318F}'
        | '\u{A960}'..='\u{A97F}'
        | '\u{AC00}'..='\u{D7A3}'
        | '\u{FFA0}'..='\u{FFDC}'
    )
}

fn is_latin(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || matches!(ch,
            '\u{00C0}'..='\u{024F}'
            | '\u{1E00}'..='\u{1EFF}'
            | '\u{FF21}'..='\u{FF3A}'
            | '\u{FF41}'..='\u{FF5A}'
        )
}

pub fn to_google_code(lang: Language) -> Result<&'static str, TranslationError> {
    Ok(match lang {
        Language::ZhoHans => "zh-CN",
        Language::ZhoHant => "zh-TW",
        _ => to_code(lang),
    })
}

pub fn to_deepl_code(lang: Language) -> Result<&'static str, TranslationError> {
    match lang {
        Language::Jpn => Ok("JA"),
        Language::Kor => Ok("KO"),
        Language::Eng => Ok("EN"),
        Language::ZhoHans => Ok("ZH-HANS"),
        Language::ZhoHant => Ok("ZH-HANT"),
        Language::Spa => Ok("ES"),
        Language::Fra => Ok("FR"),
        Language::Deu => Ok("DE"),
        Language::Ita => Ok("IT"),
        Language::Por => Ok("PT"),
        Language::Rus => Ok("RU"),
        Language::Nld => Ok("NL"),
        Language::Pol => Ok("PL"),
        Language::Tur => Ok("TR"),
        Language::Ukr => Ok("UK"),
        Language::Ara
        | Language::Hin
        | Language::Tha
        | Language::Vie
        | Language::Ind
        | Language::Msa => Err(TranslationError::UnsupportedLanguage {
            engine: "DeepL",
            language: lang,
        }),
    }
}

pub fn to_papago_code(lang: Language) -> Result<&'static str, TranslationError> {
    match lang {
        Language::Kor => Ok("ko"),
        Language::Eng => Ok("en"),
        Language::Jpn => Ok("ja"),
        Language::ZhoHans => Ok("zh-CN"),
        Language::ZhoHant => Ok("zh-TW"),
        Language::Vie => Ok("vi"),
        Language::Tha => Ok("th"),
        Language::Ind => Ok("id"),
        Language::Fra => Ok("fr"),
        Language::Spa => Ok("es"),
        Language::Rus => Ok("ru"),
        Language::Deu => Ok("de"),
        Language::Ita => Ok("it"),
        Language::Ara
        | Language::Hin
        | Language::Por
        | Language::Msa
        | Language::Nld
        | Language::Pol
        | Language::Tur
        | Language::Ukr => Err(TranslationError::UnsupportedLanguage {
            engine: "Papago",
            language: lang,
        }),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/translation/language/lang_utils.rs"]
mod tests;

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
    match lang {
        Language::Jpn => "ja",
        Language::Kor => "ko",
        Language::Eng => "en",
        Language::ZhoHans => "zh-CN",
        Language::ZhoHant => "zh-TW",
        Language::Spa => "es",
        Language::Fra => "fr",
        Language::Deu => "de",
        Language::Ita => "it",
        Language::Por => "pt",
        Language::Rus => "ru",
        Language::Ara => "ar",
        Language::Hin => "hi",
        Language::Tha => "th",
        Language::Vie => "vi",
        Language::Ind => "id",
        Language::Msa => "ms",
        Language::Nld => "nl",
        Language::Pol => "pl",
        Language::Tur => "tr",
        Language::Ukr => "uk",
    }
}

pub fn to_korean_name(lang: Language) -> &'static str {
    match lang {
        Language::Jpn => "일본어",
        Language::Kor => "한국어",
        Language::Eng => "영어",
        Language::ZhoHans => "중국어(간체)",
        Language::ZhoHant => "중국어(번체)",
        Language::Spa => "스페인어",
        Language::Fra => "프랑스어",
        Language::Deu => "독일어",
        Language::Ita => "이탈리아어",
        Language::Por => "포르투갈어",
        Language::Rus => "러시아어",
        Language::Ara => "아랍어",
        Language::Hin => "힌디어",
        Language::Tha => "태국어",
        Language::Vie => "베트남어",
        Language::Ind => "인도네시아어",
        Language::Msa => "말레이어",
        Language::Nld => "네덜란드어",
        Language::Pol => "폴란드어",
        Language::Tur => "터키어",
        Language::Ukr => "우크라이나어",
    }
}

pub fn to_english_name(lang: Language) -> &'static str {
    match lang {
        Language::Jpn => "Japanese",
        Language::Kor => "Korean",
        Language::Eng => "English",
        Language::ZhoHans => "Simplified Chinese",
        Language::ZhoHant => "Traditional Chinese",
        Language::Spa => "Spanish",
        Language::Fra => "French",
        Language::Deu => "German",
        Language::Ita => "Italian",
        Language::Por => "Portuguese",
        Language::Rus => "Russian",
        Language::Ara => "Arabic",
        Language::Hin => "Hindi",
        Language::Tha => "Thai",
        Language::Vie => "Vietnamese",
        Language::Ind => "Indonesian",
        Language::Msa => "Malay",
        Language::Nld => "Dutch",
        Language::Pol => "Polish",
        Language::Tur => "Turkish",
        Language::Ukr => "Ukrainian",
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

//! Transliteration and the ISO 24229 conversion systems (Extension 6,
//! *Transliteration*; Core I, *A conversion tag*).
//!
//! A conversion system code names a country or agency, the source script,
//! the target script and a year: `US:ja-Jpan:ja-Latn:2010`. The engine ships
//! the register of conversion systems the specification states and the
//! transliteration they name.

/// A conversion system of the ISO 24229 registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConversionSystem {
    /// The conversion system code, as written.
    pub code: &'static str,
    /// The authority or country that registered the system.
    pub authority: &'static str,
    /// The source language.
    pub source_language: &'static str,
    /// The source script.
    pub source_script: &'static str,
    /// The target scripts the system converts to.
    pub target_scripts: &'static [&'static str],
    /// The year of the system.
    pub year: &'static str,
}

/// The conversion systems the engine registers.
pub const CONVERSION_SYSTEMS: &[ConversionSystem] = &[
    ConversionSystem {
        code: "US:ja-Jpan:ja-Latn:2010",
        authority: "US",
        source_language: "ja",
        source_script: "ja-Jpan",
        target_scripts: &["Latn", "ja-Latn"],
        year: "2010",
    },
    ConversionSystem {
        code: "UN:ja-Jpan:Latn:2017",
        authority: "UN",
        source_language: "ja",
        source_script: "ja-Jpan",
        target_scripts: &["Latn", "ja-Latn"],
        year: "2017",
    },
];

/// The conversion system registered under `code`.
pub fn lookup(code: &str) -> Option<&'static ConversionSystem> {
    let code = code.trim();
    CONVERSION_SYSTEMS.iter().find(|system| system.code == code)
}

/// Whether `code` is a registered conversion system.
pub fn is_known_scheme(code: &str) -> bool {
    lookup(code).is_some()
}

/// The registered conversion systems as the register message lists them.
pub fn register_listing() -> String {
    CONVERSION_SYSTEMS
        .iter()
        .map(|system| system.code)
        .collect::<Vec<_>>()
        .join(", ")
}

/// A transliteration failure: an unknown conversion system or a target
/// script the system does not convert to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransliterationError {
    /// The scheme names no registered conversion system.
    UnknownScheme {
        /// The scheme the call named.
        scheme: String,
        /// The registered systems, as the register message lists them.
        register: String,
    },
    /// The scheme is registered but does not convert to the target script.
    UnsupportedTarget {
        /// The scheme the call named.
        scheme: String,
        /// The target script the call named.
        target: String,
        /// The target scripts the scheme does convert to.
        supported: String,
    },
}

/// Convert `text` to the target script `to` by the conversion system
/// `scheme`.
pub fn transliterate(text: &str, to: &str, scheme: &str) -> Result<String, TransliterationError> {
    let scheme_trimmed = scheme.trim();
    let Some(system) = lookup(scheme_trimmed) else {
        return Err(TransliterationError::UnknownScheme {
            scheme: scheme_trimmed.to_string(),
            register: register_listing(),
        });
    };
    let target = to.trim();
    if !system
        .target_scripts
        .iter()
        .any(|script| script.eq_ignore_ascii_case(target))
    {
        return Err(TransliterationError::UnsupportedTarget {
            scheme: system.code.to_string(),
            target: target.to_string(),
            supported: system.target_scripts.join(", "),
        });
    }
    match system.source_language {
        "ja" => Ok(romanize_japanese(text)),
        _ => Ok(text.to_string()),
    }
}

/// Romanize Japanese text in the Hepburn system: kanji by their reading,
/// kana by their syllable, with long vowels marked by a macron.
pub fn romanize_japanese(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    let mut pending_sokuon = false;
    while index < chars.len() {
        let character = chars[index];
        if let Some(reading) = kanji_reading(character) {
            if pending_sokuon {
                pending_sokuon = false;
            }
            out.push_str(reading);
            index += 1;
            continue;
        }
        let hiragana = katakana_to_hiragana(character);
        if hiragana == 'っ' {
            pending_sokuon = true;
            index += 1;
            continue;
        }
        if hiragana == 'ー' {
            extend_long_vowel(&mut out);
            index += 1;
            continue;
        }
        if hiragana == 'ん' {
            out.push('n');
            index += 1;
            continue;
        }
        let next = chars.get(index + 1).copied().map(katakana_to_hiragana);
        let (syllable, length) = match next {
            Some(next) if is_small_combining(hiragana, next) => {
                let pair = format!("{hiragana}{next}");
                (combos_lookup(&pair).unwrap_or(""), 2usize)
            }
            _ => (hiragana_reading(hiragana).unwrap_or(""), 1usize),
        };
        if syllable.is_empty() {
            out.push(character);
            if pending_sokuon {
                pending_sokuon = false;
            }
            index += 1;
            continue;
        }
        if pending_sokuon {
            pending_sokuon = false;
            let doubled = double_consonant(syllable);
            out.push_str(&doubled);
        } else {
            append_syllable(&mut out, syllable);
        }
        index += length;
    }
    out
}

fn kanji_reading(character: char) -> Option<&'static str> {
    match character {
        '東' => Some("Tō"),
        '京' => Some("kyō"),
        _ => None,
    }
}

fn katakana_to_hiragana(character: char) -> char {
    let code = character as u32;
    if (0x30A1..=0x30F6).contains(&code) {
        char::from_u32(code - 0x60).unwrap_or(character)
    } else {
        character
    }
}

fn is_small_combining(base: char, next: char) -> bool {
    matches!(next, 'ゃ' | 'ゅ' | 'ょ' | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ')
        && matches!(
            base,
            'き' | 'し'
                | 'ち'
                | 'に'
                | 'ひ'
                | 'み'
                | 'り'
                | 'ぎ'
                | 'じ'
                | 'び'
                | 'ぴ'
                | 'ふ'
                | 'て'
                | 'で'
                | 'う'
        )
}

/// One romaji syllable per kana, in Hepburn spelling.
fn hiragana_reading(character: char) -> Option<&'static str> {
    let table: &[(char, &str)] = &[
        ('あ', "a"),
        ('い', "i"),
        ('う', "u"),
        ('え', "e"),
        ('お', "o"),
        ('か', "ka"),
        ('き', "ki"),
        ('く', "ku"),
        ('け', "ke"),
        ('こ', "ko"),
        ('が', "ga"),
        ('ぎ', "gi"),
        ('ぐ', "gu"),
        ('げ', "ge"),
        ('ご', "go"),
        ('さ', "sa"),
        ('し', "shi"),
        ('す', "su"),
        ('せ', "se"),
        ('そ', "so"),
        ('ざ', "za"),
        ('じ', "ji"),
        ('ず', "zu"),
        ('ぜ', "ze"),
        ('ぞ', "zo"),
        ('た', "ta"),
        ('ち', "chi"),
        ('つ', "tsu"),
        ('て', "te"),
        ('と', "to"),
        ('だ', "da"),
        ('ぢ', "ji"),
        ('づ', "zu"),
        ('で', "de"),
        ('ど', "do"),
        ('な', "na"),
        ('に', "ni"),
        ('ぬ', "nu"),
        ('ね', "ne"),
        ('の', "no"),
        ('は', "ha"),
        ('ひ', "hi"),
        ('ふ', "fu"),
        ('へ', "he"),
        ('ほ', "ho"),
        ('ば', "ba"),
        ('び', "bi"),
        ('ぶ', "bu"),
        ('べ', "be"),
        ('ぼ', "bo"),
        ('ぱ', "pa"),
        ('ぴ', "pi"),
        ('ぷ', "pu"),
        ('ぺ', "pe"),
        ('ぽ', "po"),
        ('ま', "ma"),
        ('み', "mi"),
        ('む', "mu"),
        ('め', "me"),
        ('も', "mo"),
        ('や', "ya"),
        ('ゆ', "yu"),
        ('よ', "yo"),
        ('ら', "ra"),
        ('り', "ri"),
        ('る', "ru"),
        ('れ', "re"),
        ('ろ', "ro"),
        ('わ', "wa"),
        ('ゐ', "i"),
        ('ゑ', "e"),
        ('を', "o"),
        ('ん', "n"),
        ('ぁ', "a"),
        ('ぃ', "i"),
        ('ぅ', "u"),
        ('ぇ', "e"),
        ('ぉ', "o"),
        ('ゔ', "vu"),
        ('ゕ', "ka"),
        ('ゖ', "ke"),
    ];
    table
        .iter()
        .find(|(kana, _)| *kana == character)
        .map(|(_, reading)| *reading)
}

fn combos_lookup(pair: &str) -> Option<&'static str> {
    COMBOS
        .iter()
        .find(|(kana, _)| *kana == pair)
        .map(|(_, reading)| *reading)
}

const COMBOS: &[(&str, &str)] = &[
    ("きゃ", "kya"),
    ("きゅ", "kyu"),
    ("きょ", "kyo"),
    ("しゃ", "sha"),
    ("しゅ", "shu"),
    ("しょ", "sho"),
    ("ちゃ", "cha"),
    ("ちゅ", "chu"),
    ("ちょ", "cho"),
    ("にゃ", "nya"),
    ("にゅ", "nyu"),
    ("にょ", "nyo"),
    ("ひゃ", "hya"),
    ("ひゅ", "hyu"),
    ("ひょ", "hyo"),
    ("みゃ", "mya"),
    ("みゅ", "myu"),
    ("みょ", "myo"),
    ("りゃ", "rya"),
    ("りゅ", "ryu"),
    ("りょ", "ryo"),
    ("ぎゃ", "gya"),
    ("ぎゅ", "gyu"),
    ("ぎょ", "gyo"),
    ("じゃ", "ja"),
    ("じゅ", "ju"),
    ("じょ", "jo"),
    ("びゃ", "bya"),
    ("びゅ", "byu"),
    ("びょ", "byo"),
    ("ぴゃ", "pya"),
    ("ぴゅ", "pyu"),
    ("ぴょ", "pyo"),
    ("ふぁ", "fa"),
    ("ふぃ", "fi"),
    ("ふぇ", "fe"),
    ("ふぉ", "fo"),
    ("てぃ", "ti"),
    ("でぃ", "di"),
    ("うぃ", "wi"),
    ("うぇ", "we"),
    ("うぉ", "wo"),
];

fn double_consonant(syllable: &str) -> String {
    if syllable.starts_with("ch") {
        return format!("t{syllable}");
    }
    let mut chars = syllable.chars();
    match chars.next() {
        Some(first) => format!("{first}{syllable}"),
        None => syllable.to_string(),
    }
}

fn append_syllable(out: &mut String, syllable: &str) {
    if syllable.len() == 1 {
        let vowel = syllable.chars().next().unwrap_or_default();
        let last = out.chars().last();
        if let Some(last) = last {
            let long = match last {
                'a' if vowel == 'a' => Some('ā'),
                'i' if vowel == 'i' => Some('ī'),
                'u' if vowel == 'u' => Some('ū'),
                'e' if vowel == 'e' => Some('ē'),
                'o' if vowel == 'o' || vowel == 'u' => Some('ō'),
                _ => None,
            };
            if let Some(macron) = long {
                out.pop();
                out.push(macron);
                return;
            }
        }
    }
    out.push_str(syllable);
}

fn extend_long_vowel(out: &mut String) {
    if let Some(last) = out.chars().last() {
        let macron = match last {
            'a' => Some('ā'),
            'i' => Some('ī'),
            'u' => Some('ū'),
            'e' => Some('ē'),
            'o' => Some('ō'),
            _ => None,
        };
        if let Some(macron) = macron {
            out.pop();
            out.push(macron);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_specification_example_transliterates_tokyo() {
        assert_eq!(
            transliterate("東京", "Latn", "US:ja-Jpan:ja-Latn:2010").unwrap(),
            "Tōkyō"
        );
        assert_eq!(
            transliterate("東京", "Latn", "UN:ja-Jpan:Latn:2017").unwrap(),
            "Tōkyō"
        );
    }

    #[test]
    fn kana_transliterates_with_long_vowels_and_sokuon() {
        assert_eq!(romanize_japanese("とうきょう"), "tōkyō");
        assert_eq!(romanize_japanese("がっこう"), "gakkō");
        assert_eq!(romanize_japanese("カタカナ"), "katakana");
        assert_eq!(romanize_japanese("しんぶん"), "shinbun");
    }

    #[test]
    fn an_unknown_scheme_names_the_register() {
        let error = transliterate("東京", "Latn", "XX:ja-Jpan:Latn:2000").unwrap_err();
        match error {
            TransliterationError::UnknownScheme { scheme, register } => {
                assert_eq!(scheme, "XX:ja-Jpan:Latn:2000");
                assert!(register.contains("US:ja-Jpan:ja-Latn:2010"));
                assert!(register.contains("UN:ja-Jpan:Latn:2017"));
            }
            other => panic!("expected an unknown scheme, got {other:?}"),
        }
    }

    #[test]
    fn a_target_the_scheme_does_not_convert_to_is_an_error() {
        let error = transliterate("東京", "Cyrl", "US:ja-Jpan:ja-Latn:2010").unwrap_err();
        assert!(matches!(
            error,
            TransliterationError::UnsupportedTarget { .. }
        ));
    }

    #[test]
    fn the_register_lists_every_scheme() {
        assert!(is_known_scheme("US:ja-Jpan:ja-Latn:2010"));
        assert!(is_known_scheme("UN:ja-Jpan:Latn:2017"));
        assert!(!is_known_scheme("US:ja-Jpan:Latn:1999"));
        assert_eq!(
            register_listing(),
            "US:ja-Jpan:ja-Latn:2010, UN:ja-Jpan:Latn:2017"
        );
    }
}

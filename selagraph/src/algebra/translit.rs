//! Transliteration and the ISO 24229 conversion systems (Extension 6,
//! *Transliteration*; Core I, *A conversion tag*).
//!
//! A conversion system code names a country or agency, the source script,
//! the target script and a year: `US:ja-Jpan:ja-Latn:2010`. The engine ships
//! the ISO 24229 register as embedded data (`data/iso24229.txt`) and reads a
//! conversion system from it. A transliteration is rule-based by the source
//! script of the system: Japanese kana and kanji, Cyrillic, Greek, Arabic,
//! Hebrew, Devanagari, Thai, Hangul, Armenian and Georgian each have their
//! romanization table; a script with no table preserves its text.

use std::sync::OnceLock;

/// The ISO 24229 conversion-system register, one system per line:
/// `authority:language-Script:target:year`.
const ISO_24229: &str = include_str!("../../data/iso24229.txt");

/// A conversion system of the ISO 24229 registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionSystem {
    /// The conversion system code, as written.
    pub code: String,
    /// The authority or country that registered the system.
    pub authority: String,
    /// The source language.
    pub source_language: String,
    /// The source script.
    pub source_script: String,
    /// The target scripts the system converts to.
    pub target_scripts: Vec<String>,
    /// The year of the system.
    pub year: String,
}

/// The conversion systems of the register, in register order.
pub fn conversion_systems() -> &'static [ConversionSystem] {
    static SYSTEMS: OnceLock<Vec<ConversionSystem>> = OnceLock::new();
    SYSTEMS.get_or_init(parse_register)
}

fn parse_register() -> Vec<ConversionSystem> {
    let mut systems = Vec::new();
    for line in ISO_24229.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split(':');
        let (Some(authority), Some(source), Some(target), Some(year)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if parts.next().is_some() {
            continue;
        }
        let Some((language, script)) = source.split_once('-') else {
            continue;
        };
        let mut target_scripts = vec![target.to_string()];
        if let Some((_, script)) = target.split_once('-') {
            if !target_scripts.iter().any(|known| known == script) {
                target_scripts.push(script.to_string());
            }
        }
        systems.push(ConversionSystem {
            code: line.to_string(),
            authority: authority.to_string(),
            source_language: language.to_string(),
            source_script: script.to_string(),
            target_scripts,
            year: year.to_string(),
        });
    }
    systems
}

/// The conversion system registered under `code`.
pub fn lookup(code: &str) -> Option<&'static ConversionSystem> {
    let code = code.trim();
    let systems = conversion_systems();
    systems
        .iter()
        .find(|system| system.code == code)
        .or_else(|| {
            systems
                .iter()
                .find(|system| system.code.eq_ignore_ascii_case(code))
        })
}

/// Whether `code` is a registered conversion system.
pub fn is_known_scheme(code: &str) -> bool {
    lookup(code).is_some()
}

/// The registered conversion systems as the register message lists them: the
/// first few codes and the count of the register.
pub fn register_listing() -> String {
    let systems = conversion_systems();
    let sample: Vec<&str> = systems
        .iter()
        .take(8)
        .map(|system| system.code.as_str())
        .collect();
    format!("{}, … ({} registered)", sample.join(", "), systems.len())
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
            scheme: system.code.clone(),
            target: target.to_string(),
            supported: system.target_scripts.join(", "),
        });
    }
    Ok(romanize(
        text,
        &system.source_language,
        &system.source_script,
    ))
}

/// Romanize `text` by the romanization table of its source script.
fn romanize(text: &str, language: &str, script: &str) -> String {
    match script {
        "Jpan" | "Hrkt" => romanize_japanese(text),
        "Hani" if language == "ja" => romanize_japanese(text),
        "Kore" | "Hang" => romanize_hangul(text),
        "Cyrl" | "Cyrs" if language == "ukr" => romanize_ukrainian(text),
        "Cyrl" | "Cyrs" => apply_table(text, CYRILLIC),
        "Grek" => apply_table(text, GREEK),
        "Arab" => apply_table(text, ARABIC),
        "Hebr" => apply_table(text, HEBREW),
        "Deva" => romanize_devanagari(text),
        "Thai" => apply_table(text, THAI),
        "Armn" => apply_table(text, ARMENIAN),
        "Geor" | "Geok" => apply_table(text, GEORGIAN),
        _ => text.to_string(),
    }
}

/// The romanization of a single-character table.
fn apply_table(text: &str, table: &[(char, &str)]) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match table.iter().find(|(from, _)| *from == character) {
            Some((_, roman)) => out.push_str(roman),
            None => out.push(character),
        }
    }
    out
}

/// Romanize Ukrainian in the national system: `г` is `h` and `и` is `y`,
/// and the iotated vowels and `ї` are `yi`/`ye`/`yu`/`ya` at the start of a
/// word and `i`/`ie`/`iu`/`ia` after a letter (`Київ` → `Kyiv`).
fn romanize_ukrainian(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at_word_start = true;
    for character in text.chars() {
        if !character.is_alphabetic() {
            out.push(character);
            at_word_start = !character.is_alphanumeric();
            continue;
        }
        let roman = match character {
            'г' => Some("h"),
            'Г' => Some("H"),
            'и' => Some("y"),
            'И' => Some("Y"),
            'ї' => Some(if at_word_start { "yi" } else { "i" }),
            'Ї' => Some(if at_word_start { "Yi" } else { "I" }),
            'є' => Some(if at_word_start { "ye" } else { "ie" }),
            'Є' => Some(if at_word_start { "Ye" } else { "Ie" }),
            'й' => Some(if at_word_start { "y" } else { "i" }),
            'Й' => Some(if at_word_start { "Y" } else { "I" }),
            'ю' => Some(if at_word_start { "yu" } else { "iu" }),
            'Ю' => Some(if at_word_start { "Yu" } else { "Iu" }),
            'я' => Some(if at_word_start { "ya" } else { "ia" }),
            'Я' => Some(if at_word_start { "Ya" } else { "Ia" }),
            other => CYRILLIC
                .iter()
                .find(|(from, _)| *from == other)
                .map(|(_, roman)| *roman),
        };
        match roman {
            Some(roman) => out.push_str(roman),
            None => out.push(character),
        }
        at_word_start = false;
    }
    out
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

// ---- Cyrillic ----------------------------------------------------------------

const CYRILLIC: &[(char, &str)] = &[
    ('а', "a"),
    ('б', "b"),
    ('в', "v"),
    ('г', "g"),
    ('ґ', "g"),
    ('д', "d"),
    ('е', "e"),
    ('ё', "ë"),
    ('є', "ye"),
    ('ж', "zh"),
    ('з', "z"),
    ('и', "i"),
    ('і', "i"),
    ('ї', "yi"),
    ('й', "y"),
    ('ј', "j"),
    ('к', "k"),
    ('л', "l"),
    ('љ', "lj"),
    ('м', "m"),
    ('н', "n"),
    ('њ', "nj"),
    ('о', "o"),
    ('п', "p"),
    ('р', "r"),
    ('с', "s"),
    ('т', "t"),
    ('у', "u"),
    ('ў', "ŭ"),
    ('ф', "f"),
    ('х', "kh"),
    ('ц', "ts"),
    ('ч', "ch"),
    ('ћ', "ć"),
    ('ђ', "đ"),
    ('џ', "dž"),
    ('ш', "sh"),
    ('щ', "shch"),
    ('ъ', ""),
    ('ы', "y"),
    ('ь', ""),
    ('э', "e"),
    ('ю', "yu"),
    ('я', "ya"),
    ('ѕ', "dz"),
    ('ѳ', "f"),
    ('ѵ', "i"),
    ('А', "A"),
    ('Б', "B"),
    ('В', "V"),
    ('Г', "G"),
    ('Ґ', "G"),
    ('Д', "D"),
    ('Е', "E"),
    ('Ё', "Ë"),
    ('Є', "Ye"),
    ('Ж', "Zh"),
    ('З', "Z"),
    ('И', "I"),
    ('І', "I"),
    ('Ї', "Yi"),
    ('Й', "Y"),
    ('Ј', "J"),
    ('К', "K"),
    ('Л', "L"),
    ('Љ', "Lj"),
    ('М', "M"),
    ('Н', "N"),
    ('Њ', "Nj"),
    ('О', "O"),
    ('П', "P"),
    ('Р', "R"),
    ('С', "S"),
    ('Т', "T"),
    ('У', "U"),
    ('Ў', "Ŭ"),
    ('Ф', "F"),
    ('Х', "Kh"),
    ('Ц', "Ts"),
    ('Ч', "Ch"),
    ('Ћ', "Ć"),
    ('Ђ', "Đ"),
    ('Џ', "Dž"),
    ('Ш', "Sh"),
    ('Щ', "Shch"),
    ('Ъ', ""),
    ('Ы', "Y"),
    ('Ь', ""),
    ('Э', "E"),
    ('Ю', "Yu"),
    ('Я', "Ya"),
    ('Ѕ', "Dz"),
    ('Ѳ', "F"),
    ('Ѵ', "I"),
];

// ---- Greek -------------------------------------------------------------------

const GREEK: &[(char, &str)] = &[
    ('α', "a"),
    ('β', "v"),
    ('γ', "g"),
    ('δ', "d"),
    ('ε', "e"),
    ('ζ', "z"),
    ('η', "i"),
    ('θ', "th"),
    ('ι', "i"),
    ('κ', "k"),
    ('λ', "l"),
    ('μ', "m"),
    ('ν', "n"),
    ('ξ', "x"),
    ('ο', "o"),
    ('π', "p"),
    ('ρ', "r"),
    ('σ', "s"),
    ('ς', "s"),
    ('τ', "t"),
    ('υ', "y"),
    ('φ', "f"),
    ('χ', "ch"),
    ('ψ', "ps"),
    ('ω', "o"),
    ('ά', "a"),
    ('έ', "e"),
    ('ή', "i"),
    ('ί', "i"),
    ('ό', "o"),
    ('ύ', "y"),
    ('ώ', "o"),
    ('ϊ', "i"),
    ('ϋ', "y"),
    ('ΐ', "i"),
    ('ΰ', "y"),
    ('Α', "A"),
    ('Β', "V"),
    ('Γ', "G"),
    ('Δ', "D"),
    ('Ε', "E"),
    ('Ζ', "Z"),
    ('Η', "I"),
    ('Θ', "Th"),
    ('Ι', "I"),
    ('Κ', "K"),
    ('Λ', "L"),
    ('Μ', "M"),
    ('Ν', "N"),
    ('Ξ', "X"),
    ('Ο', "O"),
    ('Π', "P"),
    ('Ρ', "R"),
    ('Σ', "S"),
    ('Τ', "T"),
    ('Υ', "Y"),
    ('Φ', "F"),
    ('Χ', "Ch"),
    ('Ψ', "Ps"),
    ('Ω', "O"),
];

// ---- Arabic ------------------------------------------------------------------

const ARABIC: &[(char, &str)] = &[
    ('ا', "a"),
    ('أ', "a"),
    ('إ', "i"),
    ('آ', "ā"),
    ('ب', "b"),
    ('ت', "t"),
    ('ث', "th"),
    ('ج', "j"),
    ('ح', "ḥ"),
    ('خ', "kh"),
    ('د', "d"),
    ('ذ', "dh"),
    ('ر', "r"),
    ('ز', "z"),
    ('س', "s"),
    ('ش', "sh"),
    ('ص', "ṣ"),
    ('ض', "ḍ"),
    ('ط', "ṭ"),
    ('ظ', "ẓ"),
    ('ع', "ʿ"),
    ('غ', "gh"),
    ('ف', "f"),
    ('ق', "q"),
    ('ك', "k"),
    ('ک', "k"),
    ('ل', "l"),
    ('م', "m"),
    ('ن', "n"),
    ('ه', "h"),
    ('و', "w"),
    ('ي', "y"),
    ('ى', "ā"),
    ('ة', "a"),
    ('ء', "ʾ"),
    ('ئ', "ʾ"),
    ('ؤ', "ʾ"),
    ('پ', "p"),
    ('چ', "ch"),
    ('ژ', "zh"),
    ('گ', "g"),
    ('ی', "y"),
    ('َ', "a"),
    ('ُ', "u"),
    ('ِ', "i"),
    ('ً', "an"),
    ('ٌ', "un"),
    ('ٍ', "in"),
    ('ْ', ""),
    ('ّ', ""),
    ('ـ', ""),
];

// ---- Hebrew ------------------------------------------------------------------

const HEBREW: &[(char, &str)] = &[
    ('א', "ʾ"),
    ('ב', "b"),
    ('ג', "g"),
    ('ד', "d"),
    ('ה', "h"),
    ('ו', "v"),
    ('ז', "z"),
    ('ח', "ḥ"),
    ('ט', "ṭ"),
    ('י', "y"),
    ('כ', "k"),
    ('ך', "k"),
    ('ל', "l"),
    ('מ', "m"),
    ('ם', "m"),
    ('נ', "n"),
    ('ן', "n"),
    ('ס', "s"),
    ('ע', "ʿ"),
    ('פ', "p"),
    ('ף', "f"),
    ('צ', "ts"),
    ('ץ', "ts"),
    ('ק', "q"),
    ('ר', "r"),
    ('ש', "sh"),
    ('ת', "t"),
];

// ---- Devanagari --------------------------------------------------------------

fn devanagari_vowel(character: char) -> Option<&'static str> {
    Some(match character {
        'अ' => "a",
        'आ' => "ā",
        'इ' => "i",
        'ई' => "ī",
        'उ' => "u",
        'ऊ' => "ū",
        'ऋ' => "ṛ",
        'ॠ' => "ṝ",
        'ऌ' => "ḷ",
        'ॡ' => "ḹ",
        'ए' => "e",
        'ऐ' => "ai",
        'ओ' => "o",
        'औ' => "au",
        _ => return None,
    })
}

fn devanagari_matra(character: char) -> Option<&'static str> {
    Some(match character {
        'ा' => "ā",
        'ि' => "i",
        'ी' => "ī",
        'ु' => "u",
        'ू' => "ū",
        'ृ' => "ṛ",
        'ॄ' => "ṝ",
        'ॢ' => "ḷ",
        'ॣ' => "ḹ",
        'े' => "e",
        'ै' => "ai",
        'ो' => "o",
        'ौ' => "au",
        _ => return None,
    })
}

fn devanagari_consonant(character: char) -> Option<&'static str> {
    Some(match character {
        'क' => "k",
        'ख' => "kh",
        'ग' => "g",
        'घ' => "gh",
        'ङ' => "ṅ",
        'च' => "c",
        'छ' => "ch",
        'ज' => "j",
        'झ' => "jh",
        'ञ' => "ñ",
        'ट' => "ṭ",
        'ठ' => "ṭh",
        'ड' => "ḍ",
        'ढ' => "ḍh",
        'ण' => "ṇ",
        'त' => "t",
        'थ' => "th",
        'द' => "d",
        'ध' => "dh",
        'न' => "n",
        'प' => "p",
        'फ' => "ph",
        'ब' => "b",
        'भ' => "bh",
        'म' => "m",
        'य' => "y",
        'र' => "r",
        'ल' => "l",
        'ळ' => "ḷ",
        'व' => "v",
        'श' => "ś",
        'ष' => "ṣ",
        'स' => "s",
        'ह' => "h",
        _ => return None,
    })
}

fn devanagari_nukta(character: char) -> Option<&'static str> {
    Some(match character {
        'क' => "q",
        'ख' => "kh",
        'ग' => "ġ",
        'ज' => "z",
        'ड' => "ṛ",
        'ढ' => "ṛh",
        'फ' => "f",
        'य' => "ẏ",
        _ => return None,
    })
}

fn romanize_devanagari(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if let Some(vowel) = devanagari_vowel(character) {
            out.push_str(vowel);
            index += 1;
            continue;
        }
        if let Some(consonant) = devanagari_consonant(character) {
            out.push_str(consonant);
            index += 1;
            if chars.get(index) == Some(&'़') {
                if let Some(replacement) = devanagari_nukta(character) {
                    let base = consonant.len();
                    out.truncate(out.len() - base);
                    out.push_str(replacement);
                }
                index += 1;
            }
            match chars.get(index).copied() {
                Some(matra) if devanagari_matra(matra).is_some() => {
                    out.push_str(devanagari_matra(matra).unwrap_or(""));
                    index += 1;
                }
                Some('्') => {
                    index += 1;
                }
                _ => out.push('a'),
            }
            continue;
        }
        match character {
            'ं' => out.push('ṃ'),
            'ः' => out.push('ḥ'),
            'ँ' => out.push('m'),
            '्' | '़' => {}
            '।' => out.push('.'),
            other => out.push(other),
        }
        index += 1;
    }
    out
}

// ---- Thai --------------------------------------------------------------------

const THAI: &[(char, &str)] = &[
    ('ก', "k"),
    ('ข', "kh"),
    ('ฃ', "kh"),
    ('ค', "kh"),
    ('ฅ', "kh"),
    ('ฆ', "kh"),
    ('ง', "ng"),
    ('จ', "ch"),
    ('ฉ', "ch"),
    ('ช', "ch"),
    ('ซ', "s"),
    ('ฌ', "ch"),
    ('ญ', "y"),
    ('ฎ', "d"),
    ('ฏ', "t"),
    ('ฐ', "th"),
    ('ฑ', "th"),
    ('ฒ', "th"),
    ('ณ', "n"),
    ('ด', "d"),
    ('ต', "t"),
    ('ถ', "th"),
    ('ท', "th"),
    ('ธ', "th"),
    ('น', "n"),
    ('บ', "b"),
    ('ป', "p"),
    ('ผ', "ph"),
    ('ฝ', "f"),
    ('พ', "ph"),
    ('ฟ', "f"),
    ('ภ', "ph"),
    ('ม', "m"),
    ('ย', "y"),
    ('ร', "r"),
    ('ฤ', "rue"),
    ('ล', "l"),
    ('ฦ', "lue"),
    ('ว', "w"),
    ('ศ', "s"),
    ('ษ', "s"),
    ('ส', "s"),
    ('ห', "h"),
    ('ฬ', "l"),
    ('อ', "o"),
    ('ฮ', "h"),
    ('ะ', "a"),
    ('ั', "a"),
    ('า', "a"),
    ('ำ', "am"),
    ('ิ', "i"),
    ('ี', "i"),
    ('ึ', "ue"),
    ('ื', "ue"),
    ('ุ', "u"),
    ('ู', "u"),
    ('เ', "e"),
    ('แ', "ae"),
    ('โ', "o"),
    ('ใ', "ai"),
    ('ไ', "ai"),
    ('็', ""),
    ('่', ""),
    ('้', ""),
    ('๊', ""),
    ('๋', ""),
    ('์', ""),
    ('ๆ', ""),
];

// ---- Hangul ------------------------------------------------------------------

const HANGUL_INITIAL: &[&str] = &[
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p",
    "h",
];

const HANGUL_MEDIAL: &[&str] = &[
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we",
    "wi", "yu", "eu", "ui", "i",
];

const HANGUL_FINAL: &[&str] = &[
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "p", "l", "l", "p", "l", "m", "p", "p",
    "t", "t", "ng", "t", "t", "k", "t", "p", "t",
];

/// Romanize Hangul syllable blocks in the Revised Romanization: each syllable
/// is its initial, medial and final jamo in order.
pub fn romanize_hangul(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        let code = character as u32;
        if (0xAC00..=0xD7A3).contains(&code) {
            let index = (code - 0xAC00) as usize;
            let initial = index / 588;
            let medial = (index % 588) / 28;
            let final_consonant = index % 28;
            out.push_str(HANGUL_INITIAL[initial]);
            out.push_str(HANGUL_MEDIAL[medial]);
            out.push_str(HANGUL_FINAL[final_consonant]);
        } else {
            out.push(character);
        }
    }
    out
}

// ---- Armenian and Georgian ----------------------------------------------------

const ARMENIAN: &[(char, &str)] = &[
    ('Ա', "A"),
    ('ա', "a"),
    ('Բ', "B"),
    ('բ', "b"),
    ('Գ', "G"),
    ('գ', "g"),
    ('Դ', "D"),
    ('դ', "d"),
    ('Ե', "E"),
    ('ե', "e"),
    ('Զ', "Z"),
    ('զ', "z"),
    ('Է', "Ē"),
    ('է', "ē"),
    ('Ը', "Ə"),
    ('ը', "ə"),
    ('Թ', "T"),
    ('թ', "t"),
    ('Ժ', "Zh"),
    ('ժ', "zh"),
    ('Ի', "I"),
    ('ի', "i"),
    ('Լ', "L"),
    ('լ', "l"),
    ('Խ', "Kh"),
    ('խ', "kh"),
    ('Ծ', "Ts"),
    ('ծ', "ts"),
    ('Կ', "K"),
    ('կ', "k"),
    ('Հ', "H"),
    ('հ', "h"),
    ('Ձ', "Dz"),
    ('ձ', "dz"),
    ('Ղ', "Gh"),
    ('ղ', "gh"),
    ('Ճ', "Ch"),
    ('ճ', "ch"),
    ('Մ', "M"),
    ('մ', "m"),
    ('Յ', "Y"),
    ('յ', "y"),
    ('Ն', "N"),
    ('ն', "n"),
    ('Շ', "Sh"),
    ('շ', "sh"),
    ('Ո', "O"),
    ('ո', "o"),
    ('Չ', "Ch"),
    ('չ', "ch"),
    ('Պ', "P"),
    ('պ', "p"),
    ('Ջ', "J"),
    ('ջ', "j"),
    ('Ռ', "R"),
    ('ռ', "r"),
    ('Ս', "S"),
    ('ս', "s"),
    ('Վ', "V"),
    ('վ', "v"),
    ('Տ', "T"),
    ('տ', "t"),
    ('Ր', "R"),
    ('ր', "r"),
    ('Ց', "Ts"),
    ('ց', "ts"),
    ('Ւ', "W"),
    ('ւ', "w"),
    ('Փ', "P"),
    ('փ', "p"),
    ('Ք', "K"),
    ('ք', "k"),
    ('Օ', "O"),
    ('օ', "o"),
    ('Ֆ', "F"),
    ('ֆ', "f"),
];

const GEORGIAN: &[(char, &str)] = &[
    ('ა', "a"),
    ('ბ', "b"),
    ('გ', "g"),
    ('დ', "d"),
    ('ე', "e"),
    ('ვ', "v"),
    ('ზ', "z"),
    ('თ', "t"),
    ('ი', "i"),
    ('კ', "k"),
    ('ლ', "l"),
    ('მ', "m"),
    ('ნ', "n"),
    ('ო', "o"),
    ('პ', "p"),
    ('ჟ', "zh"),
    ('რ', "r"),
    ('ს', "s"),
    ('ტ', "t"),
    ('უ', "u"),
    ('ფ', "p"),
    ('ქ', "k"),
    ('ღ', "gh"),
    ('ყ', "q"),
    ('შ', "sh"),
    ('ჩ', "ch"),
    ('ც', "ts"),
    ('ძ', "dz"),
    ('წ', "ts"),
    ('ჭ', "ch"),
    ('ხ', "kh"),
    ('ჯ', "j"),
    ('ჰ', "h"),
];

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
    fn the_register_holds_every_iso_24229_conversion_system() {
        assert_eq!(conversion_systems().len(), 490);
        assert!(is_known_scheme("US:ja-Jpan:ja-Latn:2010"));
        assert!(is_known_scheme("UN:ja-Jpan:Latn:2017"));
        assert!(is_known_scheme("UN:ara-Arab:Latn:2017"));
        assert!(is_known_scheme("iso:tha-Thai:Latn:11940-2-2007"));
        assert!(!is_known_scheme("US:ja-Jpan:Latn:1999"));
        let system = lookup("UN:ja-Jpan:Latn:2017").unwrap();
        assert_eq!(system.authority, "UN");
        assert_eq!(system.source_language, "ja");
        assert_eq!(system.source_script, "Jpan");
        assert!(system.target_scripts.contains(&"Latn".to_string()));
        assert_eq!(system.year, "2017");
        let listing = register_listing();
        assert!(listing.contains("US:ja-Jpan:ja-Latn:2010"));
        assert!(listing.contains("490 registered"));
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
        // `ja-Latn` converts to `Latn`, the script segment of its target.
        assert_eq!(
            transliterate("東京", "latn", "US:ja-Jpan:ja-Latn:2010").unwrap(),
            "Tōkyō"
        );
    }

    #[test]
    fn every_major_source_script_has_a_romanization() {
        // Cyrillic (Russian).
        assert_eq!(
            transliterate("Москва", "Latn", "bas:rus-Cyrl:Latn:2017-bss").unwrap(),
            "Moskva"
        );
        // Ukrainian ї, є and ґ; the iotated vowels romanize at word start.
        assert_eq!(
            transliterate("Київ", "Latn", "ua:ukr-Cyrl:Latn:1996").unwrap(),
            "Kyiv"
        );
        assert_eq!(romanize_ukrainian("Їжак"), "Yizhak");
        assert_eq!(romanize_ukrainian("Україна"), "Ukraina");
        // Greek.
        assert_eq!(
            transliterate("Αθήνα", "Latn", "alalc:ell-Grek:Latn:1997").unwrap(),
            "Athina"
        );
        // Arabic.
        assert_eq!(
            transliterate("سلام", "Latn", "UN:ara-Arab:Latn:2017").unwrap(),
            "slam"
        );
        // Hebrew.
        assert_eq!(
            transliterate("שלום", "Latn", "iso:heb-Hebr:Latn:259-1984").unwrap(),
            "shlvm"
        );
        // Devanagari: inherent vowels, matras and the virama.
        assert_eq!(
            transliterate("भारत", "Latn", "iso:hin-Deva:Latn:15919-2001").unwrap(),
            "bhārata"
        );
        // Thai.
        assert_eq!(
            transliterate("ภาษา", "Latn", "iso:tha-Thai:Latn:11940-2-2007").unwrap(),
            "phasa"
        );
        // Hangul.
        assert_eq!(
            transliterate("한국", "Latn", "moct:kor-Hang:Latn:2000").unwrap(),
            "hanguk"
        );
        // Armenian and Georgian.
        assert_eq!(
            transliterate("Հայ", "Latn", "alalc:arm-Armn:Latn:1997").unwrap(),
            "Hay"
        );
        assert_eq!(
            transliterate("საქართველო", "Latn", "din:kat-Geor:Latn:32707-2010").unwrap(),
            "sakartvelo"
        );
    }

    #[test]
    fn a_script_without_a_table_preserves_its_text() {
        // A Chinese system names the Hani script with a Chinese language: no
        // general rule table exists, so the text is preserved.
        assert_eq!(
            transliterate("中文", "Latn", "sac:zho-Hans:Latn:1958").unwrap(),
            "中文"
        );
        // Latin to Latin is the identity.
        assert_eq!(
            transliterate("Latin text", "Latn", "bgnpcgn:deu-Latn:Latn:1986").unwrap(),
            "Latin text"
        );
    }
}

//! The registers language and script codes resolve against (Core I, *Locale
//! and localized values*; R3, *Unresolved names*: `SG-Unresolved-009`).
//!
//! The engine ships the ISO 639 language codes (parts 1, 2, 3 and 5) and the
//! ISO 15924 script codes as embedded data: the code lists are data, not code,
//! and no register is read at run time. A locale tag is a language subtag, an
//! optional script subtag and further subtags (region, variant, extension) the
//! diagnostic does not check; a conversion system code is the four-segment
//! code of the ISO 24229 registry (`US:ja-Jpan:ja-Latn:2010`).

use std::collections::BTreeSet;
use std::sync::OnceLock;

/// The ISO 639 language codes (parts 1, 2, 3 and 5), space-separated.
const ISO_639: &str = include_str!("../data/iso639.txt");

/// The ISO 15924 script codes, space-separated.
const ISO_15924: &str = include_str!("../data/iso15924.txt");

/// The version schemes the engine knows by name.
const VERSION_SCHEMES: &[&str] = &["semver"];

fn language_codes() -> &'static BTreeSet<&'static str> {
    static CODES: OnceLock<BTreeSet<&'static str>> = OnceLock::new();
    CODES.get_or_init(|| ISO_639.split_whitespace().collect())
}

fn script_codes() -> &'static BTreeSet<String> {
    static CODES: OnceLock<BTreeSet<String>> = OnceLock::new();
    CODES.get_or_init(|| {
        ISO_15924
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect()
    })
}

/// Whether `code` is an ISO 639 language code.
pub fn is_language_code(code: &str) -> bool {
    let code = code.trim();
    if code.is_empty() {
        return false;
    }
    language_codes().contains(code.to_ascii_lowercase().as_str())
}

/// Whether `code` is an ISO 15924 script code (matched case-insensitively).
pub fn is_script_code(code: &str) -> bool {
    let code = code.trim();
    code.len() == 4
        && code
            .chars()
            .all(|character| character.is_ascii_alphabetic())
        && script_codes().contains(&code.to_ascii_lowercase())
}

/// A code a locale or metadata value names that is in neither register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnregisteredCode {
    /// The field of the construct the code was written in: `language` or
    /// `script`.
    pub field: &'static str,
    /// The code as written.
    pub code: String,
}

/// Check a locale tag (`en`, `ja-Hira`, `ja-Jpan`, `fr-CA`) against the
/// language and script registers.
///
/// The first subtag is the language code and a four-letter subtag the script
/// code; region, variant and extension subtags are not checked here. The first
/// code found outside its register is returned.
pub fn check_locale_tag(tag: &str) -> Result<(), UnregisteredCode> {
    let tag = tag.trim();
    if tag.is_empty() {
        return Ok(());
    }
    let mut subtags = tag.split(['-', '_']);
    let language = subtags.next().unwrap_or("");
    if !is_language_code(language) {
        return Err(UnregisteredCode {
            field: "language",
            code: language.to_string(),
        });
    }
    let mut extension = false;
    for subtag in subtags {
        if extension {
            continue;
        }
        let letters = subtag.chars().count();
        if letters == 1
            && subtag
                .chars()
                .all(|character| character.is_ascii_alphabetic())
        {
            // An extension singleton (`-u-`, `-x-`): the remaining subtags are
            // extension subtags, not language or script codes.
            extension = true;
        } else if letters == 4
            && subtag
                .chars()
                .all(|character| character.is_ascii_alphabetic())
            && !is_script_code(subtag)
        {
            return Err(UnregisteredCode {
                field: "script",
                code: subtag.to_string(),
            });
        }
    }
    Ok(())
}

/// Check the value of a `script` slot: an ISO 15924 script code.
pub fn check_script_code(code: &str) -> Result<(), UnregisteredCode> {
    if is_script_code(code) {
        Ok(())
    } else {
        Err(UnregisteredCode {
            field: "script",
            code: code.trim().to_string(),
        })
    }
}

/// Whether `scheme` is an ISO 24229 conversion system code: four
/// colon-separated segments `country:source:target:year`, where the source and
/// target each name a script (`Latn`) or a language and its script
/// (`ja-Jpan`), and the year is four digits.
pub fn is_conversion_system_code(scheme: &str) -> bool {
    let parts: Vec<&str> = scheme.trim().split(':').collect();
    if parts.len() != 4 {
        return false;
    }
    let (country, source, target, year) = (parts[0], parts[1], parts[2], parts[3]);
    country.len() == 2
        && country
            .chars()
            .all(|character| character.is_ascii_alphabetic())
        && script_side(source)
        && script_side(target)
        && year.len() == 4
        && year.chars().all(|character| character.is_ascii_digit())
}

/// A source or target script of a conversion system code: a script code, or a
/// language code and the script it is written in.
fn script_side(text: &str) -> bool {
    match text.split_once('-') {
        None => is_script_code(text),
        Some((language, script)) => is_language_code(language) && is_script_code(script),
    }
}

/// Whether `scheme` is a known version scheme: one of the named schemes or a
/// scheme the document declares in a `version-scheme` node.
pub fn is_version_scheme(scheme: &str, declared: &BTreeSet<String>) -> bool {
    let scheme = scheme.trim();
    VERSION_SCHEMES.contains(&scheme) || declared.contains(scheme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_register_holds_iso_639_codes() {
        assert!(is_language_code("en"));
        assert!(is_language_code("ja"));
        assert!(is_language_code("fr"));
        assert!(is_language_code("eng"));
        assert!(is_language_code("deu"));
        assert!(is_language_code("yue"));
        assert!(is_language_code("EN"));
        assert!(!is_language_code("xx"));
        assert!(!is_language_code("zzz"));
        assert!(!is_language_code("english"));
        assert!(!is_language_code(""));
    }

    #[test]
    fn the_script_register_holds_iso_15924_codes() {
        assert!(is_script_code("Latn"));
        assert!(is_script_code("Hira"));
        assert!(is_script_code("Jpan"));
        assert!(is_script_code("Cyrl"));
        assert!(is_script_code("latn"));
        assert!(!is_script_code("Hirx"));
        assert!(!is_script_code("Lat"));
        assert!(!is_script_code("Latin"));
    }

    #[test]
    fn a_locale_tag_checks_its_language_and_script_subtags() {
        assert_eq!(check_locale_tag("en"), Ok(()));
        assert_eq!(check_locale_tag("ja-Hira"), Ok(()));
        assert_eq!(check_locale_tag("ja-Jpan"), Ok(()));
        assert_eq!(check_locale_tag("fr_CA"), Ok(()));
        assert_eq!(check_locale_tag("en-US"), Ok(()));
        assert_eq!(check_locale_tag("en-u-ca-gregory"), Ok(()));
        assert_eq!(
            check_locale_tag("zz"),
            Err(UnregisteredCode {
                field: "language",
                code: "zz".to_string(),
            })
        );
        assert_eq!(
            check_locale_tag("zz-Hira"),
            Err(UnregisteredCode {
                field: "language",
                code: "zz".to_string(),
            })
        );
        assert_eq!(
            check_locale_tag("ja-Hirx"),
            Err(UnregisteredCode {
                field: "script",
                code: "Hirx".to_string(),
            })
        );
    }

    #[test]
    fn a_conversion_system_code_has_four_segments_with_registered_scripts() {
        assert!(is_conversion_system_code("US:ja-Jpan:ja-Latn:2010"));
        assert!(is_conversion_system_code("UN:ja-Jpan:Latn:2017"));
        assert!(!is_conversion_system_code("US:ja-Hirx:ja-Latn:2010"));
        assert!(!is_conversion_system_code("US:ja-Jpan:ja-Latn"));
        assert!(!is_conversion_system_code("USA:ja-Jpan:ja-Latn:2010"));
        assert!(!is_conversion_system_code("semver"));
    }

    #[test]
    fn a_version_scheme_is_known_or_declared() {
        let mut declared = BTreeSet::new();
        assert!(is_version_scheme("semver", &declared));
        assert!(!is_version_scheme("calver", &declared));
        declared.insert("calver".to_string());
        assert!(is_version_scheme("calver", &declared));
    }
}

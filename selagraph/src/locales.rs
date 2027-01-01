//! Diagnostic message catalogues (Extension 3, *Localization*; R3,
//! *Diagnostics catalogue*).
//!
//! Every diagnostic code the engine emits carries a localized message
//! template in a catalogue shipped with the engine: a JSON object mapping the
//! code to its template, one catalogue per locale (`en`, `ja`, `fr`) under
//! `locales/`. The catalogues are embedded in the binary with `include_str!`
//! — they are data, not code, and no file is read at run time.
//!
//! The catalogue is selected by the document's `locale` (the `locale` of the
//! root or of its `meta` node, else `en`), by the command line's `--locale
//! <tag>` option, or by the language server's `locale` setting. Where a locale
//! or a code has no template the lookup falls back through the locale's
//! primary language to the English catalogue (`en`); a diagnostic whose code
//! is in no catalogue keeps its message unchanged.
//!
//! Localization never changes the identity of a diagnostic: `code`, `path`,
//! `slot` and `value` stay as the engine reported them, and a position prefix
//! the engine wrote at the start of the message (`line 3: …`, `line 3, column
//! 4: …`) is kept in front of the localized text so the span a consumer reads
//! from the message stays stable.
//!
//! A template is text with `{name}` placeholders, substituted in one pass
//! (a placeholder that appears in a substituted value is not expanded again,
//! the semantics of the engine's `{n}` message interpolation):
//!
//! * `{code}` — the diagnostic code;
//! * `{path}` — the diagnostic path;
//! * `{slot}` — the slot name, empty where the diagnostic names none;
//! * `{value}` — the value, empty where the diagnostic names none;
//! * `{detail}` — the engine's English message detail (the message without
//!   its position prefix), which the English templates use for the codes
//!   whose message carries detail beyond the stable fields.
//!
//! An unknown placeholder is left as written.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::core::{Diagnostic, Document};

/// The message catalogues shipped with the engine, by locale tag.
const CATALOGS: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en.json")),
    ("ja", include_str!("../locales/ja.json")),
    ("fr", include_str!("../locales/fr.json")),
];

/// The primary language subtags whose script direction is right-to-left:
/// Arabic, Hebrew, Persian and Urdu (Extension 3, *Accessible projections*).
const RTL_LANGUAGES: &[&str] = &["ar", "fa", "he", "ur"];

/// The shipped catalogues, parsed once.
fn catalogs() -> &'static BTreeMap<&'static str, BTreeMap<String, String>> {
    static PARSED: OnceLock<BTreeMap<&'static str, BTreeMap<String, String>>> = OnceLock::new();
    PARSED.get_or_init(|| {
        CATALOGS
            .iter()
            .map(|(locale, json)| {
                let messages: BTreeMap<String, String> = serde_json::from_str(json)
                    .expect("the shipped diagnostic catalogue is a JSON object of templates");
                (*locale, messages)
            })
            .collect()
    })
}

/// The locale tags the engine ships a message catalogue for (`en`, `ja`,
/// `fr`).
pub fn supported_locales() -> Vec<&'static str> {
    CATALOGS.iter().map(|(locale, _)| *locale).collect()
}

/// Normalize a locale tag for lookup: trimmed, with `_` as `-`.
fn normalize(locale: &str) -> String {
    locale.trim().replace('_', "-")
}

/// Whether a locale is written right-to-left: its primary language subtag is
/// `ar`, `he`, `fa` or `ur` (`ar-EG`, `fa-IR` and `he-IL` are RTL, `en` is
/// not).
pub fn is_rtl(locale: &str) -> bool {
    let normalized = normalize(locale).to_ascii_lowercase();
    let language = normalized.split('-').next().unwrap_or("");
    RTL_LANGUAGES.contains(&language)
}

/// The template of a diagnostic code in `locale`.
///
/// The lookup tries the exact tag, its lowercased form, its primary language
/// subtag and finally English; a locale or a code with no template falls back
/// to the English template, and `None` is returned only when no shipped
/// catalogue has the code.
pub fn template(locale: &str, code: &str) -> Option<&'static str> {
    let catalogs = catalogs();
    let normalized = normalize(locale);
    let lowercased = normalized.to_ascii_lowercase();
    let language = lowercased.split('-').next().unwrap_or("");
    let mut tags: Vec<&str> = Vec::new();
    for tag in [normalized.as_str(), lowercased.as_str(), language, "en"] {
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    for tag in tags {
        if let Some(catalog) = catalogs.get(tag) {
            if let Some(found) = catalog.get(code) {
                return Some(found.as_str());
            }
        }
    }
    None
}

/// The whole message catalogue of `locale`: every template of the catalogue by
/// diagnostic code, with the same fallback chain as [`template`] (exact tag,
/// lowercased tag, primary language, English). `None` is returned only when
/// no shipped catalogue holds the locale.
pub fn catalog(locale: &str) -> Option<&'static BTreeMap<String, String>> {
    let catalogs = catalogs();
    let normalized = normalize(locale);
    let lowercased = normalized.to_ascii_lowercase();
    let language = lowercased.split('-').next().unwrap_or("");
    for tag in [normalized.as_str(), lowercased.as_str(), language, "en"] {
        if !tag.is_empty() {
            if let Some(catalog) = catalogs.get(tag) {
                return Some(catalog);
            }
        }
    }
    None
}

/// Every diagnostic code the shipped English catalogue holds, in code order.
pub fn codes() -> Vec<&'static str> {
    let catalogs = catalogs();
    catalogs
        .get("en")
        .map(|catalog| catalog.keys().map(String::as_str).collect())
        .unwrap_or_default()
}

/// The value of a template placeholder, where the name is known.
fn placeholder(name: &str, diagnostic: &Diagnostic, detail: &str) -> Option<String> {
    match name {
        "code" => Some(diagnostic.code.clone()),
        "path" => Some(diagnostic.path.clone()),
        "slot" => Some(diagnostic.slot.clone().unwrap_or_default()),
        "value" => Some(diagnostic.value.clone().unwrap_or_default()),
        "detail" => Some(detail.to_string()),
        _ => None,
    }
}

/// Substitute the placeholders of a template in one pass; an unknown
/// placeholder is left as written and a substituted value is not scanned
/// again.
fn substitute(template: &str, diagnostic: &Diagnostic, detail: &str) -> String {
    let characters: Vec<char> = template.chars().collect();
    let mut out = String::with_capacity(template.len());
    let mut index = 0usize;
    while index < characters.len() {
        if characters[index] == '{' {
            if let Some(offset) = characters[index + 1..].iter().position(|&c| c == '}') {
                let name: String = characters[index + 1..index + 1 + offset].iter().collect();
                if let Some(value) = placeholder(&name, diagnostic, detail) {
                    out.push_str(&value);
                    index += offset + 2;
                    continue;
                }
            }
        }
        out.push(characters[index]);
        index += 1;
    }
    out
}

/// Split the position prefix the engine writes at the start of a message
/// (`line 3: `, `line 3, column 4: `) from the message body; a message
/// naming no position has an empty prefix.
fn split_position(message: &str) -> (&str, &str) {
    let Some(rest) = message.strip_prefix("line ") else {
        return ("", message);
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return ("", message);
    }
    let after_line = &rest[digits..];
    let line_end = "line ".len() + digits;
    if let Some(after_column) = after_line.strip_prefix(", column ") {
        let column_digits = after_column
            .chars()
            .take_while(char::is_ascii_digit)
            .count();
        if column_digits > 0 {
            let column_rest = &after_column[column_digits..];
            if let Some(body) = column_rest.strip_prefix(": ") {
                let end = line_end + ", column ".len() + column_digits + 2;
                return (&message[..end], body);
            }
        }
    }
    if let Some(body) = after_line.strip_prefix(": ") {
        let end = line_end + 2;
        return (&message[..end], body);
    }
    ("", message)
}

/// The localized message of a diagnostic in `locale`.
///
/// The diagnostic's code selects the template of the catalogue; the template
/// is filled from the diagnostic's stable fields (`{path}`, `{slot}`,
/// `{value}`) and the engine's English detail (`{detail}`). The position
/// prefix of the message is kept in front of the localized text. A code in no
/// catalogue leaves the message unchanged.
pub fn message(locale: &str, diagnostic: &Diagnostic) -> String {
    let (prefix, detail) = split_position(&diagnostic.message);
    match template(locale, &diagnostic.code) {
        Some(template) => format!("{prefix}{}", substitute(template, diagnostic, detail)),
        None => diagnostic.message.clone(),
    }
}

/// A copy of `diagnostic` with its message localized in `locale`.
///
/// `code`, `path`, `slot` and `value` are unchanged — the identity of a
/// diagnostic is locale-neutral — and only the message text (and the
/// diagnostic's other fields, carried through the copy) is localized.
pub fn localize(locale: &str, diagnostic: &Diagnostic) -> Diagnostic {
    let mut localized = diagnostic.clone();
    localized.message = message(locale, diagnostic);
    localized
}

/// Localize every diagnostic of `diagnostics` in `locale`, preserving order
/// and the stable fields of each diagnostic.
pub fn localize_all(locale: &str, diagnostics: &[Diagnostic]) -> Vec<Diagnostic> {
    diagnostics
        .iter()
        .map(|diagnostic| localize(locale, diagnostic))
        .collect()
}

/// Localize the diagnostics of `document` in the locale the document selects
/// ([`crate::parser::document_locale`]): its root's `locale`, else its `meta`
/// node's, else `en`.
pub fn localize_for_document(document: &Document, diagnostics: &[Diagnostic]) -> Vec<Diagnostic> {
    let locale = crate::parser::document_locale(&document.root);
    localize_all(&locale, diagnostics)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{parse_recovering, ParseOptions};

    /// The codes the engine emits (R3), every one of which has a template in
    /// every shipped catalogue.
    const EMITTED_CODES: &[&str] = &[
        "SG-Lex-001",
        "SG-Lex-002",
        "SG-Lex-003",
        "SG-Lex-004",
        "SG-Lex-005",
        "SG-Lex-006",
        "SG-Lex-007",
        "SG-Lex-008",
        "SG-Lex-009",
        "SG-Type-001",
        "SG-Type-002",
        "SG-Type-003",
        "SG-Type-004",
        "SG-Type-005",
        "SG-Type-006",
        "SG-Type-007",
        "SG-Type-008",
        "SG-Type-009",
        "SG-Type-010",
        "SG-Type-011",
        "SG-Type-012",
        "SG-Type-013",
        "SG-Type-014",
        "SG-Type-015",
        "SG-Type-016",
        "SG-Confine-001",
        "SG-Ref-001",
        "SG-Ref-002",
        "SG-Ref-003",
        "SG-Ref-004",
        "SG-Ref-005",
        "SG-Unresolved-001",
        "SG-Unresolved-002",
        "SG-Unresolved-003",
        "SG-Unresolved-004",
        "SG-Unresolved-005",
        "SG-Unresolved-006",
        "SG-Unresolved-007",
        "SG-Unresolved-008",
        "SG-Unresolved-009",
        "SG-Unresolved-010",
        "SG-Unresolved-011",
        "SG-Unresolved-012",
        "SG-Unresolved-013",
        "SG-Unresolved-014",
        "SG-Eval-001",
        "SG-Eval-002",
        "SG-Eval-003",
        "SG-Eval-004",
        "SG-Eval-005",
        "SG-Eval-006",
        "SG-IO-001",
        "SG-IO-002",
        "SG-IO-003",
        "SG-IO-004",
        "SG-IO-005",
        "SG-Model-001",
        "SG-Model-002",
        "SG-Model-003",
        "SG-Model-004",
        "SG-Model-005",
        "SG-Model-006",
        "SG-Lml-001",
        "SG-Lml-002",
        "SG-Profile-001",
        "SG-Profile-002",
        "SG-Profile-003",
        "SG-Profile-004",
        "SG-Evaluator-001",
        "SG-Evaluator-002",
        "SG-Evaluator-003",
        "SG-Schema-001",
        "SG-Schema-002",
        "SG-Schema-003",
        "SG-Surface-001",
        "SG-Surface-002",
        "SG-Surface-003",
        "SG-Surface-004",
        "SG-Surface-005",
        "SG-Surface-006",
        "SG-Surface-007",
        "SG-Collection-001",
        "SG-Collection-002",
        "SG-Collection-003",
        "SG-Collection-004",
        "SG-Diff-001",
        "SG-Diff-002",
        "SG-Diff-003",
        "SG-Diff-004",
        "SG-Security-001",
        "SG-Security-002",
        "SG-Security-003",
        "SG-Security-004",
        "SG-Security-005",
        "SG-Security-006",
        "SG-Security-007",
        "SG-Security-009",
        "SG-Security-010",
        "SG-Security-011",
    ];

    /// A code in the catalogue that the engine does not emit. The list is
    /// empty: every catalogued code is emitted, `SG-Ref-002` included — it
    /// is reported for a reference chain that follows a slot the model
    /// declares acyclic and revisits a node (Extension 1, *Constraints*;
    /// Extension 5, *The constraints checked*; [`crate::validate`]).
    const UNEMITTED_CODES: &[&str] = &[];

    fn missing_slot_document(locale: &str) -> Vec<Diagnostic> {
        let source =
            format!("locale: \"{locale}\"\n\nuse rice\n\n{{\ntype: rice.sample\nid: s1\n}}\n");
        let output = parse_recovering(&source, &ParseOptions::default())
            .expect("the document parses with its diagnostic");
        output
            .diagnostics
            .into_iter()
            .filter(|diagnostic| diagnostic.code == "SG-Type-002")
            .collect()
    }

    fn brace_block_diagnostic() -> Diagnostic {
        let output =
            parse_recovering("{\ntype: note\n", &ParseOptions::default()).expect("recovery");
        output
            .diagnostics
            .into_iter()
            .find(|diagnostic| diagnostic.code == "SG-Lex-002")
            .expect("the unclosed brace block is reported")
    }

    #[test]
    fn every_emitted_code_has_a_template_in_every_shipped_catalogue() {
        let locales = supported_locales();
        assert!(locales.contains(&"en"));
        assert!(locales.contains(&"ja"));
        assert!(locales.contains(&"fr"));
        for locale in locales {
            for code in EMITTED_CODES {
                assert!(
                    template(locale, code).is_some(),
                    "{locale} has no template for {code}"
                );
            }
        }
    }

    #[test]
    fn every_catalogued_code_is_emitted_or_documented_unemitted() {
        for (locale, messages) in catalogs() {
            for code in messages.keys() {
                assert!(
                    EMITTED_CODES.contains(&code.as_str())
                        || UNEMITTED_CODES.contains(&code.as_str()),
                    "{locale} catalogues {code}, which is neither emitted nor documented unemitted"
                );
            }
        }
        for code in EMITTED_CODES {
            assert!(
                !UNEMITTED_CODES.contains(code),
                "{code} is marked unemitted"
            );
        }
        for code in UNEMITTED_CODES {
            for locale in supported_locales() {
                assert!(
                    template(locale, code).is_some(),
                    "{locale} has no template for the catalogued code {code}"
                );
            }
        }
    }

    #[test]
    fn every_catalogued_code_is_emitted() {
        assert!(
            UNEMITTED_CODES.is_empty(),
            "the reference engine emits every catalogued code: {UNEMITTED_CODES:?}"
        );
    }

    #[test]
    fn sg_ref_002_is_localized_in_every_shipped_catalogue() {
        let diagnostic = Diagnostic {
            constraint: Some("broader: acyclic in rice.concept".to_string()),
            suggestion: Some("Break the cycle at the node `document.#a`.".to_string()),
            code: "SG-Ref-002".to_string(),
            path: "document.#b".to_string(),
            slot: Some("broader".to_string()),
            value: Some("#a".to_string()),
            message: "the reference chain through the acyclic slot `broader` revisits the node `document.#a`; the model declares `broader` acyclic".to_string(),
            span: None,
        };
        let english = message("en", &diagnostic);
        let japanese = message("ja", &diagnostic);
        let french = message("fr", &diagnostic);
        assert!(english.contains("document.#a"), "{english}");
        assert!(japanese.contains("循環"), "{japanese}");
        assert!(japanese.contains("#a"), "{japanese}");
        assert!(french.contains("cyclique"), "{french}");
        assert!(french.contains("#a"), "{french}");
        assert_ne!(japanese, english);
        assert_ne!(french, english);
    }

    #[test]
    fn a_locale_selects_its_template_and_a_missing_locale_falls_back_to_english() {
        let japanese = template("ja", "SG-Type-002").expect("ja has a template");
        let french = template("fr", "SG-Type-002").expect("fr has a template");
        let english = template("en", "SG-Type-002").expect("en has a template");
        assert_ne!(japanese, english);
        assert_ne!(french, english);
        assert_eq!(template("ja-JP", "SG-Type-002"), Some(japanese));
        assert_eq!(template("fr_CA", "SG-Type-002"), Some(french));
        assert_eq!(template("de", "SG-Type-002"), Some(english));
        assert_eq!(template("", "SG-Type-002"), Some(english));
        assert_eq!(template("ja", "SG-Nope-999"), None);
    }

    #[test]
    fn a_document_with_locale_ja_reports_a_missing_slot_in_japanese() {
        let diagnostics = missing_slot_document("ja");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic.slot.as_deref(), Some("mass"));
        assert_eq!(diagnostic.path, "document.#s1");
        let localized = localize("ja", diagnostic);
        assert!(
            localized.message.contains("必須スロット"),
            "{}",
            localized.message
        );
        assert!(
            localized.message.contains("`mass`"),
            "{}",
            localized.message
        );
        assert!(
            localized.message.contains("document.#s1"),
            "{}",
            localized.message
        );
        assert_eq!(localized.code, diagnostic.code);
        assert_eq!(localized.path, diagnostic.path);
        assert_eq!(localized.slot, diagnostic.slot);
        assert_eq!(localized.value, diagnostic.value);
    }

    #[test]
    fn the_same_diagnostic_in_english_keeps_its_code_and_path() {
        let diagnostics = missing_slot_document("en");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        let diagnostic = &diagnostics[0];
        let localized = localize("en", diagnostic);
        assert!(
            localized.message.contains("required slot"),
            "{}",
            localized.message
        );
        assert_eq!(localized.code, "SG-Type-002");
        assert_eq!(localized.path, diagnostic.path);
        assert_eq!(localized.slot, Some("mass".to_string()));

        let english = localize("en", diagnostic);
        let japanese = localize("ja", diagnostic);
        assert_eq!(english.code, japanese.code);
        assert_eq!(english.path, japanese.path);
        assert_eq!(english.slot, japanese.slot);
        assert_eq!(english.value, japanese.value);
        assert_ne!(english.message, japanese.message);
    }

    #[test]
    fn localization_substitutes_slot_value_and_path_and_keeps_the_position_prefix() {
        let diagnostic = brace_block_diagnostic();
        assert!(
            diagnostic.message.starts_with("line 1: "),
            "{}",
            diagnostic.message
        );
        let japanese = localize("ja", &diagnostic);
        assert!(
            japanese.message.starts_with("line 1: "),
            "the position prefix stays stable: {}",
            japanese.message
        );
        assert!(
            japanese.message.contains("波括弧ブロック"),
            "{}",
            japanese.message
        );
        assert_eq!(japanese.code, diagnostic.code);
        assert_eq!(japanese.path, diagnostic.path);

        let french = localize("fr", &diagnostic);
        assert!(french.message.starts_with("line 1: "), "{}", french.message);
        assert!(french.message.contains("accolades"), "{}", french.message);
        assert_eq!(french.code, diagnostic.code);
    }

    #[test]
    fn localization_substitutes_the_value_of_a_media_diagnostic() {
        let output = parse_recovering(
            "{\ntype: figure\nid: fig-1\n\n! grain.png\n}\n",
            &ParseOptions::default(),
        )
        .expect("the document parses with its diagnostic");
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-IO-005")
            .expect("the figure without alt is reported");
        assert_eq!(diagnostic.slot.as_deref(), Some("alt"));
        assert_eq!(diagnostic.value.as_deref(), Some("figure"));
        assert_eq!(
            message("ja", diagnostic),
            "メディアノード `figure` に代替テキストがありません"
        );
        assert_eq!(
            message("fr", diagnostic),
            "le nœud multimédia `figure` ne déclare aucun texte alternatif"
        );
        assert_eq!(
            message("en", diagnostic),
            "the media node `figure` declares no alternative text"
        );
    }

    #[test]
    fn a_missing_locale_falls_back_to_the_english_template_and_keeps_english_detail() {
        let japanese = missing_slot_document("ja");
        let diagnostic = &japanese[0];
        let german = localize("de", diagnostic);
        assert_eq!(german.message, message("en", diagnostic));
        assert!(
            german.message.contains("required slot"),
            "{}",
            german.message
        );
        assert_eq!(german.code, diagnostic.code);
        assert_eq!(german.path, diagnostic.path);
    }

    #[test]
    fn a_code_in_no_catalogue_keeps_its_message() {
        let mut diagnostic = missing_slot_document("en").remove(0);
        diagnostic.code = "SG-Nope-999".to_string();
        diagnostic.message = "an uncataloged diagnostic".to_string();
        let localized = localize("ja", &diagnostic);
        assert_eq!(localized.message, "an uncataloged diagnostic");
        assert_eq!(localized.code, "SG-Nope-999");
    }

    #[test]
    fn the_english_detail_is_substituted_in_the_english_template() {
        let document = crate::parser::parse("~~ Scope\n").expect("the document parses");
        let errors = crate::eval::evaluate_expression(&document, "1 +")
            .expect_err("the expression does not parse");
        let diagnostic = &errors[0];
        assert_eq!(diagnostic.code, "SG-Lex-001");
        assert_eq!(
            message("en", diagnostic),
            diagnostic.message,
            "the English template keeps the engine's detail"
        );
        assert!(
            message("ja", diagnostic).contains("文法"),
            "{}",
            message("ja", diagnostic)
        );
    }

    #[test]
    fn the_catalogs_are_deterministic_and_cover_the_document_locale() {
        let output = parse_recovering(
            "meta { locale: \"ja\" }\n\nuse rice\n\n{\ntype: rice.sample\n}\n",
            &ParseOptions::default(),
        )
        .expect("the document parses with its diagnostic");
        let diagnostics = output
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "SG-Type-002")
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        let localized = localize_for_document(&output.document, &diagnostics);
        assert!(
            localized[0].message.contains("必須スロット"),
            "{}",
            localized[0].message
        );
        assert_eq!(
            localize_for_document(&output.document, &diagnostics),
            localized
        );
    }

    #[test]
    fn the_gap_codes_have_a_template_in_each_shipped_locale() {
        for code in [
            "SG-Type-013",
            "SG-Type-015",
            "SG-Unresolved-013",
            "SG-Unresolved-014",
            "SG-Eval-006",
            "SG-Surface-002",
            "SG-Surface-003",
            "SG-Collection-002",
            "SG-Collection-004",
        ] {
            let english = template("en", code).unwrap_or_else(|| panic!("en lacks {code}"));
            let japanese = template("ja", code).unwrap_or_else(|| panic!("ja lacks {code}"));
            let french = template("fr", code).unwrap_or_else(|| panic!("fr lacks {code}"));
            assert_ne!(english, japanese, "{code}");
            assert_ne!(english, french, "{code}");
        }
    }

    #[test]
    fn rtl_locales_follow_the_primary_language_subtag() {
        assert!(is_rtl("ar"));
        assert!(is_rtl("ar-EG"));
        assert!(is_rtl("he"));
        assert!(is_rtl("fa-IR"));
        assert!(is_rtl("ur"));
        assert!(is_rtl("AR_eg"));
        assert!(!is_rtl("en"));
        assert!(!is_rtl("ja-JP"));
        assert!(!is_rtl("fr"));
        assert!(!is_rtl(""));
    }
}

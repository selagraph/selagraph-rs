//! Localization interchange (selagraph/selagraph-rs#150): XLIFF 2.2 export and
//! import with stable segment identifiers, and MessageFormat 2 (MF2)
//! localized message output.
//!
//! Selagraph documents carry localized content in `Value::Localized` maps
//! (`title: { en: "Scope", fr: "Domaine d'application" }`) and in message
//! expressions (`message(plural(1) { one: …, other: … })`, Extension 6).
//! This module is the translation surface of that content:
//!
//! * [`export_xliff`] writes an XLIFF 2.2 document
//!   (`urn:oasis:names:tc:xliff:document:2.2`) whose translation units are the
//!   localizable values of the document: every entry of every localized map
//!   and every non-empty plain text value (a node's localizable slots and its
//!   text content). A unit identifier is derived from the structural path of
//!   the value and the locale, so it is stable across runs and across an
//!   export → import → export round trip. Each unit carries its path, slot
//!   and locale in XLIFF `<note>` elements and one `<segment>` whose
//!   `<source>` and `<target>` both start as the text; the segment identifier
//!   is the unit identifier with the `.s1` suffix.
//! * [`import_xliff`] reads an XLIFF 2.2 document back: the `<target>` of
//!   each segment (the `<source>` where no target is present) is written into
//!   the document at the unit's path and locale. A translated plain text
//!   value becomes a localized map carrying the original text in the node's
//!   locale and the translation in the target locale; a value that is
//!   already a localized map gains the target locale's entry. Units naming a
//!   path the document does not have are reported in
//!   [`ImportOutcome::unresolved`] rather than silently dropped.
//! * [`mf2_for_locale`] writes the MessageFormat 2 messages of a locale: a
//!   localized string is an MF2 pattern, and a `message(plural(…))` or
//!   `message(select(…))` becomes an MF2 `.input` / `.local`, `.match` and
//!   `when` block. [`mf2_diagnostic_bundle`] does the same for the shipped
//!   diagnostic catalogue of a locale, with the diagnostic placeholders
//!   (`{code}`, `{path}`, `{slot}`, `{value}`, `{detail}`) as MF2
//!   placeholders (`{$code}`, …).
//! * [`localization_guide`] generates the localization guide artifact: the
//!   shipped locales, their direction, the diagnostic catalogue coverage and
//!   the XLIFF and MF2 conventions.
//!
//! The command line exposes the module as `selagraph l10n
//! <xliff|import|mf2|guide>`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::core::{Document, Node, Value};
use crate::message::{self, Message};

/// The XLIFF 2.2 namespace.
pub const XLIFF_NAMESPACE: &str = "urn:oasis:names:tc:xliff:document:2.2";

/// The XLIFF version this module exports and reads.
pub const XLIFF_VERSION: &str = "2.2";

/// A localization error: malformed XLIFF input or an unusable document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalizationError {
    /// What went wrong.
    pub message: String,
}

impl LocalizationError {
    fn new(message: impl Into<String>) -> Self {
        LocalizationError {
            message: message.into(),
        }
    }
}

impl fmt::Display for LocalizationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for LocalizationError {}

/// One translation unit of a document: a localizable value in one locale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationUnit {
    /// The XLIFF unit identifier: derived from the structural path and the
    /// locale, stable across runs.
    pub id: String,
    /// The structural path of the value in the document graph.
    pub path: String,
    /// The slot the value is held in, where it is a slot value.
    pub slot: Option<String>,
    /// The locale tag of the text.
    pub locale: String,
    /// The text to translate.
    pub text: String,
}

impl TranslationUnit {
    /// The XLIFF segment identifier of the first segment of the unit: the
    /// unit identifier with the `.s1` suffix.
    pub fn segment_id(&self) -> String {
        format!("{}.s1", self.id)
    }

    /// The XLIFF segment identifiers of the unit: the unit identifier with
    /// `.s1`, `.s2`, … for every segment the text splits into.
    pub fn segment_ids(&self) -> Vec<String> {
        let count = split_segments(&self.text).len().max(1);
        (1..=count)
            .map(|index| format!("{}.s{}", self.id, index))
            .collect()
    }

    /// The segments of the unit's text: sentence and line boundaries are
    /// split outside inline constructs and interpolations, so joining the
    /// segments reproduces the text exactly.
    pub fn segments(&self) -> Vec<String> {
        let segments = split_segments(&self.text);
        if segments.is_empty() {
            vec![self.text.clone()]
        } else {
            segments
        }
    }
}

/// The result of importing an XLIFF document into a document.
#[derive(Debug, Clone)]
pub struct ImportOutcome {
    /// The document with the imported translations applied.
    pub document: Document,
    /// The number of translation units applied.
    pub applied: usize,
    /// The identifiers of units whose path names no localizable value of the
    /// document.
    pub unresolved: Vec<String>,
}

/// A localizable value found in a document, before identifier assignment.
struct RawUnit {
    path: String,
    slot: Option<String>,
    locale: String,
    text: String,
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML 1.0 forbids most C0 controls and U+FFFE/U+FFFF.
            '\u{0}'..='\u{8}'
            | '\u{b}'
            | '\u{c}'
            | '\u{e}'..='\u{1f}'
            | '\u{fffe}'
            | '\u{ffff}' => out.push('\u{fffd}'),
            other => out.push(other),
        }
    }
    out
}

fn unescape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            other => {
                if let Some(hex) = other
                    .strip_prefix("#x")
                    .or_else(|| other.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = other.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        match decoded {
            Some(character) => {
                out.push(character);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// An XLIFF name token derived from a structural path and a locale tag:
/// `[A-Za-z0-9._-]` only, never starting with a digit.
fn nmtoken(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
            out.push(character);
        } else {
            out.push('-');
        }
    }
    if out.is_empty() {
        out.push('u');
    }
    if out
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
    {
        out.insert(0, 'u');
    }
    out
}

fn collect_node(node: &Node, node_path: &str, inherited_locale: &str, out: &mut Vec<RawUnit>) {
    let effective = node
        .locale
        .as_deref()
        .filter(|locale| !locale.trim().is_empty())
        .unwrap_or(inherited_locale)
        .to_string();
    for (slot, value) in &node.slots {
        let value_path = format!("{node_path}.{slot}");
        collect_value(value, &value_path, Some(slot), &effective, out);
    }
    for (index, value) in node.content.iter().enumerate() {
        let value_path = format!("{node_path}/content[{index}]");
        collect_value(value, &value_path, None, &effective, out);
    }
}

fn collect_value(
    value: &Value,
    path: &str,
    slot: Option<&str>,
    locale: &str,
    out: &mut Vec<RawUnit>,
) {
    match value {
        Value::Localized(map) => {
            for (tag, text) in map {
                if !text.trim().is_empty() {
                    out.push(RawUnit {
                        path: path.to_string(),
                        slot: slot.map(str::to_string),
                        locale: tag.clone(),
                        text: text.clone(),
                    });
                }
            }
        }
        Value::Text(text) => {
            if !text.trim().is_empty() && !message::is_message(text) {
                out.push(RawUnit {
                    path: path.to_string(),
                    slot: slot.map(str::to_string),
                    locale: locale.to_string(),
                    text: text.clone(),
                });
            }
        }
        Value::Node(child) => {
            collect_node(child, path, locale, out);
        }
        Value::List(items) => {
            for (index, item) in items.iter().enumerate() {
                collect_value(item, &format!("{path}[{index}]"), slot, locale, out);
            }
        }
        Value::Map(map) => {
            for (key, item) in map {
                collect_value(item, &format!("{path}.{key}"), slot, locale, out);
            }
        }
        _ => {}
    }
}

/// The translation units of a document, in graph order, with stable
/// identifiers.
pub fn translation_units(document: &Document) -> Vec<TranslationUnit> {
    let document_locale = crate::parser::document_locale(&document.root);
    let mut raw = Vec::new();
    collect_node(&document.root, "document", &document_locale, &mut raw);
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut units = Vec::with_capacity(raw.len());
    for unit in raw {
        let base = format!("{}.{}", nmtoken(&unit.path), nmtoken(&unit.locale));
        let mut id = base.clone();
        let mut suffix = 2usize;
        while !used.insert(id.clone()) {
            id = format!("{base}-{suffix}");
            suffix += 1;
        }
        units.push(TranslationUnit {
            id,
            path: unit.path,
            slot: unit.slot,
            locale: unit.locale,
            text: unit.text,
        });
    }
    units
}

/// Export a document's localizable values as an XLIFF 2.2 document.
///
/// The source language is the document's locale. Each translation unit has a
/// stable identifier derived from its structural path and locale, notes naming
/// the path, slot and locale, and one segment (`<unit-id>.s1`) carrying the
/// text as `<source>` and `<target>`.
pub fn export_xliff(document: &Document) -> String {
    let src_lang = crate::parser::document_locale(&document.root);
    export_xliff_with_options(document, &src_lang, "document.sel")
}

/// Export XLIFF 2.2 with an explicit source language and original filename.
pub fn export_xliff_with_options(document: &Document, src_lang: &str, original: &str) -> String {
    let units = translation_units(document);
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(&format!(
        "<xliff xmlns=\"{XLIFF_NAMESPACE}\" version=\"{XLIFF_VERSION}\" srcLang=\"{}\">\n",
        escape_xml(src_lang)
    ));
    out.push_str(&format!(
        "  <file id=\"selagraph\" original=\"{}\">\n",
        escape_xml(original)
    ));
    for unit in &units {
        out.push_str(&format!("    <unit id=\"{}\">\n", escape_xml(&unit.id)));
        out.push_str("      <notes>\n");
        out.push_str(&format!(
            "        <note>path={}</note>\n",
            escape_xml(&unit.path)
        ));
        if let Some(slot) = &unit.slot {
            out.push_str(&format!("        <note>slot={}</note>\n", escape_xml(slot)));
        }
        out.push_str(&format!(
            "        <note>locale={}</note>\n",
            escape_xml(&unit.locale)
        ));
        let segments = unit.segments();
        if segments.len() > 1 {
            out.push_str(&format!(
                "        <note>segments={}</note>\n",
                segments.len()
            ));
        }
        let inline = inline_count(&unit.text);
        if inline > 0 {
            out.push_str(&format!("        <note>inline={inline}</note>\n"));
        }
        out.push_str("      </notes>\n");
        let mut placeholder = 0usize;
        for (index, segment) in segments.iter().enumerate() {
            let segment_id = format!("{}.s{}", unit.id, index + 1);
            let markup = segment_markup(segment, &mut placeholder);
            out.push_str(&format!(
                "      <segment id=\"{}\">\n",
                escape_xml(&segment_id)
            ));
            out.push_str(&format!("        <source>{markup}</source>\n"));
            out.push_str(&format!(
                "        <target state=\"initial\">{markup}</target>\n"
            ));
            out.push_str("      </segment>\n");
        }
        out.push_str("    </unit>\n");
    }
    out.push_str("  </file>\n");
    out.push_str("</xliff>\n");
    out
}

/// Whether a character ends a sentence for segment splitting.
fn sentence_end(character: char) -> bool {
    matches!(character, '.' | '!' | '?' | '…' | '。' | '！' | '？')
}

/// Split a localizable text into XLIFF segments at line breaks and sentence
/// boundaries outside inline constructs (`{ type: … }`) and interpolations
/// (`{ expr }`). Joining the segments reproduces the text byte for byte.
pub fn split_segments(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    let mut depth = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character == '\\' && index + 1 < chars.len() {
            index += 2;
            continue;
        }
        if character == '{' {
            depth += 1;
            index += 1;
            continue;
        }
        if character == '}' {
            depth = depth.saturating_sub(1);
            index += 1;
            continue;
        }
        if depth > 0 {
            index += 1;
            continue;
        }
        if character == '\n' {
            index += 1;
            segments.push(chars[start..index].iter().collect());
            start = index;
            continue;
        }
        if sentence_end(character) {
            let next = chars.get(index + 1).copied();
            if next.is_none() || next.is_some_and(char::is_whitespace) {
                let mut end = index + 1;
                while end < chars.len() && chars[end].is_whitespace() {
                    end += 1;
                }
                if end > index + 1 {
                    segments.push(chars[start..end].iter().collect());
                    start = end;
                    index = end;
                    continue;
                }
            }
        }
        index += 1;
    }
    if start < chars.len() {
        segments.push(chars[start..].iter().collect());
    }
    if segments.is_empty() {
        segments.push(text.to_string());
    }
    segments
}

fn is_inline_construct(inner: &str) -> bool {
    inner.trim_start().starts_with("type:")
}

/// Find the matching `}` of a brace span starting at `start` (a `{` index),
/// respecting nested braces and backslash escapes.
fn matching_brace_chars(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = start;
    while index < chars.len() {
        match chars[index] {
            '\\' if index + 1 < chars.len() => {
                index += 2;
                continue;
            }
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// The pieces of a text under inline markup tokenization: translatable text,
/// and inline markup emitted as XLIFF `<ph>` placeholders carrying the exact
/// original source in `dataRef`. An inline construct with a translatable body
/// (`{ type: footnote | A note. }`) becomes an opening placeholder, the
/// translatable body and the closing placeholder, so the body is translated
/// while the construct syntax round-trips unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlinePiece {
    /// Literal (translatable) text.
    Text(String),
    /// An opaque inline placeholder carrying its exact source text.
    Placeholder(String),
}

/// Tokenize `text` into translatable text and inline markup placeholders
/// (`{ expr }` interpolations and `{ type: … }` inline constructs).
pub fn inline_pieces(text: &str) -> Vec<InlinePiece> {
    let chars: Vec<char> = text.chars().collect();
    let mut pieces: Vec<InlinePiece> = Vec::new();
    let mut literal = String::new();
    let flush = |literal: &mut String, pieces: &mut Vec<InlinePiece>| {
        if !literal.is_empty() {
            pieces.push(InlinePiece::Text(std::mem::take(literal)));
        }
    };
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character == '\\' && index + 1 < chars.len() {
            literal.push(character);
            literal.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if character != '{' {
            literal.push(character);
            index += 1;
            continue;
        }
        let Some(end) = matching_brace_chars(&chars, index) else {
            literal.extend(&chars[index..]);
            break;
        };
        let inner: String = chars[index + 1..end].iter().collect();
        if inner.trim().is_empty() || crate::annotation::is_marker_token(inner.trim()) {
            literal.extend(&chars[index..=end]);
            index = end + 1;
            continue;
        }
        if is_inline_construct(&inner) {
            // Split at the first top-level `|` so the construct body is
            // translatable while the head and closing brace stay placeholders.
            if let Some(pipe) = top_level_pipe(&chars[index..=end]) {
                let open: String = chars[index..index + pipe + 1].iter().collect();
                let body: String = chars[index + pipe + 1..end].iter().collect();
                flush(&mut literal, &mut pieces);
                pieces.push(InlinePiece::Placeholder(open));
                if !body.is_empty() {
                    pieces.push(InlinePiece::Text(body));
                }
                pieces.push(InlinePiece::Placeholder("}".to_string()));
                index = end + 1;
                continue;
            }
        }
        flush(&mut literal, &mut pieces);
        let span: String = chars[index..=end].iter().collect();
        pieces.push(InlinePiece::Placeholder(span));
        index = end + 1;
    }
    flush(&mut literal, &mut pieces);
    pieces
}

/// The index of the first top-level `|` in a `{ … }` span (relative to the
/// span start), respecting nested braces and escapes.
fn top_level_pipe(span: &[char]) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < span.len() {
        match span[index] {
            '\\' if index + 1 < span.len() => {
                index += 2;
                continue;
            }
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            '|' if depth == 1 => return Some(index),
            _ => {}
        }
        index += 1;
    }
    None
}

/// The number of inline placeholders of a text, for the unit's inline note.
fn inline_count(text: &str) -> usize {
    inline_pieces(text)
        .iter()
        .filter(|piece| matches!(piece, InlinePiece::Placeholder(_)))
        .count()
}

/// Render one segment as XLIFF inline markup: translatable text is escaped
/// and every inline placeholder becomes `<ph id="phN" dataRef="…"/>`. `next`
/// is the unit-wide placeholder counter.
fn segment_markup(segment: &str, next: &mut usize) -> String {
    let mut out = String::new();
    for piece in inline_pieces(segment) {
        match piece {
            InlinePiece::Text(text) => out.push_str(&escape_xml(&text)),
            InlinePiece::Placeholder(source) => {
                *next += 1;
                out.push_str(&format!(
                    "<ph id=\"ph{}\" dataRef=\"{}\"/>",
                    *next,
                    escape_xml(&source)
                ));
            }
        }
    }
    out
}

/// The attribute value of `name` in a tag body (`id="x" dataRef="…"`).
fn xml_attribute(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let needle_bytes = needle.as_bytes();
    let bytes = tag.as_bytes();
    let mut index = 0usize;
    while index + needle.len() < bytes.len() {
        if bytes[index..].starts_with(needle_bytes) {
            // The match is at a char boundary because the needle is ASCII.
        } else {
            index += 1;
            continue;
        }
        // Require a word boundary before the name.
        if index > 0 && (bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'-') {
            index += 1;
            continue;
        }
        let mut at = index + needle.len();
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let quote = *bytes.get(at)?;
        if quote != b'"' && quote != b'\'' {
            index += 1;
            continue;
        }
        at += 1;
        let end = tag[at..].find(quote as char)? + at;
        return Some(unescape_xml(&tag[at..end]));
    }
    None
}

/// Reconstruct the plain source text of an XLIFF inline fragment: `<ph>`
/// elements become their `dataRef` source, any other inline element is
/// unwrapped, and text is unescaped. This is the inverse of
/// [`segment_markup`].
fn inline_fragment_text(fragment: &str) -> String {
    let mut out = String::new();
    let mut rest = fragment;
    while let Some(open) = rest.find('<') {
        out.push_str(&unescape_xml(&rest[..open]));
        let after = &rest[open..];
        if after.starts_with("<!--") {
            if let Some(end) = after.find("-->") {
                rest = &after[end + 3..];
            } else {
                rest = "";
            }
            continue;
        }
        if after.starts_with("<![CDATA[") {
            if let Some(end) = after.find("]]>") {
                out.push_str(&after[9..end]);
                rest = &after[end + 3..];
            } else {
                rest = "";
            }
            continue;
        }
        let Some(tag_end) = find_tag_end(after) else {
            out.push_str(&unescape_xml(after));
            return out;
        };
        let tag = &after[..=tag_end];
        let body = &after[tag_end + 1..];
        if tag.starts_with("</") {
            rest = body;
            continue;
        }
        let self_closing = tag.trim_end().ends_with("/>");
        let name: String = tag[1..]
            .chars()
            .take_while(|character| {
                character.is_ascii_alphanumeric() || matches!(character, ':' | '_' | '-' | '.')
            })
            .collect();
        if name.eq_ignore_ascii_case("ph") {
            if let Some(data_ref) = xml_attribute(tag, "dataRef") {
                out.push_str(&data_ref);
            }
            if self_closing {
                rest = body;
            } else {
                let close = find_close_tag(body, "ph");
                if let Some((inner, after_close)) = close {
                    if xml_attribute(tag, "dataRef").is_none() {
                        out.push_str(&inline_fragment_text(inner));
                    }
                    rest = after_close;
                } else {
                    rest = body;
                }
            }
            continue;
        }
        if self_closing {
            rest = body;
            continue;
        }
        // Any other inline element (`mrk`, `pc`, …): keep its content.
        if let Some((inner, after_close)) = find_close_tag(body, &name) {
            // A `pc` dataRef is the surrounding markup; ignore it and keep
            // the translated content.
            out.push_str(&inline_fragment_text(inner));
            rest = after_close;
        } else {
            rest = body;
        }
    }
    out.push_str(&unescape_xml(rest));
    out
}

/// The byte index of the `>` closing an opening tag (respecting quoted
/// attribute values).
fn find_tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, character) in text.char_indices() {
        match quote {
            Some(active) if character == active => quote = None,
            Some(_) => {}
            None if character == '"' || character == '\'' => quote = Some(character),
            None if character == '>' => return Some(index),
            None => {}
        }
    }
    None
}

/// Find the matching closing `</name>` of a tag body, returning its inner
/// text and the remainder after the closing tag.
fn find_close_tag<'a>(body: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let close = format!("</{name}>");
    let lower = body.to_ascii_lowercase();
    let close_lower = close.to_ascii_lowercase();
    let at = lower.find(&close_lower)?;
    Some((&body[..at], &body[at + close.len()..]))
}

/// The inline-reconstructed text of the first `<name …>…</name>` element in
/// `block`, or `None` when the element is absent.
fn element_inline_text(block: &str, name: &str) -> Option<String> {
    let open = format!("<{name}");
    let mut search = 0usize;
    while let Some(offset) = block[search..].find(&open) {
        let at = search + offset;
        let after = &block[at + open.len()..];
        let boundary = after
            .chars()
            .next()
            .is_some_and(|character| character == '>' || character.is_whitespace());
        if !boundary {
            search = at + open.len();
            continue;
        }
        let tag_end = find_tag_end(&block[at..])? + at;
        let content_start = tag_end + 1;
        let (inner, _) = find_close_tag(&block[content_start..], name)?;
        return Some(inline_fragment_text(inner));
    }
    None
}

/// A unit read back from an XLIFF document.
struct ImportedUnit {
    id: String,
    path: String,
    locale: Option<String>,
    text: String,
}

/// Find the attributes of an opening tag body (`id="x" name="y"`).
fn tag_attributes(tag: &str) -> BTreeMap<String, String> {
    let mut attributes = BTreeMap::new();
    let bytes: Vec<char> = tag.chars().collect();
    let mut index = 0usize;
    while index < bytes.len() {
        let character = bytes[index];
        if !(character.is_ascii_alphabetic() || character == '_' || character == ':') {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric()
                || matches!(bytes[index], '_' | ':' | '-' | '.'))
        {
            index += 1;
        }
        let name: String = bytes[start..index].iter().collect();
        while index < bytes.len() && bytes[index].is_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != '=' {
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let quote = bytes[index];
        if quote != '"' && quote != '\'' {
            continue;
        }
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        let value: String = bytes[value_start..index].iter().collect();
        if index < bytes.len() {
            index += 1;
        }
        attributes.insert(name, unescape_xml(&value));
    }
    attributes
}

/// The text content of the first element named `name` in `block`
/// (`<name ...>text</name>`), unescaped. `None` when the element is absent.
fn element_text(block: &str, name: &str) -> Option<String> {
    let open = format!("<{name}");
    let mut search = 0usize;
    while let Some(offset) = block[search..].find(&open) {
        let at = search + offset;
        let after = &block[at + open.len()..];
        let boundary = after
            .chars()
            .next()
            .is_some_and(|character| character == '>' || character.is_whitespace());
        if !boundary {
            search = at + open.len();
            continue;
        }
        let tag_end = after.find('>')?;
        let content_start = at + open.len() + tag_end + 1;
        let close = format!("</{name}>");
        let content_end = block[content_start..].find(&close)? + content_start;
        return Some(unescape_xml(&block[content_start..content_end]));
    }
    None
}

/// The raw opening-tag text of the first element named `name` in `block`.
fn element_tag<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}");
    let mut search = 0usize;
    while let Some(offset) = block[search..].find(&open) {
        let at = search + offset;
        let after = &block[at + open.len()..];
        let boundary = after
            .chars()
            .next()
            .is_some_and(|character| character == '>' || character.is_whitespace());
        if !boundary {
            search = at + open.len();
            continue;
        }
        let tag_end = after.find('>')?;
        return Some(&block[at..at + open.len() + tag_end]);
    }
    None
}

/// Every `<tag ...>…</tag>` block in `text`, in order.
fn element_blocks(text: &str, name: &str) -> Vec<String> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut blocks = Vec::new();
    let mut search = 0usize;
    while let Some(offset) = text[search..].find(&open) {
        let at = search + offset;
        let after = &text[at + open.len()..];
        let boundary = after
            .chars()
            .next()
            .is_some_and(|character| character == '>' || character.is_whitespace());
        if !boundary {
            search = at + open.len();
            continue;
        }
        let Some(open_end) = after.find('>') else {
            break;
        };
        let body_start = at + open.len() + open_end + 1;
        let tail = &text[body_start..];
        if tail.starts_with("/>") {
            blocks.push(text[at..body_start].to_string());
            search = body_start;
            continue;
        }
        let Some(close_at) = tail.find(&close) else {
            break;
        };
        let end = body_start + close_at + close.len();
        blocks.push(text[at..end].to_string());
        search = end;
    }
    blocks
}

/// Parse an XLIFF 2.2 document into the units it declares.
fn parse_xliff(xliff: &str) -> Result<(Vec<ImportedUnit>, String), LocalizationError> {
    if !xliff.contains("<xliff") || !xliff.contains("</xliff>") {
        return Err(LocalizationError::new(
            "the XLIFF input is not an <xliff> document".to_string(),
        ));
    }
    let root_tag = element_tag(xliff, "xliff").unwrap_or("");
    let root_attributes = tag_attributes(root_tag);
    let version = root_attributes
        .get("version")
        .map(String::as_str)
        .unwrap_or("");
    if version != XLIFF_VERSION {
        return Err(LocalizationError::new(format!(
            "unsupported XLIFF version `{version}` (expected {XLIFF_VERSION})"
        )));
    }
    let default_locale = root_attributes
        .get("srcLang")
        .cloned()
        .unwrap_or_else(|| "en".to_string());
    let units = element_blocks(xliff, "unit");
    if units.is_empty() {
        return Ok((Vec::new(), default_locale));
    }
    let mut imported = Vec::new();
    for block in units {
        let unit_tag = element_tag(&block, "unit").unwrap_or("");
        let attributes = tag_attributes(unit_tag);
        let id = attributes.get("id").cloned().unwrap_or_default();
        if id.is_empty() {
            return Err(LocalizationError::new(
                "an XLIFF <unit> has no id".to_string(),
            ));
        }
        let mut path: Option<String> = None;
        let mut note_locale: Option<String> = None;
        for note_block in element_blocks(&block, "note") {
            let note_tag = element_tag(&note_block, "note").unwrap_or("");
            let note_attributes = tag_attributes(note_tag);
            let content = element_text(&note_block, "note").unwrap_or_default();
            if let Some(value) = content.strip_prefix("path=") {
                path = Some(value.to_string());
            } else if let Some(value) = content.strip_prefix("locale=") {
                note_locale = Some(value.to_string());
            } else if note_attributes.get("category").map(String::as_str) == Some("location") {
                // A standard category note carrying the path.
                path = Some(content);
            }
        }
        let Some(path) = path else {
            return Err(LocalizationError::new(format!(
                "the XLIFF unit `{id}` carries no path note"
            )));
        };
        let unit_locale = attributes
            .get("xml:lang")
            .cloned()
            .or(note_locale)
            .or_else(|| attributes.get("locale").cloned());
        let segments = element_blocks(&block, "segment");
        if segments.is_empty() {
            let text = element_inline_text(&block, "target")
                .or_else(|| element_inline_text(&block, "source"));
            if let Some(text) = text {
                imported.push(ImportedUnit {
                    id: id.clone(),
                    path,
                    locale: unit_locale.clone(),
                    text,
                });
            }
            continue;
        }
        // The segments of one unit are concatenated back into its text;
        // joining them reproduces the exported text byte for byte (the
        // sentence and line boundaries stay inside the segments).
        let mut combined = String::new();
        let mut segment_locale = unit_locale.clone();
        for (index, segment) in segments.iter().enumerate() {
            let segment_tag = element_tag(segment, "segment").unwrap_or("");
            let segment_attributes = tag_attributes(segment_tag);
            if index == 0 {
                if let Some(locale) = segment_attributes.get("xml:lang").cloned() {
                    segment_locale = Some(locale);
                }
            }
            let text = element_inline_text(segment, "target")
                .or_else(|| element_inline_text(segment, "source"))
                .unwrap_or_default();
            combined.push_str(&text);
        }
        imported.push(ImportedUnit {
            id: id.clone(),
            path,
            locale: segment_locale,
            text: combined,
        });
    }
    Ok((imported, default_locale))
}

/// Group the imported units by path.
fn units_by_path(units: Vec<ImportedUnit>) -> BTreeMap<String, Vec<ImportedUnit>> {
    let mut grouped: BTreeMap<String, Vec<ImportedUnit>> = BTreeMap::new();
    for unit in units {
        grouped.entry(unit.path.clone()).or_default().push(unit);
    }
    grouped
}

/// Apply the units of one value path to a localized map value.
fn apply_to_value(
    value: &mut Value,
    path: &str,
    locale: &str,
    grouped: &BTreeMap<String, Vec<ImportedUnit>>,
    applied: &mut usize,
    seen: &mut BTreeSet<String>,
) {
    match value {
        Value::Localized(map) => {
            if let Some(units) = grouped.get(path) {
                for unit in units {
                    let target_locale = unit
                        .locale
                        .clone()
                        .filter(|locale| !locale.trim().is_empty())
                        .unwrap_or_else(|| locale.to_string());
                    map.insert(target_locale, unit.text.clone());
                    *applied += 1;
                    seen.insert(unit.id.clone());
                }
            }
        }
        Value::Text(text) => {
            if let Some(units) = grouped.get(path) {
                if !units.is_empty() {
                    let original = text.clone();
                    let mut replaced = original.clone();
                    let mut localized: BTreeMap<String, String> = BTreeMap::new();
                    let mut changed = false;
                    for unit in units {
                        let target_locale = unit
                            .locale
                            .clone()
                            .filter(|locale| !locale.trim().is_empty())
                            .unwrap_or_else(|| locale.to_string());
                        if target_locale == locale {
                            replaced = unit.text.clone();
                        } else {
                            localized.insert(target_locale, unit.text.clone());
                        }
                        changed = true;
                        *applied += 1;
                        seen.insert(unit.id.clone());
                    }
                    if changed {
                        if localized.is_empty() {
                            *text = replaced;
                        } else {
                            localized.insert(locale.to_string(), replaced);
                            *value = Value::Localized(localized);
                        }
                    }
                }
            }
        }
        Value::Node(child) => apply_node(child, path, locale, grouped, applied, seen),
        Value::List(items) => {
            for (index, item) in items.iter_mut().enumerate() {
                apply_to_value(
                    item,
                    &format!("{path}[{index}]"),
                    locale,
                    grouped,
                    applied,
                    seen,
                );
            }
        }
        Value::Map(map) => {
            for (key, item) in map.iter_mut() {
                apply_to_value(
                    item,
                    &format!("{path}.{key}"),
                    locale,
                    grouped,
                    applied,
                    seen,
                );
            }
        }
        _ => {}
    }
}

fn apply_node(
    node: &mut Node,
    node_path: &str,
    inherited_locale: &str,
    grouped: &BTreeMap<String, Vec<ImportedUnit>>,
    applied: &mut usize,
    seen: &mut BTreeSet<String>,
) {
    let effective = node
        .locale
        .as_deref()
        .filter(|locale| !locale.trim().is_empty())
        .unwrap_or(inherited_locale)
        .to_string();
    for (slot, value) in node.slots.iter_mut() {
        let value_path = format!("{node_path}.{slot}");
        apply_to_value(value, &value_path, &effective, grouped, applied, seen);
    }
    for (index, value) in node.content.iter_mut().enumerate() {
        let value_path = format!("{node_path}/content[{index}]");
        apply_to_value(value, &value_path, &effective, grouped, applied, seen);
    }
}

/// Import an XLIFF 2.2 document into `document`.
///
/// The `<target>` of every segment (the `<source>` where no target is
/// present) is written into the document at the unit's path and locale. A
/// plain text value translated to another locale becomes a localized map; a
/// localized map gains the locale's entry. Units whose path names no
/// localizable value are listed in [`ImportOutcome::unresolved`].
pub fn import_xliff(document: &Document, xliff: &str) -> Result<ImportOutcome, LocalizationError> {
    let (units, default_locale) = parse_xliff(xliff)?;
    let grouped = units_by_path(units);
    let document_locale = crate::parser::document_locale(&document.root);
    let mut updated = document.clone();
    let mut applied = 0usize;
    let mut seen = BTreeSet::new();
    apply_node(
        &mut updated.root,
        "document",
        &document_locale,
        &grouped,
        &mut applied,
        &mut seen,
    );
    let mut unresolved = Vec::new();
    for units in grouped.values() {
        for unit in units {
            if !seen.contains(&unit.id) {
                unresolved.push(unit.id.clone());
            }
        }
    }
    let _ = default_locale;
    Ok(ImportOutcome {
        document: updated,
        applied,
        unresolved,
    })
}

/// The XLIFF import applied to one locale's targets: a convenience over
/// [`import_xliff`] that layers a translation locale over a document with
/// plain text titles. The XLIFF is exported from `document`, edited, and
/// imported back; this is the same as [`import_xliff`].
pub fn round_trip_xliff(document: &Document) -> Result<bool, LocalizationError> {
    let exported = export_xliff(document);
    let outcome = import_xliff(document, &exported)?;
    if !outcome.unresolved.is_empty() {
        return Ok(false);
    }
    Ok(export_xliff(&outcome.document) == exported)
}

// --- MessageFormat 2 ---------------------------------------------------------

fn escape_mf2_pattern(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(character);
            }
            other => out.push(other),
        }
    }
    out
}

/// An MF2 pattern of a text that may carry the `{n}` count placeholder of a
/// plural message: `{n}` becomes the `{$count}` placeholder of the selector.
fn mf2_variant_text(text: &str, count_variable: Option<&str>) -> String {
    let Some(variable) = count_variable else {
        return escape_mf2_pattern(text);
    };
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("{n}") {
        out.push_str(&escape_mf2_pattern(&rest[..at]));
        out.push_str(&format!("{{${variable}}}"));
        rest = &rest[at + 3..];
    }
    out.push_str(&escape_mf2_pattern(rest));
    out
}

/// The MF2 variable a selector expression binds: a literal becomes a
/// `.local`, an identifier becomes an `.input`, and any other expression is
/// lifted to an input named `$selector`.
fn mf2_selector(selector: &str, kind: &str) -> (String, String) {
    let trimmed = selector.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let escaped = inner.replace('\\', "\\\\").replace('|', "\\|");
        return (
            format!(".local $key = {{|{escaped}| :string}}"),
            "key".to_string(),
        );
    }
    if trimmed.parse::<f64>().is_ok() {
        return (
            format!(".local $count = {{{trimmed} :number}}"),
            "count".to_string(),
        );
    }
    let identifier: String = trimmed
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    let name = if identifier.is_empty()
        || identifier
            .chars()
            .next()
            .is_some_and(|character| character.is_ascii_digit())
    {
        "selector".to_string()
    } else {
        identifier
    };
    (format!(".input {{${name} :{kind}}}"), name)
}

fn mf2_key(key: &str) -> String {
    if key == "other" {
        return "*".to_string();
    }
    if !key.is_empty()
        && key.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
    {
        return key.to_string();
    }
    format!("|{}|", key.replace('\\', "\\\\").replace('|', "\\|"))
}

/// Render a Selagraph message expression as a MessageFormat 2 message.
pub fn mf2_message(message: &Message) -> String {
    match message {
        Message::Text(text) => escape_mf2_pattern(text),
        Message::Plural { selector, variants } => {
            let (preamble, variable) = mf2_selector(selector, "number");
            let mut out = String::new();
            out.push_str(&preamble);
            out.push('\n');
            out.push_str(&format!(".match ${variable}\n"));
            let mut other: Option<&Message> = None;
            for (key, variant) in variants {
                if key == "other" {
                    other = Some(variant);
                    continue;
                }
                let pattern = render_variant(variant, &variable, "number");
                out.push_str(&format!("when {} {{ {pattern} }}\n", mf2_key(key)));
            }
            if let Some(variant) = other {
                let pattern = render_variant(variant, &variable, "number");
                out.push_str(&format!("when * {{ {pattern} }}\n"));
            }
            out.trim_end().to_string()
        }
        Message::Select { selector, variants } => {
            let (preamble, variable) = mf2_selector(selector, "string");
            let mut out = String::new();
            out.push_str(&preamble);
            out.push('\n');
            out.push_str(&format!(".match ${variable}\n"));
            let mut other: Option<&Message> = None;
            for (key, variant) in variants {
                if key == "other" {
                    other = Some(variant);
                    continue;
                }
                let pattern = render_variant(variant, &variable, "string");
                out.push_str(&format!("when {} {{ {pattern} }}\n", mf2_key(key)));
            }
            if let Some(variant) = other {
                let pattern = render_variant(variant, &variable, "string");
                out.push_str(&format!("when * {{ {pattern} }}\n"));
            }
            out.trim_end().to_string()
        }
    }
}

fn render_variant(variant: &Message, variable: &str, kind: &str) -> String {
    match variant {
        Message::Text(text) => {
            if kind == "number" {
                mf2_variant_text(text, Some(variable))
            } else {
                escape_mf2_pattern(text)
            }
        }
        other => mf2_message(other).replace('\n', " "),
    }
}

/// The message texts of a document's values for one locale: the messages
/// declared in slots or content whose effective locale (the node's locale,
/// else the document's) is `locale`, and the entries of localized maps whose
/// tag is `locale`. The key is the structural path of the value.
pub fn messages_for_locale(document: &Document, locale: &str) -> Vec<(String, String)> {
    let document_locale = crate::parser::document_locale(&document.root);
    let mut out = Vec::new();
    collect_messages(
        &document.root,
        "document",
        &document_locale,
        locale,
        &mut out,
    );
    out
}

fn collect_messages(
    node: &Node,
    node_path: &str,
    inherited_locale: &str,
    locale: &str,
    out: &mut Vec<(String, String)>,
) {
    let effective = node
        .locale
        .as_deref()
        .filter(|locale| !locale.trim().is_empty())
        .unwrap_or(inherited_locale)
        .to_string();
    for (slot, value) in &node.slots {
        collect_messages_value(
            value,
            &format!("{node_path}.{slot}"),
            &effective,
            locale,
            out,
        );
    }
    for (index, value) in node.content.iter().enumerate() {
        collect_messages_value(
            value,
            &format!("{node_path}/content[{index}]"),
            &effective,
            locale,
            out,
        );
    }
}

fn collect_messages_value(
    value: &Value,
    path: &str,
    effective_locale: &str,
    locale: &str,
    out: &mut Vec<(String, String)>,
) {
    match value {
        Value::Text(text) => {
            if effective_locale == locale && !text.trim().is_empty() {
                out.push((path.to_string(), text.clone()));
            }
        }
        Value::Localized(map) => {
            if let Some(text) = map.get(locale) {
                if !text.trim().is_empty() {
                    out.push((path.to_string(), text.clone()));
                }
            }
        }
        Value::Node(child) => collect_messages(child, path, effective_locale, locale, out),
        Value::List(items) => {
            for (index, item) in items.iter().enumerate() {
                collect_messages_value(
                    item,
                    &format!("{path}[{index}]"),
                    effective_locale,
                    locale,
                    out,
                );
            }
        }
        Value::Map(map) => {
            for (key, item) in map {
                collect_messages_value(
                    item,
                    &format!("{path}.{key}"),
                    effective_locale,
                    locale,
                    out,
                );
            }
        }
        _ => {}
    }
}

/// The MessageFormat 2 bundle of one locale: a comment naming the key before
/// each MF2 message. A message expression is rendered as its MF2 `.input` /
/// `.local` / `.match` block; a plain localized string is an MF2 pattern.
pub fn mf2_for_locale(document: &Document, locale: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Selagraph MF2 bundle — locale {locale}\n"));
    for (path, text) in messages_for_locale(document, locale) {
        out.push('\n');
        out.push_str(&format!("# {path}\n"));
        if message::is_message(&text) {
            match message::parse(&text) {
                Ok(parsed) => out.push_str(&mf2_message(&parsed)),
                Err(_) => out.push_str(&escape_mf2_pattern(&text)),
            }
        } else {
            out.push_str(&escape_mf2_pattern(&text));
        }
        out.push('\n');
    }
    out
}

/// The placeholders of the diagnostic message templates, in the order the
/// engine's localization documents them.
pub const DIAGNOSTIC_PLACEHOLDERS: &[&str] = &["code", "path", "slot", "value", "detail"];

/// The MF2 bundle of the shipped diagnostic catalogue of `locale`: every
/// diagnostic code of the catalogue as an MF2 message, with the template's
/// `{name}` placeholders as MF2 `{$name}` placeholders.
pub fn mf2_diagnostic_bundle(locale: &str) -> String {
    let Some(catalog) = crate::locales::catalog(locale) else {
        return format!("# Selagraph diagnostic MF2 bundle — locale {locale} (no catalogue)\n");
    };
    let mut out = String::new();
    out.push_str(&format!(
        "# Selagraph diagnostic MF2 bundle — locale {locale}\n"
    ));
    for (code, template) in catalog {
        out.push('\n');
        out.push_str(&format!("# {code}\n"));
        out.push_str(&mf2_diagnostic_template(template));
        out.push('\n');
    }
    out
}

fn mf2_diagnostic_template(template: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find('{') {
        out.push_str(&escape_mf2_pattern(&rest[..at]));
        let Some(end) = rest[at..].find('}') else {
            out.push_str(&escape_mf2_pattern(&rest[at..]));
            return out;
        };
        let name = &rest[at + 1..at + end];
        if DIAGNOSTIC_PLACEHOLDERS.contains(&name) {
            out.push_str(&format!("{{${name}}}"));
        } else {
            out.push_str(&escape_mf2_pattern(&rest[at..at + end + 1]));
        }
        rest = &rest[at + end + 1..];
    }
    out.push_str(&escape_mf2_pattern(rest));
    out
}

/// The localization guide artifact: the shipped locales and their direction,
/// the diagnostic catalogue coverage, the XLIFF 2.2 conventions (unit and
/// segment identifiers, round trip) and the MF2 message rendering.
pub fn localization_guide() -> String {
    let locales = crate::locales::supported_locales();
    let mut out = String::new();
    out.push_str("# Selagraph localization guide\n\n");
    out.push_str("This guide is generated by the engine (`selagraph l10n guide`).\n\n");
    out.push_str("## Locales\n\n");
    out.push_str("| Locale | Direction | Diagnostic catalogue |\n|---|---|---|\n");
    for locale in &locales {
        let direction = if crate::locales::is_rtl(locale) {
            "right-to-left"
        } else {
            "left-to-right"
        };
        let count = crate::locales::catalog(locale)
            .map(|catalog| catalog.len())
            .unwrap_or(0);
        out.push_str(&format!("| `{locale}` | {direction} | {count} codes |\n"));
    }
    out.push_str("\nRight-to-left locale tags (rendered with `dir=\"rtl\"`): ");
    out.push_str("`ar`, `fa`, `he`, `ur`.\n\n");
    out.push_str("## XLIFF 2.2\n\n");
    out.push_str(
        "Export with `selagraph l10n xliff <file>` and import with\n\
         `selagraph l10n import <file> <xliff>`.\n\n\
         * The export is an XLIFF 2.2 document\n\
           (`urn:oasis:names:tc:xliff:document:2.2`) with one `<unit>` per\n\
           localizable value and locale and one `<segment>` per sentence or\n\
           line (ids `<unit-id>.s1`, `<unit-id>.s2`, …). Joining the segments\n\
           reproduces the original text byte for byte; a single-segment unit\n\
           keeps the `<unit-id>.s1` id.\n\
         * A unit identifier is derived from the structural path of the value\n\
           and its locale (`document.title.en`); it is stable across runs and\n\
           across an export → import → export round trip.\n\
         * Each unit carries `<note>` elements naming the structural path, the\n\
           slot (where the value is a slot value), the locale, and — where a\n\
           text splits into several segments or carries inline markup —\n\
           `segments=<n>` and `inline=<n>`.\n\
         * Inline markup is preserved as XLIFF inline code: a `{ expr }`\n\
           interpolation is an opaque `<ph id=\"phN\" dataRef=\"{ expr }\"/>`,\n\
           and an inline construct `{ type: footnote | A note. }` exports its\n\
           head and closing brace as `<ph>` placeholders around the\n\
           translatable body so the construct syntax round-trips unchanged.\n\
         * Import writes the `<target>` of each segment (the `<source>` where no\n\
           target is present) into the document, concatenating the segments\n\
           and reconstructing inline placeholders from their `dataRef`: a\n\
           localized map gains the locale's entry; a plain text value\n\
           translated to another locale becomes a localized map carrying the\n\
           original text in the node's locale and the translation in the\n\
           target locale.\n\
         * A unit naming a path the document does not have is reported as\n\
           unresolved, never silently dropped.\n\n",
    );
    out.push_str("## MessageFormat 2\n\n");
    out.push_str(
        "Export with `selagraph l10n mf2 <file> --locale <tag>`.\n\n\
         * A localized string is an MF2 pattern; `\\`, `{` and `}` are escaped\n\
           with a backslash, so inline markup such as `{ type: footnote | … }`\n\
           or `{ xref(#tab-1) }` stays as literal text in the pattern.\n\
         * `message(plural(<selector>) { … })` is an MF2 `.input {$count :number}`\n\
           (or `.local` for a literal selector), `.match $count` and one\n\
           `when <category> { … }` per variant, with `other` as `when *`; the\n\
           `{n}` count placeholder of a variant becomes `{$count}`.\n\
         * `message(select(<selector>) { … })` is `.input {$<name> :string}`,\n\
           `.match $<name>` and one `when <key>` per variant, with `other` as\n\
           `when *`.\n\
         * A selector expression that is not a literal or an identifier is\n\
           lifted to an input (`$selector`) that the host binds.\n\
         * The diagnostic catalogue of a locale exports as an MF2 bundle with\n\
           the template placeholders `{code}`, `{path}`, `{slot}`, `{value}`\n\
           and `{detail}` as `{$code}`, `{$path}`, `{$slot}`, `{$value}` and\n\
           `{$detail}` (`selagraph l10n mf2 --locale <tag> --diagnostics`).\n\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_and_unescape_round_trip() {
        let text = "Rice & <grain> \"quoted\" 'single' — 日本語";
        let escaped = escape_xml(text);
        assert!(escaped.contains("&amp;"));
        assert_eq!(unescape_xml(&escaped), text);
        assert_eq!(unescape_xml("&#x41;&#66;"), "AB");
    }

    #[test]
    fn mf2_renders_plural_and_select_messages() {
        let plural =
            message::parse(r#"message(plural(1) { one: "1 clause", other: "{n} clauses" })"#)
                .expect("the plural message parses");
        let mf2 = mf2_message(&plural);
        assert!(mf2.contains(".local $count = {1 :number}"), "{mf2}");
        assert!(mf2.contains(".match $count"), "{mf2}");
        assert!(mf2.contains("when one { 1 clause }"), "{mf2}");
        assert!(mf2.contains("when * { {$count} clauses }"), "{mf2}");

        let select =
            message::parse(r#"message(select(obligation) { normative: "shall", other: "may" })"#)
                .expect("the select message parses");
        let mf2 = mf2_message(&select);
        assert!(mf2.contains(".input {$obligation :string}"), "{mf2}");
        assert!(mf2.contains(".match $obligation"), "{mf2}");
        assert!(mf2.contains("when normative { shall }"), "{mf2}");
        assert!(mf2.contains("when * { may }"), "{mf2}");
    }

    #[test]
    fn mf2_diagnostic_templates_turn_placeholders_into_mf2_placeholders() {
        let mf2 = mf2_diagnostic_template("line {line}: {detail} at {path} ({code})");
        assert_eq!(mf2, "line \\{line\\}: {$detail} at {$path} ({$code})");
    }

    #[test]
    fn nmtokens_are_xml_names() {
        assert_eq!(
            nmtoken("document/#clause-1.title"),
            "document--clause-1.title"
        );
        assert_eq!(nmtoken("1a"), "u1a");
        assert_eq!(nmtoken(""), "u");
    }
}

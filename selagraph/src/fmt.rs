//! The canonical text formatter (Selagraph Core II, *Normalizations*; G5,
//! *The formatter*).
//!
//! [`format()`] reads a document through the engine's parser and writes it back
//! in its canonical text form. The formatter is line oriented and
//! whitespace-preserving where the graph is concerned: it never changes a
//! value, a prose run, a code fence or a data block, so re-parsing the
//! formatted text yields the same model graph
//! (`parse(format(x)) == parse(x)`). Formatting is idempotent: formatting a
//! formatted document changes nothing.
//!
//! The normalizations it applies:
//!
//! * line endings are unified to `\n` and runs of blank lines collapse to one
//!   (outside code fences and `key: |` text blocks);
//! * a heading is `~~ Title` with the exact tilde count of its depth and one
//!   space before the trimmed title, or a bare `~~` when untitled;
//! * a declaration is `key: value` — one space after the colon, no space
//!   before it, the value trimmed;
//! * a list literal is `[a, b]` and a map literal `{ k: v, k2: v2 }`: no
//!   padding inside the brackets beyond one space, one space after each comma
//!   and colon, entries in authored order (so a repeated key keeps its last
//!   value);
//! * a one-line map or component is `key: { k: v }` / `head { k: v }`, and an
//!   inline construct `{ type: …, slot: … | content }` has its declaration
//!   head normalized while its content is kept as authored;
//! * a list item is `- text`, `* text` or `1. text` with one space after the
//!   marker, and a table row is `| cell` with one space after the bar;
//! * an anchor is `[[id]]`;
//! * in a delimiter-style document the body of a brace block is indented two
//!   spaces per brace level and a `key: |` text block's body one level deeper;
//!   a document that nests by indentation (`nesting: indentation`, or an
//!   indented body after an empty declaration) keeps its authored indentation;
//! * a comment and a statement keep their text with the marker normalized.
//!
//! Normalizations that would change the graph are deliberately left to the
//! model layer: metadata nesting (`a.b: v` and `a { b: v }` produce a map and
//! a node, which are not the same graph), constructor-to-field form,
//! paragraph reflow (it would change the text value), and derived-to-authored
//! (an evaluation, not a formatting).

use std::path::Path;

use crate::core::Diagnostic;

/// Format a Selagraph document in its canonical text form.
///
/// The source is read through [`crate::parser::parse`] first; a document that
/// does not parse returns its diagnostics and no text. On success the
/// canonical text is returned, and re-parsing it yields the model graph of
/// the source.
pub fn format(source: &str) -> Result<String, Vec<Diagnostic>> {
    format_with_base(source, None)
}

/// Format a Selagraph document, resolving the paths of its model imports
/// relative to `base`, the directory of the document.
///
/// The same as [`format()`], with the base directory [`crate::parser::parse_with_base`]
/// uses.
pub fn format_with_base(source: &str, base: Option<&Path>) -> Result<String, Vec<Diagnostic>> {
    crate::parser::parse_with_base(source, base)?;
    Ok(format_text(source))
}

/// Round-trip a document through its canonical form (Core II, *Round trip*):
/// format the source, parse the formatted text and compare the two graphs by
/// graph equality.
///
/// The result is the loss report — the path of every difference between the
/// graphs ([`crate::core::graph_differences`]) — which is empty when the
/// round trip preserves the graph and names every difference otherwise. A
/// source that does not parse, or whose canonical form does not parse,
/// returns the diagnostics of the parse.
pub fn round_trip(source: &str, base: Option<&Path>) -> Result<Vec<String>, Vec<Diagnostic>> {
    let original = crate::parser::parse_with_base(source, base)?;
    let formatted = format_with_base(source, base)?;
    let again = crate::parser::parse_with_base(&formatted, base)?;
    Ok(crate::core::graph_differences(&original.root, &again.root))
}

/// The kind of one line of a document (Selagraph R7, *Grammar reference*).
///
/// The classification follows the `block_item` alternatives of the grammar so
/// that a line is recognized as the construct the parser reads it as.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Blank,
    Comment,
    FenceOpen(Option<String>),
    Heading { tildes: String, title: String },
    BadHeading,
    Anchor(String),
    OpenBrace,
    CloseBrace,
    MapBlockOpen(String),
    GroupBlockOpen(String),
    OneLineBlock(String),
    OneLineMap { key: String, body: String },
    OneLineGroup { head: String, body: String },
    TableRow(String),
    ListItem { marker: String, text: String },
    Declaration { key: String, value: String },
    Statement { keyword: String, text: String },
    Paragraph,
}

/// The canonical text of a source that has already parsed: the text pass of
/// [`format()`] without its parse gate.
///
/// The caller is responsible for the parse: [`format_with_base`] parses the
/// source first so a document with diagnostics returns them, while a caller
/// that already holds the parse result (the language server's document cache)
/// formats without parsing again.
pub fn format_text(source: &str) -> String {
    let lines: Vec<&str> = source
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let reindent = !indentation_sensitive(&lines);
    let mut out: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let mut in_fence = false;
    let mut text_block: Option<usize> = None;
    let mut text_block_blanks = 0usize;
    let mut pending_blank = false;

    for line in &lines {
        let (indent_str, rest) = split_leading(line);
        let indent = indent_str.chars().count();
        if in_fence {
            let trimmed = rest.trim_matches(is_space);
            if trimmed == "```" {
                let prefix = if reindent {
                    canonical_indent(depth)
                } else {
                    indent_str.to_string()
                };
                out.push(format!("{prefix}```"));
                in_fence = false;
            } else {
                out.push((*line).to_string());
            }
            continue;
        }
        let content = rest.trim_start_matches(is_space);
        let trimmed = content.trim_end_matches(is_space);
        let kind = classify(trimmed);
        if let Some(block_indent) = text_block {
            match &kind {
                Kind::Blank => {
                    text_block_blanks += 1;
                    continue;
                }
                Kind::Paragraph if indent > block_indent => {
                    for _ in 0..text_block_blanks {
                        out.push(String::new());
                    }
                    text_block_blanks = 0;
                    let prefix = if reindent {
                        canonical_indent(depth + 1)
                    } else {
                        indent_str.to_string()
                    };
                    out.push(format!("{prefix}{rest}"));
                    continue;
                }
                _ => {
                    text_block = None;
                    if text_block_blanks > 0 {
                        pending_blank = true;
                    }
                    text_block_blanks = 0;
                }
            }
        }
        if matches!(kind, Kind::Blank) {
            pending_blank = true;
            continue;
        }
        let mut prefix = if reindent {
            canonical_indent(depth)
        } else {
            indent_str.to_string()
        };
        let text = match kind {
            Kind::Blank => unreachable!(),
            Kind::Comment => trimmed.to_string(),
            Kind::FenceOpen(language) => {
                in_fence = true;
                match language {
                    Some(language) => format!("```{language}"),
                    None => "```".to_string(),
                }
            }
            Kind::Heading { tildes, title } => {
                if title.is_empty() {
                    tildes
                } else {
                    format!("{tildes} {title}")
                }
            }
            Kind::BadHeading => trimmed.to_string(),
            Kind::Anchor(id) => format!("[[{id}]]"),
            Kind::OpenBrace => {
                depth += 1;
                "{".to_string()
            }
            Kind::CloseBrace => {
                depth = depth.saturating_sub(1);
                if reindent {
                    prefix = canonical_indent(depth);
                }
                "}".to_string()
            }
            Kind::MapBlockOpen(key) => {
                depth += 1;
                format!("{key}: {{")
            }
            Kind::GroupBlockOpen(head) => {
                depth += 1;
                format!("{head} {{")
            }
            Kind::OneLineBlock(body) => {
                let normalized = if starts_with_type_declaration(&body) {
                    normalize_inline_body(&body)
                } else {
                    body.trim().to_string()
                };
                if normalized.is_empty() {
                    "{ }".to_string()
                } else {
                    format!("{{ {normalized} }}")
                }
            }
            Kind::OneLineMap { key, body } => {
                let body = normalize_declarations(&body);
                if body.is_empty() {
                    format!("{key}: {{}}")
                } else {
                    format!("{key}: {{ {body} }}")
                }
            }
            Kind::OneLineGroup { head, body } => {
                let body = normalize_declarations(&body);
                if body.is_empty() {
                    format!("{head} {{ }}")
                } else {
                    format!("{head} {{ {body} }}")
                }
            }
            Kind::TableRow(text) => {
                if text.is_empty() {
                    "|".to_string()
                } else {
                    format!("| {text}")
                }
            }
            Kind::ListItem { marker, text } => {
                if text.is_empty() {
                    format!("{marker} ")
                } else {
                    format!("{marker} {text}")
                }
            }
            Kind::Declaration { key, value } => {
                let value = value.trim();
                let normalized = if value.is_empty() {
                    String::new()
                } else if value == "|" {
                    "|".to_string()
                } else {
                    normalize_value(value)
                };
                if value == "|" {
                    text_block = Some(indent);
                }
                if normalized.is_empty() {
                    format!("{key}:")
                } else {
                    format!("{key}: {normalized}")
                }
            }
            Kind::Statement { keyword, text } => {
                if text.is_empty() {
                    format!("{keyword} ")
                } else {
                    format!("{keyword} {text}")
                }
            }
            Kind::Paragraph => {
                let line = format!("{prefix}{rest}");
                emit(&mut out, &mut pending_blank, line);
                continue;
            }
        };
        emit(&mut out, &mut pending_blank, format!("{prefix}{text}"));
    }

    if out.is_empty() {
        String::new()
    } else {
        let mut text = out.join("\n");
        text.push('\n');
        text
    }
}

fn emit(out: &mut Vec<String>, pending_blank: &mut bool, line: String) {
    if *pending_blank {
        if !out.is_empty() && out.last().is_some_and(|last| !last.is_empty()) {
            out.push(String::new());
        }
        *pending_blank = false;
    }
    out.push(line);
}

fn canonical_indent(depth: usize) -> String {
    "  ".repeat(depth)
}

fn is_space(character: char) -> bool {
    character == ' ' || character == '\t'
}

fn split_leading(line: &str) -> (&str, &str) {
    let end = line
        .find(|character| !is_space(character))
        .unwrap_or(line.len());
    (&line[..end], &line[end..])
}

fn is_name_segment(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
}

fn is_dotted_name(text: &str) -> bool {
    !text.is_empty() && text.split('.').all(is_name_segment)
}

/// Whether the whole document nests by indentation: a `nesting: indentation`
/// declaration (alone or in a `document` group), or any empty declaration
/// followed by a deeper-indented line.
fn indentation_sensitive(lines: &[&str]) -> bool {
    let mut in_fence = false;
    let mut entries: Vec<(usize, Kind)> = Vec::new();
    for line in lines {
        let (indent_str, rest) = split_leading(line);
        let trimmed = rest.trim_matches(is_space);
        if in_fence {
            if trimmed == "```" {
                in_fence = false;
            }
            continue;
        }
        let indent = indent_str.chars().count();
        let kind = classify(trimmed);
        if matches!(kind, Kind::FenceOpen(_)) {
            in_fence = true;
            continue;
        }
        if let Kind::Declaration { key, value } = &kind {
            if key == "nesting" && value.trim() == "indentation" {
                return true;
            }
        }
        if let Kind::OneLineGroup { head, body } = &kind {
            if head == "document" && declares_nesting_indentation(body) {
                return true;
            }
        }
        entries.push((indent, kind));
    }
    for (index, (indent, kind)) in entries.iter().enumerate() {
        let Kind::Declaration { value, .. } = kind else {
            continue;
        };
        if !value.trim().is_empty() {
            continue;
        }
        let mut next = index + 1;
        while next < entries.len() && matches!(entries[next].1, Kind::Blank) {
            next += 1;
        }
        if next < entries.len() && entries[next].0 > *indent {
            return true;
        }
    }
    false
}

fn declares_nesting_indentation(body: &str) -> bool {
    for part in split_top_level(body) {
        if let Some(index) = find_top_level_colon(&part) {
            let key = part[..index].trim();
            let value = part[index + 1..].trim();
            if key == "nesting" && value == "indentation" {
                return true;
            }
        }
    }
    false
}

fn classify(trimmed: &str) -> Kind {
    if trimmed.is_empty() {
        return Kind::Blank;
    }
    if trimmed.starts_with("//") {
        return Kind::Comment;
    }
    if let Some(after) = trimmed.strip_prefix("```") {
        if after.is_empty() || is_name_segment(after) {
            return Kind::FenceOpen((!after.is_empty()).then(|| after.to_string()));
        }
    }
    let tildes = trimmed
        .chars()
        .take_while(|&character| character == '~')
        .count();
    if tildes >= 2 {
        let rest = &trimmed[tildes..];
        if rest.is_empty() || rest.starts_with(is_space) {
            if tildes <= 6 {
                return Kind::Heading {
                    tildes: "~".repeat(tildes),
                    title: rest.trim().to_string(),
                };
            }
            return Kind::BadHeading;
        }
    }
    if let Some(inner) = trimmed.strip_prefix("[[") {
        if let Some(end) = inner.find("]]") {
            let after = &inner[end + 2..];
            if after.chars().all(is_space) && !inner[..end].trim().is_empty() {
                return Kind::Anchor(inner[..end].trim().to_string());
            }
        }
    }
    if trimmed == "{" {
        return Kind::OpenBrace;
    }
    if trimmed == "}" {
        return Kind::CloseBrace;
    }
    if let Some((key, rest)) = parse_declaration_prefix(trimmed) {
        let rest = rest.trim_start_matches(is_space);
        if rest == "{" {
            return Kind::MapBlockOpen(key.to_string());
        }
        if rest.starts_with('{') && balanced_span(rest, '{', '}') {
            let body = &rest[1..rest.len() - 1];
            if !body.trim().is_empty() {
                return Kind::OneLineMap {
                    key: key.to_string(),
                    body: body.to_string(),
                };
            }
        }
    }
    if trimmed.ends_with('{') && brace_delta(trimmed) == 1 {
        let head = trimmed[..trimmed.len() - 1].trim_end_matches(is_space);
        if !head.is_empty() {
            return Kind::GroupBlockOpen(head.to_string());
        }
    }
    if let Some(index) = trimmed.find('{') {
        if trimmed.ends_with('}') {
            let head = trimmed[..index].trim_end_matches(is_space);
            let span = &trimmed[index..];
            if is_dotted_name(head) && balanced_span(span, '{', '}') {
                let body = &span[1..span.len() - 1];
                if !body.trim().is_empty() {
                    return Kind::OneLineGroup {
                        head: head.to_string(),
                        body: body.to_string(),
                    };
                }
            }
        }
    }
    if trimmed.starts_with('{') && trimmed.ends_with('}') && balanced_span(trimmed, '{', '}') {
        let body = &trimmed[1..trimmed.len() - 1];
        if !body.trim().is_empty() {
            return Kind::OneLineBlock(body.to_string());
        }
    }
    if let Some(text) = trimmed.strip_prefix('|') {
        return Kind::TableRow(text.trim().to_string());
    }
    if let Some((marker, text)) = parse_list_item(trimmed) {
        return Kind::ListItem { marker, text };
    }
    if let Some((key, value)) = parse_declaration_prefix(trimmed) {
        return Kind::Declaration {
            key: key.to_string(),
            value: value.trim().to_string(),
        };
    }
    for keyword in ["use", "include", "data", "let", "assert"] {
        if let Some(after) = trimmed.strip_prefix(keyword) {
            if after.starts_with(is_space) {
                return Kind::Statement {
                    keyword: keyword.to_string(),
                    text: after.trim().to_string(),
                };
            }
        }
    }
    Kind::Paragraph
}

fn parse_declaration_prefix(text: &str) -> Option<(&str, &str)> {
    let colon = text.find(':')?;
    let before = &text[..colon];
    let key = before.trim_end_matches(is_space);
    if key.is_empty() || !is_dotted_name(key) {
        return None;
    }
    Some((key, &text[colon + 1..]))
}

fn parse_list_item(text: &str) -> Option<(String, String)> {
    let mut chars = text.char_indices();
    let first = chars.next()?.1;
    if first == '*' || first == '-' {
        let rest = &text[first.len_utf8()..];
        if rest.starts_with(is_space) {
            return Some((first.to_string(), rest.trim().to_string()));
        }
        return None;
    }
    if !first.is_ascii_digit() {
        return None;
    }
    let digits: String = text
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    let after = &text[digits.len()..];
    let rest = after.strip_prefix('.')?;
    if rest.starts_with(is_space) {
        return Some((format!("{digits}."), rest.trim().to_string()));
    }
    None
}

fn starts_with_type_declaration(body: &str) -> bool {
    let trimmed = body.trim_start_matches(is_space);
    match trimmed.strip_prefix("type") {
        Some(rest) => rest.trim_start_matches(is_space).starts_with(':'),
        None => false,
    }
}

/// Whether `text` starts with `open` and the matching `close` is its last
/// character, ignoring escapes and quoted strings.
fn balanced_span(text: &str, open: char, close: char) -> bool {
    if !text.starts_with(open) {
        return false;
    }
    let mut depth = 0i32;
    let mut in_quotes = false;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            other if other == open && !in_quotes => depth += 1,
            other if other == close && !in_quotes => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
                if depth == 0 {
                    return index + character.len_utf8() == text.len();
                }
            }
            _ => {}
        }
    }
    false
}

fn brace_delta(text: &str) -> i32 {
    let mut delta = 0;
    let mut in_quotes = false;
    let mut escaped = false;
    for character in text.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '{' if !in_quotes => delta += 1,
            '}' if !in_quotes => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn is_annotation_entry(text: &str) -> bool {
    let target: String = text
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    !target.is_empty() && text[target.len()..].starts_with('|')
}

fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut current = String::new();
    for character in text.chars() {
        match character {
            '"' => {
                in_quotes = !in_quotes;
                current.push(character);
            }
            '[' | '{' if !in_quotes => {
                depth += 1;
                current.push(character);
            }
            ']' | '}' if !in_quotes => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            ',' if !in_quotes && depth == 0 => {
                parts.push(current.clone());
                current.clear();
            }
            other => current.push(other),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
        .into_iter()
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

fn find_top_level_colon(text: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_quotes = false;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '{' | '[' if !in_quotes => depth += 1,
            '}' | ']' if !in_quotes => depth -= 1,
            ':' if !in_quotes && depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

fn split_inline_bar(body: &str) -> (&str, Option<&str>) {
    let bytes = body.as_bytes();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => in_quotes = !in_quotes,
            b'{' if !in_quotes => depth += 1,
            b'}' if !in_quotes => depth = depth.saturating_sub(1),
            b'|' if !in_quotes && depth == 0 => {
                if bytes.get(index + 1) == Some(&b'>') {
                    index += 2;
                    continue;
                }
                return (&body[..index], Some(&body[index + 1..]));
            }
            _ => {}
        }
        index += 1;
    }
    (body, None)
}

fn normalize_declarations(body: &str) -> String {
    let mut parts = Vec::new();
    for part in split_top_level(body) {
        if let Some(index) = find_top_level_colon(&part) {
            let key = part[..index].trim();
            let value = normalize_value(part[index + 1..].trim());
            if value.is_empty() {
                parts.push(format!("{key}:"));
            } else {
                parts.push(format!("{key}: {value}"));
            }
        } else {
            parts.push(part);
        }
    }
    parts.join(", ")
}

fn normalize_inline_body(body: &str) -> String {
    let trimmed = body.trim();
    if is_annotation_entry(trimmed) {
        return trimmed.to_string();
    }
    let (head, content) = split_inline_bar(trimmed);
    let head = normalize_declarations(head.trim());
    match content {
        Some(content) => {
            let content = content.trim();
            if head.is_empty() {
                if content.is_empty() {
                    "|".to_string()
                } else {
                    format!("| {content}")
                }
            } else if content.is_empty() {
                format!("{head} |")
            } else {
                format!("{head} | {content}")
            }
        }
        None => head,
    }
}

fn normalize_value(raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return String::new();
    }
    if text.starts_with('[') && text.ends_with(']') && balanced_span(text, '[', ']') {
        let inner = &text[1..text.len() - 1];
        let items: Vec<String> = split_top_level(inner)
            .into_iter()
            .map(|item| normalize_value(&item))
            .filter(|item| !item.is_empty())
            .collect();
        if items.is_empty() {
            return "[]".to_string();
        }
        return format!("[{}]", items.join(", "));
    }
    if text.starts_with('{') && text.ends_with('}') && balanced_span(text, '{', '}') {
        let inner = &text[1..text.len() - 1];
        if inner.trim().is_empty() {
            return "{}".to_string();
        }
        if split_top_level(inner).iter().any(|part| part.contains(':')) {
            let body = normalize_declarations(inner);
            if body.is_empty() {
                return "{}".to_string();
            }
            return format!("{{ {body} }}");
        }
        return format!("{{ {} }}", inner.trim());
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(source: &str) -> crate::core::Document {
        crate::parser::parse(source)
            .unwrap_or_else(|diagnostics| panic!("{diagnostics:?} for {source:?}"))
    }

    #[test]
    fn declarations_headings_and_blocks_are_canonical() {
        let source = "~~   Scope\ntype:iso-standard.section.scope\nid:   clause-1\n\n\n{\ntype: iso-standard.section.scope\nid:   sample-1\ntags:[a,b]\norigin: { x:1,y:2 }\ntitle: { en:\"Scope\", fr:\"Domaine\" }\n}\n";
        let formatted = format(source).expect("the document parses");
        let expected = "~~ Scope\ntype: iso-standard.section.scope\nid: clause-1\n\n{\n  type: iso-standard.section.scope\n  id: sample-1\n  tags: [a, b]\n  origin: { x: 1, y: 2 }\n  title: { en: \"Scope\", fr: \"Domaine\" }\n}\n";
        assert_eq!(formatted, expected);
        assert_eq!(parse_ok(source), parse_ok(&formatted));
        assert_eq!(format(&formatted).unwrap(), formatted);
    }

    #[test]
    fn an_invalid_document_returns_its_diagnostics() {
        let diagnostics = format("{\ntype: note\n").unwrap_err();
        assert_eq!(diagnostics[0].code, "SG-Lex-002");
    }

    #[test]
    fn a_text_block_keeps_its_body_indented() {
        let source =
            "~~ Scope\ntype: iso-standard.section.scope\nbody: |\n  first line\n\n  second line\n";
        let formatted = format(source).expect("the document parses");
        assert_eq!(
            formatted,
            "~~ Scope\ntype: iso-standard.section.scope\nbody: |\n  first line\n\n  second line\n"
        );
        assert_eq!(parse_ok(source), parse_ok(&formatted));
    }

    #[test]
    fn an_indented_document_keeps_its_indentation() {
        let source =
            "nesting: indentation\n\n~~ Scope\n  type: iso-standard.section.scope\n\n  Body.\n";
        let formatted = format(source).expect("the document parses");
        assert_eq!(formatted, source);
        assert_eq!(parse_ok(source), parse_ok(&formatted));

        let opened = "identifier:\n  docnumber: 17301\n";
        let formatted = format(opened).expect("the document parses");
        assert_eq!(formatted, opened);
        assert_eq!(parse_ok(opened), parse_ok(&formatted));
    }

    #[test]
    fn a_code_fence_body_is_preserved() {
        let source = "```ruby\n  puts  { x }\n```\n";
        let formatted = format(source).expect("the document parses");
        assert_eq!(formatted, source);
        assert_eq!(parse_ok(source), parse_ok(&formatted));
    }

    #[test]
    fn every_sample_round_trips_to_the_same_graph() {
        // Samples declare bare `use relaton` imports; hold the registry env
        // lock so a registry test's temporary `SELAGRAPH_REGISTRY` is not
        // observed while this test parses them.
        let _env = crate::registry::ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples");
        let entries = std::fs::read_dir(&directory).expect("the samples directory reads");
        let parse = |source: &str| {
            crate::parser::parse_with_base(source, Some(&directory))
                .unwrap_or_else(|diagnostics| panic!("{diagnostics:?} for {source:?}"))
        };
        let mut count = 0;
        for entry in entries {
            let path = entry.expect("the entry reads").path();
            if path.extension().is_none_or(|extension| extension != "sel") {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("the sample reads");
            let formatted = format_with_base(&source, Some(&directory))
                .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
            assert_eq!(
                parse(&source),
                parse(&formatted),
                "{} changes the graph",
                path.display()
            );
            assert_eq!(
                format_with_base(&formatted, Some(&directory)).unwrap(),
                formatted,
                "{} is not idempotent",
                path.display()
            );
            count += 1;
        }
        assert_eq!(count, 21);
    }

    #[test]
    fn a_canonical_round_trip_is_lossless() {
        let source = "~~ Scope\ntype:   iso-standard.section.scope\n\nBody.\n";
        let report = round_trip(source, None).expect("the document round-trips");
        assert!(report.is_empty(), "{report:?}");
    }
}

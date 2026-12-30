//! Inline constructs (Core I, *Text as nodes*; *Inline constructs*).
//!
//! A braced span in content whose first declaration is `type:` is an inline
//! construct: a typed inline node `{ type: footnote | determined as in ISO
//! 712 }`. The constructs are read from the content text of the document's
//! nodes, in document order.

use std::collections::BTreeMap;

use crate::core::{Document, Node, Value};

/// A typed inline span written in content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inline {
    /// The type value of the construct (`footnote`, `ruby`, …).
    pub type_value: String,
    /// The declarations of the construct's head, by key, other than `type`.
    pub slots: BTreeMap<String, String>,
    /// The content after the bar, where the construct writes one.
    pub content: Option<String>,
}

/// Every inline construct of a document's content, in document order.
///
/// Both forms are read: a braced inline construct (`{ type: … | … }`) and
/// every shorthand declared in the shared set or in a model profile
/// (`shorthand strong: "**"` expands `**text**` to an inline construct of type
/// `strong`).
pub fn inlines(document: &Document) -> Vec<Inline> {
    let shorthands = shorthands(document);
    let mut out = Vec::new();
    collect_node(&document.root, &shorthands, &mut out);
    out
}

/// A shorthand spelling: the marker text and the inline type it expands to.
struct Shorthand {
    marker: Vec<char>,
    type_value: String,
}

/// The shorthand set in scope for a document: the shared set of Core I,
/// overlaid by the shorthands the loaded model profiles declare, longest
/// marker first so `~~` beats `~`.
fn shorthands(document: &Document) -> Vec<Shorthand> {
    let mut by_marker: BTreeMap<String, String> = [
        ("**", "strong"),
        ("~~", "strike"),
        ("==", "highlight"),
        ("`", "code"),
        ("_", "emphasis"),
        ("^", "superscript"),
        ("~", "subscript"),
    ]
    .into_iter()
    .map(|(marker, type_value)| (marker.to_string(), type_value.to_string()))
    .collect();
    for module in document.vocabulary.modules.values() {
        for profile in &module.profiles {
            for shorthand in &profile.shorthands {
                if !shorthand.value.is_empty() && !shorthand.name.is_empty() {
                    by_marker.insert(shorthand.value.clone(), shorthand.name.clone());
                }
            }
        }
    }
    let mut shorthands: Vec<Shorthand> = by_marker
        .into_iter()
        .map(|(marker, type_value)| Shorthand {
            marker: marker.chars().collect(),
            type_value,
        })
        .collect();
    shorthands.sort_by(|left, right| {
        right
            .marker
            .len()
            .cmp(&left.marker.len())
            .then_with(|| right.marker.cmp(&left.marker))
    });
    shorthands
}

fn collect_node(node: &Node, shorthands: &[Shorthand], out: &mut Vec<Inline>) {
    for value in &node.content {
        collect_value(value, shorthands, out);
    }
    for value in node.slots.values() {
        collect_nodes(value, shorthands, out);
    }
}

/// Collect the inline constructs of a content value and the content nodes it
/// holds.
fn collect_value(value: &Value, shorthands: &[Shorthand], out: &mut Vec<Inline>) {
    match value {
        Value::Text(text) => collect_text(text, shorthands, out),
        Value::Node(child) => collect_node(child, shorthands, out),
        Value::List(items) => {
            for item in items {
                collect_value(item, shorthands, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_value(item, shorthands, out);
            }
        }
        _ => {}
    }
}

/// Descend into the content nodes a slot value holds; text slots are slot
/// values and not content.
fn collect_nodes(value: &Value, shorthands: &[Shorthand], out: &mut Vec<Inline>) {
    match value {
        Value::Node(child) => collect_node(child, shorthands, out),
        Value::List(items) => {
            for item in items {
                collect_nodes(item, shorthands, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_nodes(item, shorthands, out);
            }
        }
        _ => {}
    }
}

fn collect_text(text: &str, shorthands: &[Shorthand], out: &mut Vec<Inline>) {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '{' => match matching_brace(&chars, index) {
                Some(end) => {
                    let inner: String = chars[index + 1..end].iter().collect();
                    if let Some(inline) = parse_inline(&inner) {
                        out.push(inline);
                    }
                    index = end + 1;
                }
                None => break,
            },
            _ => {
                if let Some((inline, end)) = match_shorthand(&chars, index, shorthands) {
                    out.push(inline);
                    index = end;
                } else {
                    index += 1;
                }
            }
        }
    }
}

/// Match a shorthand marker at `index`, returning the expanded inline
/// construct and the character index after its closing marker.
fn match_shorthand(
    chars: &[char],
    index: usize,
    shorthands: &[Shorthand],
) -> Option<(Inline, usize)> {
    for shorthand in shorthands {
        let marker = &shorthand.marker;
        if marker.is_empty() || index + marker.len() >= chars.len() {
            continue;
        }
        if chars[index..index + marker.len()] != marker[..] {
            continue;
        }
        if marker.len() == 1 {
            let marker_char = marker[0];
            if (marker_char.is_alphanumeric() || marker_char == '_')
                && index > 0
                && (chars[index - 1].is_alphanumeric() || chars[index - 1] == '_')
            {
                continue;
            }
        }
        let content_start = index + marker.len();
        if chars.get(content_start).is_some_and(|c| c.is_whitespace()) {
            continue;
        }
        let close = find_closing_marker(chars, content_start, marker)?;
        if close == content_start {
            continue;
        }
        let content: String = chars[content_start..close].iter().collect();
        let end = close + marker.len();
        return Some((
            Inline {
                type_value: shorthand.type_value.clone(),
                slots: BTreeMap::new(),
                content: Some(content.trim().to_string()),
            },
            end,
        ));
    }
    None
}

/// The index of the closing occurrence of `marker` at or after `start`,
/// skipping escaped characters and requiring the character after the closing
/// marker not to extend a word.
fn find_closing_marker(chars: &[char], start: usize, marker: &[char]) -> Option<usize> {
    let mut index = start;
    while index + marker.len() <= chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index..index + marker.len()] == marker[..] {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn matching_brace(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for (offset, character) in chars[start..].iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '{' if !in_quotes => depth += 1,
            '}' if !in_quotes => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Read a braced span as an inline construct: its head declares `type` first,
/// then its slots, and its content follows the bar.
fn parse_inline(inner: &str) -> Option<Inline> {
    let trimmed = inner.trim();
    let (head, content) = split_bar(trimmed);
    let pairs = declaration_pairs(head);
    let mut type_value = None;
    let mut slots = BTreeMap::new();
    for (key, value) in pairs {
        if key == "type" {
            type_value = Some(value);
        } else {
            slots.insert(key, value);
        }
    }
    let type_value = type_value?;
    if type_value.is_empty() {
        return None;
    }
    Some(Inline {
        type_value,
        slots,
        content: content.map(|text| text.trim().to_string()),
    })
}

/// Split at the first bar outside quotes and nested braces; `|>` is the
/// pipeline operator, not a bar.
fn split_bar(text: &str) -> (&str, Option<&str>) {
    let bytes = text.as_bytes();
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
                return (&text[..index], Some(&text[index + 1..]));
            }
            _ => {}
        }
        index += 1;
    }
    (text, None)
}

/// Split `key: value, key: value` declarations on top-level commas.
fn declaration_pairs(head: &str) -> Vec<(String, String)> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut current = String::new();
    for character in head.chars() {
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
                parts.push(std::mem::take(&mut current));
            }
            other => current.push(other),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
        .into_iter()
        .filter_map(|part| {
            let (key, value) = part.split_once(':')?;
            Some((key.trim().to_string(), unquote(value.trim()).to_string()))
        })
        .collect()
}

fn unquote(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document_from(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    #[test]
    fn an_inline_construct_is_read_from_content_with_its_head_and_content() {
        let document = document_from(
            "The mass fraction of moisture{ type: footnote | determined as in ISO 712 }\nshall not exceed 15 %.\n",
        );
        assert_eq!(
            inlines(&document),
            vec![Inline {
                type_value: "footnote".to_string(),
                slots: BTreeMap::new(),
                content: Some("determined as in ISO 712".to_string()),
            }]
        );
    }

    #[test]
    fn an_interpolation_is_not_an_inline_construct() {
        let document = document_from("There are { count(sections) } sections.\n");
        assert!(inlines(&document).is_empty());
    }

    #[test]
    fn the_head_slots_of_an_inline_construct_are_named() {
        let document = document_from(
            "A ruby{ type: ruby, annotation: とうきょう, locale: \"ja-Hira\" | 東京 }.\n",
        );
        let found = inlines(&document);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].type_value, "ruby");
        assert_eq!(found[0].slots["annotation"], "とうきょう");
        assert_eq!(found[0].slots["locale"], "ja-Hira");
        assert_eq!(found[0].content.as_deref(), Some("東京"));
    }
}

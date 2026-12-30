//! Collections and cross-document references (Extension 11).
//!
//! A document that imports `collection` declares its members as `member`
//! blocks and refers to an anchor of another member as a cross-document
//! reference `{ xref(#docid#anchor) }`. A member whose file does not exist is
//! SG-Collection-001; a reference to a member the collection does not declare
//! is SG-Collection-003 (R3).

use std::path::Path;

use crate::core::{Diagnostic, Document, Node, Span, Value};

/// Report the collection diagnostics of a document that uses `collection`.
///
/// Members are resolved relative to `base`, the directory of the collection
/// document: without a base directory the reader does not resolve member
/// files, since a relative file cannot be looked up.
pub fn validate(document: &Document, base: Option<&Path>, diagnostics: &mut Vec<Diagnostic>) {
    if !uses_collection(&document.root) {
        return;
    }
    let mut members = Vec::new();
    collect_typed(&document.root, "member", &mut members);
    let mut member_ids: Vec<String> = Vec::new();
    for member in &members {
        if let Some(id) = &member.id {
            member_ids.push(id.clone());
        }
        if let Some(Value::Text(file)) = member.slots.get("file") {
            if let Some(base) = base {
                let path = resolve_member_path(file, base);
                match member_file_is_file(&path) {
                    Ok(true) => {}
                    Ok(false) => diagnostics.push(Diagnostic {
                        code: "SG-Collection-001".to_string(),
                        path: String::new(),
                        slot: Some("file".to_string()),
                        value: Some(file.clone()),
                        message: format!(
                            "the member file `{file}` does not read to a document: {} is not a file",
                            path.display()
                        ),
                        span: member.slot_span("file"),
                    }),
                    Err(error) => diagnostics.push(Diagnostic {
                        code: "SG-Collection-001".to_string(),
                        path: String::new(),
                        slot: Some("file".to_string()),
                        value: Some(file.clone()),
                        message: format!(
                            "the member file `{file}` does not exist: {}: {error}",
                            path.display()
                        ),
                        span: member.slot_span("file"),
                    }),
                }
            }
        }
    }
    let mut texts = Vec::new();
    collect_content_texts(&document.root, &mut texts);
    for (text, base_span) in texts {
        for (start, end, member, anchor) in cross_document_references_with_offsets(&text) {
            if !member_ids.iter().any(|id| id == &member) {
                let span = base_span.and_then(|span| {
                    let char_offset = text[..start].chars().count();
                    let length = text[start..end].chars().count();
                    span.subspan(&text, char_offset, length)
                });
                diagnostics.push(Diagnostic {
                    code: "SG-Collection-003".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(format!("#{member}#{anchor}")),
                    message: format!(
                        "the cross-document reference names the member `{member}`, \
                         which the collection does not declare"
                    ),
                    span: span.or(base_span),
                });
            }
        }
    }
}

fn uses_collection(node: &Node) -> bool {
    if node.type_value == "use" {
        if let Some(Value::Text(text)) = node.content.first() {
            if let Some(statement) = crate::lml::parse_use_statement(text) {
                if statement.module == "collection" {
                    return true;
                }
            }
        }
    }
    node.content
        .iter()
        .any(|value| matches!(value, Value::Node(child) if uses_collection(child)))
}

fn collect_typed<'a>(node: &'a Node, type_value: &str, out: &mut Vec<&'a Node>) {
    for value in &node.content {
        collect_typed_in_value(value, type_value, out);
    }
    for value in node.slots.values() {
        collect_typed_in_value(value, type_value, out);
    }
}

fn collect_typed_in_value<'a>(value: &'a Value, type_value: &str, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(child) => {
            if child.type_value == type_value {
                out.push(child);
            }
            collect_typed(child, type_value, out);
        }
        Value::List(items) => {
            for item in items {
                collect_typed_in_value(item, type_value, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_typed_in_value(item, type_value, out);
            }
        }
        _ => {}
    }
}

fn collect_content_texts(node: &Node, out: &mut Vec<(String, Option<Span>)>) {
    for (index, value) in node.content.iter().enumerate() {
        collect_texts_in_value(value, node.content_span(index), out);
    }
    for (slot, value) in &node.slots {
        collect_texts_in_value(value, node.slot_span(slot), out);
    }
}

fn collect_texts_in_value(
    value: &Value,
    span: Option<Span>,
    out: &mut Vec<(String, Option<Span>)>,
) {
    match value {
        Value::Text(text) => out.push((text.clone(), span)),
        Value::Node(child) => collect_content_texts(child, out),
        Value::List(items) => {
            for item in items {
                collect_texts_in_value(item, span, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_texts_in_value(item, span, out);
            }
        }
        _ => {}
    }
}

fn resolve_member_path(file: &str, base: &Path) -> std::path::PathBuf {
    let path = Path::new(file);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

/// Whether the member path is a file: the virtual file map first (a suite run
/// in memory), then the filesystem.
fn member_file_is_file(path: &Path) -> std::io::Result<bool> {
    if let Some(is_file) = crate::vfs::is_file(path) {
        return Ok(is_file);
    }
    std::fs::metadata(path).map(|metadata| metadata.is_file())
}

/// The cross-document references of a text: `xref(#docid#anchor)` names the
/// member `docid` and its anchor.
#[cfg(test)]
fn cross_document_references(text: &str) -> Vec<(String, String)> {
    cross_document_references_with_offsets(text)
        .into_iter()
        .map(|(_, _, member, anchor)| (member, anchor))
        .collect()
}

fn cross_document_references_with_offsets(text: &str) -> Vec<(usize, usize, String, String)> {
    let mut references = Vec::new();
    let mut cursor = 0usize;
    while let Some(index) = text[cursor..].find("xref(") {
        let start = cursor + index;
        let rest = &text[start + "xref(".len()..];
        let Some(end) = rest.find(')') else {
            break;
        };
        let argument = rest[..end].trim();
        let closing = start + "xref(".len() + end + 1;
        cursor = closing;
        let argument = argument.trim_start_matches('#');
        if let Some((member, anchor)) = argument.split_once('#') {
            let member = member.trim();
            let anchor = anchor.trim();
            if !member.is_empty() && !anchor.is_empty() {
                references.push((start, closing, member.to_string(), anchor.to_string()));
            }
        }
    }
    references
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cross_document_reference_names_its_member_and_anchor() {
        assert_eq!(
            cross_document_references("See { xref(#007#clause-7) }."),
            vec![("007".to_string(), "clause-7".to_string())]
        );
        assert!(cross_document_references("See { xref(#paddy) }.").is_empty());
    }
}

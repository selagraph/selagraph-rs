//! Collections and cross-document references (Extension 11).
//!
//! A document that imports `collection` declares its members as `member`
//! blocks and refers to an anchor of another member as a cross-document
//! reference `{ xref(#docid#anchor) }`. A member whose file does not exist is
//! SG-Collection-001; a reference to a member the collection does not declare
//! is SG-Collection-003 (R3).

use std::path::Path;

use crate::core::{Diagnostic, Document, Node, Value};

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
                    }),
                }
            }
        }
    }
    let mut texts = Vec::new();
    collect_content_texts(&document.root, &mut texts);
    for text in texts {
        for (member, anchor) in cross_document_references(&text) {
            if !member_ids.iter().any(|id| id == &member) {
                diagnostics.push(Diagnostic {
                    code: "SG-Collection-003".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(format!("#{member}#{anchor}")),
                    message: format!(
                        "the cross-document reference names the member `{member}`, \
                         which the collection does not declare"
                    ),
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

fn collect_content_texts(node: &Node, out: &mut Vec<String>) {
    for value in &node.content {
        collect_texts_in_value(value, out);
    }
    for value in node.slots.values() {
        collect_texts_in_value(value, out);
    }
}

fn collect_texts_in_value(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Text(text) => out.push(text.clone()),
        Value::Node(child) => collect_content_texts(child, out),
        Value::List(items) => {
            for item in items {
                collect_texts_in_value(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_texts_in_value(item, out);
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
fn cross_document_references(text: &str) -> Vec<(String, String)> {
    let mut references = Vec::new();
    let mut rest = text;
    while let Some(index) = rest.find("xref(") {
        rest = &rest[index + "xref(".len()..];
        let Some(end) = rest.find(')') else {
            break;
        };
        let argument = rest[..end].trim();
        rest = &rest[end + 1..];
        let argument = argument.trim_start_matches('#');
        if let Some((member, anchor)) = argument.split_once('#') {
            let member = member.trim();
            let anchor = anchor.trim();
            if !member.is_empty() && !anchor.is_empty() {
                references.push((member.to_string(), anchor.to_string()));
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

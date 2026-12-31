//! Collections and cross-document references (Extension 11).
//!
//! A document that imports `collection` declares its members as `member`
//! blocks and refers to an anchor of another member as a cross-document
//! reference `{ xref(#docid#anchor) }`. A member whose file does not exist is
//! SG-Collection-001; two members carrying the same identifier are
//! SG-Collection-002; a reference to a member the collection does not declare
//! is SG-Collection-003; and a reference to an anchor its member does not
//! carry is SG-Collection-004 (R3).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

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
    let mut member_ids: BTreeSet<String> = BTreeSet::new();
    let mut member_files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for member in &members {
        // A member file is relative to the document that declares the member:
        // an included collection keeps its own document's directory.
        let member_base = member.base.as_deref().or(base);
        let resolved = match member.slots.get("file") {
            Some(Value::Text(file)) => member_base.map(|base| resolve_member_path(file, base)),
            _ => None,
        };
        if let Some(id) = &member.id {
            if !member_ids.insert(id.clone()) {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Collection-002".to_string(),
                    path: String::new(),
                    slot: Some("id".to_string()),
                    value: Some(id.clone()),
                    message: format!("two members carry the same identifier `{id}`"),
                    span: member
                        .slot_span("id")
                        .or_else(|| member.type_span_or_span()),
                });
            } else if let Some(path) = &resolved {
                member_files.insert(id.clone(), path.clone());
            }
        }
        if let Some(Value::Text(file)) = member.slots.get("file") {
            if let Some(path) = &resolved {
                match member_file_is_file(path) {
                    Ok(true) => {}
                    Ok(false) => diagnostics.push(Diagnostic { constraint: None, suggestion: None,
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
                    Err(error) => diagnostics.push(Diagnostic { constraint: None, suggestion: None,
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
    let mut anchors_cache: BTreeMap<String, Option<BTreeSet<String>>> = BTreeMap::new();
    let mut texts = Vec::new();
    collect_content_texts(&document.root, &mut texts);
    for (text, base_span) in texts {
        for (start, end, member, anchor) in cross_document_references_with_offsets(&text) {
            let span = base_span.and_then(|span| {
                let char_offset = text[..start].chars().count();
                let length = text[start..end].chars().count();
                span.subspan(&text, char_offset, length)
            });
            if !member_ids.contains(&member) {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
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
                continue;
            }
            let Some(anchors) = member_anchors(&member, &member_files, &mut anchors_cache) else {
                continue;
            };
            if !anchors.contains(&anchor) {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Collection-004".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(format!("#{member}#{anchor}")),
                    message: format!(
                        "the cross-document reference names the anchor `{anchor}`, \
                         which the member `{member}` does not carry"
                    ),
                    span: span.or(base_span),
                });
            }
        }
    }
}

/// The identifiers of the anchors a member document carries: every node
/// identifier of its graph (its `id:` declarations and `[[anchor]]` headings).
/// A member whose file cannot be read or does not parse yields `None`, so a
/// missing member file is SG-Collection-001 alone and not a cascade of
/// SG-Collection-004.
fn member_anchors(
    member: &str,
    member_files: &BTreeMap<String, PathBuf>,
    cache: &mut BTreeMap<String, Option<BTreeSet<String>>>,
) -> Option<BTreeSet<String>> {
    if let Some(cached) = cache.get(member) {
        return cached.clone();
    }
    let anchors = (|| {
        let path = member_files.get(member)?;
        let text = read_member_text(path)?;
        let document = crate::parser::parse_document_structure(&text)?;
        let mut anchors = BTreeSet::new();
        collect_anchors(&document.root, &mut anchors);
        Some(anchors)
    })();
    cache.insert(member.to_string(), anchors.clone());
    anchors
}

fn read_member_text(path: &Path) -> Option<String> {
    if let Some(text) = crate::vfs::read_to_string(path) {
        return Some(text);
    }
    std::fs::read_to_string(path).ok()
}

fn collect_anchors(node: &Node, anchors: &mut BTreeSet<String>) {
    if let Some(id) = &node.id {
        anchors.insert(id.clone());
    }
    for value in node.content.iter().chain(node.slots.values()) {
        collect_anchors_in_value(value, anchors);
    }
}

fn collect_anchors_in_value(value: &Value, anchors: &mut BTreeSet<String>) {
    match value {
        Value::Node(child) => collect_anchors(child, anchors),
        Value::List(items) => {
            for item in items {
                collect_anchors_in_value(item, anchors);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_anchors_in_value(item, anchors);
            }
        }
        _ => {}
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

fn resolve_member_path(file: &str, base: &Path) -> PathBuf {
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

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "selagraph-collection-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("the temp directory creates");
        dir
    }

    #[test]
    fn a_cross_document_reference_names_its_member_and_anchor() {
        assert_eq!(
            cross_document_references("See { xref(#007#clause-7) }."),
            vec![("007".to_string(), "clause-7".to_string())]
        );
        assert!(cross_document_references("See { xref(#paddy) }.").is_empty());
    }

    #[test]
    fn two_members_with_the_same_identifier_are_sg_collection_002() {
        let source = "use collection\n\n~~ Specifications\ntype: collection.collection\nid: specs\n\nmember { id: 1, file: \"a.sel\", title: A, role: main, level: 0 }\nmember { id: 1, file: \"b.sel\", title: B, role: main, level: 0 }\n";
        let output =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the collection recovers");
        let diagnostics: Vec<_> = output
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "SG-Collection-002")
            .collect();
        assert_eq!(diagnostics.len(), 1, "{:?}", output.diagnostics);
        assert_eq!(diagnostics[0].value.as_deref(), Some("1"));
        assert_eq!(diagnostics[0].slot.as_deref(), Some("id"));
        assert!(
            diagnostics[0].message.contains("1"),
            "{}",
            diagnostics[0].message
        );
    }

    #[test]
    fn a_cross_document_reference_to_a_missing_anchor_is_sg_collection_004() {
        let dir = temp_dir("anchor");
        std::fs::write(
            dir.join("member.sel"),
            "~~ Clause\ntype: iso-standard.section.clause\nid: clause-7\n\nBody.\n",
        )
        .expect("the member writes");
        let source = "use collection\n\n~~ Specifications\ntype: collection.collection\nid: specs\n\nmember { id: 1, file: \"member.sel\", title: Member, role: main, level: 0 }\n\nSee { xref(#1#clause-7) } and { xref(#1#clause-9) }.\n";
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            ..crate::parser::ParseOptions::default()
        };
        let output = crate::parser::parse_recovering(source, &options).expect("the collection");
        let diagnostics: Vec<_> = output
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "SG-Collection-004")
            .collect();
        assert_eq!(diagnostics.len(), 1, "{:?}", output.diagnostics);
        assert_eq!(diagnostics[0].value.as_deref(), Some("#1#clause-9"));
        assert!(diagnostics[0].span.is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_anchor_shorthand_counts_as_a_member_anchor() {
        let dir = temp_dir("shorthand");
        std::fs::write(
            dir.join("member.sel"),
            "[[clause-2]]\n~~ Clause\ntype: iso-standard.section.clause\n\nBody.\n",
        )
        .expect("the member writes");
        let source = "use collection\n\n~~ Specifications\ntype: collection.collection\nid: specs\n\nmember { id: 1, file: \"member.sel\", title: Member, role: main, level: 0 }\n\nSee { xref(#1#clause-2) }.\n";
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            ..crate::parser::ParseOptions::default()
        };
        let output = crate::parser::parse_recovering(source, &options).expect("the collection");
        assert!(
            output
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code != "SG-Collection-004"),
            "{:?}",
            output.diagnostics
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

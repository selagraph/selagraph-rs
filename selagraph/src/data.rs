//! Data blocks and their schemas (Extension 2, *Data blocks and formats*;
//! *Data with a schema*).
//!
//! A node declaring `format` has its content read in that format into its
//! slots: JSON, YAML and XML are read here, and a table is left as content.
//! A block naming `schema` is validated against the JSON Schema or the XML
//! Schema its schema path resolves to (SG-Schema-001); a schema the document
//! does not declare is SG-Schema-003 and one that cannot be imported is
//! SG-Schema-002 (R3).

pub mod schema;
pub mod xml;

use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use crate::core::{Diagnostic, Document, Node, Span, Value};
use crate::parser::ParseOptions;
use xml::Element;

/// The data of a block, as read in its format: a JSON value or an XML element.
enum SchemaData<'a> {
    Json(&'a Json),
    Xml(&'a Element),
}

/// Read every data block of a document into the slots of its node and
/// validate the blocks against the schemas they name.
pub fn read_data_blocks(
    document: &mut Document,
    options: &ParseOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    read_node(&mut document.root, options, diagnostics);
}

fn read_node(node: &mut Node, options: &ParseOptions<'_>, diagnostics: &mut Vec<Diagnostic>) {
    for value in node.slots.values_mut() {
        read_value(value, options, diagnostics);
    }
    for value in node.content.iter_mut() {
        read_value(value, options, diagnostics);
    }
    let format = match node.slots.get("format") {
        Some(Value::Text(format)) => format.trim().to_ascii_lowercase(),
        _ => return,
    };
    read_data_block(node, &format, options, diagnostics);
}

fn read_value(value: &mut Value, options: &ParseOptions<'_>, diagnostics: &mut Vec<Diagnostic>) {
    match value {
        Value::Node(child) => read_node(child, options, diagnostics),
        Value::List(items) => {
            for item in items {
                read_value(item, options, diagnostics);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                read_value(item, options, diagnostics);
            }
        }
        _ => {}
    }
}

fn read_data_block(
    node: &mut Node,
    format: &str,
    options: &ParseOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !matches!(format, "json" | "yaml" | "xml") {
        return;
    }
    let raw = content_text(node);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let raw_span = data_content_span(node).or(node.span);
    match format {
        "json" => match serde_json::from_str::<Json>(trimmed) {
            Ok(data) => {
                apply_json(node, &data);
                node.content.clear();
                validate_schema(
                    node,
                    SchemaData::Json(&data),
                    options,
                    diagnostics,
                    trimmed,
                    raw_span,
                );
            }
            Err(error) => diagnostics.push(data_diagnostic(
                format!("the JSON data block does not read: {error}"),
                raw_span,
            )),
        },
        "yaml" => match serde_yaml_ng::from_str::<serde_yaml_ng::Value>(trimmed) {
            Ok(yaml) => match serde_json::to_value(&yaml) {
                Ok(data) => {
                    apply_json(node, &data);
                    node.content.clear();
                    validate_schema(
                        node,
                        SchemaData::Json(&data),
                        options,
                        diagnostics,
                        trimmed,
                        raw_span,
                    );
                }
                Err(error) => diagnostics.push(data_diagnostic(
                    format!("the YAML data block does not convert: {error}"),
                    raw_span,
                )),
            },
            Err(error) => diagnostics.push(data_diagnostic(
                format!("the YAML data block does not read: {error}"),
                raw_span,
            )),
        },
        "xml" => match xml::parse(trimmed) {
            Ok(element) => {
                apply_xml(node, &element);
                node.content.clear();
                validate_schema(
                    node,
                    SchemaData::Xml(&element),
                    options,
                    diagnostics,
                    trimmed,
                    raw_span,
                );
            }
            Err(error) => diagnostics.push(data_diagnostic(
                format!("the XML data block does not read: {error}"),
                raw_span,
            )),
        },
        _ => {}
    }
}

/// The span of the raw text content of a data block: from its first to its
/// last text content value.
fn data_content_span(node: &Node) -> Option<Span> {
    let mut first = None;
    let mut last = None;
    for (index, value) in node.content.iter().enumerate() {
        if matches!(value, Value::Text(_)) {
            if let Some(span) = node.content_spans.get(index).copied().flatten() {
                first.get_or_insert(span);
                last = Some(span);
            }
        }
    }
    match (first, last) {
        (Some(first), Some(last)) => Some(Span::new(
            first.start,
            last.end.max(first.end),
            first.line,
            first.column,
        )),
        _ => None,
    }
}

fn data_diagnostic(message: String, span: Option<Span>) -> Diagnostic {
    Diagnostic {
        code: "SG-Lex-001".to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message,
        span,
    }
}

/// The text of the content of a node: the raw data of a data block.
fn content_text(node: &Node) -> String {
    let mut parts = Vec::new();
    for value in &node.content {
        if let Value::Text(text) = value {
            parts.push(text.clone());
        }
    }
    parts.join("\n")
}

fn apply_json(node: &mut Node, data: &Json) {
    let Some(object) = data.as_object() else {
        return;
    };
    for (key, value) in object {
        set_data_slot(node, key, json_to_value(value));
    }
}

fn json_to_value(json: &Json) -> Value {
    match json {
        Json::Null => Value::Nil,
        Json::Bool(flag) => Value::Boolean(*flag),
        Json::Number(number) => Value::Number(number.as_f64().unwrap_or(0.0)),
        Json::String(text) => Value::Text(text.clone()),
        Json::Array(items) => Value::List(items.iter().map(json_to_value).collect()),
        Json::Object(map) => Value::Map(
            map.iter()
                .map(|(key, value)| (key.clone(), json_to_value(value)))
                .collect(),
        ),
    }
}

fn apply_xml(node: &mut Node, element: &Element) {
    for child in &element.children {
        set_data_slot(
            node,
            child.local_name(),
            Value::Text(child.text().to_string()),
        );
    }
}

fn set_data_slot(node: &mut Node, key: &str, value: Value) {
    match key {
        "id" => match &value {
            Value::Text(text) => node.id = Some(text.clone()),
            Value::Number(number) => node.id = Some(render_number(*number)),
            _ => {}
        },
        "locale" => {
            if let Value::Text(text) = &value {
                node.locale = Some(text.clone());
            }
        }
        _ => {
            node.slots.insert(key.to_string(), value);
        }
    }
}

fn render_number(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

fn validate_schema(
    node: &Node,
    data: SchemaData<'_>,
    options: &ParseOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
    raw_text: &str,
    raw_span: Option<Span>,
) {
    let Some(Value::Text(schema)) = node.slots.get("schema") else {
        return;
    };
    let schema = schema.trim();
    if schema.is_empty() {
        return;
    }
    let schema_span = node.slot_span("schema");
    if !is_declared_schema(schema, options.schemas) {
        diagnostics.push(Diagnostic {
            code: "SG-Schema-003".to_string(),
            path: String::new(),
            slot: Some("schema".to_string()),
            value: Some(schema.to_string()),
            message: format!(
                "the data block names the schema `{schema}`, which the document does not declare"
            ),
            span: schema_span,
        });
        return;
    }
    let Some(base) = options.base else {
        diagnostics.push(Diagnostic {
            code: "SG-Schema-002".to_string(),
            path: String::new(),
            slot: Some("schema".to_string()),
            value: Some(schema.to_string()),
            message: format!(
                "the schema `{schema}` cannot be imported: no base directory is given"
            ),
            span: schema_span,
        });
        return;
    };
    let path = resolve_schema_path(schema, base);
    let read = crate::vfs::read_to_string(&path)
        .map(Ok)
        .unwrap_or_else(|| std::fs::read_to_string(&path));
    let text = match read {
        Ok(text) => text,
        Err(error) => {
            diagnostics.push(Diagnostic {
                code: "SG-Schema-002".to_string(),
                path: String::new(),
                slot: Some("schema".to_string()),
                value: Some(schema.to_string()),
                message: format!(
                    "the schema `{schema}` cannot be imported: {}: {error}",
                    path.display()
                ),
                span: schema_span,
            });
            return;
        }
    };
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let violations = match data {
        SchemaData::Json(_) if extension == "xsd" || extension == "xml" => {
            Err("an XML schema validates XML data, not JSON data".to_string())
        }
        SchemaData::Xml(element) if extension == "xsd" || extension == "xml" => {
            schema::validate_xsd(&text, element)
        }
        SchemaData::Json(json) => schema::validate_json_schema(&text, json),
        SchemaData::Xml(_) => Err("a JSON schema validates JSON data, not XML data".to_string()),
    };
    match violations {
        Ok(violations) => {
            for violation in violations {
                let span = locate_violation(raw_text, raw_span, violation.value.as_deref())
                    .or(raw_span)
                    .or(node.span);
                diagnostics.push(Diagnostic {
                    code: "SG-Schema-001".to_string(),
                    path: String::new(),
                    slot: violation.slot,
                    value: violation.value,
                    message: violation.message,
                    span,
                });
            }
        }
        Err(message) => diagnostics.push(Diagnostic {
            code: "SG-Schema-002".to_string(),
            path: String::new(),
            slot: Some("schema".to_string()),
            value: Some(schema.to_string()),
            message,
            span: schema_span,
        }),
    }
}

/// The span of a violating value within the raw text of a data block: the
/// first occurrence of the value, or of the slot name where the value is not
/// stated.
fn locate_violation(raw: &str, span: Option<Span>, value: Option<&str>) -> Option<Span> {
    let span = span?;
    let needle = value.filter(|value| !value.is_empty())?;
    let byte = raw.find(needle)?;
    let char_offset = raw[..byte].chars().count();
    span.subspan(raw, char_offset, needle.chars().count())
}

fn is_declared_schema(schema: &str, declared: &[String]) -> bool {
    declared.iter().any(|entry| {
        let entry = entry.trim();
        entry == schema
            || schema.ends_with(&format!("/{entry}"))
            || Path::new(entry)
                .file_name()
                .is_some_and(|name| Path::new(schema).file_name() == Some(name))
    })
}

fn resolve_schema_path(schema: &str, base: &Path) -> PathBuf {
    let path = Path::new(schema);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_declared_schema_matches_its_file_name() {
        let declared = vec!["sample.schema.json".to_string()];
        assert!(is_declared_schema("schemas/sample.schema.json", &declared));
        assert!(!is_declared_schema("schemas/other.schema.json", &declared));
        assert!(!is_declared_schema("schemas/sample.schema.json", &[]));
    }

    #[test]
    fn a_schema_violation_carries_the_span_of_the_offending_value() {
        let dir = std::env::temp_dir().join(format!(
            "selagraph-data-span-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("the temp directory creates");
        std::fs::write(
            dir.join("sample.schema.json"),
            r#"{"type":"object","properties":{"mass":{"type":"string"}}}"#,
        )
        .expect("the schema writes");
        let source = "{\ntype: demo.sample\nformat: json\nschema: \"sample.schema.json\"\n\n{ \"mass\": 15 }\n}\n";
        let schemas = vec!["sample.schema.json".to_string()];
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            modules: &[],
            schemas: &schemas,
        };
        let output =
            crate::parser::parse_recovering(source, &options).expect("the document recovers");
        let diagnostic = output
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Schema-001")
            .unwrap_or_else(|| panic!("expected SG-Schema-001, got {:?}", output.diagnostics));
        let span = diagnostic.span.expect("the violation carries a span");
        assert_eq!(&source[span.start..span.end], "15", "{diagnostic:?}");
        assert_eq!((span.line, span.column), (6, 11));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn json_values_become_core_values() {
        let json: Json = serde_json::from_str(
            r#"{"mass": "2.5 µg", "moisture": "15 %", "count": 2, "tags": ["a"]}"#,
        )
        .unwrap();
        let mut node = Node::new("rice.sample");
        apply_json(&mut node, &json);
        assert_eq!(
            node.slots.get("mass"),
            Some(&Value::Text("2.5 µg".to_string()))
        );
        assert_eq!(node.slots.get("count"), Some(&Value::Number(2.0)));
        assert_eq!(
            node.slots.get("tags"),
            Some(&Value::List(vec![Value::Text("a".to_string())]))
        );
    }
}

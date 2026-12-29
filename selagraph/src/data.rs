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

use crate::core::{Diagnostic, Document, Node, Value};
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
    match format {
        "json" => match serde_json::from_str::<Json>(trimmed) {
            Ok(data) => {
                apply_json(node, &data);
                node.content.clear();
                validate_schema(node, SchemaData::Json(&data), options, diagnostics);
            }
            Err(error) => diagnostics.push(data_diagnostic(format!(
                "the JSON data block does not read: {error}"
            ))),
        },
        "yaml" => match serde_yaml_ng::from_str::<serde_yaml_ng::Value>(trimmed) {
            Ok(yaml) => match serde_json::to_value(&yaml) {
                Ok(data) => {
                    apply_json(node, &data);
                    node.content.clear();
                    validate_schema(node, SchemaData::Json(&data), options, diagnostics);
                }
                Err(error) => diagnostics.push(data_diagnostic(format!(
                    "the YAML data block does not convert: {error}"
                ))),
            },
            Err(error) => diagnostics.push(data_diagnostic(format!(
                "the YAML data block does not read: {error}"
            ))),
        },
        "xml" => match xml::parse(trimmed) {
            Ok(element) => {
                apply_xml(node, &element);
                node.content.clear();
                validate_schema(node, SchemaData::Xml(&element), options, diagnostics);
            }
            Err(error) => diagnostics.push(data_diagnostic(format!(
                "the XML data block does not read: {error}"
            ))),
        },
        _ => {}
    }
}

fn data_diagnostic(message: String) -> Diagnostic {
    Diagnostic {
        code: "SG-Lex-001".to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message,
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
) {
    let Some(Value::Text(schema)) = node.slots.get("schema") else {
        return;
    };
    let schema = schema.trim();
    if schema.is_empty() {
        return;
    }
    if !is_declared_schema(schema, options.schemas) {
        diagnostics.push(Diagnostic {
            code: "SG-Schema-003".to_string(),
            path: String::new(),
            slot: Some("schema".to_string()),
            value: Some(schema.to_string()),
            message: format!(
                "the data block names the schema `{schema}`, which the document does not declare"
            ),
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
                diagnostics.push(Diagnostic {
                    code: "SG-Schema-001".to_string(),
                    path: String::new(),
                    slot: violation.slot,
                    value: violation.value,
                    message: violation.message,
                });
            }
        }
        Err(message) => diagnostics.push(Diagnostic {
            code: "SG-Schema-002".to_string(),
            path: String::new(),
            slot: Some("schema".to_string()),
            value: Some(schema.to_string()),
            message,
        }),
    }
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

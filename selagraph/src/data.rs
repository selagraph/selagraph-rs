//! Data blocks and their schemas (Extension 2, *Data blocks and formats*;
//! *Data with a schema*).
//!
//! A node declaring `format` has its content read in that format into its
//! slots: JSON, YAML, XML and table data blocks are read here. A table block's
//! header row names the slots (or the wire names) of its type and each row
//! after it becomes an instance of the type: a header cell naming no slot is
//! SG-Surface-003, a row lacking a field of its type is SG-Eval-006, a
//! format the engine does not support is SG-Surface-002 and text its format
//! cannot parse is SG-Surface-001 (R3).
//! A block naming `schema` is validated against the JSON Schema or the XML
//! Schema its schema path resolves to (SG-Schema-001); a schema the document
//! does not declare is SG-Schema-003 and one that cannot be imported is
//! SG-Schema-002 (R3).

pub mod schema;
pub mod xml;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use crate::core::{Diagnostic, Document, Node, Span, Value};
use crate::lml::{ClassSchema, Vocabulary};
use crate::parser::ParseOptions;
use crate::projections::table_cells_with_spans;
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
    let Document { root, vocabulary } = document;
    read_node(root, vocabulary, options, diagnostics);
}

fn read_node(
    node: &mut Node,
    vocabulary: &Vocabulary,
    options: &ParseOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for value in node.slots.values_mut() {
        read_value(value, vocabulary, options, diagnostics);
    }
    for value in node.content.iter_mut() {
        read_value(value, vocabulary, options, diagnostics);
    }
    let format = match node.slots.get("format") {
        Some(Value::Text(format)) => format.trim().to_string(),
        _ => return,
    };
    read_data_block(node, &format, vocabulary, options, diagnostics);
}

fn read_value(
    value: &mut Value,
    vocabulary: &Vocabulary,
    options: &ParseOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(child) => read_node(child, vocabulary, options, diagnostics),
        Value::List(items) => {
            for item in items {
                read_value(item, vocabulary, options, diagnostics);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                read_value(item, vocabulary, options, diagnostics);
            }
        }
        _ => {}
    }
}

fn read_data_block(
    node: &mut Node,
    format: &str,
    vocabulary: &Vocabulary,
    options: &ParseOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let normalized = format.to_ascii_lowercase();
    if !matches!(normalized.as_str(), "json" | "yaml" | "xml" | "table") {
        diagnostics.push(Diagnostic {
            code: "SG-Surface-002".to_string(),
            path: String::new(),
            slot: Some("format".to_string()),
            value: Some(format.to_string()),
            message: format!("the data block names the format `{format}`, which is not supported"),
            span: node.slot_span("format"),
        });
        return;
    }
    if normalized == "table" {
        read_table_block(node, vocabulary, diagnostics);
        return;
    }
    let raw = content_text(node);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let raw_span = data_content_span(node).or(node.span);
    let class = vocabulary.class(&node.type_value);
    match normalized.as_str() {
        "json" => match serde_json::from_str::<Json>(trimmed) {
            Ok(data) => {
                apply_json(node, &data, class, "json", diagnostics, trimmed, raw_span);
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
                    apply_json(node, &data, class, "yaml", diagnostics, trimmed, raw_span);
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
                apply_xml(node, &element, class, "xml", diagnostics, trimmed, raw_span);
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

/// Read a `format: table` data block (Extension 2, *The table format*): the
/// first row is the header, naming the slots of the type (by wire name where
/// the type declares a table mapping, else by slot name); each row after it
/// becomes an instance of the type. A header cell that names no slot is
/// SG-Surface-003; a row lacking a field of its type (a missing cell for a
/// header column, a missing required slot) is SG-Eval-006. A block whose type
/// resolves to no loaded class is left as written.
fn read_table_block(node: &mut Node, vocabulary: &Vocabulary, diagnostics: &mut Vec<Diagnostic>) {
    let rows: Vec<(String, Option<Span>)> = node
        .content
        .iter()
        .enumerate()
        .filter_map(|(index, value)| match value {
            Value::Text(text) if !text.trim().is_empty() => Some((
                text.clone(),
                node.content_spans
                    .get(index)
                    .copied()
                    .flatten()
                    .or(node.span),
            )),
            _ => None,
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    let Some(class) = vocabulary.class(&node.type_value) else {
        return;
    };
    let header_span = rows[0].1;
    let header = table_cells_with_spans(&rows[0].0, header_span);
    let mut columns: Vec<Option<String>> = Vec::with_capacity(header.len());
    for cell in &header {
        let column = table_header_slot(class, &cell.text);
        if column.is_none() && !cell.text.trim().is_empty() {
            diagnostics.push(Diagnostic {
                code: "SG-Surface-003".to_string(),
                path: String::new(),
                slot: None,
                value: Some(cell.text.clone()),
                message: format!(
                    "the wire name `{}` is not mapped to a slot of the type `{}`",
                    cell.text, class.type_value
                ),
                span: cell.span.or(header_span),
            });
        }
        columns.push(column);
    }
    let mut row_nodes = Vec::new();
    let mut row_spans = Vec::new();
    for (text, row_span) in rows.iter().skip(1) {
        let cells = table_cells_with_spans(text, *row_span);
        let mut row = Node::new(node.type_value.clone());
        row.span = *row_span;
        let mut missing: BTreeSet<String> = BTreeSet::new();
        for (index, column) in columns.iter().enumerate() {
            let Some(slot) = column else {
                continue;
            };
            match cells.get(index) {
                Some(cell) if !cell.text.is_empty() => {
                    row.slots
                        .insert(slot.clone(), Value::Text(cell.text.clone()));
                    if let Some(span) = cell.span.or(*row_span) {
                        row.slot_spans.insert(slot.clone(), span);
                    }
                }
                Some(_) => {}
                None => {
                    missing.insert(slot.clone());
                }
            }
        }
        for (name, slot) in &class.slots {
            if slot.required && !row.slots.contains_key(name) {
                missing.insert(name.clone());
            }
        }
        for slot in &missing {
            diagnostics.push(Diagnostic {
                code: "SG-Eval-006".to_string(),
                path: String::new(),
                slot: Some(slot.clone()),
                value: Some(node.type_value.clone()),
                message: format!(
                    "the data block row does not have the field `{slot}` of `{}`",
                    node.type_value
                ),
                span: *row_span,
            });
        }
        row_nodes.push(Value::Node(Box::new(row)));
        row_spans.push(*row_span);
    }
    node.content = row_nodes;
    node.content_spans = row_spans;
}

/// The slot a wire name names in a data block of `format`: a wire mapping of
/// the type for that format (or a mapping that names no format), else a slot
/// of the type whose name is the wire name as written (Extension 2, *Wire
/// mappings*: a slot with no mapping for the format takes its name as
/// written).
fn wire_slot_for_format(class: &ClassSchema, format: &str, wire_name: &str) -> Option<String> {
    let wire = wire_name.trim();
    if wire.is_empty() {
        return None;
    }
    if let Some(mapping) = class.field_mappings.iter().find(|mapping| {
        mapping.wire_name == wire
            && mapping
                .format
                .as_deref()
                .is_none_or(|mapping_format| mapping_format.eq_ignore_ascii_case(format))
            && class.slots.contains_key(&mapping.slot)
    }) {
        return Some(mapping.slot.clone());
    }
    class.slots.contains_key(wire).then(|| wire.to_string())
}

/// The slot a table header cell names (Extension 2, *The table format*).
fn table_header_slot(class: &ClassSchema, wire_name: &str) -> Option<String> {
    wire_slot_for_format(class, "table", wire_name)
}

/// Report a wire name that names no slot and no wire mapping of the type of a
/// data block (`SG-Surface-003`, R3).
fn report_unmapped_wire(
    class: &ClassSchema,
    wire: &str,
    raw: &str,
    raw_span: Option<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    diagnostics.push(Diagnostic {
        code: "SG-Surface-003".to_string(),
        path: String::new(),
        slot: None,
        value: Some(wire.to_string()),
        message: format!(
            "the wire name `{wire}` is not mapped to a slot of the type `{}`",
            class.type_value
        ),
        span: locate_violation(raw, raw_span, Some(wire)).or(raw_span),
    });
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

/// The diagnostic of a data block whose text its surface cannot parse
/// (`SG-Surface-001`, R3).
fn data_diagnostic(message: String, span: Option<Span>) -> Diagnostic {
    Diagnostic {
        code: "SG-Surface-001".to_string(),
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

fn apply_json(
    node: &mut Node,
    data: &Json,
    class: Option<&ClassSchema>,
    format: &str,
    diagnostics: &mut Vec<Diagnostic>,
    raw: &str,
    raw_span: Option<Span>,
) {
    let Some(object) = data.as_object() else {
        return;
    };
    for (key, value) in object {
        let slot = if matches!(key.as_str(), "id" | "locale") {
            Some(key.clone())
        } else if let Some(class) = class {
            let mapped = wire_slot_for_format(class, format, key);
            if mapped.is_none() {
                report_unmapped_wire(class, key, raw, raw_span, diagnostics);
            }
            mapped
        } else {
            Some(key.clone())
        };
        if let Some(slot) = slot {
            set_data_slot(node, &slot, json_to_value(value));
        }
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

fn apply_xml(
    node: &mut Node,
    element: &Element,
    class: Option<&ClassSchema>,
    format: &str,
    diagnostics: &mut Vec<Diagnostic>,
    raw: &str,
    raw_span: Option<Span>,
) {
    for child in &element.children {
        let name = child.local_name();
        let slot = if matches!(name, "id" | "locale") {
            Some(name.to_string())
        } else if let Some(class) = class {
            let mapped = wire_slot_for_format(class, format, name);
            if mapped.is_none() {
                report_unmapped_wire(class, name, raw, raw_span, diagnostics);
            }
            mapped
        } else {
            Some(name.to_string())
        };
        if let Some(slot) = slot {
            set_data_slot(node, &slot, Value::Text(child.text().to_string()));
        }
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
        apply_json(&mut node, &json, None, "json", &mut Vec::new(), "", None);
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

    fn parsed(source: &str) -> crate::parser::ParseOutput {
        crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
            .expect("the document recovers")
    }

    fn find_node<'a>(node: &'a Node, type_value: &str) -> Option<&'a Node> {
        if node.type_value == type_value {
            return Some(node);
        }
        node.content.iter().find_map(|value| match value {
            Value::Node(child) => find_node(child, type_value),
            _ => None,
        })
    }

    fn codes(diagnostics: &[Diagnostic]) -> Vec<&str> {
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect()
    }

    #[test]
    fn a_table_data_block_becomes_typed_row_instances() {
        let source = "use rice\n\n{\ntype: rice.definition\nformat: table\n\n| term | definition | source |\n| paddy | rice in the husk | ISO 7301 |\n| husked rice | rice after removal of the husk | ISO 7301 |\n}\n";
        let output = parsed(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let block = find_node(&output.document.root, "rice.definition")
            .expect("the data block is in the graph");
        assert_eq!(block.content.len(), 2, "one row node per data row");
        let Value::Node(row) = &block.content[0] else {
            panic!("a row is a node, got {:?}", block.content[0]);
        };
        assert_eq!(row.type_value, "rice.definition");
        assert_eq!(
            row.slots.get("term"),
            Some(&Value::Text("paddy".to_string()))
        );
        assert_eq!(
            row.slots.get("definition"),
            Some(&Value::Text("rice in the husk".to_string()))
        );
        assert_eq!(
            row.slots.get("source"),
            Some(&Value::Text("ISO 7301".to_string()))
        );
        let Value::Node(second) = &block.content[1] else {
            panic!("a row is a node");
        };
        assert_eq!(
            second.slots.get("term"),
            Some(&Value::Text("husked rice".to_string()))
        );
    }

    #[test]
    fn a_header_cell_naming_no_slot_is_sg_surface_003() {
        let source = "use rice\n\n{\ntype: rice.definition\nformat: table\n\n| term | description | source |\n| paddy | rice in the husk | ISO 7301 |\n}\n";
        let output = parsed(source);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Surface-003"]);
        assert_eq!(output.diagnostics[0].value.as_deref(), Some("description"));
        assert!(output.diagnostics[0].span.is_some());
        let block = find_node(&output.document.root, "rice.definition").unwrap();
        let Value::Node(row) = &block.content[0] else {
            panic!("a row is a node");
        };
        assert_eq!(
            row.slots.get("term"),
            Some(&Value::Text("paddy".to_string()))
        );
        assert!(!row.slots.contains_key("description"));
    }

    #[test]
    fn a_row_missing_a_cell_of_its_type_is_sg_eval_006() {
        let source = "use rice\n\n{\ntype: rice.definition\nformat: table\n\n| term | definition | source |\n| paddy | rice in the husk |\n}\n";
        let output = parsed(source);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Eval-006"]);
        assert_eq!(output.diagnostics[0].slot.as_deref(), Some("source"));
        assert!(output.diagnostics[0].span.is_some());
    }

    #[test]
    fn a_row_missing_a_required_slot_is_sg_eval_006_only() {
        let source =
            "use rice\n\n{\ntype: rice.sample\nformat: table\n\n| moisture |\n| 15 % |\n}\n";
        let output = parsed(source);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Eval-006"]);
        assert_eq!(output.diagnostics[0].slot.as_deref(), Some("mass"));
    }

    #[test]
    fn an_unsupported_data_format_is_sg_surface_002() {
        let source = "use rice\n\n{\ntype: rice.sample\nformat: ini\n\nid = sample-3\n}\n";
        let output = parsed(source);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Surface-002"]);
        assert_eq!(output.diagnostics[0].value.as_deref(), Some("ini"));
        let block = find_node(&output.document.root, "rice.sample").unwrap();
        assert!(
            block
                .content
                .iter()
                .any(|value| matches!(value, Value::Text(_))),
            "the unsupported block keeps its text"
        );
    }

    #[test]
    fn an_unmapped_wire_name_in_a_json_block_is_sg_surface_003() {
        let source = "use rice\n\n{\ntype: rice.sample\nformat: json\n\n{ \"mass\": \"2.5 µg\", \"weight\": \"2.5 µg\" }\n}\n";
        let output = parsed(source);
        assert_eq!(codes(&output.diagnostics), vec!["SG-Surface-003"]);
        assert_eq!(output.diagnostics[0].value.as_deref(), Some("weight"));
        let block = find_node(&output.document.root, "rice.sample").unwrap();
        assert_eq!(
            block.slots.get("mass"),
            Some(&Value::Text("2.5 µg".to_string()))
        );
        assert!(!block.slots.contains_key("weight"));
    }

    #[test]
    fn a_json_wire_mapping_names_the_slot() {
        let dir = std::env::temp_dir().join(format!(
            "selagraph-data-json-map-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(dir.join("models")).expect("the models directory creates");
        std::fs::write(
            dir.join("models/m.selm"),
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String\n    mapping json {\n      map weight to: mass\n    }\n  }\n}\n",
        )
        .expect("the model writes");
        let source = "use m from \"models/m.selm\"\n\n{\ntype: m.sample\nformat: json\n\n{ \"weight\": \"2.5 µg\" }\n}\n";
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            ..crate::parser::ParseOptions::default()
        };
        let output = crate::parser::parse_recovering(source, &options).expect("recovers");
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let block = find_node(&output.document.root, "m.sample").expect("the block");
        assert_eq!(
            block.slots.get("mass"),
            Some(&Value::Text("2.5 µg".to_string()))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_table_wire_mapping_maps_the_header_to_its_slot() {
        let dir = std::env::temp_dir().join(format!(
            "selagraph-data-table-map-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(dir.join("models")).expect("the models directory creates");
        std::fs::write(
            dir.join("models/m.selm"),
            "lml \"1.0\"\n\nmodels M {\n  class Row {\n    attribute term, String\n    attribute definition, String\n    mapping table {\n      map termText to: term\n      map definitionText to: definition\n    }\n  }\n}\n",
        )
        .expect("the model writes");
        let source = "use m from \"models/m.selm\"\n\n{\ntype: m.row\nformat: table\n\n| termText | definitionText |\n| paddy | rice in the husk |\n}\n";
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            ..crate::parser::ParseOptions::default()
        };
        let output = crate::parser::parse_recovering(source, &options).expect("recovers");
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let block = find_node(&output.document.root, "m.row").expect("the block is in the graph");
        let Value::Node(row) = &block.content[0] else {
            panic!("a row is a node");
        };
        assert_eq!(
            row.slots.get("term"),
            Some(&Value::Text("paddy".to_string()))
        );
        assert_eq!(
            row.slots.get("definition"),
            Some(&Value::Text("rice in the husk".to_string()))
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

//! Data blocks and their schemas (Extension 2, *Data blocks and formats*;
//! *Data with a schema*).
//!
//! A node declaring `format` has its content read in that format into its
//! slots: JSON, YAML, XML, LML, TOML and table data blocks are read here. A
//! table block's header row names the slots (or the wire names) of its type
//! and each row after it becomes an instance of the type: a header cell
//! naming no slot is SG-Surface-003, a row lacking a field of its type is
//! SG-Eval-006 and a format the engine does not support is SG-Surface-002
//! (R3). A `data <name> from "<path>"` declaration reads a file in the format
//! its extension names into its node's slots or content, and reports a file
//! that cannot be read as SG-IO-001.
//! A block naming `schema` is validated against the JSON Schema or the XML
//! Schema its schema path resolves to (SG-Schema-001); a schema the document
//! does not declare is SG-Schema-003 and one that cannot be imported is
//! SG-Schema-002 (R3).

pub mod schema;
pub mod xml;

use std::collections::{BTreeMap, BTreeSet};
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

/// Whether `format` is a data format this engine reads (Extension 2, *Data
/// blocks and formats*: JSON, YAML, LML, TOML and table; XML as the schema
/// transfer format).
pub(crate) fn is_supported_data_format(format: &str) -> bool {
    matches!(
        format.trim().to_ascii_lowercase().as_str(),
        "json" | "yaml" | "xml" | "table" | "lml" | "toml"
    )
}

/// The slots a `data` declaration carries as metadata around its loaded data:
/// they are not values of the file.
const DATA_CONTROL_SLOTS: &[&str] = &["name", "source", "format", "schema", "binding"];

/// The expression bindings a document's `data` declarations define: the
/// binding name and the value read from its file (Extension 2, *Data from a
/// file*). A declaration whose file could not be read defines no binding.
pub(crate) fn data_bindings(root: &Node) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    collect_data_bindings(root, &mut out);
    out
}

fn collect_data_bindings(node: &Node, out: &mut Vec<(String, Value)>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == "data" {
                if let Some(binding) = data_binding(child) {
                    out.push(binding);
                }
            }
            collect_data_bindings(child, out);
        }
    }
    for value in node.slots.values() {
        collect_data_bindings_in_value(value, out);
    }
}

fn collect_data_bindings_in_value(value: &Value, out: &mut Vec<(String, Value)>) {
    match value {
        Value::Node(child) => collect_data_bindings(child, out),
        Value::List(items) => {
            for item in items {
                collect_data_bindings_in_value(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_data_bindings_in_value(item, out);
            }
        }
        _ => {}
    }
}

/// The binding a `data` declaration defines: its binding name and the data
/// read into the node's slots or content.
fn data_binding(node: &Node) -> Option<(String, Value)> {
    if node
        .content
        .iter()
        .any(|value| matches!(value, Value::Text(_)))
    {
        // The declaration's statement line is preserved when the file could
        // not be read: there is no value to bind.
        return None;
    }
    let binding = ["binding", "name"]
        .iter()
        .find_map(|slot| match node.slots.get(*slot) {
            Some(Value::Text(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
            _ => None,
        })?;
    let mut map = BTreeMap::new();
    for (name, value) in &node.slots {
        if DATA_CONTROL_SLOTS.contains(&name.as_str()) {
            continue;
        }
        map.insert(name.clone(), value.clone());
    }
    if !map.is_empty() {
        return Some((binding, Value::Map(map)));
    }
    let values: Vec<Value> = node
        .content
        .iter()
        .map(|value| match value {
            Value::Node(row) => Value::Map(row.slots.clone()),
            other => other.clone(),
        })
        .collect();
    if !values.is_empty() {
        return Some((binding, Value::List(values)));
    }
    // An empty object reads to an empty map; a failed declaration keeps its
    // statement text and returned above.
    Some((binding, Value::Map(BTreeMap::new())))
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
    if node.type_value == "data" {
        read_data_statement(node, vocabulary, options, diagnostics);
        return;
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
    if !is_supported_data_format(&normalized) {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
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
                apply_data_value(node, &data, class, "json", diagnostics, trimmed, raw_span);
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
                    apply_data_value(node, &data, class, "yaml", diagnostics, trimmed, raw_span);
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
        "toml" => match parse_toml_data(trimmed) {
            Ok(data) => {
                apply_data_value(node, &data, class, "toml", diagnostics, trimmed, raw_span);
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
                format!("the TOML data block does not read: {error}"),
                raw_span,
            )),
        },
        "lml" => match parse_lml_data(trimmed) {
            Ok(data) => {
                apply_data_value(node, &data, class, "lml", diagnostics, trimmed, raw_span);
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
                format!("the LML data block does not read: {error}"),
                raw_span,
            )),
        },
        _ => {}
    }
}

/// Parse TOML data into a JSON value.
fn parse_toml_data(text: &str) -> Result<Json, String> {
    let value: toml::Value = toml::from_str(text).map_err(|error| error.to_string())?;
    Ok(toml_to_json(&value))
}

fn toml_to_json(value: &toml::Value) -> Json {
    match value {
        toml::Value::String(text) => Json::String(text.clone()),
        toml::Value::Integer(number) => Json::Number((*number).into()),
        toml::Value::Float(number) => serde_json::Number::from_f64(*number)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        toml::Value::Boolean(flag) => Json::Bool(*flag),
        toml::Value::Datetime(datetime) => Json::String(datetime.to_string()),
        toml::Value::Array(items) => Json::Array(items.iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => Json::Object(
            table
                .iter()
                .map(|(key, value)| (key.clone(), toml_to_json(value)))
                .collect(),
        ),
    }
}

/// Parse LML data into a JSON value: the LML instance or instance collection
/// the data block or file carries. A bare `name = value` body is wrapped in
/// an instance declaration when it is not already an instance document.
fn parse_lml_data(text: &str) -> Result<Json, String> {
    use lutaml_rs::lml::parse_lml;
    let document = parse_lml(text)
        .map_err(|error| error.to_string())
        .or_else(|first_error| {
            let wrapped = format!("instance Data {{\n{text}\n}}\n");
            parse_lml(&wrapped).map_err(|_| first_error)
        })?;
    if let Some(instance) = document.instance.as_deref() {
        return Ok(lml_instance_to_json(instance));
    }
    if let Some(collection) = document.instances.as_ref() {
        let instances: Vec<Json> = collection
            .instances
            .iter()
            .map(lml_instance_to_json)
            .collect();
        if instances.len() == 1 {
            return Ok(instances.into_iter().next().unwrap_or(Json::Null));
        }
        return Ok(Json::Array(instances));
    }
    Err("the LML data carries no instance".to_string())
}

fn lml_instance_to_json(instance: &lutaml_rs::lml::LmlInstance) -> Json {
    let mut map = serde_json::Map::new();
    for attribute in &instance.attributes {
        let Some(name) = attribute.name.as_deref() else {
            continue;
        };
        if name == "Comment" {
            continue;
        }
        if let Some(value) = &attribute.value {
            map.insert(name.to_string(), value.as_value().clone());
        } else if let Some(definition) = &attribute.definition {
            map.insert(name.to_string(), Json::String(definition.clone()));
        } else if !attribute.attributes.is_empty() {
            let mut nested = serde_json::Map::new();
            for child in &attribute.attributes {
                if let (Some(child_name), Some(child_value)) =
                    (child.name.as_deref(), child.value.as_ref())
                {
                    nested.insert(child_name.to_string(), child_value.as_value().clone());
                }
            }
            map.insert(name.to_string(), Json::Object(nested));
        }
    }
    Json::Object(map)
}

/// Read a `data <name> from "<path>" [as <binding>]` declaration (Extension
/// 2, *Data from a file*): resolve the path relative to the document, read
/// the file in the format its extension names (or the declared `format`), and
/// fill the node's slots or content as an inline data block would. A file
/// that cannot be read is SG-IO-001; an unsupported format is SG-Surface-002.
fn read_data_statement(
    node: &mut Node,
    vocabulary: &Vocabulary,
    options: &ParseOptions<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let text = match node.content.first() {
        Some(Value::Text(text)) => text.clone(),
        _ => return,
    };
    let Some(statement) = parse_data_statement(&text) else {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-IO-001".to_string(),
            path: String::new(),
            slot: Some("source".to_string()),
            value: None,
            message: format!("the data declaration `{text}` does not name a file"),
            span: node.content_span(0).or(node.span),
        });
        return;
    };
    let raw_span = node.content_span(0).or(node.span);
    let format = statement
        .format
        .clone()
        .or_else(|| format_from_path(&statement.path));
    let format = match format {
        Some(format) if is_supported_data_format(&format) => format.to_ascii_lowercase(),
        Some(format) => {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Surface-002".to_string(),
                path: String::new(),
                slot: Some("format".to_string()),
                value: Some(format.clone()),
                message: format!(
                    "the data block names the format `{format}`, which is not supported"
                ),
                span: node
                    .content_span(0)
                    .or(node.span)
                    .or(node.slot_span("format")),
            });
            return;
        }
        None => {
            let extension = Path::new(&statement.path)
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("")
                .to_string();
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Surface-002".to_string(),
                path: String::new(),
                slot: Some("format".to_string()),
                value: Some(extension),
                message: format!(
                    "the data file `{}` names no format the engine reads",
                    statement.path
                ),
                span: raw_span,
            });
            return;
        }
    };
    let resolved = crate::vfs::resolve_path(node.base.as_deref().or(options.base), &statement.path);
    let Some(file_text) = crate::vfs::read_text(&resolved) else {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-IO-001".to_string(),
            path: String::new(),
            slot: Some("source".to_string()),
            value: Some(statement.path.clone()),
            message: format!(
                "the data file `{}` cannot be read: {}",
                statement.path,
                resolved.display()
            ),
            span: raw_span,
        });
        return;
    };
    let class = vocabulary.class(&node.type_value);
    if format == "table" {
        fill_table_text(node, file_text.trim());
        apply_data_control_slots(node, &statement, &format);
        return;
    }
    if format == "xml" {
        match xml::parse(file_text.trim()) {
            Ok(element) => {
                apply_xml(node, &element, class, "xml", diagnostics, &file_text, None);
                node.content.clear();
                node.content_spans.clear();
                apply_data_control_slots(node, &statement, &format);
                validate_schema(
                    node,
                    SchemaData::Xml(&element),
                    options,
                    diagnostics,
                    &file_text,
                    None,
                );
            }
            Err(error) => diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Surface-001".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: format!("the XML data file does not read: {error}"),
                span: raw_span,
            }),
        }
        return;
    }
    let parsed = match format.as_str() {
        "json" => serde_json::from_str::<Json>(file_text.trim()).map_err(|error| error.to_string()),
        "yaml" => serde_yaml_ng::from_str::<serde_yaml_ng::Value>(file_text.trim())
            .map_err(|error| error.to_string())
            .and_then(|yaml| serde_json::to_value(&yaml).map_err(|error| error.to_string())),
        "toml" => parse_toml_data(file_text.trim()),
        "lml" => parse_lml_data(file_text.trim()),
        _ => unreachable!("the format is checked above"),
    };
    match parsed {
        Ok(data) => {
            match &data {
                Json::Object(_) => {
                    apply_json(node, &data, class, &format, diagnostics, &file_text, None);
                }
                Json::Array(items) => {
                    node.content = items.iter().map(json_to_value).collect();
                    node.content_spans = vec![None; node.content.len()];
                }
                _ => {}
            }
            if !matches!(&data, Json::Array(_)) {
                node.content.clear();
                node.content_spans.clear();
            }
            apply_data_control_slots(node, &statement, &format);
            validate_schema(
                node,
                SchemaData::Json(&data),
                options,
                diagnostics,
                &file_text,
                None,
            );
        }
        Err(error) => {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Surface-001".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: format!("the {format} data file does not read: {error}"),
                span: raw_span,
            });
        }
    }
}

fn apply_data_control_slots(node: &mut Node, statement: &DataStatement, format: &str) {
    if let Some(span) = node.span {
        node.slot_spans.entry("name".to_string()).or_insert(span);
    }
    node.slots
        .insert("name".to_string(), Value::Text(statement.name.clone()));
    node.slots
        .insert("source".to_string(), Value::Text(statement.path.clone()));
    node.slots
        .insert("format".to_string(), Value::Text(format.to_string()));
    if let Some(binding) = &statement.binding {
        node.slots
            .insert("binding".to_string(), Value::Text(binding.clone()));
    }
    if let Some(schema) = &statement.schema {
        node.slots
            .insert("schema".to_string(), Value::Text(schema.clone()));
    }
}

struct DataStatement {
    name: String,
    path: String,
    binding: Option<String>,
    format: Option<String>,
    schema: Option<String>,
}

/// Parse the rest of a `data` declaration: `<name> from "<path>" [as
/// <binding>] [format: <format>] [schema: "<path>"]`.
fn parse_data_statement(text: &str) -> Option<DataStatement> {
    let tokens = statement_tokens(text);
    if tokens.len() < 3 || !tokens[1].eq_ignore_ascii_case("from") {
        return None;
    }
    let name = tokens[0].clone();
    let path = tokens[2].clone();
    let mut binding = None;
    let mut format = None;
    let mut schema = None;
    let mut index = 3usize;
    while index < tokens.len() {
        let token = tokens[index].as_str();
        let (key, inline_value) = match token.split_once(':') {
            Some((key, value)) if !value.is_empty() => (key, Some(value.to_string())),
            Some((key, _)) => (key, None),
            None => (token, None),
        };
        match key {
            "as" => {
                index += 1;
                binding = tokens.get(index).cloned();
            }
            "format" => {
                index += 1;
                format = inline_value.or_else(|| tokens.get(index).cloned());
            }
            "schema" => {
                index += 1;
                schema = inline_value.or_else(|| tokens.get(index).cloned());
            }
            _ => {}
        }
        index += 1;
    }
    Some(DataStatement {
        name,
        path,
        binding,
        format,
        schema,
    })
}

/// Split a statement's rest-of-line into tokens, keeping a quoted string as
/// one token with the quotes removed.
fn statement_tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index].is_whitespace() {
            index += 1;
            continue;
        }
        if chars[index] == '"' || chars[index] == '\'' {
            let quote = chars[index];
            index += 1;
            let mut token = String::new();
            while index < chars.len() {
                if chars[index] == '\\' && index + 1 < chars.len() {
                    token.push(chars[index + 1]);
                    index += 2;
                    continue;
                }
                if chars[index] == quote {
                    index += 1;
                    break;
                }
                token.push(chars[index]);
                index += 1;
            }
            tokens.push(token);
            continue;
        }
        let mut token = String::new();
        while index < chars.len() && !chars[index].is_whitespace() {
            token.push(chars[index]);
            index += 1;
        }
        tokens.push(token);
    }
    tokens
}

fn format_from_path(path: &str) -> Option<String> {
    let extension = Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())?
        .to_ascii_lowercase();
    Some(match extension.as_str() {
        "json" => "json".to_string(),
        "yaml" | "yml" => "yaml".to_string(),
        "xml" => "xml".to_string(),
        "lml" => "lml".to_string(),
        "toml" => "toml".to_string(),
        "table" | "tsv" | "csv" => "table".to_string(),
        _ => return None,
    })
}

/// Fill a data node's content with the rows of a table-format file: the
/// header row names the slots of each row node.
fn fill_table_text(node: &mut Node, text: &str) {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let Some(header_line) = lines.first() else {
        return;
    };
    let header = table_cells_with_spans(header_line.trim_start_matches('|'), None);
    let columns: Vec<String> = header.into_iter().map(|cell| cell.text).collect();
    let mut rows = Vec::new();
    for line in lines.iter().skip(1) {
        let cells = table_cells_with_spans(line.trim_start_matches('|'), None);
        let mut row = Node::new(node.type_value.clone());
        row.span = node.span;
        row.base = node.base.clone();
        for (index, column) in columns.iter().enumerate() {
            if column.is_empty() {
                continue;
            }
            if let Some(cell) = cells.get(index) {
                if !cell.text.is_empty() {
                    row.slots
                        .insert(column.clone(), Value::Text(cell.text.clone()));
                }
            }
        }
        rows.push(Value::Node(Box::new(row)));
    }
    node.content = rows;
    node.content_spans = vec![None; node.content.len()];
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
                constraint: None,
                suggestion: None,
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
        row.base = node.base.clone();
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
                constraint: None,
                suggestion: None,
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
        constraint: None,
        suggestion: None,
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

fn data_diagnostic(message: String, span: Option<Span>) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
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

/// Fill a data node from a parsed JSON value: an object fills its slots and
/// an array of objects becomes one row node per object (an instance
/// collection read from LML, or a JSON or TOML array of records).
fn apply_data_value(
    node: &mut Node,
    data: &Json,
    class: Option<&ClassSchema>,
    format: &str,
    diagnostics: &mut Vec<Diagnostic>,
    raw: &str,
    raw_span: Option<Span>,
) {
    match data {
        Json::Array(items) if !items.is_empty() && items.iter().all(Json::is_object) => {
            let mut rows = Vec::with_capacity(items.len());
            let mut spans = Vec::with_capacity(items.len());
            for item in items {
                let mut row = Node::new(node.type_value.clone());
                row.span = node.span;
                row.base = node.base.clone();
                apply_json(&mut row, item, class, format, diagnostics, raw, raw_span);
                rows.push(Value::Node(Box::new(row)));
                spans.push(node.span);
            }
            node.content = rows;
            node.content_spans = spans;
        }
        Json::Object(_) => {
            apply_json(node, data, class, format, diagnostics, raw, raw_span);
            node.content.clear();
            node.content_spans.clear();
        }
        _ => {
            node.content.clear();
            node.content_spans.clear();
        }
    }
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
            constraint: None,
            suggestion: None,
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
    let Some(base) = node.base.as_deref().or(options.base) else {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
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
                constraint: None,
                suggestion: None,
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
                    constraint: None,
                    suggestion: None,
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
            constraint: None,
            suggestion: None,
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
    fn a_toml_data_block_fills_the_slots_of_its_type() {
        let source = "use rice\n\n{\ntype: rice.sample\nformat: toml\n\nmass = \"2.5 µg\"\nmoisture = \"15 %\"\n}\n";
        let output = parsed(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let block = find_node(&output.document.root, "rice.sample").unwrap();
        assert_eq!(
            block.slots.get("mass"),
            Some(&Value::Text("2.5 µg".to_string()))
        );
        assert_eq!(
            block.slots.get("moisture"),
            Some(&Value::Text("15 %".to_string()))
        );
    }

    #[test]
    fn an_lml_data_block_fills_the_slots_of_its_type() {
        let source = "use rice\n\n{\ntype: rice.sample\nformat: lml\n\ninstance Sample {\n  mass = \"2.5 µg\"\n  moisture = \"15 %\"\n}\n}\n";
        let output = parsed(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let block = find_node(&output.document.root, "rice.sample").unwrap();
        assert_eq!(
            block.slots.get("mass"),
            Some(&Value::Text("2.5 µg".to_string()))
        );
        assert_eq!(
            block.slots.get("moisture"),
            Some(&Value::Text("15 %".to_string()))
        );
    }

    #[test]
    fn an_lml_data_block_accepts_a_bare_instance_body() {
        let source = "use rice\n\n{\ntype: rice.sample\nformat: lml\n\nmass = \"2.5 µg\"\nmoisture = \"15 %\"\n}\n";
        let output = parsed(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let block = find_node(&output.document.root, "rice.sample").unwrap();
        assert_eq!(
            block.slots.get("mass"),
            Some(&Value::Text("2.5 µg".to_string()))
        );
    }

    #[test]
    fn an_lml_instance_collection_becomes_rows() {
        let source = "use rice\n\n{\ntype: rice.sample\nformat: lml\n\ninstances {\n  instance Sample {\n    mass = \"2.5 µg\"\n    moisture = \"15 %\"\n  }\n  instance Sample {\n    mass = \"3.1 µg\"\n    moisture = \"14 %\"\n  }\n}\n}\n";
        let output = parsed(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let block = find_node(&output.document.root, "rice.sample").unwrap();
        assert_eq!(block.content.len(), 2, "one row node per instance");
        let Value::Node(row) = &block.content[0] else {
            panic!("a row is a node");
        };
        assert_eq!(
            row.slots.get("mass"),
            Some(&Value::Text("2.5 µg".to_string()))
        );
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "selagraph-data-file-{name}-{}-{}",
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
    fn a_data_file_binds_its_value_to_expressions() {
        let dir = temp_dir("yaml");
        std::fs::write(
            dir.join("limits.yaml"),
            "limits:\n  - defect: organic\n    milled-rice: 0.5\n",
        )
        .expect("the data file writes");
        let source = "data limits from \"limits.yaml\" as limit-set\n";
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            ..crate::parser::ParseOptions::default()
        };
        let output = crate::parser::parse_recovering(source, &options).expect("recovers");
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let block = find_node(&output.document.root, "data").expect("the data node");
        assert_eq!(
            block.slots.get("binding"),
            Some(&Value::Text("limit-set".to_string()))
        );
        let value =
            crate::eval::evaluate_expression(&output.document, "limit-set.limits[0].defect")
                .expect("the data binding is in scope");
        assert_eq!(value, Value::Text("organic".to_string()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_data_file_reads_each_supported_format() {
        let dir = temp_dir("formats");
        std::fs::write(
            dir.join("sample.json"),
            r#"{"mass": "2.5 µg", "moisture": "15 %"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("sample.toml"),
            "mass = \"2.5 µg\"\nmoisture = \"15 %\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("sample.lml"),
            "instance Sample {\n  mass = \"2.5 µg\"\n  moisture = \"15 %\"\n}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("sample.xml"),
            "<sample><mass>2.5 µg</mass><moisture>15 %</moisture></sample>",
        )
        .unwrap();
        for name in ["sample.json", "sample.toml", "sample.lml", "sample.xml"] {
            let source = format!("data sample from \"{name}\"\n");
            let options = crate::parser::ParseOptions {
                base: Some(&dir),
                ..crate::parser::ParseOptions::default()
            };
            let output = crate::parser::parse_recovering(&source, &options).expect("recovers");
            assert!(
                output.diagnostics.is_empty(),
                "{name}: {:?}",
                output.diagnostics
            );
            let value = crate::eval::evaluate_expression(&output.document, "sample.mass")
                .unwrap_or_else(|diagnostics| panic!("{name}: {diagnostics:?}"));
            assert_eq!(value, Value::Text("2.5 µg".to_string()), "{name}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_table_data_file_becomes_rows() {
        let dir = temp_dir("table");
        std::fs::write(
            dir.join("rows.table"),
            "| mass | moisture |\n| 2.5 µg | 15 % |\n",
        )
        .unwrap();
        let source = "data rows from \"rows.table\"\n";
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            ..crate::parser::ParseOptions::default()
        };
        let output = crate::parser::parse_recovering(source, &options).expect("recovers");
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let value = crate::eval::evaluate_expression(&output.document, "rows[0].mass")
            .expect("the table row is bound");
        assert_eq!(value, Value::Text("2.5 µg".to_string()));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_data_file_validates_against_its_declared_schema() {
        let dir = temp_dir("schema");
        std::fs::write(dir.join("sample.json"), r#"{"mass": 15}"#).unwrap();
        std::fs::write(
            dir.join("sample.schema.json"),
            r#"{"type":"object","properties":{"mass":{"type":"string"}}}"#,
        )
        .unwrap();
        let source = "data sample from \"sample.json\" schema: \"sample.schema.json\"\n";
        let schemas = vec!["sample.schema.json".to_string()];
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            modules: &[],
            schemas: &schemas,
        };
        let output = crate::parser::parse_recovering(source, &options).expect("recovers");
        assert_eq!(codes(&output.diagnostics), vec!["SG-Schema-001"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_data_file_is_sg_io_001_and_preserves_the_text() {
        let dir = temp_dir("missing");
        let source = "data limits from \"no-such-file.yaml\"\n";
        let options = crate::parser::ParseOptions {
            base: Some(&dir),
            ..crate::parser::ParseOptions::default()
        };
        let output = crate::parser::parse_recovering(source, &options).expect("recovers");
        assert_eq!(codes(&output.diagnostics), vec!["SG-IO-001"]);
        let block = find_node(&output.document.root, "data").expect("the data node");
        assert!(block
            .content
            .iter()
            .any(|value| matches!(value, Value::Text(text) if text.contains("no-such-file.yaml"))));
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

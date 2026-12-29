//! Selagraph projections and flattening.
//!
//! Every output is a projection of the model graph: a projection carries the
//! graph to an output representation — HTML, PDF, SVG, JSON-LD — and a
//! flattening carries it to a flat, configurable format — JSON, YAML, XML,
//! CSV, a text report — according to a declared mapping (Core 0; Extension 3,
//! *Projections and output*).
//!
//! This slice of the projector (selagraph/selagraph#20) serves the flattening
//! targets a pure library produces: [`project`] resolves `json`, `yaml`,
//! `xml`, `csv`, `text` and `jsonld`. The presentation targets (`html`, `pdf`,
//! `svg`, `rxl`) are projections of the hub and are not served here: an
//! unknown target is the diagnostic `SG-Unresolved-006` naming the target
//! (R3, *Unresolved names*).
//!
//! # Output shapes
//!
//! A node's default serialization is the typed graph element `{type, id,
//! locale, slots, content}`: `json` writes it as the JSON object, `yaml`
//! serializes the same object through `serde_yaml_ng`, and `xml` writes it as
//! the `<node type="…">` element with `<slots>`, `<content>` and one typed
//! element per value (`<text>`, `<number>`, `<boolean>`, `<nil/>`,
//! `<localized>`, `<list>`, `<map>`, `<reference>`, `<expression>`, `<node>`).
//! `csv` is a flattening: a header row and one row per node of the graph in
//! graph order, the columns `type`, `id`, `locale` followed by the slot
//! columns. `text` is a readable indented report of the same node.
//! `jsonld` types every node by the IRI of its class under its model's
//! namespace (`@type: "prefix:class-path"`) and generates the root
//! `@context` from the loaded namespaces, binding a prefix to its base IRI;
//! a model that declares no namespace is bound under its module name.
//!
//! A schema's declared mapping is consulted where the vocabulary carries one:
//! for `csv`, a class's key-value field mappings select the columns, their
//! order and their wire names (slots a row does not fill are empty), and
//! otherwise the class's declared slot order (then any remaining slots) fixes
//! the column order; a row of an unloaded type contributes its slots in slot
//! order.
//!
//! # Determinism, escaping and lossiness
//!
//! Every projection is a pure function of the graph, the target and the
//! vocabulary: the same graph and target produce byte-identical output. Each
//! projection escapes its own syntax (JSON and YAML string escaping through
//! their serializers, XML text and attribute escaping, CSV quoting per RFC
//! 4180) and never relies on the document to escape for it.
//!
//! `json`, `yaml` and `xml` carry the whole graph; `jsonld` carries the
//! graph as a typed semantic resource and is lossy only in that it does not
//! repeat the `@context` on nested nodes. `csv` and `text` are lossy
//! flattenings: a compound slot value (a localized value, list, map or node)
//! is rendered as its compact JSON form in a cell, and the nesting of the
//! graph is flattened to rows or indented lines.

use std::collections::{BTreeMap, BTreeSet};

use crate::core::{Diagnostic, Document, Node, Value};
use crate::lml::{ClassSchema, FieldMapping, ModuleSchema, NamespaceSchema, Vocabulary};
use serde_json::{Map as JsonMap, Value as Json};

/// The target names this slice of the projector serves.
pub const TARGETS: &[&str] = &["json", "yaml", "xml", "csv", "text", "jsonld"];

/// The base IRI a model's namespace takes in the JSON-LD `@context` when the
/// model declares no namespace of its own.
const DEFAULT_NAMESPACE_BASE: &str = "https://www.selagraph.org/ns/";

/// Project a document to a target, as the bytes of the output.
///
/// The targets of [`TARGETS`] produce the shapes documented on [`to_json`],
/// [`to_yaml`], [`to_xml`], [`to_csv`], [`to_text`] and [`to_jsonld`]. An
/// unknown target returns `SG-Unresolved-006` naming the target and the
/// projected node (Extension 3, *Unknown targets*; R3).
///
/// The projection is deterministic: the same graph and target produce the
/// same bytes. Where a target flattens the graph beyond recovery (`csv` and
/// `text`, see the module documentation) the projection is lossy in the
/// documented way.
pub fn project(document: &Document, target: &str) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let output = match target {
        "json" => to_json(document),
        "yaml" => to_yaml(document),
        "xml" => to_xml(document),
        "csv" => to_csv(document),
        "text" => to_text(document),
        "jsonld" => to_jsonld(document),
        other => {
            return Err(vec![Diagnostic {
                code: "SG-Unresolved-006".to_string(),
                path: String::new(),
                slot: None,
                value: Some(other.to_string()),
                message: format!(
                    "the target `{other}` resolves to no projection of `{}`",
                    document.root.type_value
                ),
            }])
        }
    };
    Ok(output.into_bytes())
}

/// Serialize a document's graph to JSON: the typed graph — each node its
/// type, id, locale, slots and content.
///
/// Maps are written in key order (the serializer's map is ordered) and strings
/// are escaped for JSON, so the output is deterministic.
pub fn to_json(document: &Document) -> String {
    serde_json::to_string(&node_json(&document.root)).unwrap_or_else(|_| "{}".to_string())
}

/// Serialize a document's graph to YAML: the same typed graph object as
/// [`to_json`], through `serde_yaml_ng`.
///
/// Strings are escaped for YAML by the serializer; the output is
/// deterministic.
pub fn to_yaml(document: &Document) -> String {
    serde_yaml_ng::to_string(&yaml_value(&node_json(&document.root))).unwrap_or_default()
}

/// Convert the typed graph element to a YAML value so the YAML serializer
/// sees plain scalars and mappings (a `serde_json::Number` serializes through
/// its private newtype otherwise).
fn yaml_value(json: &Json) -> serde_yaml_ng::Value {
    match json {
        Json::Null => serde_yaml_ng::Value::Null,
        Json::Bool(boolean) => serde_yaml_ng::Value::Bool(*boolean),
        Json::Number(number) => {
            let number = match (number.as_i64(), number.as_u64()) {
                (Some(integer), _) => serde_yaml_ng::Number::from(integer),
                (_, Some(integer)) => serde_yaml_ng::Number::from(integer),
                _ => serde_yaml_ng::Number::from(number.as_f64().unwrap_or(0.0)),
            };
            serde_yaml_ng::Value::Number(number)
        }
        Json::String(text) => serde_yaml_ng::Value::String(text.clone()),
        Json::Array(items) => {
            serde_yaml_ng::Value::Sequence(items.iter().map(yaml_value).collect())
        }
        Json::Object(map) => serde_yaml_ng::Value::Mapping(
            map.iter()
                .map(|(key, value)| (serde_yaml_ng::Value::String(key.clone()), yaml_value(value)))
                .collect(),
        ),
    }
}

/// Serialize a document's graph to XML.
///
/// The root is a `<node type="…">` element carrying an optional `id` and
/// `locale` attribute; its children are `<slots>` (one `<slot name="…">` per
/// slot in slot order) and `<content>` (one element per content value). A
/// value is an element named by its kind: `<text>`, `<number>`,
/// `<boolean>`, `<nil/>`, `<localized>` (with `<locale name="…">` children),
/// `<list>`, `<map>` (with `<entry name="…">` children), `<reference>`,
/// `<expression>` or a nested `<node>`.
///
/// XML text and attribute values are escaped (`&`, `<`, `>` and, in an
/// attribute, `"`); the output is deterministic.
pub fn to_xml(document: &Document) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    write_xml_node(&mut out, &document.root, 0);
    out
}

/// Flatten a document's graph to CSV: a header row and one row per node of
/// the graph in graph order.
///
/// The first columns are `type`, `id` and `locale`; the remaining columns are
/// the slot columns, in the order the vocabulary declares them (a class's
/// key-value field mappings select and rename them, else the class's declared
/// slot order, else slot order) and first seen across the rows. A missing
/// value is an empty cell. Cells are quoted per RFC 4180 when they contain a
/// comma, a quote or a line break; a compound slot value is written as its
/// compact JSON form. Flattening is lossy: the graph nesting is reduced to
/// rows.
pub fn to_csv(document: &Document) -> String {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    let rows: Vec<(&Node, Vec<(String, String)>)> = nodes
        .into_iter()
        .map(|node| (node, node_columns(node, &document.vocabulary)))
        .collect();
    let mut header: Vec<String> = vec!["type".to_string(), "id".to_string(), "locale".to_string()];
    for (_, columns) in &rows {
        for (_, column) in columns {
            if !header.contains(column) {
                header.push(column.clone());
            }
        }
    }
    let mut out = String::new();
    push_csv_row(&mut out, &header);
    for (node, columns) in &rows {
        let mut cells = vec![
            node.type_value.clone(),
            node.id.clone().unwrap_or_default(),
            node.locale.clone().unwrap_or_default(),
        ];
        for column in header.iter().skip(3) {
            let value = columns
                .iter()
                .find(|(_, name)| name == column)
                .and_then(|(slot, _)| node.slots.get(slot));
            cells.push(value.map(value_inline).unwrap_or_default());
        }
        push_csv_row(&mut out, &cells);
    }
    out
}

/// Flatten a document's graph to a text report.
///
/// Every node is an indented block: `node <type>`, then `id` and `locale`
/// where present, `slots:` with one `name: value` line per slot, and
/// `content:` with one indented value per content item (`text: …`,
/// `number: …`, `boolean: …`, `nil`, `localized:` with `locale: text` lines,
/// `list:`, `map:`, `reference: #…`, `expression: = …`, or a nested node
/// block). Text values are written as-is; the text target has no syntax to
/// escape. Flattening is lossy: a compound slot value is written inline as
/// its compact JSON form.
pub fn to_text(document: &Document) -> String {
    let mut out = String::new();
    write_text_node(&mut out, &document.root, 0);
    out
}

/// Project a document's graph to JSON-LD.
///
/// A node is typed by the IRI of its class under its model's namespace:
/// `@type` is the compact IRI `prefix:class-path`, and the root carries an
/// `@context` binding each prefix to the base IRI of the loaded namespace
/// (Extension 1, *Namespaces*). A model that declares no namespace is bound
/// under its module name to `https://www.selagraph.org/ns/<module>#`. An
/// identifier is `@id`, a locale is `@language`; the slots and content keep
/// the graph's `slots` and `content` members.
///
/// JSON-LD is lossy only in that the `@context` is written once, on the root.
pub fn to_jsonld(document: &Document) -> String {
    let (context, prefixes) = jsonld_namespaces(document);
    let mut object = JsonMap::new();
    object.insert(
        "@context".to_string(),
        Json::Object(
            context
                .into_iter()
                .map(|(prefix, uri)| (prefix, Json::String(uri)))
                .collect(),
        ),
    );
    if let Json::Object(node) = jsonld_node(&document.root, &prefixes) {
        for (key, value) in node {
            object.insert(key, value);
        }
    }
    serde_json::to_string(&Json::Object(object)).unwrap_or_else(|_| "{}".to_string())
}

// --- the typed graph element ------------------------------------------------

fn node_json(node: &Node) -> Json {
    let mut object = JsonMap::new();
    object.insert("type".to_string(), Json::String(node.type_value.clone()));
    if let Some(id) = &node.id {
        object.insert("id".to_string(), Json::String(id.clone()));
    }
    if let Some(locale) = &node.locale {
        object.insert("locale".to_string(), Json::String(locale.clone()));
    }
    let slots: JsonMap<String, Json> = node
        .slots
        .iter()
        .map(|(key, value)| (key.clone(), value_json(value)))
        .collect();
    object.insert("slots".to_string(), Json::Object(slots));
    object.insert(
        "content".to_string(),
        Json::Array(node.content.iter().map(value_json).collect()),
    );
    Json::Object(object)
}

fn value_json(value: &Value) -> Json {
    match value {
        Value::Text(text) => Json::String(text.clone()),
        Value::Number(number) => serde_json::Number::from_f64(*number)
            .map(Json::Number)
            .unwrap_or(Json::Null),
        Value::Quantity(quantity) => Json::String(quantity.render()),
        Value::Boolean(boolean) => Json::Bool(*boolean),
        Value::Nil => Json::Null,
        Value::Localized(map) => Json::Object(
            map.iter()
                .map(|(key, text)| (key.clone(), Json::String(text.clone())))
                .collect(),
        ),
        Value::List(items) => Json::Array(items.iter().map(value_json).collect()),
        Value::Map(map) => Json::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), value_json(value)))
                .collect(),
        ),
        Value::Reference(id) => Json::String(format!("#{id}")),
        Value::Expression(text) => Json::String(format!("= {text}")),
        Value::Node(node) => node_json(node),
    }
}

/// The locale-neutral text of a number, in the same spelling JSON uses.
fn number_text(number: f64) -> String {
    serde_json::Number::from_f64(number)
        .map(|number| number.to_string())
        .unwrap_or_else(|| "null".to_string())
}

/// A value rendered inline: plain text for scalars, the compact JSON form for
/// compound values.
fn value_inline(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Number(number) => number_text(*number),
        Value::Quantity(quantity) => quantity.render(),
        Value::Boolean(boolean) => boolean.to_string(),
        Value::Nil => String::new(),
        Value::Localized(map) => map
            .iter()
            .map(|(locale, text)| format!("{locale}: {text}"))
            .collect::<Vec<_>>()
            .join("; "),
        Value::Reference(id) => format!("#{id}"),
        Value::Expression(text) => format!("= {text}"),
        Value::List(_) | Value::Map(_) | Value::Node(_) => {
            serde_json::to_string(&value_json(value)).unwrap_or_default()
        }
    }
}

// --- XML --------------------------------------------------------------------

fn write_xml_node(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    out.push_str(&format!(
        "{pad}<node type=\"{}\"",
        xml_attribute(&node.type_value)
    ));
    if let Some(id) = &node.id {
        out.push_str(&format!(" id=\"{}\"", xml_attribute(id)));
    }
    if let Some(locale) = &node.locale {
        out.push_str(&format!(" locale=\"{}\"", xml_attribute(locale)));
    }
    if node.slots.is_empty() && node.content.is_empty() {
        out.push_str("/>\n");
        return;
    }
    out.push_str(">\n");
    if !node.slots.is_empty() {
        out.push_str(&format!("{pad}  <slots>\n"));
        for (key, value) in &node.slots {
            out.push_str(&format!(
                "{pad}    <slot name=\"{}\">\n",
                xml_attribute(key)
            ));
            write_xml_value(out, value, indent + 3);
            out.push_str(&format!("{pad}    </slot>\n"));
        }
        out.push_str(&format!("{pad}  </slots>\n"));
    }
    if !node.content.is_empty() {
        out.push_str(&format!("{pad}  <content>\n"));
        for value in &node.content {
            write_xml_value(out, value, indent + 2);
        }
        out.push_str(&format!("{pad}  </content>\n"));
    }
    out.push_str(&format!("{pad}</node>\n"));
}

fn write_xml_value(out: &mut String, value: &Value, indent: usize) {
    let pad = "  ".repeat(indent);
    match value {
        Value::Text(text) => {
            out.push_str(&format!("{pad}<text>{}</text>\n", xml_text(text)));
        }
        Value::Number(number) => {
            out.push_str(&format!("{pad}<number>{}</number>\n", number_text(*number)));
        }
        Value::Quantity(quantity) => {
            out.push_str(&format!(
                "{pad}<quantity>{}</quantity>\n",
                xml_text(&quantity.render())
            ));
        }
        Value::Boolean(boolean) => {
            out.push_str(&format!("{pad}<boolean>{boolean}</boolean>\n"));
        }
        Value::Nil => out.push_str(&format!("{pad}<nil/>\n")),
        Value::Localized(map) => {
            if map.is_empty() {
                out.push_str(&format!("{pad}<localized/>\n"));
            } else {
                out.push_str(&format!("{pad}<localized>\n"));
                for (locale, text) in map {
                    out.push_str(&format!(
                        "{pad}  <locale name=\"{}\">{}</locale>\n",
                        xml_attribute(locale),
                        xml_text(text)
                    ));
                }
                out.push_str(&format!("{pad}</localized>\n"));
            }
        }
        Value::List(items) => {
            if items.is_empty() {
                out.push_str(&format!("{pad}<list/>\n"));
            } else {
                out.push_str(&format!("{pad}<list>\n"));
                for item in items {
                    write_xml_value(out, item, indent + 1);
                }
                out.push_str(&format!("{pad}</list>\n"));
            }
        }
        Value::Map(map) => {
            if map.is_empty() {
                out.push_str(&format!("{pad}<map/>\n"));
            } else {
                out.push_str(&format!("{pad}<map>\n"));
                for (key, value) in map {
                    out.push_str(&format!("{pad}  <entry name=\"{}\">\n", xml_attribute(key)));
                    write_xml_value(out, value, indent + 2);
                    out.push_str(&format!("{pad}  </entry>\n"));
                }
                out.push_str(&format!("{pad}</map>\n"));
            }
        }
        Value::Reference(id) => {
            out.push_str(&format!("{pad}<reference>#{}</reference>\n", xml_text(id)));
        }
        Value::Expression(text) => {
            out.push_str(&format!(
                "{pad}<expression>= {}</expression>\n",
                xml_text(text)
            ));
        }
        Value::Node(node) => write_xml_node(out, node, indent),
    }
}

/// Escape text for an XML text node.
fn xml_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Escape text for an XML attribute value in double quotes.
fn xml_attribute(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

// --- CSV --------------------------------------------------------------------

/// Every node of the graph in graph order: the node, then the nodes nested in
/// its slot values, then the nodes nested in its content.
fn collect_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    out.push(node);
    for value in node.slots.values() {
        collect_value_nodes(value, out);
    }
    for value in &node.content {
        collect_value_nodes(value, out);
    }
}

fn collect_value_nodes<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => collect_nodes(node, out),
        Value::List(items) => {
            for item in items {
                collect_value_nodes(item, out);
            }
        }
        Value::Map(map) => {
            for value in map.values() {
                collect_value_nodes(value, out);
            }
        }
        Value::Text(_)
        | Value::Number(_)
        | Value::Quantity(_)
        | Value::Boolean(_)
        | Value::Nil
        | Value::Localized(_)
        | Value::Reference(_)
        | Value::Expression(_) => {}
    }
}

/// The slot-to-column pairs of a row, in column-eligible order: the class's
/// key-value field mappings when it declares one, else the class's declared
/// slot order followed by any remaining slot, else the node's slots in slot
/// order.
fn node_columns(node: &Node, vocabulary: &Vocabulary) -> Vec<(String, String)> {
    if let Some(class) = vocabulary.class(&node.type_value) {
        let mappings = csv_field_mappings(class);
        if !mappings.is_empty() {
            return mappings
                .into_iter()
                .map(|mapping| (mapping.slot.clone(), mapping.wire_name.clone()))
                .collect();
        }
        let mut columns = Vec::new();
        let mut seen = BTreeSet::new();
        for slot in &class.slot_order {
            if seen.insert(slot.clone()) {
                columns.push((slot.clone(), slot.clone()));
            }
        }
        for slot in node.slots.keys() {
            if seen.insert(slot.clone()) {
                columns.push((slot.clone(), slot.clone()));
            }
        }
        return columns;
    }
    node.slots
        .keys()
        .map(|slot| (slot.clone(), slot.clone()))
        .collect()
}

/// The field mappings of a class that select the columns of a key-value
/// flattening: the mappings declared for a `csv`, `key_value` (or `hash`)
/// format, else whatever key-value mappings the class declares.
fn csv_field_mappings(class: &ClassSchema) -> Vec<&FieldMapping> {
    let preferred: Vec<&FieldMapping> = class
        .field_mappings
        .iter()
        .filter(|mapping| is_key_value_format(mapping.format.as_deref()))
        .collect();
    if preferred.is_empty() {
        class.field_mappings.iter().collect()
    } else {
        preferred
    }
}

fn is_key_value_format(format: Option<&str>) -> bool {
    format.is_none_or(|format| matches!(format, "csv" | "key_value" | "hash"))
}

fn push_csv_row(out: &mut String, cells: &[String]) {
    for (index, cell) in cells.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&csv_field(cell));
    }
    out.push('\n');
}

/// Quote a CSV field per RFC 4180 when it contains a comma, a quote or a
/// line break; internal quotes are doubled.
fn csv_field(text: &str) -> String {
    if text.contains(',') || text.contains('"') || text.contains('\n') || text.contains('\r') {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

// --- text -------------------------------------------------------------------

fn write_text_node(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    out.push_str(&format!("{pad}node {}\n", node.type_value));
    if let Some(id) = &node.id {
        out.push_str(&format!("{pad}  id: {id}\n"));
    }
    if let Some(locale) = &node.locale {
        out.push_str(&format!("{pad}  locale: {locale}\n"));
    }
    if !node.slots.is_empty() {
        out.push_str(&format!("{pad}  slots:\n"));
        for (key, value) in &node.slots {
            out.push_str(&format!("{pad}    {key}: {}\n", value_inline(value)));
        }
    }
    if !node.content.is_empty() {
        out.push_str(&format!("{pad}  content:\n"));
        for value in &node.content {
            write_text_value(out, value, indent + 2);
        }
    }
}

fn write_text_value(out: &mut String, value: &Value, indent: usize) {
    let pad = "  ".repeat(indent);
    match value {
        Value::Text(text) => out.push_str(&format!("{pad}text: {text}\n")),
        Value::Number(number) => {
            out.push_str(&format!("{pad}number: {}\n", number_text(*number)));
        }
        Value::Quantity(quantity) => {
            out.push_str(&format!("{pad}quantity: {}\n", quantity.render()));
        }
        Value::Boolean(boolean) => out.push_str(&format!("{pad}boolean: {boolean}\n")),
        Value::Nil => out.push_str(&format!("{pad}nil\n")),
        Value::Localized(map) => {
            out.push_str(&format!("{pad}localized:\n"));
            for (locale, text) in map {
                out.push_str(&format!("{pad}  {locale}: {text}\n"));
            }
        }
        Value::List(items) => {
            out.push_str(&format!("{pad}list:\n"));
            for item in items {
                write_text_value(out, item, indent + 1);
            }
        }
        Value::Map(map) => {
            out.push_str(&format!("{pad}map:\n"));
            for (key, value) in map {
                out.push_str(&format!("{pad}  {key}: {}\n", value_inline(value)));
            }
        }
        Value::Reference(id) => out.push_str(&format!("{pad}reference: #{id}\n")),
        Value::Expression(text) => out.push_str(&format!("{pad}expression: = {text}\n")),
        Value::Node(node) => write_text_node(out, node, indent),
    }
}

// --- JSON-LD ----------------------------------------------------------------

/// The JSON-LD `@context` of the document and the prefix each type-value
/// model segment is written under. The context binds every loaded module's
/// declared namespace (or its module name when no namespace is declared) and
/// every model segment named by a node of the graph.
fn jsonld_namespaces(document: &Document) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut context = BTreeMap::new();
    let mut prefixes = BTreeMap::new();
    for (module_name, module) in &document.vocabulary.modules {
        let (prefix, uri) = module_namespace(module);
        context.entry(prefix.clone()).or_insert(uri);
        prefixes.insert(module_name.clone(), prefix);
    }
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    for node in nodes {
        if let Some((model, _)) = node.type_value.split_once('.') {
            if !prefixes.contains_key(model) {
                let prefix = model.to_string();
                let uri = format!("{DEFAULT_NAMESPACE_BASE}{model}#");
                context.entry(prefix.clone()).or_insert(uri);
                prefixes.insert(model.to_string(), prefix);
            }
        }
    }
    (context, prefixes)
}

/// The prefix and base IRI of a loaded module: the declared namespace of the
/// model, or the module name bound to the default Selagraph namespace base.
fn module_namespace(module: &ModuleSchema) -> (String, String) {
    let declared = module
        .namespaces
        .get(&module.name)
        .filter(|namespace| has_uri(namespace))
        .or_else(|| {
            module
                .namespaces
                .values()
                .find(|namespace| has_uri(namespace))
        });
    if let Some((namespace, uri)) = declared.and_then(|namespace| {
        namespace
            .uri
            .as_deref()
            .filter(|uri| !uri.is_empty())
            .map(|uri| (namespace, uri))
    }) {
        let prefix = namespace
            .prefix
            .clone()
            .filter(|prefix| !prefix.is_empty())
            .or_else(|| (!namespace.name.is_empty()).then(|| namespace.name.clone()))
            .unwrap_or_else(|| module.name.clone());
        return (prefix, uri.to_string());
    }
    (
        module.name.clone(),
        format!("{DEFAULT_NAMESPACE_BASE}{}#", module.name),
    )
}

fn has_uri(namespace: &NamespaceSchema) -> bool {
    namespace.uri.as_deref().is_some_and(|uri| !uri.is_empty())
}

fn jsonld_node(node: &Node, prefixes: &BTreeMap<String, String>) -> Json {
    let mut object = JsonMap::new();
    object.insert(
        "@type".to_string(),
        Json::String(jsonld_type(&node.type_value, prefixes)),
    );
    if let Some(id) = &node.id {
        object.insert("@id".to_string(), Json::String(id.clone()));
    }
    if let Some(locale) = &node.locale {
        object.insert("@language".to_string(), Json::String(locale.clone()));
    }
    let slots: JsonMap<String, Json> = node
        .slots
        .iter()
        .map(|(key, value)| (key.clone(), jsonld_value(value, prefixes)))
        .collect();
    object.insert("slots".to_string(), Json::Object(slots));
    object.insert(
        "content".to_string(),
        Json::Array(
            node.content
                .iter()
                .map(|value| jsonld_value(value, prefixes))
                .collect(),
        ),
    );
    Json::Object(object)
}

fn jsonld_value(value: &Value, prefixes: &BTreeMap<String, String>) -> Json {
    match value {
        Value::Node(node) => jsonld_node(node, prefixes),
        Value::List(items) => Json::Array(
            items
                .iter()
                .map(|item| jsonld_value(item, prefixes))
                .collect(),
        ),
        Value::Map(map) => Json::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), jsonld_value(value, prefixes)))
                .collect(),
        ),
        other => value_json(other),
    }
}

/// The JSON-LD type of a node: the compact IRI `prefix:class-path` of its
/// class under its model's namespace, or the type value itself where the
/// type names no model.
fn jsonld_type(type_value: &str, prefixes: &BTreeMap<String, String>) -> String {
    match type_value.split_once('.') {
        Some((model, class_path)) => match prefixes.get(model) {
            Some(prefix) => format!("{prefix}:{class_path}"),
            None => type_value.to_string(),
        },
        None => type_value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Node;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn scope_document() -> Document {
        crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\nlocale: en\n\nBody.\n",
        )
        .expect("the document parses")
    }

    #[test]
    fn an_unknown_target_is_sg_unresolved_006() {
        let doc = Document {
            root: Node::new("iso-standard.document"),
            vocabulary: Vocabulary::default(),
        };
        let err = project(&doc, "html").unwrap_err();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].code, "SG-Unresolved-006");
        assert_eq!(err[0].value.as_deref(), Some("html"));
        assert!(err[0].message.contains("html"));
        assert!(err[0].message.contains("iso-standard.document"));
    }

    #[test]
    fn a_document_projects_to_json() {
        let document = scope_document();
        let json = to_json(&document);
        assert!(json.contains("\"type\":\"iso-standard.section.scope\""));
        assert!(json.contains("\"title\":\"Scope\""));
        assert_eq!(project(&document, "json").unwrap(), json.into_bytes());
    }

    #[test]
    fn a_document_projects_to_yaml() {
        let document = scope_document();
        let yaml = to_yaml(&document);
        let parsed: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(&yaml).expect("the YAML output reads");
        let expected: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(&to_json(&document)).expect("the JSON output reads as YAML");
        assert_eq!(parsed, expected);
        assert!(yaml.contains("type: iso-standard.section.scope"));
        assert!(yaml.contains("title: Scope"));
        assert_eq!(project(&document, "yaml").unwrap(), yaml.into_bytes());
    }

    #[test]
    fn a_document_projects_to_xml() {
        let document = scope_document();
        let xml = to_xml(&document);
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert!(xml.contains("<node type=\"document\">"));
        assert!(
            xml.contains("<node type=\"iso-standard.section.scope\" id=\"scope\" locale=\"en\">")
        );
        assert!(xml.contains("<slot name=\"title\">\n"));
        assert!(xml.contains("<text>Scope</text>"));
        assert!(xml.contains("<text>Body.</text>"));
        assert_eq!(project(&document, "xml").unwrap(), xml.into_bytes());
    }

    #[test]
    fn xml_escapes_text_and_attributes() {
        let mut node = Node::new("demo.sample");
        node.id = Some("a\"b&c".to_string());
        node.slots
            .insert("note".to_string(), Value::Text("a < b & \"c\"".to_string()));
        node.content.push(Value::Text("x > y & z".to_string()));
        let document = Document {
            root: node,
            vocabulary: Vocabulary::default(),
        };
        let xml = to_xml(&document);
        assert!(xml.contains("id=\"a&quot;b&amp;c\""));
        assert!(xml.contains("<text>a &lt; b &amp; \"c\"</text>"));
        assert!(xml.contains("<text>x &gt; y &amp; z</text>"));
    }

    #[test]
    fn a_document_projects_to_csv_with_a_header_and_flattened_rows() {
        let document = scope_document();
        let csv = to_csv(&document);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3, "one header row and one row per node: {csv}");
        assert_eq!(lines[0], "type,id,locale,depth,title");
        assert_eq!(lines[1], "document,,,,");
        assert_eq!(lines[2], "iso-standard.section.scope,scope,en,2.0,Scope");
        assert_eq!(project(&document, "csv").unwrap(), csv.into_bytes());
    }

    #[test]
    fn csv_quotes_commas_quotes_and_line_breaks() {
        let mut node = Node::new("demo.sample");
        node.slots
            .insert("note".to_string(), Value::Text("a, b \"c\"".to_string()));
        let document = Document {
            root: node,
            vocabulary: Vocabulary::default(),
        };
        let csv = to_csv(&document);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "type,id,locale,note");
        assert_eq!(lines[1], "demo.sample,,,\"a, b \"\"c\"\"\"");
    }

    #[test]
    fn csv_uses_a_declared_field_mapping_for_its_columns() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-projections-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("rice.lml"),
            r#"lml "1.0"

namespace rice {
  prefix rice
  uri "https://example.org/ns/rice#"
}

models rice {
  class Sample {
    attribute mass, String
    attribute moisture, String
    attribute grade, String

    mapping key_value {
      map moistureContent to: moisture
      map mass to: mass
    }
  }
}
"#,
        )
        .expect("the model file is written");
        let source =
            "use rice from \"models/rice.lml\"\n\n~~ Scope\ntype: rice.sample\nmass: 2.5 µg\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let csv = to_csv(&document);
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "type,id,locale,moistureContent,mass");
        let sample_row = lines
            .iter()
            .find(|line| line.starts_with("rice.sample,"))
            .expect("the sample row is written");
        assert_eq!(*sample_row, "rice.sample,,,,2.5 µg");
        // The declared mapping is a field selection: `grade` is not a column.
        assert!(!lines[0].contains("grade"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_document_projects_to_text() {
        let document = scope_document();
        let text = to_text(&document);
        assert!(text.contains("node iso-standard.section.scope\n"));
        assert!(text.contains("  id: scope\n"));
        assert!(text.contains("  locale: en\n"));
        assert!(text.contains("  slots:\n"));
        assert!(text.contains("    title: Scope\n"));
        assert!(text.contains("  content:\n"));
        assert!(text.contains("    text: Body.\n"));
        assert_eq!(project(&document, "text").unwrap(), text.into_bytes());
    }

    #[test]
    fn a_document_projects_to_jsonld_with_a_context() {
        let document = scope_document();
        let jsonld = to_jsonld(&document);
        let value: Json = serde_json::from_str(&jsonld).expect("the JSON-LD output reads");
        let context = value
            .get("@context")
            .and_then(Json::as_object)
            .expect("the root carries @context");
        assert_eq!(
            context.get("iso-standard").and_then(Json::as_str),
            Some("https://www.selagraph.org/ns/iso-standard#")
        );
        let section = value
            .get("content")
            .and_then(Json::as_array)
            .and_then(|items| items.first())
            .expect("the section is in the content");
        assert_eq!(
            section.get("@type").and_then(Json::as_str),
            Some("iso-standard:section.scope")
        );
        assert_eq!(section.get("@id").and_then(Json::as_str), Some("scope"));
        assert_eq!(section.get("@language").and_then(Json::as_str), Some("en"));
        assert_eq!(project(&document, "jsonld").unwrap(), jsonld.into_bytes());
    }

    #[test]
    fn jsonld_uses_a_declared_namespace_prefix_and_iri() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-projections-ns-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("rice.lml"),
            r#"lml "1.0"

namespace rice {
  prefix r
  uri "https://example.org/ns/rice#"
}

models rice {
  class Sample {
    attribute mass, String
  }
}
"#,
        )
        .expect("the model file is written");
        let source = "use rice from \"models/rice.lml\"\n\n{\ntype: rice.sample\nmass: 2.5 µg\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let value: Json = serde_json::from_str(&to_jsonld(&document)).expect("the JSON-LD reads");
        let context = value
            .get("@context")
            .and_then(Json::as_object)
            .expect("the root carries @context");
        assert_eq!(
            context.get("r").and_then(Json::as_str),
            Some("https://example.org/ns/rice#")
        );
        let sample = value
            .get("content")
            .and_then(Json::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item.get("@type").and_then(Json::as_str) == Some("r:sample"))
            })
            .expect("the sample is in the content");
        assert_eq!(sample.get("@type").and_then(Json::as_str), Some("r:sample"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_target_is_deterministic() {
        let document = scope_document();
        for target in TARGETS {
            let first = project(&document, target).expect("the target is served");
            let second = project(&document, target).expect("the target is served");
            assert_eq!(first, second, "the `{target}` projection is deterministic");
        }
    }
}

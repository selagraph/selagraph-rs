//! Selagraph projections and flattening.
//!
//! Every output is a projection of the model graph: a projection carries the
//! graph to an output representation — HTML, PDF, SVG, JSON-LD — and a
//! flattening carries it to a flat, configurable format — JSON, YAML, XML,
//! CSV, a text report — according to a declared mapping (Core 0; Extension 3,
//! *Projections and output*).
//!
//! This slice of the projector (selagraph/selagraph#20) serves the flattening
//! targets a pure library produces — `json`, `yaml`, `xml`, `csv`, `text` and
//! `jsonld` — and the `html`, `pdf` and `svg` presentation targets: [`project`]
//! resolves them all. The remaining presentation target (`rxl`) is a
//! projection of the hub and is not served here: an unknown target is the
//! diagnostic `SG-Unresolved-006` naming the target (R3, *Unresolved names*).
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
//! `pdf` and `svg` are presentation projections of the graph's text: [`to_pdf`]
//! lays the graph out on A4 pages with the standard 14 PDF fonts and writes a
//! deterministic PDF document (correct xref offsets, no timestamps), and
//! [`to_svg`] writes a deterministic standalone SVG document with the graph's
//! lines in document order. Both skip raw blocks and render headings,
//! paragraphs, table rows and code in their presentation form.
//!
//! A schema's declared mapping is consulted where the vocabulary carries one:
//! for `csv`, a class's key-value field mappings select the columns, their
//! order and their wire names (slots a row does not fill are empty), and
//! otherwise the class's declared slot order (then any remaining slots) fixes
//! the column order; a row of an unloaded type contributes its slots in slot
//! order.
//!
//! # Views as the default projection of a type
//!
//! A view (`view <type> { show: <name> }`; Extension 4) binds a type to its
//! default projection. [`project`] resolves the view of every type before a
//! target projection runs:
//!
//! * the `show:` name is resolved against the document's templates first,
//!   then against the projection targets of [`TARGETS`]; a name that resolves
//!   to neither is the diagnostic `SG-Unresolved-011`;
//! * an output directive for the target being produced
//!   (`document { output { <target> { projection: { <type>: <name> } } } }`)
//!   overrides the view for the types it names;
//! * a view naming a target projects a node of its type through that target:
//!   the node stands as the text of that target's projection (a node whose
//!   view names the target being produced stays in the target's own shape);
//! * a view naming a template applies the template to a node of its type
//!   where the template is a transformation of the node — its result type is
//!   the node's type and its first parameter accepts the node — and leaves
//!   the node in the target's own shape otherwise.
//!
//! Views are applied by [`project`]; the `to_*` serializers write the graph
//! as given.
//!
//! # Determinism, escaping and lossiness
//!
//! Every projection is a pure function of the graph, the target and the
//! vocabulary: the same graph and target produce byte-identical output. Each
//! projection escapes its own syntax (JSON and YAML string escaping through
//! their serializers, XML text and attribute escaping, CSV quoting per RFC
//! 4180) and never relies on the document to escape for it.
//!
//! `json`, `yaml` and `xml` carry the whole graph; `html`, `pdf` and `svg`
//! carry the graph as the structure of a presentation document (see
//! [`to_html`], [`to_pdf`] and [`to_svg`]); `jsonld` carries
//! the graph as a typed semantic resource and is lossy only in that it does
//! not repeat the `@context` on nested nodes. `csv` and `text` are lossy
//! flattenings: a compound slot value (a localized value, list, map or node)
//! is rendered as its compact JSON form in a cell, and the nesting of the
//! graph is flattened to rows or indented lines. [`loss_report`] names every
//! difference of the lossy targets, and [`matrix`] generates the projection
//! matrix from the projection declarations of the loaded models (R4).

use std::collections::{BTreeMap, BTreeSet};

use crate::core::{Diagnostic, Document, Node, Value};
use crate::eval::expr::Context;
use crate::eval::templates::{call_template, Parameter, Template, Templates};
use crate::lml::{
    ClassSchema, FieldMapping, ModuleSchema, NamespaceSchema, ProjectionDecl, Vocabulary,
};
use serde_json::{Map as JsonMap, Value as Json};

pub use crate::canonical::canonical;

/// The target names this slice of the projector serves.
pub const TARGETS: &[&str] = &[
    "json", "yaml", "xml", "csv", "text", "jsonld", "html", "pdf", "svg",
];

/// The base IRI a model's namespace takes in the JSON-LD `@context` when the
/// model declares no namespace of its own.
const DEFAULT_NAMESPACE_BASE: &str = "https://www.selagraph.org/ns/";

/// Project a document to a target, as the bytes of the output.
///
/// The targets of [`TARGETS`] produce the shapes documented on [`to_json`],
/// [`to_yaml`], [`to_xml`], [`to_csv`], [`to_text`], [`to_jsonld`], [`to_html`],
/// [`to_pdf`] and [`to_svg`]. An unknown target returns `SG-Unresolved-006`
/// naming the target and the projected node (Extension 3, *Unknown targets*;
/// R3).
///
/// The projection is deterministic: the same graph and target produce the
/// same bytes. Where a target flattens the graph beyond recovery (`csv` and
/// `text`, see the module documentation) the projection is lossy in the
/// documented way; [`loss_report`] names the loss.
pub fn project(document: &Document, target: &str) -> Result<Vec<u8>, Vec<Diagnostic>> {
    if !TARGETS.contains(&target) {
        return Err(unknown_target(document, target));
    }
    let projected = apply_views(document, target)?;
    let output = match target {
        "json" => to_json(&projected).into_bytes(),
        "yaml" => to_yaml(&projected).into_bytes(),
        "xml" => to_xml(&projected).into_bytes(),
        "csv" => to_csv(&projected).into_bytes(),
        "text" => to_text(&projected).into_bytes(),
        "jsonld" => to_jsonld(&projected).into_bytes(),
        "html" => to_html(&projected).into_bytes(),
        "pdf" => to_pdf(&projected),
        "svg" => to_svg(&projected).into_bytes(),
        _ => unreachable!("the target was checked against TARGETS"),
    };
    Ok(output)
}

/// A projection named by a view or an output directive: a template the
/// document declares, or a projection target this engine serves.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ResolvedProjection {
    /// The named template of the document.
    Template(String),
    /// The named projection target.
    Target(String),
}

/// Resolve the views of a document for one target: every view resolves its
/// `show:` against the document's templates first, then against the
/// projection targets, with the target's output directive overrides applied.
/// A name that resolves to neither is `SG-Unresolved-011`.
fn resolve_views(
    document: &Document,
    target: &str,
) -> Result<BTreeMap<String, ResolvedProjection>, Vec<Diagnostic>> {
    let templates = Templates::from_document(document);
    let mut overrides = output_projection_overrides(document, target);
    let mut resolved = BTreeMap::new();
    let mut diagnostics = Vec::new();
    for (type_value, view) in &templates.views {
        let show = overrides
            .remove(type_value)
            .unwrap_or_else(|| view.show.clone());
        match resolve_projection_name(&show, &templates) {
            Some(projection) => {
                resolved.insert(type_value.clone(), projection);
            }
            None => diagnostics.push(Diagnostic {
                code: "SG-Unresolved-011".to_string(),
                path: String::new(),
                slot: None,
                value: Some(show.clone()),
                message: format!(
                    "the view of `{type_value}` names `{show}`, which resolves to no template and no projection target"
                ),
            }),
        }
    }
    for (type_value, show) in overrides {
        match resolve_projection_name(&show, &templates) {
            Some(projection) => {
                resolved.insert(type_value, projection);
            }
            None => diagnostics.push(Diagnostic {
                code: "SG-Unresolved-011".to_string(),
                path: String::new(),
                slot: None,
                value: Some(show.clone()),
                message: format!(
                    "the output directive names `{show}` for `{type_value}`, which resolves to no template and no projection target"
                ),
            }),
        }
    }
    if diagnostics.is_empty() {
        Ok(resolved)
    } else {
        Err(diagnostics)
    }
}

/// Resolve a `show:` name: a template of the document first, then a
/// projection target of [`TARGETS`].
fn resolve_projection_name(show: &str, templates: &Templates) -> Option<ResolvedProjection> {
    let show = show.trim();
    if show.is_empty() {
        return None;
    }
    if templates.template(show).is_some() {
        return Some(ResolvedProjection::Template(show.to_string()));
    }
    if TARGETS.contains(&show) {
        return Some(ResolvedProjection::Target(show.to_string()));
    }
    None
}

/// The output directive's projection overrides for one target: the entries
/// of `document { output { <target> { projection: { <type>: <name> } } } }`.
fn output_projection_overrides(document: &Document, target: &str) -> BTreeMap<String, String> {
    let mut overrides = BTreeMap::new();
    let Some(Value::Node(output)) = document.root.slots.get("output") else {
        return overrides;
    };
    let target_node = match output.slots.get(target) {
        Some(Value::Node(node)) => Some(node.as_ref()),
        _ => output.content.iter().find_map(|value| match value {
            Value::Node(node) if node.type_value == target => Some(node.as_ref()),
            _ => None,
        }),
    };
    let Some(target_node) = target_node else {
        return overrides;
    };
    let Some(Value::Map(projection)) = target_node.slots.get("projection") else {
        return overrides;
    };
    for (type_value, name) in projection {
        if let Value::Text(name) = name {
            overrides.insert(type_value.clone(), name.clone());
        }
    }
    overrides
}

/// Apply the resolved views to the graph: every node of a viewed type is
/// projected by the view's default projection before the target serializes
/// the graph.
fn apply_views(document: &Document, target: &str) -> Result<Document, Vec<Diagnostic>> {
    let resolved = resolve_views(document, target)?;
    if resolved.is_empty() {
        return Ok(document.clone());
    }
    let context = Context::new(document);
    let mut rewritten = document.clone();
    let root = rewritten.root.clone();
    let mut errors = Vec::new();
    let root = apply_views_to_value(
        Value::Node(Box::new(root)),
        document,
        target,
        &resolved,
        &context,
        &mut errors,
    );
    if !errors.is_empty() {
        return Err(errors);
    }
    rewritten.root = match root {
        Value::Node(node) => *node,
        _ => return Ok(document.clone()),
    };
    Ok(rewritten)
}

fn apply_views_to_value(
    value: Value,
    document: &Document,
    target: &str,
    resolved: &BTreeMap<String, ResolvedProjection>,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
) -> Value {
    match value {
        Value::Node(mut node) => {
            let slots = std::mem::take(&mut node.slots);
            for (key, value) in slots {
                node.slots.insert(
                    key,
                    apply_views_to_value(value, document, target, resolved, context, errors),
                );
            }
            let content = std::mem::take(&mut node.content);
            node.content = content
                .into_iter()
                .map(|value| {
                    apply_views_to_value(value, document, target, resolved, context, errors)
                })
                .collect();
            let value = Value::Node(node);
            let node = match &value {
                Value::Node(node) => node,
                _ => unreachable!("the value is a node"),
            };
            let Some(projection) =
                view_projection_for(&node.type_value, resolved, &document.vocabulary)
            else {
                return value;
            };
            match projection {
                ResolvedProjection::Target(name) => {
                    if name == target {
                        return value;
                    }
                    Value::Text(render_node_with_target(document, node, name))
                }
                ResolvedProjection::Template(name) => {
                    let Some(template) = context.templates.template(name) else {
                        return value;
                    };
                    if !template_applies(template, node, document) {
                        return value;
                    }
                    let node_value = value.clone();
                    match call_template(template, &[], &[node_value], context, None) {
                        Ok(result) => result,
                        Err(diagnostic) => {
                            errors.push(diagnostic);
                            value
                        }
                    }
                }
            }
        }
        Value::List(items) => Value::List(
            items
                .into_iter()
                .map(|value| {
                    apply_views_to_value(value, document, target, resolved, context, errors)
                })
                .collect(),
        ),
        Value::Map(map) => Value::Map(
            map.into_iter()
                .map(|(key, value)| {
                    (
                        key,
                        apply_views_to_value(value, document, target, resolved, context, errors),
                    )
                })
                .collect(),
        ),
        other => other,
    }
}

/// The resolved view of a type: the view of the type itself, else the view
/// of its nearest superclass.
fn view_projection_for<'a>(
    type_value: &str,
    resolved: &'a BTreeMap<String, ResolvedProjection>,
    vocabulary: &Vocabulary,
) -> Option<&'a ResolvedProjection> {
    if let Some(projection) = resolved.get(type_value) {
        return Some(projection);
    }
    vocabulary
        .superclasses(type_value)
        .iter()
        .find_map(|ancestor| resolved.get(ancestor))
}

/// Whether a view's template is a transformation of a node of the viewed
/// type: the template's result type is the node's type, its first parameter
/// accepts the node (by type value or the superclass chain), and every
/// further parameter has a default.
fn template_applies(template: &Template, node: &Node, document: &Document) -> bool {
    if template.result_type != node.type_value {
        return false;
    }
    let vocabulary = &document.vocabulary;
    let positional: Vec<&Parameter> = template
        .parameters
        .iter()
        .filter(|parameter| !parameter.is_content())
        .collect();
    let Some(first) = positional.first() else {
        return false;
    };
    let accepts = match first.type_name.as_deref() {
        None => true,
        Some(name) if matches!(name.trim(), "content" | "any" | "value") => true,
        Some(name) => {
            let name = name.trim();
            node.type_value == name
                || node.type_value.starts_with(&format!("{name}."))
                || vocabulary.is_subtype(&node.type_value, name)
                || node.type_value.split_once('.').is_some_and(|(module, _)| {
                    vocabulary
                        .resolve_type_name(module, name)
                        .is_some_and(|expected| vocabulary.is_subtype(&node.type_value, &expected))
                })
        }
    };
    accepts
        && positional
            .iter()
            .skip(1)
            .all(|parameter| parameter.default.is_some())
}

/// Render one node through a projection target.
fn render_node_with_target(document: &Document, node: &Node, target: &str) -> String {
    let single = Document {
        root: node.clone(),
        vocabulary: document.vocabulary.clone(),
    };
    match target {
        "json" => to_json(&single),
        "yaml" => to_yaml(&single),
        "xml" => to_xml(&single),
        "csv" => to_csv(&single),
        "text" => to_text(&single),
        "jsonld" => to_jsonld(&single),
        "html" => to_html(&single),
        "svg" => to_svg(&single),
        "pdf" => String::from_utf8_lossy(&to_pdf(&single)).into_owned(),
        _ => String::new(),
    }
}

/// The diagnostic of a target no projection serves: `SG-Unresolved-006`.
fn unknown_target(document: &Document, target: &str) -> Vec<Diagnostic> {
    vec![unknown_target_diagnostic(document, target)]
}

/// The `SG-Unresolved-006` diagnostic for an unserved target, shared with the
/// evaluator's `project` function.
pub(crate) fn unknown_target_diagnostic(document: &Document, target: &str) -> Diagnostic {
    Diagnostic {
        code: "SG-Unresolved-006".to_string(),
        path: String::new(),
        slot: None,
        value: Some(target.to_string()),
        message: format!(
            "the target `{target}` resolves to no projection of `{}`",
            document.root.type_value
        ),
    }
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

// --- HTML -------------------------------------------------------------------

/// Project a document's graph to HTML (Extension 3, *Accessible
/// projections*; *A worked example*).
///
/// The output is a complete HTML document: `<!DOCTYPE html>`, a `<html>`
/// element carrying the document's locale as `lang` where it declares one, a
/// `<head>` with the UTF-8 charset and the document title (the root title, or
/// the title of the first section that has one), and a `<body>` holding the
/// rendered graph. The structure of the graph is the structure of the HTML:
///
/// * the root `document` node is an `<article data-type="document">`;
/// * a section node (a node carrying a `depth` slot) is a `<section>` with
///   its `title` slot as a heading `h1`–`h6` (the heading level is the
///   section depth less one) and its content inside;
/// * a `table` node, or a node whose `format` slot is `table`, is a
///   `<table>` with the `title` slot as its `<caption>` and its content rows
///   (text rows of `|`-separated cells) as `<tr>` rows: the first
///   `header-rows` rows (one by default) are `<th scope="col">` within
///   `<thead>`, the rest `<td>` within `<tbody>`;
/// * a `list` node is a `<ul>`, or an `<ol>` where its `ordered` slot is
///   true, with one `<li>` per content item;
/// * `code`, `verbatim`, `pseudocode`, `diagram` and `output` nodes are
///   `<pre><code>` blocks, their slots as `data-*` attributes;
/// * `note`, `warning`, `tip`, `important`, `caution` and `example` nodes are
///   `<aside class="admonition …">` elements;
/// * a `figure` node is a `<figure>` with an `<img src="…" alt="…">` and a
///   `<figcaption>` from its `title` slot;
/// * a `raw` node whose `target` slot is `html` is passed through verbatim; a
///   raw node of any other target is not rendered (Extension 3, *Raw blocks*);
/// * any other node is a `<div>` carrying its type value and its slots in a
///   `<dl class="slots">` definition list;
/// * a text content value is a `<p>`, a list a `<ul>`, a map a `<dl>`, and a
///   localized value one `<span lang="…">` per locale.
///
/// Every text and attribute value is escaped (`&`, `<`, `>`, `"`), so the
/// projection does not depend on the document to escape for it. The output is
/// deterministic.
pub fn to_html(document: &Document) -> String {
    let mut out = String::from("<!DOCTYPE html>\n");
    out.push_str("<html");
    if let Some(locale) = &document.root.locale {
        out.push_str(&format!(" lang=\"{}\"", html_escape(locale)));
    }
    out.push_str(">\n<head>\n<meta charset=\"utf-8\">\n<title>");
    out.push_str(&html_escape(&document_title(&document.root)));
    out.push_str("</title>\n</head>\n<body>\n");
    write_html_node(&mut out, &document.root, 0);
    out.push_str("</body>\n</html>\n");
    out
}

fn document_title(root: &Node) -> String {
    if let Some(Value::Text(title)) = root.slots.get("title") {
        if !title.trim().is_empty() {
            return title.trim().to_string();
        }
    }
    fn first_title(node: &Node) -> Option<String> {
        for value in &node.content {
            if let Value::Node(child) = value {
                if let Some(Value::Text(title)) = child.slots.get("title") {
                    if !title.trim().is_empty() {
                        return Some(title.trim().to_string());
                    }
                }
                if let Some(found) = first_title(child) {
                    return Some(found);
                }
            }
        }
        None
    }
    first_title(root).unwrap_or_else(|| "Selagraph document".to_string())
}

fn html_escape(text: &str) -> String {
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

/// The last segment of a type value: the class name (`iso-standard.section.
/// scope` → `scope`), the name a projection reads a node kind from.
fn type_segment(type_value: &str) -> &str {
    type_value.rsplit('.').next().unwrap_or(type_value)
}

fn html_attrs(node: &Node) -> String {
    let mut attrs = format!(" data-type=\"{}\"", html_escape(&node.type_value));
    if let Some(id) = &node.id {
        attrs.push_str(&format!(" id=\"{}\"", html_escape(id)));
    }
    if let Some(locale) = &node.locale {
        attrs.push_str(&format!(" lang=\"{}\"", html_escape(locale)));
    }
    attrs
}

fn write_html_node(out: &mut String, node: &Node, indent: usize) {
    let kind = type_segment(&node.type_value);
    if kind == "raw" {
        write_html_raw(out, node);
    } else if node.slots.contains_key("depth") {
        write_html_section(out, node, indent);
    } else if kind == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
    {
        write_html_table(out, node, indent);
    } else if kind == "list" {
        write_html_list(out, node, indent);
    } else if is_code_kind(kind) {
        write_html_code(out, node, indent);
    } else if is_admonition_kind(kind) {
        write_html_admonition(out, node, indent);
    } else if kind == "figure" {
        write_html_figure(out, node, indent);
    } else {
        let tag = if kind == "document" { "article" } else { "div" };
        write_html_generic(out, node, indent, tag);
    }
}

/// A `raw` node: its content is passed through verbatim when its `target` is
/// `html`, and not rendered otherwise.
fn write_html_raw(out: &mut String, node: &Node) {
    let target = match node.slots.get("target") {
        Some(Value::Text(target)) => target.trim(),
        _ => "",
    };
    if target != "html" {
        return;
    }
    let text = node
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    out.push_str(&text);
    if !text.ends_with('\n') {
        out.push('\n');
    }
}

fn section_heading_level(node: &Node) -> usize {
    match node.slots.get("depth") {
        Some(Value::Number(depth)) => ((*depth as i64) - 1).clamp(1, 6) as usize,
        _ => 1,
    }
}

fn write_html_section(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    out.push_str(&format!("{pad}<section{}>\n", html_attrs(node)));
    if let Some(Value::Text(title)) = node.slots.get("title") {
        if !title.is_empty() {
            let level = section_heading_level(node);
            out.push_str(&format!(
                "{pad}  <h{level}>{}</h{level}>\n",
                html_escape(title)
            ));
        }
    }
    write_html_slots(out, node, &["title", "depth"], indent + 1);
    write_html_content(out, &node.content, indent + 1);
    out.push_str(&format!("{pad}</section>\n"));
}

fn write_html_table(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    let inner = "  ".repeat(indent + 1);
    let cell = "  ".repeat(indent + 3);
    out.push_str(&format!("{pad}<table{}>\n", html_attrs(node)));
    if let Some(Value::Text(title)) = node.slots.get("title") {
        if !title.is_empty() {
            out.push_str(&format!(
                "{inner}<caption>{}</caption>\n",
                html_escape(title)
            ));
        }
    }
    let header_rows = match node.slots.get("header-rows") {
        Some(Value::Number(number)) => number.max(0.0) as usize,
        _ => 1,
    };
    let rows: Vec<Vec<String>> = node
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(table_cells(text)),
            _ => None,
        })
        .filter(|cells| !cells.is_empty())
        .collect();
    let header_count = header_rows.min(rows.len());
    if header_count > 0 {
        out.push_str(&format!("{inner}<thead>\n"));
        for row in &rows[..header_count] {
            out.push_str(&format!("{inner}  <tr>\n"));
            for text in row {
                out.push_str(&format!(
                    "{cell}<th scope=\"col\">{}</th>\n",
                    html_escape(text)
                ));
            }
            out.push_str(&format!("{inner}  </tr>\n"));
        }
        out.push_str(&format!("{inner}</thead>\n"));
    }
    if rows.len() > header_count {
        out.push_str(&format!("{inner}<tbody>\n"));
        for row in &rows[header_count..] {
            out.push_str(&format!("{inner}  <tr>\n"));
            for text in row {
                out.push_str(&format!("{cell}<td>{}</td>\n", html_escape(text)));
            }
            out.push_str(&format!("{inner}  </tr>\n"));
        }
        out.push_str(&format!("{inner}</tbody>\n"));
    }
    out.push_str(&format!("{pad}</table>\n"));
    write_html_slots(out, node, &["title", "header-rows", "format"], indent);
}

/// The cells of a table row text: `|`-separated, trimmed, with the trailing
/// separator dropped (`Sample | Moisture |` → `["Sample", "Moisture"]`).
fn table_cells(text: &str) -> Vec<String> {
    let mut cells: Vec<String> = text
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect();
    while cells.last().is_some_and(|cell| cell.is_empty()) {
        cells.pop();
    }
    cells
}

fn write_html_list(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    let ordered = matches!(node.slots.get("ordered"), Some(Value::Boolean(true)));
    let tag = if ordered { "ol" } else { "ul" };
    out.push_str(&format!("{pad}<{tag}{}>\n", html_attrs(node)));
    for value in &node.content {
        match value {
            Value::Node(child) => {
                out.push_str(&format!("{pad}  <li>\n"));
                write_html_node(out, child, indent + 2);
                out.push_str(&format!("{pad}  </li>\n"));
            }
            other => {
                out.push_str(&format!("{pad}  <li>{}</li>\n", html_value(other)));
            }
        }
    }
    out.push_str(&format!("{pad}</{tag}>\n"));
    write_html_slots(out, node, &["ordered"], indent);
}

fn is_code_kind(kind: &str) -> bool {
    matches!(
        kind,
        "code" | "verbatim" | "pseudocode" | "diagram" | "output"
    )
}

fn write_html_code(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    let mut attrs = html_attrs(node);
    for (key, value) in &node.slots {
        attrs.push_str(&format!(
            " data-{key}=\"{}\"",
            html_escape(&value_inline(value))
        ));
    }
    let text = node
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    out.push_str(&format!(
        "{pad}<pre{attrs}><code>{}</code></pre>\n",
        html_escape(&text)
    ));
}

fn is_admonition_kind(kind: &str) -> bool {
    matches!(
        kind,
        "note" | "warning" | "tip" | "important" | "caution" | "example"
    )
}

fn write_html_admonition(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    let kind = type_segment(&node.type_value);
    out.push_str(&format!(
        "{pad}<aside class=\"admonition {kind}\"{}>\n",
        html_attrs(node)
    ));
    if let Some(Value::Text(title)) = node.slots.get("title") {
        if !title.is_empty() {
            out.push_str(&format!(
                "{pad}  <p class=\"title\">{}</p>\n",
                html_escape(title)
            ));
        }
    }
    write_html_slots(out, node, &["title"], indent + 1);
    write_html_content(out, &node.content, indent + 1);
    out.push_str(&format!("{pad}</aside>\n"));
}

fn write_html_figure(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    let alt = match node.slots.get("alt") {
        Some(Value::Text(text)) => text.clone(),
        _ => String::new(),
    };
    let src = match node.slots.get("path") {
        Some(Value::Text(path)) => path.clone(),
        _ => node
            .content
            .iter()
            .find_map(|value| match value {
                Value::Text(text) => {
                    let text = text.trim();
                    let text = text.strip_prefix('!').map(str::trim).unwrap_or(text);
                    (!text.is_empty()).then(|| text.to_string())
                }
                _ => None,
            })
            .unwrap_or_default(),
    };
    out.push_str(&format!("{pad}<figure{}>\n", html_attrs(node)));
    out.push_str(&format!(
        "{pad}  <img src=\"{}\" alt=\"{}\">\n",
        html_escape(&src),
        html_escape(&alt)
    ));
    if let Some(Value::Text(title)) = node.slots.get("title") {
        if !title.is_empty() {
            out.push_str(&format!(
                "{pad}  <figcaption>{}</figcaption>\n",
                html_escape(title)
            ));
        }
    }
    write_html_slots(out, node, &["alt", "path", "title"], indent + 1);
    for value in &node.content {
        if let Value::Node(child) = value {
            write_html_node(out, child, indent + 1);
        }
    }
    out.push_str(&format!("{pad}</figure>\n"));
}

fn write_html_generic(out: &mut String, node: &Node, indent: usize, tag: &str) {
    let pad = "  ".repeat(indent);
    out.push_str(&format!("{pad}<{tag}{}>\n", html_attrs(node)));
    write_html_slots(out, node, &[], indent + 1);
    write_html_content(out, &node.content, indent + 1);
    out.push_str(&format!("{pad}</{tag}>\n"));
}

/// The slots of a node the surrounding element did not consume, as a
/// definition list.
fn write_html_slots(out: &mut String, node: &Node, consumed: &[&str], indent: usize) {
    let remaining: Vec<(&String, &Value)> = node
        .slots
        .iter()
        .filter(|(key, _)| !consumed.contains(&key.as_str()))
        .collect();
    if remaining.is_empty() {
        return;
    }
    let pad = "  ".repeat(indent);
    out.push_str(&format!("{pad}<dl class=\"slots\">\n"));
    for (key, value) in remaining {
        out.push_str(&format!("{pad}  <dt>{}</dt>\n", html_escape(key)));
        out.push_str(&format!("{pad}  <dd>{}</dd>\n", html_value(value)));
    }
    out.push_str(&format!("{pad}</dl>\n"));
}

fn write_html_content(out: &mut String, content: &[Value], indent: usize) {
    let pad = "  ".repeat(indent);
    for value in content {
        match value {
            Value::Node(node) => write_html_node(out, node, indent),
            Value::Text(text) => {
                out.push_str(&format!("{pad}<p>{}</p>\n", html_escape(text)));
            }
            Value::List(items) => {
                out.push_str(&format!("{pad}<ul>\n"));
                for item in items {
                    out.push_str(&format!("{pad}  <li>{}</li>\n", html_value(item)));
                }
                out.push_str(&format!("{pad}</ul>\n"));
            }
            Value::Map(map) => {
                out.push_str(&format!("{pad}<dl>\n"));
                for (key, value) in map {
                    out.push_str(&format!("{pad}  <dt>{}</dt>\n", html_escape(key)));
                    out.push_str(&format!("{pad}  <dd>{}</dd>\n", html_value(value)));
                }
                out.push_str(&format!("{pad}</dl>\n"));
            }
            Value::Nil => {}
            other => out.push_str(&format!("{pad}<p>{}</p>\n", html_value(other))),
        }
    }
}

/// A slot or content value as HTML text: escaped scalars, a list as `<ul>`, a
/// map as `<dl>`, a localized value as one `<span lang="…">` per locale, a
/// reference as a link to its anchor and a nested node as its own element.
fn html_value(value: &Value) -> String {
    match value {
        Value::Text(text) => html_escape(text),
        Value::Number(number) => html_escape(&number_text(*number)),
        Value::Quantity(quantity) => html_escape(&quantity.render()),
        Value::Boolean(boolean) => boolean.to_string(),
        Value::Nil => String::new(),
        Value::Localized(map) => map
            .iter()
            .map(|(locale, text)| {
                format!(
                    "<span lang=\"{}\">{}</span>",
                    html_escape(locale),
                    html_escape(text)
                )
            })
            .collect::<Vec<_>>()
            .join(" "),
        Value::List(items) => format!(
            "<ul>{}</ul>",
            items
                .iter()
                .map(|item| format!("<li>{}</li>", html_value(item)))
                .collect::<String>()
        ),
        Value::Map(map) => format!(
            "<dl>{}</dl>",
            map.iter()
                .map(|(key, value)| format!(
                    "<dt>{}</dt><dd>{}</dd>",
                    html_escape(key),
                    html_value(value)
                ))
                .collect::<String>()
        ),
        Value::Reference(id) => {
            let id = html_escape(id);
            format!("<a href=\"#{id}\">#{id}</a>")
        }
        Value::Expression(text) => format!("<code>= {}</code>", html_escape(text)),
        Value::Node(node) => {
            let mut buffer = String::new();
            write_html_node(&mut buffer, node, 0);
            buffer.trim().to_string()
        }
    }
}

// --- PDF and SVG -------------------------------------------------------------

/// A semantic block of the graph the page targets lay out: a heading, a
/// paragraph, a table row or a code block.
enum FlowBlock {
    /// A section heading with its level (`depth - 1`).
    Heading { level: usize, text: String },
    /// A wrapped paragraph of text.
    Paragraph(String),
    /// The cells of a table row, joined for display.
    TableRow(Vec<String>),
    /// A code-like block, its lines separated by newlines.
    Code(String),
}

/// Extract the blocks of a node's graph in document order: headings,
/// paragraphs, table rows and code blocks; raw blocks are skipped.
fn flow_blocks(node: &Node, blocks: &mut Vec<FlowBlock>) {
    let kind = type_segment(&node.type_value);
    if kind == "raw" {
        return;
    }
    if node.slots.contains_key("depth") {
        if let Some(Value::Text(title)) = node.slots.get("title") {
            if !title.trim().is_empty() {
                blocks.push(FlowBlock::Heading {
                    level: section_heading_level(node),
                    text: title.trim().to_string(),
                });
            }
        }
        flow_value_blocks(&node.content, blocks);
        return;
    }
    if kind == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
    {
        if let Some(Value::Text(title)) = node.slots.get("title") {
            if !title.trim().is_empty() {
                blocks.push(FlowBlock::Paragraph(title.trim().to_string()));
            }
        }
        for value in &node.content {
            match value {
                Value::Text(text) => {
                    let cells = table_cells(text);
                    if !cells.is_empty() {
                        blocks.push(FlowBlock::TableRow(cells));
                    }
                }
                Value::Node(child) => flow_blocks(child, blocks),
                other => {
                    let text = value_inline(other);
                    if !text.trim().is_empty() {
                        blocks.push(FlowBlock::Paragraph(text));
                    }
                }
            }
        }
        return;
    }
    if is_code_kind(kind) {
        let text = node
            .content
            .iter()
            .filter_map(|value| match value {
                Value::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !text.is_empty() {
            blocks.push(FlowBlock::Code(text));
        }
        return;
    }
    if kind == "list" {
        for value in &node.content {
            match value {
                Value::Node(child) => flow_blocks(child, blocks),
                Value::Text(text) => {
                    if !text.trim().is_empty() {
                        blocks.push(FlowBlock::Paragraph(format!("- {}", text.trim())));
                    }
                }
                other => {
                    let text = value_inline(other);
                    if !text.trim().is_empty() {
                        blocks.push(FlowBlock::Paragraph(text));
                    }
                }
            }
        }
        return;
    }
    if is_admonition_kind(kind) {
        if let Some(Value::Text(title)) = node.slots.get("title") {
            if !title.trim().is_empty() {
                blocks.push(FlowBlock::Paragraph(title.trim().to_string()));
            }
        }
        flow_value_blocks(&node.content, blocks);
        return;
    }
    flow_value_blocks(&node.content, blocks);
}

fn flow_value_blocks(content: &[Value], blocks: &mut Vec<FlowBlock>) {
    for value in content {
        match value {
            Value::Node(child) => flow_blocks(child, blocks),
            Value::Text(text) => {
                if !text.trim().is_empty() {
                    blocks.push(FlowBlock::Paragraph(text.clone()));
                }
            }
            Value::List(items) => {
                if items.iter().all(|item| matches!(item, Value::Node(_))) {
                    flow_value_blocks(items, blocks);
                } else {
                    let text = value_inline(value);
                    if !text.trim().is_empty() {
                        blocks.push(FlowBlock::Paragraph(text));
                    }
                }
            }
            Value::Nil => {}
            other => {
                let text = value_inline(other);
                if !text.trim().is_empty() {
                    blocks.push(FlowBlock::Paragraph(text));
                }
            }
        }
    }
}

/// Wrap text to `max_chars` characters per line: existing newlines split
/// lines, words break at spaces and a word longer than a line is split at a
/// character boundary.
fn wrap_flow_text(text: &str, max_chars: usize) -> Vec<String> {
    let max_chars = max_chars.max(1);
    let mut lines = Vec::new();
    for source_line in text.split('\n') {
        let source_line = source_line.trim_end_matches('\r');
        if source_line.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_chars = 0usize;
        let mut saw_word = false;
        for word in source_line.split_whitespace() {
            saw_word = true;
            let word_chars = word.chars().count();
            if current_chars == 0 {
                if word_chars <= max_chars {
                    current.push_str(word);
                    current_chars = word_chars;
                    continue;
                }
            } else if current_chars + 1 + word_chars <= max_chars {
                current.push(' ');
                current.push_str(word);
                current_chars += 1 + word_chars;
                continue;
            } else {
                lines.push(std::mem::take(&mut current));
                if word_chars <= max_chars {
                    current.push_str(word);
                    current_chars = word_chars;
                    continue;
                }
            }
            let mut chunk = String::new();
            let mut chunk_chars = 0usize;
            for character in word.chars() {
                chunk.push(character);
                chunk_chars += 1;
                if chunk_chars == max_chars {
                    lines.push(std::mem::take(&mut chunk));
                    chunk_chars = 0;
                }
            }
            current = chunk;
            current_chars = chunk_chars;
        }
        if current_chars > 0 {
            lines.push(current);
        } else if !saw_word {
            lines.push(String::new());
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

// --- PDF --------------------------------------------------------------------

const PDF_PAGE_WIDTH: f64 = 595.0;
const PDF_PAGE_HEIGHT: f64 = 842.0;
const PDF_MARGIN: f64 = 50.0;
const PDF_CONTENT_WIDTH: f64 = PDF_PAGE_WIDTH - 2.0 * PDF_MARGIN;
const PDF_BODY_SIZE: f64 = 11.0;
const PDF_LINE_FACTOR: f64 = 1.35;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PdfFont {
    Regular,
    Bold,
    Mono,
}

impl PdfFont {
    fn resource(self) -> &'static str {
        match self {
            PdfFont::Regular => "F1",
            PdfFont::Bold => "F2",
            PdfFont::Mono => "F3",
        }
    }

    fn base_font(self) -> &'static str {
        match self {
            PdfFont::Regular => "Helvetica",
            PdfFont::Bold => "Helvetica-Bold",
            PdfFont::Mono => "Courier",
        }
    }

    fn char_width(self) -> f64 {
        match self {
            PdfFont::Mono => 0.6,
            PdfFont::Regular | PdfFont::Bold => 0.5,
        }
    }
}

struct PdfLine {
    font: PdfFont,
    size: f64,
    text: String,
    space_before: f64,
}

struct PdfDraw {
    font: PdfFont,
    size: f64,
    y: f64,
    text: String,
}

fn pdf_heading_size(level: usize) -> f64 {
    match level {
        1 => 20.0,
        2 => 17.0,
        3 => 15.0,
        4 => 13.0,
        5 => 12.0,
        _ => 11.5,
    }
}

fn pdf_max_chars(size: f64, factor: f64) -> usize {
    ((PDF_CONTENT_WIDTH / (size * factor)).floor() as usize).max(1)
}

fn pdf_lines(blocks: &[FlowBlock]) -> Vec<PdfLine> {
    let mut lines = Vec::new();
    for block in blocks {
        match block {
            FlowBlock::Heading { level, text } => {
                let size = pdf_heading_size(*level);
                let max = pdf_max_chars(size, PdfFont::Bold.char_width());
                let space_before = if lines.is_empty() { 0.0 } else { size * 0.5 };
                for (index, line_text) in wrap_flow_text(text, max).into_iter().enumerate() {
                    lines.push(PdfLine {
                        font: PdfFont::Bold,
                        size,
                        text: line_text,
                        space_before: if index == 0 { space_before } else { 0.0 },
                    });
                }
            }
            FlowBlock::Paragraph(text) => {
                let max = pdf_max_chars(PDF_BODY_SIZE, PdfFont::Regular.char_width());
                let space_before = if lines.is_empty() { 0.0 } else { 4.0 };
                for (index, line_text) in wrap_flow_text(text, max).into_iter().enumerate() {
                    lines.push(PdfLine {
                        font: PdfFont::Regular,
                        size: PDF_BODY_SIZE,
                        text: line_text,
                        space_before: if index == 0 { space_before } else { 0.0 },
                    });
                }
            }
            FlowBlock::TableRow(cells) => {
                let text = cells.join(" | ");
                let max = pdf_max_chars(PDF_BODY_SIZE, PdfFont::Regular.char_width());
                let space_before = if lines.is_empty() { 0.0 } else { 2.0 };
                for (index, line_text) in wrap_flow_text(&text, max).into_iter().enumerate() {
                    lines.push(PdfLine {
                        font: PdfFont::Regular,
                        size: PDF_BODY_SIZE,
                        text: line_text,
                        space_before: if index == 0 { space_before } else { 0.0 },
                    });
                }
            }
            FlowBlock::Code(text) => {
                let size = 9.0;
                let max = pdf_max_chars(size, PdfFont::Mono.char_width());
                let space_before = if lines.is_empty() { 0.0 } else { 4.0 };
                let mut first = true;
                for source_line in text.split('\n') {
                    let source_line = source_line.trim_end_matches('\r');
                    let wrapped = if source_line.is_empty() {
                        vec![String::new()]
                    } else {
                        wrap_flow_text(source_line, max)
                    };
                    for line_text in wrapped {
                        lines.push(PdfLine {
                            font: PdfFont::Mono,
                            size,
                            text: line_text,
                            space_before: if first { space_before } else { 0.0 },
                        });
                        first = false;
                    }
                }
            }
        }
    }
    lines
}

fn pdf_paginate(lines: &[PdfLine]) -> Vec<Vec<PdfDraw>> {
    let top = PDF_PAGE_HEIGHT - PDF_MARGIN;
    let bottom = PDF_MARGIN;
    let mut pages: Vec<Vec<PdfDraw>> = Vec::new();
    let mut current: Vec<PdfDraw> = Vec::new();
    let mut cursor = top;
    let mut fresh = true;
    for line in lines {
        let height = line.size * PDF_LINE_FACTOR;
        if !fresh {
            let gap = line.space_before;
            if cursor - gap - height < bottom {
                pages.push(std::mem::take(&mut current));
                cursor = top;
                fresh = true;
            }
        }
        let gap = if fresh { 0.0 } else { line.space_before };
        let baseline = cursor - gap - line.size;
        current.push(PdfDraw {
            font: line.font,
            size: line.size,
            y: baseline,
            text: line.text.clone(),
        });
        cursor = baseline - (height - line.size);
        fresh = false;
    }
    if !current.is_empty() || pages.is_empty() {
        pages.push(current);
    }
    pages
}

/// The content stream of one page: one text object per line.
fn pdf_content_stream(draws: &[PdfDraw]) -> String {
    let mut out = String::new();
    for draw in draws {
        out.push_str("BT\n");
        out.push_str(&format!(
            "/{} {} Tf\n",
            draw.font.resource(),
            pdf_number(draw.size)
        ));
        out.push_str(&format!(
            "1 0 0 1 {} {} Tm\n",
            pdf_number(PDF_MARGIN),
            pdf_number(draw.y)
        ));
        out.push_str(&format!("({}) Tj\n", pdf_text(&draw.text)));
        out.push_str("ET\n");
    }
    out
}

fn pdf_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value:.2}")
    }
}

/// Escape a text run for a PDF literal string: `\`, `(` and `)` are escaped,
/// printable ASCII is written as-is, code points 0x80–0xFF are octal escapes
/// for the standard fonts' WinAnsi/Latin-1 encoding, and any other character
/// is substituted with `?`.
fn pdf_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\t' | '\n' | '\r' => out.push(' '),
            ' '..='~' => out.push(character),
            '\u{80}'..='\u{FF}' => out.push_str(&format!("\\{:03o}", character as u32)),
            _ => out.push('?'),
        }
    }
    out
}

/// Project a document's graph to a deterministic PDF document.
///
/// The graph is laid out on A4 pages (595 × 842 pt) with the standard 14 PDF
/// fonts: Helvetica for body text, Helvetica-Bold for headings (sized by the
/// heading level, the section depth less one) and Courier for code. Paragraphs
/// wrap to the page width, table rows are their cells joined by ` | `, and
/// raw blocks are skipped. A line that would overflow the page starts a new
/// page. The output has no timestamps: the same graph produces byte-identical
/// bytes.
///
/// The file is `%PDF-1.4`: the catalog, the page tree, the three font objects,
/// one page and one content stream per page, a cross-reference table with the
/// exact byte offset of every object, the trailer and `%%EOF`.
pub fn to_pdf(document: &Document) -> Vec<u8> {
    let mut blocks = Vec::new();
    flow_blocks(&document.root, &mut blocks);
    let lines = pdf_lines(&blocks);
    let pages = pdf_paginate(&lines);
    let page_count = pages.len();
    let mut objects: Vec<Vec<u8>> = Vec::new();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids = (0..page_count)
        .map(|index| format!("{} 0 R", 6 + 2 * index))
        .collect::<Vec<_>>()
        .join(" ");
    objects.push(format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>").into_bytes());
    for font in [PdfFont::Regular, PdfFont::Bold, PdfFont::Mono] {
        objects.push(
            format!(
                "<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding >>",
                font.base_font()
            )
            .into_bytes(),
        );
    }
    for draws in &pages {
        let content_id = objects.len() + 2;
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> >> /Contents {content_id} 0 R >>",
                PDF_PAGE_WIDTH as i64, PDF_PAGE_HEIGHT as i64
            )
            .into_bytes(),
        );
        let stream = pdf_content_stream(draws);
        let bytes = stream.as_bytes();
        let mut body = Vec::new();
        body.extend_from_slice(format!("<< /Length {} >>\nstream\n", bytes.len()).as_bytes());
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\nendstream");
        objects.push(body);
    }
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n");
    let mut offsets = Vec::with_capacity(objects.len() + 1);
    offsets.push(0usize);
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref_offset = out.len();
    let size = objects.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n").as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF")
            .as_bytes(),
    );
    out
}

// --- SVG --------------------------------------------------------------------

struct SvgLine {
    text: String,
    kind: SvgKind,
}

enum SvgKind {
    Heading(usize),
    Body,
    Code,
}

fn svg_lines(blocks: &[FlowBlock]) -> Vec<SvgLine> {
    let mut lines = Vec::new();
    for block in blocks {
        match block {
            FlowBlock::Heading { level, text } => lines.push(SvgLine {
                text: text.clone(),
                kind: SvgKind::Heading(*level),
            }),
            FlowBlock::Paragraph(text) => {
                for line in wrap_flow_text(text, 96) {
                    lines.push(SvgLine {
                        text: line,
                        kind: SvgKind::Body,
                    });
                }
            }
            FlowBlock::TableRow(cells) => {
                let text = cells.join(" | ");
                for line in wrap_flow_text(&text, 96) {
                    lines.push(SvgLine {
                        text: line,
                        kind: SvgKind::Body,
                    });
                }
            }
            FlowBlock::Code(text) => {
                for source_line in text.split('\n') {
                    let source_line = source_line.trim_end_matches('\r');
                    let wrapped = if source_line.is_empty() {
                        vec![String::new()]
                    } else {
                        wrap_flow_text(source_line, 92)
                    };
                    for line in wrapped {
                        lines.push(SvgLine {
                            text: line,
                            kind: SvgKind::Code,
                        });
                    }
                }
            }
        }
    }
    lines
}

/// Project a document's graph to a deterministic standalone SVG document.
///
/// The graph's text is rendered in document order on a fixed layout: an 800
/// pixel wide canvas whose height is derived from the line count (22 pixels
/// per line). Headings are larger and bold (sized by their level), paragraphs
/// and table rows (` | `-joined cells) are body text, code lines are
/// monospace, and raw blocks are skipped. Every text run is XML-escaped (`&`,
/// `<`, `>`, `"`), so the same graph produces the same SVG bytes.
pub fn to_svg(document: &Document) -> String {
    const WIDTH: usize = 800;
    const LINE_HEIGHT: usize = 22;
    const MARGIN: usize = 24;
    let mut blocks = Vec::new();
    flow_blocks(&document.root, &mut blocks);
    let lines = svg_lines(&blocks);
    let height = (MARGIN * 2 + lines.len() * LINE_HEIGHT).max(48);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\">\n"
    );
    out.push_str(&format!(
        "<rect width=\"{WIDTH}\" height=\"{height}\" fill=\"#ffffff\"/>\n"
    ));
    for (index, line) in lines.iter().enumerate() {
        let (size, family, weight) = match line.kind {
            SvgKind::Heading(level) => {
                let size = match level {
                    1 => 24,
                    2 => 21,
                    3 => 19,
                    4 => 17,
                    5 => 16,
                    _ => 15,
                };
                (size, "Helvetica, Arial, sans-serif", Some("bold"))
            }
            SvgKind::Body => (14, "Helvetica, Arial, sans-serif", None),
            SvgKind::Code => (13, "Courier, monospace", None),
        };
        let y = MARGIN + 16 + index * LINE_HEIGHT;
        out.push_str(&format!(
            "<text x=\"{MARGIN}\" y=\"{y}\" font-family=\"{family}\" font-size=\"{size}\""
        ));
        if let Some(weight) = weight {
            out.push_str(&format!(" font-weight=\"{weight}\""));
        }
        out.push_str(&format!(
            " fill=\"#000000\">{}</text>\n",
            html_escape(&line.text)
        ));
    }
    out.push_str("</svg>\n");
    out
}

// --- loss report ------------------------------------------------------------

/// A difference a projection cannot carry: the path of the node (or node
/// slot) and what the output does not represent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loss {
    /// The path of the node or node slot the loss is at.
    pub path: String,
    /// What the projection cannot carry.
    pub reason: String,
}

/// The loss report of projecting `document` to `target` (Core II, *A loss
/// report*; Extension 3, *Determinism, escaping and lossiness*): one [`Loss`]
/// per difference the projection cannot carry.
///
/// `json`, `yaml`, `xml`, `html`, `pdf` and `svg` carry the whole graph and
/// report nothing.
/// `jsonld` reports the `@context` it writes once, on the root. `csv` reports
/// the content it has no column for and every compound slot value it writes
/// as compact JSON in one cell; `text` reports every compound slot value it
/// writes inline. An unknown target is the diagnostic `SG-Unresolved-006`, as
/// for [`project`].
pub fn loss_report(document: &Document, target: &str) -> Result<Vec<Loss>, Vec<Diagnostic>> {
    if !TARGETS.contains(&target) {
        return Err(unknown_target(document, target));
    }
    let mut losses = Vec::new();
    match target {
        "jsonld" => losses.push(Loss {
            path: "@context".to_string(),
            reason: "the @context is written once, on the root, and not repeated on nested nodes"
                .to_string(),
        }),
        "csv" => walk_nodes(&document.root, "document", &mut |node, path| {
            if !node.content.is_empty() {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: "content has no csv column".to_string(),
                });
            }
            compound_slot_losses(
                node,
                path,
                "the compound value is written as its compact JSON form in one cell",
                &mut losses,
            );
        }),
        "text" => walk_nodes(&document.root, "document", &mut |node, path| {
            compound_slot_losses(
                node,
                path,
                "the compound value is written inline as its compact JSON form",
                &mut losses,
            );
        }),
        _ => {}
    }
    Ok(losses)
}

fn compound_slot_losses(node: &Node, path: &str, reason: &str, losses: &mut Vec<Loss>) {
    for (slot, value) in &node.slots {
        if is_compound(value) {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: reason.to_string(),
            });
        }
    }
}

/// Whether a slot value is compound: a localized value, list, map or node the
/// flattening targets write inline as one cell.
fn is_compound(value: &Value) -> bool {
    matches!(
        value,
        Value::Localized(_) | Value::List(_) | Value::Map(_) | Value::Node(_)
    )
}

/// Visit every node of a graph with its path (`document`, `document.#id`,
/// `document.type-value`), in graph order.
fn walk_nodes<'a>(node: &'a Node, path: &str, visit: &mut impl FnMut(&'a Node, &str)) {
    visit(node, path);
    for (slot, value) in &node.slots {
        let slot_path = format!("{path}.{slot}");
        walk_value_nodes(value, &slot_path, visit);
    }
    for value in &node.content {
        walk_value_nodes(value, path, visit);
    }
}

fn walk_value_nodes<'a>(value: &'a Value, base: &str, visit: &mut impl FnMut(&'a Node, &str)) {
    match value {
        Value::Node(child) => {
            let path = crate::core::child_path(base, child);
            walk_nodes(child, &path, visit);
        }
        Value::List(items) => {
            for item in items {
                walk_value_nodes(item, base, &mut *visit);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                walk_value_nodes(item, base, &mut *visit);
            }
        }
        _ => {}
    }
}

// --- projection matrix ------------------------------------------------------

/// A row of the projection matrix (R4, *Projection matrix*): a type of a
/// loaded model, the model, a projection the model declares in a profile and
/// the target the projection serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixRow {
    /// The type value of the class: `<module>.<class-path>`.
    pub type_value: String,
    /// The module of the model that declares the type.
    pub model: String,
    /// The name of the projection.
    pub projection: String,
    /// The target the projection serves.
    pub target: String,
}

/// Generate the projection matrix of a document from the projection
/// declarations of its loaded models (R4, *The matrix and the vocabulary*):
/// one row per class of a model that declares projections in a profile, per
/// projection its profile declares. A model the document does not import
/// contributes no row; a document whose models declare no projection has an
/// empty matrix. Rows are in module, class and declaration order, so the
/// matrix is deterministic.
pub fn matrix(document: &Document) -> Vec<MatrixRow> {
    let mut rows = Vec::new();
    for module in document.vocabulary.modules.values() {
        let projections: Vec<&ProjectionDecl> = module
            .profiles
            .iter()
            .flat_map(|profile| profile.projections.iter())
            .collect();
        if projections.is_empty() {
            continue;
        }
        let mut class_types: Vec<&str> = module
            .classes
            .values()
            .map(|class| class.type_value.as_str())
            .collect();
        class_types.sort_unstable();
        for type_value in class_types {
            for projection in &projections {
                rows.push(MatrixRow {
                    type_value: type_value.to_string(),
                    model: module.name.clone(),
                    projection: projection.name.clone(),
                    target: projection.target.clone(),
                });
            }
        }
    }
    rows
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
        let err = project(&doc, "rxl").unwrap_err();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].code, "SG-Unresolved-006");
        assert_eq!(err[0].value.as_deref(), Some("rxl"));
        assert!(err[0].message.contains("rxl"));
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

    #[test]
    fn a_view_naming_a_target_is_the_default_projection_of_a_type() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nview iso-standard.section.scope {\n  show: text\n}\n\nBody.\n",
        )
        .expect("the document parses");
        let json = String::from_utf8(project(&document, "json").expect("json is served"))
            .expect("the projection is UTF-8");
        // The viewed node is projected through the `text` target: the text
        // form of the node is carried as a string, not as a typed JSON node.
        assert!(
            json.contains("node iso-standard.section.scope\\n  id: scope"),
            "the viewed node is projected through the text target: {json}"
        );
        assert!(
            !json.contains("\"depth\":2.0"),
            "the original node's slots are not in the output: {json}"
        );
    }

    #[test]
    fn a_view_naming_a_template_applies_the_template_to_the_node() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\ntemplate scope-summary(s: iso-standard.section.scope) -> iso-standard.section.scope {\n  title: \"Summary\"\n}\n\nview iso-standard.section.scope {\n  show: scope-summary\n}\n\nBody.\n",
        )
        .expect("the document parses");
        let json = String::from_utf8(project(&document, "json").expect("json is served"))
            .expect("the projection is UTF-8");
        assert!(
            json.contains("\"title\":\"Summary\""),
            "the template replaces the node: {json}"
        );
        assert!(
            !json.contains("\"depth\""),
            "the original node's slots are gone: {json}"
        );
    }

    #[test]
    fn a_view_that_resolves_to_no_template_and_no_target_is_sg_unresolved_011() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\n\nview iso-standard.section.scope {\n  show: nosuchprojection\n}\n",
        )
        .expect("the document parses");
        let err = project(&document, "json").unwrap_err();
        assert!(
            err.iter()
                .any(|diagnostic| diagnostic.code == "SG-Unresolved-011"),
            "expected SG-Unresolved-011, got {err:?}"
        );
        assert!(err[0].message.contains("nosuchprojection"));
    }

    #[test]
    fn an_output_directive_overrides_the_view_for_the_target_it_names() {
        let document = crate::parser::parse(
            "document {\n  output {\n    json {\n      projection: { iso-standard.section.scope: json }\n    }\n  }\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nview iso-standard.section.scope {\n  show: text\n}\n",
        )
        .expect("the document parses");
        let json = String::from_utf8(project(&document, "json").expect("json is served"))
            .expect("the projection is UTF-8");
        // The override names the target being produced: the node keeps the
        // target's own shape instead of the text projection of its view.
        assert!(
            json.contains("\"type\":\"iso-standard.section.scope\""),
            "the directive override restores the node shape: {json}"
        );
    }

    #[test]
    fn a_document_projects_to_html() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\nlocale: en\n\nRice is < a > grain & more.\n\n{\ntype: table\nheader-rows: 1\ntitle: Measured values\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: raw\ntarget: html\n\n<span>ready-made markup</span>\n}\n\n{\ntype: raw\ntarget: pdf\n\n<pdf-only/>\n}\n",
        )
        .expect("the document parses");
        let html = to_html(&document);
        assert!(html.starts_with("<!DOCTYPE html>\n<html>"), "{html}");
        assert!(html.contains("<meta charset=\"utf-8\">"), "{html}");
        assert!(html.contains("<title>Scope</title>"), "{html}");
        assert!(
            html.contains(
                "<section data-type=\"iso-standard.section.scope\" id=\"scope\" lang=\"en\">"
            ),
            "{html}"
        );
        assert!(html.contains("<h1>Scope</h1>"), "{html}");
        assert!(
            html.contains("<p>Rice is &lt; a &gt; grain &amp; more.</p>"),
            "{html}"
        );
        assert!(html.contains("<table data-type=\"table\">"), "{html}");
        assert!(
            html.contains("<caption>Measured values</caption>"),
            "{html}"
        );
        assert!(html.contains("<th scope=\"col\">Sample</th>"), "{html}");
        assert!(html.contains("<th scope=\"col\">Moisture</th>"), "{html}");
        assert!(html.contains("<td>A</td>"), "{html}");
        assert!(html.contains("<td>14.2 %</td>"), "{html}");
        assert!(
            html.contains("<span>ready-made markup</span>"),
            "the raw html block is passed through verbatim: {html}"
        );
        assert!(
            !html.contains("pdf-only"),
            "the raw block of another target is not rendered: {html}"
        );
        assert!(
            !html.contains("&lt;span&gt;"),
            "the raw block is not escaped: {html}"
        );
        assert_eq!(
            project(&document, "html").unwrap(),
            html.clone().into_bytes(),
            "the html target is served by `project`"
        );
    }

    #[test]
    fn the_html_projection_escapes_code_and_gives_a_figure_its_alt_text() {
        let document = crate::parser::parse(
            "~~ Scope\n\n{\ntype: code\nsurface: ruby\n\nputs \"<hi>\"\n}\n\n{\ntype: figure\nid: fig-1\nalt: \"Moisture loss in hulling\"\n\n! grain.png\n}\n",
        )
        .expect("the document parses");
        let html = to_html(&document);
        assert!(
            html.contains(
                "<pre data-type=\"code\" data-surface=\"ruby\"><code>puts &quot;&lt;hi&gt;&quot;</code></pre>"
            ),
            "{html}"
        );
        assert!(
            html.contains("<figure data-type=\"figure\" id=\"fig-1\">"),
            "{html}"
        );
        assert!(
            html.contains("<img src=\"grain.png\" alt=\"Moisture loss in hulling\">"),
            "{html}"
        );
    }

    #[test]
    fn the_html_projection_of_a_figure_without_alt_text_still_renders() {
        let source = "{\ntype: figure\nid: fig-1\n\n! grain.png\n}\n";
        let output =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the document parses with its diagnostic");
        assert!(output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-IO-005"));
        let html = to_html(&output.document);
        assert!(html.contains("<img src=\"grain.png\" alt=\"\">"), "{html}");
    }

    #[test]
    fn a_heading_level_is_the_section_depth_less_one() {
        let document = crate::parser::parse("~~ Scope\n\n~~~ Clause\n\n~~~~ Subclause\n\nBody.\n")
            .expect("the document parses");
        let html = to_html(&document);
        assert!(html.contains("<h1>Scope</h1>"), "{html}");
        assert!(html.contains("<h2>Clause</h2>"), "{html}");
        assert!(html.contains("<h3>Subclause</h3>"), "{html}");
    }

    #[test]
    fn a_lossy_projection_reports_its_losses() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n\n{\ntype: rice.sample\nmass: 2.5 µg\ntags: [a, b]\n}\n",
        )
        .expect("the document parses");
        assert!(loss_report(&document, "json").unwrap().is_empty());
        assert!(loss_report(&document, "yaml").unwrap().is_empty());
        assert!(loss_report(&document, "xml").unwrap().is_empty());
        assert!(loss_report(&document, "html").unwrap().is_empty());
        assert!(loss_report(&document, "pdf").unwrap().is_empty());
        assert!(loss_report(&document, "svg").unwrap().is_empty());
        let csv = loss_report(&document, "csv").unwrap();
        assert!(
            csv.iter()
                .any(|loss| loss.path == "document.#scope" && loss.reason.contains("content")),
            "{csv:?}"
        );
        assert!(
            csv.iter()
                .any(|loss| loss.path == "document.#scope.rice.sample.tags"
                    && loss.reason.contains("compact JSON")),
            "{csv:?}"
        );
        let text = loss_report(&document, "text").unwrap();
        assert!(
            text.iter()
                .any(|loss| loss.path == "document.#scope.rice.sample.tags"),
            "{text:?}"
        );
        assert!(
            !text.iter().any(|loss| loss.path == "document.#scope"),
            "text carries content: {text:?}"
        );
        let jsonld = loss_report(&document, "jsonld").unwrap();
        assert_eq!(jsonld.len(), 1);
        assert_eq!(jsonld[0].path, "@context");
        let err = loss_report(&document, "rxl").unwrap_err();
        assert_eq!(err[0].code, "SG-Unresolved-006");
    }

    #[test]
    fn the_projection_matrix_is_generated_from_the_model_declarations() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-matrix-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("demo.lml"),
            "lml \"1.0\"\n\nprofile demo {\n  projection demo-card { target: \"html\" }\n  projection demo-json { target: \"json\" }\n}\n\nmodels Demo {\n  class Sample {\n    attribute mass, String\n  }\n}\n",
        )
        .expect("the model file is written");
        let document = crate::parser::parse_with_base(
            "use demo from \"models/demo.lml\"\n\n~~ Scope\n\ntype: demo.sample\nmass: 2.5 µg\n",
            Some(&dir),
        )
        .expect("the document and its model import parse");
        let rows = matrix(&document);
        let projected: Vec<(&str, &str, &str, &str)> = rows
            .iter()
            .map(|row| {
                (
                    row.type_value.as_str(),
                    row.model.as_str(),
                    row.projection.as_str(),
                    row.target.as_str(),
                )
            })
            .collect();
        assert_eq!(
            projected,
            vec![
                ("demo.sample", "demo", "demo-card", "html"),
                ("demo.sample", "demo", "demo-json", "json"),
            ]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_document_projects_to_pdf() {
        let document = scope_document();
        let pdf = to_pdf(&document);
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf.ends_with(b"%%EOF"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("(Scope) Tj"), "{text}");
        assert!(text.contains("(Body.) Tj"), "{text}");
        assert_eq!(
            to_pdf(&document),
            pdf,
            "the pdf projection is deterministic"
        );
        assert_eq!(project(&document, "pdf").unwrap(), pdf);
    }

    #[test]
    fn the_pdf_projection_has_valid_xref_offsets_and_escapes_text() {
        let document = crate::parser::parse("~~ Scope\n\nRice is (a) \\ grain µ and 漢.\n")
            .expect("the document parses");
        let pdf = to_pdf(&document);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("(Rice is \\(a\\) \\\\ grain \\265 and ?.) Tj"),
            "{text}"
        );
        let xref_start = text
            .rfind("\nxref\n")
            .expect("the PDF carries a cross-reference table")
            + 1;
        let mut lines = text[xref_start..].lines();
        assert_eq!(lines.next(), Some("xref"));
        let header = lines.next().expect("the xref subsection header");
        let mut counts = header.split_whitespace();
        assert_eq!(counts.next(), Some("0"));
        let count: usize = counts
            .next()
            .expect("the xref entry count")
            .parse()
            .expect("the xref entry count is a number");
        lines.next().expect("the free entry");
        for object_id in 1..count {
            let entry = lines.next().expect("an xref in-use entry");
            let mut fields = entry.split_whitespace();
            let offset: usize = fields
                .next()
                .expect("an offset")
                .parse()
                .expect("the offset is a number");
            assert_eq!(fields.next(), Some("00000"));
            assert_eq!(fields.next(), Some("n"));
            let expected = format!("{object_id} 0 obj\n");
            assert!(
                pdf[offset..].starts_with(expected.as_bytes()),
                "object {object_id} offset {offset} points at {:?}",
                String::from_utf8_lossy(&pdf[offset..offset + expected.len().min(20)])
            );
        }
        let startxref = text
            .rfind("startxref\n")
            .expect("the PDF carries startxref");
        let offset: usize = text[startxref + "startxref\n".len()..]
            .lines()
            .next()
            .expect("the startxref offset")
            .trim()
            .parse()
            .expect("the startxref offset is a number");
        assert!(pdf[offset..].starts_with(b"xref\n"));
    }

    #[test]
    fn the_pdf_projection_breaks_pages_when_overflowing() {
        let mut root = Node::new("document");
        for index in 0..120 {
            root.content.push(Value::Text(format!(
                "Paragraph {index} with enough words to occupy a full line of the page."
            )));
        }
        let document = Document {
            root,
            vocabulary: Vocabulary::default(),
        };
        let pdf = to_pdf(&document);
        let text = String::from_utf8_lossy(&pdf);
        let pages = text.matches("/Type /Page /Parent").count();
        assert!(pages >= 2, "expected more than one page, got {pages}");
        assert!(
            text.contains(&format!("/Count {pages}")),
            "the page tree counts the pages: {text}"
        );
        assert!(pdf.ends_with(b"%%EOF"));
        assert_eq!(to_pdf(&document), pdf);
    }

    #[test]
    fn the_pdf_projection_renders_headings_tables_code_and_skips_raw() {
        let document = crate::parser::parse(
            "~~ Scope\n\nBody.\n\n{\ntype: table\nheader-rows: 1\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: code\n\nputs \"x\"\n}\n\n{\ntype: raw\ntarget: pdf\n\n<pdf-only/>\n}\n",
        )
        .expect("the document parses");
        let pdf = to_pdf(&document);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("/F2 20 Tf"),
            "the heading is Helvetica-Bold at level 1: {text}"
        );
        assert!(text.contains("(Sample | Moisture) Tj"), "{text}");
        assert!(text.contains("(A | 14.2 %) Tj"), "{text}");
        assert!(text.contains("/F3 9 Tf"), "code is Courier: {text}");
        assert!(
            text.contains("(puts \\\"x\\\") Tj") || text.contains("(puts \"x\") Tj"),
            "{text}"
        );
        assert!(!text.contains("pdf-only"), "raw blocks are skipped: {text}");
    }

    #[test]
    fn a_document_projects_to_svg() {
        let document = scope_document();
        let svg = to_svg(&document);
        assert!(
            svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""),
            "{svg}"
        );
        assert!(svg.contains("width=\"800\""), "{svg}");
        assert!(svg.contains("font-weight=\"bold\""), "{svg}");
        assert!(svg.contains(">Scope</text>"), "{svg}");
        assert!(svg.contains(">Body.</text>"), "{svg}");
        assert!(svg.ends_with("</svg>\n"));
        assert_eq!(
            to_svg(&document),
            svg,
            "the svg projection is deterministic"
        );
        assert_eq!(project(&document, "svg").unwrap(), svg.into_bytes());
    }

    #[test]
    fn the_svg_projection_escapes_text_and_skips_raw() {
        let document = crate::parser::parse(
            "~~ Scope\n\nRice is < a > grain & \"more\".\n\n{\ntype: table\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\n{\ntype: code\n\nputs \"x\"\n}\n\n{\ntype: raw\ntarget: svg\n\n<raw-only/>\n}\n",
        )
        .expect("the document parses");
        let svg = to_svg(&document);
        assert!(
            svg.contains("Rice is &lt; a &gt; grain &amp; &quot;more&quot;."),
            "{svg}"
        );
        assert!(svg.contains(">Sample | Moisture</text>"), "{svg}");
        assert!(svg.contains("font-family=\"Courier, monospace\""), "{svg}");
        assert!(!svg.contains("raw-only"), "raw blocks are skipped: {svg}");
        assert!(svg.contains("height=\""), "{svg}");
    }

    #[test]
    fn a_document_without_model_declarations_has_an_empty_projection_matrix() {
        let document = scope_document();
        assert!(matrix(&document).is_empty());
    }
}

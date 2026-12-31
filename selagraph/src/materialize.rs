//! Materialization: the filled model instance, written through the schema's
//! own mappings (Core 0; Core II, *Models and evaluation*; Extension 3,
//! *Materialization*).
//!
//! A document that imports a model fills it: a typed node whose type value
//! resolves to a class of the imported model is an instance of that class and
//! its slots are the instance's attributes. [`materialize`] builds the
//! instance through the executable codec lutaml-rs compiles from the model
//! (`LmlRuntime::codec`), which applies the model's defaults and checks its
//! constraints (required, cardinality, permitted values, pattern), and writes
//! it through the model's own wire mappings (`to_json`, `to_yaml`, `to_xml`,
//! `to_toml`) — no output is assembled by hand. The `key_value` target writes
//! the flat key-value form with the wire names the class's `key_value` mapping
//! declares: one `wire_name: value` line per slot. A node whose class declares
//! no mapping for `key_value` is the diagnostic `SG-Surface-007`.
//!
//! A default is applied at materialization and is never written back into the
//! document graph: the graph stays as authored.

use std::collections::{BTreeMap, BTreeSet};

use lutaml_rs::lml::{LmlError, LmlRuntime, ModelFormat, ModelValue};

use crate::core::{child_path, nearest_candidate, Diagnostic, Document, Node, Value};
use crate::lml::{ClassSchema, FieldMapping, Vocabulary};

/// The wire formats a materialization writes: the formats a model's mappings
/// declare (Extension 3, *Wire formats*).
pub const FORMATS: &[&str] = &["json", "yaml", "xml", "toml", "key_value"];

/// A materialized instance: where the node is, its type value and its wire
/// text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Materialized {
    /// The path of the node in the document graph (`document.#sample-1`).
    pub path: String,
    /// The type value of the node (`rice.sample`).
    pub type_value: String,
    /// The text of the instance in the model's mapping for the format.
    pub text: String,
}

/// Materialize the typed nodes of the document into the classes of the
/// imported models and write each through the model's own mappings.
///
/// A node whose type value resolves to a class of a module loaded from a model
/// file is an instance of that class. A node whose type value names no loaded
/// model class is left to the graph projection ([`crate::projections`]).
///
/// A failure of the model's constraints is a diagnostic: `SG-Type-002` for a
/// required slot (attribute) not filled, `SG-Type-003` for a cardinality,
/// `SG-Type-004` for a value outside its permitted set, `SG-Type-005` for a
/// pattern, `SG-Type-001` for a value of the wrong type, `SG-Unresolved-006`
/// for a format no wire format serves, and `SG-Surface-007` for a `key_value`
/// node whose class declares no `key_value` mapping.
pub fn materialize(
    document: &Document,
    format: &str,
) -> Result<Vec<Materialized>, Vec<Diagnostic>> {
    let secured = crate::security::default_view(document)?;
    let document = &secured;
    let format = wire_format(format).ok_or_else(|| vec![unknown_format(format)])?;
    let runtimes = runtimes(document);
    let mut materializer = Materializer {
        document,
        runtimes: &runtimes,
        format,
        out: Vec::new(),
        diagnostics: Vec::new(),
    };
    materializer.collect(&document.root, "document");
    if materializer.diagnostics.is_empty() {
        Ok(materializer.out)
    } else {
        Err(materializer.diagnostics)
    }
}

/// The wire format the materializer writes: one of lutaml-rs's model codecs
/// or the flat `key_value` form of the class's `key_value` mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WireFormat {
    Model(ModelFormat),
    KeyValue,
}

fn wire_format(format: &str) -> Option<WireFormat> {
    match format {
        "json" => Some(WireFormat::Model(ModelFormat::Json)),
        "yaml" => Some(WireFormat::Model(ModelFormat::Yaml)),
        "xml" => Some(WireFormat::Model(ModelFormat::Xml)),
        "toml" => Some(WireFormat::Model(ModelFormat::Toml)),
        "key_value" => Some(WireFormat::KeyValue),
        _ => None,
    }
}

fn unknown_format(format: &str) -> Diagnostic {
    let suggestion = nearest_candidate(format, FORMATS.iter().copied())
        .map(|nearest| format!("Use \"{nearest}\"."));
    Diagnostic {
        constraint: Some(format!("format: enum({})", FORMATS.join(", "))),
        suggestion,
        code: "SG-Unresolved-006".to_string(),
        path: String::new(),
        slot: None,
        value: Some(format.to_string()),
        message: format!(
            "the materialization format `{format}` resolves to no wire format of a model: {}",
            FORMATS.join(", ")
        ),
        span: None,
    }
}

/// The executable model of every module loaded from a model file: the runtime
/// rebuilt from the module's LML transfer (`ModuleSchema::source`, the
/// compiled LML model). The complete original model-file text is retained
/// losslessly in `ModuleSchema::original_source`.
fn runtimes(document: &Document) -> BTreeMap<String, LmlRuntime> {
    let mut runtimes = BTreeMap::new();
    for (name, module) in &document.vocabulary.modules {
        if let Some(source) = &module.source {
            if let Ok(runtime) = LmlRuntime::from_json(source) {
                runtimes.insert(name.clone(), runtime);
            }
        }
    }
    runtimes
}

/// The state of one materialization: the document, its executable models and
/// the format, collecting the materialized instances and their diagnostics.
struct Materializer<'a> {
    document: &'a Document,
    runtimes: &'a BTreeMap<String, LmlRuntime>,
    format: WireFormat,
    out: Vec<Materialized>,
    diagnostics: Vec<Diagnostic>,
}

impl Materializer<'_> {
    fn collect(&mut self, node: &Node, path: &str) {
        let document = self.document;
        if let Some(class) = document.vocabulary.class(&node.type_value) {
            if let Some(runtime) = module_runtime(&node.type_value, self.runtimes) {
                self.materialize_node(node, path, class, runtime);
            }
        }
        for (slot, value) in &node.slots {
            self.walk_value(value, &format!("{path}.{slot}"));
        }
        for value in &node.content {
            self.walk_value(value, path);
        }
    }

    fn walk_value(&mut self, value: &Value, path: &str) {
        match value {
            Value::Node(child) => self.collect(child, &child_path(path, child)),
            Value::List(items) => {
                for item in items {
                    self.walk_value(item, path);
                }
            }
            Value::Map(map) => {
                for item in map.values() {
                    self.walk_value(item, path);
                }
            }
            _ => {}
        }
    }

    fn materialize_node(
        &mut self,
        node: &Node,
        path: &str,
        class: &ClassSchema,
        runtime: &LmlRuntime,
    ) {
        if matches!(self.format, WireFormat::KeyValue) && key_value_mappings(class).is_empty() {
            self.diagnostics
                .push(no_key_value_mapping_diagnostic(node, path));
            return;
        }
        let mut constraints = Vec::new();
        for slot in class.slots.values() {
            if let Some(value) = node.slots.get(&slot.name) {
                crate::lml::validate_slot_value_constraints(
                    slot,
                    value,
                    &class.type_value,
                    &format!("{path}.{}", slot.name),
                    node.slot_span(&slot.name).or(node.span),
                    &mut constraints,
                );
            }
        }
        if !constraints.is_empty() {
            self.diagnostics.extend(constraints);
            return;
        }
        let codec = match runtime.codec(&class.name) {
            Ok(codec) => codec,
            Err(error) => {
                self.diagnostics.push(lml_diagnostic(&error, node, path));
                return;
            }
        };
        let fields = match instance_fields(self.document, node, class, &self.document.vocabulary) {
            Ok(fields) => fields,
            Err(mut diagnostic) => {
                if diagnostic.path.is_empty() {
                    diagnostic.path = path.to_string();
                }
                if diagnostic.span.is_none() {
                    diagnostic.span = diagnostic
                        .slot
                        .as_deref()
                        .and_then(|slot| node.slot_span(slot))
                        .or(node.type_span_or_span());
                }
                self.diagnostics.push(diagnostic);
                return;
            }
        };
        let instance = match codec.from_map(&fields) {
            Ok(instance) => instance,
            Err(error) => {
                self.diagnostics.push(lml_diagnostic(&error, node, path));
                return;
            }
        };
        let written = match self.format {
            WireFormat::KeyValue => match codec.to_hash(&instance) {
                Ok(fields) => Ok(render_key_value(
                    &fields,
                    class,
                    &self.document.vocabulary,
                    module_name(&node.type_value),
                )),
                Err(error) => Err(error),
            },
            WireFormat::Model(format) => match format {
                ModelFormat::Json => codec.to_json(&instance),
                ModelFormat::Yaml => codec.to_yaml(&instance),
                ModelFormat::Xml => codec.to_xml(&instance),
                ModelFormat::Toml => codec.to_toml(&instance),
            },
        };
        match written {
            Ok(text) => self.out.push(Materialized {
                path: path.to_string(),
                type_value: node.type_value.clone(),
                text,
            }),
            Err(error) => self.diagnostics.push(lml_diagnostic(&error, node, path)),
        }
    }
}

/// The `key_value` mappings a class declares: the mappings whose format is
/// `key_value` (or `hash`), in declaration order.
fn key_value_mappings(class: &ClassSchema) -> Vec<&FieldMapping> {
    class
        .field_mappings
        .iter()
        .filter(|mapping| {
            mapping
                .format
                .as_deref()
                .is_none_or(|format| matches!(format, "key_value" | "hash"))
        })
        .collect()
}

fn no_key_value_mapping_diagnostic(node: &Node, path: &str) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Surface-007".to_string(),
        path: path.to_string(),
        slot: None,
        value: Some(node.type_value.clone()),
        message: format!(
            "the node `{}` declares no key_value mapping for the target",
            node.type_value
        ),
        span: node.type_span.or(node.span),
    }
}

/// Render a materialized instance to the flat key-value form: one
/// `wire_name: value` line per attribute, the wire names of the class's
/// `key_value` mapping first (in mapping order), then the class's remaining
/// slots in declaration order, then any remaining attribute by name.
///
/// A compound value — a list, map or nested instance — is written inline in
/// braces (`{slot: value, …}`, `[item, …]`); a nested instance is rendered
/// through the `key_value` mapping of its own class where the vocabulary
/// declares one, so its wire names and slot order apply at every depth.
fn render_key_value(
    fields: &BTreeMap<String, ModelValue>,
    class: &ClassSchema,
    vocabulary: &Vocabulary,
    module: &str,
) -> String {
    render_fields(fields, Some(class), vocabulary, module)
}

fn render_fields(
    fields: &BTreeMap<String, ModelValue>,
    class: Option<&ClassSchema>,
    vocabulary: &Vocabulary,
    module: &str,
) -> String {
    let mappings = class.map(key_value_mappings).unwrap_or_default();
    let wire_name = |slot: &str| -> String {
        mappings
            .iter()
            .find(|mapping| mapping.slot == slot)
            .map(|mapping| mapping.wire_name.clone())
            .unwrap_or_else(|| slot.to_string())
    };
    let mut order = Vec::new();
    let mut seen = BTreeSet::new();
    for mapping in &mappings {
        if fields.contains_key(&mapping.slot) && seen.insert(mapping.slot.clone()) {
            order.push(mapping.slot.clone());
        }
    }
    if let Some(class) = class {
        for slot in &class.slot_order {
            if fields.contains_key(slot) && seen.insert(slot.clone()) {
                order.push(slot.clone());
            }
        }
    }
    // `fields` is a BTreeMap, so any attribute outside the class order comes
    // out by name.
    for slot in fields.keys() {
        if seen.insert(slot.clone()) {
            order.push(slot.clone());
        }
    }
    let mut out = String::new();
    for slot in order {
        let Some(value) = fields.get(&slot) else {
            continue;
        };
        out.push_str(&format!(
            "{}: {}\n",
            wire_name(&slot),
            model_value_inline(value, vocabulary, module)
        ));
    }
    out
}

fn model_value_inline(value: &ModelValue, vocabulary: &Vocabulary, module: &str) -> String {
    match value {
        ModelValue::Null => String::new(),
        ModelValue::Bool(flag) => flag.to_string(),
        ModelValue::Text { value, .. } | ModelValue::Number(value) => value.clone(),
        ModelValue::List(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|item| model_value_inline(item, vocabulary, module))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ModelValue::Map(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, value)| {
                    format!("{key}: {}", model_value_inline(value, vocabulary, module))
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        ModelValue::Instance(instance) => {
            let nested = class_named(vocabulary, module, instance.class_name());
            let rendered = render_fields(instance.fields(), nested, vocabulary, module);
            format!(
                "{{{}}}",
                rendered
                    .lines()
                    .map(|line| line.trim_end())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }
}

/// The class a nested instance names: a class of the named module with that
/// class name, else the first class of any loaded module with it.
fn class_named<'a>(
    vocabulary: &'a Vocabulary,
    module: &str,
    class_name: &str,
) -> Option<&'a ClassSchema> {
    if let Some(module) = vocabulary.modules.get(module) {
        if let Some(class) = module
            .classes
            .values()
            .find(|class| class.name == class_name)
        {
            return Some(class);
        }
    }
    vocabulary
        .modules
        .values()
        .flat_map(|module| module.classes.values())
        .find(|class| class.name == class_name)
}

/// The module name of a type value (`rice.sample` → `rice`).
fn module_name(type_value: &str) -> &str {
    type_value
        .split_once('.')
        .map(|(module, _)| module)
        .unwrap_or("")
}

fn module_runtime<'a>(
    type_value: &str,
    runtimes: &'a BTreeMap<String, LmlRuntime>,
) -> Option<&'a LmlRuntime> {
    let (module, _) = type_value.split_once('.')?;
    runtimes.get(module)
}

/// The attributes of the instance a node fills: the declared slots of the
/// class the node sets, the node's identifier as the `id` slot where the
/// class declares one, and the node's text content as the `content` slot
/// where the class declares one.
fn instance_fields(
    document: &Document,
    node: &Node,
    class: &ClassSchema,
    vocabulary: &Vocabulary,
) -> Result<BTreeMap<String, ModelValue>, Diagnostic> {
    let mut fields = BTreeMap::new();
    for (name, value) in &node.slots {
        let Some(slot) = class.slots.get(name) else {
            continue;
        };
        let converted = model_value(document, value, vocabulary)?;
        let converted = if slot.collection && !matches!(value, Value::List(_)) {
            ModelValue::list(vec![converted])
        } else {
            converted
        };
        fields.insert(name.clone(), converted);
    }
    if let Some(id) = &node.id {
        if class.slots.contains_key("id") {
            fields
                .entry("id".to_string())
                .or_insert_with(|| ModelValue::string(id.clone()));
        }
    }
    if class.slots.contains_key("content") {
        let text = content_text(&node.content);
        if !text.is_empty() {
            fields
                .entry("content".to_string())
                .or_insert_with(|| ModelValue::string(text));
        }
    }
    // A derived slot is computed at materialization from the other slots of
    // the instance and is never written back into the document (Extension 1,
    // *Derived slots*; Core II, *Derived slots and instances*).
    for slot in class.slots.values() {
        if slot.derive.is_none() {
            continue;
        }
        if let Some(value) =
            crate::eval::expr::derived_slot_for_document(document, node, &slot.name)?
        {
            fields.insert(
                slot.name.clone(),
                model_value(document, &value, vocabulary)?,
            );
        }
    }
    Ok(fields)
}

fn content_text(content: &[Value]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for value in content {
        match value {
            Value::Text(text) => parts.push(text.clone()),
            Value::Node(node) => parts.push(content_text(&node.content)),
            Value::Quantity(quantity) => parts.push(quantity.render()),
            Value::Number(number) => parts.push(number_text(*number)),
            Value::Temporal(temporal) => parts.push(temporal.render()),
            Value::Interval(interval) => parts.push(interval.render()),
            Value::Version(version) => parts.push(version.render()),
            Value::Formula(formula) => parts.push(formula.render()),
            other => {
                if let Value::Boolean(flag) = other {
                    parts.push(flag.to_string());
                }
            }
        }
    }
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

fn model_value(
    document: &Document,
    value: &Value,
    vocabulary: &Vocabulary,
) -> Result<ModelValue, Diagnostic> {
    Ok(match value {
        Value::Text(text) => ModelValue::string(text.clone()),
        Value::Number(number) => ModelValue::Number(number_text(*number)),
        Value::Quantity(quantity) => ModelValue::string(quantity.render()),
        Value::Boolean(flag) => ModelValue::boolean(*flag),
        Value::Nil => ModelValue::Null,
        Value::Localized(titles) => ModelValue::Map(
            titles
                .iter()
                .map(|(locale, text)| (locale.clone(), ModelValue::string(text.clone())))
                .collect(),
        ),
        Value::List(items) => {
            let mut values = Vec::new();
            for item in items {
                values.push(model_value(document, item, vocabulary)?);
            }
            ModelValue::list(values)
        }
        Value::Map(map) => {
            let mut values = BTreeMap::new();
            for (key, value) in map {
                values.insert(key.clone(), model_value(document, value, vocabulary)?);
            }
            ModelValue::Map(values)
        }
        Value::Reference(id) => ModelValue::string(format!("#{id}")),
        Value::Expression(expression) => ModelValue::string(expression.clone()),
        Value::Temporal(temporal) => ModelValue::string(temporal.render()),
        Value::Interval(interval) => ModelValue::string(interval.render()),
        Value::Version(version) => ModelValue::string(version.render()),
        Value::Formula(formula) => ModelValue::string(formula.render()),
        Value::Node(node) => match vocabulary.class(&node.type_value) {
            Some(class) => ModelValue::Map(instance_fields(document, node, class, vocabulary)?),
            None => ModelValue::string(node.type_value.clone()),
        },
    })
}

fn number_text(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// The diagnostic of a model constraint failure: the R3 code for the failure
/// the message names, the node's path and the slot the message names, the
/// constraint the model declares and the first candidate that would satisfy
/// it where one exists (Extension 5, *The fields of a diagnostic*).
fn lml_diagnostic(error: &LmlError, node: &Node, path: &str) -> Diagnostic {
    let message = error.to_string();
    let slot = slot_from_message(&message);
    let head = match &slot {
        Some(slot) => format!("{}.{}", node.type_value, slot),
        None => node.type_value.clone(),
    };
    let constraint;
    let mut suggestion = None;
    let mut value = node.type_value.clone();
    let code = if message.contains("required attribute is missing") {
        constraint = Some(format!("{head}: required"));
        suggestion = slot_from_message(&message).map(|slot| format!("Add the slot `{slot}`."));
        "SG-Type-002"
    } else if message.contains("expected at least") || message.contains("expected at most") {
        // `Class.slot: expected at least 1 value(s), found 0`
        let expected = message
            .split_once("expected ")
            .map(|(_, rest)| {
                rest.split_once(", found")
                    .map(|(expected, _)| expected)
                    .unwrap_or(rest)
            })
            .unwrap_or("")
            .trim()
            .to_string();
        let found = message
            .split_once(", found ")
            .map(|(_, found)| found.trim().to_string());
        constraint = Some(format!("{head}: cardinality({expected})"));
        suggestion = Some(match found {
            Some(found) => format!(
                "Adjust the number of values to the cardinality: {expected}, found {found}."
            ),
            None => "Adjust the number of values to the cardinality.".to_string(),
        });
        "SG-Type-003"
    } else if message.contains("is not one of") {
        // `Class.slot: value "x" is not one of [a, b]`
        let lexical = message
            .split_once("value ")
            .map(|(_, rest)| {
                rest.split_once(" is not one of")
                    .map(|(v, _)| v)
                    .unwrap_or(rest)
            })
            .map(|lexical| lexical.trim().trim_matches('"').to_string());
        let allowed: Vec<String> = message
            .split_once('[')
            .and_then(|(_, rest)| rest.rsplit_once(']'))
            .map(|(inner, _)| inner.split(',').map(|v| v.trim().to_string()).collect())
            .unwrap_or_default();
        if let Some(lexical) = lexical.clone() {
            value = lexical.clone();
            let candidates: Vec<&str> = allowed.iter().map(String::as_str).collect();
            suggestion = nearest_candidate(&lexical, candidates.iter().copied())
                .map(|nearest| format!("Use \"{nearest}\"."));
        }
        constraint = Some(format!("{head}: enum({})", allowed.join(", ")));
        "SG-Type-004"
    } else if message.contains("does not match pattern") {
        let lexical = message
            .split_once("value ")
            .map(|(_, rest)| {
                rest.split_once(" does not match pattern")
                    .map(|(v, _)| v)
                    .unwrap_or(rest)
            })
            .map(|lexical| lexical.trim().trim_matches('"').to_string());
        let pattern = message
            .split_once("does not match pattern ")
            .map(|(_, pattern)| pattern.trim().to_string())
            .unwrap_or_default();
        if let Some(lexical) = lexical {
            value = lexical;
        }
        constraint = Some(format!("{head}: pattern({pattern})"));
        suggestion = Some(format!("Match the pattern {pattern}."));
        "SG-Type-005"
    } else {
        constraint = Some(format!("{head}: type"));
        "SG-Type-001"
    };
    let span = slot
        .as_deref()
        .and_then(|slot| node.slot_spans.get(slot).copied())
        .or(node.type_span_or_span());
    Diagnostic {
        constraint,
        suggestion,
        code: code.to_string(),
        path: path.to_string(),
        slot,
        value: Some(value),
        message,
        span,
    }
}

/// The slot a lutaml-rs message names: the messages read `Class.slot: …`.
fn slot_from_message(message: &str) -> Option<String> {
    let head = message.split_once(':')?.0;
    let slot = head.rsplit('.').next()?.trim();
    (!slot.is_empty() && !slot.contains(' ')).then(|| slot.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    const MODEL: &str = r#"lml "1.0"

models M {
  class Sample {
    attribute mass, String { cardinality 1 }
    attribute moisture, String
    attribute grain, Grain
    attribute note, String { default: "none" }
    attribute tags, String { cardinality 0..n }
  }

  class Grain {
    attribute variety, String
  }
}
"#;

    fn temp_model(lml: &str, file: &str) -> PathBuf {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-materialize-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join(file), lml).expect("the model file is written");
        dir
    }

    #[test]
    fn a_document_materializes_through_the_model_mapping() {
        let dir = temp_model(MODEL, "m.lml");
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let materialized = materialize(&document, "json").expect("the document materializes");
        assert_eq!(materialized.len(), 1);
        assert_eq!(materialized[0].type_value, "m.sample");
        assert!(
            materialized[0].text.contains("\"mass\":\"2.5 µg\""),
            "{}",
            materialized[0].text
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_model_default_is_applied_at_materialization_not_in_the_document() {
        let dir = temp_model(MODEL, "m.lml");
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let materialized = materialize(&document, "json").expect("the document materializes");
        assert!(
            materialized[0].text.contains("\"note\":\"none\""),
            "{}",
            materialized[0].text
        );
        let node = document
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) => Some(node),
                _ => None,
            })
            .expect("the sample node is in the graph");
        assert!(
            !node.slots.contains_key("note"),
            "the default is not written back into the document"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_nested_component_materializes_into_its_class() {
        let dir = temp_model(MODEL, "m.lml");
        let source =
            "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n\ngrain {\n  variety: indica\n}\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let materialized = materialize(&document, "json").expect("the document materializes");
        let sample = materialized
            .iter()
            .find(|item| item.type_value == "m.sample")
            .expect("the sample materializes");
        assert!(
            sample.text.contains("\"grain\":{\"variety\":\"indica\"}"),
            "{}",
            sample.text
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_required_slot_is_sg_type_002() {
        let dir = temp_model(MODEL, "m.lml");
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmoisture: 15 %\n}\n";
        let output = crate::parser::parse_recovering(
            source,
            &crate::parser::ParseOptions {
                base: Some(&dir),
                ..Default::default()
            },
        )
        .expect("the document recovers");
        let materialized = materialize(&output.document, "json");
        let diagnostics = materialized.expect_err("the required slot is missing");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Type-002"),
            "{diagnostics:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unknown_format_is_sg_unresolved_006() {
        let dir = temp_model(MODEL, "m.lml");
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let diagnostics = materialize(&document, "nosuchformat").expect_err("no such format");
        assert_eq!(diagnostics[0].code, "SG-Unresolved-006");
        assert_eq!(diagnostics[0].value.as_deref(), Some("nosuchformat"));
        std::fs::remove_dir_all(&dir).ok();
    }

    const MAPPED_MODEL: &str = r#"lml "1.0"

models M {
  class Sample {
    attribute mass, String { cardinality 1 }
    attribute moisture, String
    attribute note, String { default: "none" }

    mapping key_value {
      map massValue to: mass
      map moistureContent to: moisture
    }
  }
}
"#;

    #[test]
    fn a_key_value_materialization_uses_the_key_value_wire_names() {
        let dir = temp_model(MAPPED_MODEL, "m.lml");
        let source =
            "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\nmoisture: 15 %\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let materialized = materialize(&document, "key_value").expect("the document materializes");
        assert_eq!(materialized.len(), 1);
        let text = &materialized[0].text;
        assert!(text.contains("massValue: 2.5 µg"), "{text}");
        assert!(text.contains("moistureContent: 15 %"), "{text}");
        assert!(text.contains("note: none"), "{text}");
        assert!(
            !text.contains("documentNumber"),
            "no source wire name is invented: {text}"
        );
        // The lines are the mapped slots first in mapping order, then the
        // remaining slot in class declaration order.
        let mass = text.find("massValue").expect("massValue is written");
        let moisture = text
            .find("moistureContent")
            .expect("moistureContent is written");
        let note = text.find("note:").expect("note is written");
        assert!(mass < moisture && moisture < note, "{text}");
        std::fs::remove_dir_all(&dir).ok();
    }

    const CONSTRAINED_MODEL: &str = r#"lml "1.0"

models C {
  class Sample {
    attribute mass, String { cardinality 1 }
    attribute kind, String { values { general, special } }
    attribute code, String { pattern /^REQ-[0-9]+$/ }
    attribute tags, String { cardinality 1..2 }
  }
}
"#;

    fn constrained_diagnostics(source: &str) -> Vec<Diagnostic> {
        let dir = temp_model(CONSTRAINED_MODEL, "c.lml");
        let output = crate::parser::parse_recovering(
            source,
            &crate::parser::ParseOptions {
                base: Some(&dir),
                ..Default::default()
            },
        )
        .expect("the document recovers");
        let diagnostics =
            materialize(&output.document, "json").expect_err("the model constraint fails");
        std::fs::remove_dir_all(&dir).ok();
        diagnostics
    }

    #[test]
    fn a_model_enum_failure_is_sg_type_004_with_constraint_and_suggestion() {
        let diagnostics = constrained_diagnostics(
            "use c from \"models/c.lml\"\n\n{\ntype: c.sample\nmass: 1 kg\nkind: gentel\ncode: REQ-1\ntags: [a]\n}\n",
        );
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-004")
            .unwrap_or_else(|| panic!("expected SG-Type-004, got {diagnostics:?}"));
        assert_eq!(
            diagnostic.constraint.as_deref(),
            Some("c.sample.kind: enum(general, special)")
        );
        assert_eq!(diagnostic.suggestion.as_deref(), Some("Use \"general\"."));
    }

    #[test]
    fn a_model_pattern_failure_is_sg_type_005_with_constraint_and_suggestion() {
        let diagnostics = constrained_diagnostics(
            "use c from \"models/c.lml\"\n\n{\ntype: c.sample\nmass: 1 kg\nkind: general\ncode: ABC\ntags: [a]\n}\n",
        );
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-005")
            .unwrap_or_else(|| panic!("expected SG-Type-005, got {diagnostics:?}"));
        assert_eq!(
            diagnostic.constraint.as_deref(),
            Some("c.sample.code: pattern(\"^REQ-[0-9]+$\")")
        );
        assert_eq!(
            diagnostic.suggestion.as_deref(),
            Some("Match the pattern \"^REQ-[0-9]+$\".")
        );
    }

    #[test]
    fn a_model_cardinality_failure_is_sg_type_003_with_constraint_and_suggestion() {
        let diagnostics = constrained_diagnostics(
            "use c from \"models/c.lml\"\n\n{\ntype: c.sample\nmass: 1 kg\nkind: general\ncode: REQ-1\ntags: [a, b, c]\n}\n",
        );
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-003")
            .unwrap_or_else(|| panic!("expected SG-Type-003, got {diagnostics:?}"));
        assert_eq!(
            diagnostic.constraint.as_deref(),
            Some("c.sample.tags: cardinality(at most 2 value(s))")
        );
        assert_eq!(
            diagnostic.suggestion.as_deref(),
            Some("Adjust the number of values to the cardinality: at most 2 value(s), found 3.")
        );
    }

    #[test]
    fn a_key_value_materialization_without_a_mapping_is_sg_surface_007() {
        let dir = temp_model(MODEL, "m.lml");
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let diagnostics =
            materialize(&document, "key_value").expect_err("the class declares no mapping");
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Surface-007")
            .unwrap_or_else(|| panic!("expected SG-Surface-007, got {diagnostics:?}"));
        assert_eq!(diagnostic.value.as_deref(), Some("m.sample"));
        assert_eq!(diagnostic.path, "document.m.sample");
        assert!(diagnostic.message.contains("key_value"), "{diagnostic:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    const NESTED_MAPPED_MODEL: &str = r#"lml "1.0"

models M {
  class Sample {
    attribute mass, String { cardinality 1 }
    attribute note, String { default: "none" }
    attribute tags, String { cardinality 0..n }
    attribute grain, Grain

    mapping key_value {
      map massValue to: mass
    }
  }

  class Grain {
    attribute variety, String
    attribute grade, String

    mapping key_value {
      map grainVariety to: variety
      map grainGrade to: grade
    }
  }
}
"#;

    #[test]
    fn a_key_value_materialization_renders_lists_and_nested_instances_through_their_mappings() {
        let dir = temp_model(NESTED_MAPPED_MODEL, "m.lml");
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\ntags: [a, b]\ngrain {\n  variety: indica\n  grade: A\n}\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let materialized = materialize(&document, "key_value").expect("the document materializes");
        let text = &materialized[0].text;
        assert!(text.contains("massValue: 2.5 µg"), "{text}");
        assert!(text.contains("note: none"), "{text}");
        assert!(text.contains("tags: [a, b]"), "{text}");
        assert!(
            text.contains("grain: {grainVariety: indica, grainGrade: A}"),
            "{text}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_class_with_only_a_json_mapping_has_no_key_value_mapping() {
        let dir = temp_model(
            r#"lml "1.0"

models M {
  class Sample {
    attribute mass, String { cardinality 1 }

    mapping json {
      map massValue to: mass
    }
  }
}
"#,
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let diagnostics = materialize(&document, "key_value")
            .expect_err("a json mapping is not a key_value mapping");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Surface-007"),
            "{diagnostics:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_key_value_mapping_is_inherited_by_a_subclass() {
        let dir = temp_model(
            r#"lml "1.0"

models M {
  class Base {
    attribute code, String { cardinality 1 }

    mapping key_value {
      map baseCode to: code
    }
  }

  class Sub < Base {
    attribute extra, String

    mapping key_value {
      map extraValue to: extra
    }
  }
}
"#,
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sub\ncode: s1\nextra: x\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let materialized = materialize(&document, "key_value").expect("the document materializes");
        let text = &materialized[0].text;
        assert!(text.contains("baseCode: s1"), "{text}");
        assert!(text.contains("extraValue: x"), "{text}");
        std::fs::remove_dir_all(&dir).ok();
    }
}

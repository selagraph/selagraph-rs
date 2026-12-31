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
//! `to_toml`) — no output is assembled by hand.
//!
//! A default is applied at materialization and is never written back into the
//! document graph: the graph stays as authored.

use std::collections::BTreeMap;

use lutaml_rs::lml::{LmlError, LmlRuntime, ModelFormat, ModelValue};

use crate::core::{child_path, Diagnostic, Document, Node, Value};
use crate::lml::{ClassSchema, Vocabulary};

/// The wire formats a materialization writes: the formats a model's mappings
/// declare (Extension 3, *Wire formats*).
pub const FORMATS: &[&str] = &["json", "yaml", "xml", "toml"];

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
/// pattern, `SG-Type-001` for a value of the wrong type, and
/// `SG-Unresolved-006` for a format no wire format serves.
pub fn materialize(
    document: &Document,
    format: &str,
) -> Result<Vec<Materialized>, Vec<Diagnostic>> {
    let secured = crate::security::default_view(document)?;
    let document = &secured;
    let format = model_format(format).ok_or_else(|| vec![unknown_format(format)])?;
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

fn model_format(format: &str) -> Option<ModelFormat> {
    match format {
        "json" => Some(ModelFormat::Json),
        "yaml" => Some(ModelFormat::Yaml),
        "xml" => Some(ModelFormat::Xml),
        "toml" => Some(ModelFormat::Toml),
        _ => None,
    }
}

fn unknown_format(format: &str) -> Diagnostic {
    Diagnostic {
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
    format: ModelFormat,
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
            ModelFormat::Json => codec.to_json(&instance),
            ModelFormat::Yaml => codec.to_yaml(&instance),
            ModelFormat::Xml => codec.to_xml(&instance),
            ModelFormat::Toml => codec.to_toml(&instance),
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
        if !class.slots.contains_key(name) {
            continue;
        }
        fields.insert(name.clone(), model_value(document, value, vocabulary)?);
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
/// the message names, the node's path and the slot the message names.
fn lml_diagnostic(error: &LmlError, node: &Node, path: &str) -> Diagnostic {
    let message = error.to_string();
    let code = if message.contains("required attribute is missing") {
        "SG-Type-002"
    } else if message.contains("expected at least") || message.contains("expected at most") {
        "SG-Type-003"
    } else if message.contains("is not one of") {
        "SG-Type-004"
    } else if message.contains("does not match pattern") {
        "SG-Type-005"
    } else {
        "SG-Type-001"
    };
    let slot = slot_from_message(&message);
    let span = slot
        .as_deref()
        .and_then(|slot| node.slot_spans.get(slot).copied())
        .or(node.type_span_or_span());
    Diagnostic {
        code: code.to_string(),
        path: path.to_string(),
        slot,
        value: Some(node.type_value.clone()),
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
}

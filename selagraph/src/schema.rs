//! Machine-readable model descriptions and their JSON Schema projection.
//!
//! Core II, *Machine-readable model descriptions*: `model.describe(<type>)`
//! and `types.available` answer in a machine-readable form, and the
//! description projects to a JSON Schema of the class:
//!
//! ```text
//! project(model.describe(iso-standard.section.scope), target: json-schema)
//! ```
//!
//! [`json_schema`] derives the schema of a class from the resolved vocabulary
//! (draft 2020-12): an object whose `properties` are the class's slots with
//! their types, enumerations, patterns and defaults, whose `required` names the
//! required slots, and whose collections are arrays of their item schema. The
//! evaluator's `project` function uses it to answer
//! `project(model.describe(<type>), target: json-schema)`.

use serde_json::{Map as JsonMap, Value as Json};

use crate::core::Value;
use crate::lml::{Deprecation, EnumSchema, SlotSchema, Vocabulary};

/// The JSON Schema dialect of the projected schema (draft 2020-12).
pub const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// The machine-readable description of a type value in the vocabulary
/// (Core II, *Machine-readable model descriptions*): the JSON value the
/// evaluator's `model.describe(<type>)` computes.
///
/// The description carries `type` (the type value as given), `slots` (the slot
/// names, in class order), `subtypes` (the vocabulary's type values that
/// specialize the type: those under its dotted prefix or inheriting from it,
/// in vocabulary order), `slot-details` (per slot its `type`, `required`,
/// `collection`, `values`, `pattern` and `default` where declared) and
/// `mappings` (per declared field mapping its `format`, `slot` and wire name
/// `wire`). A type that resolves to a class of the vocabulary also carries
/// `class` (the declared class name), `model` (the module that declares it)
/// and `abstract`; a type that resolves to no class carries those fields
/// absent and an empty `slots` list.
///
/// A class, slot or enum carries its documentation and deprecation where the
/// model declares them: `description` (the `///` doc comment), `deprecated`
/// (`true` where the declaration carries `@deprecated`), `deprecated-version`
/// (the version the annotation names) and `replacement` (the replacement the
/// annotation names). A slot whose type is an enum of the same module carries
/// `value-details` for the enum values that declare documentation. A type
/// that resolves to an enum carries `enum` (`true`), `values` (the value
/// names) and `value-details`.
pub fn describe(vocabulary: &Vocabulary, type_value: &str) -> Json {
    let class = vocabulary.class(type_value);
    let mut slots = Vec::new();
    let mut slot_details = JsonMap::new();
    let mut mappings = Vec::new();
    if let Some(class) = class {
        let module = type_value
            .split_once('.')
            .map(|(module, _)| module)
            .unwrap_or("");
        for (name, slot) in &class.slots {
            slots.push(Json::String(name.clone()));
            slot_details.insert(name.clone(), slot_detail(vocabulary, module, slot));
        }
        for mapping in &class.field_mappings {
            let mut entry = JsonMap::new();
            entry.insert(
                "format".to_string(),
                mapping
                    .format
                    .clone()
                    .map(Json::String)
                    .unwrap_or(Json::Null),
            );
            entry.insert("slot".to_string(), Json::String(mapping.slot.clone()));
            entry.insert("wire".to_string(), Json::String(mapping.wire_name.clone()));
            mappings.push(Json::Object(entry));
        }
    }
    let prefix = format!("{type_value}.");
    let mut subtypes = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for found in vocabulary.type_values() {
        if (found.starts_with(&prefix)
            || (found != type_value && vocabulary.is_subtype(&found, type_value)))
            && seen.insert(found.clone())
        {
            subtypes.push(Json::String(found));
        }
    }
    let mut description = JsonMap::new();
    description.insert("type".to_string(), Json::String(type_value.to_string()));
    description.insert("slots".to_string(), Json::Array(slots));
    description.insert("subtypes".to_string(), Json::Array(subtypes));
    description.insert("slot-details".to_string(), Json::Object(slot_details));
    description.insert("mappings".to_string(), Json::Array(mappings));
    if let Some(class) = class {
        description.insert("class".to_string(), Json::String(class.name.clone()));
        if let Some((module, _)) = class.type_value.split_once('.') {
            description.insert("model".to_string(), Json::String(module.to_string()));
        }
        description.insert("abstract".to_string(), Json::Bool(class.is_abstract));
        if let Some(text) = &class.description {
            description.insert("description".to_string(), Json::String(text.clone()));
        }
        insert_deprecation(&mut description, class.deprecation.as_ref());
        if !class.instances.is_empty() {
            let mut instances = JsonMap::new();
            for (name, instance) in &class.instances {
                let mut slots = JsonMap::new();
                for (slot, value) in &instance.slots {
                    slots.insert(slot.clone(), value_to_json(value));
                }
                instances.insert(name.clone(), Json::Object(slots));
            }
            description.insert("instances".to_string(), Json::Object(instances));
        }
        if !class.annotations.is_empty() {
            description.insert(
                "annotations".to_string(),
                Json::Array(
                    class
                        .annotations
                        .iter()
                        .cloned()
                        .map(Json::String)
                        .collect(),
                ),
            );
        }
        if let Some(role) = vocabulary.class_role(type_value) {
            description.insert("role".to_string(), Json::String(role));
        }
        if let Some(content) = vocabulary.class_content_model(type_value) {
            let mut content_json = JsonMap::new();
            content_json.insert(
                "requires".to_string(),
                Json::Array(
                    content
                        .requires
                        .iter()
                        .map(|entry| Json::String(entry.name.clone()))
                        .collect(),
                ),
            );
            content_json.insert(
                "allows".to_string(),
                Json::Array(
                    content
                        .allows
                        .iter()
                        .map(|entry| Json::String(entry.name.clone()))
                        .collect(),
                ),
            );
            if let Some(title) = &content.title {
                content_json.insert("title".to_string(), Json::String(title.region.clone()));
            }
            description.insert("content".to_string(), Json::Object(content_json));
        }
    } else if let Some(enumeration) = vocabulary.enumeration(type_value) {
        description.insert("enum".to_string(), Json::Bool(true));
        if let Some((module, _)) = enumeration.type_value.split_once('.') {
            description.insert("model".to_string(), Json::String(module.to_string()));
        }
        description.insert(
            "values".to_string(),
            Json::Array(
                enumeration
                    .values
                    .iter()
                    .map(|value| Json::String(value.name.clone()))
                    .collect(),
            ),
        );
        description.insert(
            "value-details".to_string(),
            Json::Object(value_details(enumeration)),
        );
        if let Some(text) = &enumeration.description {
            description.insert("description".to_string(), Json::String(text.clone()));
        }
        insert_deprecation(&mut description, enumeration.deprecation.as_ref());
    }
    Json::Object(description)
}

/// Insert the deprecation fields of a model declaration into a JSON object:
/// `deprecated` (`true`), `deprecated-version` and `replacement`.
fn insert_deprecation(target: &mut JsonMap<String, Json>, deprecation: Option<&Deprecation>) {
    let Some(deprecation) = deprecation else {
        return;
    };
    target.insert("deprecated".to_string(), Json::Bool(true));
    if let Some(version) = &deprecation.version {
        target.insert(
            "deprecated-version".to_string(),
            Json::String(version.clone()),
        );
    }
    if let Some(replacement) = &deprecation.replacement {
        target.insert("replacement".to_string(), Json::String(replacement.clone()));
    }
}

/// The detail entry of one slot in a model description: its declared type,
/// whether it is required and a collection, its permitted values, pattern and
/// default where the model declares them, its documentation and deprecation,
/// and the documentation of the enum values where the slot's type is an enum.
fn slot_detail(vocabulary: &Vocabulary, module: &str, slot: &SlotSchema) -> Json {
    let mut detail = JsonMap::new();
    if let Some(type_name) = &slot.type_name {
        detail.insert("type".to_string(), Json::String(type_name.clone()));
    }
    detail.insert("required".to_string(), Json::Bool(slot.required));
    detail.insert("collection".to_string(), Json::Bool(slot.collection));
    if !slot.values.is_empty() {
        detail.insert(
            "values".to_string(),
            Json::Array(slot.values.iter().cloned().map(Json::String).collect()),
        );
    }
    if let Some(pattern) = &slot.pattern {
        detail.insert("pattern".to_string(), Json::String(pattern.clone()));
    }
    if let Some(default) = &slot.default {
        detail.insert("default".to_string(), value_to_json(default));
    }
    if let Some(derive) = &slot.derive {
        detail.insert("derive".to_string(), Json::String(derive.clone()));
    }
    if let Some(constant) = &slot.const_value {
        detail.insert("const".to_string(), value_to_json(constant));
    }
    let bounds = &slot.bounds;
    if let Some(value) = bounds.minimum {
        detail.insert("minimum".to_string(), json_number(value));
    }
    if let Some(value) = bounds.maximum {
        detail.insert("maximum".to_string(), json_number(value));
    }
    if let Some(value) = bounds.exclusive_minimum {
        detail.insert("exclusive-minimum".to_string(), json_number(value));
    }
    if let Some(value) = bounds.exclusive_maximum {
        detail.insert("exclusive-maximum".to_string(), json_number(value));
    }
    if let Some(value) = bounds.multiple_of {
        detail.insert("multiple-of".to_string(), json_number(value));
    }
    if let Some(value) = bounds.min_length {
        detail.insert("min-length".to_string(), Json::Number(value.into()));
    }
    if let Some(value) = bounds.max_length {
        detail.insert("max-length".to_string(), Json::Number(value.into()));
    }
    if let Some(value) = bounds.min_items {
        detail.insert("min-items".to_string(), Json::Number(value.into()));
    }
    if let Some(value) = bounds.max_items {
        detail.insert("max-items".to_string(), Json::Number(value.into()));
    }
    if bounds.unique_items {
        detail.insert("unique-items".to_string(), Json::Bool(true));
    }
    if let Some(text) = &slot.description {
        detail.insert("description".to_string(), Json::String(text.clone()));
    }
    insert_deprecation(&mut detail, slot.deprecation.as_ref());
    if let Some(enumeration) = slot_enumeration(vocabulary, module, slot) {
        let details = value_details(enumeration);
        if !details.is_empty() {
            detail.insert("value-details".to_string(), Json::Object(details));
        }
    }
    Json::Object(detail)
}

/// The enum an attribute's type names in the module that declares the class.
fn slot_enumeration<'a>(
    vocabulary: &'a Vocabulary,
    module: &str,
    slot: &SlotSchema,
) -> Option<&'a EnumSchema> {
    let type_name = slot.type_name.as_deref()?.trim();
    let type_name = type_name.strip_suffix("[]").unwrap_or(type_name).trim();
    if type_name.is_empty() {
        return None;
    }
    if type_name.contains('.') {
        return vocabulary.enumeration(type_name);
    }
    let schema = vocabulary.module(module)?;
    let path = schema.enum_path_for(type_name)?;
    vocabulary.enumeration(&format!("{module}.{path}"))
}

/// The documented and deprecated values of an enum: the detail entries by
/// value name. Values that declare neither are omitted.
fn value_details(enumeration: &EnumSchema) -> JsonMap<String, Json> {
    let mut details = JsonMap::new();
    for value in &enumeration.values {
        let mut entry = JsonMap::new();
        if let Some(text) = &value.description {
            entry.insert("description".to_string(), Json::String(text.clone()));
        }
        insert_deprecation(&mut entry, value.deprecation.as_ref());
        if !entry.is_empty() {
            details.insert(value.name.clone(), Json::Object(entry));
        }
    }
    details
}

/// The JSON Schema (draft 2020-12) of the class a type value resolves to in
/// the vocabulary, or `None` where the vocabulary declares no such class.
///
/// The schema is an object whose `title` is the type value, whose `properties`
/// carry one entry per slot of the class (`String` → `string`, `Integer` →
/// `integer`, `Number` → `number`, `Boolean` → `boolean`, any other named type
/// → `string`; a collection is an `array` of its item schema; an enumeration is
/// an `enum`; a declared pattern is a `pattern`; a declared default is a
/// `default`) and whose `required` lists the required slots by name. A class
/// or slot that declares documentation or a deprecation carries the JSON
/// Schema `description` and `deprecated` keywords.
pub fn json_schema(vocabulary: &Vocabulary, type_value: &str) -> Option<Json> {
    let class = vocabulary.class(type_value)?;
    let mut schema = JsonMap::new();
    schema.insert(
        "$schema".to_string(),
        Json::String(JSON_SCHEMA_DIALECT.to_string()),
    );
    schema.insert("type".to_string(), Json::String("object".to_string()));
    schema.insert("title".to_string(), Json::String(type_value.to_string()));
    if let Some(description) = &class.description {
        schema.insert("description".to_string(), Json::String(description.clone()));
    }
    if class.deprecation.is_some() {
        schema.insert("deprecated".to_string(), Json::Bool(true));
    }
    let mut properties = JsonMap::new();
    let mut required = Vec::new();
    for (name, slot) in &class.slots {
        properties.insert(name.clone(), slot_json_schema(slot));
        if slot.required {
            required.push(Json::String(name.clone()));
        }
    }
    schema.insert("properties".to_string(), Json::Object(properties));
    schema.insert("required".to_string(), Json::Array(required));
    Some(Json::Object(schema))
}

fn slot_json_schema(slot: &SlotSchema) -> Json {
    let mut scalar = JsonMap::new();
    scalar.insert(
        "type".to_string(),
        Json::String(json_type_name(slot.type_name.as_deref()).to_string()),
    );
    if !slot.values.is_empty() {
        scalar.insert(
            "enum".to_string(),
            Json::Array(slot.values.iter().cloned().map(Json::String).collect()),
        );
    }
    if let Some(pattern) = &slot.pattern {
        scalar.insert("pattern".to_string(), Json::String(pattern.clone()));
    }
    if let Some(constant) = &slot.const_value {
        scalar.insert("const".to_string(), value_to_json(constant));
    }
    let bounds = &slot.bounds;
    if let Some(value) = bounds.minimum {
        scalar.insert("minimum".to_string(), json_number(value));
    }
    if let Some(value) = bounds.maximum {
        scalar.insert("maximum".to_string(), json_number(value));
    }
    if let Some(value) = bounds.exclusive_minimum {
        scalar.insert("exclusiveMinimum".to_string(), json_number(value));
    }
    if let Some(value) = bounds.exclusive_maximum {
        scalar.insert("exclusiveMaximum".to_string(), json_number(value));
    }
    if let Some(value) = bounds.multiple_of {
        scalar.insert("multipleOf".to_string(), json_number(value));
    }
    if let Some(value) = bounds.min_length {
        scalar.insert("minLength".to_string(), Json::Number(value.into()));
    }
    if let Some(value) = bounds.max_length {
        scalar.insert("maxLength".to_string(), Json::Number(value.into()));
    }
    let mut schema = if slot.collection {
        let mut array = JsonMap::new();
        array.insert("type".to_string(), Json::String("array".to_string()));
        array.insert("items".to_string(), Json::Object(scalar));
        if let Some(value) = bounds.min_items {
            array.insert("minItems".to_string(), Json::Number(value.into()));
        }
        if let Some(value) = bounds.max_items {
            array.insert("maxItems".to_string(), Json::Number(value.into()));
        }
        if bounds.unique_items {
            array.insert("uniqueItems".to_string(), Json::Bool(true));
        }
        array
    } else {
        scalar
    };
    if let Some(default) = &slot.default {
        schema.insert("default".to_string(), value_to_json(default));
    }
    if let Some(description) = &slot.description {
        schema.insert("description".to_string(), Json::String(description.clone()));
    }
    if slot.deprecation.is_some() {
        schema.insert("deprecated".to_string(), Json::Bool(true));
    }
    Json::Object(schema)
}

fn json_number(value: f64) -> Json {
    serde_json::Number::from_f64(value)
        .map(Json::Number)
        .unwrap_or(Json::Null)
}

fn json_type_name(type_name: Option<&str>) -> &'static str {
    match type_name.map(str::trim) {
        Some(name) if name.eq_ignore_ascii_case("integer") || name.eq_ignore_ascii_case("int") => {
            "integer"
        }
        Some(name)
            if name.eq_ignore_ascii_case("number")
                || name.eq_ignore_ascii_case("float")
                || name.eq_ignore_ascii_case("decimal") =>
        {
            "number"
        }
        Some(name) if name.eq_ignore_ascii_case("boolean") || name.eq_ignore_ascii_case("bool") => {
            "boolean"
        }
        _ => "string",
    }
}

/// A model value as a JSON value: the projection the model descriptions and
/// their JSON Schema use for declared defaults and other literal values.
///
/// Text, number, boolean, nil, localized values, lists, maps, references and
/// expressions keep the shapes the rest of the engine writes; a quantity is
/// its rendered text and a node its slots object.
pub fn value_to_json(value: &Value) -> Json {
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
                .map(|(locale, text)| (locale.clone(), Json::String(text.clone())))
                .collect(),
        ),
        Value::List(items) => Json::Array(items.iter().map(value_to_json).collect()),
        Value::Map(map) => Json::Object(
            map.iter()
                .map(|(key, value)| (key.clone(), value_to_json(value)))
                .collect(),
        ),
        Value::Reference(id) => Json::String(format!("#{id}")),
        Value::Expression(text) => Json::String(format!("= {text}")),
        Value::Temporal(temporal) => Json::String(temporal.render()),
        Value::Interval(interval) => Json::String(interval.render()),
        Value::Version(version) => Json::String(version.render()),
        Value::Formula(formula) => Json::String(formula.render()),
        Value::Node(node) => Json::Object(
            node.slots
                .iter()
                .map(|(key, value)| (key.clone(), value_to_json(value)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    const MODEL: &str = r#"lml "1.0"

models M {
  class Requirement {
    attribute statement, String { cardinality 1 }
    attribute kind, String { values { general, special } }
    attribute code, String { pattern /^REQ-[0-9]+$/ }
    attribute tags, String { cardinality 0..n }
    attribute note {
      type String
      default = "none"
    }

    mapping key_value {
      map statement to: statement
    }
  }

  class Typed {
    attribute count, Integer
    attribute ratio, Number
    attribute active, Boolean
    attribute label, String
  }
}
"#;

    fn temp_document(source: &str) -> (std::path::PathBuf, crate::core::Document) {
        temp_document_with_model(MODEL, source)
    }

    fn temp_document_with_model(
        model: &str,
        source: &str,
    ) -> (std::path::PathBuf, crate::core::Document) {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-schema-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join("m.selm"), model).expect("the model file is written");
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        (dir, document)
    }

    const DOCUMENTED_MODEL: &str = r#"lml "1.0"

models M {
  /// A documented requirement.
  class Requirement {
    /// The statement text.
    attribute statement, String { cardinality 1 }

    /// The old kind.
    @deprecated: "1.1", replacement: statement
    attribute kind, Obligation
  }

  /// How a requirement binds.
  enum Obligation {
    /// Required.
    value normative
    value informative
  }
}
"#;

    #[test]
    fn documentation_and_deprecation_flow_into_describe_and_json_schema() {
        let (dir, document) =
            temp_document_with_model(DOCUMENTED_MODEL, "use m from \"models/m.selm\"\n");
        let description = describe(&document.vocabulary, "m.requirement");
        assert_eq!(
            description.get("description").and_then(Json::as_str),
            Some("A documented requirement.")
        );
        let details = description
            .get("slot-details")
            .and_then(Json::as_object)
            .expect("the description carries slot details");
        assert_eq!(
            details.get("statement"),
            Some(&serde_json::json!({
                "type": "String",
                "required": true,
                "collection": false,
                "description": "The statement text."
            }))
        );
        assert_eq!(
            details.get("kind"),
            Some(&serde_json::json!({
                "type": "Obligation",
                "required": false,
                "collection": false,
                "values": ["normative", "informative"],
                "description": "The old kind.",
                "deprecated": true,
                "deprecated-version": "1.1",
                "replacement": "statement",
                "value-details": {
                    "normative": {"description": "Required."}
                }
            }))
        );
        let schema = json_schema(&document.vocabulary, "m.requirement")
            .expect("the class resolves in the vocabulary");
        assert_eq!(
            schema.get("description").and_then(Json::as_str),
            Some("A documented requirement.")
        );
        let properties = schema
            .get("properties")
            .and_then(Json::as_object)
            .expect("the schema has properties");
        assert_eq!(
            properties.get("statement"),
            Some(&serde_json::json!({
                "type": "string",
                "description": "The statement text."
            }))
        );
        assert_eq!(
            properties.get("kind"),
            Some(&serde_json::json!({
                "type": "string",
                "enum": ["normative", "informative"],
                "description": "The old kind.",
                "deprecated": true
            }))
        );
        let enumeration = describe(&document.vocabulary, "m.obligation");
        assert_eq!(enumeration.get("enum"), Some(&Json::Bool(true)));
        assert_eq!(
            enumeration.get("description").and_then(Json::as_str),
            Some("How a requirement binds.")
        );
        assert_eq!(
            enumeration.get("values"),
            Some(&serde_json::json!(["normative", "informative"]))
        );
        assert_eq!(
            enumeration.get("value-details"),
            Some(&serde_json::json!({
                "normative": {"description": "Required."}
            }))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_class_projects_to_a_json_schema() {
        let (dir, document) = temp_document("use m from \"models/m.selm\"\n");
        let schema = json_schema(&document.vocabulary, "m.requirement")
            .expect("the class resolves in the vocabulary");
        assert_eq!(
            schema.get("$schema").and_then(Json::as_str),
            Some(JSON_SCHEMA_DIALECT)
        );
        assert_eq!(schema.get("type").and_then(Json::as_str), Some("object"));
        assert_eq!(
            schema.get("title").and_then(Json::as_str),
            Some("m.requirement")
        );
        let properties = schema
            .get("properties")
            .and_then(Json::as_object)
            .expect("the schema has properties");
        assert_eq!(
            properties.get("statement"),
            Some(&serde_json::json!({"type": "string"}))
        );
        assert_eq!(
            properties.get("kind"),
            Some(&serde_json::json!({"type": "string", "enum": ["general", "special"]}))
        );
        assert_eq!(
            properties.get("code"),
            Some(&serde_json::json!({"type": "string", "pattern": "^REQ-[0-9]+$"}))
        );
        assert_eq!(
            properties.get("tags"),
            Some(&serde_json::json!({"type": "array", "items": {"type": "string"}}))
        );
        assert_eq!(
            properties.get("note"),
            Some(&serde_json::json!({"type": "string", "default": "none"}))
        );
        let required = schema
            .get("required")
            .and_then(Json::as_array)
            .expect("the schema lists required slots");
        assert_eq!(required, &vec![Json::String("statement".to_string())]);
        let typed = json_schema(&document.vocabulary, "m.typed")
            .expect("the typed class resolves in the vocabulary");
        let properties = typed
            .get("properties")
            .and_then(Json::as_object)
            .expect("the typed schema has properties");
        assert_eq!(
            properties.get("count"),
            Some(&serde_json::json!({"type": "integer"}))
        );
        assert_eq!(
            properties.get("ratio"),
            Some(&serde_json::json!({"type": "number"}))
        );
        assert_eq!(
            properties.get("active"),
            Some(&serde_json::json!({"type": "boolean"}))
        );
        assert_eq!(
            properties.get("label"),
            Some(&serde_json::json!({"type": "string"}))
        );
        assert!(json_schema(&document.vocabulary, "m.nosuch").is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_class_description_carries_slots_details_mappings_and_class() {
        let (dir, document) = temp_document("use m from \"models/m.selm\"\n");
        let description = describe(&document.vocabulary, "m.requirement");
        assert_eq!(
            description.get("type").and_then(Json::as_str),
            Some("m.requirement")
        );
        assert_eq!(
            description.get("class").and_then(Json::as_str),
            Some("Requirement")
        );
        assert_eq!(description.get("model").and_then(Json::as_str), Some("m"));
        assert_eq!(description.get("abstract"), Some(&Json::Bool(false)));
        let slots = description
            .get("slots")
            .and_then(Json::as_array)
            .expect("the description lists the slots");
        assert!(slots.contains(&Json::String("statement".to_string())));
        let details = description
            .get("slot-details")
            .and_then(Json::as_object)
            .expect("the description carries slot details");
        assert_eq!(
            details.get("statement"),
            Some(&serde_json::json!({
                "type": "String",
                "required": true,
                "collection": false
            }))
        );
        assert_eq!(
            details.get("kind"),
            Some(&serde_json::json!({
                "type": "String",
                "required": false,
                "collection": false,
                "values": ["general", "special"]
            }))
        );
        let mappings = description
            .get("mappings")
            .and_then(Json::as_array)
            .expect("the description carries mappings");
        assert_eq!(mappings.len(), 1);
        assert_eq!(
            mappings[0].get("slot").and_then(Json::as_str),
            Some("statement")
        );
        assert_eq!(
            mappings[0].get("wire").and_then(Json::as_str),
            Some("statement")
        );
        let unknown = describe(&document.vocabulary, "m.nosuch");
        assert!(unknown.get("class").is_none());
        assert_eq!(unknown.get("slots"), Some(&serde_json::json!([])));
        assert_eq!(unknown.get("subtypes"), Some(&serde_json::json!([])));
        std::fs::remove_dir_all(&dir).ok();
    }
}

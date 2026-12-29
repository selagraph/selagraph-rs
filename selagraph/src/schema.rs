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
use crate::lml::{SlotSchema, Vocabulary};

/// The JSON Schema dialect of the projected schema (draft 2020-12).
pub const JSON_SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";

/// The JSON Schema (draft 2020-12) of the class a type value resolves to in
/// the vocabulary, or `None` where the vocabulary declares no such class.
///
/// The schema is an object whose `title` is the type value, whose `properties`
/// carry one entry per slot of the class (`String` → `string`, `Integer` →
/// `integer`, `Number` → `number`, `Boolean` → `boolean`, any other named type
/// → `string`; a collection is an `array` of its item schema; an enumeration is
/// an `enum`; a declared pattern is a `pattern`; a declared default is a
/// `default`) and whose `required` lists the required slots by name.
pub fn json_schema(vocabulary: &Vocabulary, type_value: &str) -> Option<Json> {
    let class = vocabulary.class(type_value)?;
    let mut schema = JsonMap::new();
    schema.insert(
        "$schema".to_string(),
        Json::String(JSON_SCHEMA_DIALECT.to_string()),
    );
    schema.insert("type".to_string(), Json::String("object".to_string()));
    schema.insert("title".to_string(), Json::String(type_value.to_string()));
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
    let mut schema = if slot.collection {
        let mut array = JsonMap::new();
        array.insert("type".to_string(), Json::String("array".to_string()));
        array.insert("items".to_string(), Json::Object(scalar));
        array
    } else {
        scalar
    };
    if let Some(default) = &slot.default {
        schema.insert("default".to_string(), value_to_json(default));
    }
    Json::Object(schema)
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

fn value_to_json(value: &Value) -> Json {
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
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-schema-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join("m.lml"), MODEL).expect("the model file is written");
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        (dir, document)
    }

    #[test]
    fn a_class_projects_to_a_json_schema() {
        let (dir, document) = temp_document("use m from \"models/m.lml\"\n");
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
}

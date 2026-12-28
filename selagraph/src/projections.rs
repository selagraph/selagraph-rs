//! Selagraph projections and flattening.
//!
//! Every output is a projection of the model graph: a projection carries the
//! graph to an output representation — HTML, PDF, SVG, JSON-LD — and a
//! flattening carries it to a flat, configurable format — JSON, YAML, XML,
//! CSV, a text report — according to a declared mapping (Core 0; Extension 3,
//! *Projections and output*).
//!
//! The projector is tracked in selagraph/selagraph#20. Until it lands,
//! `project` reports `SG-Proj` for every target.

use crate::core::{Diagnostic, Document, Node, Value};
use serde_json::{Map as JsonMap, Value as Json};

/// Project a document to a target, as the bytes of the output.
pub fn project(document: &Document, target: &str) -> Result<Vec<u8>, Vec<Diagnostic>> {
    if target == "json" {
        return Ok(to_json(document).into_bytes());
    }
    let _ = document;
    Err(vec![Diagnostic {
        code: "SG-Proj".to_string(),
        path: String::new(),
        slot: None,
        value: Some(target.to_string()),
        message: "the projector is not implemented yet (selagraph/selagraph#20)".to_string(),
    }])
}

/// Serialize a document's graph to JSON: the typed graph — each node its
/// type, id, locale, slots and content.
pub fn to_json(document: &Document) -> String {
    serde_json::to_string(&node_json(&document.root)).unwrap_or_else(|_| "{}".to_string())
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Node;

    #[test]
    fn an_unbuilt_projector_names_its_target() {
        let doc = Document {
            root: Node::new("iso-standard.document"),
            vocabulary: crate::lml::Vocabulary::default(),
        };
        let err = project(&doc, "html").unwrap_err();
        assert_eq!(err[0].code, "SG-Proj");
        assert_eq!(err[0].value.as_deref(), Some("html"));
    }

    #[test]
    fn a_document_projects_to_json() {
        let document =
            crate::parser::parse("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n").unwrap();
        let json = to_json(&document);
        assert!(json.contains("\"type\":\"iso-standard.section.scope\""));
        assert!(json.contains("\"title\":\"Scope\""));
        assert_eq!(project(&document, "json").unwrap(), json.into_bytes());
    }
}

//! Canonical serialization of the model graph.
//!
//! Core II, *Canonical serialization of the graph*: a graph has a canonical
//! serialization, the deterministic form used for hashing, signing, diffing and
//! comparing two graphs.
//!
//! [`canonical`] writes the graph as compact UTF-8 JSON with no insignificant
//! whitespace. Every node is serialized by its type, its `id` and `locale`
//! where present, its slots in the order of its class declaration
//! ([`crate::lml::ClassSchema::slot_order`], remaining slots sorted by name
//! after them) and its content in graph order. Maps are ordered by key. Two
//! graphs that are equal serialize to the same bytes; two documents whose
//! slots were written in a different order serialize to the same bytes.
//!
//! The value encoding is the same as [`crate::projections::to_json`]: a text
//! is a JSON string, a number a JSON number, a quantity its rendered text, a
//! boolean a JSON boolean, nil `null`, a localized value an object of locale
//! to text, a list an array, a map an object, a reference `#id`, an expression
//! `= expr` and a nested node a node object.

use std::collections::BTreeSet;

use crate::core::{Document, Node, Value};
use crate::lml::Vocabulary;

/// The canonical serialization of a document's graph: compact UTF-8 JSON with
/// slots in class declaration order and maps in key order.
///
/// The output has no insignificant whitespace, and equal graphs produce
/// equal bytes.
pub fn canonical(document: &Document) -> String {
    let mut out = String::new();
    write_node(&mut out, &document.root, &document.vocabulary);
    out
}

/// The canonical serialization of one node of a document's graph, in the form
/// [`canonical`] writes it for the root: the identity a provenance manifest
/// records for a component or clause (`selagraph/selagraph-rs#151`).
pub fn canonical_node(node: &Node, vocabulary: &Vocabulary) -> String {
    let mut out = String::new();
    write_node(&mut out, node, vocabulary);
    out
}

fn write_node(out: &mut String, node: &Node, vocabulary: &Vocabulary) {
    out.push_str("{\"type\":");
    write_string(out, &node.type_value);
    if let Some(id) = &node.id {
        out.push_str(",\"id\":");
        write_string(out, id);
    }
    if let Some(locale) = &node.locale {
        out.push_str(",\"locale\":");
        write_string(out, locale);
    }
    out.push_str(",\"slots\":{");
    for (index, slot) in slot_order(node, vocabulary).iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_string(out, slot);
        out.push(':');
        if let Some(value) = node.slots.get(slot) {
            write_value(out, value, vocabulary);
        }
    }
    out.push_str("},\"content\":[");
    for (index, value) in node.content.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        write_value(out, value, vocabulary);
    }
    out.push_str("]}");
}

/// The slots of a node in canonical order: the class's declared slot order for
/// the slots the node carries, then any remaining slot sorted by name.
fn slot_order(node: &Node, vocabulary: &Vocabulary) -> Vec<String> {
    let mut order = Vec::with_capacity(node.slots.len());
    let mut seen = BTreeSet::new();
    if let Some(class) = vocabulary.class(&node.type_value) {
        for slot in &class.slot_order {
            if node.slots.contains_key(slot) && seen.insert(slot.clone()) {
                order.push(slot.clone());
            }
        }
    }
    // `node.slots` is a BTreeMap, so the remaining slots come out by name.
    for slot in node.slots.keys() {
        if seen.insert(slot.clone()) {
            order.push(slot.clone());
        }
    }
    order
}

fn write_value(out: &mut String, value: &Value, vocabulary: &Vocabulary) {
    match value {
        Value::Text(text) => write_string(out, text),
        Value::Number(number) => out.push_str(&number_json(*number)),
        Value::Quantity(quantity) => write_string(out, &quantity.render()),
        Value::Boolean(boolean) => out.push_str(if *boolean { "true" } else { "false" }),
        Value::Nil => out.push_str("null"),
        Value::Localized(map) => {
            out.push('{');
            for (index, (locale, text)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(out, locale);
                out.push(':');
                write_string(out, text);
            }
            out.push('}');
        }
        Value::List(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(out, item, vocabulary);
            }
            out.push(']');
        }
        Value::Map(map) => {
            out.push('{');
            for (index, (key, value)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_string(out, key);
                out.push(':');
                write_value(out, value, vocabulary);
            }
            out.push('}');
        }
        Value::Reference(id) => write_string(out, &format!("#{id}")),
        Value::Expression(text) => write_string(out, &format!("= {text}")),
        Value::Temporal(temporal) => write_string(out, &temporal.render()),
        Value::Interval(interval) => write_string(out, &interval.render()),
        Value::Version(version) => write_string(out, &version.render()),
        Value::Formula(formula) => write_string(out, &formula.render()),
        Value::Node(node) => write_node(out, node, vocabulary),
    }
}

fn write_string(out: &mut String, text: &str) {
    out.push_str(&serde_json::to_string(text).unwrap_or_default());
}

fn number_json(number: f64) -> String {
    serde_json::Number::from_f64(number)
        .map(|number| number.to_string())
        .unwrap_or_else(|| "null".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Value;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn two_documents_with_equal_graphs_have_equal_canonical_bytes() {
        let first = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\nlocale: en\n\nBody.\n",
        )
        .expect("the first document parses");
        let second = crate::parser::parse(
            "~~ Scope\nlocale: en\nid: scope\ntype: iso-standard.section.scope\n\nBody.\n",
        )
        .expect("the second document parses");
        assert_eq!(first, second, "the documents parse to equal graphs");
        let bytes = canonical(&first);
        assert_eq!(bytes, canonical(&second));
    }

    #[test]
    fn slots_follow_the_class_declaration_order() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-canonical-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(
            models.join("m.lml"),
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute second, String\n    attribute first, String\n  }\n}\n",
        )
        .expect("the model file is written");
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nfirst: a\nsecond: b\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let canonical = canonical(&document);
        assert!(
            canonical.contains("\"slots\":{\"second\":\"b\",\"first\":\"a\"}"),
            "{canonical}"
        );
        let second = canonical.find("\"second\"").expect("second is serialized");
        let first = canonical.find("\"first\"").expect("first is serialized");
        assert!(second < first, "second precedes first: {canonical}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn nested_nodes_and_maps_keep_graph_and_key_order_with_no_whitespace() {
        let mut inner = Node::new("demo.inner");
        inner
            .slots
            .insert("b".to_string(), Value::Text("2".to_string()));
        inner
            .slots
            .insert("a".to_string(), Value::Text("1".to_string()));
        let mut map = BTreeMap::new();
        map.insert("b".to_string(), Value::Number(2.0));
        map.insert("a".to_string(), Value::Number(1.0));
        let mut root = Node::new("document");
        root.id = Some("doc".to_string());
        root.locale = Some("en".to_string());
        root.slots.insert("zeta".to_string(), Value::Map(map));
        root.slots
            .insert("alpha".to_string(), Value::Text("x".to_string()));
        root.content = vec![
            Value::Text("first".to_string()),
            Value::Node(Box::new(inner)),
            Value::Text("second".to_string()),
        ];
        let document = Document {
            root,
            vocabulary: Vocabulary::default(),
        };
        let canonical = canonical(&document);
        assert_eq!(
            canonical,
            "{\"type\":\"document\",\"id\":\"doc\",\"locale\":\"en\",\"slots\":{\"alpha\":\"x\",\"zeta\":{\"a\":1.0,\"b\":2.0}},\"content\":[\"first\",{\"type\":\"demo.inner\",\"slots\":{\"a\":\"1\",\"b\":\"2\"},\"content\":[]},\"second\"]}"
        );
        assert!(!canonical.contains('\n'), "no newlines: {canonical}");
        assert!(
            !canonical.contains(": "),
            "no space after a colon: {canonical}"
        );
        assert!(
            !canonical.contains(", "),
            "no space after a comma: {canonical}"
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&canonical).expect("the canonical form is JSON");
        let expected: serde_json::Value =
            serde_json::from_str(&crate::projections::to_json(&document))
                .expect("the JSON projection is JSON");
        assert_eq!(parsed, expected, "the canonical encoding matches to_json");
    }
}

//! The SKOS projection of `glossarist.concept` nodes (Extension 3; R4,
//! *Documents and values*: `glossarist.concept → skos`; Extension 9,
//! *Terminology*).
//!
//! Each `glossarist.concept` node becomes a `skos:Concept` in an RDF/XML
//! `rdf:RDF` graph, in graph order:
//!
//! * a `designation` / `designations` entry becomes a `skos:prefLabel`
//!   (`preferred`), a `skos:altLabel` (`admitted`) or a `skos:hiddenLabel`
//!   (`deprecated`), with the designation's locale as `xml:lang`;
//! * a `definition` becomes `skos:definition`, its `source` a
//!   `dcterms:source`;
//! * `notes` and `examples` become `skos:note` and `skos:example`; `domain`
//!   and `subject` become `dcterms:subject`; `sources` entries become
//!   `dcterms:source`;
//! * a `related` entry becomes `skos:broader`, `skos:narrower` or
//!   `skos:related` (a relation of another kind is `skos:related` with its
//!   kind in `glossarist:kind`).
//!
//! Text and attributes are XML escaped; the output is deterministic.

use crate::core::{Document, Node, Value};

use super::{
    collect_nodes, is_concept_node, node_language, node_text, scalar_text, type_segment,
    xml_attribute, xml_text,
};

/// Project a document's `glossarist.concept` nodes to an RDF/XML SKOS graph.
///
/// Every `glossarist.concept` node of the graph, in graph order, becomes one
/// `skos:Concept`; a document with no concept projects to an empty `rdf:RDF`
/// graph.
pub(crate) fn to_skos(document: &Document) -> String {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    let mut out = String::from(
        "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:skos=\"http://www.w3.org/2004/02/skos/core#\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:glossarist=\"https://www.selagraph.org/ns/glossarist#\">\n",
    );
    for node in nodes {
        if is_concept_node(node) {
            write_concept(&mut out, node);
        }
    }
    out.push_str("</rdf:RDF>\n");
    out
}

fn write_concept(out: &mut String, node: &Node) {
    out.push_str("  <skos:Concept");
    if let Some(id) = &node.id {
        out.push_str(&format!(" rdf:about=\"#{}\"", xml_attribute(id)));
    }
    out.push_str(">\n");
    let language = node_language(node);
    for value in slot_values(node.slots.get("designation"))
        .into_iter()
        .chain(slot_values(node.slots.get("designations")))
    {
        write_designation(out, value, language.as_deref());
    }
    for value in slot_values(node.slots.get("definition")) {
        write_definition(out, value, language.as_deref());
    }
    write_literal(
        out,
        "skos:note",
        node.slots.get("notes"),
        language.as_deref(),
    );
    write_literal(
        out,
        "skos:example",
        node.slots.get("examples"),
        language.as_deref(),
    );
    write_literal(
        out,
        "dcterms:subject",
        node.slots.get("domain"),
        language.as_deref(),
    );
    write_literal(
        out,
        "dcterms:subject",
        node.slots.get("subject"),
        language.as_deref(),
    );
    write_sources(out, node.slots.get("sources"));
    write_related(out, node.slots.get("related"));
    out.push_str("  </skos:Concept>\n");
}

fn slot_values(value: Option<&Value>) -> Vec<&Value> {
    match value {
        None => Vec::new(),
        Some(Value::List(items)) => items.iter().collect(),
        Some(value) => vec![value],
    }
}

fn write_designation(out: &mut String, value: &Value, default_language: Option<&str>) {
    match value {
        Value::List(items) => {
            for item in items {
                write_designation(out, item, default_language);
            }
        }
        Value::Text(text) => {
            write_literal_text(out, "skos:prefLabel", text, default_language);
        }
        Value::Node(node) => {
            let text = node_text(node);
            if text.is_empty() {
                return;
            }
            let language = node_language(node).or_else(|| default_language.map(str::to_string));
            let status = node
                .slots
                .get("status")
                .or_else(|| node.slots.get("normativeStatus"))
                .and_then(scalar_text)
                .unwrap_or_default()
                .to_ascii_lowercase();
            let element = match status.as_str() {
                "admitted" => "skos:altLabel",
                "deprecated" => "skos:hiddenLabel",
                _ => "skos:prefLabel",
            };
            write_literal_text(out, element, &text, language.as_deref());
        }
        _ => {}
    }
}

fn write_definition(out: &mut String, value: &Value, default_language: Option<&str>) {
    match value {
        Value::List(items) => {
            for item in items {
                write_definition(out, item, default_language);
            }
        }
        Value::Text(text) => {
            write_literal_text(out, "skos:definition", text, default_language);
        }
        Value::Node(node) => {
            let text = node_text(node);
            let language = node_language(node).or_else(|| default_language.map(str::to_string));
            if !text.is_empty() {
                write_literal_text(out, "skos:definition", &text, language.as_deref());
            }
            if let Some(source) = node.slots.get("source") {
                write_source(out, source);
            }
        }
        _ => {}
    }
}

fn write_literal(out: &mut String, element: &str, value: Option<&Value>, language: Option<&str>) {
    let Some(value) = value else {
        return;
    };
    match value {
        Value::List(items) => {
            for item in items {
                write_literal(out, element, Some(item), language);
            }
        }
        Value::Localized(map) => {
            for (tag, text) in map {
                write_literal_text(out, element, text, Some(tag.as_str()));
            }
        }
        Value::Text(text) => write_literal_text(out, element, text, language),
        Value::Node(node) => {
            let text = node_text(node);
            let node_language = node_language(node).or_else(|| language.map(str::to_string));
            if !text.is_empty() {
                write_literal_text(out, element, &text, node_language.as_deref());
            }
        }
        Value::Reference(id) => {
            out.push_str(&format!(
                "    <{element} rdf:resource=\"#{}\"/>\n",
                xml_attribute(id)
            ));
        }
        other => {
            if let Some(text) = scalar_text(other) {
                write_literal_text(out, element, &text, language);
            }
        }
    }
}

fn write_literal_text(out: &mut String, element: &str, text: &str, language: Option<&str>) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    match language.map(str::trim).filter(|lang| !lang.is_empty()) {
        Some(language) => out.push_str(&format!(
            "    <{element} xml:lang=\"{}\">{}</{element}>\n",
            xml_attribute(language),
            xml_text(text)
        )),
        None => out.push_str(&format!("    <{element}>{}</{element}>\n", xml_text(text))),
    }
}

fn write_sources(out: &mut String, value: Option<&Value>) {
    for value in slot_values(value) {
        write_source(out, value);
    }
}

fn write_source(out: &mut String, value: &Value) {
    match value {
        Value::List(items) => {
            for item in items {
                write_source(out, item);
            }
        }
        Value::Reference(id) => {
            out.push_str(&format!(
                "    <dcterms:source rdf:resource=\"#{}\"/>\n",
                xml_attribute(id)
            ));
        }
        Value::Text(text) => {
            let text = text.trim();
            if text.is_empty() {
                return;
            }
            if text.starts_with('#') || text.contains("://") {
                out.push_str(&format!(
                    "    <dcterms:source rdf:resource=\"{}\"/>\n",
                    xml_attribute(text)
                ));
            } else {
                write_literal_text(out, "dcterms:source", text, None);
            }
        }
        Value::Node(node) => {
            if let Some(target) = node.slots.get("target").and_then(scalar_text) {
                let target = target.trim();
                if !target.is_empty() {
                    out.push_str(&format!(
                        "    <dcterms:source rdf:resource=\"{}\"/>\n",
                        xml_attribute(target)
                    ));
                    return;
                }
            }
            if let Some(reference) = node.slots.get("ref") {
                write_source(out, reference);
                return;
            }
            if let Some(title) = node.slots.get("title").and_then(scalar_text) {
                write_literal_text(out, "dcterms:source", &title, None);
                return;
            }
            let text = node_text(node);
            if !text.is_empty() {
                write_literal_text(out, "dcterms:source", &text, None);
            }
        }
        other => {
            if let Some(text) = scalar_text(other) {
                write_literal_text(out, "dcterms:source", &text, None);
            }
        }
    }
}

fn write_related(out: &mut String, value: Option<&Value>) {
    for value in slot_values(value) {
        write_relation(out, value);
    }
}

fn write_relation(out: &mut String, value: &Value) {
    match value {
        Value::List(items) => {
            for item in items {
                write_relation(out, item);
            }
        }
        Value::Reference(id) => {
            write_related_property(out, "skos:related", &format!("#{id}"), None);
        }
        Value::Text(text) => {
            let Some(resource) = relation_resource_text(text) else {
                return;
            };
            write_related_property(out, "skos:related", &resource, None);
        }
        Value::Node(node) => {
            let leaf = type_segment(&node.type_value);
            let kind = if leaf == "related" || leaf == "relation" {
                node.slots
                    .get("kind")
                    .or_else(|| node.slots.get("type"))
                    .and_then(scalar_text)
                    .unwrap_or_else(|| "related".to_string())
            } else {
                leaf.to_string()
            };
            let target = node
                .slots
                .get("concept")
                .or_else(|| node.slots.get("target"))
                .and_then(relation_resource)
                .or_else(|| node.id.as_ref().map(|id| format!("#{id}")));
            let Some(target) = target else {
                return;
            };
            let (property, keeps_kind) = relation_property(&kind);
            write_related_property(out, property, &target, keeps_kind.then_some(kind.as_str()));
        }
        _ => {}
    }
}

fn relation_resource(value: &Value) -> Option<String> {
    match value {
        Value::Reference(id) => Some(format!("#{id}")),
        Value::Text(text) => relation_resource_text(text),
        Value::Node(node) => node
            .id
            .as_ref()
            .map(|id| format!("#{id}"))
            .or_else(|| node.slots.get("concept").and_then(relation_resource)),
        _ => None,
    }
}

fn relation_resource_text(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        None
    } else if text.starts_with('#') || text.contains("://") {
        Some(text.to_string())
    } else {
        Some(format!("#{text}"))
    }
}

/// The SKOS property a relation kind maps to and whether the kind is kept as
/// `glossarist:kind` (a relation SKOS does not name).
fn relation_property(kind: &str) -> (&'static str, bool) {
    match kind.trim().to_ascii_lowercase().as_str() {
        "broader" | "broader-than" | "broader-transitive" => ("skos:broader", false),
        "narrower" | "narrower-than" | "narrower-transitive" => ("skos:narrower", false),
        "broad-match" => ("skos:broadMatch", false),
        "narrow-match" => ("skos:narrowMatch", false),
        "exact-match" => ("skos:exactMatch", false),
        "close-match" => ("skos:closeMatch", false),
        "related" | "related-to" | "see-also" | "related-match" => ("skos:related", false),
        _ => ("skos:related", true),
    }
}

fn write_related_property(out: &mut String, property: &str, resource: &str, kind: Option<&str>) {
    let resource = resource.trim();
    if resource.is_empty() {
        return;
    }
    match kind {
        Some(kind) => out.push_str(&format!(
            "    <{property} rdf:resource=\"{}\" glossarist:kind=\"{}\"/>\n",
            xml_attribute(resource),
            xml_attribute(kind)
        )),
        None => out.push_str(&format!(
            "    <{property} rdf:resource=\"{}\"/>\n",
            xml_attribute(resource)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn concept_document(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    #[test]
    fn a_concept_projects_to_skos_labels_definitions_and_relations() {
        let document = concept_document(
            "{\ntype: glossarist.concept\nid: paddy\ndesignation { text: paddy, locale: \"en\", status: preferred }\ndesignation { text: paddy rice, locale: \"en\", status: admitted }\ndesignation { text: unhulled rice, locale: \"en\", status: deprecated }\ndefinition { text: rice in the husk, source: #iso7301 }\nnotes: \"A term\"\nexamples: \"paddy fields\"\nrelated { type: broader, concept: #rice }\nrelated { type: part-of, concept: #grain }\n}\n",
        );
        let skos = to_skos(&document);
        assert!(
            skos.starts_with(
                "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" xmlns:skos=\"http://www.w3.org/2004/02/skos/core#\""
            ),
            "{skos}"
        );
        assert!(
            skos.contains("  <skos:Concept rdf:about=\"#paddy\">"),
            "{skos}"
        );
        assert!(
            skos.contains("    <skos:prefLabel xml:lang=\"en\">paddy</skos:prefLabel>"),
            "{skos}"
        );
        assert!(
            skos.contains("    <skos:altLabel xml:lang=\"en\">paddy rice</skos:altLabel>"),
            "{skos}"
        );
        assert!(
            skos.contains("    <skos:hiddenLabel xml:lang=\"en\">unhulled rice</skos:hiddenLabel>"),
            "{skos}"
        );
        assert!(
            skos.contains("    <skos:definition>rice in the husk</skos:definition>"),
            "{skos}"
        );
        assert!(
            skos.contains("    <dcterms:source rdf:resource=\"#iso7301\"/>"),
            "{skos}"
        );
        assert!(skos.contains("    <skos:note>A term</skos:note>"), "{skos}");
        assert!(
            skos.contains("    <skos:example>paddy fields</skos:example>"),
            "{skos}"
        );
        assert!(
            skos.contains("    <skos:broader rdf:resource=\"#rice\"/>"),
            "{skos}"
        );
        assert!(
            skos.contains(
                "    <skos:related rdf:resource=\"#grain\" glossarist:kind=\"part-of\"/>"
            ),
            "{skos}"
        );
        assert_eq!(to_skos(&document), skos, "SKOS is deterministic");
        assert_eq!(
            crate::projections::project(&document, "skos").unwrap(),
            skos.into_bytes()
        );
    }

    #[test]
    fn skos_escapes_its_text_and_attributes() {
        let document = concept_document(
            "{\ntype: glossarist.concept\nid: a-b\ndefinition { text: \"a < b & c\" }\n}\n",
        );
        let skos = to_skos(&document);
        assert!(skos.contains("rdf:about=\"#a-b\""), "{skos}");
        assert!(
            skos.contains("<skos:definition>a &lt; b &amp; c</skos:definition>"),
            "{skos}"
        );
    }

    #[test]
    fn a_document_without_a_concept_has_an_empty_skos_graph() {
        let document = concept_document("~~ Scope\n\nBody.\n");
        let skos = to_skos(&document);
        assert!(skos.starts_with("<rdf:RDF "), "{skos}");
        assert!(skos.ends_with("</rdf:RDF>\n"), "{skos}");
        assert!(!skos.contains("skos:Concept"), "{skos}");
    }
}

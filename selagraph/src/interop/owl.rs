//! The OWL/Turtle surface (OWL 2 Web Ontology Language in Turtle;
//! Extension 2, *Document surfaces*; R4, *Documents and values*).
//!
//! [`parse`] reads an OWL 2 ontology in Turtle — the `owl:Ontology` header,
//! `owl:Class` declarations with `rdfs:label`, `rdfs:comment` and
//! `rdfs:subClassOf`, `owl:ObjectProperty`, `owl:DatatypeProperty` and
//! `owl:AnnotationProperty` declarations with `rdfs:domain`, `rdfs:range` and
//! `rdfs:subPropertyOf`, and `owl:NamedIndividual` resources — into an
//! `owl.ontology` document carrying `owl.prefix`, `owl.class`,
//! `owl.object-property`, `owl.datatype-property`, `owl.annotation-property`
//! and `owl.named-individual` nodes.
//!
//! [`write()`] projects an `owl.ontology` document back to equivalent Turtle,
//! and projects any other model graph to an OWL 2 ontology generated from its
//! loaded model classes and slots (or, where the document loads no model,
//! from the types and slots its graph uses): classes become `owl:Class`
//! resources, slots become `owl:ObjectProperty` (a class-valued slot) or
//! `owl:DatatypeProperty` (a scalar slot) with `rdfs:domain`, `rdfs:range`
//! and `rdfs:label`, and a superclass becomes `rdfs:subClassOf`.
//!
//! Survives a round trip of an `owl.ontology`: prefixes, the ontology IRI,
//! classes (IRI, label, comment, superclass), properties (IRI, kind, label,
//! comment, domain, range, superproperty) and named individuals (IRI, type,
//! label). For a generic model graph the class/property structure survives;
//! instance content is reported as a loss at `document`, and constraints OWL
//! 2 does not express here (a derived slot expression, enumerated values, a
//! required cardinality, a pattern, a named instance) are reported at their
//! path.

use crate::core::{child_path, Document, Node, Value};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline;
use crate::interop::support::slot_text;
use crate::interop::turtle::{Graph, Literal, NodeId, RdfValue, OWL, RDF, RDFS, XSD};
use crate::interop::vocab::{
    class_for_type_name, instance_types, model_classes, slot_multivalued, type_iri, xsd_datatype,
    DEFAULT_NAMESPACE,
};
use crate::projections::Loss;

// --- import -----------------------------------------------------------------

/// Read an OWL 2 ontology in Turtle into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    let graph = Graph::parse(source)?;
    if graph.is_empty() {
        return Err("the OWL ontology graph is empty".to_string());
    }
    let mut doc = SurfaceDoc {
        root_type: Some("owl.ontology".to_string()),
        ..SurfaceDoc::default()
    };
    let ontology_type = format!("{OWL}Ontology");
    let ontology_subject = graph.subjects_with_type(&ontology_type).into_iter().next();
    let ontology = ontology_subject
        .as_ref()
        .map(|node| node.text())
        .unwrap_or_else(|| "https://www.selagraph.org/ns/selagraph".to_string());
    doc.root_slots
        .push(("iri".to_string(), inline::quote_sel_string(&ontology)));
    if let Some(subject) = &ontology_subject {
        for (predicate, slot) in [
            (format!("{RDFS}label"), "label"),
            (format!("{RDFS}comment"), "comment"),
        ] {
            for value in graph.objects(subject, &predicate) {
                doc.root_slots.push((slot.to_string(), value_slot(value)));
            }
        }
    }
    for (prefix, iri) in &graph.prefixes {
        doc.blocks.push(Block::Typed {
            type_value: "owl.prefix".to_string(),
            id: None,
            title: Some(prefix.clone()),
            slots: vec![("iri".to_string(), inline::quote_sel_string(iri))],
            blocks: Vec::new(),
        });
    }
    let mut mapped: Vec<(NodeId, Vec<String>)> = Vec::new();
    let mut handled: Vec<NodeId> = Vec::new();
    handled.extend(graph.subjects_with_type(&ontology_type));
    let class_types = [format!("{OWL}Class"), format!("{RDFS}Class")];
    let mut classes = Vec::new();
    for class_type in &class_types {
        for subject in graph.subjects_with_type(class_type) {
            if !classes.contains(&subject) {
                classes.push(subject);
            }
        }
    }
    for subject in classes {
        handled.push(subject.clone());
        let short = short_name(&subject);
        let mut slots = vec![("iri".to_string(), inline::quote_sel_string(&subject.text()))];
        let mut consumed = vec![format!("{RDF}type")];
        for (predicate, slot_name) in [
            (format!("{RDFS}label"), "label"),
            (format!("{RDFS}comment"), "comment"),
            (format!("{RDFS}subClassOf"), "sub-class-of"),
            (format!("{OWL}equivalentClass"), "equivalent-class"),
        ] {
            for value in graph.objects(&subject, &predicate) {
                slots.push((slot_name.to_string(), value_slot(value)));
            }
            consumed.push(predicate);
        }
        mapped.push((subject.clone(), consumed));
        doc.blocks.push(Block::Typed {
            type_value: "owl.class".to_string(),
            id: None,
            title: Some(inline::quote_sel_string(&short)),
            slots,
            blocks: Vec::new(),
        });
    }
    for (owl_type, block_type) in [
        (format!("{OWL}ObjectProperty"), "owl.object-property"),
        (format!("{OWL}DatatypeProperty"), "owl.datatype-property"),
        (
            format!("{OWL}AnnotationProperty"),
            "owl.annotation-property",
        ),
    ] {
        for subject in graph.subjects_with_type(&owl_type) {
            if handled.contains(&subject) {
                continue;
            }
            handled.push(subject.clone());
            let short = short_name(&subject);
            let mut slots = vec![("iri".to_string(), inline::quote_sel_string(&subject.text()))];
            let mut consumed = vec![format!("{RDF}type")];
            for (predicate, slot_name) in [
                (format!("{RDFS}label"), "label"),
                (format!("{RDFS}comment"), "comment"),
                (format!("{RDFS}domain"), "domain"),
                (format!("{RDFS}range"), "range"),
                (format!("{RDFS}subPropertyOf"), "sub-property-of"),
                (format!("{OWL}inverseOf"), "inverse-of"),
            ] {
                for value in graph.objects(&subject, &predicate) {
                    slots.push((slot_name.to_string(), value_slot(value)));
                }
                consumed.push(predicate);
            }
            mapped.push((subject.clone(), consumed));
            doc.blocks.push(Block::Typed {
                type_value: block_type.to_string(),
                id: None,
                title: Some(inline::quote_sel_string(&short)),
                slots,
                blocks: Vec::new(),
            });
        }
    }
    let individual_type = format!("{OWL}NamedIndividual");
    for subject in graph.subjects_with_type(&individual_type) {
        if handled.contains(&subject) {
            continue;
        }
        handled.push(subject.clone());
        let short = short_name(&subject);
        let mut slots = vec![("iri".to_string(), inline::quote_sel_string(&subject.text()))];
        let mut consumed = Vec::new();
        for triple in &graph.triples {
            if triple.subject != subject {
                continue;
            }
            if triple.predicate == format!("{RDF}type") {
                consumed.push(triple.predicate.clone());
                if let Some(iri) = triple.object.iri() {
                    if iri == individual_type {
                        continue;
                    }
                    slots.push(("rdf-type".to_string(), inline::quote_sel_string(iri)));
                }
            } else if triple.predicate == format!("{RDFS}label") {
                slots.push(("label".to_string(), value_slot(&triple.object)));
                consumed.push(triple.predicate.clone());
            }
        }
        mapped.push((subject.clone(), consumed));
        doc.blocks.push(Block::Typed {
            type_value: "owl.named-individual".to_string(),
            id: None,
            title: Some(inline::quote_sel_string(&short)),
            slots,
            blocks: Vec::new(),
        });
    }
    // Report triples whose subject or predicate has no OWL mapping.
    for triple in &graph.triples {
        if triple.subject == NodeId::Iri(ontology.clone())
            || graph
                .subjects_with_type(&ontology_type)
                .contains(&triple.subject)
        {
            let known_ontology_predicates = [
                format!("{RDF}type"),
                format!("{RDFS}label"),
                format!("{RDFS}comment"),
            ];
            if !known_ontology_predicates.contains(&triple.predicate) {
                doc.losses.push(Loss {
                    path: "owl.ontology".to_string(),
                    reason: format!(
                        "the ontology predicate `{}` has no owl.ontology slot; it is not carried",
                        triple.predicate
                    ),
                });
            }
            continue;
        }
        if let Some((_, consumed)) = mapped
            .iter()
            .find(|(subject, _)| subject == &triple.subject)
        {
            if !consumed.contains(&triple.predicate) {
                doc.losses.push(Loss {
                    path: format!("owl.{}", short_name(&triple.subject)),
                    reason: format!(
                        "the OWL predicate `{}` has no slot; it is not carried",
                        triple.predicate
                    ),
                });
            }
        } else {
            doc.losses.push(Loss {
                path: format!("owl.{}", short_name(&triple.subject)),
                reason: format!(
                    "the triple `{} {}` has no OWL surface mapping; it is not carried",
                    triple.subject.text(),
                    triple.predicate
                ),
            });
        }
    }
    Ok(doc)
}

fn short_name(node: &NodeId) -> String {
    match node {
        NodeId::Blank(label) => format!("_{label}"),
        NodeId::Iri(iri) => {
            let trimmed = iri.trim_end_matches(['/', '#']);
            trimmed
                .rsplit(['#', '/'])
                .next()
                .filter(|part| !part.is_empty())
                .unwrap_or(iri)
                .to_string()
        }
    }
}

fn value_slot(value: &RdfValue) -> String {
    inline::quote_sel_string(&value.text())
}

// --- export -----------------------------------------------------------------

/// Project a model graph to an OWL 2 ontology in Turtle with its loss report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    if document.root.type_value == "owl.ontology" {
        write_ontology_document(document)
    } else {
        write_generated_ontology(document)
    }
}

fn write_ontology_document(document: &Document) -> (String, Vec<Loss>) {
    let mut graph = Graph::new();
    graph.add_prefix("owl", OWL);
    graph.add_prefix("rdf", RDF);
    graph.add_prefix("rdfs", RDFS);
    graph.add_prefix("xsd", XSD);
    let mut losses = Vec::new();
    let ontology_iri = slot_text(&document.root, "iri")
        .unwrap_or_else(|| "https://www.selagraph.org/ns/selagraph".to_string());
    let ontology = NodeId::Iri(ontology_iri);
    graph.add_iri(&ontology, &format!("{RDF}type"), &format!("{OWL}Ontology"));
    for (slot, predicate) in [
        ("label", format!("{RDFS}label")),
        ("comment", format!("{RDFS}comment")),
    ] {
        if let Some(text) = slot_text(&document.root, slot) {
            if !text.trim().is_empty() {
                graph.add_literal(&ontology, &predicate, Literal::new(text.trim()));
            }
        }
    }
    for slot in document.root.slots.keys() {
        if !matches!(
            slot.as_str(),
            "iri" | "label" | "comment" | "title" | "meta"
        ) {
            losses.push(Loss {
                path: format!("document.{slot}"),
                reason: format!("the owl.ontology slot `{slot}` is not carried"),
            });
        }
    }
    for value in &document.root.content {
        let Value::Node(node) = value else {
            continue;
        };
        let path = child_path("document", node);
        match node.type_value.as_str() {
            "owl.prefix" => {
                let prefix = node
                    .slots
                    .get("title")
                    .and_then(|value| match value {
                        Value::Text(text) => Some(text.clone()),
                        _ => None,
                    })
                    .or_else(|| node.id.clone())
                    .unwrap_or_default();
                if let Some(iri) = slot_text(node, "iri") {
                    graph.add_prefix(&prefix, &iri);
                }
            }
            "owl.class" => {
                let Some(iri) = slot_text(node, "iri") else {
                    continue;
                };
                let subject = NodeId::Iri(iri);
                graph.add_iri(&subject, &format!("{RDF}type"), &format!("{OWL}Class"));
                write_label_comment_domain(&mut graph, &subject, node, &mut losses, &path);
                for (slot, value) in &node.slots {
                    match slot.as_str() {
                        "iri" | "title" | "label" | "comment" => {}
                        "sub-class-of" | "equivalent-class" => {
                            if let Some(text) = scalar(value) {
                                let predicate = if slot == "sub-class-of" {
                                    format!("{RDFS}subClassOf")
                                } else {
                                    format!("{OWL}equivalentClass")
                                };
                                graph.add_iri(&subject, &predicate, &text);
                            }
                        }
                        other => losses.push(Loss {
                            path: format!("{path}.{other}"),
                            reason: format!("the owl.class slot `{other}` has no OWL predicate"),
                        }),
                    }
                }
            }
            "owl.object-property" | "owl.datatype-property" | "owl.annotation-property" => {
                let Some(iri) = slot_text(node, "iri") else {
                    continue;
                };
                let subject = NodeId::Iri(iri);
                let property_type = match node.type_value.as_str() {
                    "owl.object-property" => format!("{OWL}ObjectProperty"),
                    "owl.datatype-property" => format!("{OWL}DatatypeProperty"),
                    _ => format!("{OWL}AnnotationProperty"),
                };
                graph.add_iri(&subject, &format!("{RDF}type"), &property_type);
                write_label_comment_domain(&mut graph, &subject, node, &mut losses, &path);
                for (slot, value) in &node.slots {
                    match slot.as_str() {
                        "iri" | "title" | "label" | "comment" => {}
                        "domain" => {
                            if let Some(text) = scalar(value) {
                                graph.add_iri(&subject, &format!("{RDFS}domain"), &text);
                            }
                        }
                        "range" => {
                            if let Some(text) = scalar(value) {
                                graph.add_iri(&subject, &format!("{RDFS}range"), &text);
                            }
                        }
                        "sub-property-of" => {
                            if let Some(text) = scalar(value) {
                                graph.add_iri(&subject, &format!("{RDFS}subPropertyOf"), &text);
                            }
                        }
                        "inverse-of" => {
                            if let Some(text) = scalar(value) {
                                graph.add_iri(&subject, &format!("{OWL}inverseOf"), &text);
                            }
                        }
                        other => losses.push(Loss {
                            path: format!("{path}.{other}"),
                            reason: format!(
                                "the property slot `{other}` has no OWL predicate"
                            ),
                        }),
                    }
                }
            }
            "owl.named-individual" => {
                let Some(iri) = slot_text(node, "iri") else {
                    continue;
                };
                let subject = NodeId::Iri(iri);
                graph.add_iri(
                    &subject,
                    &format!("{RDF}type"),
                    &format!("{OWL}NamedIndividual"),
                );
                for (slot, value) in &node.slots {
                    match slot.as_str() {
                        "iri" | "title" => {}
                        "rdf-type" => {
                            if let Some(text) = scalar(value) {
                                graph.add_iri(&subject, &format!("{RDF}type"), &text);
                            }
                        }
                        "label" => {
                            if let Some(text) = scalar(value) {
                                graph.add_literal(
                                    &subject,
                                    &format!("{RDFS}label"),
                                    Literal::new(text),
                                );
                            }
                        }
                        other => losses.push(Loss {
                            path: format!("{path}.{other}"),
                            reason: format!(
                                "the named-individual slot `{other}` has no OWL predicate"
                            ),
                        }),
                    }
                }
            }
            other => losses.push(Loss {
                path,
                reason: format!(
                    "an owl.ontology carries owl.prefix, owl.class, owl.*-property and owl.named-individual nodes; `{other}` is not carried"
                ),
            }),
        }
    }
    (graph.serialize(), losses)
}

fn write_label_comment_domain(
    graph: &mut Graph,
    subject: &NodeId,
    node: &Node,
    losses: &mut Vec<Loss>,
    path: &str,
) {
    for (slot, predicate) in [
        ("label", format!("{RDFS}label")),
        ("comment", format!("{RDFS}comment")),
    ] {
        if let Some(value) = node.slots.get(slot) {
            match value {
                Value::List(items) => {
                    for item in items {
                        if let Some(text) = scalar(item) {
                            graph.add_literal(subject, &predicate, Literal::new(text));
                        }
                    }
                }
                other => {
                    if let Some(text) = scalar(other) {
                        graph.add_literal(subject, &predicate, Literal::new(text));
                    }
                }
            }
        }
    }
    let _ = (losses, path);
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.trim().to_string()).filter(|text| !text.is_empty()),
        Value::Number(number) => Some(if number.fract() == 0.0 {
            format!("{}", *number as i64)
        } else {
            format!("{number}")
        }),
        Value::Boolean(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn write_generated_ontology(document: &Document) -> (String, Vec<Loss>) {
    let mut graph = Graph::new();
    graph.add_prefix("owl", OWL);
    graph.add_prefix("rdf", RDF);
    graph.add_prefix("rdfs", RDFS);
    graph.add_prefix("xsd", XSD);
    let mut losses = Vec::new();
    let mut prefix_serial = 0usize;
    let mut ensure_prefix = |graph: &mut Graph, iri: &str| {
        let base = iri
            .rsplit_once('#')
            .map(|(base, _)| format!("{base}#"))
            .unwrap_or_else(|| iri.to_string());
        if graph.prefixes.values().any(|uri| uri == &base) {
            return;
        }
        prefix_serial += 1;
        graph.add_prefix(&format!("ns{prefix_serial}"), &base);
    };
    let ontology_iri = slot_text(&document.root, "ontology-iri")
        .unwrap_or_else(|| "https://www.selagraph.org/ns/selagraph".to_string());
    let ontology = NodeId::Iri(ontology_iri.clone());
    graph.add_iri(&ontology, &format!("{RDF}type"), &format!("{OWL}Ontology"));
    ensure_prefix(&mut graph, &ontology_iri);
    if let Some(title) = slot_text(&document.root, "title") {
        if !title.trim().is_empty() {
            graph.add_literal(
                &ontology,
                &format!("{RDFS}label"),
                Literal::new(title.trim()),
            );
        }
    }
    let classes = model_classes(document);
    if !classes.is_empty() {
        for (module, class) in &classes {
            let class_iri = type_iri(document, &class.type_value);
            ensure_prefix(&mut graph, &class_iri);
            let subject = NodeId::Iri(class_iri.clone());
            graph.add_iri(&subject, &format!("{RDF}type"), &format!("{OWL}Class"));
            graph.add_literal(
                &subject,
                &format!("{RDFS}label"),
                Literal::new(class.name.clone()),
            );
            if let Some(description) = &class.description {
                if !description.trim().is_empty() {
                    graph.add_literal(
                        &subject,
                        &format!("{RDFS}comment"),
                        Literal::new(description.trim()),
                    );
                }
            }
            if let Some(parent) = &class.parent {
                let parent_iri = if parent.contains('.') {
                    type_iri(document, parent)
                } else {
                    type_iri(document, &format!("{}.{parent}", module.name))
                };
                ensure_prefix(&mut graph, &parent_iri);
                graph.add_iri(&subject, &format!("{RDFS}subClassOf"), &parent_iri);
            }
            let slot_names: Vec<String> = if class.slot_order.is_empty() {
                class.slots.keys().cloned().collect()
            } else {
                class.slot_order.clone()
            };
            for slot_name in slot_names {
                let Some(slot) = class.slots.get(&slot_name) else {
                    continue;
                };
                let property_iri =
                    crate::interop::vocab::slot_iri(document, &class.type_value, &slot.name);
                ensure_prefix(&mut graph, &property_iri);
                let property = NodeId::Iri(property_iri);
                let target_class = class_for_type_name(document, slot.type_name.as_deref());
                if let Some(target) = target_class {
                    graph.add_iri(
                        &property,
                        &format!("{RDF}type"),
                        &format!("{OWL}ObjectProperty"),
                    );
                    let range_iri = type_iri(document, &target.type_value);
                    ensure_prefix(&mut graph, &range_iri);
                    graph.add_iri(&property, &format!("{RDFS}range"), &range_iri);
                } else {
                    graph.add_iri(
                        &property,
                        &format!("{RDF}type"),
                        &format!("{OWL}DatatypeProperty"),
                    );
                    let range = xsd_datatype(slot.type_name.as_deref());
                    if range.starts_with("http://www.w3.org/2001/XMLSchema#") {
                        graph.add_iri(&property, &format!("{RDFS}range"), &range);
                    } else {
                        losses.push(Loss {
                            path: format!("owl.{}.{}", class.type_value, slot.name),
                            reason: format!(
                                "the slot type `{}` is not a loaded class or XML Schema datatype; no rdfs:range is written",
                                slot.type_name.as_deref().unwrap_or("String")
                            ),
                        });
                    }
                }
                graph.add_iri(&property, &format!("{RDFS}domain"), &class_iri);
                graph.add_literal(
                    &property,
                    &format!("{RDFS}label"),
                    Literal::new(slot.name.clone()),
                );
                if let Some(description) = &slot.description {
                    if !description.trim().is_empty() {
                        graph.add_literal(
                            &property,
                            &format!("{RDFS}comment"),
                            Literal::new(description.trim()),
                        );
                    }
                }
                if slot.derive.is_some() {
                    losses.push(Loss {
                        path: format!("owl.{}.{}", class.type_value, slot.name),
                        reason:
                            "the derived slot expression is not expressible in this OWL 2 ontology"
                                .to_string(),
                    });
                }
                if !slot.values.is_empty() {
                    losses.push(Loss {
                        path: format!("owl.{}.{}", class.type_value, slot.name),
                        reason:
                            "the enumerated slot values are not emitted as an OWL 2 restriction"
                                .to_string(),
                    });
                }
                if slot.required {
                    losses.push(Loss {
                        path: format!("owl.{}.{}", class.type_value, slot.name),
                        reason: "the required cardinality is not emitted as an OWL 2 restriction"
                            .to_string(),
                    });
                }
                if slot_multivalued(slot) {
                    losses.push(Loss {
                        path: format!("owl.{}.{}", class.type_value, slot.name),
                        reason: "the collection cardinality is not emitted as an OWL 2 restriction"
                            .to_string(),
                    });
                }
                if slot.pattern.is_some() {
                    losses.push(Loss {
                        path: format!("owl.{}.{}", class.type_value, slot.name),
                        reason: "the pattern constraint is not expressible in this OWL 2 ontology"
                            .to_string(),
                    });
                }
                if !class.instances.is_empty() {
                    losses.push(Loss {
                        path: format!("owl.{}", class.type_value),
                        reason: format!(
                            "the {} named instances are not emitted as owl:NamedIndividual resources",
                            class.instances.len()
                        ),
                    });
                }
            }
        }
    } else {
        for (type_value, info) in instance_types(document) {
            let class_iri = type_iri(document, &type_value);
            ensure_prefix(&mut graph, &class_iri);
            let subject = NodeId::Iri(class_iri.clone());
            graph.add_iri(&subject, &format!("{RDF}type"), &format!("{OWL}Class"));
            graph.add_literal(
                &subject,
                &format!("{RDFS}label"),
                Literal::new(type_value.clone()),
            );
            for slot in &info.slots {
                let property_iri = crate::interop::vocab::slot_iri(document, &type_value, slot);
                ensure_prefix(&mut graph, &property_iri);
                let property = NodeId::Iri(property_iri);
                graph.add_iri(
                    &property,
                    &format!("{RDF}type"),
                    &format!("{OWL}DatatypeProperty"),
                );
                graph.add_iri(&property, &format!("{RDFS}domain"), &class_iri);
                graph.add_literal(
                    &property,
                    &format!("{RDFS}label"),
                    Literal::new(slot.clone()),
                );
            }
        }
    }
    emit_individuals(document, &mut graph, &mut ensure_prefix, &mut losses);
    (graph.serialize(), losses)
}

/// A document node with the IRI its OWL individual takes.
struct OwlIndividual<'a> {
    node: &'a Node,
    iri: String,
    path: String,
}

/// Collect the document's nodes in document order with deterministic
/// individual IRIs: a node identifier that is already an IRI is used as is;
/// any other identifier and an anonymous node take an IRI under the
/// Selagraph namespace or a generated `urn:selagraph:instance:` IRI.
fn collect_individuals<'a>(
    node: &'a Node,
    path: &str,
    counter: &mut usize,
    used: &mut std::collections::BTreeSet<String>,
    out: &mut Vec<OwlIndividual<'a>>,
) {
    let base = match node.id.as_deref() {
        Some(id)
            if id.starts_with("http://")
                || id.starts_with("https://")
                || id.starts_with("urn:") =>
        {
            id.to_string()
        }
        Some(id) => format!("{DEFAULT_NAMESPACE}selagraph#{id}"),
        None => {
            *counter += 1;
            format!("urn:selagraph:instance:{counter}")
        }
    };
    let mut iri = base.clone();
    let mut serial = 1usize;
    while !used.insert(iri.clone()) {
        serial += 1;
        iri = format!("{base}-{serial}");
    }
    out.push(OwlIndividual {
        node,
        iri,
        path: path.to_string(),
    });
    for value in node.slots.values() {
        collect_individuals_value(value, path, counter, used, out);
    }
    for value in &node.content {
        collect_individuals_value(value, path, counter, used, out);
    }
}

fn collect_individuals_value<'a>(
    value: &'a Value,
    path: &str,
    counter: &mut usize,
    used: &mut std::collections::BTreeSet<String>,
    out: &mut Vec<OwlIndividual<'a>>,
) {
    match value {
        Value::Node(child) => {
            let child_path = child_path(path, child);
            collect_individuals(child, &child_path, counter, used, out);
        }
        Value::List(items) => {
            for item in items {
                collect_individuals_value(item, path, counter, used, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_individuals_value(item, path, counter, used, out);
            }
        }
        _ => {}
    }
}

fn value_literal(value: &Value) -> Option<Literal> {
    match value {
        Value::Text(text) => Some(Literal::new(text.clone())),
        Value::Number(number) => Some(Literal::new(format!("{number}"))),
        Value::Boolean(flag) => Some(Literal::new(flag.to_string())),
        Value::Quantity(quantity) => Some(Literal::new(quantity.render())),
        Value::Temporal(temporal) => Some(Literal::new(temporal.render())),
        Value::Version(version) => Some(Literal::new(version.render())),
        Value::Formula(formula) => Some(Literal::new(formula.render())),
        Value::Localized(map) => Some(Literal::new(
            map.values().next().cloned().unwrap_or_default(),
        )),
        _ => None,
    }
}

fn emit_individuals(
    document: &Document,
    graph: &mut Graph,
    ensure_prefix: &mut impl FnMut(&mut Graph, &str),
    losses: &mut Vec<Loss>,
) {
    let mut nodes = Vec::new();
    let mut counter = 0usize;
    let mut used = std::collections::BTreeSet::new();
    collect_individuals(
        &document.root,
        "document",
        &mut counter,
        &mut used,
        &mut nodes,
    );
    let mut containment = false;
    for individual in &nodes {
        let node = individual.node;
        let subject = NodeId::Iri(individual.iri.clone());
        let class_iri = type_iri(document, &node.type_value);
        ensure_prefix(graph, &class_iri);
        graph.add_iri(&subject, &format!("{RDF}type"), &class_iri);
        graph.add_iri(
            &subject,
            &format!("{RDF}type"),
            &format!("{OWL}NamedIndividual"),
        );
        let label = slot_text(node, "title")
            .filter(|text| !text.trim().is_empty())
            .or_else(|| node.id.clone());
        if let Some(label) = label {
            graph.add_literal(
                &subject,
                &format!("{RDFS}label"),
                Literal::new(label.trim()),
            );
        }
        for (slot, value) in &node.slots {
            if matches!(
                slot.as_str(),
                "depth" | "meta" | "title" | "prefixes" | "locale" | "id" | "output"
            ) {
                continue;
            }
            let predicate = crate::interop::vocab::slot_iri(document, &node.type_value, slot);
            ensure_prefix(graph, &predicate);
            let mut values: Vec<&Value> = Vec::new();
            match value {
                Value::List(items) => values.extend(items.iter()),
                Value::Map(map) => values.extend(map.values()),
                Value::Nil => {}
                other => values.push(other),
            }
            for item in values {
                match item {
                    Value::Node(child) => {
                        if let Some(target) = nodes
                            .iter()
                            .find(|candidate| std::ptr::eq(candidate.node, child.as_ref()))
                        {
                            graph.add_iri(&subject, &predicate, &target.iri);
                        } else {
                            losses.push(Loss {
                                path: format!("{}.{slot}", individual.path),
                                reason: format!(
                                    "the slot `{slot}` names a node outside the document graph; it is not emitted as an OWL property assertion"
                                ),
                            });
                        }
                    }
                    Value::Expression(expression) => {
                        losses.push(Loss {
                            path: format!("{}.{slot}", individual.path),
                            reason: format!(
                                "the expression `= {expression}` is not emitted as an OWL property assertion"
                            ),
                        });
                    }
                    Value::Reference(reference) => {
                        losses.push(Loss {
                            path: format!("{}.{slot}", individual.path),
                            reason: format!(
                                "the reference `#{reference}` is not emitted as an OWL property assertion"
                            ),
                        });
                    }
                    other => {
                        if let Some(literal) = value_literal(other) {
                            graph.add_literal(&subject, &predicate, literal);
                        }
                    }
                }
            }
        }
        for value in &node.content {
            match value {
                Value::Node(_) => containment = true,
                Value::Text(text) if !text.trim().is_empty() => {
                    emit_text_assertion(graph, &subject, text, ensure_prefix);
                }
                Value::List(items) => {
                    for item in items {
                        if let Value::Node(_) = item {
                            containment = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    if containment {
        losses.push(Loss {
            path: "document".to_string(),
            reason: "instance content is emitted as owl:NamedIndividual resources with their type and slot assertions; document containment (the parent/child structure) is not expressed as an OWL property"
                .to_string(),
        });
    } else {
        losses.push(Loss {
            path: "document".to_string(),
            reason: "instance content is emitted as owl:NamedIndividual resources with their type and slot assertions"
                .to_string(),
        });
    }
}

/// Attach a block's text content to its individual as an `rdfs:comment`
/// literal; block containment is still not expressed as an OWL property.
fn emit_text_assertion(
    graph: &mut Graph,
    subject: &NodeId,
    text: &str,
    ensure_prefix: &mut impl FnMut(&mut Graph, &str),
) {
    let comment = format!("{RDFS}comment");
    ensure_prefix(graph, &comment);
    graph.add_literal(subject, &comment, Literal::new(text.trim()));
}

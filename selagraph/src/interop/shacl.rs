//! The SHACL 1.2 surface (W3C Shapes Constraint Language 1.2; Extension 2,
//! *Document surfaces*; R4, *Documents and values*).
//!
//! [`parse`] reads a SHACL shapes graph in Turtle — prefixes, `sh:NodeShape`
//! resources, their `sh:targetClass`, `sh:name`, `sh:description`,
//! `sh:severity` and their `sh:property` shapes (`sh:path`, `sh:name`,
//! `sh:description`, `sh:datatype`, `sh:class`, `sh:nodeKind`,
//! `sh:minCount`, `sh:maxCount`, `sh:pattern`, `sh:in`) — into a
//! `shacl.shapes-graph` document carrying `shacl.prefix`,
//! `shacl.node-shape` and `shacl.property-shape` nodes.
//!
//! [`write`] projects a `shacl.shapes-graph` document back to equivalent
//! Turtle, and projects any other model graph to SHACL 1.2 shapes generated
//! from its loaded model classes and slots (or, where the document loads no
//! model, from the types and slots its graph uses): one `sh:NodeShape` per
//! type, `sh:targetClass`, and one property shape per slot with `sh:path`,
//! `sh:name`, `sh:datatype` or `sh:class`, `sh:minCount`/`sh:maxCount`,
//! `sh:pattern` and `sh:in`.
//!
//! Survives a round trip of a `shacl.shapes-graph`: prefixes, node shapes,
//! target classes, names and descriptions, severity, and every property shape
//! constraint listed above, with its order. For a generic model graph, the
//! type/slot structure survives as shapes; instance content is not emitted and
//! is reported as a loss at `document`; constraints SHACL 1.2 cannot express
//! (a derived slot expression, a named instance, an unmodelled predicate on a
//! shape) are reported at their path.

use crate::core::{child_path, Document, Value};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline;
use crate::interop::support::slot_text;
use crate::interop::turtle::{Graph, Literal, NodeId, RdfValue, RDF, SH, XSD};
use crate::interop::vocab::{
    class_for_type_name, instance_types, model_classes, slot_iri, slot_multivalued, type_iri,
    xsd_datatype,
};
use crate::projections::Loss;

/// Read a SHACL 1.2 shapes graph in Turtle into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    let graph = Graph::parse(source)?;
    if graph.is_empty() {
        return Err("the SHACL shapes graph is empty".to_string());
    }
    let mut doc = SurfaceDoc::default();
    doc.root_type = Some("shacl.shapes-graph".to_string());
    doc.root_slots
        .push(("shacl-version".to_string(), inline::quote_sel_string("1.2")));
    for (prefix, iri) in &graph.prefixes {
        doc.blocks.push(Block::Typed {
            type_value: "shacl.prefix".to_string(),
            id: None,
            title: Some(prefix.clone()),
            slots: vec![("iri".to_string(), inline::quote_sel_string(iri))],
            blocks: Vec::new(),
        });
    }
    let node_shape_type = format!("{SH}NodeShape");
    let mut shapes = graph.subjects_with_type(&node_shape_type);
    if shapes.is_empty() {
        // A shapes graph may omit the explicit rdf:type; subjects carrying
        // sh:targetClass or sh:property are shapes too.
        for subject in graph.subjects() {
            if graph.first(&subject, &format!("{SH}targetClass")).is_some()
                || graph.first(&subject, &format!("{SH}property")).is_some()
            {
                if !shapes.contains(&subject) {
                    shapes.push(subject);
                }
            }
        }
    }
    for shape in shapes {
        let short = short_name(&shape);
        let mut slots = Vec::new();
        let shape_text = match &shape {
            NodeId::Iri(iri) => iri.clone(),
            NodeId::Blank(label) => format!("_:{label}"),
        };
        slots.push(("iri".to_string(), inline::quote_sel_string(&shape_text)));
        let mut blocks = Vec::new();
        for (predicate, slot_name) in [
            (format!("{SH}targetClass"), "target-class"),
            (format!("{SH}targetObjectsOf"), "target-objects-of"),
            (format!("{SH}targetSubjectsOf"), "target-subjects-of"),
            (format!("{SH}name"), "name"),
            (format!("{SH}description"), "description"),
            (format!("{SH}severity"), "severity"),
        ] {
            for value in graph.objects(&shape, &predicate) {
                match value {
                    RdfValue::Literal(literal) => slots.push((
                        slot_name.to_string(),
                        inline::quote_sel_string(&literal.value),
                    )),
                    RdfValue::Node(node) => slots.push((
                        slot_name.to_string(),
                        inline::quote_sel_string(&node_text(node)),
                    )),
                }
            }
        }
        let known_shape_predicates = [
            format!("{RDF}type"),
            format!("{SH}targetClass"),
            format!("{SH}targetObjectsOf"),
            format!("{SH}targetSubjectsOf"),
            format!("{SH}name"),
            format!("{SH}description"),
            format!("{SH}severity"),
            format!("{SH}property"),
        ];
        for predicate in graph.predicates(&shape) {
            if !known_shape_predicates.contains(&predicate) {
                doc.losses.push(Loss {
                    path: format!("shacl.{short}"),
                    reason: format!(
                        "the SHACL predicate `{predicate}` has no shacl.node-shape slot; it is not carried"
                    ),
                });
            }
        }
        for property in graph.objects(&shape, &format!("{SH}property")) {
            let RdfValue::Node(property_node) = property else {
                continue;
            };
            let mut property_slots = Vec::new();
            for (predicate, slot_name) in [
                (format!("{SH}path"), "path"),
                (format!("{SH}name"), "name"),
                (format!("{SH}description"), "description"),
                (format!("{SH}datatype"), "datatype"),
                (format!("{SH}class"), "class"),
                (format!("{SH}nodeKind"), "node-kind"),
                (format!("{SH}minCount"), "min-count"),
                (format!("{SH}maxCount"), "max-count"),
                (format!("{SH}pattern"), "pattern"),
            ] {
                for value in graph.objects(property_node, &predicate) {
                    let text = value.text();
                    if matches!(slot_name, "min-count" | "max-count") {
                        property_slots.push((slot_name.to_string(), text));
                    } else {
                        property_slots
                            .push((slot_name.to_string(), inline::quote_sel_string(&text)));
                    }
                }
            }
            for value in graph.objects(property_node, &format!("{SH}in")) {
                if let RdfValue::Node(list_head) = value {
                    let values = read_rdf_list(&graph, list_head);
                    if !values.is_empty() {
                        let rendered: Vec<String> = values
                            .iter()
                            .map(|value| inline::quote_sel_string(value))
                            .collect();
                        property_slots
                            .push(("in".to_string(), format!("[{}]", rendered.join(", "))));
                    }
                }
            }
            let known_property_predicates = [
                format!("{SH}path"),
                format!("{SH}name"),
                format!("{SH}description"),
                format!("{SH}datatype"),
                format!("{SH}class"),
                format!("{SH}nodeKind"),
                format!("{SH}minCount"),
                format!("{SH}maxCount"),
                format!("{SH}pattern"),
                format!("{SH}in"),
            ];
            for predicate in graph.predicates(property_node) {
                if !known_property_predicates.contains(&predicate) {
                    doc.losses.push(Loss {
                        path: format!("shacl.{short}.property"),
                        reason: format!(
                            "the SHACL property constraint `{predicate}` has no shacl.property-shape slot; it is not carried"
                        ),
                    });
                }
            }
            let path = property_slots
                .iter()
                .find(|(name, _)| name == "path")
                .map(|(_, value)| value.trim_matches('"').to_string())
                .unwrap_or_default();
            blocks.push(Block::Typed {
                type_value: "shacl.property-shape".to_string(),
                id: None,
                title: Some(inline::quote_sel_string(&short_iri(&path))),
                slots: property_slots,
                blocks: Vec::new(),
            });
        }
        doc.blocks.push(Block::Typed {
            type_value: "shacl.node-shape".to_string(),
            id: None,
            title: Some(inline::quote_sel_string(&short)),
            slots,
            blocks,
        });
    }
    Ok(doc)
}

fn node_text(node: &NodeId) -> String {
    match node {
        NodeId::Iri(iri) => iri.clone(),
        NodeId::Blank(label) => format!("_:{label}"),
    }
}

fn short_name(node: &NodeId) -> String {
    match node {
        NodeId::Blank(label) => format!("_{label}"),
        NodeId::Iri(iri) => short_iri(iri),
    }
}

fn short_iri(iri: &str) -> String {
    let trimmed = iri.trim_end_matches(['/', '#']);
    trimmed
        .rsplit(['#', '/'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(iri)
        .to_string()
}

fn read_rdf_list(graph: &Graph, head: &NodeId) -> Vec<String> {
    let mut values = Vec::new();
    let mut current = head.clone();
    let mut guard = 0usize;
    while guard < 1024 {
        guard += 1;
        if let Some(value) = graph.first(&current, &format!("{RDF}first")) {
            values.push(value.text());
        } else {
            break;
        }
        match graph.first(&current, &format!("{RDF}rest")) {
            Some(RdfValue::Node(next)) if next != &NodeId::Iri(format!("{RDF}nil")) => {
                current = next.clone();
            }
            _ => break,
        }
    }
    values
}

// --- export -----------------------------------------------------------------

/// Project a model graph to a SHACL 1.2 shapes graph in Turtle with its loss
/// report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    if document.root.type_value == "shacl.shapes-graph" {
        write_shapes_document(document)
    } else {
        write_generated_shapes(document)
    }
}

fn write_shapes_document(document: &Document) -> (String, Vec<Loss>) {
    let mut graph = Graph::new();
    graph.add_prefix("sh", SH);
    graph.add_prefix("rdf", RDF);
    graph.add_prefix("rdfs", crate::interop::turtle::RDFS);
    graph.add_prefix("xsd", XSD);
    let mut losses = Vec::new();
    let mut blank_counter = 0usize;
    for value in &document.root.content {
        let Value::Node(node) = value else {
            continue;
        };
        let path = child_path("document", node);
        match node.type_value.as_str() {
            "shacl.prefix" => {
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
            "shacl.node-shape" => {
                let subject = match slot_text(node, "iri") {
                    Some(text) if text.starts_with("_:") => {
                        NodeId::Blank(text.trim_start_matches("_:").to_string())
                    }
                    Some(text) if !text.is_empty() => NodeId::Iri(text),
                    _ => {
                        blank_counter += 1;
                        NodeId::Blank(format!("shape{blank_counter}"))
                    }
                };
                graph.add_iri(&subject, &format!("{RDF}type"), &format!("{SH}NodeShape"));
                for (slot, value) in &node.slots {
                    match slot.as_str() {
                        "iri" | "title" => {}
                        "target-class" | "target-objects-of" | "target-subjects-of"
                        | "severity" => {
                            if let Some(text) = slot_value(value) {
                                graph.add_iri(&subject, &sh_predicate(slot), &text);
                            }
                        }
                        "name" | "description" => {
                            if let Some(text) = slot_value(value) {
                                graph.add_literal(&subject, &sh_predicate(slot), Literal::new(text));
                            }
                        }
                        other => losses.push(Loss {
                            path: format!("{path}.{other}"),
                            reason: format!(
                                "the node-shape slot `{other}` has no SHACL predicate"
                            ),
                        }),
                    }
                }
                for child in &node.content {
                    let Value::Node(property) = child else {
                        continue;
                    };
                    if property.type_value != "shacl.property-shape" {
                        losses.push(Loss {
                            path: child_path(&path, property),
                            reason: format!(
                                "a node shape carries shacl.property-shape children; `{}` is not carried",
                                property.type_value
                            ),
                        });
                        continue;
                    }
                    blank_counter += 1;
                    let property_node = NodeId::Blank(format!("p{blank_counter}"));
                    graph.add(
                        subject.clone(),
                        &format!("{SH}property"),
                        RdfValue::Node(property_node.clone()),
                    );
                    for (slot, value) in &property.slots {
                        match slot.as_str() {
                            "title" => {}
                            "path" | "datatype" | "class" | "node-kind" => {
                                if let Some(text) = slot_value(value) {
                                    graph.add_iri(&property_node, &sh_predicate(slot), &text);
                                }
                            }
                            "name" | "description" | "pattern" => {
                                if let Some(text) = slot_value(value) {
                                    graph.add_literal(
                                        &property_node,
                                        &sh_predicate(slot),
                                        Literal::new(text),
                                    );
                                }
                            }
                            "min-count" | "max-count" => {
                                if let Some(text) = slot_value(value) {
                                    graph.add_literal(
                                        &property_node,
                                        &sh_predicate(slot),
                                        Literal::with_datatype(text, format!("{XSD}integer")),
                                    );
                                }
                            }
                            "in" => {
                                if let Value::List(items) = value {
                                    let literals: Vec<RdfValue> = items
                                        .iter()
                                        .filter_map(|item| match item {
                                            Value::Text(text) => {
                                                Some(RdfValue::Literal(Literal::new(text.clone())))
                                            }
                                            _ => None,
                                        })
                                        .collect();
                                    if !literals.is_empty() {
                                        let head = write_rdf_list(
                                            &mut graph,
                                            literals,
                                            &mut blank_counter,
                                        );
                                        graph.add(
                                            property_node.clone(),
                                            &format!("{SH}in"),
                                            RdfValue::Node(head),
                                        );
                                    }
                                }
                            }
                            other => losses.push(Loss {
                                path: format!("{path}.property.{other}"),
                                reason: format!(
                                    "the property-shape slot `{other}` has no SHACL predicate"
                                ),
                            }),
                        }
                    }
                }
            }
            other => losses.push(Loss {
                path,
                reason: format!(
                    "a shacl.shapes-graph carries shacl.prefix and shacl.node-shape nodes; `{other}` is not carried"
                ),
            }),
        }
    }
    (graph.serialize(), losses)
}

fn sh_predicate(slot: &str) -> String {
    let local = match slot {
        "target-class" => "targetClass",
        "target-objects-of" => "targetObjectsOf",
        "target-subjects-of" => "targetSubjectsOf",
        "name" => "name",
        "description" => "description",
        "severity" => "severity",
        "path" => "path",
        "datatype" => "datatype",
        "class" => "class",
        "node-kind" => "nodeKind",
        "min-count" => "minCount",
        "max-count" => "maxCount",
        "pattern" => "pattern",
        "in" => "in",
        other => other,
    };
    format!("{SH}{local}")
}

fn slot_value(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.trim().to_string()).filter(|text| !text.is_empty()),
        Value::Number(number) => Some(format!(
            "{}",
            if number.fract() == 0.0 {
                format!("{}", *number as i64)
            } else {
                format!("{number}")
            }
        )),
        Value::Boolean(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn write_rdf_list(graph: &mut Graph, literals: Vec<RdfValue>, counter: &mut usize) -> NodeId {
    let mut nodes = Vec::new();
    for _ in 0..literals.len() {
        *counter += 1;
        nodes.push(NodeId::Blank(format!("l{}", *counter)));
    }
    for (index, literal) in literals.into_iter().enumerate() {
        graph.add(nodes[index].clone(), &format!("{RDF}first"), literal);
        if index + 1 < nodes.len() {
            graph.add(
                nodes[index].clone(),
                &format!("{RDF}rest"),
                RdfValue::Node(nodes[index + 1].clone()),
            );
        } else {
            graph.add_iri(
                nodes[index].clone(),
                &format!("{RDF}rest"),
                &format!("{RDF}nil"),
            );
        }
    }
    nodes
        .into_iter()
        .next()
        .unwrap_or_else(|| NodeId::Iri(format!("{RDF}nil")))
}

fn write_generated_shapes(document: &Document) -> (String, Vec<Loss>) {
    let mut graph = Graph::new();
    graph.add_prefix("sh", SH);
    graph.add_prefix("rdf", RDF);
    graph.add_prefix("rdfs", crate::interop::turtle::RDFS);
    graph.add_prefix("xsd", XSD);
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
        let prefix = format!("ns{prefix_serial}");
        graph.add_prefix(&prefix, &base);
    };
    let mut losses = Vec::new();
    let mut counter = 0usize;
    let classes = model_classes(document);
    if !classes.is_empty() {
        for (module, class) in &classes {
            let type_value = &class.type_value;
            let type_iri_value = type_iri(document, type_value);
            ensure_prefix(&mut graph, &type_iri_value);
            let shape = NodeId::Iri(format!("{type_iri_value}Shape"));
            graph.add_iri(&shape, &format!("{RDF}type"), &format!("{SH}NodeShape"));
            graph.add_iri(&shape, &format!("{SH}targetClass"), &type_iri_value);
            if let Some(description) = &class.description {
                if !description.trim().is_empty() {
                    graph.add_literal(
                        &shape,
                        &format!("{SH}description"),
                        Literal::new(description.trim()),
                    );
                }
            }
            if class.is_abstract {
                losses.push(Loss {
                    path: format!("shacl.{type_value}"),
                    reason: "the abstract class marker has no SHACL shape equivalent".to_string(),
                });
            }
            if !class.instances.is_empty() {
                losses.push(Loss {
                    path: format!("shacl.{type_value}"),
                    reason: format!(
                        "the {} named instances of the class are not SHACL shapes",
                        class.instances.len()
                    ),
                });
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
                counter += 1;
                let property = NodeId::Blank(format!("p{counter}"));
                graph.add(
                    shape.clone(),
                    &format!("{SH}property"),
                    RdfValue::Node(property.clone()),
                );
                let path_iri = slot_iri(document, type_value, &slot.name);
                ensure_prefix(&mut graph, &path_iri);
                graph.add_iri(&property, &format!("{SH}path"), &path_iri);
                graph.add_literal(
                    &property,
                    &format!("{SH}name"),
                    Literal::new(slot.name.clone()),
                );
                if let Some(description) = &slot.description {
                    if !description.trim().is_empty() {
                        graph.add_literal(
                            &property,
                            &format!("{SH}description"),
                            Literal::new(description.trim()),
                        );
                    }
                }
                if class_for_type_name(document, slot.type_name.as_deref()).is_some() {
                    if let Some(target) = slot.type_name.as_deref() {
                        let target_class = class_for_type_name(document, Some(target)).unwrap();
                        let target_iri = type_iri(document, &target_class.type_value);
                        ensure_prefix(&mut graph, &target_iri);
                        graph.add_iri(&property, &format!("{SH}class"), &target_iri);
                    }
                } else {
                    let datatype = xsd_datatype(slot.type_name.as_deref());
                    if datatype.starts_with("http://www.w3.org/2001/XMLSchema#") {
                        graph.add_iri(&property, &format!("{SH}datatype"), &datatype);
                    } else {
                        losses.push(Loss {
                            path: format!("shacl.{type_value}.{slot_name}"),
                            reason: format!(
                                "the slot type `{}` is not an XML Schema datatype or a loaded class; no sh:datatype is written",
                                slot.type_name.as_deref().unwrap_or("String")
                            ),
                        });
                    }
                }
                if slot.required {
                    graph.add_literal(
                        &property,
                        &format!("{SH}minCount"),
                        Literal::with_datatype("1", format!("{XSD}integer")),
                    );
                }
                if !slot_multivalued(slot) {
                    graph.add_literal(
                        &property,
                        &format!("{SH}maxCount"),
                        Literal::with_datatype("1", format!("{XSD}integer")),
                    );
                }
                if let Some(pattern) = &slot.pattern {
                    graph.add_literal(
                        &property,
                        &format!("{SH}pattern"),
                        Literal::new(pattern.clone()),
                    );
                }
                if !slot.values.is_empty() {
                    let literals: Vec<RdfValue> = slot
                        .values
                        .iter()
                        .map(|value| RdfValue::Literal(Literal::new(value.clone())))
                        .collect();
                    let head = write_rdf_list(&mut graph, literals, &mut counter);
                    graph.add(property.clone(), &format!("{SH}in"), RdfValue::Node(head));
                }
                if slot.derive.is_some() {
                    losses.push(Loss {
                        path: format!("shacl.{type_value}.{slot_name}"),
                        reason: "the derived slot expression is not expressible in SHACL 1.2"
                            .to_string(),
                    });
                }
                if slot.const_value.is_some() {
                    losses.push(Loss {
                        path: format!("shacl.{type_value}.{slot_name}"),
                        reason: "a constant slot value has no SHACL 1.2 shape equivalent"
                            .to_string(),
                    });
                }
                let _ = module;
            }
        }
    } else {
        for (type_value, info) in instance_types(document) {
            let type_iri_value = type_iri(document, &type_value);
            ensure_prefix(&mut graph, &type_iri_value);
            let shape = NodeId::Iri(format!("{type_iri_value}Shape"));
            graph.add_iri(&shape, &format!("{RDF}type"), &format!("{SH}NodeShape"));
            graph.add_iri(&shape, &format!("{SH}targetClass"), &type_iri_value);
            for slot in &info.slots {
                counter += 1;
                let property = NodeId::Blank(format!("p{counter}"));
                graph.add(
                    shape.clone(),
                    &format!("{SH}property"),
                    RdfValue::Node(property.clone()),
                );
                let path_iri = slot_iri(document, &type_value, slot);
                ensure_prefix(&mut graph, &path_iri);
                graph.add_iri(&property, &format!("{SH}path"), &path_iri);
                graph.add_literal(&property, &format!("{SH}name"), Literal::new(slot.clone()));
            }
        }
    }
    losses.push(Loss {
        path: "document".to_string(),
        reason:
            "SHACL 1.2 describes the schema of the document's types as shapes; instance content is not emitted"
                .to_string(),
    });
    (graph.serialize(), losses)
}

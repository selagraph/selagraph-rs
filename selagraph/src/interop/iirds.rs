//! The iiRDS surface (iiRDS 1.3 / iiRDS H RDF packages; Extension 2,
//! *Document surfaces*).
//!
//! [`parse`] reads the RDF metadata graph of an iiRDS package in Turtle
//! (`iirds:Package`, `iirds:CoreMetadata`, `iirds:Document`, `iirds:Topic`,
//! `iirds:has-title`, `iirds:has-identifier`, `iirds:has-document`,
//! `iirds:has-topic`, `iirds:has-topic-type`, `iirds:has-document-type`,
//! `iirds:has-content-lifecycle-status` and
//! `iirds:relates-to-information-unit`) into an `iirds.package` document
//! carrying `iirds.document` and `iirds.topic` nodes.
//!
//! [`write()`] projects an `iirds.package` document back to equivalent iiRDS
//! Turtle, and projects any other model graph to an iiRDS package metadata
//! graph in which the document becomes an `iirds:Document`, each section
//! becomes an `iirds:Topic` with its title, and the section hierarchy becomes
//! `iirds:has-topic` relations.
//!
//! Survives a round trip of an `iirds.package`: the package IRI, its
//! core-metadata title and identifier, the documents and topics with their
//! IRIs, titles (with their language tag), identifiers, topic/document types,
//! content lifecycle status and `relates-to-information-unit` relations.
//!
//! Reported as a loss: the iiRDS package container itself (the `.iirds` zip
//! archive, its `mimetype` entry and binary content renditions) is not read
//! or written — the surface is the package's RDF metadata graph; and an RDF
//! predicate or subject the mapping does not name is reported by path. For a
//! generic document, paragraph and block content is not part of the RDF
//! metadata and is reported per content node; only the document title,
//! section titles, identifiers and structure survive.

use std::collections::BTreeMap;

use crate::core::{child_path, Document, Node, Value};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline;
use crate::interop::support::slot_text;
use crate::interop::turtle::{Graph, Literal, NodeId, RdfValue, IIRDS, RDF, RDFS, XSD};
use crate::projections::Loss;

fn iirds(local: &str) -> String {
    format!("{IIRDS}{local}")
}

// --- import -----------------------------------------------------------------

/// Read an iiRDS package metadata graph in Turtle into the surface document
/// model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    let graph = Graph::parse(source)?;
    if graph.is_empty() {
        return Err("the iiRDS RDF graph is empty".to_string());
    }
    let mut doc = SurfaceDoc {
        root_type: Some("iirds.package".to_string()),
        ..SurfaceDoc::default()
    };
    let mut losses = Vec::new();
    let package_type = iirds("Package");
    let packages = graph.subjects_with_type(&package_type);
    let package = packages.first().cloned();
    assert_package_subject(&mut doc, &graph, package.as_ref(), &mut losses);
    // Core metadata.
    let mut handled: Vec<NodeId> = Vec::new();
    if let Some(package) = &package {
        handled.push(package.clone());
        for metadata in graph.objects(package, &iirds("coreMetadata")) {
            if let RdfValue::Node(metadata_node) = metadata {
                handled.push(metadata_node.clone());
                if let Some(title) = first_literal(&graph, metadata_node, &iirds("has-title")) {
                    doc.title = Some(title.value.clone());
                    if let Some(language) = &title.language {
                        doc.root_slots
                            .push(("title-lang".to_string(), inline::quote_sel_string(language)));
                    }
                }
                if let Some(identifier) = first_identifier(&graph, metadata_node, &mut handled) {
                    doc.root_slots.push((
                        "identifier".to_string(),
                        inline::quote_sel_string(&identifier),
                    ));
                }
            }
        }
    }
    // Documents and topics.
    let mut documents: Vec<NodeId> = Vec::new();
    if let Some(package) = &package {
        for object in graph.objects(package, &iirds("has-document")) {
            if let RdfValue::Node(node) = object {
                if !documents.contains(node) {
                    documents.push(node.clone());
                }
            }
        }
    }
    for subject in graph.subjects_with_type(&iirds("Document")) {
        if !handled.contains(&subject) && !documents.contains(&subject) {
            documents.push(subject);
        }
    }
    if documents.is_empty() {
        for subject in graph.subjects_with_type(&iirds("Topic")) {
            if !handled.contains(&subject) {
                documents.push(subject);
            }
        }
    }
    let mut counter = 0usize;
    let mut blocks = Vec::new();
    for document in &documents {
        blocks.push(iirds_block(
            &graph,
            document,
            0,
            &mut handled,
            &mut losses,
            &mut counter,
        ));
    }
    doc.blocks = blocks;
    // Report subjects that were not consumed.
    for subject in graph.subjects() {
        if handled.contains(&subject) || packages.contains(&subject) {
            continue;
        }
        losses.push(Loss {
            path: format!("iirds.{}", short_iri(&subject.text())),
            reason: format!(
                "the RDF subject `{}` has no iiRDS mapping; it is not carried",
                subject.text()
            ),
        });
    }
    doc.losses.extend(losses);
    Ok(doc)
}

fn assert_package_subject(
    doc: &mut SurfaceDoc,
    graph: &Graph,
    package: Option<&NodeId>,
    losses: &mut Vec<Loss>,
) {
    if let Some(package) = package {
        doc.root_slots
            .push(("iri".to_string(), inline::quote_sel_string(&package.text())));
        for triple in &graph.triples {
            if &triple.subject != package {
                continue;
            }
            let known_package_predicates = [
                format!("{RDF}type"),
                iirds("coreMetadata"),
                iirds("has-document"),
                iirds("has-title"),
                iirds("has-identifier"),
            ];
            if !known_package_predicates.contains(&triple.predicate) {
                losses.push(Loss {
                    path: "iirds.package".to_string(),
                    reason: format!(
                        "the package predicate `{}` has no iirds.package slot; it is not carried",
                        triple.predicate
                    ),
                });
            }
        }
    }
}

fn first_literal<'a>(graph: &'a Graph, subject: &NodeId, predicate: &str) -> Option<&'a Literal> {
    for value in graph.objects(subject, predicate) {
        if let RdfValue::Literal(literal) = value {
            return Some(literal);
        }
    }
    None
}

fn first_identifier(graph: &Graph, metadata: &NodeId, handled: &mut Vec<NodeId>) -> Option<String> {
    let value = graph
        .objects(metadata, &iirds("has-identifier"))
        .into_iter()
        .next()?;
    match value {
        RdfValue::Literal(literal) => Some(literal.value.clone()),
        RdfValue::Node(node) => {
            handled.push(node.clone());
            if let Some(value) = graph.first_literal(node, &iirds("identifierValue")) {
                return Some(value.to_string());
            }
            if let Some(value) = graph.first_literal(node, &iirds("has-identifier")) {
                return Some(value.to_string());
            }
            Some(node.text())
        }
    }
}

fn iirds_block(
    graph: &Graph,
    subject: &NodeId,
    depth: usize,
    handled: &mut Vec<NodeId>,
    losses: &mut Vec<Loss>,
    counter: &mut usize,
) -> Block {
    handled.push(subject.clone());
    let is_topic = graph.subjects_with_type(&iirds("Topic")).contains(subject);
    let type_value = if is_topic {
        "iirds.topic"
    } else {
        "iirds.document"
    };
    let mut slots = vec![("iri".to_string(), inline::quote_sel_string(&subject.text()))];
    let title_literal = first_literal(graph, subject, &iirds("has-title"));
    let title = title_literal.map(|literal| literal.value.clone());
    if let Some(literal) = title_literal {
        if let Some(language) = &literal.language {
            slots.push(("title-lang".to_string(), inline::quote_sel_string(language)));
        }
    }
    if let Some(identifier) = first_identifier(graph, subject, handled) {
        slots.push((
            "identifier".to_string(),
            inline::quote_sel_string(&identifier),
        ));
    }
    for (predicate, slot_name) in [
        (iirds("has-topic-type"), "topic-type"),
        (iirds("has-document-type"), "document-type"),
        (iirds("has-content-lifecycle-status"), "lifecycle-status"),
    ] {
        for value in graph.objects(subject, &predicate) {
            slots.push((
                slot_name.to_string(),
                inline::quote_sel_string(&value.text()),
            ));
        }
    }
    let mut blocks = Vec::new();
    for rendition in graph.objects(subject, &iirds("has-rendition")) {
        if let RdfValue::Node(rendition_subject) = rendition {
            handled.push(rendition_subject.clone());
            let mut rendition_slots = vec![(
                "iri".to_string(),
                inline::quote_sel_string(&rendition_subject.text()),
            )];
            for (predicate, slot_name) in
                [(iirds("source"), "source"), (iirds("format"), "media-type")]
            {
                if let Some(value) = graph.first(rendition_subject, &predicate) {
                    let text = value
                        .literal()
                        .map(str::to_string)
                        .unwrap_or_else(|| value.text());
                    rendition_slots.push((slot_name.to_string(), inline::quote_sel_string(&text)));
                }
            }
            let known_rendition = [format!("{RDF}type"), iirds("source"), iirds("format")];
            for predicate in graph.predicates(rendition_subject) {
                if !known_rendition.contains(&predicate) {
                    losses.push(Loss {
                        path: format!("iirds.{}", short_iri(&rendition_subject.text())),
                        reason: format!(
                            "the RDF predicate `{predicate}` of the rendition has no iiRDS mapping; it is not carried"
                        ),
                    });
                }
            }
            let source = graph
                .first_literal(rendition_subject, &iirds("source"))
                .unwrap_or("rendition")
                .to_string();
            blocks.push(Block::Typed {
                type_value: "iirds.rendition".to_string(),
                id: None,
                title: Some(inline::quote_sel_string(&source)),
                slots: rendition_slots,
                blocks: Vec::new(),
            });
        }
    }
    for predicate in [iirds("has-topic"), iirds("relates-to-information-unit")] {
        for value in graph.objects(subject, &predicate) {
            if let RdfValue::Node(child) = value {
                if handled.contains(child) {
                    slots.push((
                        "relates-to".to_string(),
                        inline::quote_sel_string(&child.text()),
                    ));
                    continue;
                }
                if predicate == iirds("relates-to-information-unit")
                    && !graph.subjects_with_type(&iirds("Topic")).contains(child)
                    && !graph.subjects_with_type(&iirds("Document")).contains(child)
                {
                    slots.push((
                        "relates-to".to_string(),
                        inline::quote_sel_string(&child.text()),
                    ));
                    continue;
                }
                blocks.push(iirds_block(
                    graph,
                    child,
                    depth + 1,
                    handled,
                    losses,
                    counter,
                ));
            }
        }
    }
    // Report unconsumed predicates of this subject.
    let known = [
        format!("{RDF}type"),
        iirds("has-title"),
        iirds("has-identifier"),
        iirds("has-topic-type"),
        iirds("has-document-type"),
        iirds("has-content-lifecycle-status"),
        iirds("has-topic"),
        iirds("relates-to-information-unit"),
        iirds("has-rendition"),
        iirds("coreMetadata"),
        iirds("has-document"),
    ];
    for predicate in graph.predicates(subject) {
        if !known.contains(&predicate) {
            losses.push(Loss {
                path: format!("iirds.{}", short_iri(&subject.text())),
                reason: format!(
                    "the RDF predicate `{predicate}` has no iiRDS mapping; it is not carried"
                ),
            });
        }
    }
    let _ = counter;
    let _ = depth;
    Block::Typed {
        type_value: type_value.to_string(),
        id: None,
        title: title.map(|title| inline::quote_sel_string(&title)),
        slots,
        blocks,
    }
}

fn short_iri(text: &str) -> String {
    let trimmed = text.trim_end_matches(['/', '#']);
    trimmed
        .rsplit(['#', '/', ':'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(text)
        .to_string()
}

// --- export -----------------------------------------------------------------

/// Project a model graph to an iiRDS package RDF metadata graph in Turtle
/// with its loss report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    if document.root.type_value == "iirds.package" {
        write_package_document(document)
    } else {
        write_generated_package(document)
    }
}

fn base_graph() -> Graph {
    let mut graph = Graph::new();
    graph.add_prefix("iirds", IIRDS);
    graph.add_prefix("rdf", RDF);
    graph.add_prefix("rdfs", RDFS);
    graph.add_prefix("xsd", XSD);
    graph
}

fn write_package_document(document: &Document) -> (String, Vec<Loss>) {
    let mut graph = base_graph();
    let mut losses = Vec::new();
    let mut blank = 0usize;
    let package_iri = slot_text(&document.root, "iri")
        .unwrap_or_else(|| "urn:selagraph:iirds:package".to_string());
    let package = NodeId::Iri(package_iri);
    graph.add_iri(&package, &format!("{RDF}type"), &iirds("Package"));
    for slot in document.root.slots.keys() {
        if !matches!(
            slot.as_str(),
            "iri" | "title" | "identifier" | "title-lang" | "meta"
        ) {
            losses.push(Loss {
                path: format!("document.{slot}"),
                reason: format!("the iirds.package slot `{slot}` is not carried"),
            });
        }
    }
    // Core metadata.
    blank += 1;
    let core = NodeId::Blank(format!("core{blank}"));
    graph.add(
        package.clone(),
        &iirds("coreMetadata"),
        RdfValue::Node(core.clone()),
    );
    graph.add_iri(&core, &format!("{RDF}type"), &iirds("CoreMetadata"));
    if let Some(title) = slot_text(&document.root, "title") {
        let language = slot_text(&document.root, "title-lang").unwrap_or_else(|| "en".to_string());
        graph.add_literal(
            &core,
            &iirds("has-title"),
            Literal::with_language(title, language),
        );
    }
    if let Some(identifier) =
        slot_text(&document.root, "identifier").or_else(|| document.root.id.clone())
    {
        blank += 1;
        let ident = NodeId::Blank(format!("id{blank}"));
        graph.add(
            core.clone(),
            &iirds("has-identifier"),
            RdfValue::Node(ident.clone()),
        );
        graph.add_iri(&ident, &format!("{RDF}type"), &iirds("Identifier"));
        graph.add_literal(&ident, &iirds("identifierValue"), Literal::new(identifier));
    }
    let mut counter = 0usize;
    for value in &document.root.content {
        match value {
            Value::Node(node) if matches!(node.type_value.as_str(), "iirds.document" | "iirds.topic") => {
                let subject = write_iirds_node(&mut graph, node, &mut losses, &mut blank, &mut counter);
                graph.add(
                    package.clone(),
                    &iirds("has-document"),
                    RdfValue::Node(subject),
                );
            }
            Value::Node(node) => losses.push(Loss {
                path: child_path("document", node),
                reason: format!(
                    "an iirds.package carries iirds.document and iirds.topic nodes; `{}` is not carried",
                    node.type_value
                ),
            }),
            Value::Text(text) if text.trim().is_empty() => {}
            Value::Text(text) => losses.push(Loss {
                path: "document".to_string(),
                reason: format!(
                    "the iirds.package text `{}` has no RDF metadata property; it is not carried",
                    text.trim()
                ),
            }),
            _ => {}
        }
    }
    (graph.serialize(), losses)
}

fn write_iirds_node(
    graph: &mut Graph,
    node: &Node,
    losses: &mut Vec<Loss>,
    blank: &mut usize,
    counter: &mut usize,
) -> NodeId {
    let path = format!(
        "iirds.{}",
        node.id.clone().unwrap_or_else(|| node.type_value.clone())
    );
    let subject = match slot_text(node, "iri") {
        Some(text) if text.starts_with("_:") => {
            NodeId::Blank(text.trim_start_matches("_:").to_string())
        }
        Some(text) if !text.is_empty() => NodeId::Iri(text),
        _ => {
            *counter += 1;
            NodeId::Iri(format!("urn:selagraph:iirds:node:{}", *counter))
        }
    };
    let type_local = if node.type_value == "iirds.topic" {
        "Topic"
    } else {
        "Document"
    };
    graph.add_iri(&subject, &format!("{RDF}type"), &iirds(type_local));
    if let Some(title) = slot_text(node, "title").or_else(|| node.id.clone()) {
        let language = slot_text(node, "title-lang").unwrap_or_else(|| "en".to_string());
        graph.add_literal(
            &subject,
            &iirds("has-title"),
            Literal::with_language(title, language),
        );
    }
    if let Some(identifier) = slot_text(node, "identifier") {
        *blank += 1;
        let ident = NodeId::Blank(format!("id{}", *blank));
        graph.add(
            subject.clone(),
            &iirds("has-identifier"),
            RdfValue::Node(ident.clone()),
        );
        graph.add_iri(&ident, &format!("{RDF}type"), &iirds("Identifier"));
        graph.add_literal(&ident, &iirds("identifierValue"), Literal::new(identifier));
    }
    let mut known_slots = vec![
        "iri",
        "title",
        "title-lang",
        "identifier",
        "topic-type",
        "document-type",
        "lifecycle-status",
        "relates-to",
    ];
    if node.type_value == "iirds.rendition" {
        known_slots.extend(["source", "media-type", "content", "content-base64", "iri"]);
    }
    for (slot, predicate) in [
        ("topic-type", iirds("has-topic-type")),
        ("document-type", iirds("has-document-type")),
        ("lifecycle-status", iirds("has-content-lifecycle-status")),
        ("relates-to", iirds("relates-to-information-unit")),
    ] {
        for value in slot_values(&node.slots.get(slot).cloned().unwrap_or(Value::Nil)) {
            if value.starts_with("_:") {
                graph.add(
                    subject.clone(),
                    &predicate,
                    RdfValue::Node(NodeId::Blank(value.trim_start_matches("_:").to_string())),
                );
            } else if value.starts_with("http://")
                || value.starts_with("https://")
                || value.starts_with("urn:")
            {
                graph.add_iri(&subject, &predicate, &value);
            } else {
                graph.add_literal(&subject, &predicate, Literal::new(value));
            }
        }
    }
    for (slot, value) in &node.slots {
        if !known_slots.contains(&slot.as_str()) {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: format!("the iiRDS slot `{slot}` has no RDF predicate"),
            });
        }
        let _ = value;
    }
    for child in &node.content {
        match child {
            Value::Node(child) if child.type_value == "iirds.rendition" => {
                let rendition_subject = match slot_text(child, "iri") {
                    Some(text) if !text.is_empty() => NodeId::Iri(text),
                    _ => {
                        *counter += 1;
                        NodeId::Iri(format!("urn:selagraph:iirds:rendition:{}", *counter))
                    }
                };
                graph.add_iri(
                    &rendition_subject,
                    &format!("{RDF}type"),
                    &iirds("Rendition"),
                );
                if let Some(source) = slot_text(child, "source") {
                    graph.add_literal(
                        &rendition_subject,
                        &iirds("source"),
                        Literal::new(source),
                    );
                }
                if let Some(media_type) = slot_text(child, "media-type") {
                    graph.add_literal(
                        &rendition_subject,
                        &iirds("format"),
                        Literal::new(media_type),
                    );
                }
                for slot in child.slots.keys() {
                    if !matches!(
                        slot.as_str(),
                        "iri"
                            | "source"
                            | "media-type"
                            | "content"
                            | "content-base64"
                            | "title"
                    ) {
                        losses.push(Loss {
                            path: format!(
                                "iirds.{}.{slot}",
                                child.id.clone().unwrap_or_else(|| "rendition".to_string())
                            ),
                            reason: format!("the iiRDS rendition slot `{slot}` has no RDF predicate"),
                        });
                    }
                }
                graph.add(
                    subject.clone(),
                    &iirds("has-rendition"),
                    RdfValue::Node(rendition_subject),
                );
            }
            Value::Node(child) if matches!(child.type_value.as_str(), "iirds.topic" | "iirds.document") => {
                let child_subject = write_iirds_node(graph, child, losses, blank, counter);
                let predicate = if child.type_value == "iirds.topic" {
                    iirds("has-topic")
                } else {
                    iirds("has-document")
                };
                graph.add(
                    subject.clone(),
                    &predicate,
                    RdfValue::Node(child_subject),
                );
            }
            Value::Node(child) => losses.push(Loss {
                path: path.clone(),
                reason: format!(
                    "an iiRDS node carries iirds.document and iirds.topic children; `{}` is not carried",
                    child.type_value
                ),
            }),
            Value::Text(text) if text.trim().is_empty() => {}
            Value::Text(text) => losses.push(Loss {
                path: path.clone(),
                reason: format!(
                    "the iiRDS node content `{}` has no RDF metadata property; it is not carried",
                    text.trim()
                ),
            }),
            _ => {}
        }
    }
    subject
}

fn slot_values(value: &Value) -> Vec<String> {
    match value {
        Value::Text(text) if !text.trim().is_empty() => vec![text.trim().to_string()],
        Value::List(items) => items.iter().flat_map(slot_values).collect(),
        _ => Vec::new(),
    }
}

fn write_generated_package(document: &Document) -> (String, Vec<Loss>) {
    let mut graph = base_graph();
    let mut losses = Vec::new();
    let package = NodeId::Iri("urn:selagraph:iirds:package".to_string());
    graph.add_iri(&package, &format!("{RDF}type"), &iirds("Package"));
    let core = NodeId::Blank("core1".to_string());
    graph.add(
        package.clone(),
        &iirds("coreMetadata"),
        RdfValue::Node(core.clone()),
    );
    graph.add_iri(&core, &format!("{RDF}type"), &iirds("CoreMetadata"));
    let title = slot_text(&document.root, "title").unwrap_or_default();
    let language = document
        .root
        .locale
        .clone()
        .or_else(|| slot_text(&document.root, "language"))
        .unwrap_or_else(|| "en".to_string());
    if !title.trim().is_empty() {
        graph.add_literal(
            &core,
            &iirds("has-title"),
            Literal::with_language(title.trim(), language.clone()),
        );
    }
    let identifier = document
        .root
        .id
        .clone()
        .or_else(|| slot_text(&document.root, "docnumber"))
        .unwrap_or_else(|| "selagraph-document".to_string());
    let ident = NodeId::Blank("id1".to_string());
    graph.add(
        core.clone(),
        &iirds("has-identifier"),
        RdfValue::Node(ident.clone()),
    );
    graph.add_iri(&ident, &format!("{RDF}type"), &iirds("Identifier"));
    graph.add_literal(&ident, &iirds("identifierValue"), Literal::new(identifier));
    let document_node = NodeId::Iri("urn:selagraph:iirds:document:1".to_string());
    graph.add(
        package.clone(),
        &iirds("has-document"),
        RdfValue::Node(document_node.clone()),
    );
    graph.add_iri(&document_node, &format!("{RDF}type"), &iirds("Document"));
    if !title.trim().is_empty() {
        graph.add_literal(
            &document_node,
            &iirds("has-title"),
            Literal::with_language(title.trim(), language),
        );
    }
    let mut topics: Vec<NodeId> = Vec::new();
    for value in &document.root.content {
        match value {
            Value::Node(node) if node.slots.contains_key("depth") => {
                collect_topics(
                    &document_node,
                    node,
                    "document",
                    &mut graph,
                    &mut topics,
                    &mut losses,
                );
            }
            Value::Node(node) => {
                losses.push(Loss {
                    path: child_path("document", node),
                    reason: format!(
                        "the node type `{}` has no iiRDS RDF metadata mapping; it is not carried",
                        node.type_value
                    ),
                });
            }
            Value::Text(text) if text.trim().is_empty() => {}
            Value::Text(text) => {
                losses.push(Loss {
                    path: "document".to_string(),
                    reason: format!(
                        "the paragraph `{}` is body content, not iiRDS RDF metadata; it is not carried",
                        truncate(text.trim(), 60)
                    ),
                });
            }
            _ => {}
        }
    }
    let _ = &topics;
    (graph.serialize(), losses)
}

fn collect_topics(
    parent: &NodeId,
    node: &Node,
    path: &str,
    graph: &mut Graph,
    topics: &mut Vec<NodeId>,
    losses: &mut Vec<Loss>,
) {
    let index = graph
        .triples
        .iter()
        .filter(|triple| triple.predicate == iirds("has-topic"))
        .count()
        + 1;
    let subject = NodeId::Iri(format!("urn:selagraph:iirds:topic:{index}"));
    graph.add_iri(&subject, &format!("{RDF}type"), &iirds("Topic"));
    let title = slot_text(node, "title").unwrap_or_else(|| format!("Topic {index}"));
    let language = node
        .locale
        .clone()
        .or_else(|| slot_text(node, "language"))
        .unwrap_or_else(|| "en".to_string());
    graph.add_literal(
        &subject,
        &iirds("has-title"),
        Literal::with_language(title.clone(), language),
    );
    graph.add(
        parent.clone(),
        &iirds("has-topic"),
        RdfValue::Node(subject.clone()),
    );
    topics.push(subject.clone());
    let _ = title;
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "depth" | "title") {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: format!("the section slot `{slot}` has no iiRDS RDF predicate"),
            });
        }
    }
    for value in &node.content {
        match value {
            Value::Node(child) if child.slots.contains_key("depth") => {
                let child_path = child_path(path, child);
                collect_topics(&subject, child, &child_path, graph, topics, losses);
            }
            Value::Node(child) => losses.push(Loss {
                path: child_path(path, child),
                reason: format!(
                    "the node type `{}` has no iiRDS RDF metadata mapping; it is not carried",
                    child.type_value
                ),
            }),
            Value::Text(text) if text.trim().is_empty() => {}
            Value::Text(text) => losses.push(Loss {
                path: path.to_string(),
                reason: format!(
                    "the paragraph `{}` is body content, not iiRDS RDF metadata; it is not carried",
                    truncate(text.trim(), 60)
                ),
            }),
            _ => {}
        }
    }
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.to_string()
    } else {
        let prefix: String = text.chars().take(limit).collect();
        format!("{prefix}…")
    }
}

// --- package container --------------------------------------------------------

/// The mimetype entry every `.iirds` package archive carries, first and
/// stored uncompressed (iiRDS 1.3, *Package container*).
pub const PACKAGE_MIMETYPE: &str = "application/iirds+zip";

/// The RDF/XML metadata entry of an `.iirds` package.
pub const PACKAGE_METADATA_ENTRY: &str = "META-INF/metadata.rdf";

/// Normalize a rendition source path to its archive entry name: leading
/// slashes and `./` segments are removed, `\` becomes `/`, and `..` segments
/// that escape the archive are rejected.
fn normalize_package_path(source: &str) -> Option<String> {
    let replaced = source.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in replaced.split('/') {
        match part {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Read an `.iirds` package container (ZIP archive) into the surface document
/// model with its losses: the archive's `mimetype` entry is checked
/// (`application/iirds+zip`, first and stored), `META-INF/metadata.rdf` is
/// read as RDF/XML into the package metadata graph, and every content entry
/// matching an `iirds.rendition` node's `source` is read into that node's
/// `content` slot when it is UTF-8 text. Binary rendition bytes and entries
/// with no rendition metadata are reported as losses.
pub fn parse_container(bytes: &[u8]) -> Result<SurfaceDoc, String> {
    let entries = crate::interop::zip::read(bytes)?;
    let Some(first) = entries.first() else {
        return Err("the iiRDS package is empty".to_string());
    };
    if first.name != "mimetype" {
        return Err(format!(
            "the iiRDS package does not start with the `mimetype` entry (first entry is `{}`)",
            first.name
        ));
    }
    if first.data != PACKAGE_MIMETYPE.as_bytes() {
        return Err(format!(
            "the iiRDS package mimetype is `{}`, not `{PACKAGE_MIMETYPE}`",
            String::from_utf8_lossy(&first.data)
        ));
    }
    let metadata = entries
        .iter()
        .find(|entry| entry.name == PACKAGE_METADATA_ENTRY)
        .ok_or_else(|| "the iiRDS package has no META-INF/metadata.rdf entry".to_string())?;
    let metadata_text = std::str::from_utf8(&metadata.data)
        .map_err(|_| "the iiRDS package metadata is not UTF-8".to_string())?;
    let graph = crate::interop::rdfxml::parse(metadata_text)?;
    let turtle = graph.serialize();
    let mut doc = parse(&turtle)?;
    // Attach the content entries to their rendition nodes where the
    // rendition's `source` names an archive entry.
    for entry in &entries {
        if entry.name == "mimetype" || entry.name.starts_with("META-INF/") {
            continue;
        }
        match std::str::from_utf8(&entry.data) {
            Ok(text) => {
                if !attach_rendition_content(&mut doc.blocks, &entry.name, text) {
                    doc.losses.push(Loss {
                        path: format!("iirds.package.{}", entry.name),
                        reason: format!(
                            "the package entry `{}` has no iirds:has-rendition metadata; its bytes are not carried",
                            entry.name
                        ),
                    });
                }
            }
            Err(_) => {
                let known = rendition_source_exists(&doc.blocks, &entry.name);
                if known {
                    doc.losses.push(Loss {
                        path: format!("iirds.rendition[{}]", entry.name),
                        reason: format!(
                            "the binary rendition `{}` is read from the container metadata only; its bytes are not carried into the model graph",
                            entry.name
                        ),
                    });
                } else {
                    doc.losses.push(Loss {
                        path: format!("iirds.package.{}", entry.name),
                        reason: format!(
                            "the package entry `{}` has no iirds:has-rendition metadata; its bytes are not carried",
                            entry.name
                        ),
                    });
                }
            }
        }
    }
    Ok(doc)
}

fn attach_rendition_content(blocks: &mut [Block], entry: &str, text: &str) -> bool {
    for block in blocks {
        match block {
            Block::Typed {
                type_value,
                slots,
                blocks,
                ..
            } => {
                if type_value == "iirds.rendition" {
                    if let Some((_, source)) = slots.iter().find(|(slot, _)| slot == "source") {
                        if normalize_package_path(&unquote_sel(source)).as_deref() == Some(entry) {
                            if !slots.iter().any(|(slot, _)| slot == "content") {
                                slots.push(("content".to_string(), inline::quote_sel_string(text)));
                            }
                            return true;
                        }
                    }
                }
                if attach_rendition_content(blocks, entry, text) {
                    return true;
                }
            }
            Block::Section { blocks, .. }
            | Block::Admonition { blocks, .. }
            | Block::Example { blocks, .. }
            | Block::Quote { blocks, .. } => {
                if attach_rendition_content(blocks, entry, text) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn rendition_source_exists(blocks: &[Block], entry: &str) -> bool {
    for block in blocks {
        let nested: &[Block] = match block {
            Block::Typed {
                type_value,
                slots,
                blocks,
                ..
            } => {
                if type_value == "iirds.rendition" {
                    if let Some((_, source)) = slots.iter().find(|(slot, _)| slot == "source") {
                        if normalize_package_path(&unquote_sel(source)).as_deref() == Some(entry) {
                            return true;
                        }
                    }
                }
                blocks.as_slice()
            }
            Block::Section { blocks, .. }
            | Block::Admonition { blocks, .. }
            | Block::Example { blocks, .. }
            | Block::Quote { blocks, .. } => blocks.as_slice(),
            _ => continue,
        };
        if rendition_source_exists(nested, entry) {
            return true;
        }
    }
    false
}

/// Remove the surrounding Sel string quotes from a rendered slot value.
fn unquote_sel(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed[1..trimmed.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        trimmed.to_string()
    }
}

/// Project a model graph to an `.iirds` package container (ZIP archive) with
/// its loss report: `mimetype` first and stored, `META-INF/metadata.rdf` with
/// the package RDF/XML metadata, and one content entry per `iirds.rendition`
/// node that carries a `content` slot (UTF-8 text). A rendition whose content
/// is not carried in the model, or whose source lies in the package root or
/// `META-INF/`, is reported as a loss. Binary renditions cannot be carried by
/// this text-graph representation and are reported in the loss of
/// [`parse_container`].
pub fn write_container(document: &Document) -> (Vec<u8>, Vec<Loss>) {
    let (turtle, mut losses) = write(document);
    let rdf_xml = match Graph::parse(&turtle) {
        Ok(graph) => crate::interop::rdfxml::serialize(&graph),
        Err(error) => {
            losses.push(Loss {
                path: "document".to_string(),
                reason: format!("the iiRDS metadata graph cannot be written as RDF/XML: {error}"),
            });
            String::new()
        }
    };
    let mut entries = vec![
        crate::interop::zip::ZipEntry {
            name: "mimetype".to_string(),
            data: PACKAGE_MIMETYPE.as_bytes().to_vec(),
        },
        crate::interop::zip::ZipEntry {
            name: PACKAGE_METADATA_ENTRY.to_string(),
            data: rdf_xml.into_bytes(),
        },
    ];
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for node in nodes {
        if node.type_value != "iirds.rendition" {
            continue;
        }
        let source = slot_text(node, "source").unwrap_or_default();
        let Some(path) = normalize_package_path(&source) else {
            losses.push(Loss {
                path: format!("iirds.rendition.{source}"),
                reason:
                    "the rendition source is not a valid archive path; no content entry is written"
                        .to_string(),
            });
            continue;
        };
        if path == "mimetype" || path.starts_with("META-INF/") || !path.contains('/') {
            losses.push(Loss {
                path: format!("iirds.rendition.{path}"),
                reason: "the rendition source must be a file in a content subdirectory, not the package root or META-INF; no content entry is written"
                    .to_string(),
            });
            continue;
        }
        let Some(content) = slot_text(node, "content") else {
            losses.push(Loss {
                path: format!("iirds.rendition.{path}"),
                reason: "the rendition has no content slot; the package entry is not written"
                    .to_string(),
            });
            continue;
        };
        if !seen.insert(path.clone()) {
            losses.push(Loss {
                path: format!("iirds.rendition.{path}"),
                reason: "two renditions name the same archive entry; the later one is not written"
                    .to_string(),
            });
            continue;
        }
        entries.push(crate::interop::zip::ZipEntry {
            name: path,
            data: content.into_bytes(),
        });
    }
    (crate::interop::zip::write(&entries), losses)
}

fn collect_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    out.push(node);
    for value in node.slots.values() {
        collect_nodes_in_value(value, out);
    }
    for value in &node.content {
        collect_nodes_in_value(value, out);
    }
}

fn collect_nodes_in_value<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => collect_nodes(node, out),
        Value::List(items) => {
            for item in items {
                collect_nodes_in_value(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_nodes_in_value(item, out);
            }
        }
        _ => {}
    }
}

/// A summary of an iiRDS package graph for callers that inspect a package's
/// metadata without projecting the whole graph: its titles by subject IRI.
pub fn package_titles(source: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let graph = Graph::parse(source)?;
    let mut out = BTreeMap::new();
    for subject in graph.subjects() {
        let titles: Vec<String> = graph
            .objects(&subject, &iirds("has-title"))
            .into_iter()
            .filter_map(|value| value.literal().map(str::to_string))
            .collect();
        if !titles.is_empty() {
            out.insert(subject.text(), titles);
        }
    }
    Ok(out)
}

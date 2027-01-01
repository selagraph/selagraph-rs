//! A minimal RDF/XML reader and writer for the iiRDS `.iirds` container
//! (iiRDS 1.3, *Package container*: `META-INF/metadata.rdf` is RDF 1.1 XML).
//!
//! The writer serializes the subset of [`Graph`] the interoperability
//! adapters produce — `rdf:Description` subjects with `rdf:about` or
//! `rdf:nodeID`, resource and literal property elements, `xml:lang` and
//! `rdf:datatype` literals — as deterministic RDF/XML. The reader accepts the
//! same subset plus typed node elements and nested resource descriptions, and
//! rejects constructs outside it with a message.

use std::collections::BTreeMap;

use crate::data::xml::{self, Element, XmlNode};
use crate::interop::turtle::{Graph, Literal, NodeId, RdfValue, RDF};

fn escape_text(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

fn escape_attr(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

fn valid_local(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '#', ':', ' '])
        && name
            .chars()
            .next()
            .is_some_and(|character| character.is_alphabetic() || character == '_')
}

fn split_iri<'n, 'i>(
    iri: &'i str,
    namespaces: &'n [(String, String)],
) -> Option<(&'n str, &'i str)> {
    let mut best: Option<(&'n str, usize, &'i str)> = None;
    for (prefix, base) in namespaces {
        if let Some(local) = iri.strip_prefix(base.as_str()) {
            if valid_local(local) && best.is_none_or(|(_, length, _)| length < base.len()) {
                best = Some((prefix.as_str(), base.len(), local));
            }
        }
    }
    best.map(|(prefix, _, local)| (prefix, local))
}

/// Serialize a graph as deterministic RDF/XML (RDF 1.1 XML syntax).
pub fn serialize(graph: &Graph) -> String {
    let mut prefixes: BTreeMap<String, String> = BTreeMap::new();
    prefixes.insert("rdf".to_string(), RDF.to_string());
    for (prefix, iri) in &graph.prefixes {
        if !prefix.is_empty() {
            prefixes
                .entry(prefix.clone())
                .or_insert_with(|| iri.clone());
        }
    }
    let mut namespaces: Vec<(String, String)> = prefixes
        .iter()
        .map(|(prefix, iri)| (prefix.clone(), iri.clone()))
        .collect();
    let mut iris: Vec<String> = Vec::new();
    for triple in &graph.triples {
        iris.push(triple.predicate.clone());
        if let RdfValue::Node(NodeId::Iri(iri)) = &triple.object {
            iris.push(iri.clone());
        }
    }
    let mut serial = 0usize;
    for iri in &iris {
        if split_iri(iri, &namespaces).is_some() {
            continue;
        }
        let cut = iri.rfind(['#', '/']).map(|index| index + 1).unwrap_or(0);
        let base = iri[..cut].to_string();
        let local = &iri[cut..];
        if cut == 0 || !valid_local(local) || namespaces.iter().any(|(_, uri)| uri == &base) {
            continue;
        }
        serial += 1;
        let prefix = format!("ns{serial}");
        prefixes.insert(prefix.clone(), base.clone());
        namespaces.push((prefix, base));
    }
    let qname = |iri: &str| -> Option<String> {
        split_iri(iri, &namespaces).map(|(prefix, local)| format!("{prefix}:{local}"))
    };
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<rdf:RDF");
    for (prefix, iri) in &prefixes {
        out.push_str(&format!(" xmlns:{prefix}=\"{}\"", escape_attr(iri)));
    }
    out.push_str(">\n");
    let subjects = graph.subjects();
    for subject in &subjects {
        out.push_str("  <rdf:Description");
        match subject {
            NodeId::Iri(iri) => out.push_str(&format!(" rdf:about=\"{}\"", escape_attr(iri))),
            NodeId::Blank(label) => {
                out.push_str(&format!(" rdf:nodeID=\"{}\"", escape_attr(label)))
            }
        }
        out.push_str(">\n");
        for triple in &graph.triples {
            if &triple.subject != subject {
                continue;
            }
            let Some(tag) = qname(&triple.predicate) else {
                continue;
            };
            match &triple.object {
                RdfValue::Node(NodeId::Iri(iri)) => {
                    out.push_str(&format!(
                        "    <{tag} rdf:resource=\"{}\"/>\n",
                        escape_attr(iri)
                    ));
                }
                RdfValue::Node(NodeId::Blank(label)) => {
                    out.push_str(&format!(
                        "    <{tag} rdf:nodeID=\"{}\"/>\n",
                        escape_attr(label)
                    ));
                }
                RdfValue::Literal(literal) => {
                    out.push_str(&format!("    <{tag}"));
                    if let Some(language) = &literal.language {
                        out.push_str(&format!(" xml:lang=\"{}\"", escape_attr(language)));
                    } else if let Some(datatype) = &literal.datatype {
                        out.push_str(&format!(" rdf:datatype=\"{}\"", escape_attr(datatype)));
                    }
                    out.push_str(&format!(">{}</{tag}>\n", escape_text(&literal.value)));
                }
            }
        }
        out.push_str("  </rdf:Description>\n");
    }
    out.push_str("</rdf:RDF>\n");
    out
}

fn namespace_map(element: &Element, parent: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut map = parent.clone();
    for (key, value) in &element.attributes {
        if key == "xmlns" {
            map.insert(String::new(), value.clone());
        } else if let Some(prefix) = key.strip_prefix("xmlns:") {
            map.insert(prefix.to_string(), value.clone());
        }
    }
    map
}

fn resolve_qname(name: &str, namespaces: &BTreeMap<String, String>) -> Result<String, String> {
    match name.split_once(':') {
        Some((prefix, local)) => namespaces
            .get(prefix)
            .map(|base| format!("{base}{local}"))
            .ok_or_else(|| format!("the RDF/XML prefix `{prefix}` is not declared")),
        None => namespaces
            .get("")
            .map(|base| format!("{base}{name}"))
            .ok_or_else(|| format!("the RDF/XML element `{name}` has no namespace")),
    }
}

#[derive(Default)]
struct ParserState {
    next_blank: usize,
}

fn parse_subject(
    element: &Element,
    namespaces: &BTreeMap<String, String>,
    language: Option<&str>,
    graph: &mut Graph,
    state: &mut ParserState,
) -> Result<NodeId, String> {
    let subject = if let Some(about) = element.attribute("rdf:about") {
        NodeId::Iri(about.to_string())
    } else if let Some(label) = element.attribute("rdf:nodeID") {
        NodeId::Blank(label.to_string())
    } else if let Some(id) = element.attribute("rdf:ID") {
        NodeId::Iri(format!("#{id}"))
    } else {
        state.next_blank += 1;
        NodeId::Blank(format!("b{}", state.next_blank))
    };
    let local = element.local_name();
    if local != "Description" {
        let type_iri = resolve_qname(&element.name, namespaces)?;
        graph.add_iri(&subject, &format!("{RDF}type"), &type_iri);
    }
    // Property attributes (abbreviated RDF/XML).
    for (key, value) in &element.attributes {
        if key.starts_with("xmlns")
            || key.starts_with("rdf:")
            || key == "xml:lang"
            || key == "xml:base"
        {
            continue;
        }
        let predicate = resolve_qname(key, namespaces)?;
        graph.add_literal(&subject, &predicate, Literal::new(value.clone()));
    }
    let child_language = element.attribute("xml:lang").or(language);
    for child in &element.children {
        parse_property(child, namespaces, &subject, child_language, graph, state)?;
    }
    Ok(subject)
}

fn parse_property(
    element: &Element,
    namespaces: &BTreeMap<String, String>,
    subject: &NodeId,
    language: Option<&str>,
    graph: &mut Graph,
    state: &mut ParserState,
) -> Result<(), String> {
    let namespaces = namespace_map(element, namespaces);
    let predicate = resolve_qname(&element.name, &namespaces)?;
    if let Some(resource) = element.attribute("rdf:resource") {
        graph.add_iri(subject, &predicate, resource);
        return Ok(());
    }
    if let Some(label) = element.attribute("rdf:nodeID") {
        graph.add(
            subject,
            &predicate,
            RdfValue::Node(NodeId::Blank(label.to_string())),
        );
        return Ok(());
    }
    if element.attribute("rdf:parseType") == Some("Resource") {
        state.next_blank += 1;
        let node = NodeId::Blank(format!("b{}", state.next_blank));
        graph.add(subject, &predicate, RdfValue::Node(node.clone()));
        let child_language = element.attribute("xml:lang").or(language);
        for child in &element.children {
            parse_property(child, &namespaces, &node, child_language, graph, state)?;
        }
        return Ok(());
    }
    if element.attribute("rdf:parseType").is_some() {
        return Err(format!(
            "the RDF/XML parseType `{}` is not supported by the iiRDS reader",
            element.attribute("rdf:parseType").unwrap_or("")
        ));
    }
    if !element.children.is_empty() {
        let node = if element.children.len() == 1 {
            let child = &element.children[0];
            let child_namespaces = namespace_map(child, &namespaces);
            parse_subject(
                child,
                &child_namespaces,
                element.attribute("xml:lang").or(language),
                graph,
                state,
            )?
        } else {
            state.next_blank += 1;
            let blank = NodeId::Blank(format!("b{}", state.next_blank));
            let child_language = element.attribute("xml:lang").or(language);
            for child in &element.children {
                parse_property(child, &namespaces, &blank, child_language, graph, state)?;
            }
            blank
        };
        graph.add(subject, &predicate, RdfValue::Node(node));
        return Ok(());
    }
    let literal_language = element
        .attribute("xml:lang")
        .or(language)
        .map(str::to_string);
    let datatype = element.attribute("rdf:datatype").map(str::to_string);
    let text: String = element
        .nodes
        .iter()
        .filter_map(|node| match node {
            XmlNode::Text(text) => Some(text.as_str()),
            XmlNode::Element(_) => None,
        })
        .collect();
    let literal = Literal {
        value: text.trim().to_string(),
        language: literal_language,
        datatype,
    };
    graph.add_literal(subject, &predicate, literal);
    Ok(())
}

/// Read RDF/XML into a graph.
pub fn parse(source: &str) -> Result<Graph, String> {
    let root = xml::parse(source).map_err(|error| format!("the RDF/XML does not load: {error}"))?;
    if root.local_name() != "RDF" {
        return Err(format!(
            "the RDF/XML root is `<{}>`, not `<rdf:RDF>`",
            root.name
        ));
    }
    let namespaces = namespace_map(&root, &BTreeMap::new());
    let mut graph = Graph::new();
    for (prefix, iri) in &namespaces {
        if !prefix.is_empty() {
            graph.add_prefix(prefix, iri);
        }
    }
    let mut state = ParserState::default();
    let root_language = root.attribute("xml:lang");
    for child in &root.children {
        let child_namespaces = namespace_map(child, &namespaces);
        parse_subject(
            child,
            &child_namespaces,
            root_language,
            &mut graph,
            &mut state,
        )?;
    }
    if graph.is_empty() {
        return Err("the RDF/XML contains no triples".to_string());
    }
    Ok(graph)
}

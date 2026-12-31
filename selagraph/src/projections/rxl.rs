//! The RXL (Relaton XML) projection of a document (Extension 3; R4,
//! *Documents and values*: `document.document → rxl`; Extension 9,
//! *Bibliography*).
//!
//! A document's bibliographic record is the node of its `bibdata` slot — a
//! `relaton.bibliographic-item` (or a `bibdata` node) — or, where the document
//! declares none, the first `relaton.bibliographic-item` node of its graph.
//! The projection writes each record as a Relaton XML `<bibdata>` element,
//! the shape of a document's `.rxl` file: its title, identifier, docnumber,
//! edition, date, contributor, language, script, status, copyright, uri,
//! abstract and ext, in the Relaton element order; any other slot is written
//! as its own element. A document with several records is wrapped in a
//! `<relaton-collection>`; one record is the bare `<bibdata>` element of a
//! document's `.rxl` file; a document with no bibliographic record projects
//! an empty `<bibdata>`. Text and attributes are XML escaped and the output
//! is deterministic.

use crate::core::{Document, Node, Value};

use super::{
    collect_nodes, node_language, node_text, scalar_text, type_segment, xml_attribute, xml_text,
};

/// Project a document to Relaton XML (R4, *Documents and values*:
/// `document.document → rxl`).
pub(crate) fn to_rxl(document: &Document) -> String {
    let records = records(&document.root);
    let mut out = String::new();
    match records.as_slice() {
        [record] => write_bibdata(&mut out, record, 0),
        [] => out.push_str("<bibdata type=\"standard\">\n</bibdata>\n"),
        records => {
            out.push_str("<relaton-collection xmlns=\"https://open.ribose.com/relaton-xml\">\n");
            for record in records {
                write_bibdata(&mut out, record, 1);
            }
            out.push_str("</relaton-collection>\n");
        }
    }
    out
}

/// The bibliographic records of the document: the nodes of its `bibdata` slot
/// or its `bibdata` content nodes; else its `relaton.bibliographic-item`
/// nodes; else none.
fn records<'a>(root: &'a Node) -> Vec<&'a Node> {
    let mut records = Vec::new();
    if let Some(value) = root.slots.get("bibdata") {
        record_values(value, &mut records);
    }
    if records.is_empty() {
        for value in &root.content {
            if let Value::Node(child) = value {
                let leaf = type_segment(&child.type_value);
                if leaf == "bibdata" || leaf == "bibliographic-item" || is_bibliographic_item(child)
                {
                    records.push(child);
                }
            }
        }
    }
    if records.is_empty() && is_bibliographic_item(root) {
        records.push(root);
    }
    if records.is_empty() {
        let mut nodes = Vec::new();
        collect_nodes(root, &mut nodes);
        for node in nodes {
            if is_bibliographic_item(node) {
                records.push(node);
            }
        }
    }
    records
}

fn record_values<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => out.push(node),
        Value::List(items) => {
            for item in items {
                record_values(item, out);
            }
        }
        _ => {}
    }
}

fn is_bibliographic_item(node: &Node) -> bool {
    node.type_value == "relaton.bibliographic-item"
        || type_segment(&node.type_value) == "bibliographic-item"
}

/// Write one record as a Relaton XML `<bibdata>` element.
fn write_bibdata(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    out.push_str(&format!(
        "{pad}<bibdata type=\"{}\">\n",
        xml_attribute(&bibdata_type(node))
    ));
    let child = indent + 1;
    let mut written: Vec<&str> = Vec::new();
    if let Some(value) = node.slots.get("title") {
        write_titles(out, value, child);
        written.push("title");
    }
    if let Some(value) = node.slots.get("identifier") {
        write_identifiers(out, value, child);
        written.push("identifier");
    }
    for key in ["docnumber", "edition", "language", "script", "abstract"] {
        if let Some(value) = node.slots.get(key) {
            write_scalar_element(out, key, value, child);
            written.push(key);
        }
    }
    if let Some(value) = node.slots.get("url") {
        write_scalar_element(out, "uri", value, child);
        written.push("url");
    }
    if let Some(value) = node.slots.get("date") {
        write_dates(out, value, child);
        written.push("date");
    }
    if let Some(value) = node.slots.get("contributor") {
        write_contributors(out, value, child);
        written.push("contributor");
    }
    for key in ["status", "copyright", "ext"] {
        if let Some(value) = node.slots.get(key) {
            write_generic(out, key, value, child);
            written.push(key);
        }
    }
    for (key, value) in &node.slots {
        if !written.contains(&key.as_str()) {
            write_generic(out, &element_name(key), value, child);
        }
    }
    out.push_str(&format!("{pad}</bibdata>\n"));
}

/// The `type` attribute of the record: its `kind` or `doctype` slot (of the
/// record or its `ext`), or `standard` where it declares none. An ISO
/// `international-standard` is a Relaton `standard`.
fn bibdata_type(node: &Node) -> String {
    let declared = node
        .slots
        .get("kind")
        .and_then(scalar_text)
        .or_else(|| node.slots.get("doctype").and_then(scalar_text))
        .or_else(|| {
            node.slots
                .get("ext")
                .and_then(|ext| ext_field(ext, "doctype"))
                .and_then(scalar_text)
        });
    match declared {
        Some(kind) => {
            let lower = kind.trim().to_ascii_lowercase();
            if lower.contains("standard") {
                "standard".to_string()
            } else {
                lower.replace(' ', "-")
            }
        }
        None => "standard".to_string(),
    }
}

fn ext_field<'a>(ext: &'a Value, key: &str) -> Option<&'a Value> {
    match ext {
        Value::Node(node) => node.slots.get(key),
        Value::Map(map) => map.get(key),
        _ => None,
    }
}

/// Write the title slot: a localized title becomes one `<title>` per locale,
/// a text a single `<title>`, a node its text with its `type` slot (or
/// `main`) as the title type.
fn write_titles(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::List(items) => {
            for item in items {
                write_titles(out, item, indent);
            }
        }
        Value::Localized(map) => {
            for (locale, text) in map {
                write_title(out, text, Some(locale.as_str()), "main", indent);
            }
        }
        Value::Node(node) => {
            let text = node_text(node);
            if !text.is_empty() {
                let language = node_language(node);
                let kind = node
                    .slots
                    .get("type")
                    .and_then(scalar_text)
                    .unwrap_or_else(|| "main".to_string());
                write_title(out, &text, language.as_deref(), &kind, indent);
            }
        }
        other => {
            if let Some(text) = scalar_text(other) {
                write_title(out, &text, None, "main", indent);
            }
        }
    }
}

fn write_title(out: &mut String, text: &str, language: Option<&str>, kind: &str, indent: usize) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let pad = "  ".repeat(indent);
    let mut attrs = String::new();
    if let Some(language) = language
        .map(str::trim)
        .filter(|language| !language.is_empty())
    {
        attrs.push_str(&format!(" language=\"{}\"", xml_attribute(language)));
    }
    out.push_str(&format!(
        "{pad}<title{attrs} format=\"text/plain\" type=\"{}\">{}</title>\n",
        xml_attribute(kind),
        xml_text(text)
    ));
}

/// Write the identifier slot: a `pubid.*` node becomes a `<docidentifier>`
/// whose type is the flavour (`ISO`, `ISBN`, …) and whose text is its
/// identity, or its number with part and year; a text becomes a
/// `<docidentifier>` with that text.
fn write_identifiers(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::List(items) => {
            for item in items {
                write_identifiers(out, item, indent);
            }
        }
        Value::Node(node) => {
            let text = identifier_text(node);
            if !text.is_empty() {
                let kind = identifier_kind(node);
                write_docidentifier(out, &text, kind.as_deref(), indent);
            }
        }
        other => {
            if let Some(text) = scalar_text(other) {
                write_docidentifier(out, &text, None, indent);
            }
        }
    }
}

fn identifier_kind(node: &Node) -> Option<String> {
    if let Some(flavour) = node.slots.get("flavour").and_then(scalar_text) {
        return Some(flavour.to_ascii_uppercase());
    }
    node.type_value
        .split_once('.')
        .filter(|(model, _)| *model == "pubid")
        .map(|(_, class)| class.to_ascii_uppercase())
}

fn identifier_text(node: &Node) -> String {
    for key in ["identity", "value", "docidentifier"] {
        if let Some(text) = node.slots.get(key).and_then(scalar_text) {
            return text;
        }
    }
    if let Some(number) = ["docnumber", "number", "isbn"]
        .iter()
        .find_map(|key| node.slots.get(*key).and_then(scalar_text))
    {
        let mut text = match identifier_kind(node) {
            Some(kind) => format!("{kind} {number}"),
            None => number,
        };
        if let Some(part) = node.slots.get("partnumber").and_then(scalar_text) {
            text.push('-');
            text.push_str(&part);
        }
        if let Some(year) = node.slots.get("year").and_then(scalar_text) {
            text.push(':');
            text.push_str(&year);
        }
        return text;
    }
    node.id.clone().unwrap_or_else(|| node_text(node))
}

fn write_docidentifier(out: &mut String, text: &str, kind: Option<&str>, indent: usize) {
    let pad = "  ".repeat(indent);
    match kind.map(str::trim).filter(|kind| !kind.is_empty()) {
        Some(kind) => out.push_str(&format!(
            "{pad}<docidentifier type=\"{}\">{}</docidentifier>\n",
            xml_attribute(kind),
            xml_text(text.trim())
        )),
        None => out.push_str(&format!(
            "{pad}<docidentifier>{}</docidentifier>\n",
            xml_text(text.trim())
        )),
    }
}

/// Write a scalar slot as a `<name>` element with its text.
fn write_scalar_element(out: &mut String, name: &str, value: &Value, indent: usize) {
    match value {
        Value::List(items) => {
            for item in items {
                write_scalar_element(out, name, item, indent);
            }
        }
        other => {
            if let Some(text) = scalar_text(other) {
                let pad = "  ".repeat(indent);
                out.push_str(&format!(
                    "{pad}<{name}>{}</{name}>\n",
                    xml_text(text.trim())
                ));
            }
        }
    }
}

/// Write the date slot as `<date type="…"><on>…</on></date>`; a list is one
/// `<date>` per entry.
fn write_dates(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::List(items) => {
            for item in items {
                write_dates(out, item, indent);
            }
        }
        Value::Node(node) => {
            let kind = node
                .slots
                .get("kind")
                .or_else(|| node.slots.get("type"))
                .and_then(scalar_text)
                .unwrap_or_else(|| "published".to_string());
            let pad = "  ".repeat(indent);
            out.push_str(&format!("{pad}<date type=\"{}\">\n", xml_attribute(&kind)));
            let mut written: Vec<&str> = Vec::new();
            for key in ["on", "from", "to"] {
                if let Some(item) = node.slots.get(key) {
                    write_scalar_element(out, key, item, indent + 1);
                    written.push(key);
                }
            }
            for (key, item) in &node.slots {
                if !written
                    .iter()
                    .any(|seen| *seen == key.as_str() || *seen == "kind" || key == "type")
                {
                    write_generic(out, &element_name(key), item, indent + 1);
                }
            }
            if node.slots.is_empty() {
                let text = node_text(node);
                if !text.is_empty() {
                    out.push_str(&format!("{pad}  <on>{}</on>\n", xml_text(text.trim())));
                }
            }
            out.push_str(&format!("{pad}</date>\n"));
        }
        other => {
            if let Some(text) = scalar_text(other) {
                let pad = "  ".repeat(indent);
                out.push_str(&format!(
                    "{pad}<date type=\"published\">\n{pad}  <on>{}</on>\n{pad}</date>\n",
                    xml_text(text.trim())
                ));
            }
        }
    }
}

/// Write the contributor slot: `<contributor><role type="…"/><organization>
/// <name>…</name></organization></contributor>`.
fn write_contributors(out: &mut String, value: &Value, indent: usize) {
    match value {
        Value::List(items) => {
            for item in items {
                write_contributors(out, item, indent);
            }
        }
        Value::Node(node) => write_contributor(out, node, indent),
        other => {
            if let Some(text) = scalar_text(other) {
                let pad = "  ".repeat(indent);
                out.push_str(&format!(
                    "{pad}<contributor>\n{pad}  <organization>\n{pad}    <name>{}</name>\n{pad}  </organization>\n{pad}</contributor>\n",
                    xml_text(text.trim())
                ));
            }
        }
    }
}

fn write_contributor(out: &mut String, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    out.push_str(&format!("{pad}<contributor>\n"));
    let role = node.slots.get("role").and_then(scalar_text);
    if let Some(role) = &role {
        out.push_str(&format!(
            "{pad}  <role type=\"{}\"/>\n",
            xml_attribute(role)
        ));
    }
    let name = node
        .slots
        .get("name")
        .and_then(scalar_text)
        .filter(|name| !name.is_empty())
        .or_else(|| {
            let text = node_text(node);
            (!text.is_empty()).then_some(text)
        });
    if let Some(name) = name {
        let kind = if node.slots.contains_key("person") {
            "person"
        } else {
            "organization"
        };
        out.push_str(&format!("{pad}  <{kind}>\n"));
        out.push_str(&format!("{pad}    <name>{}</name>\n", xml_text(&name)));
        if let Some(abbreviation) = node.slots.get("abbreviation").and_then(scalar_text) {
            out.push_str(&format!(
                "{pad}    <abbreviation>{}</abbreviation>\n",
                xml_text(&abbreviation)
            ));
        }
        out.push_str(&format!("{pad}  </{kind}>\n"));
    }
    for (key, value) in &node.slots {
        if matches!(key.as_str(), "role" | "name" | "abbreviation" | "person") {
            continue;
        }
        write_generic(out, &element_name(key), value, indent + 1);
    }
    out.push_str(&format!("{pad}</contributor>\n"));
}

/// Write a value as an XML element: a list repeats the element, a localized
/// value writes one element per locale tagged with `language`, a map and a
/// node write their entries as child elements, and a scalar is the element's
/// text.
fn write_generic(out: &mut String, name: &str, value: &Value, indent: usize) {
    let pad = "  ".repeat(indent);
    match value {
        Value::List(items) => {
            for item in items {
                write_generic(out, name, item, indent);
            }
        }
        Value::Localized(map) => {
            for (locale, text) in map {
                out.push_str(&format!(
                    "{pad}<{name} language=\"{}\">{}</{name}>\n",
                    xml_attribute(locale),
                    xml_text(text.trim())
                ));
            }
        }
        Value::Map(map) => {
            if map.is_empty() {
                out.push_str(&format!("{pad}<{name}/>\n"));
            } else {
                out.push_str(&format!("{pad}<{name}>\n"));
                for (key, item) in map {
                    write_generic(out, &element_name(key), item, indent + 1);
                }
                out.push_str(&format!("{pad}</{name}>\n"));
            }
        }
        Value::Node(node) => write_generic_node(out, name, node, indent),
        Value::Nil => out.push_str(&format!("{pad}<{name}/>\n")),
        other => {
            if let Some(text) = scalar_text(other) {
                out.push_str(&format!(
                    "{pad}<{name}>{}</{name}>\n",
                    xml_text(text.trim())
                ));
            }
        }
    }
}

fn write_generic_node(out: &mut String, name: &str, node: &Node, indent: usize) {
    let pad = "  ".repeat(indent);
    let text = node
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let has_nested = node
        .content
        .iter()
        .any(|value| !matches!(value, Value::Text(_)));
    if node.slots.is_empty() && !has_nested {
        if text.is_empty() {
            out.push_str(&format!("{pad}<{name}/>\n"));
        } else {
            out.push_str(&format!("{pad}<{name}>{}</{name}>\n", xml_text(&text)));
        }
        return;
    }
    out.push_str(&format!("{pad}<{name}>\n"));
    for (key, value) in &node.slots {
        write_generic(out, &element_name(key), value, indent + 1);
    }
    if !text.is_empty() {
        out.push_str(&format!("{pad}  <text>{}</text>\n", xml_text(&text)));
    }
    for value in &node.content {
        if !matches!(value, Value::Text(_)) {
            write_generic(out, "content", value, indent + 1);
        }
    }
    out.push_str(&format!("{pad}</{name}>\n"));
}

/// An XML element name from a slot name: letters, digits, `-`, `_` and `.`
/// stay; another character becomes `-`; a name that does not start with a
/// letter or `_` takes a leading `_`.
fn element_name(key: &str) -> String {
    let mut name = String::with_capacity(key.len());
    for (index, character) in key.chars().enumerate() {
        let valid = if index == 0 {
            character.is_ascii_alphabetic() || character == '_'
        } else {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        };
        if valid {
            name.push(character);
        } else if index == 0 {
            name.push('_');
            if character.is_ascii_alphanumeric() {
                name.push(character);
            }
        } else {
            name.push('-');
        }
    }
    if name.is_empty() {
        "entry".to_string()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    const BIBDATA: &str = "bibdata {\n  type: relaton.bibliographic-item\n  id: iso-17301-1\n  identifier { type: pubid.iso, docnumber: 17301, partnumber: 1, year: 2016 }\n  title: { en: \"Rice\", fr: \"Riz\" }\n  docnumber: 17301\n  edition: 2\n  date: 2016-05\n  language: en\n  script: latn\n  status { stage: 30, substage: 92 }\n  copyright { from: 2016 }\n  ext { doctype: international-standard }\n}\n\n~~ Scope\n\nBody.\n";

    #[test]
    fn a_document_projects_its_bibdata_to_relaton_xml() {
        let document = document(BIBDATA);
        let rxl = to_rxl(&document);
        assert!(rxl.starts_with("<bibdata type=\"standard\">\n"), "{rxl}");
        assert!(
            rxl.contains("<title language=\"en\" format=\"text/plain\" type=\"main\">Rice</title>"),
            "{rxl}"
        );
        assert!(
            rxl.contains("<title language=\"fr\" format=\"text/plain\" type=\"main\">Riz</title>"),
            "{rxl}"
        );
        assert!(
            rxl.contains("<docidentifier type=\"ISO\">ISO 17301-1:2016</docidentifier>"),
            "{rxl}"
        );
        assert!(rxl.contains("<docnumber>17301</docnumber>"), "{rxl}");
        assert!(rxl.contains("<edition>2</edition>"), "{rxl}");
        assert!(
            rxl.contains("<date type=\"published\">\n    <on>2016-05</on>"),
            "{rxl}"
        );
        assert!(rxl.contains("<language>en</language>"), "{rxl}");
        assert!(rxl.contains("<script>latn</script>"), "{rxl}");
        assert!(rxl.contains("<status>\n    <stage>30</stage>"), "{rxl}");
        assert!(rxl.contains("<copyright>\n    <from>2016</from>"), "{rxl}");
        assert!(
            rxl.contains("<ext>\n    <doctype>international-standard</doctype>"),
            "{rxl}"
        );
        assert!(rxl.ends_with("</bibdata>\n"), "{rxl}");
        assert_eq!(to_rxl(&document), rxl, "RXL is deterministic");
        assert_eq!(
            crate::projections::project(&document, "rxl").unwrap(),
            rxl.into_bytes()
        );
    }

    #[test]
    fn a_document_without_a_bibdata_slot_projects_its_bibliographic_item() {
        let document = document(
            "~~ Scope\n\n{\ntype: relaton.bibliographic-item\nid: iso712\ntitle: Cereals\nidentifier { docnumber: 712 }\n}\n",
        );
        let rxl = to_rxl(&document);
        assert!(rxl.starts_with("<bibdata type=\"standard\">\n"), "{rxl}");
        assert!(
            rxl.contains("<title format=\"text/plain\" type=\"main\">Cereals</title>"),
            "{rxl}"
        );
        assert!(rxl.contains("<docidentifier>712</docidentifier>"), "{rxl}");
    }

    #[test]
    fn a_contributor_is_written_as_role_and_organization() {
        let document = document(
            "bibdata {\n  title: Rice\n  contributor { name: ISO/TC 34, role: technical-committee }\n}\n",
        );
        let rxl = to_rxl(&document);
        assert!(rxl.contains("<contributor>\n"), "{rxl}");
        assert!(
            rxl.contains("<role type=\"technical-committee\"/>"),
            "{rxl}"
        );
        assert!(
            rxl.contains("<organization>\n      <name>ISO/TC 34</name>"),
            "{rxl}"
        );
    }

    #[test]
    fn several_bibliographic_records_are_a_relaton_collection() {
        let document = document(
            "{\ntype: relaton.bibliographic-item\nid: iso712\ntitle: Cereals\n}\n\n{\ntype: relaton.bibliographic-item\nid: iso6646\ntitle: Rice\n}\n",
        );
        let rxl = to_rxl(&document);
        assert!(
            rxl.starts_with("<relaton-collection xmlns=\"https://open.ribose.com/relaton-xml\">\n"),
            "{rxl}"
        );
        assert!(rxl.contains("<bibdata type=\"standard\">"), "{rxl}");
        assert!(rxl.contains(">Cereals</title>"), "{rxl}");
        assert!(rxl.contains(">Rice</title>"), "{rxl}");
        assert!(rxl.ends_with("</relaton-collection>\n"), "{rxl}");
    }

    #[test]
    fn a_document_with_a_bibdata_slot_and_bibliography_items_projects_the_bibdata() {
        let document = document(
            "bibdata {\n  id: self\n  title: The document\n}\n\n~~ References\n\n{\ntype: relaton.bibliographic-item\nid: iso712\ntitle: Cereals\n}\n",
        );
        let rxl = to_rxl(&document);
        assert!(!rxl.contains("<relaton-collection"), "{rxl}");
        assert!(rxl.contains(">The document</title>"), "{rxl}");
        assert!(!rxl.contains("Cereals"), "{rxl}");
    }

    #[test]
    fn rxl_escapes_its_text_and_attributes() {
        let document = document(
            "bibdata {\n  id: a-b\n  title: \"a < b & c\"\n  identifier { type: pubid.iso, docnumber: 1, partnumber: 2 }\n  ext { doctype: \"x < y\" }\n}\n",
        );
        let rxl = to_rxl(&document);
        assert!(rxl.contains("a &lt; b &amp; c"), "{rxl}");
        assert!(rxl.contains("<doctype>x &lt; y</doctype>"), "{rxl}");
    }

    #[test]
    fn an_empty_document_projects_an_empty_bibdata() {
        let document = document("~~ Scope\n\nBody.\n");
        assert_eq!(
            to_rxl(&document),
            "<bibdata type=\"standard\">\n</bibdata>\n"
        );
    }
}

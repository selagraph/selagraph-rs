//! The XML document-standards surfaces: NISO STS, JATS 1.4, DITA 1.3/2.0
//! preview and S1000D Issue 6/7 (data module and BREX).
//!
//! One reader and one writer serve the four standards because they carry the
//! same document shape: metadata in a front section, nested sections with
//! paragraphs, lists, tables, figures, formulas, code and references. The
//! flavor selects the element names, the root element, the namespace and the
//! metadata mapping.
//!
//! What survives a round trip: section nesting, section identifiers and
//! titles, paragraphs with common inline markup (emphasis, strong, code,
//! cross-references, links, footnotes, inline formulas), lists, tables with
//! their header rows, figures with their path, title and alternative text,
//! code blocks, admonitions, quotes with attribution, the bibliographic
//! entries and the document metadata listed for each flavor below.
//!
//! What is reported as a loss: any node type, slot, inline construct, raw
//! block or expression the standard has no element or attribute for names its
//! path in the loss report; the content is kept as escaping text where the
//! format still allows it. NISO STS and JATS 1.4 carry the ISO document
//! model; DITA exports a single topic (a DITA map round-trips as typed
//! `dita.topicref` nodes); S1000D exports a data module by default and a BREX
//! when the document carries `s1000d.brex-rule` nodes or the `s1000d-kind:
//! brex` metadata.

use crate::core::{child_path, Document, Node, Value};
use crate::data::xml::{self, Element, XmlNode};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline;
use crate::interop::support::{
    check_xml_root, content_text, element_child, element_children, element_find, element_find_all,
    element_text_content, escape_attr, escape_text, leaf, node_text, sel_inline_to_xml, slot_text,
    split_row_cells, value_text, XmlFlavor,
};
use crate::projections::Loss;

const JATS_NS: &str = "http://jats.nlm.nih.gov/ns/archiving/1.4/";
const NISO_STS_NS: &str = "http://www.niso.org/schemas/sts/1.2";
const DITA_TOPIC_NS: &str = "urn:oasis:names:tc:dita:xsd:topic.xsd:1.3";
const DITA_MAP_NS: &str = "urn:oasis:names:tc:dita:xsd:map.xsd:1.3";
const S1000D_NS: &str = "http://www.s1000d.org/S1000D_6/xml_schema_flat";

// --- import -----------------------------------------------------------------

/// Read a NISO STS, JATS, DITA or S1000D XML document into the surface
/// document model.
pub fn parse(flavor: XmlFlavor, source: &str) -> Result<SurfaceDoc, String> {
    let root = xml::parse(source)?;
    match flavor {
        XmlFlavor::Jats => import_jats(&root),
        XmlFlavor::NisoSts => import_niso_sts(&root),
        XmlFlavor::Dita => import_dita(&root),
        XmlFlavor::S1000d => import_s1000d(&root),
        XmlFlavor::Xliff => Err("XLIFF has its own adapter".to_string()),
    }
}

fn push_meta(doc: &mut SurfaceDoc, key: &str, value: &str) {
    let value = value.trim();
    if !value.is_empty() {
        doc.meta
            .push((key.to_string(), inline::quote_sel_string(value)));
    }
}

fn import_jats(root: &Element) -> Result<SurfaceDoc, String> {
    check_xml_root(root, "JATS 1.4", &["article"], &["jats"])?;
    let mut doc = SurfaceDoc::iso_standard();
    if let Some(version) = root.attribute("dtd-version") {
        push_meta(&mut doc, "jats-version", version);
    } else {
        push_meta(&mut doc, "jats-version", "1.4");
    }
    if let Some(article_type) = root.attribute("article-type") {
        push_meta(&mut doc, "article-type", article_type);
    }
    if let Some(element) = element_find(root, "article-title") {
        doc.title = Some(element_text_content(element));
    }
    if let Some(element) = element_find(root, "journal-title") {
        push_meta(&mut doc, "journal-title", &element_text_content(element));
    }
    for element in &root.children {
        if element.local_name() == "front" {
            let mut ids = Vec::new();
            element_find_all(element, "article-id", &mut ids);
            for id in ids {
                let kind = id.attribute("pub-id-type").unwrap_or("id");
                let key = if kind == "id" {
                    "article-id".to_string()
                } else {
                    format!("{kind}-id")
                };
                push_meta(&mut doc, &key, &element_text_content(id));
            }
            for key in ["volume", "issue", "fpage", "lpage"] {
                if let Some(found) = element_find(element, key) {
                    push_meta(&mut doc, key, &element_text_content(found));
                }
            }
            if let Some(year) = element_find(element, "year") {
                push_meta(&mut doc, "year", &element_text_content(year));
            }
        }
    }
    if let Some(front) = element_child(root, "front") {
        if let Some(abstract_node) = element_find(front, "abstract") {
            let blocks = blocks_from_children(abstract_node, XmlFlavor::Jats, 3);
            if !blocks.is_empty() {
                let (type_value, region) = Block::heading_type("Abstract", 2);
                let mut slots = Vec::new();
                if let Some(region) = region {
                    slots.push(("title-from".to_string(), region.to_string()));
                }
                doc.blocks.push(Block::Section {
                    depth: 2,
                    title: if region.is_some() {
                        None
                    } else {
                        Some("Abstract".to_string())
                    },
                    id: abstract_node.attribute("id").map(str::to_string),
                    type_value,
                    slots,
                    blocks,
                });
            }
        }
    }
    if let Some(body) = element_child(root, "body") {
        doc.blocks
            .extend(blocks_from_children(body, XmlFlavor::Jats, 2));
    }
    if let Some(back) = element_child(root, "back") {
        doc.blocks
            .extend(blocks_from_children(back, XmlFlavor::Jats, 2));
    }
    Ok(doc)
}

fn import_niso_sts(root: &Element) -> Result<SurfaceDoc, String> {
    check_xml_root(root, "NISO STS", &["standard"], &["niso.org/schemas/sts"])?;
    let mut doc = SurfaceDoc::iso_standard();
    for attribute in [
        "standard-development-stage",
        "standard-type",
        "standard-version",
    ] {
        if let Some(value) = root.attribute(attribute) {
            push_meta(&mut doc, &attribute.replace('-', "_"), value);
        }
    }
    if let Some(front) = element_child(root, "front") {
        let meta = element_child(front, "std-meta");
        if let Some(std_meta) = meta {
            if let Some(title_wrap) = element_find(std_meta, "title-wrap") {
                if let Some(title) = element_child(title_wrap, "title") {
                    doc.title = Some(element_text_content(title));
                }
            }
            if let Some(ident) = element_find(std_meta, "std-ident") {
                if let Some(designation) = element_child(ident, "designation") {
                    push_meta(&mut doc, "designation", &element_text_content(designation));
                }
                for identifier in element_children(ident, "identifier") {
                    let kind = identifier.attribute("content-type").unwrap_or("docnumber");
                    push_meta(&mut doc, kind, &element_text_content(identifier));
                }
                if let Some(document_number) = element_child(ident, "docnumber") {
                    push_meta(
                        &mut doc,
                        "docnumber",
                        &element_text_content(document_number),
                    );
                }
            }
            for key in ["edition", "language"] {
                if let Some(found) = element_find(std_meta, key) {
                    push_meta(&mut doc, key, &element_text_content(found));
                }
            }
        }
    }
    if let Some(body) = element_child(root, "body") {
        doc.blocks
            .extend(blocks_from_children(body, XmlFlavor::NisoSts, 2));
    }
    if let Some(back) = element_child(root, "back") {
        doc.blocks
            .extend(blocks_from_children(back, XmlFlavor::NisoSts, 2));
    }
    Ok(doc)
}

fn import_dita(root: &Element) -> Result<SurfaceDoc, String> {
    check_xml_root(root, "DITA", &["topic", "map"], &["oasis:names:tc:dita"])?;
    let mut doc = SurfaceDoc::iso_standard();
    let namespace = root.attribute("xmlns").unwrap_or("").to_string();
    let version = if namespace.contains(":2.0") {
        "2.0"
    } else {
        "1.3"
    };
    push_meta(&mut doc, "dita-version", version);
    let local = root.local_name();
    if local == "map" {
        push_meta(&mut doc, "dita-kind", "map");
        if let Some(title) = element_child(root, "title") {
            doc.title = Some(element_text_content(title));
        }
        for topicref in element_children(root, "topicref") {
            let href = topicref.attribute("href").unwrap_or("");
            let navtitle = topicref
                .attribute("navtitle")
                .map(str::to_string)
                .or_else(|| element_find(topicref, "navtitle").map(element_text_content))
                .unwrap_or_else(|| href.to_string());
            doc.blocks.push(Block::Typed {
                type_value: "dita.topicref".to_string(),
                id: None,
                title: Some(inline::quote_sel_string(&navtitle)),
                slots: vec![("href".to_string(), inline::quote_sel_string(href))],
                blocks: Vec::new(),
            });
        }
        return Ok(doc);
    }
    push_meta(&mut doc, "dita-kind", "topic");
    if let Some(id) = root.attribute("id") {
        push_meta(&mut doc, "dita-topic-id", id);
    }
    if let Some(title) = element_child(root, "title") {
        doc.title = Some(element_text_content(title));
    }
    if let Some(body) = element_child(root, "body") {
        doc.blocks
            .extend(blocks_from_children(body, XmlFlavor::Dita, 2));
    }
    Ok(doc)
}

fn import_s1000d(root: &Element) -> Result<SurfaceDoc, String> {
    check_xml_root(root, "S1000D", &["dmodule", "brex"], &["s1000d"])?;
    let mut doc = SurfaceDoc::iso_standard();
    if let Some(id) = root.attribute("id") {
        push_meta(&mut doc, "dmodule-id", id);
    }
    read_s1000d_ident_meta(root, &mut doc);
    if root.local_name() == "brex" {
        push_meta(&mut doc, "s1000d-kind", "brex");
        if let Some(title) = element_find(root, "techName") {
            doc.title = Some(element_text_content(title));
        }
        let mut rules = Vec::new();
        for name in ["structureObjectRule", "objectUseRule"] {
            element_find_all(root, name, &mut rules);
        }
        for rule in rules {
            let is_structure = rule.local_name() == "structureObjectRule";
            let id = rule
                .attribute("structureObjectRuleId")
                .or_else(|| rule.attribute("objectUseRuleId"))
                .or_else(|| rule.attribute("id"))
                .unwrap_or("rule");
            let mut slots = Vec::new();
            if let Some(path) = rule.attribute("objectPath") {
                slots.push(("object-path".to_string(), inline::quote_sel_string(path)));
            }
            if let Some(flag) = rule.attribute("allowedObjectFlag") {
                slots.push(("allowed".to_string(), (flag == "1").to_string()));
            }
            slots.push((
                "rule-kind".to_string(),
                inline::quote_sel_string(if is_structure {
                    "structure"
                } else {
                    "object-use"
                }),
            ));
            let description = element_find(rule, "objectUse")
                .or_else(|| element_find(rule, "objectDescription"))
                .map(element_text_content)
                .unwrap_or_default();
            if !description.is_empty() {
                slots.push((
                    "description".to_string(),
                    inline::quote_sel_string(&description),
                ));
            }
            doc.blocks.push(Block::Typed {
                type_value: "s1000d.brex-rule".to_string(),
                id: Some(id.to_string()),
                title: Some(inline::quote_sel_string(id)),
                slots,
                blocks: Vec::new(),
            });
        }
        return Ok(doc);
    }
    push_meta(&mut doc, "s1000d-kind", "dmodule");
    if let Some(title) = element_find(root, "techName") {
        doc.title = Some(element_text_content(title));
    }
    if let Some(content) = element_child(root, "content") {
        doc.blocks
            .extend(blocks_from_children(content, XmlFlavor::S1000d, 2));
    }
    Ok(doc)
}

/// Read the `identAndStatusSection` data-module metadata shared by a data
/// module and a BREX: the `dmCode` attributes, the language/country, the
/// issue number/in-work, the issue year and the `techName` title.
fn read_s1000d_ident_meta(root: &Element, doc: &mut SurfaceDoc) {
    let Some(section) = element_find(root, "identAndStatusSection") else {
        return;
    };
    let mut dm_codes = Vec::new();
    element_find_all(section, "dmCode", &mut dm_codes);
    if let Some(code) = dm_codes.first() {
        for attribute in [
            "modelIdentCode",
            "systemDiffCode",
            "systemCode",
            "subSystemCode",
            "subSubSystemCode",
            "assyCode",
            "disassyCode",
            "disassyCodeVariant",
            "infoCode",
            "infoCodeVariant",
            "itemLocationCode",
        ] {
            if let Some(value) = code.attribute(attribute) {
                let key = format!(
                    "dmcode-{}",
                    attribute
                        .chars()
                        .enumerate()
                        .flat_map(|(index, character)| {
                            if character.is_ascii_uppercase() && index > 0 {
                                vec!['-', character.to_ascii_lowercase()]
                            } else {
                                vec![character.to_ascii_lowercase()]
                            }
                        })
                        .collect::<String>()
                );
                push_meta(doc, &key, value);
            }
        }
    }
    if let Some(language) = element_find(section, "language") {
        if let Some(value) = language.attribute("languageIsoCode") {
            push_meta(doc, "language", value);
        }
        if let Some(value) = language.attribute("countryIsoCode") {
            push_meta(doc, "country", value);
        }
    }
    if let Some(issue) = element_find(section, "issueInfo") {
        if let Some(value) = issue.attribute("issueNumber") {
            push_meta(doc, "issue-number", value);
        }
        if let Some(value) = issue.attribute("inWork") {
            push_meta(doc, "in-work", value);
        }
    }
    if let Some(date) = element_find(section, "issueDate") {
        if let Some(value) = date.attribute("year") {
            push_meta(doc, "year", value);
        }
    }
}

/// Read child elements of a container into surface blocks.
fn blocks_from_children(element: &Element, flavor: XmlFlavor, depth: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    for child in &element.children {
        let mut produced = block_from_element(child, flavor, depth);
        blocks.append(&mut produced);
    }
    blocks
}

fn block_from_element(element: &Element, flavor: XmlFlavor, depth: usize) -> Vec<Block> {
    let name = element.local_name();
    let depth = depth.clamp(2, 6);
    match name {
        "title" | "article-title" | "journal-title" | "label" | "caption" => Vec::new(),
        "sec" | "section" | "topic" | "levelledPara" | "proceduralStep" => {
            if name == "levelledPara" && element_child(element, "title").is_none() {
                return blocks_from_children(element, flavor, depth);
            }
            let title = element_child(element, "title")
                .map(element_text_content)
                .unwrap_or_default();
            let (type_value, region) = Block::heading_type(&title, depth);
            let mut slots = Vec::new();
            if let Some(region) = region {
                slots.push(("title-from".to_string(), region.to_string()));
            }
            if let Some(locale) = element.attribute("xml:lang") {
                slots.push(("locale".to_string(), inline::quote_sel_string(locale)));
            }
            let blocks = blocks_from_children(element, flavor, depth + 1);
            vec![Block::Section {
                depth,
                title: if region.is_some() {
                    None
                } else {
                    Some(inline::escape_sel_inline(&title))
                },
                id: element.attribute("id").map(str::to_string),
                type_value,
                slots,
                blocks,
            }]
        }
        "p" | "para" | "subpara" | "simple-para" => {
            let text = xml_inline(element);
            if text.trim().is_empty() {
                Vec::new()
            } else {
                vec![Block::Paragraph { text }]
            }
        }
        "list" | "ul" | "ol" | "randomList" | "sequentialList" | "itemizedlist" | "orderedlist"
        | "simpleList" => {
            let ordered = matches!(name, "ol" | "orderedlist" | "sequentialList")
                || element
                    .attribute("list-type")
                    .is_some_and(|value| matches!(value, "order" | "ordered" | "numbered"));
            let mut items = Vec::new();
            for child in &element.children {
                if matches!(
                    child.local_name(),
                    "list-item" | "li" | "listItem" | "member"
                ) {
                    let item = child
                        .children
                        .first()
                        .filter(|first| {
                            matches!(first.local_name(), "p" | "para" | "listItem" | "list-item")
                        })
                        .map(xml_inline)
                        .unwrap_or_else(|| xml_inline(child));
                    if !item.trim().is_empty() {
                        items.push(item.trim().to_string());
                    }
                }
            }
            if items.is_empty() {
                Vec::new()
            } else {
                // A list becomes a typed `list` node with its items as
                // content, so the list structure survives the Selagraph
                // graph (the bare `- item` line form does not keep the list
                // node).
                let blocks = items
                    .into_iter()
                    .map(|item| Block::Paragraph { text: item })
                    .collect();
                vec![Block::Typed {
                    type_value: "list".to_string(),
                    id: None,
                    title: None,
                    slots: vec![("ordered".to_string(), ordered.to_string())],
                    blocks,
                }]
            }
        }
        "table-wrap" | "table" | "informaltable" => {
            let table = if name == "table-wrap" {
                element_find(element, "table").unwrap_or(element)
            } else {
                element
            };
            let mut row_elements = Vec::new();
            for row_name in ["tr", "row"] {
                element_find_all(table, row_name, &mut row_elements);
            }
            let header = element_find(table, "thead");
            let mut header_row_elements = Vec::new();
            if let Some(thead) = header {
                element_find_all(thead, "tr", &mut header_row_elements);
                element_find_all(thead, "row", &mut header_row_elements);
            }
            let header_count = if header_row_elements.is_empty() { 0 } else { 1 };
            let mut rows = Vec::new();
            for row in row_elements {
                let mut cells = Vec::new();
                for cell in &row.children {
                    if matches!(cell.local_name(), "td" | "th" | "entry") {
                        let text = xml_inline(cell);
                        cells.push(inline::escape_sel_inline(text.trim()).replace('|', "\\|"));
                    }
                }
                if !cells.is_empty() {
                    rows.push(cells.join(" | "));
                }
            }
            let title = element
                .children
                .iter()
                .find(|child| child.local_name() == "caption")
                .and_then(|caption| {
                    element_child(caption, "title")
                        .or_else(|| element_child(caption, "p"))
                        .or(Some(caption))
                })
                .map(|title| inline::escape_sel_inline(&element_text_content(title)))
                .or_else(|| {
                    element_child(element, "title")
                        .map(|title| inline::escape_sel_inline(&element_text_content(title)))
                });
            vec![Block::Table {
                id: element
                    .attribute("id")
                    .or_else(|| element.attribute("xml:id"))
                    .map(str::to_string),
                title,
                header_rows: Some(header_count),
                rows,
            }]
        }
        "fig" | "figure" => {
            let graphic =
                element_find(element, "graphic").or_else(|| element_find(element, "image"));
            let path = graphic
                .and_then(|graphic| {
                    graphic
                        .attribute("xlink:href")
                        .or_else(|| graphic.attribute("href"))
                        .or_else(|| graphic.attribute("fileref"))
                        .or_else(|| graphic.attribute("infoEntityIdent"))
                })
                .unwrap_or("")
                .to_string();
            let title = element
                .children
                .iter()
                .find(|child| child.local_name() == "caption")
                .and_then(|caption| element_child(caption, "title"))
                .map(element_text_content)
                .or_else(|| element_child(element, "title").map(element_text_content));
            let alt = element
                .attribute("alt")
                .or_else(|| {
                    element
                        .children
                        .iter()
                        .find(|child| child.local_name() == "alt-text")
                        .map(|_| "")
                })
                .unwrap_or("");
            vec![Block::Figure {
                id: element
                    .attribute("id")
                    .or_else(|| element.attribute("xml:id"))
                    .map(str::to_string),
                title: title.map(|title| inline::escape_sel_inline(&title)),
                path,
                alt: alt.to_string(),
            }]
        }
        "preformat" | "codeblock" | "verbatim" | "programlisting" | "screen" => {
            let language = element
                .attribute("outputclass")
                .or_else(|| element.attribute("language"))
                .map(str::to_string);
            vec![Block::Code {
                id: element
                    .attribute("id")
                    .or_else(|| element.attribute("xml:id"))
                    .map(str::to_string),
                title: element_child(element, "title")
                    .map(|title| inline::escape_sel_inline(&element_text_content(title))),
                language,
                text: raw_element_text(element),
            }]
        }
        "disp-formula" | "formula" | "equation" => {
            let formula = element
                .children
                .iter()
                .find(|child| child.local_name() == "tex-math")
                .map(element_text_content)
                .unwrap_or_else(|| element_text_content(element));
            vec![Block::Paragraph {
                text: format!(
                    "{{ type: math.formula, surface: asciimath | {} }}",
                    inline::escape_sel_inline(&formula)
                ),
            }]
        }
        "disp-quote" | "lq" | "quote" | "blockquote" => {
            let author = element_find(element, "attrib").map(element_text_content);
            let mut blocks = Vec::new();
            for child in &element.children {
                if child.local_name() != "attrib" {
                    blocks.extend(block_from_element(child, flavor, depth));
                }
            }
            blocks.retain(|block| !matches!(block, Block::Section { .. }));
            vec![Block::Quote {
                id: element
                    .attribute("id")
                    .or_else(|| element.attribute("xml:id"))
                    .map(str::to_string),
                author: author.map(|author| inline::escape_sel_inline(&author)),
                source: None,
                locality: None,
                blocks,
            }]
        }
        "boxed-text" | "note" | "warning" | "caution" | "tip" | "important" | "example" => {
            let kind = if name == "boxed-text" || name == "example" {
                "note".to_string()
            } else {
                name.to_string()
            };
            let mut blocks = blocks_from_children(element, flavor, depth);
            if blocks.is_empty() {
                let text = xml_inline(element);
                if !text.trim().is_empty() {
                    blocks.push(Block::Paragraph {
                        text: text.trim().to_string(),
                    });
                }
            }
            if name == "example" {
                vec![Block::Example {
                    id: element
                        .attribute("id")
                        .or_else(|| element.attribute("xml:id"))
                        .map(str::to_string),
                    title: element_child(element, "title")
                        .map(|title| inline::escape_sel_inline(&element_text_content(title))),
                    blocks,
                }]
            } else {
                vec![Block::Admonition {
                    kind,
                    id: element
                        .attribute("id")
                        .or_else(|| element.attribute("xml:id"))
                        .map(str::to_string),
                    title: element_child(element, "title")
                        .map(|title| inline::escape_sel_inline(&element_text_content(title))),
                    blocks,
                }]
            }
        }
        "ref-list" | "references" | "bibliography" => {
            let mut blocks = Vec::new();
            for reference in &element.children {
                if matches!(reference.local_name(), "ref" | "reference") {
                    let id = reference
                        .attribute("id")
                        .or_else(|| reference.attribute("xml:id"))
                        .unwrap_or("ref")
                        .to_string();
                    let text = element_text_content(reference);
                    blocks.push(Block::BibliographyEntry {
                        id,
                        title: String::new(),
                        text: inline::escape_sel_inline(&text),
                    });
                }
            }
            blocks
        }
        "ref" | "reference" => {
            let id = element
                .attribute("id")
                .or_else(|| element.attribute("xml:id"))
                .unwrap_or("ref")
                .to_string();
            vec![Block::BibliographyEntry {
                id,
                title: String::new(),
                text: inline::escape_sel_inline(&element_text_content(element)),
            }]
        }
        "abstract"
        | "body"
        | "back"
        | "content"
        | "description"
        | "procedure"
        | "mainProcedure"
        | "dmAddressItems"
        | "identAndStatusSection"
        | "front" => blocks_from_children(element, flavor, depth),
        _ => {
            // Unknown elements are kept as paragraphs; the loss report names
            // them.
            let text = xml_inline(element);
            if text.trim().is_empty() {
                Vec::new()
            } else {
                vec![Block::Paragraph {
                    text: inline::escape_sel_inline(text.trim()),
                }]
            }
        }
    }
}

fn raw_element_text(element: &Element) -> String {
    let mut out = String::new();
    fn walk(element: &Element, out: &mut String) {
        for node in &element.nodes {
            match node {
                XmlNode::Text(text) => out.push_str(text),
                XmlNode::Element(child) => walk(child, out),
            }
        }
    }
    walk(element, &mut out);
    out
}

fn xml_inline(element: &Element) -> String {
    crate::interop::support::xml_element_inline(element)
}

// --- export -----------------------------------------------------------------

/// One export state of the XML standards writer.
struct Export {
    flavor: XmlFlavor,
    out: String,
    losses: Vec<Loss>,
    refs: Vec<(String, String)>,
    /// The DITA version the writer emits (`1.3` or `2.0`).
    dita_version: String,
}

impl Export {
    fn new(flavor: XmlFlavor) -> Self {
        Export {
            flavor,
            out: String::new(),
            losses: Vec::new(),
            refs: Vec::new(),
            dita_version: "1.3".to_string(),
        }
    }

    fn loss(&mut self, path: impl Into<String>, reason: impl Into<String>) {
        self.losses.push(Loss {
            path: path.into(),
            reason: reason.into(),
        });
    }

    fn format_name(&self) -> &'static str {
        self.flavor.name()
    }

    fn dita_v2(&self) -> bool {
        self.dita_version.starts_with("2.")
    }

    fn inline(&mut self, text: &str, path: &str) -> String {
        sel_inline_to_xml(text, self.flavor, path, &mut self.losses)
    }
}

/// Project a document to one of the XML standards, reporting every construct
/// the standard cannot carry.
pub fn write(flavor: XmlFlavor, document: &Document) -> (String, Vec<Loss>) {
    let mut export = Export::new(flavor);
    match flavor {
        XmlFlavor::Jats => write_jats(document, &mut export),
        XmlFlavor::NisoSts => write_niso_sts(document, &mut export),
        XmlFlavor::Dita => write_dita(document, &mut export),
        XmlFlavor::S1000d => write_s1000d(document, &mut export),
        XmlFlavor::Xliff => {}
    }
    (export.out, export.losses)
}

fn root_title(document: &Document) -> Option<String> {
    slot_text(&document.root, "title")
}

fn root_meta(document: &Document) -> Vec<(String, String)> {
    let mut meta = Vec::new();
    if let Some(Value::Node(node)) = document.root.slots.get("meta") {
        for (key, value) in &node.slots {
            if let Some(text) = value_text(value) {
                meta.push((key.clone(), text));
            }
        }
    }
    for (key, value) in &document.root.slots {
        if key == "title" || key == "meta" {
            continue;
        }
        if let Some(text) = value_text(value) {
            meta.push((key.clone(), text));
        }
    }
    meta
}

fn meta_value(meta: &[(String, String)], key: &str) -> Option<String> {
    meta.iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.clone())
}

/// Report every metadata field the writer does not map to an element or
/// attribute of the flavor.
fn report_unused_meta(export: &mut Export, meta: &[(String, String)], used: &[&str]) {
    for (key, _) in meta {
        if !used.contains(&key.as_str()) {
            export.loss(
                format!("document.meta.{key}"),
                format!(
                    "the metadata field `{key}` has no {} element or attribute",
                    export.format_name()
                ),
            );
        }
    }
}

fn root_attributes(document: &Document) -> String {
    let mut attributes = String::new();
    if let Some(locale) = &document.root.locale {
        attributes.push_str(&format!(" xml:lang=\"{}\"", escape_attr(locale)));
    }
    attributes
}

fn write_jats(document: &Document, export: &mut Export) {
    let meta = root_meta(document);
    let title = root_title(document).unwrap_or_default();
    export
        .out
        .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let article_type = escape_attr(
        &meta_value(&meta, "article-type").unwrap_or_else(|| "research-article".to_string()),
    );
    let root_attrs = root_attributes(document);
    export.out.push_str(&format!(
        "<article article-type=\"{article_type}\" dtd-version=\"1.4\" xmlns=\"{JATS_NS}\" xmlns:xlink=\"http://www.w3.org/1999/xlink\"{root_attrs}>\n"
    ));
    export.out.push_str("  <front>\n    <journal-meta>\n");
    let journal = meta_value(&meta, "journal-title").unwrap_or_else(|| title.clone());
    let journal = export.inline(&journal, "document.meta.journal-title");
    export.out.push_str(&format!(
        "      <journal-title-group><journal-title>{journal}</journal-title></journal-title-group>\n"
    ));
    export
        .out
        .push_str("    </journal-meta>\n    <article-meta>\n      <title-group>\n");
    let title_xml = export.inline(&title, "document.title");
    export.out.push_str(&format!(
        "        <article-title>{title_xml}</article-title>\n"
    ));
    export.out.push_str("      </title-group>\n");
    for key in ["doi", "pmid", "pmcid", "article-id"] {
        if let Some(value) = meta_value(&meta, &format!("{key}-id"))
            .or_else(|| meta_value(&meta, key))
            .or_else(|| {
                (key == "article-id")
                    .then(|| document.root.id.clone())
                    .flatten()
            })
        {
            let kind = key.trim_end_matches("-id");
            export.out.push_str(&format!(
                "      <article-id pub-id-type=\"{}\">{}</article-id>\n",
                escape_attr(if kind == "article" { "selagraph" } else { kind }),
                escape_text(&value)
            ));
        }
    }
    for key in ["volume", "issue", "fpage", "lpage"] {
        if let Some(value) = meta_value(&meta, key) {
            export
                .out
                .push_str(&format!("      <{key}>{}</{key}>\n", escape_text(&value)));
        }
    }
    if let Some(year) = meta_value(&meta, "year") {
        export.out.push_str(&format!(
            "      <pub-date><year>{}</year></pub-date>\n",
            escape_text(&year)
        ));
    }
    export
        .out
        .push_str("    </article-meta>\n  </front>\n  <body>\n");
    report_unused_meta(
        export,
        &meta,
        &[
            "article-type",
            "journal-title",
            "doi-id",
            "pmid-id",
            "pmcid-id",
            "article-id",
            "volume",
            "issue",
            "fpage",
            "lpage",
            "year",
            "jats-version",
        ],
    );
    let mut content = String::new();
    write_jats_content(
        &document.root.content,
        "document",
        4,
        document,
        export,
        &mut content,
    );
    export.out.push_str(&content);
    export.out.push_str("  </body>\n");
    if !export.refs.is_empty() {
        export.out.push_str("  <back>\n    <ref-list>\n");
        for (id, citation) in std::mem::take(&mut export.refs) {
            if id.is_empty() {
                export.out.push_str(&format!(
                    "      <ref><mixed-citation>{}</mixed-citation></ref>\n",
                    escape_text(&citation)
                ));
            } else {
                export.out.push_str(&format!(
                    "      <ref id=\"{}\"><mixed-citation>{}</mixed-citation></ref>\n",
                    escape_attr(&id),
                    escape_text(&citation)
                ));
            }
        }
        export.out.push_str("    </ref-list>\n  </back>\n");
    }
    export.out.push_str("</article>\n");
}

fn write_niso_sts(document: &Document, export: &mut Export) {
    let meta = root_meta(document);
    let title = root_title(document).unwrap_or_default();
    export
        .out
        .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let mut standard_attributes = String::new();
    if let Some(stage) = meta_value(&meta, "standard_development_stage")
        .or_else(|| meta_value(&meta, "standard-development-stage"))
    {
        standard_attributes.push_str(&format!(
            " standard-development-stage=\"{}\"",
            escape_attr(&stage)
        ));
    }
    if let Some(version) =
        meta_value(&meta, "standard_version").or_else(|| meta_value(&meta, "standard-version"))
    {
        standard_attributes.push_str(&format!(" standard-version=\"{}\"", escape_attr(&version)));
    }
    let standard_type =
        escape_attr(&meta_value(&meta, "standard_type").unwrap_or_else(|| "iso".to_string()));
    let root_attrs = root_attributes(document);
    export.out.push_str(&format!(
        "<standard xmlns=\"{NISO_STS_NS}\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" standard-type=\"{standard_type}\"{standard_attributes}{root_attrs}>\n"
    ));
    export.out.push_str("  <front>\n    <std-meta>\n");
    let title_xml = export.inline(&title, "document.title");
    export.out.push_str(&format!(
        "      <title-wrap xml:lang=\"en\"><title>{title_xml}</title></title-wrap>\n"
    ));
    export.out.push_str("      <std-ident>\n");
    if let Some(designation) = meta_value(&meta, "designation").or_else(|| Some(title.clone())) {
        export.out.push_str(&format!(
            "        <designation>{}</designation>\n",
            escape_text(&designation)
        ));
    }
    let docnumber = meta_value(&meta, "docnumber")
        .or_else(|| meta_value(&meta, "identifier"))
        .or_else(|| document.root.id.clone());
    if let Some(docnumber) = docnumber {
        export.out.push_str(&format!(
            "        <identifier content-type=\"docnumber\">{}</identifier>\n",
            escape_text(&docnumber)
        ));
    }
    export.out.push_str("      </std-ident>\n");
    for key in ["edition", "language"] {
        if let Some(value) = meta_value(&meta, key) {
            export
                .out
                .push_str(&format!("      <{key}>{}</{key}>\n", escape_text(&value)));
        }
    }
    export
        .out
        .push_str("    </std-meta>\n  </front>\n  <body>\n");
    report_unused_meta(
        export,
        &meta,
        &[
            "standard_type",
            "standard_development_stage",
            "standard-development-stage",
            "standard_version",
            "standard-version",
            "designation",
            "docnumber",
            "identifier",
            "edition",
            "language",
        ],
    );
    let mut content = String::new();
    write_niso_content(
        &document.root.content,
        "document",
        4,
        document,
        export,
        &mut content,
    );
    export.out.push_str(&content);
    export.out.push_str("  </body>\n");
    if !export.refs.is_empty() {
        export.out.push_str("  <back>\n    <ref-list>\n");
        for (id, citation) in std::mem::take(&mut export.refs) {
            if id.is_empty() {
                export.out.push_str(&format!(
                    "      <ref><mixed-citation>{}</mixed-citation></ref>\n",
                    escape_text(&citation)
                ));
            } else {
                export.out.push_str(&format!(
                    "      <ref id=\"{}\"><mixed-citation>{}</mixed-citation></ref>\n",
                    escape_attr(&id),
                    escape_text(&citation)
                ));
            }
        }
        export.out.push_str("    </ref-list>\n  </back>\n");
    }
    export.out.push_str("</standard>\n");
}

fn write_dita(document: &Document, export: &mut Export) {
    let meta = root_meta(document);
    let title = root_title(document).unwrap_or_default();
    let requested = meta_value(&meta, "dita-version").unwrap_or_else(|| "1.3".to_string());
    let version = if requested.starts_with("2.") {
        "2.0"
    } else {
        "1.3"
    };
    export.dita_version = version.to_string();
    export
        .out
        .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let is_map = meta_value(&meta, "dita-kind").as_deref() == Some("map");
    let map_ns = if version == "2.0" {
        "urn:oasis:names:tc:dita:xsd:map.xsd:2.0"
    } else {
        DITA_MAP_NS
    };
    let topic_ns = if version == "2.0" {
        "urn:oasis:names:tc:dita:xsd:topic.xsd:2.0"
    } else {
        DITA_TOPIC_NS
    };
    let version_attrs = if version == "2.0" {
        String::new()
    } else {
        " xmlns:ditaarch=\"http://dita.oasis-open.org/architecture/2005/\" ditaarch:DITAArchVersion=\"1.3\"".to_string()
    };
    if is_map {
        export
            .out
            .push_str(&format!("<map xmlns=\"{map_ns}\"{version_attrs}>\n"));
        let title_xml = export.inline(&title, "document.title");
        export
            .out
            .push_str(&format!("  <title>{title_xml}</title>\n"));
        for value in &document.root.content {
            let Value::Node(node) = value else {
                continue;
            };
            if leaf(&node.type_value) == "use" {
                continue;
            }
            if leaf(&node.type_value) == "topicref" || node.type_value == "dita.topicref" {
                let href = slot_text(node, "href").unwrap_or_default();
                let navtitle = slot_text(node, "title").unwrap_or_else(|| href.clone());
                export.out.push_str(&format!(
                    "  <topicref href=\"{}\" navtitle=\"{}\"/>\n",
                    escape_attr(&href),
                    escape_attr(&navtitle)
                ));
            } else {
                let path = child_path("document", node);
                export.loss(
                    &path,
                    format!(
                        "the DITA map carries topicrefs only; the `{}` node is not carried",
                        node.type_value
                    ),
                );
            }
        }
        export.out.push_str("</map>\n");
        if !matches!(requested.as_str(), "1.3" | "2.0") {
            export.loss(
                "document.meta.dita-version",
                format!(
                    "the document declares DITA version `{requested}`; the writer emits DITA 1.3 syntax"
                ),
            );
        }
        report_unused_meta(export, &meta, &["dita-version", "dita-kind"]);
        return;
    }
    let topic_id = document
        .root
        .id
        .clone()
        .or_else(|| meta_value(&meta, "dita-topic-id"))
        .unwrap_or_else(|| "topic".to_string());
    let topic_id = escape_attr(&topic_id);
    let root_attrs = root_attributes(document);
    export.out.push_str(&format!(
        "<topic id=\"{topic_id}\" xmlns=\"{topic_ns}\"{version_attrs}{root_attrs}>\n"
    ));
    let title_xml = export.inline(&title, "document.title");
    export
        .out
        .push_str(&format!("  <title>{title_xml}</title>\n  <body>\n"));
    let mut content = String::new();
    write_dita_content(
        &document.root.content,
        "document",
        4,
        document,
        export,
        &mut content,
    );
    export.out.push_str(&content);
    export.out.push_str("  </body>\n</topic>\n");
    if !matches!(requested.as_str(), "1.3" | "2.0") {
        export.loss(
            "document.meta.dita-version",
            format!(
                "the document declares DITA version `{requested}`; the writer emits DITA 1.3 syntax"
            ),
        );
    }
    report_unused_meta(
        export,
        &meta,
        &["dita-version", "dita-kind", "dita-topic-id"],
    );
}

fn write_s1000d(document: &Document, export: &mut Export) {
    let meta = root_meta(document);
    let title = root_title(document).unwrap_or_default();
    let is_brex = meta_value(&meta, "s1000d-kind").as_deref() == Some("brex")
        || document.root.content.iter().any(
            |value| matches!(value, Value::Node(node) if node.type_value == "s1000d.brex-rule"),
        );
    export
        .out
        .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let used_meta = [
        "s1000d-kind",
        "dmodule-id",
        "language",
        "country",
        "issue-number",
        "in-work",
        "year",
    ];
    if is_brex {
        let brex_id = document
            .root
            .id
            .clone()
            .or_else(|| meta_value(&meta, "dmodule-id"));
        let id_attr = brex_id
            .as_ref()
            .map(|id| format!(" id=\"{}\"", escape_attr(id)))
            .unwrap_or_default();
        export.out.push_str(&format!(
            "<brex xmlns=\"{S1000D_NS}\" issue=\"6\"{id_attr}>\n"
        ));
        let title_xml = export.inline(&title, "document.title");
        write_s1000d_ident_and_status(&meta, &title_xml, export);
        export.out.push_str("  <content>\n    <nonContextRules>\n");
        for value in &document.root.content {
            if let Value::Node(node) = value {
                if leaf(&node.type_value) == "use" {
                    continue;
                }
                if node.type_value == "s1000d.brex-rule" {
                    let id = node.id.clone().unwrap_or_else(|| "rule".to_string());
                    let kind = slot_text(node, "rule-kind").unwrap_or_default();
                    let description = slot_text(node, "description").unwrap_or_default();
                    if kind == "object-use" {
                        export.out.push_str(&format!(
                            "      <objectUseRule objectUseRuleId=\"{}\"><objectDescription>{}</objectDescription></objectUseRule>\n",
                            escape_attr(&id),
                            escape_text(&description)
                        ));
                    } else {
                        let path = slot_text(node, "object-path").unwrap_or_default();
                        let allowed =
                            slot_text(node, "allowed").unwrap_or_else(|| "true".to_string());
                        export.out.push_str(&format!(
                            "      <structureObjectRule structureObjectRuleId=\"{}\" objectPath=\"{}\" allowedObjectFlag=\"{}\"><objectUse>{}</objectUse></structureObjectRule>\n",
                            escape_attr(&id),
                            escape_attr(&path),
                            if allowed == "true" { "1" } else { "0" },
                            escape_text(&description)
                        ));
                    }
                } else {
                    let path = child_path("document", node);
                    export.loss(
                        &path,
                        format!(
                            "the BREX content carries s1000d.brex-rule nodes only; `{}` is not carried",
                            node.type_value
                        ),
                    );
                }
            }
        }
        export
            .out
            .push_str("    </nonContextRules>\n  </content>\n</brex>\n");
        report_unused_meta(
            export,
            &meta
                .iter()
                .filter(|(key, _)| !key.starts_with("dmcode-"))
                .cloned()
                .collect::<Vec<_>>(),
            &used_meta,
        );
        return;
    }
    let dmodule_id = document
        .root
        .id
        .clone()
        .or_else(|| meta_value(&meta, "dmodule-id"))
        .unwrap_or_else(|| "SELAGRAPH-A-00-00-00-00A-000A-A".to_string());
    export.out.push_str(&format!(
        "<dmodule xmlns=\"{S1000D_NS}\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" id=\"{}\">\n",
        escape_attr(&dmodule_id)
    ));
    let title_xml = export.inline(&title, "document.title");
    write_s1000d_ident_and_status(&meta, &title_xml, export);
    export.out.push_str("  <content>\n");
    export.out.push_str(&format!(
        "    <description><levelledPara><title>{title_xml}</title>\n"
    ));
    let mut content = String::new();
    write_s1000d_content(&document.root.content, "document", 6, export, &mut content);
    export.out.push_str(&content);
    export
        .out
        .push_str("    </levelledPara></description>\n  </content>\n</dmodule>\n");
    // dmcode-* keys are all carried by the dmCode attributes.
    report_unused_meta(
        export,
        &meta
            .iter()
            .filter(|(key, _)| !key.starts_with("dmcode-"))
            .cloned()
            .collect::<Vec<_>>(),
        &used_meta,
    );
}

/// Write the S1000D `identAndStatusSection` metadata shared by a data module
/// and a BREX.
fn write_s1000d_ident_and_status(meta: &[(String, String)], title_xml: &str, export: &mut Export) {
    export
        .out
        .push_str("  <identAndStatusSection>\n    <dmAddress>\n      <dmIdent>\n        <dmCode");
    let code_attributes = [
        ("modelIdentCode", "smodel_ident_code", "SELAGRAPH"),
        ("systemDiffCode", "sdmcode_system-diff-code", "AAA"),
        ("systemCode", "smcode_system-code", "D00"),
        ("subSystemCode", "smcode_sub-system-code", "0"),
        ("subSubSystemCode", "smcode_sub-sub-system-code", "0"),
        ("assyCode", "smcode_assy-code", "00"),
        ("disassyCode", "smcode_disassy-code", "00"),
        ("disassyCodeVariant", "smcode_disassy-code-variant", "A"),
        ("infoCode", "smcode_info-code", "000"),
        ("infoCodeVariant", "smcode_info-code-variant", "A"),
        ("itemLocationCode", "smcode_item-location-code", "A"),
    ];
    for (attribute, key, default) in code_attributes {
        let derived_key = format!(
            "dmcode-{}",
            attribute
                .chars()
                .enumerate()
                .flat_map(|(index, character)| {
                    if character.is_ascii_uppercase() && index > 0 {
                        vec!['-', character.to_ascii_lowercase()]
                    } else {
                        vec![character.to_ascii_lowercase()]
                    }
                })
                .collect::<String>()
        );
        let value = meta_value(meta, &derived_key)
            .or_else(|| meta_value(meta, key))
            .unwrap_or_else(|| default.to_string());
        export
            .out
            .push_str(&format!(" {attribute}=\"{}\"", escape_attr(&value)));
    }
    export.out.push_str("/>\n");
    let language = meta_value(meta, "language").unwrap_or_else(|| "en".to_string());
    let country = meta_value(meta, "country").unwrap_or_else(|| "US".to_string());
    export.out.push_str(&format!(
        "        <language languageIsoCode=\"{}\" countryIsoCode=\"{}\"/>\n",
        escape_attr(&language),
        escape_attr(&country)
    ));
    let issue_number = meta_value(meta, "issue-number").unwrap_or_else(|| "001".to_string());
    let in_work = meta_value(meta, "in-work").unwrap_or_else(|| "00".to_string());
    export.out.push_str(&format!(
        "        <issueInfo issueNumber=\"{}\" inWork=\"{}\"/>\n",
        escape_attr(&issue_number),
        escape_attr(&in_work)
    ));
    export.out.push_str(&format!(
        "        <dmTitle><techName>{title_xml}</techName></dmTitle>\n      </dmIdent>\n      <dmAddressItems>\n"
    ));
    if let Some(year) = meta_value(meta, "year") {
        export.out.push_str(&format!(
            "        <issueDate year=\"{}\"/>\n",
            escape_attr(&year)
        ));
    }
    export.out.push_str("      </dmAddressItems>\n    </dmAddress>\n    <dmStatus issueType=\"new\"/>\n  </identAndStatusSection>\n");
}

// --- export traversal -------------------------------------------------------

// JATS ---------------------------------------------------------------

fn write_jats_content(
    values: &[Value],
    path: &str,
    indent: usize,
    document: &Document,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    for value in values {
        match value {
            Value::Text(text) => {
                write_text_block(text, path, &pad, document, export, out, XmlFlavor::Jats);
            }
            Value::Node(node) => {
                let child = child_path(path, node);
                write_jats_node(node, &child, indent, export, out);
            }
            Value::List(items) => {
                write_jats_content(items, path, indent, document, export, out);
            }
            Value::Map(map) => {
                for item in map.values() {
                    write_jats_content(
                        std::slice::from_ref(item),
                        path,
                        indent,
                        document,
                        export,
                        out,
                    );
                }
            }
            Value::Expression(expression) => {
                export.loss(
                    path.to_string(),
                    format!(
                        "the expression `= {expression}` has no {} representation",
                        export.format_name()
                    ),
                );
            }
            Value::Reference(reference) => {
                export.loss(
                    path.to_string(),
                    format!(
                        "the reference `#{reference}` has no {} element",
                        export.format_name()
                    ),
                );
            }
            _ => {}
        }
    }
}

fn write_text_block(
    text: &str,
    path: &str,
    pad: &str,
    document: &Document,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    let lines: Vec<&str> = text.lines().collect();
    let bullet = lines.iter().all(|line| {
        line.trim().is_empty()
            || line.trim_start().starts_with("- ")
            || line.trim_start().starts_with("* ")
    });
    let ordered = lines.iter().all(|line| {
        let trimmed = line.trim_start();
        trimmed.is_empty()
            || trimmed
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<u32>()
                .is_ok()
                && trimmed
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .starts_with(". ")
    });
    if !lines.is_empty() && (bullet || ordered) && lines.iter().any(|line| !line.trim().is_empty())
    {
        let items: Vec<String> = lines
            .iter()
            .map(|line| {
                line.trim()
                    .trim_start_matches("- ")
                    .trim_start_matches("* ")
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .trim_start_matches(". ")
                    .to_string()
            })
            .filter(|item| !item.is_empty())
            .collect();
        write_list(&items, ordered, path, pad, export, out, flavor);
        return;
    }
    let converted = export.inline(text.trim(), path);
    let _ = document;
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => {
            out.push_str(&format!("{pad}<p>{converted}</p>\n"));
        }
        XmlFlavor::Dita => {
            out.push_str(&format!("{pad}<p>{converted}</p>\n"));
        }
        XmlFlavor::S1000d => {
            out.push_str(&format!("{pad}<para>{converted}</para>\n"));
        }
        XmlFlavor::Xliff => {}
    }
}

fn write_list(
    items: &[String],
    ordered: bool,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => {
            let list_type = if ordered { "order" } else { "bullet" };
            out.push_str(&format!("{pad}<list list-type=\"{list_type}\">\n"));
            for item in items {
                let converted = export.inline(item.trim(), path);
                out.push_str(&format!(
                    "{pad}  <list-item><p>{converted}</p></list-item>\n"
                ));
            }
            out.push_str(&format!("{pad}</list>\n"));
        }
        XmlFlavor::Dita => {
            let (open, close) = if ordered { ("ol", "ol") } else { ("ul", "ul") };
            out.push_str(&format!("{pad}<{open}>\n"));
            for item in items {
                let converted = export.inline(item.trim(), path);
                out.push_str(&format!("{pad}  <li>{converted}</li>\n"));
            }
            out.push_str(&format!("{pad}</{close}>\n"));
        }
        XmlFlavor::S1000d => {
            let tag = if ordered {
                "sequentialList"
            } else {
                "randomList"
            };
            out.push_str(&format!("{pad}<{tag}>\n"));
            for item in items {
                let converted = export.inline(item.trim(), path);
                out.push_str(&format!(
                    "{pad}  <listItem><para>{converted}</para></listItem>\n"
                ));
            }
            out.push_str(&format!("{pad}</{tag}>\n"));
        }
        XmlFlavor::Xliff => {}
    }
}

fn section_title(export: &mut Export, node: &Node, path: &str) -> String {
    let title = slot_text(node, "title").unwrap_or_default();
    export.inline(&title, &format!("{path}.title"))
}

/// Whether the `title-from` slot of a section is reproduced when the title is
/// read back: the heading title of the section derives the same delegated
/// region in the ISO document model.
fn title_from_carried(node: &Node) -> bool {
    let Some(Value::Text(region)) = node.slots.get("title-from") else {
        return true;
    };
    let depth = match node.slots.get("depth") {
        Some(Value::Number(number)) => *number as usize,
        _ => 2,
    };
    let title = slot_text(node, "title").unwrap_or_default();
    if title.trim().is_empty() {
        // The title is delegated: the parser filled it from the region,
        // and the writer writes that title back.
        return true;
    }
    Block::heading_type(&title, depth).1 == Some(region.as_str())
}

fn section_slot_loss(export: &mut Export, node: &Node, slot: &str, path: &str) {
    if matches!(slot, "depth" | "title") {
        return;
    }
    if slot == "title-from" && title_from_carried(node) {
        return;
    }
    export.loss(
        format!("{path}.{slot}"),
        format!(
            "the section slot `{slot}` has no {} element",
            export.format_name()
        ),
    );
}

fn write_jats_node(node: &Node, path: &str, indent: usize, export: &mut Export, out: &mut String) {
    let pad = " ".repeat(indent);
    let kind = leaf(&node.type_value);
    let has_depth = node.slots.contains_key("depth");
    if has_depth || matches!(kind, "section" | "clause" | "chapter" | "topic" | "annex") {
        let title = section_title(export, node, path);
        let id = node
            .id
            .as_ref()
            .map(|id| format!(" id=\"{}\"", escape_attr(id)))
            .unwrap_or_default();
        let locale = node
            .locale
            .as_ref()
            .map(|locale| format!(" xml:lang=\"{}\"", escape_attr(locale)))
            .unwrap_or_default();
        out.push_str(&format!("{pad}<sec{id}{locale}>\n"));
        if !title.is_empty() {
            out.push_str(&format!("{pad}  <title>{title}</title>\n"));
        }
        for slot in node.slots.keys() {
            section_slot_loss(export, node, slot, path);
        }
        let mut inner = String::new();
        write_jats_node_content(node, path, indent + 2, export, &mut inner);
        out.push_str(&inner);
        out.push_str(&format!("{pad}</sec>\n"));
        return;
    }
    match kind {
        "use" => {
            if content_text(node).trim() != "iso-standard" {
                export.loss(
                    path.to_string(),
                    "the model import `use` has no element in this standard",
                );
            }
        }
        "table" => write_table_block(node, path, &pad, export, out, XmlFlavor::Jats),
        "code" | "verbatim" | "pseudocode" | "diagram" | "output" => {
            write_code_block(node, path, &pad, export, out, XmlFlavor::Jats)
        }
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" | "example" => {
            write_admonition(node, path, &pad, export, out, XmlFlavor::Jats)
        }
        "figure" | "image" => write_figure(node, path, &pad, export, out, XmlFlavor::Jats),
        "quote" => write_quote(node, path, &pad, export, out, XmlFlavor::Jats),
        "list" => write_list_node(node, path, &pad, export, out, XmlFlavor::Jats),
        "raw" => write_raw(node, path, &pad, export, out, XmlFlavor::Jats),
        "relaton" | "bibliographic-item" | "bibdata" => {
            // a bibliography item is collected into the back matter
            let id = node.id.clone().unwrap_or_default();
            let mut citation = slot_text(node, "title").unwrap_or_default();
            let text = content_text(node);
            if !text.trim().is_empty() {
                if !citation.is_empty() {
                    citation.push(' ');
                }
                citation.push_str(text.trim());
            }
            for slot in node.slots.keys() {
                if slot != "title" {
                    export.loss(
                        format!("{path}.{slot}"),
                        format!(
                            "the bibliographic slot `{slot}` has no {} mixed-citation element",
                            export.format_name()
                        ),
                    );
                }
            }
            export.refs.push((id, citation));
        }
        _ => {
            // An unknown typed node: its content is kept as sections or
            // paragraphs, its type and slots are reported as lost.
            export.loss(
                path.to_string(),
                format!(
                    "the node type `{}` has no {} mapping; its content is written as paragraphs",
                    node.type_value,
                    export.format_name()
                ),
            );
            for slot in node.slots.keys() {
                export.loss(
                    format!("{path}.{slot}"),
                    format!(
                        "the slot `{slot}` of `{}` has no {} element",
                        node.type_value,
                        export.format_name()
                    ),
                );
            }
            let title = slot_text(node, "title").unwrap_or_default();
            if !title.is_empty() {
                let converted = export.inline(&title, &format!("{path}.title"));
                out.push_str(&format!("{pad}<p>{converted}</p>\n"));
            }
            let mut inner = String::new();
            write_jats_node_content(node, path, indent, export, &mut inner);
            out.push_str(&inner);
        }
    }
}

fn write_jats_node_content(
    node: &Node,
    path: &str,
    indent: usize,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    for (index, value) in node.content.iter().enumerate() {
        match value {
            Value::Text(text) => {
                write_text_block(
                    text,
                    path,
                    &pad,
                    &empty_document(),
                    export,
                    out,
                    XmlFlavor::Jats,
                );
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                write_jats_node(child, &child_path, indent, export, out);
            }
            Value::List(items) => {
                for item in items {
                    write_jats_node_content_value(item, path, indent, export, out);
                }
            }
            Value::Map(map) => {
                for item in map.values() {
                    write_jats_node_content_value(item, path, indent, export, out);
                }
            }
            Value::Expression(expression) => {
                export.loss(
                    format!("{path}[{index}]"),
                    format!(
                        "the expression `= {expression}` has no {} representation",
                        export.format_name()
                    ),
                );
            }
            Value::Reference(reference) => {
                export.loss(
                    format!("{path}[{index}]"),
                    format!(
                        "the reference `#{reference}` has no {} element",
                        export.format_name()
                    ),
                );
            }
            _ => {}
        }
    }
}

fn write_jats_node_content_value(
    value: &Value,
    path: &str,
    indent: usize,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    match value {
        Value::Text(text) => write_text_block(
            text,
            path,
            &pad,
            &empty_document(),
            export,
            out,
            XmlFlavor::Jats,
        ),
        Value::Node(child) => {
            let child_path = child_path(path, child);
            write_jats_node(child, &child_path, indent, export, out);
        }
        _ => {}
    }
}

fn empty_document() -> Document {
    Document {
        root: Node::new("document"),
        vocabulary: Default::default(),
    }
}

// NISO STS ------------------------------------------------------------

fn write_niso_content(
    values: &[Value],
    path: &str,
    indent: usize,
    document: &Document,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    for value in values {
        match value {
            Value::Text(text) => {
                write_text_block(text, path, &pad, document, export, out, XmlFlavor::NisoSts);
            }
            Value::Node(node) => {
                let child = child_path(path, node);
                write_niso_node(node, &child, indent, export, out);
            }
            Value::List(items) => {
                write_niso_content(items, path, indent, document, export, out);
            }
            Value::Map(map) => {
                for item in map.values() {
                    write_niso_content(
                        std::slice::from_ref(item),
                        path,
                        indent,
                        document,
                        export,
                        out,
                    );
                }
            }
            Value::Expression(expression) => export.loss(
                path.to_string(),
                format!(
                    "the expression `= {expression}` has no {} representation",
                    export.format_name()
                ),
            ),
            Value::Reference(reference) => export.loss(
                path.to_string(),
                format!(
                    "the reference `#{reference}` has no {} element",
                    export.format_name()
                ),
            ),
            _ => {}
        }
    }
}

fn write_niso_node(node: &Node, path: &str, indent: usize, export: &mut Export, out: &mut String) {
    let pad = " ".repeat(indent);
    let kind = leaf(&node.type_value);
    let has_depth = node.slots.contains_key("depth");
    if has_depth || matches!(kind, "section" | "clause" | "chapter" | "topic" | "annex") {
        let title = section_title(export, node, path);
        let id = node
            .id
            .as_ref()
            .map(|id| format!(" id=\"{}\"", escape_attr(id)))
            .unwrap_or_default();
        let locale = node
            .locale
            .as_ref()
            .map(|locale| format!(" xml:lang=\"{}\"", escape_attr(locale)))
            .unwrap_or_default();
        out.push_str(&format!("{pad}<sec{id}{locale}>\n"));
        if !title.is_empty() {
            out.push_str(&format!("{pad}  <title>{title}</title>\n"));
        }
        for slot in node.slots.keys() {
            section_slot_loss(export, node, slot, path);
        }
        let mut inner = String::new();
        write_niso_node_content(node, path, indent + 2, export, &mut inner);
        out.push_str(&inner);
        out.push_str(&format!("{pad}</sec>\n"));
        return;
    }
    match kind {
        "use" => {
            if content_text(node).trim() != "iso-standard" {
                export.loss(
                    path.to_string(),
                    "the model import `use` has no element in this standard",
                );
            }
        }
        "table" => write_table_block(node, path, &pad, export, out, XmlFlavor::NisoSts),
        "code" | "verbatim" | "pseudocode" | "diagram" | "output" => {
            write_code_block(node, path, &pad, export, out, XmlFlavor::NisoSts)
        }
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" | "example" => {
            write_admonition(node, path, &pad, export, out, XmlFlavor::NisoSts)
        }
        "figure" | "image" => write_figure(node, path, &pad, export, out, XmlFlavor::NisoSts),
        "quote" => write_quote(node, path, &pad, export, out, XmlFlavor::NisoSts),
        "list" => write_list_node(node, path, &pad, export, out, XmlFlavor::NisoSts),
        "raw" => write_raw(node, path, &pad, export, out, XmlFlavor::NisoSts),
        "bibliographic-item" | "bibdata" => {
            let id = node.id.clone().unwrap_or_default();
            let mut citation = slot_text(node, "title").unwrap_or_default();
            let text = content_text(node);
            if !text.trim().is_empty() {
                if !citation.is_empty() {
                    citation.push(' ');
                }
                citation.push_str(text.trim());
            }
            for slot in node.slots.keys() {
                if slot != "title" {
                    export.loss(
                        format!("{path}.{slot}"),
                        format!(
                            "the bibliographic slot `{slot}` has no {} mixed-citation element",
                            export.format_name()
                        ),
                    );
                }
            }
            export.refs.push((id, citation));
        }
        _ => {
            export.loss(
                path.to_string(),
                format!(
                    "the node type `{}` has no {} mapping; its content is written as paragraphs",
                    node.type_value,
                    export.format_name()
                ),
            );
            for slot in node.slots.keys() {
                export.loss(
                    format!("{path}.{slot}"),
                    format!(
                        "the slot `{slot}` of `{}` has no {} element",
                        node.type_value,
                        export.format_name()
                    ),
                );
            }
            let title = slot_text(node, "title").unwrap_or_default();
            if !title.is_empty() {
                let converted = export.inline(&title, &format!("{path}.title"));
                out.push_str(&format!("{pad}<p>{converted}</p>\n"));
            }
            let mut inner = String::new();
            write_niso_node_content(node, path, indent, export, &mut inner);
            out.push_str(&inner);
        }
    }
}

fn write_niso_node_content(
    node: &Node,
    path: &str,
    indent: usize,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    for value in &node.content {
        match value {
            Value::Text(text) => {
                write_text_block(
                    text,
                    path,
                    &pad,
                    &empty_document(),
                    export,
                    out,
                    XmlFlavor::NisoSts,
                );
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                write_niso_node(child, &child_path, indent, export, out);
            }
            Value::List(items) => {
                for item in items {
                    if let Value::Node(child) = item {
                        let child_path = child_path(path, child);
                        write_niso_node(child, &child_path, indent, export, out);
                    } else if let Value::Text(text) = item {
                        write_text_block(
                            text,
                            path,
                            &pad,
                            &empty_document(),
                            export,
                            out,
                            XmlFlavor::NisoSts,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

// DITA ----------------------------------------------------------------

fn write_dita_content(
    values: &[Value],
    path: &str,
    indent: usize,
    document: &Document,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    for value in values {
        match value {
            Value::Text(text) => {
                write_text_block(text, path, &pad, document, export, out, XmlFlavor::Dita);
            }
            Value::Node(node) => {
                let child = child_path(path, node);
                write_dita_node(node, &child, indent, export, out);
            }
            Value::List(items) => {
                write_dita_content(items, path, indent, document, export, out);
            }
            Value::Map(map) => {
                for item in map.values() {
                    write_dita_content(
                        std::slice::from_ref(item),
                        path,
                        indent,
                        document,
                        export,
                        out,
                    );
                }
            }
            Value::Expression(expression) => export.loss(
                path.to_string(),
                format!(
                    "the expression `= {expression}` has no {} representation",
                    export.format_name()
                ),
            ),
            Value::Reference(reference) => export.loss(
                path.to_string(),
                format!(
                    "the reference `#{reference}` has no {} element",
                    export.format_name()
                ),
            ),
            _ => {}
        }
    }
}

fn write_dita_node(node: &Node, path: &str, indent: usize, export: &mut Export, out: &mut String) {
    let pad = " ".repeat(indent);
    let kind = leaf(&node.type_value);
    let has_depth = node.slots.contains_key("depth");
    if has_depth || matches!(kind, "section" | "clause" | "chapter" | "topic" | "annex") {
        let title = section_title(export, node, path);
        let id = node
            .id
            .as_ref()
            .map(|id| format!(" id=\"{}\"", escape_attr(id)))
            .unwrap_or_default();
        let locale = node
            .locale
            .as_ref()
            .map(|locale| format!(" xml:lang=\"{}\"", escape_attr(locale)))
            .unwrap_or_default();
        out.push_str(&format!("{pad}<section{id}{locale}>\n"));
        if !title.is_empty() {
            out.push_str(&format!("{pad}  <title>{title}</title>\n"));
        }
        for slot in node.slots.keys() {
            section_slot_loss(export, node, slot, path);
        }
        let mut inner = String::new();
        write_dita_node_content(node, path, indent + 2, export, &mut inner);
        out.push_str(&inner);
        out.push_str(&format!("{pad}</section>\n"));
        return;
    }
    match kind {
        "use" => {
            if content_text(node).trim() != "iso-standard" {
                export.loss(
                    path.to_string(),
                    "the model import `use` has no DITA element",
                );
            }
        }
        "table" => write_table_block(node, path, &pad, export, out, XmlFlavor::Dita),
        "code" | "verbatim" | "pseudocode" | "diagram" | "output" => {
            write_code_block(node, path, &pad, export, out, XmlFlavor::Dita)
        }
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" | "example" => {
            write_admonition(node, path, &pad, export, out, XmlFlavor::Dita)
        }
        "figure" | "image" => write_figure(node, path, &pad, export, out, XmlFlavor::Dita),
        "quote" => write_quote(node, path, &pad, export, out, XmlFlavor::Dita),
        "list" => write_list_node(node, path, &pad, export, out, XmlFlavor::Dita),
        "raw" => write_raw(node, path, &pad, export, out, XmlFlavor::Dita),
        "bibliographic-item" | "bibdata" => {
            let mut text = slot_text(node, "title").unwrap_or_default();
            let body = content_text(node);
            if !body.trim().is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(body.trim());
            }
            export.loss(
                path.to_string(),
                format!(
                    "a bibliographic item has no {} element; its citation is written as a paragraph",
                    export.format_name()
                ),
            );
            out.push_str(&format!(
                "{pad}<p outputclass=\"bibliographic-item\">{}</p>\n",
                export.inline(&text, path)
            ));
        }
        _ => {
            export.loss(
                path.to_string(),
                format!(
                    "the node type `{}` has no {} mapping; its content is written as paragraphs",
                    node.type_value,
                    export.format_name()
                ),
            );
            for slot in node.slots.keys() {
                export.loss(
                    format!("{path}.{slot}"),
                    format!(
                        "the slot `{slot}` of `{}` has no {} element",
                        node.type_value,
                        export.format_name()
                    ),
                );
            }
            let title = slot_text(node, "title").unwrap_or_default();
            if !title.is_empty() {
                let converted = export.inline(&title, &format!("{path}.title"));
                out.push_str(&format!("{pad}<p>{converted}</p>\n"));
            }
            let mut inner = String::new();
            write_dita_node_content(node, path, indent, export, &mut inner);
            out.push_str(&inner);
        }
    }
}

fn write_dita_node_content(
    node: &Node,
    path: &str,
    indent: usize,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    for value in &node.content {
        match value {
            Value::Text(text) => {
                write_text_block(
                    text,
                    path,
                    &pad,
                    &empty_document(),
                    export,
                    out,
                    XmlFlavor::Dita,
                );
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                write_dita_node(child, &child_path, indent, export, out);
            }
            Value::List(items) => {
                for item in items {
                    if let Value::Node(child) = item {
                        let child_path = child_path(path, child);
                        write_dita_node(child, &child_path, indent, export, out);
                    } else if let Value::Text(text) = item {
                        write_text_block(
                            text,
                            path,
                            &pad,
                            &empty_document(),
                            export,
                            out,
                            XmlFlavor::Dita,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

// S1000D --------------------------------------------------------------

fn write_s1000d_content(
    values: &[Value],
    path: &str,
    indent: usize,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    for value in values {
        match value {
            Value::Text(text) => {
                write_text_block(
                    text,
                    path,
                    &pad,
                    &empty_document(),
                    export,
                    out,
                    XmlFlavor::S1000d,
                );
            }
            Value::Node(node) => {
                let child = child_path(path, node);
                write_s1000d_node(node, &child, indent, export, out);
            }
            Value::List(items) => {
                write_s1000d_content(items, path, indent, export, out);
            }
            Value::Map(map) => {
                for item in map.values() {
                    write_s1000d_content(std::slice::from_ref(item), path, indent, export, out);
                }
            }
            Value::Expression(expression) => export.loss(
                path.to_string(),
                format!(
                    "the expression `= {expression}` has no {} representation",
                    export.format_name()
                ),
            ),
            Value::Reference(reference) => export.loss(
                path.to_string(),
                format!(
                    "the reference `#{reference}` has no {} element",
                    export.format_name()
                ),
            ),
            _ => {}
        }
    }
}

fn write_s1000d_node(
    node: &Node,
    path: &str,
    indent: usize,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    let kind = leaf(&node.type_value);
    let has_depth = node.slots.contains_key("depth");
    if has_depth || matches!(kind, "section" | "clause" | "chapter" | "topic" | "annex") {
        let title = section_title(export, node, path);
        let id_attr = node
            .id
            .as_ref()
            .map(|id| format!(" id=\"{}\"", escape_attr(id)))
            .unwrap_or_default();
        let locale_attr = node
            .locale
            .as_ref()
            .map(|locale| format!(" xml:lang=\"{}\"", escape_attr(locale)))
            .unwrap_or_default();
        out.push_str(&format!("{pad}<levelledPara{id_attr}{locale_attr}>\n"));
        if !title.is_empty() {
            out.push_str(&format!("{pad}  <title>{title}</title>\n"));
        }
        for slot in node.slots.keys() {
            section_slot_loss(export, node, slot, path);
        }
        let mut inner = String::new();
        write_s1000d_node_content(node, path, indent + 2, export, &mut inner);
        out.push_str(&inner);
        out.push_str(&format!("{pad}</levelledPara>\n"));
        return;
    }
    match kind {
        "use" => {
            if content_text(node).trim() != "iso-standard" {
                export.loss(
                    path.to_string(),
                    "the model import `use` has no S1000D element",
                );
            }
        }
        "table" => write_table_block(node, path, &pad, export, out, XmlFlavor::S1000d),
        "code" | "verbatim" | "pseudocode" | "diagram" | "output" => {
            write_code_block(node, path, &pad, export, out, XmlFlavor::S1000d)
        }
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" | "example" => {
            write_admonition(node, path, &pad, export, out, XmlFlavor::S1000d)
        }
        "figure" | "image" => write_figure(node, path, &pad, export, out, XmlFlavor::S1000d),
        "quote" => write_quote(node, path, &pad, export, out, XmlFlavor::S1000d),
        "list" => write_list_node(node, path, &pad, export, out, XmlFlavor::S1000d),
        "raw" => write_raw(node, path, &pad, export, out, XmlFlavor::S1000d),
        "bibliographic-item" | "bibdata" => {
            let mut text = slot_text(node, "title").unwrap_or_default();
            let body = content_text(node);
            if !body.trim().is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(body.trim());
            }
            export.loss(
                path.to_string(),
                format!(
                    "a bibliographic item has no {} element; its citation is written as a paragraph",
                    export.format_name()
                ),
            );
            out.push_str(&format!(
                "{pad}<para><emphasis>{}</emphasis></para>\n",
                export.inline(&text, path)
            ));
        }
        _ => {
            export.loss(
                path.to_string(),
                format!(
                    "the node type `{}` has no {} mapping; its content is written as paragraphs",
                    node.type_value,
                    export.format_name()
                ),
            );
            for slot in node.slots.keys() {
                export.loss(
                    format!("{path}.{slot}"),
                    format!(
                        "the slot `{slot}` of `{}` has no {} element",
                        node.type_value,
                        export.format_name()
                    ),
                );
            }
            let title = slot_text(node, "title").unwrap_or_default();
            if !title.is_empty() {
                let converted = export.inline(&title, &format!("{path}.title"));
                out.push_str(&format!("{pad}<para>{converted}</para>\n"));
            }
            let mut inner = String::new();
            write_s1000d_node_content(node, path, indent, export, &mut inner);
            out.push_str(&inner);
        }
    }
}

fn write_s1000d_node_content(
    node: &Node,
    path: &str,
    indent: usize,
    export: &mut Export,
    out: &mut String,
) {
    let pad = " ".repeat(indent);
    for value in &node.content {
        match value {
            Value::Text(text) => {
                write_text_block(
                    text,
                    path,
                    &pad,
                    &empty_document(),
                    export,
                    out,
                    XmlFlavor::S1000d,
                );
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                write_s1000d_node(child, &child_path, indent, export, out);
            }
            Value::List(items) => {
                for item in items {
                    if let Value::Node(child) = item {
                        let child_path = child_path(path, child);
                        write_s1000d_node(child, &child_path, indent, export, out);
                    } else if let Value::Text(text) = item {
                        write_text_block(
                            text,
                            path,
                            &pad,
                            &empty_document(),
                            export,
                            out,
                            XmlFlavor::S1000d,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

// --- shared block writers ----------------------------------------------------

fn write_table_block(
    node: &Node,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    let id = node.id.clone().unwrap_or_default();
    let title = slot_text(node, "title").unwrap_or_default();
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "header-rows" | "title" | "format") {
            export.loss(
                format!("{path}.{slot}"),
                format!(
                    "the table slot `{slot}` has no {} element",
                    export.format_name()
                ),
            );
        }
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for value in &node.content {
        match value {
            Value::Text(row) => {
                let cells = split_row_cells(row);
                rows.push(cells.iter().map(|cell| cell.trim().to_string()).collect());
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                export.loss(
                    &child_path,
                    format!("a node inside a table has no {} cell", export.format_name()),
                );
            }
            other => {
                if let Some(text) = value_text(other) {
                    rows.push(vec![text]);
                }
            }
        }
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let header_rows = match node.slots.get("header-rows") {
        Some(Value::Number(number)) => *number as usize,
        _ => 0,
    };
    let id_attr = if id.is_empty() {
        String::new()
    } else {
        format!(" id=\"{}\"", escape_attr(&id))
    };
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => {
            out.push_str(&format!("{pad}<table-wrap{id_attr}>\n"));
            if !title.is_empty() {
                out.push_str(&format!(
                    "{pad}  <caption><title>{}</title></caption>\n",
                    export.inline(&title, &format!("{path}.title"))
                ));
            }
            out.push_str(&format!("{pad}  <table>\n"));
            let mut body_rows = rows.as_slice();
            if header_rows > 0 && !rows.is_empty() {
                out.push_str(&format!("{pad}    <thead>\n"));
                for row in rows.iter().take(header_rows.min(rows.len())) {
                    write_jats_row(row, columns, pad, "th", export, out, &format!("{path}.row"));
                }
                out.push_str(&format!("{pad}    </thead>\n"));
                body_rows = &rows[header_rows.min(rows.len())..];
            }
            out.push_str(&format!("{pad}    <tbody>\n"));
            for row in body_rows {
                write_jats_row(row, columns, pad, "td", export, out, &format!("{path}.row"));
            }
            out.push_str(&format!(
                "{pad}    </tbody>\n{pad}  </table>\n{pad}</table-wrap>\n"
            ));
        }
        XmlFlavor::Dita => {
            out.push_str(&format!("{pad}<table{id_attr}>\n"));
            if !title.is_empty() {
                out.push_str(&format!(
                    "{pad}  <title>{}</title>\n",
                    export.inline(&title, &format!("{path}.title"))
                ));
            }
            out.push_str(&format!("{pad}  <tgroup cols=\"{columns}\">\n"));
            let mut body_rows = rows.as_slice();
            if header_rows > 0 && !rows.is_empty() {
                out.push_str(&format!("{pad}    <thead>\n"));
                for row in rows.iter().take(header_rows.min(rows.len())) {
                    write_dita_row(row, columns, pad, export, out, &format!("{path}.row"));
                }
                out.push_str(&format!("{pad}    </thead>\n"));
                body_rows = &rows[header_rows.min(rows.len())..];
            }
            out.push_str(&format!("{pad}    <tbody>\n"));
            for row in body_rows {
                write_dita_row(row, columns, pad, export, out, &format!("{path}.row"));
            }
            out.push_str(&format!(
                "{pad}    </tbody>\n{pad}  </tgroup>\n{pad}</table>\n"
            ));
        }
        XmlFlavor::S1000d => {
            out.push_str(&format!("{pad}<table{id_attr}>\n"));
            if !title.is_empty() {
                out.push_str(&format!(
                    "{pad}  <title>{}</title>\n",
                    export.inline(&title, &format!("{path}.title"))
                ));
            }
            out.push_str(&format!(
                "{pad}  <tgroup cols=\"{columns}\">\n{pad}    <tbody>\n"
            ));
            for row in &rows {
                write_s1000d_row(row, columns, pad, export, out, &format!("{path}.row"));
            }
            out.push_str(&format!(
                "{pad}    </tbody>\n{pad}  </tgroup>\n{pad}</table>\n"
            ));
        }
        XmlFlavor::Xliff => {}
    }
}

fn write_jats_row(
    row: &[String],
    columns: usize,
    pad: &str,
    cell: &str,
    export: &mut Export,
    out: &mut String,
    path: &str,
) {
    out.push_str(&format!("{pad}      <tr>"));
    for index in 0..columns {
        let text = row.get(index).map(String::as_str).unwrap_or("");
        let converted = export.inline(text, &format!("{path}[{index}]"));
        out.push_str(&format!("<{cell}>{converted}</{cell}>"));
    }
    out.push_str("</tr>\n");
}

fn write_dita_row(
    row: &[String],
    columns: usize,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    path: &str,
) {
    out.push_str(&format!("{pad}      <row>"));
    for index in 0..columns {
        let text = row.get(index).map(String::as_str).unwrap_or("");
        let converted = export.inline(text, &format!("{path}[{index}]"));
        out.push_str(&format!("<entry>{converted}</entry>"));
    }
    out.push_str("</row>\n");
}

fn write_s1000d_row(
    row: &[String],
    columns: usize,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    path: &str,
) {
    out.push_str(&format!("{pad}      <row>"));
    for index in 0..columns {
        let text = row.get(index).map(String::as_str).unwrap_or("");
        let converted = export.inline(text, &format!("{path}[{index}]"));
        out.push_str(&format!("<entry>{converted}</entry>"));
    }
    out.push_str("</row>\n");
}

fn write_code_block(
    node: &Node,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    let surface = slot_text(node, "surface");
    let title = slot_text(node, "title");
    let id = node.id.clone();
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "title" | "surface") {
            export.loss(
                format!("{path}.{slot}"),
                format!(
                    "the code slot `{slot}` has no {} element",
                    export.format_name()
                ),
            );
        }
    }
    let text = content_text(node);
    let text = inline::unescape_sel(&text);
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => {
            if let Some(surface) = &surface {
                export.loss(
                    format!("{path}.surface"),
                    format!(
                        "the code language `{surface}` has no {} preformat attribute",
                        export.format_name()
                    ),
                );
            }
            if let Some(title) = &title {
                export.loss(
                    format!("{path}.title"),
                    format!(
                        "the code block title `{title}` has no {} preformat element",
                        export.format_name()
                    ),
                );
            }
            let id_attr = id
                .as_ref()
                .map(|id| format!(" id=\"{}\"", escape_attr(id)))
                .unwrap_or_default();
            out.push_str(&format!(
                "{pad}<preformat{id_attr}>{}</preformat>\n",
                escape_text(&text)
            ));
        }
        XmlFlavor::Dita => {
            let id_attr = id
                .as_ref()
                .map(|id| format!(" id=\"{}\"", escape_attr(id)))
                .unwrap_or_default();
            let outputclass = surface
                .as_ref()
                .map(|surface| format!(" outputclass=\"{}\"", escape_attr(surface)))
                .unwrap_or_default();
            if let Some(title) = &title {
                export.loss(
                    format!("{path}.title"),
                    format!("the code block title `{title}` has no DITA codeblock element"),
                );
            }
            out.push_str(&format!(
                "{pad}<codeblock{id_attr}{outputclass}>{}</codeblock>\n",
                escape_text(&text)
            ));
        }
        XmlFlavor::S1000d => {
            if let Some(surface) = &surface {
                export.loss(
                    format!("{path}.surface"),
                    format!("the code language `{surface}` has no S1000D verbatim attribute"),
                );
            }
            if let Some(title) = &title {
                export.loss(
                    format!("{path}.title"),
                    format!("the code block title `{title}` has no S1000D verbatim element"),
                );
            }
            if let Some(id) = &id {
                export.loss(
                    format!("{path}.id"),
                    format!("an S1000D verbatim carries no identifier (`{id}`)"),
                );
            }
            out.push_str(&format!(
                "{pad}<verbatim>{}</verbatim>\n",
                escape_text(&text)
            ));
        }
        XmlFlavor::Xliff => {}
    }
}

fn write_admonition(
    node: &Node,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    let kind = if leaf(&node.type_value) == "admonition" {
        slot_text(node, "kind").unwrap_or_else(|| "note".to_string())
    } else {
        leaf(&node.type_value).to_string()
    };
    let title = slot_text(node, "title").unwrap_or_default();
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "kind" | "title") {
            export.loss(
                format!("{path}.{slot}"),
                format!(
                    "the admonition slot `{slot}` has no {} element",
                    export.format_name()
                ),
            );
        }
    }
    let id = node.id.clone();
    let mut inner = String::new();
    write_inner_children(
        node,
        path,
        &" ".repeat(pad.len() + 2),
        export,
        &mut inner,
        flavor,
    );
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => {
            out.push_str(&format!("{pad}<boxed-text>\n"));
            if let Some(id) = &id {
                export.loss(
                    format!("{path}.id"),
                    format!("a boxed-text carries no identifier (`{id}`)"),
                );
            }
            if !title.is_empty() {
                out.push_str(&format!(
                    "{pad}  <title>{}</title>\n",
                    export.inline(&title, &format!("{path}.title"))
                ));
            }
            if !matches!(kind.as_str(), "note" | "admonition") {
                out.push_str(&format!("{pad}  <label>{}</label>\n", escape_text(&kind)));
            }
            out.push_str(&inner);
            out.push_str(&format!("{pad}</boxed-text>\n"));
        }
        XmlFlavor::Dita => {
            let id_attr = id
                .as_ref()
                .map(|id| format!(" id=\"{}\"", escape_attr(id)))
                .unwrap_or_default();
            let note_type = match kind.as_str() {
                "note" | "admonition" => "note",
                "warning" => "warning",
                "caution" => "caution",
                "tip" => "tip",
                "important" => "important",
                other => {
                    export.loss(
                        format!("{path}.kind"),
                        format!(
                            "the admonition kind `{other}` has no DITA note type; note is written"
                        ),
                    );
                    "note"
                }
            };
            out.push_str(&format!("{pad}<note{id_attr} type=\"{note_type}\">\n"));
            if !title.is_empty() {
                export.loss(format!("{path}.title"), "a DITA note carries no title");
            }
            out.push_str(&inner);
            out.push_str(&format!("{pad}</note>\n"));
        }
        XmlFlavor::S1000d => {
            let tag = if kind == "warning" { "warning" } else { "note" };
            if let Some(id) = &id {
                export.loss(
                    format!("{path}.id"),
                    format!("an S1000D {tag} carries no identifier (`{id}`)"),
                );
            }
            out.push_str(&format!("{pad}<{tag}>\n"));
            if !title.is_empty() {
                out.push_str(&format!(
                    "{pad}  <title>{}</title>\n",
                    export.inline(&title, &format!("{path}.title"))
                ));
            }
            out.push_str(&inner);
            out.push_str(&format!("{pad}</{tag}>\n"));
        }
        XmlFlavor::Xliff => {}
    }
}

fn write_inner_children(
    node: &Node,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    for value in &node.content {
        match value {
            Value::Text(text) => {
                let converted = export.inline(text.trim(), path);
                match flavor {
                    XmlFlavor::Jats | XmlFlavor::NisoSts => {
                        out.push_str(&format!("{pad}<p>{converted}</p>\n"));
                    }
                    XmlFlavor::Dita => out.push_str(&format!("{pad}<p>{converted}</p>\n")),
                    XmlFlavor::S1000d => out.push_str(&format!("{pad}<para>{converted}</para>\n")),
                    XmlFlavor::Xliff => {}
                }
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                match flavor {
                    XmlFlavor::Jats => write_jats_node(child, &child_path, pad.len(), export, out),
                    XmlFlavor::NisoSts => {
                        write_niso_node(child, &child_path, pad.len(), export, out)
                    }
                    XmlFlavor::Dita => write_dita_node(child, &child_path, pad.len(), export, out),
                    XmlFlavor::S1000d => {
                        write_s1000d_node(child, &child_path, pad.len(), export, out)
                    }
                    XmlFlavor::Xliff => {}
                }
            }
            Value::List(items) => {
                for item in items {
                    if let Value::Text(text) = item {
                        let converted = export.inline(text.trim(), path);
                        out.push_str(&format!("{pad}<p>{converted}</p>\n"));
                    }
                }
            }
            _ => {}
        }
    }
}

fn write_figure(
    node: &Node,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    let mut image_path = slot_text(node, "path");
    let mut alt = slot_text(node, "alt").unwrap_or_default();
    if let Some(Value::Node(child)) = node
        .content
        .iter()
        .find(|value| matches!(value, Value::Node(child) if leaf(&child.type_value) == "image"))
    {
        if let Some(found) = slot_text(child, "path") {
            if image_path.is_none() {
                image_path = Some(found);
            }
            if alt.is_empty() {
                alt = slot_text(child, "alt").unwrap_or_default();
            }
            export.loss(
                child_path(path, child),
                format!(
                    "the nested image node is flattened into the figure's image in {}",
                    export.format_name()
                ),
            );
        }
    }
    let Some(image_path) = image_path else {
        export.loss(path.to_string(), "the figure declares no image path");
        return;
    };
    let title = slot_text(node, "title").unwrap_or_default();
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "title" | "path" | "alt") {
            export.loss(
                format!("{path}.{slot}"),
                format!(
                    "the figure slot `{slot}` has no {} element",
                    export.format_name()
                ),
            );
        }
    }
    let id = node.id.clone();
    let title_xml = export.inline(&title, &format!("{path}.title"));
    let alt_attr = escape_attr(&alt);
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => {
            let id_attr = id
                .as_ref()
                .map(|id| format!(" id=\"{}\"", escape_attr(id)))
                .unwrap_or_default();
            out.push_str(&format!("{pad}<fig{id_attr}>\n"));
            if !title.is_empty() {
                out.push_str(&format!(
                    "{pad}  <caption><title>{title_xml}</title></caption>\n"
                ));
            }
            out.push_str(&format!(
                "{pad}  <graphic xlink:href=\"{}\" alt=\"{alt_attr}\"/>\n{pad}</fig>\n",
                escape_attr(&image_path)
            ));
        }
        XmlFlavor::Dita => {
            let id_attr = id
                .as_ref()
                .map(|id| format!(" id=\"{}\"", escape_attr(id)))
                .unwrap_or_default();
            out.push_str(&format!("{pad}<fig{id_attr}>\n"));
            if !title.is_empty() {
                out.push_str(&format!("{pad}  <title>{title_xml}</title>\n"));
            }
            out.push_str(&format!(
                "{pad}  <image href=\"{}\" alt=\"{alt_attr}\"/>\n{pad}</fig>\n",
                escape_attr(&image_path)
            ));
        }
        XmlFlavor::S1000d => {
            if let Some(id) = &id {
                export.loss(
                    format!("{path}.id"),
                    format!("an S1000D figure carries no identifier (`{id}`)"),
                );
            }
            out.push_str(&format!("{pad}<figure>\n"));
            if !title.is_empty() {
                out.push_str(&format!("{pad}  <title>{title_xml}</title>\n"));
            }
            if !alt.is_empty() && alt != "image" && alt != title {
                export.loss(
                    format!("{path}.alt"),
                    "an S1000D graphic carries no alternative-text attribute",
                );
            }
            out.push_str(&format!(
                "{pad}  <graphic infoEntityIdent=\"{}\"/>\n{pad}</figure>\n",
                escape_attr(&image_path)
            ));
        }
        XmlFlavor::Xliff => {}
    }
}

fn write_quote(
    node: &Node,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    let author = slot_text(node, "author").unwrap_or_default();
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "author" | "source" | "locality") {
            export.loss(
                format!("{path}.{slot}"),
                format!(
                    "the quote slot `{slot}` has no {} element",
                    export.format_name()
                ),
            );
        }
    }
    if node.slots.contains_key("source") {
        export.loss(
            format!("{path}.source"),
            format!(
                "the quote source has no {} disp-quote attribute",
                export.format_name()
            ),
        );
    }
    if node.slots.contains_key("locality") {
        export.loss(
            format!("{path}.locality"),
            format!(
                "the quote locality has no {} disp-quote attribute",
                export.format_name()
            ),
        );
    }
    let id = node.id.clone();
    let mut inner = String::new();
    write_inner_children(
        node,
        path,
        &" ".repeat(pad.len() + 2),
        export,
        &mut inner,
        flavor,
    );
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => {
            let id_attr = id
                .as_ref()
                .map(|id| format!(" id=\"{}\"", escape_attr(id)))
                .unwrap_or_default();
            out.push_str(&format!("{pad}<disp-quote{id_attr}>\n{inner}"));
            if !author.is_empty() {
                out.push_str(&format!(
                    "{pad}  <attrib>{}</attrib>\n",
                    export.inline(&author, &format!("{path}.author"))
                ));
            }
            out.push_str(&format!("{pad}</disp-quote>\n"));
        }
        XmlFlavor::Dita => {
            let id_attr = id
                .as_ref()
                .map(|id| format!(" id=\"{}\"", escape_attr(id)))
                .unwrap_or_default();
            let tag = if export.dita_v2() { "quote" } else { "lq" };
            out.push_str(&format!("{pad}<{tag}{id_attr}>\n{inner}"));
            if !author.is_empty() {
                export.loss(
                    format!("{path}.author"),
                    format!("a DITA {tag} carries no quote attribution"),
                );
            }
            out.push_str(&format!("{pad}</{tag}>\n"));
        }
        XmlFlavor::S1000d => {
            export.loss(
                path.to_string(),
                "an S1000D document has no quote element; the quote is written as a paragraph",
            );
            if let Some(id) = &id {
                export.loss(
                    format!("{path}.id"),
                    format!("an S1000D quote carries no identifier (`{id}`)"),
                );
            }
            if !author.is_empty() {
                export.loss(
                    format!("{path}.author"),
                    "an S1000D paragraph carries no quote attribution",
                );
            }
            out.push_str(&format!("{pad}<para>\n{inner}{pad}</para>\n"));
        }
        XmlFlavor::Xliff => {}
    }
}

fn write_list_node(
    node: &Node,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    let ordered = matches!(node.slots.get("ordered"), Some(Value::Boolean(true)));
    for slot in node.slots.keys() {
        if slot != "ordered" {
            export.loss(
                format!("{path}.{slot}"),
                format!(
                    "the list slot `{slot}` has no {} element",
                    export.format_name()
                ),
            );
        }
    }
    let mut items = Vec::new();
    for value in &node.content {
        match value {
            Value::Text(text) => items.push(text.clone()),
            Value::Node(child) => {
                export.loss(
                    child_path(path, child),
                    format!(
                        "a nested node in a list is written as an item in {}",
                        export.format_name()
                    ),
                );
                items.push(node_text(child));
            }
            _ => {}
        }
    }
    write_list(&items, ordered, path, pad, export, out, flavor);
}

fn write_raw(
    node: &Node,
    path: &str,
    pad: &str,
    export: &mut Export,
    out: &mut String,
    flavor: XmlFlavor,
) {
    let text = content_text(node);
    let text = inline::unescape_sel(&text);
    export.loss(
        path.to_string(),
        format!(
            "a raw block has no {} element; its text is kept as a paragraph",
            export.format_name()
        ),
    );
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => {
            out.push_str(&format!("{pad}<p>{}</p>\n", escape_text(&text)));
        }
        XmlFlavor::Dita => out.push_str(&format!("{pad}<p>{}</p>\n", escape_text(&text))),
        XmlFlavor::S1000d => out.push_str(&format!("{pad}<para>{}</para>\n", escape_text(&text))),
        XmlFlavor::Xliff => {}
    }
}

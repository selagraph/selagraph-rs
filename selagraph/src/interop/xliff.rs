//! The XLIFF 2.2 surface (OASIS XML Localisation Interchange File Format
//! 2.2; Extension 2, *Document surfaces*).
//!
//! [`parse`] reads an XLIFF 2.x document (`urn:oasis:names:tc:xliff:document:2.0`,
//! `version` 2.0–2.2): its `srcLang`/`trgLang`, its `file` elements and each
//! `unit` with its segment `source` and `target`, into an `xliff.document`
//! root carrying `xliff.unit` nodes.
//!
//! [`write`] projects an `xliff.document` back to XLIFF 2.2 (preserving every
//! unit's file, identifier, name, source and target), and projects any other
//! model graph to an XLIFF 2.2 document by flattening its titles, paragraphs,
//! list items, table cells and code text into translation units whose `name`
//! is the source path of the text.
//!
//! Survives a round trip of an `xliff.document`: the version, the source and
//! target languages, the files, the units (identifier, name, file, source and
//! target) in order. A generic document projects lossily: its section and block
//! structure is reported as a loss at `document` (the unit `name` carries the
//! source path), every inline construct is flattened to its text and reported
//! at its path, and block metadata (code language, figure path, table header
//! rows) is not carried.

use std::collections::BTreeMap;

use crate::core::{child_path, Document, Node, Value};
use crate::data::xml::{self, Element, XmlNode};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline;
use crate::interop::support::{
    check_xml_root, content_text, element_child, element_children, escape_attr, escape_text, leaf,
    sel_inline_to_plain, slot_text, value_text,
};
use crate::projections::Loss;

const XLIFF_NS: &str = "urn:oasis:names:tc:xliff:document:2.0";

/// Read an XLIFF 2.x document into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    let root = xml::parse(source)?;
    check_xml_root(&root, "XLIFF 2.2", &["xliff"], &["xliff"])?;
    surface_from_root(&root)
}

fn surface_from_root(root: &Element) -> Result<SurfaceDoc, String> {
    let _local = root.local_name();
    let version = root.attribute("version").unwrap_or("2.0").to_string();
    if !version.starts_with("2.") {
        return Err(format!(
            "XLIFF version `{version}` is not a 2.x version (expected 2.2)"
        ));
    }
    let mut doc = SurfaceDoc::default();
    doc.root_type = Some("xliff.document".to_string());
    doc.root_slots
        .push(("version".to_string(), inline::quote_sel_string(&version)));
    if let Some(src) = root.attribute("srcLang") {
        doc.root_slots
            .push(("src-lang".to_string(), inline::quote_sel_string(src)));
    }
    if let Some(trg) = root.attribute("trgLang") {
        doc.root_slots
            .push(("trg-lang".to_string(), inline::quote_sel_string(trg)));
    }
    let mut file_counter = 0usize;
    for file in element_children(root, "file") {
        file_counter += 1;
        let file_id = file
            .attribute("id")
            .map(str::to_string)
            .unwrap_or_else(|| format!("f{file_counter}"));
        for unit in element_children(file, "unit") {
            let id = unit
                .attribute("id")
                .map(str::to_string)
                .unwrap_or_else(|| format!("u{}", doc.blocks.len() + 1));
            let name = unit.attribute("name").map(str::to_string);
            let segments = element_children(unit, "segment");
            if segments.is_empty() {
                doc.losses.push(Loss {
                    path: format!("{file_id}.{id}"),
                    reason: "the XLIFF unit has no segment; it is skipped".to_string(),
                });
                continue;
            }
            if segments.len() > 1 {
                doc.losses.push(Loss {
                    path: format!("{file_id}.{id}"),
                    reason: format!(
                        "the unit has {} segments; their text is joined into one source/target pair",
                        segments.len()
                    ),
                });
            }
            let mut sources = Vec::new();
            let mut targets = Vec::new();
            for (index, segment) in segments.iter().enumerate() {
                if let Some(source) = element_child(segment, "source") {
                    sources.push(unit_text(
                        source,
                        &format!("{file_id}.{id}.source"),
                        &mut doc.losses,
                    ));
                }
                if let Some(target) = element_child(segment, "target") {
                    targets.push(unit_text(
                        target,
                        &format!("{file_id}.{id}.target"),
                        &mut doc.losses,
                    ));
                }
                let _ = index;
            }
            let mut slots = vec![("file".to_string(), inline::quote_sel_string(&file_id))];
            let source = sources.join("\n");
            let target = targets.join("\n");
            slots.push(("source".to_string(), inline::quote_sel_string(&source)));
            if !target.is_empty() {
                slots.push(("target".to_string(), inline::quote_sel_string(&target)));
            }
            for child in &unit.children {
                if !matches!(child.local_name(), "segment" | "notes" | "originalData") {
                    doc.losses.push(Loss {
                        path: format!("{file_id}.{id}"),
                        reason: format!(
                            "the XLIFF unit element `<{}>` has no xliff.unit slot; it is not carried",
                            child.local_name()
                        ),
                    });
                } else if matches!(child.local_name(), "notes" | "originalData") {
                    doc.losses.push(Loss {
                        path: format!("{file_id}.{id}"),
                        reason: format!(
                            "the XLIFF unit element `<{}>` is not carried by xliff.unit",
                            child.local_name()
                        ),
                    });
                }
            }
            doc.blocks.push(Block::Typed {
                type_value: "xliff.unit".to_string(),
                id: Some(id),
                title: name.as_ref().map(|name| inline::quote_sel_string(name)),
                slots,
                blocks: Vec::new(),
            });
        }
        for child in &file.children {
            if !matches!(child.local_name(), "unit" | "skeleton" | "notes") {
                doc.losses.push(Loss {
                    path: file_id.clone(),
                    reason: format!(
                        "the XLIFF file element `<{}>` is not carried",
                        child.local_name()
                    ),
                });
            } else if matches!(child.local_name(), "skeleton" | "notes") {
                doc.losses.push(Loss {
                    path: file_id.clone(),
                    reason: format!(
                        "the XLIFF file element `<{}>` is not carried",
                        child.local_name()
                    ),
                });
            }
        }
    }
    Ok(doc)
}

fn unit_text(element: &Element, path: &str, losses: &mut Vec<Loss>) -> String {
    let mut text = String::new();
    let mut inline_markup = false;
    fn walk(element: &Element, text: &mut String, inline_markup: &mut bool) {
        for node in &element.nodes {
            match node {
                XmlNode::Text(chunk) => text.push_str(chunk),
                XmlNode::Element(child) => {
                    *inline_markup = true;
                    walk(child, text, inline_markup);
                }
            }
        }
    }
    walk(element, &mut text, &mut inline_markup);
    if inline_markup {
        losses.push(Loss {
            path: path.to_string(),
            reason: "XLIFF inline markup (ph/pc/mr/etc.) is flattened to text in xliff.unit"
                .to_string(),
        });
    }
    text.trim().to_string()
}

// --- export -----------------------------------------------------------------

/// Project a model graph to an XLIFF 2.2 document with its loss report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    if document.root.type_value == "xliff.document" {
        write_xliff_document(document)
    } else {
        write_generic_document(document)
    }
}

fn write_xliff_document(document: &Document) -> (String, Vec<Loss>) {
    let mut losses = Vec::new();
    let version = slot_text(&document.root, "version").unwrap_or_else(|| "2.2".to_string());
    let source_language = slot_text(&document.root, "src-lang").unwrap_or_else(|| "en".to_string());
    let target_language = slot_text(&document.root, "trg-lang");
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(&format!(
        "<xliff xmlns=\"{XLIFF_NS}\" version=\"{}\" srcLang=\"{}\"",
        escape_attr(&version),
        escape_attr(&source_language)
    ));
    if let Some(target) = &target_language {
        out.push_str(&format!(" trgLang=\"{}\"", escape_attr(target)));
    }
    out.push_str(">\n");
    for slot in document.root.slots.keys() {
        if !matches!(slot.as_str(), "version" | "src-lang" | "trg-lang" | "title") {
            losses.push(Loss {
                path: format!("document.{slot}"),
                reason: format!("the xliff.document slot `{slot}` is not carried"),
            });
        }
    }
    let mut files: BTreeMap<String, Vec<&Node>> = BTreeMap::new();
    let mut file_order = Vec::new();
    for value in &document.root.content {
        match value {
            Value::Node(node)
                if node.type_value == "xliff.unit" || leaf(&node.type_value) == "unit" =>
            {
                let file = slot_text(node, "file").unwrap_or_else(|| "f1".to_string());
                if !files.contains_key(&file) {
                    file_order.push(file.clone());
                }
                files.entry(file).or_default().push(node);
            }
            Value::Node(node) => {
                losses.push(Loss {
                    path: child_path("document", node),
                    reason: format!(
                        "the XLIFF document carries xliff.unit nodes only; the `{}` node is not carried",
                        node.type_value
                    ),
                });
            }
            Value::Text(text) if text.trim().is_empty() => {}
            Value::Text(text) => {
                losses.push(Loss {
                    path: "document".to_string(),
                    reason: format!(
                        "the xliff.document text `{}` is not inside an xliff.unit",
                        text.trim()
                    ),
                });
            }
            _ => {}
        }
    }
    for file in file_order {
        out.push_str(&format!("  <file id=\"{}\">\n", escape_attr(&file)));
        if let Some(units) = files.get(&file) {
            for unit in units {
                write_unit(unit, &mut out, &mut losses);
            }
        }
        out.push_str("  </file>\n");
    }
    out.push_str("</xliff>\n");
    (out, losses)
}

fn write_unit(node: &Node, out: &mut String, losses: &mut Vec<Loss>) {
    let id = node.id.clone().unwrap_or_else(|| "u1".to_string());
    out.push_str(&format!("    <unit id=\"{}\"", escape_attr(&id)));
    if let Some(name) = &node.slots.get("name").and_then(value_text) {
        out.push_str(&format!(" name=\"{}\"", escape_attr(name)));
    } else if let Some(title) = &node.slots.get("title").and_then(value_text) {
        out.push_str(&format!(" name=\"{}\"", escape_attr(title)));
    }
    out.push_str(">\n");
    for slot in node.slots.keys() {
        if !matches!(
            slot.as_str(),
            "file" | "source" | "target" | "name" | "title"
        ) {
            losses.push(Loss {
                path: format!("document.{id}.{slot}"),
                reason: format!("the xliff.unit slot `{slot}` is not carried"),
            });
        }
    }
    for value in &node.content {
        if let Value::Text(text) = value {
            if !text.trim().is_empty() {
                losses.push(Loss {
                    path: format!("document.{id}"),
                    reason: "the xliff.unit content is not carried; its source and target slots are written"
                        .to_string(),
                });
                break;
            }
        }
    }
    let source = slot_text(node, "source").unwrap_or_default();
    let target = slot_text(node, "target");
    out.push_str("      <segment>\n");
    out.push_str(&format!(
        "        <source>{}</source>\n",
        escape_text(&source)
    ));
    if let Some(target) = &target {
        if !target.is_empty() {
            out.push_str(&format!(
                "        <target>{}</target>\n",
                escape_text(target)
            ));
        }
    }
    out.push_str("      </segment>\n    </unit>\n");
}

struct Unit {
    name: String,
    source: String,
    target: Option<String>,
}

fn write_generic_document(document: &Document) -> (String, Vec<Loss>) {
    let mut losses = Vec::new();
    let source_language = slot_text(&document.root, "language")
        .or_else(|| slot_text(&document.root, "locale"))
        .or_else(|| document.root.locale.clone())
        .unwrap_or_else(|| "en".to_string());
    let target_language = slot_text(&document.root, "target-locale")
        .or_else(|| slot_text(&document.root, "trg-lang"));
    let mut units = Vec::new();
    collect_units(&document.root, "document", &mut units, &mut losses);
    losses.push(Loss {
        path: "document".to_string(),
        reason:
            "a generic Selagraph document is flattened into XLIFF units; the section and block structure is not carried (the unit name carries the source path)"
                .to_string(),
    });
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(&format!(
        "<xliff xmlns=\"{XLIFF_NS}\" version=\"2.2\" srcLang=\"{}\"",
        escape_attr(&source_language)
    ));
    if let Some(target) = &target_language {
        out.push_str(&format!(" trgLang=\"{}\"", escape_attr(target)));
    }
    out.push_str(">\n  <file id=\"f1\">\n");
    for (index, unit) in units.iter().enumerate() {
        out.push_str(&format!(
            "    <unit id=\"u{}\" name=\"{}\">\n      <segment>\n        <source>{}</source>\n",
            index + 1,
            escape_attr(&unit.name),
            escape_text(&unit.source)
        ));
        if let Some(target) = &unit.target {
            if !target.is_empty() {
                out.push_str(&format!(
                    "        <target>{}</target>\n",
                    escape_text(target)
                ));
            }
        }
        out.push_str("      </segment>\n    </unit>\n");
    }
    out.push_str("  </file>\n</xliff>\n");
    (out, losses)
}

fn collect_units(node: &Node, path: &str, units: &mut Vec<Unit>, losses: &mut Vec<Loss>) {
    let kind = leaf(&node.type_value);
    let has_depth = node.slots.contains_key("depth");
    if has_depth || matches!(kind, "section" | "clause" | "chapter" | "topic" | "annex") {
        if let Some(title) = slot_text(node, "title") {
            if !title.trim().is_empty() {
                let source = sel_inline_to_plain(
                    title.trim(),
                    "XLIFF 2.2",
                    &format!("{path}.title"),
                    losses,
                );
                units.push(Unit {
                    name: format!("{path}.title"),
                    source,
                    target: translation_slot(node),
                });
            }
        }
        for slot in node.slots.keys() {
            if !matches!(slot.as_str(), "depth" | "title" | "target" | "translation") {
                losses.push(Loss {
                    path: format!("{path}.{slot}"),
                    reason: format!("the section slot `{slot}` is not carried by XLIFF 2.2 units"),
                });
            }
        }
    } else if matches!(kind, "table") {
        losses.push(Loss {
            path: path.to_string(),
            reason:
                "the table structure is not carried by XLIFF 2.2; its rows are flattened into units"
                    .to_string(),
        });
        for (index, value) in node.content.iter().enumerate() {
            if let Value::Text(row) = value {
                let source = sel_inline_to_plain(
                    row.trim(),
                    "XLIFF 2.2",
                    &format!("{path}.row[{index}]"),
                    losses,
                );
                if !source.trim().is_empty() {
                    units.push(Unit {
                        name: format!("{path}.row[{}]", index + 1),
                        source,
                        target: None,
                    });
                }
            }
        }
        return;
    } else if matches!(kind, "figure" | "image") {
        losses.push(Loss {
            path: path.to_string(),
            reason: "a figure has no XLIFF 2.2 unit; its title is written as a unit".to_string(),
        });
        if let Some(title) = slot_text(node, "title") {
            if !title.trim().is_empty() {
                let source =
                    sel_inline_to_plain(&title, "XLIFF 2.2", &format!("{path}.title"), losses);
                units.push(Unit {
                    name: format!("{path}.title"),
                    source,
                    target: None,
                });
            }
        }
        return;
    } else if kind == "use" {
        return;
    } else if !matches!(
        kind,
        "document"
            | "code"
            | "verbatim"
            | "pseudocode"
            | "diagram"
            | "output"
            | "admonition"
            | "note"
            | "warning"
            | "tip"
            | "important"
            | "caution"
            | "example"
            | "quote"
            | "list"
            | "relaton"
            | "bibliographic-item"
            | "bibdata"
            | "raw"
    ) && !node.slots.contains_key("depth")
        && !node.type_value.contains("section")
        && !node.type_value.contains("clause")
    {
        losses.push(Loss {
            path: path.to_string(),
            reason: format!(
                "the node type `{}` has no XLIFF 2.2 structure; its text is flattened into units",
                node.type_value
            ),
        });
    }
    if matches!(
        kind,
        "code" | "verbatim" | "pseudocode" | "diagram" | "output"
    ) {
        if let Some(surface) = slot_text(node, "surface") {
            losses.push(Loss {
                path: format!("{path}.surface"),
                reason: format!("the code language `{surface}` is not carried by XLIFF 2.2"),
            });
        }
        if let Some(title) = slot_text(node, "title") {
            if !title.trim().is_empty() {
                let source =
                    sel_inline_to_plain(&title, "XLIFF 2.2", &format!("{path}.title"), losses);
                units.push(Unit {
                    name: format!("{path}.title"),
                    source,
                    target: None,
                });
            }
        }
        let text = content_text(node);
        if !text.trim().is_empty() {
            let source = inline::unescape_sel(&text);
            units.push(Unit {
                name: path.to_string(),
                source,
                target: None,
            });
        }
        return;
    }
    if matches!(kind, "list" | "relaton" | "bibliographic-item" | "bibdata") {
        let title = slot_text(node, "title").unwrap_or_default();
        let text = content_text(node);
        let combined = [title.trim(), text.trim()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !combined.is_empty() {
            if !matches!(kind, "list") {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: format!(
                        "the `{}` structure is flattened to text in an XLIFF 2.2 unit",
                        node.type_value
                    ),
                });
            }
            let source = sel_inline_to_plain(&combined, "XLIFF 2.2", path, losses);
            units.push(Unit {
                name: path.to_string(),
                source,
                target: translation_slot(node),
            });
        }
        return;
    }
    if matches!(
        kind,
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" | "example" | "quote"
    ) {
        losses.push(Loss {
            path: path.to_string(),
            reason: format!(
                "the `{}` block structure is not carried by XLIFF 2.2; its title and content become units",
                node.type_value
            ),
        });
    }
    if let Some(title) = slot_text(node, "title") {
        if !title.trim().is_empty() && !has_depth {
            let source = sel_inline_to_plain(&title, "XLIFF 2.2", &format!("{path}.title"), losses);
            units.push(Unit {
                name: format!("{path}.title"),
                source,
                target: translation_slot(node),
            });
        }
    }
    for value in &node.content {
        match value {
            Value::Text(text) => {
                let source = sel_inline_to_plain(text.trim(), "XLIFF 2.2", path, losses);
                if !source.trim().is_empty() {
                    units.push(Unit {
                        name: path.to_string(),
                        source,
                        target: None,
                    });
                }
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                collect_units(child, &child_path, units, losses);
            }
            Value::List(items) => {
                for item in items {
                    if let Value::Node(child) = item {
                        let child_path = child_path(path, child);
                        collect_units(child, &child_path, units, losses);
                    } else if let Value::Text(text) = item {
                        let source = sel_inline_to_plain(text.trim(), "XLIFF 2.2", path, losses);
                        if !source.trim().is_empty() {
                            units.push(Unit {
                                name: path.to_string(),
                                source,
                                target: None,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn translation_slot(node: &Node) -> Option<String> {
    slot_text(node, "target").or_else(|| slot_text(node, "translation"))
}

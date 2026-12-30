//! The Pandoc JSON surface (Selagraph Extension 2, *Document surfaces*).
//!
//! [`parse`] reads a Pandoc JSON AST (`pandoc -t json`) into the surface
//! document model: metadata, headings (into the ISO document model sections),
//! paragraphs, lists, code blocks, quotes, raw blocks, tables, figures and
//! the inline vocabulary (emphasis, strong, code, links, images, notes, math).

use serde_json::Value as Json;

use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline::{self, Construct, Xref};
use crate::projections::Loss;

/// Read a Pandoc JSON document into the surface document model.
///
/// An input that is not a JSON object with a `blocks` array is reported with
/// an error message for the caller's diagnostic.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    let root: Json = serde_json::from_str(source).map_err(|error| error.to_string())?;
    let object = root
        .as_object()
        .ok_or_else(|| "the Pandoc JSON document is not an object".to_string())?;
    let Some(blocks) = object.get("blocks").and_then(Json::as_array) else {
        return Err("the Pandoc JSON document has no `blocks` array".to_string());
    };
    let mut doc = SurfaceDoc::iso_standard();
    if let Some(meta) = object.get("meta").and_then(Json::as_object) {
        if let Some(title) = meta.get("title") {
            let title = json_inlines_text(title);
            if !title.trim().is_empty() {
                doc.title = Some(inline::escape_sel_inline(title.trim()));
            }
        }
        for (key, value) in meta {
            if key == "title" {
                continue;
            }
            if let Some(text) = json_meta_text(value) {
                doc.meta
                    .push((key.clone(), inline::quote_sel_string(&text)));
            }
        }
    }
    let flat = parse_blocks(blocks, &mut doc);
    doc.blocks = nest_flat(flat);
    Ok(doc)
}

struct Flat {
    depth: Option<usize>,
    block: Block,
}

fn nest_flat(flat: Vec<Flat>) -> Vec<Block> {
    let mut root: Vec<Block> = Vec::new();
    let mut stack: Vec<(usize, Vec<Block>)> = Vec::new();
    for item in flat {
        match item.depth {
            Some(depth) => {
                while let Some((open, _)) = stack.last() {
                    if *open >= depth {
                        let (_, blocks) = stack.pop().expect("stack non-empty");
                        attach_section(&mut stack, &mut root, blocks);
                    } else {
                        break;
                    }
                }
                stack.push((depth, Vec::new()));
                stack.last_mut().expect("just pushed").1.push(item.block);
            }
            None => match stack.last_mut() {
                Some((_, blocks)) => blocks.push(item.block),
                None => root.push(item.block),
            },
        }
    }
    while let Some((_, blocks)) = stack.pop() {
        attach_section(&mut stack, &mut root, blocks);
    }
    root
}

fn attach_section(
    stack: &mut [(usize, Vec<Block>)],
    root: &mut Vec<Block>,
    mut blocks: Vec<Block>,
) {
    let Some(heading) = blocks.first().cloned() else {
        return;
    };
    let rest = blocks.split_off(1);
    let section = match heading {
        Block::Section {
            depth,
            title,
            id,
            type_value,
            slots,
            mut blocks,
        } => {
            blocks.extend(rest);
            Block::Section {
                depth,
                title,
                id,
                type_value,
                slots,
                blocks,
            }
        }
        other => other,
    };
    match stack.last_mut() {
        Some((_, parent)) => parent.push(section),
        None => root.push(section),
    }
}

fn parse_blocks(blocks: &[Json], doc: &mut SurfaceDoc) -> Vec<Flat> {
    let mut flat = Vec::new();
    for block in blocks {
        let Some(tag) = block.get("t").and_then(Json::as_str) else {
            continue;
        };
        let content = block.get("c");
        match tag {
            "Plain" | "Para" => {
                let text = json_inlines_text(content.unwrap_or(&Json::Null));
                flat.push(Flat {
                    depth: None,
                    block: Block::Paragraph { text },
                });
            }
            "Header" => {
                let (level, inlines, attr) = header_parts(content);
                let title = json_inlines_text(inlines);
                let con = escape_inline_text(&title);
                let id = attr_id(attr);
                if level == 1 && doc.title.is_none() {
                    doc.title = Some(con);
                    continue;
                }
                let depth = if level == 1 { 2 } else { level.min(6) };
                let (type_value, region) = Block::heading_type(&title, depth);
                let mut slots = Vec::new();
                if let Some(region) = region {
                    slots.push(("title-from".to_string(), region.to_string()));
                }
                flat.push(Flat {
                    depth: Some(depth),
                    block: Block::Section {
                        depth,
                        title: if region.is_some() { None } else { Some(con) },
                        id,
                        type_value,
                        slots,
                        blocks: Vec::new(),
                    },
                });
            }
            "CodeBlock" => {
                let (attr, text) = match content.and_then(Json::as_array) {
                    Some(parts) => (
                        parts.first(),
                        parts.get(1).and_then(Json::as_str).unwrap_or(""),
                    ),
                    None => (None, ""),
                };
                let language = attr
                    .and_then(attr_classes)
                    .and_then(|classes| classes.into_iter().next())
                    .filter(|class| !class.is_empty());
                flat.push(Flat {
                    depth: None,
                    block: Block::Code {
                        id: attr_id(attr),
                        title: None,
                        language,
                        text: text.to_string(),
                    },
                });
            }
            "RawBlock" => {
                let parts = content.and_then(Json::as_array);
                let format = parts
                    .and_then(|parts| parts.first())
                    .and_then(Json::as_str)
                    .unwrap_or("html");
                let text = parts
                    .and_then(|parts| parts.get(1))
                    .and_then(Json::as_str)
                    .unwrap_or("");
                let target = match format {
                    "html" => "html",
                    "markdown" | "md" => "markdown",
                    _ => "html",
                };
                if target != format {
                    doc.losses.push(Loss {
                        path: "document".to_string(),
                        reason: format!(
                            "the raw block format `{format}` is normalized to `{target}`"
                        ),
                    });
                }
                flat.push(Flat {
                    depth: None,
                    block: Block::Raw {
                        target: target.to_string(),
                        text: text.to_string(),
                    },
                });
            }
            "BlockQuote" => {
                let inner = content
                    .and_then(Json::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let (_, blocks) = parse_nested(inner, doc);
                flat.push(Flat {
                    depth: None,
                    block: Block::Quote {
                        id: None,
                        author: None,
                        source: None,
                        locality: None,
                        blocks,
                    },
                });
            }
            "BulletList" => {
                let items = content
                    .and_then(Json::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let mut texts = Vec::new();
                for item in items {
                    let blocks = item.as_array().map(Vec::as_slice).unwrap_or(&[]);
                    texts.push(json_blocks_inline_text(blocks));
                }
                flat.push(Flat {
                    depth: None,
                    block: Block::List {
                        ordered: false,
                        items: texts,
                    },
                });
            }
            "OrderedList" => {
                let content = content.and_then(Json::as_array);
                let items = content
                    .and_then(|parts| parts.get(1))
                    .and_then(Json::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let mut texts = Vec::new();
                for item in items {
                    let blocks = item.as_array().map(Vec::as_slice).unwrap_or(&[]);
                    texts.push(json_blocks_inline_text(blocks));
                }
                flat.push(Flat {
                    depth: None,
                    block: Block::List {
                        ordered: true,
                        items: texts,
                    },
                });
            }
            "DefinitionList" => {
                for entry in content
                    .and_then(Json::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[])
                {
                    let parts = entry.as_array().map(Vec::as_slice).unwrap_or(&[]);
                    if let Some(term) = parts.first() {
                        let term_text = json_inlines_text(term);
                        flat.push(Flat {
                            depth: None,
                            block: Block::Paragraph {
                                text: escape_inline_text(&term_text),
                            },
                        });
                    }
                    for definitions in parts
                        .get(1)
                        .and_then(Json::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[])
                    {
                        for definition in definitions.as_array().map(Vec::as_slice).unwrap_or(&[]) {
                            if let Some(tag) = definition.get("t").and_then(Json::as_str) {
                                let text = match tag {
                                    "Plain" | "Para" => json_inlines_text(
                                        definition.get("c").unwrap_or(&Json::Null),
                                    ),
                                    _ => String::new(),
                                };
                                if !text.trim().is_empty() {
                                    flat.push(Flat {
                                        depth: None,
                                        block: Block::Paragraph {
                                            text: escape_inline_text(&text),
                                        },
                                    });
                                }
                            }
                        }
                    }
                }
            }
            "HorizontalRule" => {
                flat.push(Flat {
                    depth: None,
                    block: Block::Raw {
                        target: "markdown".to_string(),
                        text: "---".to_string(),
                    },
                });
            }
            "Table" => {
                let table = parse_pandoc_table(content, doc);
                if let Some(block) = table {
                    flat.push(Flat { depth: None, block });
                }
            }
            "Figure" => {
                let parts = content
                    .and_then(Json::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let attr = parts.first();
                let caption = parts.get(1);
                let body = parts
                    .get(2)
                    .and_then(Json::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let title = caption
                    .map(json_inlines_text)
                    .filter(|t| !t.trim().is_empty());
                if let Some((path, alt)) = find_image(body) {
                    flat.push(Flat {
                        depth: None,
                        block: Block::Figure {
                            id: attr_id(attr),
                            title: title.map(|t| escape_inline_text(&t)),
                            path,
                            alt,
                        },
                    });
                } else {
                    let (_, blocks) = parse_nested(body, doc);
                    flat.push(Flat {
                        depth: None,
                        block: Block::Example {
                            id: attr_id(attr),
                            title: title.map(|t| escape_inline_text(&t)),
                            blocks,
                        },
                    });
                }
            }
            "Div" => {
                let parts = content
                    .and_then(Json::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let attr = parts.first();
                let body = parts
                    .get(1)
                    .and_then(Json::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let classes = attr.and_then(attr_classes).unwrap_or_default();
                let kind = classes
                    .iter()
                    .find(|class| {
                        matches!(
                            class.as_str(),
                            "note" | "tip" | "important" | "warning" | "caution" | "admonition"
                        )
                    })
                    .cloned();
                if let Some(kind) = kind {
                    let kind = if kind == "admonition" {
                        classes
                            .iter()
                            .find(|class| {
                                matches!(
                                    class.as_str(),
                                    "note" | "tip" | "important" | "warning" | "caution"
                                )
                            })
                            .cloned()
                            .unwrap_or_else(|| "note".to_string())
                    } else {
                        kind
                    };
                    let (_, blocks) = parse_nested(body, doc);
                    flat.push(Flat {
                        depth: None,
                        block: Block::Admonition {
                            kind,
                            id: attr_id(attr),
                            title: None,
                            blocks,
                        },
                    });
                } else {
                    let (_, blocks) = parse_nested(body, doc);
                    for block in blocks {
                        flat.push(Flat { depth: None, block });
                    }
                }
            }
            "Null" => {}
            other => {
                doc.losses.push(Loss {
                    path: "document".to_string(),
                    reason: format!("the Pandoc block `{other}` has no graph equivalent"),
                });
            }
        }
    }
    flat
}

fn parse_nested(blocks: &[Json], doc: &mut SurfaceDoc) -> ((), Vec<Block>) {
    let flat = parse_blocks(blocks, doc);
    ((), nest_flat(flat))
}

fn header_parts(content: Option<&Json>) -> (usize, &Json, Option<&Json>) {
    let parts = content.and_then(Json::as_array);
    let level = parts
        .and_then(|parts| parts.first())
        .and_then(Json::as_u64)
        .unwrap_or(1) as usize;
    let inlines = parts.and_then(|parts| parts.get(1)).unwrap_or(&Json::Null);
    let attr = parts.and_then(|parts| parts.get(2));
    (level, inlines, attr)
}

fn attr_id(attr: Option<&Json>) -> Option<String> {
    let parts = attr?.as_array()?;
    let id = parts.first()?.as_str()?;
    (!id.is_empty()).then(|| id.to_string())
}

fn attr_classes(attr: &Json) -> Option<Vec<String>> {
    let parts = attr.as_array()?;
    let classes = parts.get(1)?.as_array()?;
    Some(
        classes
            .iter()
            .filter_map(Json::as_str)
            .map(str::to_string)
            .collect(),
    )
}

fn parse_pandoc_table(content: Option<&Json>, doc: &mut SurfaceDoc) -> Option<Block> {
    let parts = content?.as_array()?;
    let attr = parts.first();
    let caption = parts.get(1).map(table_caption);
    let title = caption.filter(|text| !text.trim().is_empty());
    // Pandoc 2.10+ table: [attr, caption, colspecs, head, bodies, foot]
    let head = parts.get(3);
    let bodies = parts.get(4).and_then(Json::as_array);
    let mut rows = Vec::new();
    if let Some(head) = head {
        head_table_rows(head, &mut rows);
    }
    if let Some(bodies) = bodies {
        for body in bodies {
            if let Some(body_parts) = body.as_array() {
                for part in [1usize, 2usize, 3usize] {
                    if let Some(rows_part) = body_parts.get(part) {
                        collect_table_rows(rows_part, &mut rows);
                    }
                }
            }
        }
    }
    if rows.is_empty() {
        doc.losses.push(Loss {
            path: "document".to_string(),
            reason: "the Pandoc table has no rows the reader could read".to_string(),
        });
        return None;
    }
    Some(Block::Table {
        id: attr_id(attr),
        title: title.map(|t| escape_inline_text(&t)),
        header_rows: Some(1),
        rows,
    })
}

fn collect_table_rows(part: &Json, rows: &mut Vec<String>) {
    let Some(rows_array) = part.as_array() else {
        return;
    };
    for row in rows_array {
        let Some(cells) = row.as_array() else {
            continue;
        };
        let mut converted = Vec::new();
        for cell in cells {
            let Some(cell_parts) = cell.as_array() else {
                continue;
            };
            // A Row cell is [attr, alignment, rowspan, colspan, blocks]; a
            // head cell is [attr, alignment, blocks].
            let blocks = if cell_parts.len() >= 5 {
                cell_parts.get(4)
            } else {
                cell_parts.get(2)
            };
            let text = blocks
                .map(|blocks| {
                    json_blocks_inline_text(blocks.as_array().map(Vec::as_slice).unwrap_or(&[]))
                })
                .unwrap_or_default();
            converted.push(escape_inline_text(&text.trim().replace('\n', " ")));
        }
        if !converted.is_empty() {
            rows.push(format!("{} |", converted.join(" | ")));
        }
    }
}

fn find_image(blocks: &[Json]) -> Option<(String, String)> {
    for block in blocks {
        let tag = block.get("t").and_then(Json::as_str)?;
        let content = block.get("c");
        match tag {
            "Plain" | "Para" => {
                let inlines = content.and_then(Json::as_array)?;
                if let Some(found) = find_inline_image(inlines) {
                    return Some(found);
                }
            }
            "Figure" => {
                let body = content
                    .and_then(Json::as_array)
                    .and_then(|parts| parts.get(2))
                    .and_then(Json::as_array)?;
                if let Some(found) = find_image(body) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_inline_image(inlines: &[Json]) -> Option<(String, String)> {
    for inline in inlines {
        if inline.get("t").and_then(Json::as_str) == Some("Image") {
            let parts = inline.get("c").and_then(Json::as_array)?;
            let alt = parts.get(1).map(json_inlines_text).unwrap_or_default();
            let target = parts.get(2).and_then(Json::as_array)?;
            let path = target.first().and_then(Json::as_str)?.to_string();
            return Some((path, alt));
        }
        if inline.get("t").and_then(Json::as_str) == Some("Span") {
            let parts = inline.get("c").and_then(Json::as_array)?;
            let inner = parts.get(1).and_then(Json::as_array)?;
            if let Some(found) = find_inline_image(inner) {
                return Some(found);
            }
        }
    }
    None
}

/// The plain text of a Pandoc metadata value.
fn json_meta_text(value: &Json) -> Option<String> {
    let tag = value.get("t").and_then(Json::as_str)?;
    match tag {
        "MetaString" => value.get("c").and_then(Json::as_str).map(str::to_string),
        "MetaInlines" | "MetaBlocks" => {
            let text = json_inlines_text(value.get("c").unwrap_or(&Json::Null));
            Some(text)
        }
        "MetaList" => None,
        "MetaMap" => None,
        "MetaBool" => value
            .get("c")
            .and_then(Json::as_bool)
            .map(|b| b.to_string()),
        _ => None,
    }
}

/// The inline text of a Pandoc inlines value as native Selagraph inline text.
fn json_inlines_text(value: &Json) -> String {
    let mut out = String::new();
    match value {
        Json::Array(items) => {
            // An inlines value is a plain array of inline elements.
            for item in items {
                out.push_str(&json_inline(item));
            }
        }
        Json::Object(_) => {
            let tag = value.get("t").and_then(Json::as_str);
            match tag {
                Some("MetaInlines") => {
                    if let Some(c) = value.get("c") {
                        out.push_str(&json_inlines_text(c));
                    }
                }
                Some("MetaBlocks") => {
                    if let Some(blocks) = value.get("c").and_then(Json::as_array) {
                        out.push_str(&json_blocks_inline_text(blocks));
                    }
                }
                Some("MetaString") => {
                    if let Some(c) = value.get("c").and_then(Json::as_str) {
                        out.push_str(&escape_inline_text(c));
                    }
                }
                _ => out.push_str(&json_inline(value)),
            }
        }
        Json::String(text) => out.push_str(&escape_inline_text(text)),
        _ => {}
    }
    out
}

fn json_blocks_inline_text(blocks: &[Json]) -> String {
    let mut parts = Vec::new();
    for block in blocks {
        match block.get("t").and_then(Json::as_str) {
            Some("Plain") | Some("Para") => {
                parts.push(json_inlines_text(block.get("c").unwrap_or(&Json::Null)));
            }
            Some("CodeBlock") => {
                if let Some(text) = block
                    .get("c")
                    .and_then(Json::as_array)
                    .and_then(|parts| parts.get(1))
                    .and_then(Json::as_str)
                {
                    parts.push(format!("`{}`", inline::escape_sel_inline(text)));
                }
            }
            _ => {}
        }
    }
    parts.join("\n")
}

fn json_inline(inline: &Json) -> String {
    let Some(tag) = inline.get("t").and_then(Json::as_str) else {
        return String::new();
    };
    let content = inline.get("c").unwrap_or(&Json::Null);
    match tag {
        "Str" => escape_inline_text(content.as_str().unwrap_or("")),
        "Space" | "SoftBreak" => " ".to_string(),
        "LineBreak" => "\n".to_string(),
        "Emph" => format!("_{}_", json_inlines_text(content)),
        "Strong" => format!("**{}**", json_inlines_text(content)),
        "Underline" => json_inlines_text(content),
        "Strikeout" => format!("~~{}~~", json_inlines_text(content)),
        "Superscript" => format!("^{}^", json_inlines_text(content)),
        "Subscript" => format!("~{}~", json_inlines_text(content)),
        "SmallCaps" => json_inlines_text(content),
        "Quoted" => {
            let parts = content.as_array();
            let inner = parts
                .and_then(|parts| parts.get(1))
                .map(json_inlines_text)
                .unwrap_or_default();
            format!("\"{inner}\"")
        }
        "Code" => {
            let text = content
                .as_array()
                .and_then(|parts| parts.get(1))
                .and_then(Json::as_str)
                .unwrap_or("");
            format!("`{}`", inline::escape_sel_inline(text))
        }
        "Math" => {
            let parts = content.as_array();
            let math_type = parts
                .and_then(|parts| parts.first())
                .and_then(|value| value.get("t"))
                .and_then(Json::as_str)
                .unwrap_or("InlineMath");
            let text = parts
                .and_then(|parts| parts.get(1))
                .and_then(Json::as_str)
                .unwrap_or("");
            let construct = Construct {
                type_value: "math.formula".to_string(),
                slots: vec![("surface".to_string(), "asciimath".to_string())],
                content: Some(inline::escape_sel_inline(text)),
            };
            let _ = math_type;
            inline::render_construct(&construct)
        }
        "Link" => {
            let parts = content.as_array();
            let label = parts
                .and_then(|parts| parts.get(1))
                .map(json_inlines_text)
                .unwrap_or_default();
            let target = parts
                .and_then(|parts| parts.get(2))
                .and_then(Json::as_array);
            let url = target
                .and_then(|target| target.first())
                .and_then(Json::as_str)
                .unwrap_or("");
            let title = target
                .and_then(|target| target.get(1))
                .and_then(Json::as_str)
                .unwrap_or("");
            if let Some(target_id) = url.strip_prefix('#') {
                if label == format!("#{target_id}") || label.is_empty() {
                    return inline::render_xref(&Xref {
                        target: target_id.to_string(),
                        slot: None,
                        locality: None,
                        style: None,
                    });
                }
                let construct = Construct {
                    type_value: "citation".to_string(),
                    slots: vec![("target".to_string(), format!("#{target_id}"))],
                    content: Some(label),
                };
                return inline::render_construct(&construct);
            }
            let mut slots = vec![("target".to_string(), url.to_string())];
            if !title.is_empty() {
                slots.push(("title".to_string(), title.to_string()));
            }
            let construct = Construct {
                type_value: "link".to_string(),
                slots,
                content: Some(label),
            };
            inline::render_construct(&construct)
        }
        "Image" => {
            let parts = content.as_array();
            let alt = parts
                .and_then(|parts| parts.get(1))
                .map(json_inlines_text)
                .unwrap_or_default();
            let path = parts
                .and_then(|parts| parts.get(2))
                .and_then(Json::as_array)
                .and_then(|target| target.first())
                .and_then(Json::as_str)
                .unwrap_or("");
            let construct = Construct {
                type_value: "image".to_string(),
                slots: vec![
                    ("path".to_string(), path.to_string()),
                    ("alt".to_string(), alt),
                ],
                content: None,
            };
            inline::render_construct(&construct)
        }
        "Note" => {
            let blocks = content.as_array().map(Vec::as_slice).unwrap_or(&[]);
            let text = escape_inline_text(&json_blocks_inline_text(blocks));
            inline::render_construct(&Construct::with_content("footnote", text))
        }
        "Span" => {
            let inner = content
                .as_array()
                .and_then(|parts| parts.get(1))
                .map(json_inlines_text)
                .unwrap_or_default();
            inner
        }
        "RawInline" => {
            let parts = content.as_array();
            let text = parts
                .and_then(|parts| parts.get(1))
                .and_then(Json::as_str)
                .unwrap_or("");
            escape_inline_text(text)
        }
        _ => String::new(),
    }
}

fn escape_inline_text(text: &str) -> String {
    inline::escape_sel_inline(text)
}

/// The text of a Pandoc table caption: the newer `[short, blocks]` shape or a
/// bare blocks value.
fn table_caption(caption: &Json) -> String {
    if let Some(parts) = caption.as_array() {
        if parts.len() == 2 {
            return json_inlines_text(&parts[1]);
        }
    }
    json_inlines_text(caption)
}

/// The rows of a Pandoc table head: `[attr, [row]]` in Pandoc 2.10+, or a
/// bare list of rows.
fn head_table_rows(head: &Json, rows: &mut Vec<String>) {
    let Some(parts) = head.as_array() else {
        return;
    };
    if parts.len() == 2 && parts.first().is_some_and(|attr| attr.is_array()) {
        collect_table_rows(&parts[1], rows);
    } else {
        collect_table_rows(head, rows);
    }
}

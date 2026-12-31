//! The AsciiDoc surface (Selagraph Extension 2, *Document surfaces*).
//!
//! [`parse`] reads the structure subset of an AsciiDoc document — the
//! document header, sections, paragraphs, lists, delimited blocks (listing,
//! example, admonition, quote, pass-through), tables, anchors, block titles,
//! cross-references, links, footnotes, images and bibliography entries — into
//! a [`SurfaceDoc`]. [`write()`] projects a model graph back to AsciiDoc.
//!
//! The declared round-trip classes (Extension 2, *Declared classes per
//! surface*): headings, paragraphs, lists, tables and code blocks are
//! lossless; inline formatting roles with no graph equivalent are lossy and
//! name the role and the text it formatted in the loss report.

use crate::core::{child_path, Document, Node, Value};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline::{self, Construct, Span, Xref};
use crate::projections::Loss;

// --- import -----------------------------------------------------------------

/// Read an AsciiDoc document into the surface document model.
pub fn parse(source: &str) -> SurfaceDoc {
    let lines: Vec<&str> = source
        .lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut doc = SurfaceDoc::iso_standard();
    let flat = parse_lines(&lines, &mut doc);
    doc.blocks = nest_sections(flat);
    doc
}

/// A block or a section heading before the headings are nested by depth.
struct Flat {
    depth: Option<usize>,
    block: Block,
}

fn nest_sections(flat: Vec<Flat>) -> Vec<Block> {
    let mut root: Vec<Block> = Vec::new();
    let mut stack: Vec<(usize, Vec<Block>)> = Vec::new();
    for item in flat {
        match item.depth {
            Some(depth) => {
                while let Some((open_depth, _)) = stack.last() {
                    if *open_depth >= depth {
                        let (_, blocks) = stack.pop().expect("the stack is not empty");
                        attach_section(&mut stack, &mut root, blocks);
                    } else {
                        break;
                    }
                }
                stack.push((depth, Vec::new()));
                let _ = &item.block;
                // stash the heading block itself as a marker in the vector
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

#[derive(Debug, Clone, Default)]
struct Pending {
    id: Option<String>,
    title: Option<String>,
    source: Option<String>,
    admonition: Option<String>,
    example: bool,
    quote: Option<(Option<String>, Option<String>, Option<String>)>,
    bibliography: bool,
    header_rows: bool,
}

impl Pending {
    fn take_id(&mut self) -> Option<String> {
        self.id.take()
    }
}

fn parse_lines(lines: &[&str], doc: &mut SurfaceDoc) -> Vec<Flat> {
    let mut flat: Vec<Flat> = Vec::new();
    let mut pending = Pending::default();
    let mut index = 0usize;
    let mut in_bibliography = false;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            index += 1;
            continue;
        }
        // comment line or comment block
        if trimmed.starts_with("////") {
            index += 1;
            while index < lines.len() && lines[index].trim() != "////" {
                index += 1;
            }
            index += 1;
            continue;
        }
        if trimmed.starts_with("//") {
            index += 1;
            continue;
        }
        // attribute entry `:name: value`
        if let Some(rest) = trimmed.strip_prefix(':') {
            if let Some((name, value)) = rest.split_once(':') {
                let name = name.trim();
                if !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                {
                    let key = match name {
                        "language" => "locale".to_string(),
                        other => other.to_string(),
                    };
                    doc.meta.push((key, inline::quote_sel_string(value.trim())));
                    index += 1;
                    continue;
                }
            }
        }
        // anchor `[[id]]`
        if let Some(rest) = trimmed.strip_prefix("[[") {
            if let Some((id, _)) = rest.split_once("]]") {
                let id = id.split(',').next().unwrap_or(id).trim().to_string();
                if !id.is_empty() {
                    pending.id = Some(id);
                    index += 1;
                    continue;
                }
            }
        }
        // block attribute list `[...]`
        if trimmed.starts_with('[') && trimmed.ends_with(']') && !trimmed.starts_with("[[") {
            parse_block_attributes(trimmed, &mut pending, doc);
            index += 1;
            continue;
        }
        // block title `.Title`
        if is_block_title(trimmed) {
            pending.title = Some(inline_to_sel(&trimmed[1..], &mut doc.losses));
            index += 1;
            continue;
        }
        // document title `= Title`
        if let Some(rest) = trimmed.strip_prefix("= ") {
            if doc.title.is_none() {
                doc.title = Some(inline_to_sel(rest.trim(), &mut doc.losses));
                index += 1;
                continue;
            }
        }
        // section heading `== Title`
        if let Some((depth, title)) = ascii_heading(trimmed) {
            in_bibliography = false;
            let converted = inline_to_sel(title, &mut doc.losses);
            let (type_value, region) = Block::heading_type(title, depth);
            let mut slots = Vec::new();
            if let Some(region) = region {
                slots.push(("title-from".to_string(), region.to_string()));
            }
            flat.push(Flat {
                depth: Some(depth),
                block: Block::Section {
                    depth,
                    title: if region.is_some() {
                        None
                    } else {
                        Some(converted)
                    },
                    id: pending.take_id(),
                    type_value,
                    slots,
                    blocks: Vec::new(),
                },
            });
            pending.title = None;
            index += 1;
            continue;
        }
        // include directive `include::path[]`
        if let Some(rest) = trimmed.strip_prefix("include::") {
            if let Some((path, _attributes)) = split_macro_arguments(rest) {
                let path = path.trim();
                if !path.is_empty() {
                    flat.push(Flat {
                        depth: None,
                        block: Block::Include {
                            path: path.to_string(),
                        },
                    });
                    pending = Pending::default();
                    index += 1;
                    continue;
                }
            }
            doc.losses.push(Loss {
                path: "document".to_string(),
                reason: format!(
                    "the include directive `{trimmed}` names no file the converter reads"
                ),
            });
            index += 1;
            continue;
        }
        // image block `image::path[alt]`
        if let Some(rest) = trimmed.strip_prefix("image::") {
            if let Some((path, alt)) = split_macro_arguments(rest) {
                if alt.trim().is_empty() {
                    doc.losses.push(Loss {
                        path: "document".to_string(),
                        reason: format!("the image `{path}` declares no alternative text"),
                    });
                }
                flat.push(Flat {
                    depth: None,
                    block: Block::Figure {
                        id: pending.take_id(),
                        title: pending.title.take(),
                        path: path.to_string(),
                        alt: alt.to_string(),
                    },
                });
                pending = Pending::default();
                index += 1;
                continue;
            }
        }
        // delimited listing or literal block
        if matches!(trimmed, "----" | "....") {
            let delimiter = trimmed;
            let start = index + 1;
            let mut end = start;
            while end < lines.len() && lines[end].trim() != delimiter {
                end += 1;
            }
            let text = lines[start..end].join("\n");
            flat.push(Flat {
                depth: None,
                block: Block::Code {
                    id: pending.take_id(),
                    title: pending.title.take(),
                    language: pending.source.take(),
                    text,
                },
            });
            pending = Pending::default();
            index = (end + 1).min(lines.len());
            continue;
        }
        // pass-through block
        if trimmed == "++++" {
            let start = index + 1;
            let mut end = start;
            while end < lines.len() && lines[end].trim() != "++++" {
                end += 1;
            }
            let text = lines[start..end].join("\n");
            flat.push(Flat {
                depth: None,
                block: Block::Raw {
                    target: "html".to_string(),
                    text,
                },
            });
            pending = Pending::default();
            index = (end + 1).min(lines.len());
            continue;
        }
        // table `|===`
        if trimmed == "|===" {
            let start = index + 1;
            let mut end = start;
            let mut rows = Vec::new();
            while end < lines.len() && lines[end].trim() != "|===" {
                let row = lines[end].trim();
                if let Some(rest) = row.strip_prefix('|') {
                    rows.push(inline_to_sel(rest.trim(), &mut doc.losses));
                }
                end += 1;
            }
            let _ = start;
            flat.push(Flat {
                depth: None,
                block: Block::Table {
                    id: pending.take_id(),
                    title: pending.title.take(),
                    header_rows: pending.header_rows.then_some(1),
                    rows,
                },
            });
            pending = Pending::default();
            index = (end + 1).min(lines.len());
            continue;
        }
        // delimited example / admonition / quote block
        if trimmed == "====" || trimmed == "____" {
            let delimiter = trimmed;
            let start = index + 1;
            let mut end = start;
            while end < lines.len() && lines[end].trim() != delimiter {
                end += 1;
            }
            let inner_lines: Vec<&str> = lines[start..end].to_vec();
            let mut inner = parse_lines(&inner_lines, doc);
            let blocks = nest_sections(std::mem::take(&mut inner));
            let block = if let Some(kind) = pending.admonition.take() {
                Block::Admonition {
                    kind,
                    id: pending.take_id(),
                    title: pending.title.take(),
                    blocks,
                }
            } else if let Some((author, source, locality)) = pending.quote.take() {
                Block::Quote {
                    id: pending.take_id(),
                    author,
                    source,
                    locality,
                    blocks,
                }
            } else {
                Block::Example {
                    id: pending.take_id(),
                    title: pending.title.take(),
                    blocks,
                }
            };
            flat.push(Flat { depth: None, block });
            pending = Pending::default();
            index = (end + 1).min(lines.len());
            continue;
        }
        // bibliography entry `* [[[id,title]]] text`
        if let Some(entry) = parse_bibliography_entry(trimmed, &mut doc.losses) {
            flat.push(Flat {
                depth: None,
                block: entry,
            });
            index += 1;
            continue;
        }
        // admonition paragraph `NOTE: text`
        if let Some((kind, rest)) = admonition_prefix(trimmed) {
            let mut text_lines = vec![rest.to_string()];
            index += 1;
            while index < lines.len() && !starts_block(lines[index]) {
                let next = lines[index].trim();
                if next.is_empty() {
                    break;
                }
                text_lines.push(next.to_string());
                index += 1;
            }
            let text = inline_to_sel(&text_lines.join("\n"), &mut doc.losses);
            flat.push(Flat {
                depth: None,
                block: Block::Admonition {
                    kind: kind.to_string(),
                    id: pending.take_id(),
                    title: pending.title.take(),
                    blocks: vec![Block::Paragraph { text }],
                },
            });
            pending = Pending::default();
            continue;
        }
        // list
        if let Some((ordered, _)) = list_marker(trimmed) {
            let mut items: Vec<String> = Vec::new();
            while index < lines.len() {
                let current = lines[index].trim();
                if current.is_empty() {
                    break;
                }
                if let Some((item_ordered, text)) = list_marker(current) {
                    if item_ordered != ordered && !items.is_empty() {
                        break;
                    }
                    items.push(inline_to_sel(text, &mut doc.losses));
                    index += 1;
                    continue;
                }
                if lines[index].starts_with(' ') || lines[index].starts_with('\t') {
                    if let Some(last) = items.last_mut() {
                        last.push(' ');
                        last.push_str(&inline_to_sel(current, &mut doc.losses));
                    }
                    index += 1;
                    continue;
                }
                break;
            }
            flat.push(Flat {
                depth: None,
                block: Block::List { ordered, items },
            });
            pending = Pending::default();
            continue;
        }
        // paragraph
        let mut paragraph_lines = vec![trimmed.to_string()];
        // block title on a paragraph: a `Foreword` block title opens a section
        if let Some(title) = pending.title.take() {
            let plain = title_plain(&title);
            if plain.eq_ignore_ascii_case("foreword") {
                let (type_value, region) = Block::heading_type(&plain, 2);
                let mut slots = Vec::new();
                if let Some(region) = region {
                    slots.push(("title-from".to_string(), region.to_string()));
                }
                // collect the paragraph and any following paragraph lines
                index += 1;
                while index < lines.len() && !starts_block(lines[index]) {
                    let next = lines[index].trim();
                    if next.is_empty() {
                        break;
                    }
                    paragraph_lines.push(next.to_string());
                    index += 1;
                }
                let text = inline_to_sel(&paragraph_lines.join("\n"), &mut doc.losses);
                flat.push(Flat {
                    depth: Some(2),
                    block: Block::Section {
                        depth: 2,
                        title: if region.is_some() { None } else { Some(title) },
                        id: pending.take_id(),
                        type_value,
                        slots,
                        blocks: vec![Block::Paragraph { text }],
                    },
                });
                pending = Pending::default();
                continue;
            }
            // A block title on an ordinary paragraph: keep the paragraph with
            // the title as a lead-in paragraph (no block title in the model).
            doc.losses.push(Loss {
                path: "document".to_string(),
                reason: format!("the block title `{plain}` on a paragraph has no graph equivalent"),
            });
        }
        index += 1;
        while index < lines.len() && !starts_block(lines[index]) {
            let next = lines[index].trim();
            if next.is_empty() {
                break;
            }
            paragraph_lines.push(next.to_string());
            index += 1;
        }
        let text = inline_to_sel(&paragraph_lines.join("\n"), &mut doc.losses);
        flat.push(Flat {
            depth: None,
            block: Block::Paragraph { text },
        });
        pending = Pending::default();
        let _ = in_bibliography;
    }
    flat
}

fn title_plain(title: &str) -> String {
    inline::unescape_sel(title)
}

fn parse_block_attributes(line: &str, pending: &mut Pending, doc: &mut SurfaceDoc) {
    let inner = &line[1..line.len() - 1];
    let parts = split_commas_outside_quotes(inner);
    let first = parts.first().map(String::as_str).unwrap_or("").trim();
    match first {
        "source" => {
            let language = parts
                .get(1)
                .map(|value| value.trim().trim_matches('"').to_string())
                .filter(|value| !value.is_empty());
            pending.source = language;
        }
        "example" => pending.example = true,
        "NOTE" => pending.admonition = Some("note".to_string()),
        "TIP" => pending.admonition = Some("tip".to_string()),
        "IMPORTANT" => pending.admonition = Some("important".to_string()),
        "WARNING" => pending.admonition = Some("warning".to_string()),
        "CAUTION" => pending.admonition = Some("caution".to_string()),
        "bibliography" => pending.bibliography = true,
        "quote" => {
            let author = parts
                .get(1)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .map(|value| value_placeholder(&value));
            let source = parts
                .get(2)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .map(|value| value_placeholder(&value));
            let locality = parts
                .get(3)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
            pending.quote = Some((author, source, locality));
        }
        other
            if other.contains("options=")
                || other.contains("cols=")
                || inner.contains("header") =>
        {
            if inner.contains("header") {
                pending.header_rows = true;
            }
            if !(inner.contains("options=") || inner.contains("cols=")) {
                doc.losses.push(Loss {
                    path: "document".to_string(),
                    reason: format!("the AsciiDoc attribute list `{line}` has no graph equivalent"),
                });
            }
        }
        _ => {
            // `[#id]` anchor shorthand, `[role=…]`, `[.role]` and other
            // attributes
            if let Some(rest) = first.strip_prefix('#') {
                pending.id = Some(rest.to_string());
            } else if let Some(rest) = first.strip_prefix("id=") {
                pending.id = Some(rest.trim_matches('"').to_string());
            } else {
                doc.losses.push(Loss {
                    path: "document".to_string(),
                    reason: format!("the AsciiDoc role attribute `{line}` has no graph equivalent"),
                });
            }
        }
    }
}

fn value_placeholder(value: &str) -> String {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix('#') {
        return format!("#{rest}");
    }
    if value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !value.is_empty()
    {
        value.to_string()
    } else {
        inline::quote_sel_string(value)
    }
}

fn split_commas_outside_quotes(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for character in text.chars() {
        match character {
            '"' => {
                in_quotes = !in_quotes;
                current.push(character);
            }
            ',' if !in_quotes => parts.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

fn is_block_title(trimmed: &str) -> bool {
    let mut chars = trimmed.chars();
    match chars.next() {
        Some('.') => match chars.next() {
            Some(next) => next != '.' && next != ' ' && !next.is_ascii_digit(),
            None => false,
        },
        _ => false,
    }
}

fn ascii_heading(trimmed: &str) -> Option<(usize, &str)> {
    let equal = trimmed.chars().take_while(|c| *c == '=').count();
    if !(2..=6).contains(&equal) {
        return None;
    }
    let rest = trimmed[equal..].strip_prefix(' ')?;
    Some((equal, rest.trim()))
}

fn admonition_prefix(trimmed: &str) -> Option<(&'static str, &str)> {
    for (prefix, kind) in [
        ("NOTE:", "note"),
        ("TIP:", "tip"),
        ("IMPORTANT:", "important"),
        ("WARNING:", "warning"),
        ("CAUTION:", "caution"),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some((kind, rest.trim()));
        }
    }
    None
}

fn list_marker(trimmed: &str) -> Option<(bool, &str)> {
    if let Some(rest) = trimmed.strip_prefix("* ") {
        return Some((false, rest.trim()));
    }
    if let Some(rest) = trimmed.strip_prefix("- ") {
        return Some((false, rest.trim()));
    }
    if let Some(rest) = trimmed.strip_prefix(". ") {
        return Some((true, rest.trim()));
    }
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        if let Some(rest) = trimmed[digits.len()..].strip_prefix(". ") {
            return Some((true, rest.trim()));
        }
    }
    None
}

fn parse_bibliography_entry(trimmed: &str, losses: &mut Vec<Loss>) -> Option<Block> {
    let rest = trimmed.strip_prefix("* [[[")?;
    let (head, text) = rest.split_once("]]]")?;
    let (id, title) = head.split_once(',')?;
    Some(Block::BibliographyEntry {
        id: id.trim().to_string(),
        title: inline_to_sel(title.trim(), losses),
        text: inline_to_sel(text.trim(), losses),
    })
}

fn starts_block(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with("//")
        || trimmed.starts_with("[[")
        || trimmed.starts_with("include::")
        || trimmed.starts_with("image::")
        || trimmed.starts_with("++++")
        || trimmed == "----"
        || trimmed == "...."
        || trimmed == "===="
        || trimmed == "____"
        || trimmed == "|==="
        || is_block_title(trimmed)
        || ascii_heading(trimmed).is_some()
        || list_marker(trimmed).is_some()
        || admonition_prefix(trimmed).is_some()
        || trimmed.starts_with("* [[[")
        || trimmed.starts_with("= ")
    {
        return true;
    }
    if trimmed.starts_with('[') && trimmed.ends_with(']') && !trimmed.starts_with("[[") {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix(':') {
        if let Some((name, _)) = rest.split_once(':') {
            if !name.trim().is_empty()
                && name
                    .trim()
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            {
                return true;
            }
        }
    }
    false
}

fn split_macro_arguments(rest: &str) -> Option<(&str, &str)> {
    let open = rest.find('[')?;
    let close = rest.rfind(']')?;
    if close < open {
        return None;
    }
    Some((&rest[..open], &rest[open + 1..close]))
}

/// Convert an AsciiDoc inline text run to the native Selagraph inline syntax.
pub fn inline_to_sel(text: &str, losses: &mut Vec<Loss>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        let rest: String = chars[index..].iter().collect();
        if chars[index] == '\\' && index + 1 < chars.len() {
            push_literal(&mut out, chars[index + 1]);
            index += 2;
            continue;
        }
        if rest.starts_with("footnote:[") {
            let start = index + "footnote:[".len();
            if let Some(end) = matching_delimiter(&chars, start, '[', ']') {
                let content: String = chars[start..end].iter().collect();
                let converted = inline_to_sel(&content, losses);
                out.push_str(&format!("{{ type: footnote | {converted} }}"));
                index = end + 1;
                continue;
            }
        }
        if rest.starts_with("link:") {
            let start = index + "link:".len();
            if let Some(open) = find_char(&chars, start, '[') {
                if let Some(end) = matching_delimiter(&chars, open + 1, '[', ']') {
                    let target: String = chars[start..open].iter().collect();
                    let label: String = chars[open + 1..end].iter().collect();
                    let label = if label.trim().is_empty() {
                        target.clone()
                    } else {
                        inline_to_sel(&label, losses)
                    };
                    let construct = Construct {
                        type_value: "link".to_string(),
                        slots: vec![("target".to_string(), target.trim().to_string())],
                        content: Some(label),
                    };
                    out.push_str(&inline::render_construct(&construct));
                    index = end + 1;
                    continue;
                }
            }
        }
        if rest.starts_with("xref:") {
            let start = index + "xref:".len();
            if let Some(open) = find_char(&chars, start, '[') {
                if let Some(end) = matching_delimiter(&chars, open + 1, '[', ']') {
                    let target: String = chars[start..open].iter().collect();
                    let target = target.trim().trim_start_matches('#').to_string();
                    out.push_str(&inline::render_xref(&Xref {
                        target,
                        slot: None,
                        locality: None,
                        style: None,
                    }));
                    index = end + 1;
                    continue;
                }
            }
        }
        if rest.starts_with("stem:[") {
            let start = index + "stem:[".len();
            if let Some(end) = matching_delimiter(&chars, start, '[', ']') {
                let content: String = chars[start..end].iter().collect();
                let construct = Construct {
                    type_value: "math.formula".to_string(),
                    slots: vec![("surface".to_string(), "asciimath".to_string())],
                    content: Some(inline::escape_sel_inline(content.trim())),
                };
                out.push_str(&inline::render_construct(&construct));
                index = end + 1;
                continue;
            }
        }
        if let Some(rest) = rest.strip_prefix("<<") {
            if let Some(end) = rest.find(">>") {
                let inner = &rest[..end];
                let (target, label) = match inner.split_once(',') {
                    Some((target, label)) => (target.trim(), Some(label.trim())),
                    None => (inner.trim(), None),
                };
                if let Some(label) = label {
                    losses.push(Loss {
                        path: "document".to_string(),
                        reason: format!(
                            "the cross-reference label `{label}` of `<<{target}>>` has no graph equivalent"
                        ),
                    });
                }
                out.push_str(&inline::render_xref(&Xref {
                    target: target.trim_start_matches('#').to_string(),
                    slot: None,
                    locality: None,
                    style: None,
                }));
                index += 2 + end + 2;
                continue;
            }
        }
        if rest.starts_with("[.") {
            if let Some(close) = find_char(&chars, index + 2, ']') {
                if chars.get(close + 1) == Some(&'#') {
                    if let Some(end) = find_char(&chars, close + 2, '#') {
                        let role: String = chars[index + 2..close].iter().collect();
                        let content: String = chars[close + 2..end].iter().collect();
                        losses.push(Loss {
                            path: "document".to_string(),
                            reason: format!(
                                "the inline formatting role `{role}` on `{content}` has no graph equivalent"
                            ),
                        });
                        out.push_str(&inline_to_sel(&content, losses));
                        index = end + 1;
                        continue;
                    }
                }
            }
        }
        if chars[index] == '`' {
            if let Some(end) = find_char(&chars, index + 1, '`') {
                let content: String = chars[index + 1..end].iter().collect();
                out.push('`');
                out.push_str(&inline::escape_sel_inline(&content));
                out.push('`');
                index = end + 1;
                continue;
            }
        }
        if chars[index] == '`' {
            // unreachable: handled above
        }
        if chars[index] == '*' {
            let width = if chars.get(index + 1) == Some(&'*') {
                2
            } else {
                1
            };
            if let Some(end) = find_delimiter_run(&chars, index + width, '*', width) {
                let content: String = chars[index + width..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') && !content.ends_with(' ') {
                    let converted = inline_to_sel(&content, losses);
                    out.push_str(&format!("**{converted}**"));
                    index = end + width;
                    continue;
                }
            }
        }
        if chars[index] == '_' {
            if let Some(end) = find_delimiter_run(&chars, index + 1, '_', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') && !content.ends_with(' ') {
                    let converted = inline_to_sel(&content, losses);
                    out.push_str(&format!("_{converted}_"));
                    index = end + 1;
                    continue;
                }
            }
        }
        if chars[index] == '^' {
            if let Some(end) = find_delimiter_run(&chars, index + 1, '^', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') {
                    let converted = inline_to_sel(&content, losses);
                    out.push_str(&format!("^{converted}^"));
                    index = end + 1;
                    continue;
                }
            }
        }
        if chars[index] == '~' {
            if chars.get(index + 1) == Some(&'~') {
                if let Some(end) = find_delimiter_run(&chars, index + 2, '~', 2) {
                    let content: String = chars[index + 2..end].iter().collect();
                    let converted = inline_to_sel(&content, losses);
                    out.push_str(&format!("~~{converted}~~"));
                    index = end + 2;
                    continue;
                }
            }
            if let Some(end) = find_delimiter_run(&chars, index + 1, '~', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') {
                    let converted = inline_to_sel(&content, losses);
                    out.push_str(&format!("~{converted}~"));
                    index = end + 1;
                    continue;
                }
            }
        }
        push_literal(&mut out, chars[index]);
        index += 1;
    }
    out
}

fn push_literal(out: &mut String, character: char) {
    match character {
        '\\' => out.push_str("\\\\"),
        '{' => out.push_str("\\{"),
        '}' => out.push_str("\\}"),
        other => out.push(other),
    }
}

fn find_char(chars: &[char], start: usize, needle: char) -> Option<usize> {
    (start..chars.len()).find(|index| chars[*index] == needle)
}

fn find_delimiter_run(chars: &[char], start: usize, needle: char, width: usize) -> Option<usize> {
    let mut index = start;
    while index + width <= chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == needle
            && (0..width).all(|offset| chars.get(index + offset) == Some(&needle))
            && chars.get(index + width) != Some(&needle)
            && chars.get(index.wrapping_sub(1)) != Some(&' ')
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn matching_delimiter(chars: &[char], start: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = start;
    while index < chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == open {
            depth += 1;
        } else if chars[index] == close {
            if depth == 0 {
                return Some(index);
            }
            depth -= 1;
        }
        index += 1;
    }
    None
}

// --- export -----------------------------------------------------------------

/// Project a model graph to an AsciiDoc document, reporting the constructs
/// the surface cannot carry.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    let mut out = String::new();
    let mut losses = Vec::new();
    write_root(document, &mut out, &mut losses);
    (out, losses)
}

fn write_root(document: &Document, out: &mut String, losses: &mut Vec<Loss>) {
    let root = &document.root;
    if let Some(Value::Text(title)) = root.slots.get("title") {
        out.push_str(&format!(
            "= {}\n\n",
            sel_inline_to_asciidoc(title, losses, "document.title")
        ));
    }
    for (slot, value) in &root.slots {
        match slot.as_str() {
            "title" => {}
            "meta" => {
                if let Value::Node(meta) = value {
                    if let Some(locale) = &meta.locale {
                        out.push_str(&format!(":language: {locale}\n"));
                    }
                    for (key, value) in &meta.slots {
                        if let Some(text) = value_text(value) {
                            out.push_str(&format!(":{key}: {}\n", literal_text(&text)));
                        } else {
                            losses.push(Loss {
                                path: format!("document.meta.{key}"),
                                reason: "the metadata value has no AsciiDoc attribute equivalent"
                                    .to_string(),
                            });
                        }
                    }
                    if !meta.content.is_empty() {
                        losses.push(Loss {
                            path: "document.meta".to_string(),
                            reason: "metadata content has no AsciiDoc attribute equivalent"
                                .to_string(),
                        });
                    }
                    out.push('\n');
                } else if let Some(text) = value_text(value) {
                    out.push_str(&format!(":{slot}: {}\n\n", literal_text(&text)));
                }
            }
            _ => {
                if let Some(text) = value_text(value) {
                    out.push_str(&format!(":{slot}: {}\n\n", literal_text(&text)));
                } else {
                    losses.push(Loss {
                        path: format!("document.{slot}"),
                        reason: "the document slot has no AsciiDoc attribute equivalent"
                            .to_string(),
                    });
                }
            }
        }
    }
    write_values(&root.content, "document", out, losses);
}

fn write_values(values: &[Value], path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    for value in values {
        match value {
            Value::Text(text) => {
                let converted = sel_inline_to_asciidoc(text, losses, path);
                for line in converted.split('\n') {
                    out.push_str(line);
                    out.push('\n');
                }
                out.push('\n');
            }
            Value::Node(node) => {
                let child = child_path(path, node);
                write_block(node, &child, out, losses);
            }
            Value::List(items) => write_values(items, path, out, losses),
            Value::Map(map) => {
                for item in map.values() {
                    write_values(std::slice::from_ref(item), path, out, losses);
                }
            }
            Value::Reference(reference) => {
                out.push_str(&format!("<<{reference}>>\n\n"));
            }
            Value::Expression(expression) => {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: format!("the expression `= {expression}` has no AsciiDoc equivalent"),
                });
            }
            other => {
                if let Some(text) = value_text(other) {
                    out.push_str(&format!("{}\n\n", literal_text(&text)));
                }
            }
        }
    }
}

fn write_block(node: &Node, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    let leaf = node
        .type_value
        .rsplit('.')
        .next()
        .unwrap_or(&node.type_value);
    if leaf == "use" {
        if content_text(node).trim() != "iso-standard" {
            losses.push(Loss {
                path: path.to_string(),
                reason: "the model import `use` has no AsciiDoc equivalent".to_string(),
            });
        }
        return;
    }
    if leaf == "include" {
        match crate::interop::include_spec(node) {
            Some(spec) => {
                if let Some(alias) = spec.alias {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: format!("an AsciiDoc include carries no anchor alias `{alias}`"),
                    });
                }
                out.push_str(&format!("include::{}[]\n\n", spec.path));
            }
            None => losses.push(Loss {
                path: path.to_string(),
                reason: "the include names no path".to_string(),
            }),
        }
        return;
    }
    if node.slots.contains_key("depth") {
        write_section(node, path, out, losses);
        return;
    }
    match leaf {
        "table" => {
            write_table(node, path, out, losses);
        }
        "code" | "verbatim" | "pseudocode" | "diagram" | "output" => {
            write_code(node, leaf, path, out, losses);
        }
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" => {
            write_admonition(node, leaf, path, out, losses);
        }
        "example" => {
            write_example(node, path, out, losses);
        }
        "figure" | "image" => {
            write_figure(node, leaf, path, out, losses);
        }
        "quote" => {
            write_quote(node, path, out, losses);
        }
        "raw" => {
            let text = content_text(node);
            out.push_str("++++\n");
            out.push_str(&inline::unescape_sel(&text));
            if !text.is_empty() && !text.ends_with('\n') {
                out.push('\n');
            }
            out.push_str("++++\n\n");
        }
        _ if node.type_value == "relaton.bibliographic-item" => {
            write_bibliography_entry(node, path, out, losses);
        }
        _ => {
            if let Some(format) = node.slots.get("format") {
                if matches!(format, Value::Text(text) if text == "table") {
                    write_table(node, path, out, losses);
                    return;
                }
            }
            losses.push(Loss {
                path: path.to_string(),
                reason: format!(
                    "the typed block `{}` has no AsciiDoc equivalent; its content is written as paragraphs",
                    node.type_value
                ),
            });
            write_values(&node.content, path, out, losses);
        }
    }
}

fn write_section(node: &Node, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    let depth = match node.slots.get("depth") {
        Some(Value::Number(number)) => *number as usize,
        _ => 2,
    }
    .clamp(2, 6);
    let title = slot_text(node, "title").unwrap_or_default();
    let converted = sel_inline_to_asciidoc(&title, losses, &format!("{path}.title"));
    let (derived, region) = Block::heading_type(&title, depth);
    if derived != node.type_value {
        losses.push(Loss {
            path: path.to_string(),
            reason: format!(
                "the section type `{}` is not carried by an AsciiDoc heading (read back as `{derived}`)",
                node.type_value
            ),
        });
    }
    if let Some(id) = &node.id {
        out.push_str(&format!("[[{id}]]\n"));
    }
    if converted.trim().is_empty() {
        losses.push(Loss {
            path: path.to_string(),
            reason: "the untitled section has no AsciiDoc heading text".to_string(),
        });
        out.push_str(&format!("{} Untitled\n\n", "=".repeat(depth)));
    } else {
        out.push_str(&format!("{} {}\n\n", "=".repeat(depth), converted));
    }
    for (slot, value) in &node.slots {
        match slot.as_str() {
            "depth" | "title" => {}
            "title-from" => {
                if region.is_none() || value_text(value).as_deref() != region {
                    losses.push(Loss {
                        path: format!("{path}.{slot}"),
                        reason: "the slot is not carried by an AsciiDoc heading".to_string(),
                    });
                }
            }
            _ => losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: "the slot is not carried by an AsciiDoc heading".to_string(),
            }),
        }
    }
    if node.locale.is_some() {
        losses.push(Loss {
            path: format!("{path}.locale"),
            reason: "the section locale is not carried by an AsciiDoc heading".to_string(),
        });
    }
    write_values(&node.content, path, out, losses);
}

fn write_table(node: &Node, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    if let Some(id) = &node.id {
        out.push_str(&format!("[[{id}]]\n"));
    }
    if let Some(title) = slot_text(node, "title") {
        out.push_str(&format!(
            ".{}\n",
            sel_inline_to_asciidoc(&title, losses, &format!("{path}.title"))
        ));
    }
    for (slot, value) in &node.slots {
        match slot.as_str() {
            "title" => {}
            "header-rows" => {
                if let Some(number) = value_number(value) {
                    if number != 1.0 {
                        losses.push(Loss {
                            path: format!("{path}.{slot}"),
                            reason: format!(
                                "AsciiDoc carries one header row; the {number} header rows are lost"
                            ),
                        });
                    }
                    if number >= 1.0 {
                        out.push_str("[options=\"header\"]\n");
                    }
                }
            }
            "format" => {}
            _ => losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: "the slot is not carried by an AsciiDoc table".to_string(),
            }),
        }
    }
    out.push_str("|===\n");
    for value in &node.content {
        match value {
            Value::Text(row) => {
                let converted = sel_inline_to_asciidoc(row, losses, path);
                out.push_str(&format!("| {converted}\n"));
            }
            Value::Node(child) => {
                losses.push(Loss {
                    path: child_path(path, child),
                    reason: "a node inside a table has no AsciiDoc table cell".to_string(),
                });
            }
            other => {
                if let Some(text) = value_text(other) {
                    out.push_str(&format!("| {text}\n"));
                }
            }
        }
    }
    out.push_str("|===\n\n");
}

fn write_code(node: &Node, leaf: &str, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    if leaf != "code" {
        losses.push(Loss {
            path: path.to_string(),
            reason: format!(
                "the block type `{}` is read back as `code`",
                node.type_value
            ),
        });
    }
    if let Some(id) = &node.id {
        out.push_str(&format!("[[{id}]]\n"));
    }
    if let Some(title) = slot_text(node, "title") {
        out.push_str(&format!(
            ".{}\n",
            sel_inline_to_asciidoc(&title, losses, &format!("{path}.title"))
        ));
    }
    let surface = slot_text(node, "surface");
    match surface {
        Some(surface) => out.push_str(&format!("[source,{}]\n", literal_text(&surface))),
        None => out.push_str("[source]\n"),
    }
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "title" | "surface") {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: "the slot is not carried by an AsciiDoc listing block".to_string(),
            });
        }
    }
    out.push_str("----\n");
    let text = content_text(node);
    let text = inline::unescape_sel(&text);
    out.push_str(&text);
    if !text.is_empty() && !text.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("----\n\n");
}

fn write_admonition(node: &Node, leaf: &str, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    let kind = if leaf == "admonition" {
        slot_text(node, "kind").unwrap_or_else(|| "note".to_string())
    } else {
        if node.slots.contains_key("kind") {
            losses.push(Loss {
                path: format!("{path}.kind"),
                reason: "the slot is not carried by an AsciiDoc admonition".to_string(),
            });
        }
        if leaf != "admonition" {
            losses.push(Loss {
                path: path.to_string(),
                reason: format!(
                    "the admonition type `{}` is read back as `admonition` with a kind",
                    node.type_value
                ),
            });
        }
        leaf.to_string()
    };
    let attribute = match kind.as_str() {
        "note" => "NOTE",
        "tip" => "TIP",
        "important" => "IMPORTANT",
        "warning" => "WARNING",
        "caution" => "CAUTION",
        other => {
            losses.push(Loss {
                path: format!("{path}.kind"),
                reason: format!(
                    "the admonition kind `{other}` has no AsciiDoc attribute; NOTE is written"
                ),
            });
            "NOTE"
        }
    };
    if let Some(id) = &node.id {
        out.push_str(&format!("[[{id}]]\n"));
    }
    if let Some(title) = slot_text(node, "title") {
        out.push_str(&format!(
            ".{}\n",
            sel_inline_to_asciidoc(&title, losses, &format!("{path}.title"))
        ));
    }
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "kind" | "title") {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: "the slot is not carried by an AsciiDoc admonition".to_string(),
            });
        }
    }
    out.push_str(&format!("[{attribute}]\n====\n"));
    write_values(&node.content, path, out, losses);
    out.push_str("====\n\n");
}

fn write_example(node: &Node, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    if let Some(id) = &node.id {
        out.push_str(&format!("[[{id}]]\n"));
    }
    if let Some(title) = slot_text(node, "title") {
        out.push_str(&format!(
            ".{}\n",
            sel_inline_to_asciidoc(&title, losses, &format!("{path}.title"))
        ));
    }
    for slot in node.slots.keys() {
        if slot != "title" {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: "the slot is not carried by an AsciiDoc example block".to_string(),
            });
        }
    }
    out.push_str("[example]\n====\n");
    write_values(&node.content, path, out, losses);
    out.push_str("====\n\n");
}

fn write_figure(node: &Node, leaf: &str, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    let mut path_value = slot_text(node, "path");
    if let Some(Value::Node(child)) = node.content.iter().find(|value| {
        matches!(value, Value::Node(child) if child.type_value.rsplit('.').next() == Some("image"))
    }) {
        if let Some(found) = slot_text(child, "path") {
            if path_value.is_none() {
                path_value = Some(found);
            }
            losses.push(Loss {
                path: child_path(path, child),
                reason: "the nested image node is flattened into the figure's path".to_string(),
            });
        }
    }
    let Some(image_path) = path_value else {
        losses.push(Loss {
            path: path.to_string(),
            reason: "the figure declares no image path".to_string(),
        });
        return;
    };
    let title = slot_text(node, "title");
    let alt = slot_text(node, "alt")
        .or_else(|| title.clone())
        .unwrap_or_default();
    if leaf == "image" {
        losses.push(Loss {
            path: path.to_string(),
            reason: "an image block is read back as a figure".to_string(),
        });
    }
    if let Some(id) = &node.id {
        out.push_str(&format!("[[{id}]]\n"));
    }
    if let Some(title) = &title {
        out.push_str(&format!(
            ".{}\n",
            sel_inline_to_asciidoc(title, losses, &format!("{path}.title"))
        ));
    }
    out.push_str(&format!("image::{image_path}[{alt}]\n\n"));
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "title" | "path" | "alt") {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: "the slot is not carried by an AsciiDoc image".to_string(),
            });
        }
    }
}

fn write_quote(node: &Node, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    let author = slot_asciidoc_value(node, "author", losses, path);
    let source = slot_asciidoc_value(node, "source", losses, path);
    let locality = slot_text(node, "locality");
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "author" | "source" | "locality") {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: "the slot is not carried by an AsciiDoc quote block".to_string(),
            });
        }
    }
    if let Some(id) = &node.id {
        out.push_str(&format!("[[{id}]]\n"));
    }
    let mut attributes = vec!["quote".to_string()];
    attributes.push(author.unwrap_or_default());
    attributes.push(source.unwrap_or_default());
    if let Some(locality) = locality {
        attributes.push(locality);
    }
    out.push_str(&format!("[{}]\n____\n", attributes.join(", ")));
    write_values(&node.content, path, out, losses);
    out.push_str("____\n\n");
}

fn slot_asciidoc_value(
    node: &Node,
    slot: &str,
    losses: &mut Vec<Loss>,
    path: &str,
) -> Option<String> {
    match node.slots.get(slot) {
        Some(Value::Text(text)) => Some(text.clone()),
        Some(Value::Reference(reference)) => Some(format!("#{reference}")),
        Some(Value::List(_)) => None,
        Some(other) => value_text(other),
        None => None,
    }
    .or_else(|| {
        let _ = (losses, path);
        None
    })
}

fn write_bibliography_entry(node: &Node, path: &str, out: &mut String, losses: &mut Vec<Loss>) {
    let id = node
        .id
        .clone()
        .or_else(|| slot_text(node, "id"))
        .unwrap_or_default();
    let title = slot_text(node, "title").unwrap_or_default();
    let text = content_text(node);
    if id.is_empty() {
        losses.push(Loss {
            path: path.to_string(),
            reason:
                "the bibliographic item declares no identifier; its text is written as a paragraph"
                    .to_string(),
        });
        let converted = sel_inline_to_asciidoc(&text, losses, path);
        if !converted.trim().is_empty() {
            out.push_str(&format!("{converted}\n\n"));
        }
        return;
    }
    let title_converted = sel_inline_to_asciidoc(&title, losses, &format!("{path}.title"));
    let text_converted = sel_inline_to_asciidoc(&text, losses, path);
    out.push_str(&format!(
        "* [[[{id},{title_converted}]]] {text_converted}\n"
    ));
    for slot in node.slots.keys() {
        match slot.as_str() {
            "title" => {}
            "id" => {}
            _ => losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: "the slot is not carried by an AsciiDoc bibliography entry".to_string(),
            }),
        }
    }
}

fn slot_text(node: &Node, slot: &str) -> Option<String> {
    match node.slots.get(slot) {
        Some(Value::Text(text)) => Some(text.clone()),
        Some(Value::Localized(map)) => map.values().next().cloned(),
        Some(other) => value_text(other),
        None => None,
    }
}

fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Boolean(boolean) => Some(boolean.to_string()),
        Value::Quantity(quantity) => Some(quantity.render()),
        Value::Temporal(temporal) => Some(temporal.render()),
        Value::Interval(interval) => Some(interval.render()),
        Value::Version(version) => Some(version.render()),
        Value::Formula(formula) => Some(formula.render()),
        Value::Localized(map) => map.values().next().cloned(),
        _ => None,
    }
}

fn value_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => Some(*number),
        Value::Text(text) => text.parse().ok(),
        _ => None,
    }
}

fn content_text(node: &Node) -> String {
    node.content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn literal_text(text: &str) -> String {
    inline::unescape_sel(text)
}

/// Convert native Selagraph inline content to AsciiDoc inline syntax.
fn sel_inline_to_asciidoc(text: &str, losses: &mut Vec<Loss>, path: &str) -> String {
    let spans = inline::parse_spans(text);
    let mut out = String::new();
    for span in &spans {
        match span {
            Span::Text(literal) => out.push_str(&text_to_asciidoc(literal)),
            Span::Xref(xref) => {
                if xref.slot.is_some() || xref.locality.is_some() || xref.style.is_some() {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: format!(
                            "the cross-reference arguments on `#{}` are not carried by `<<…>>`",
                            xref.target
                        ),
                    });
                }
                out.push_str(&format!("<<{}>>", xref.target));
            }
            Span::Interpolation(inner) => {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: format!(
                        "the interpolation `{{{}}}` has no AsciiDoc equivalent",
                        inner.trim()
                    ),
                });
                out.push_str(&format!("{{{inner}}}"));
            }
            Span::Construct(construct) => {
                out.push_str(&construct_to_asciidoc(construct, losses, path));
            }
        }
    }
    out
}

fn construct_to_asciidoc(construct: &Construct, losses: &mut Vec<Loss>, path: &str) -> String {
    match construct.type_value.as_str() {
        "footnote" => {
            if construct
                .slots
                .iter()
                .any(|(key, _)| matches!(key.as_str(), "id" | "reuse"))
            {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: "the footnote identifier or reuse slot is not carried by AsciiDoc `footnote:[]`"
                        .to_string(),
                });
            }
            let content = construct.content.as_deref().unwrap_or("");
            let converted = sel_inline_to_asciidoc(content, losses, path);
            format!("footnote:[{converted}]")
        }
        "math.formula" => {
            let surface = construct.slot("surface").unwrap_or("asciimath");
            if surface != "asciimath" {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: format!(
                        "the formula surface `{surface}` is not carried by AsciiDoc `stem:[]`"
                    ),
                });
            }
            let content = construct.content.as_deref().unwrap_or("");
            format!("stem:[{}]", construct_content_raw(content))
        }
        "link" => {
            let target = construct.slot("target").unwrap_or("");
            let label = construct.content.as_deref().unwrap_or(target);
            let converted = sel_inline_to_asciidoc(label, losses, path);
            let target = target.trim_matches('"');
            format!("link:{target}[{converted}]")
        }
        "image" => {
            let image_path = construct.slot("path").unwrap_or("");
            let alt = construct.slot("alt").unwrap_or("");
            format!("image:{image_path}[{alt}]")
        }
        other => {
            losses.push(Loss {
                path: path.to_string(),
                reason: format!(
                    "the inline construct `{other}` has no AsciiDoc equivalent; it is kept as text"
                ),
            });
            inline::render_construct(construct)
                .replace('{', "\\{")
                .replace('}', "\\}")
        }
    }
}

fn construct_content_raw(content: &str) -> String {
    // The formula body is written as the surface text it came from.
    content.to_string()
}

/// Convert native shared shorthand in a literal run to AsciiDoc inline syntax.
fn text_to_asciidoc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '`' {
            if let Some(end) = find_char(&chars, index + 1, '`') {
                let content: String = chars[index + 1..end].iter().collect();
                out.push('`');
                out.push_str(&content);
                out.push('`');
                index = end + 1;
                continue;
            }
        }
        if chars[index] == '*' && chars.get(index + 1) == Some(&'*') {
            if let Some(end) = find_delimiter_run(&chars, index + 2, '*', 2) {
                let content: String = chars[index + 2..end].iter().collect();
                out.push('*');
                out.push_str(&text_to_asciidoc(&content));
                out.push('*');
                index = end + 2;
                continue;
            }
        }
        if chars[index] == '_' {
            if let Some(end) = find_delimiter_run(&chars, index + 1, '_', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') && !content.ends_with(' ') {
                    out.push('_');
                    out.push_str(&text_to_asciidoc(&content));
                    out.push('_');
                    index = end + 1;
                    continue;
                }
            }
        }
        match chars[index] {
            '\\' => out.push_str("\\\\"),
            '*' | '_' | '`' | '[' | ']' | '<' | '>' if needs_escape(&chars, index) => {
                out.push('\\');
                out.push(chars[index]);
            }
            other => out.push(other),
        }
        index += 1;
    }
    out
}

fn needs_escape(chars: &[char], index: usize) -> bool {
    let _ = (chars, index);
    true
}

//! The Markdown surface (Selagraph Extension 2, *Document surfaces*).
//!
//! [`parse`] reads a Markdown document — ATX and setext headings, paragraphs,
//! lists, fenced code, GFM tables, block quotes and GitHub alerts, footnote
//! definitions, images, links, inline math and raw HTML — into a
//! [`SurfaceDoc`]. [`write`] projects a model graph back to Markdown.
//!
//! The declared round-trip classes (Extension 2, *Declared classes per
//! surface*): headings of depth one to six, paragraphs, lists and code are
//! lossless; a heading of depth beyond six is lossy and names the heading and
//! its excess depth; raw HTML is normalized (the raw block is kept as a raw
//! block).

use std::collections::BTreeMap;

use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline::{self, Construct, Xref};
use crate::projections::Loss;

// --- import -----------------------------------------------------------------

/// Read a Markdown document into the surface document model.
pub fn parse(source: &str) -> SurfaceDoc {
    let lines: Vec<&str> = source
        .lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut doc = SurfaceDoc::iso_standard();
    let (definitions, blocks) = parse_blocks(&lines, &mut doc);
    let mut blocks = blocks;
    resolve_footnotes_in_blocks(&mut blocks, &definitions, &mut doc);
    doc.blocks = blocks;
    doc
}

/// Footnote definitions collected from the document, by label, with their
/// content converted to native inline syntax.
type FootnoteDefinitions = BTreeMap<String, String>;

#[derive(Debug, Clone)]
enum Flat {
    Depth(usize),
    Block(Block),
}

fn parse_blocks(lines: &[&str], doc: &mut SurfaceDoc) -> (FootnoteDefinitions, Vec<Block>) {
    let mut flat: Vec<Flat> = Vec::new();
    let mut definitions: FootnoteDefinitions = BTreeMap::new();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            index += 1;
            continue;
        }
        // footnote definition `[^label]: text`
        if let Some(rest) = trimmed.strip_prefix("[^") {
            if let Some((label, text)) = rest.split_once("]:") {
                let label = label.trim().to_string();
                let mut body = vec![text.trim().to_string()];
                index += 1;
                while index < lines.len()
                    && !lines[index].trim().is_empty()
                    && (lines[index].starts_with(' ') || lines[index].starts_with('\t'))
                {
                    body.push(lines[index].trim().to_string());
                    index += 1;
                }
                let converted =
                    markdown_inline_to_sel(&body.join("\n"), &definitions, &mut doc.losses);
                definitions.insert(label, converted);
                continue;
            }
        }
        // fenced code block
        if let Some(fence) = fence_opening(trimmed) {
            let (language, id, title) = parse_info_string(&fence.info, doc);
            let start = index + 1;
            let mut end = start;
            while end < lines.len() {
                let candidate = lines[end].trim();
                if candidate.len() >= fence.length
                    && candidate.chars().all(|c| c == fence.character)
                {
                    break;
                }
                end += 1;
            }
            let text = lines[start..end].join("\n");
            flat.push(Flat::Block(Block::Code {
                id,
                title,
                language,
                text,
            }));
            index = (end + 1).min(lines.len());
            continue;
        }
        // ATX heading
        if let Some((level, title)) = atx_heading(trimmed) {
            push_heading(&mut flat, level, title, doc);
            index += 1;
            continue;
        }
        // setext heading
        if let Some(next) = lines.get(index + 1) {
            let next_trimmed = next.trim();
            if !next_trimmed.is_empty()
                && (next_trimmed.chars().all(|c| c == '=')
                    || next_trimmed.chars().all(|c| c == '-'))
                && next_trimmed.len() >= 3
            {
                let level = if next_trimmed.starts_with('=') { 1 } else { 2 };
                push_heading(&mut flat, level, trimmed.to_string(), doc);
                index += 2;
                continue;
            }
        }
        // thematic break
        if is_thematic_break(trimmed) {
            flat.push(Flat::Block(Block::Raw {
                target: "markdown".to_string(),
                text: trimmed.to_string(),
            }));
            index += 1;
            continue;
        }
        // blockquote / GitHub alert
        if trimmed.starts_with('>') {
            let mut inner: Vec<String> = Vec::new();
            while index < lines.len() {
                let current = lines[index].trim_start();
                if let Some(rest) = current.strip_prefix('>') {
                    inner.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
                    index += 1;
                } else {
                    break;
                }
            }
            if let Some((kind, rest)) = alert_header(&inner) {
                let body: Vec<&str> = rest.iter().map(String::as_str).collect::<Vec<_>>();
                let (_, blocks) = parse_blocks(&body, doc);
                flat.push(Flat::Block(Block::Admonition {
                    kind,
                    id: None,
                    title: None,
                    blocks,
                }));
            } else {
                let body: Vec<&str> = inner.iter().map(String::as_str).collect();
                let (_, blocks) = parse_blocks(&body, doc);
                flat.push(Flat::Block(Block::Quote {
                    id: None,
                    author: None,
                    source: None,
                    locality: None,
                    blocks,
                }));
            }
            continue;
        }
        // GFM table
        if let Some(table) = parse_gfm_table(lines, index, doc) {
            flat.push(Flat::Block(table.block));
            index = table.next;
            continue;
        }
        // list
        if let Some((ordered, _)) = markdown_list_marker(trimmed) {
            let mut items: Vec<String> = Vec::new();
            while index < lines.len() {
                let current = lines[index].trim();
                if current.is_empty() {
                    break;
                }
                if let Some((item_ordered, text)) = markdown_list_marker(current) {
                    if !items.is_empty() && item_ordered != ordered {
                        break;
                    }
                    items.push(markdown_inline_to_sel(text, &definitions, &mut doc.losses));
                    index += 1;
                    continue;
                }
                if lines[index].starts_with("  ") || lines[index].starts_with('\t') {
                    if let Some(last) = items.last_mut() {
                        last.push(' ');
                        last.push_str(&markdown_inline_to_sel(
                            current,
                            &definitions,
                            &mut doc.losses,
                        ));
                    }
                    index += 1;
                    continue;
                }
                break;
            }
            flat.push(Flat::Block(Block::List { ordered, items }));
            continue;
        }
        // raw HTML block
        if is_html_block_start(trimmed) {
            let mut html = Vec::new();
            while index < lines.len() {
                let current = lines[index];
                if current.trim().is_empty() {
                    break;
                }
                html.push(current.to_string());
                index += 1;
            }
            flat.push(Flat::Block(Block::Raw {
                target: "html".to_string(),
                text: html.join("\n"),
            }));
            continue;
        }
        // a paragraph that is a single image: a figure
        if trimmed.starts_with("![") {
            if let Some((alt, path, title)) = parse_markdown_image(trimmed) {
                flat.push(Flat::Block(Block::Figure {
                    id: None,
                    title: title.filter(|t| !t.is_empty()),
                    path,
                    alt,
                }));
                index += 1;
                continue;
            }
        }
        // paragraph
        let mut paragraph = vec![trimmed.to_string()];
        index += 1;
        while index < lines.len() {
            let next = lines[index];
            let next_trimmed = next.trim();
            if next_trimmed.is_empty() || starts_block_markdown(lines, index) {
                break;
            }
            paragraph.push(next_trimmed.to_string());
            index += 1;
        }
        let raw = paragraph.join("\n");
        let text = markdown_inline_to_sel(&raw, &definitions, &mut doc.losses);
        flat.push(Flat::Block(Block::Paragraph { text }));
    }
    let blocks = nest_flat(flat);
    (definitions, blocks)
}

fn push_heading(flat: &mut Vec<Flat>, level: usize, title: String, doc: &mut SurfaceDoc) {
    let (title, id) = split_heading_attributes(title.trim());
    if level > 6 {
        doc.losses.push(Loss {
            path: "document".to_string(),
            reason: format!(
                "the heading `{title}` has depth {level} beyond six; the excess depth is lost"
            ),
        });
    }
    if level == 1 && doc.title.is_none() {
        doc.title = Some(markdown_inline_to_sel(
            &title,
            &BTreeMap::new(),
            &mut doc.losses,
        ));
        return;
    }
    let depth = if level == 1 { 2 } else { level.min(6) };
    let converted = markdown_inline_to_sel(&title, &BTreeMap::new(), &mut doc.losses);
    let plain = title.trim();
    let (type_value, region) = Block::heading_type(plain, depth);
    let mut slots = Vec::new();
    if let Some(region) = region {
        slots.push(("title-from".to_string(), region.to_string()));
    }
    flat.push(Flat::Depth(depth));
    flat.push(Flat::Block(Block::Section {
        depth,
        title: if region.is_some() {
            None
        } else {
            Some(converted)
        },
        id,
        type_value,
        slots,
        blocks: Vec::new(),
    }));
}

fn nest_flat(flat: Vec<Flat>) -> Vec<Block> {
    let mut root: Vec<Block> = Vec::new();
    let mut stack: Vec<(usize, Vec<Block>)> = Vec::new();
    for item in flat {
        match item {
            Flat::Depth(depth) => {
                while let Some((open, _)) = stack.last() {
                    if *open >= depth {
                        let (_, blocks) = stack.pop().expect("stack non-empty");
                        attach_section(&mut stack, &mut root, blocks);
                    } else {
                        break;
                    }
                }
                stack.push((depth, Vec::new()));
            }
            Flat::Block(block) => {
                if let Some((_, blocks)) = stack.last_mut() {
                    blocks.push(block);
                } else {
                    root.push(block);
                }
            }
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

struct Fence {
    character: char,
    length: usize,
    info: String,
}

fn fence_opening(trimmed: &str) -> Option<Fence> {
    // Only backtick fences carry an info string; tildes are not used here.
    if !trimmed.starts_with("```") {
        return None;
    }
    let length = trimmed.chars().take_while(|c| *c == '`').count();
    let info = trimmed[length..].trim().to_string();
    Some(Fence {
        character: '`',
        length: length.max(3),
        info,
    })
}

fn parse_info_string(
    info: &str,
    doc: &mut SurfaceDoc,
) -> (Option<String>, Option<String>, Option<String>) {
    let tokens = split_info_tokens(info);
    let mut language = None;
    let mut id = None;
    let mut title = None;
    for (position, token) in tokens.iter().enumerate() {
        if let Some((key, value)) = token.split_once('=') {
            let value = value.trim_matches('"').to_string();
            match key.trim() {
                "id" => id = Some(value),
                "title" => {
                    title = Some(markdown_inline_to_sel(
                        &value,
                        &BTreeMap::new(),
                        &mut doc.losses,
                    ))
                }
                _ => {}
            }
        } else if position == 0 && !token.is_empty() {
            language = Some(token.to_string());
        }
    }
    (language, id, title)
}

fn split_info_tokens(info: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for character in info.chars() {
        match character {
            '"' => {
                in_quotes = !in_quotes;
                current.push(character);
            }
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn atx_heading(trimmed: &str) -> Option<(usize, String)> {
    let level = trimmed.chars().take_while(|c| *c == '#').count();
    if level == 0 {
        return None;
    }
    let rest = trimmed[level..].strip_prefix(' ')?;
    let mut title = rest.trim().to_string();
    // strip optional closing hashes
    while title.ends_with('#') {
        let without = title.trim_end_matches('#');
        if without.is_empty() || without.ends_with(' ') {
            title = without.trim_end().to_string();
        } else {
            break;
        }
    }
    Some((level, title))
}

fn split_heading_attributes(title: &str) -> (String, Option<String>) {
    let trimmed = title.trim();
    if let Some(open) = trimmed.rfind('{') {
        if trimmed.ends_with('}') {
            let inner = &trimmed[open + 1..trimmed.len() - 1];
            let mut id = None;
            let mut classes = Vec::new();
            for token in inner.split_whitespace() {
                if let Some(value) = token.strip_prefix('#') {
                    id = Some(value.to_string());
                } else if token.starts_with('.') {
                    classes.push(token.to_string());
                }
            }
            if id.is_some() || !classes.is_empty() {
                return (trimmed[..open].trim().to_string(), id);
            }
        }
    }
    (trimmed.to_string(), None)
}

fn is_thematic_break(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let first = trimmed.chars().next().unwrap_or(' ');
    matches!(first, '-' | '*' | '_')
        && trimmed.chars().all(|c| c == first || c == ' ')
        && trimmed.chars().filter(|c| *c == first).count() >= 3
}

fn alert_header(lines: &[String]) -> Option<(String, Vec<String>)> {
    let first = lines.first()?.trim();
    let inner = first.strip_prefix("[!")?.strip_suffix(']')?;
    let kind = inner.to_lowercase();
    if !matches!(
        kind.as_str(),
        "note" | "tip" | "important" | "warning" | "caution"
    ) {
        return None;
    }
    Some((kind, lines[1..].to_vec()))
}

fn markdown_list_marker(trimmed: &str) -> Option<(bool, &str)> {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some((false, rest.trim()));
        }
    }
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        if let Some(rest) = trimmed[digits.len()..].strip_prefix(". ") {
            return Some((true, rest.trim()));
        }
    }
    None
}

fn is_html_block_start(trimmed: &str) -> bool {
    if trimmed.starts_with("<!--") {
        return true;
    }
    let Some(rest) = trimmed.strip_prefix('<') else {
        return false;
    };
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let tag: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    if tag.is_empty() {
        return false;
    }
    matches!(
        tag.as_str(),
        "div"
            | "table"
            | "figure"
            | "section"
            | "article"
            | "aside"
            | "details"
            | "summary"
            | "p"
            | "pre"
            | "ul"
            | "ol"
            | "dl"
            | "blockquote"
            | "hr"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "html"
            | "head"
            | "body"
            | "script"
            | "style"
    )
}

struct ParsedTable {
    block: Block,
    next: usize,
}

fn parse_gfm_table(lines: &[&str], index: usize, doc: &mut SurfaceDoc) -> Option<ParsedTable> {
    let header_line = lines.get(index)?.trim();
    let delimiter_line = lines.get(index + 1)?.trim();
    if !header_line.contains('|') || !delimiter_line.contains('-') {
        return None;
    }
    let delimiter_cells = split_table_cells(delimiter_line);
    if delimiter_cells.is_empty()
        || !delimiter_cells.iter().all(|cell| {
            let cell = cell.trim();
            !cell.is_empty() && cell.chars().all(|c| c == '-' || c == ':' || c == ' ')
        })
    {
        return None;
    }
    let header = split_table_cells(header_line);
    if header.len() != delimiter_cells.len() {
        return None;
    }
    let mut rows: Vec<String> = Vec::new();
    let header_cells: Vec<String> = header
        .iter()
        .map(|cell| markdown_inline_to_sel(cell.trim(), &BTreeMap::new(), &mut doc.losses))
        .collect();
    rows.push(format!("{} |", header_cells.join(" | ")));
    let mut next = index + 2;
    let mut has_body = false;
    while next < lines.len() {
        let current = lines[next].trim();
        if current.is_empty() || !current.contains('|') {
            break;
        }
        let cells = split_table_cells(current);
        let converted: Vec<String> = cells
            .iter()
            .map(|cell| markdown_inline_to_sel(cell.trim(), &BTreeMap::new(), &mut doc.losses))
            .collect();
        rows.push(format!("{} |", converted.join(" | ")));
        next += 1;
        has_body = true;
    }
    if has_body {
        doc.losses.push(Loss {
            path: "document".to_string(),
            reason: "the GFM table carries one header row and no table identifier or title"
                .to_string(),
        });
    }
    Some(ParsedTable {
        block: Block::Table {
            id: None,
            title: None,
            header_rows: Some(1),
            rows,
        },
        next,
    })
}

fn split_table_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for character in trimmed.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => {
                escaped = true;
                current.push('\\');
            }
            '|' => cells.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    cells.push(current);
    cells
}

fn starts_block_markdown(lines: &[&str], index: usize) -> bool {
    let line = lines[index];
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if atx_heading(trimmed).is_some()
        || fence_opening(trimmed).is_some()
        || trimmed.starts_with('>')
        || markdown_list_marker(trimmed).is_some()
        || is_thematic_break(trimmed)
        || is_html_block_start(trimmed)
        || trimmed.starts_with("* [[[")
    {
        return true;
    }
    if trimmed.starts_with('[') || trimmed.starts_with("![") {
        return true;
    }
    if trimmed.starts_with("[^") && trimmed.contains("]:") {
        return true;
    }
    // GFM table: a line with pipes followed by a delimiter row
    if trimmed.contains('|') {
        if let Some(next) = lines.get(index + 1) {
            let next = next.trim();
            if next.contains('-')
                && next
                    .chars()
                    .all(|c| c == '-' || c == ':' || c == '|' || c == ' ')
            {
                return true;
            }
        }
    }
    false
}

fn resolve_footnotes_in_blocks(
    blocks: &mut [Block],
    definitions: &FootnoteDefinitions,
    doc: &mut SurfaceDoc,
) {
    for block in blocks {
        match block {
            Block::Section { blocks, .. }
            | Block::Admonition { blocks, .. }
            | Block::Example { blocks, .. }
            | Block::Quote { blocks, .. }
            | Block::Typed { blocks, .. } => resolve_footnotes_in_blocks(blocks, definitions, doc),
            Block::Paragraph { text } => {
                *text = resolve_footnote_refs(text, definitions, doc);
            }
            Block::List { items, .. } => {
                for item in items {
                    *item = resolve_footnote_refs(item, definitions, doc);
                }
            }
            Block::Table { rows, .. } => {
                for row in rows {
                    *row = resolve_footnote_refs(row, definitions, doc);
                }
            }
            _ => {}
        }
    }
}

/// Replace `[^label]` references with footnote constructs, using the
/// definitions collected for the document: `id-…` labels are identifier
/// footnotes, a label with a definition is an ordinary footnote and a label
/// without one is a reuse.
fn resolve_footnote_refs(
    text: &str,
    definitions: &FootnoteDefinitions,
    _doc: &mut SurfaceDoc,
) -> String {
    if !text.contains("[^") {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '\\' && index + 1 < chars.len() {
            out.push(chars[index]);
            out.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if chars[index] == '['
            && chars.get(index + 1) == Some(&'^')
            && !matches!(chars.get(index + 2), Some(' ') | Some('\t'))
        {
            if let Some(close) = (index + 2..chars.len()).find(|i| chars[*i] == ']') {
                let label: String = chars[index + 2..close].iter().collect();
                if !label.contains('[') && !label.contains(' ') {
                    let replacement = if let Some(name) = label.strip_prefix("id-") {
                        match definitions.get(&label) {
                            Some(content) => {
                                let construct = Construct {
                                    type_value: "footnote".to_string(),
                                    slots: vec![("id".to_string(), name.to_string())],
                                    content: Some(content.clone()),
                                };
                                inline::render_construct(&construct)
                            }
                            None => {
                                let construct = Construct {
                                    type_value: "footnote".to_string(),
                                    slots: vec![("reuse".to_string(), name.to_string())],
                                    content: Some(String::new()),
                                };
                                inline::render_construct(&construct)
                            }
                        }
                    } else {
                        match definitions.get(&label) {
                            Some(content) => inline::render_construct(&Construct::with_content(
                                "footnote",
                                content.clone(),
                            )),
                            None => format!("[^{label}]"),
                        }
                    };
                    out.push_str(&replacement);
                    index = close + 1;
                    continue;
                }
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

fn parse_markdown_image(text: &str) -> Option<(String, String, Option<String>)> {
    let rest = text.strip_prefix("![")?;
    let close = rest.find("](")?;
    let alt = rest[..close].to_string();
    let after = &rest[close + 2..];
    let end = after.rfind(')')?;
    let target = after[..end].trim();
    let (path, title) = split_link_target(target);
    Some((alt, path, title))
}

fn split_link_target(target: &str) -> (String, Option<String>) {
    let target = target.trim();
    if let Some(open) = target.find(" \"") {
        if target.ends_with('"') {
            let path = target[..open].trim().to_string();
            let title = target[open + 2..target.len() - 1].to_string();
            return (path, Some(title));
        }
    }
    if let Some(open) = target.find(" '") {
        if target.ends_with('\'') {
            let path = target[..open].trim().to_string();
            let title = target[open + 2..target.len() - 1].to_string();
            return (path, Some(title));
        }
    }
    (target.to_string(), None)
}

/// Convert a Markdown inline text run to the native Selagraph inline syntax.
pub fn markdown_inline_to_sel(
    text: &str,
    definitions: &FootnoteDefinitions,
    losses: &mut Vec<Loss>,
) -> String {
    let _ = (&definitions, &losses);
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
        if rest.starts_with("$") && !rest.starts_with("$$") {
            if let Some(end) = find_unescaped(&chars, index + 1, '$') {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') && !content.ends_with(' ') {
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
        }
        if chars[index] == '`' {
            let run = chars[index..].iter().take_while(|c| **c == '`').count();
            let mut search = index + run;
            let mut found = None;
            while search < chars.len() {
                if chars[search] == '`' {
                    let closing = chars[search..].iter().take_while(|c| **c == '`').count();
                    if closing == run {
                        found = Some(search);
                        break;
                    }
                    search += closing;
                } else {
                    search += 1;
                }
            }
            if let Some(end) = found {
                let content: String = chars[index + run..end].iter().collect();
                out.push('`');
                out.push_str(&inline::escape_sel_inline(&content));
                out.push('`');
                index = end + run;
                continue;
            }
        }
        if rest.starts_with("![") {
            if let Some(close) = rest.find("](") {
                if let Some(end) = rest[close + 2..].find(')') {
                    let alt: String = rest[2..close].to_string();
                    let target: String = rest[close + 2..close + 2 + end].to_string();
                    let (path, title) = split_link_target(&target);
                    let mut slots = vec![("path".to_string(), path)];
                    slots.push((
                        "alt".to_string(),
                        markdown_inline_to_sel(&alt, definitions, losses),
                    ));
                    if let Some(title) = title {
                        slots.push((
                            "title".to_string(),
                            markdown_inline_to_sel(&title, definitions, losses),
                        ));
                    }
                    let construct = Construct {
                        type_value: "image".to_string(),
                        slots,
                        content: None,
                    };
                    out.push_str(&inline::render_construct(&construct));
                    index += close + 2 + end + 1;
                    continue;
                }
            }
        }
        if chars[index] == '[' && !rest.starts_with("[^") {
            if let Some(close) = find_matching_bracket(&chars, index) {
                if chars.get(close + 1) == Some(&'(') {
                    if let Some(end) = find_unescaped(&chars, close + 2, ')') {
                        let label: String = chars[index + 1..close].iter().collect();
                        let target: String = chars[close + 2..end].iter().collect();
                        let (path, title) = split_link_target(&target);
                        if let Some(target_id) = path.strip_prefix('#') {
                            let parsed_title = title.as_deref().and_then(parse_xref_title);
                            if label == format!("#{target_id}") || label.is_empty() {
                                let xref = Xref {
                                    target: target_id.to_string(),
                                    slot: parsed_title.as_ref().and_then(|(s, _, _)| s.clone()),
                                    locality: parsed_title.as_ref().and_then(|(_, l, _)| l.clone()),
                                    style: parsed_title.as_ref().and_then(|(_, _, st)| st.clone()),
                                };
                                out.push_str(&inline::render_xref(&xref));
                            } else {
                                let construct = Construct {
                                    type_value: "citation".to_string(),
                                    slots: vec![("target".to_string(), format!("#{target_id}"))],
                                    content: Some(markdown_inline_to_sel(
                                        &label,
                                        definitions,
                                        losses,
                                    )),
                                };
                                out.push_str(&inline::render_construct(&construct));
                            }
                        } else {
                            let mut slots = vec![("target".to_string(), path)];
                            if let Some(title) = title {
                                if !title.is_empty() {
                                    slots.push((
                                        "title".to_string(),
                                        markdown_inline_to_sel(&title, definitions, losses),
                                    ));
                                }
                            }
                            let construct = Construct {
                                type_value: "link".to_string(),
                                slots,
                                content: Some(if label.is_empty() {
                                    inline::escape_sel_inline(&target)
                                } else {
                                    markdown_inline_to_sel(&label, definitions, losses)
                                }),
                            };
                            out.push_str(&inline::render_construct(&construct));
                        }
                        index = end + 1;
                        continue;
                    }
                }
            }
        }
        if chars[index] == '<' {
            if let Some(end) = rest.find('>') {
                let inner = &rest[1..end];
                if inner.starts_with("http://")
                    || inner.starts_with("https://")
                    || inner.starts_with("mailto:")
                {
                    let construct = Construct {
                        type_value: "link".to_string(),
                        slots: vec![("target".to_string(), inner.to_string())],
                        content: Some(inline::escape_sel_inline(inner)),
                    };
                    out.push_str(&inline::render_construct(&construct));
                    index += end + 1;
                    continue;
                }
            }
        }
        if rest.starts_with("**") {
            if let Some(end) = find_delimiter(&chars, index + 2, "**") {
                let content: String = chars[index + 2..end].iter().collect();
                if !content.is_empty() {
                    let converted = markdown_inline_to_sel(&content, definitions, losses);
                    out.push_str(&format!("**{converted}**"));
                    index = end + 2;
                    continue;
                }
            }
        }
        if rest.starts_with("__") {
            if let Some(end) = find_delimiter(&chars, index + 2, "__") {
                let content: String = chars[index + 2..end].iter().collect();
                if !content.is_empty() {
                    let converted = markdown_inline_to_sel(&content, definitions, losses);
                    out.push_str(&format!("**{converted}**"));
                    index = end + 2;
                    continue;
                }
            }
        }
        if rest.starts_with("~~") {
            if let Some(end) = find_delimiter(&chars, index + 2, "~~") {
                let content: String = chars[index + 2..end].iter().collect();
                if !content.is_empty() {
                    let converted = markdown_inline_to_sel(&content, definitions, losses);
                    out.push_str(&format!("~~{converted}~~"));
                    index = end + 2;
                    continue;
                }
            }
        }
        if rest.starts_with("==") {
            if let Some(end) = find_delimiter(&chars, index + 2, "==") {
                let content: String = chars[index + 2..end].iter().collect();
                if !content.is_empty() {
                    let converted = markdown_inline_to_sel(&content, definitions, losses);
                    out.push_str(&format!("=={converted}=="));
                    index = end + 2;
                    continue;
                }
            }
        }
        if (chars[index] == '*' || chars[index] == '_')
            && chars.get(index + 1) != Some(&chars[index])
        {
            let delimiter = chars[index];
            if let Some(end) = find_emoji_delimiter(&chars, index + 1, delimiter) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') && !content.ends_with(' ') {
                    let converted = markdown_inline_to_sel(&content, definitions, losses);
                    out.push_str(&format!("_{converted}_"));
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

fn parse_xref_title(title: &str) -> Option<(Option<String>, Option<String>, Option<String>)> {
    let mut slot = None;
    let mut locality = None;
    let mut style = None;
    let mut found = false;
    for part in title.split(';') {
        if let Some((key, value)) = part.split_once(':') {
            let value = value.trim().to_string();
            match key.trim() {
                "slot" => {
                    slot = Some(value);
                    found = true;
                }
                "locality" => {
                    locality = Some(value);
                    found = true;
                }
                "style" => {
                    style = Some(value);
                    found = true;
                }
                _ => {}
            }
        }
    }
    found.then_some((slot, locality, style))
}

fn find_matching_bracket(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = start;
    while index < chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        match chars[index] {
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn find_unescaped(chars: &[char], start: usize, needle: char) -> Option<usize> {
    let mut index = start;
    while index < chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == needle {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn find_delimiter(chars: &[char], start: usize, needle: &str) -> Option<usize> {
    let needle: Vec<char> = needle.chars().collect();
    let mut index = start;
    while index + needle.len() <= chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index..index + needle.len()] == needle[..] {
            let next = chars.get(index + needle.len());
            if next == Some(&needle[0]) {
                index += needle.len();
                continue;
            }
            return Some(index);
        }
        index += 1;
    }
    None
}

fn find_emoji_delimiter(chars: &[char], start: usize, needle: char) -> Option<usize> {
    let mut index = start;
    while index < chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == needle && chars.get(index + 1) != Some(&needle) {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn push_literal(out: &mut String, character: char) {
    match character {
        '\\' => out.push_str("\\\\"),
        '{' => out.push_str("\\{"),
        '}' => out.push_str("\\}"),
        other => out.push(other),
    }
}

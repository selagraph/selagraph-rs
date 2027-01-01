//! The surface document model and its native Selagraph rendering.
//!
//! The importers (AsciiDoc, Markdown, reStructuredText, Pandoc JSON) read
//! their surface into a [`SurfaceDoc`]: a title, the module uses, the
//! document metadata and a tree of [`Block`]s whose text is already in the
//! native inline syntax (with literal characters escaped). [`render_sel`]
//! writes it as a Selagraph document (syntax v2) that parses cleanly and
//! checks clean.

use crate::projections::Loss;

/// A document read from an external surface, before it is written as
/// Selagraph.
#[derive(Debug, Clone, Default)]
pub struct SurfaceDoc {
    /// The modules the document uses (`iso-standard`).
    pub uses: Vec<String>,
    /// The type value of the document root, where the surface defines its own
    /// model (`linkml.schema`, `shacl.shapes-graph`, `aas.environment`);
    /// `None` for the ISO document model (`iso-standard.document`).
    pub root_type: Option<String>,
    /// The prefix bindings of the document (`prefix), as a top-level
    /// `prefixes` group; binds the CURIEs the surface values carry.
    pub prefixes: Vec<(String, String)>,
    /// The document title, where the surface declares one.
    pub title: Option<String>,
    /// Further root slots, as `(key, Sel value text)`.
    pub root_slots: Vec<(String, String)>,
    /// The document metadata declarations, as `(key, Sel value text)`.
    pub meta: Vec<(String, String)>,
    /// The blocks of the document, in document order.
    pub blocks: Vec<Block>,
    /// The constructs the surface could not carry, reported as losses.
    pub losses: Vec<Loss>,
}

impl SurfaceDoc {
    /// A document that uses the ISO document model.
    pub fn iso_standard() -> Self {
        SurfaceDoc {
            uses: vec!["iso-standard".to_string()],
            ..SurfaceDoc::default()
        }
    }
}

/// A block of a surface document.
#[derive(Debug, Clone)]
pub enum Block {
    /// A section heading with its nested blocks.
    Section {
        /// The depth of the heading (2 to 6: the tilde count).
        depth: usize,
        /// The title in the native inline syntax, where the heading carries one.
        title: Option<String>,
        /// The identifier of the section, where it carries one.
        id: Option<String>,
        /// The type value: an ISO document model class where the mapping fits.
        type_value: String,
        /// Further slots of the section (`title-from`, `obligation`, …).
        slots: Vec<(String, String)>,
        /// The nested blocks of the section.
        blocks: Vec<Block>,
    },
    /// A paragraph whose text is native inline content.
    Paragraph { text: String },
    /// A list: items in native inline content.
    List { ordered: bool, items: Vec<String> },
    /// A table: rows are native table row texts (`cell | cell |`).
    Table {
        id: Option<String>,
        title: Option<String>,
        header_rows: Option<usize>,
        rows: Vec<String>,
    },
    /// A code block.
    Code {
        id: Option<String>,
        title: Option<String>,
        language: Option<String>,
        text: String,
    },
    /// An admonition block.
    Admonition {
        kind: String,
        id: Option<String>,
        title: Option<String>,
        blocks: Vec<Block>,
    },
    /// An example block.
    Example {
        id: Option<String>,
        title: Option<String>,
        blocks: Vec<Block>,
    },
    /// A figure or image.
    Figure {
        id: Option<String>,
        title: Option<String>,
        path: String,
        alt: String,
    },
    /// A bibliographic entry.
    BibliographyEntry {
        id: String,
        title: String,
        text: String,
    },
    /// A quote block with its attribution.
    Quote {
        id: Option<String>,
        author: Option<String>,
        source: Option<String>,
        locality: Option<String>,
        blocks: Vec<Block>,
    },
    /// A raw pass-through block.
    Raw { target: String, text: String },
    /// An include: the root instance of another document at the position.
    Include { path: String },
    /// Any other typed block: its type value, slots and nested blocks.
    Typed {
        type_value: String,
        id: Option<String>,
        title: Option<String>,
        slots: Vec<(String, String)>,
        blocks: Vec<Block>,
    },
}

impl Block {
    /// The ISO document model class of a heading, where the title maps to a
    /// boilerplate region; `iso-standard.section.clause` otherwise.
    ///
    /// Returns the type value and, for a boilerplate heading, the region whose
    /// localized title the heading delegates to (`title-from`).
    pub fn heading_type(title: &str, depth: usize) -> (String, Option<&'static str>) {
        let normalized = title.trim().to_lowercase();
        if depth == 2 {
            let region = match normalized.as_str() {
                "foreword" => Some(("iso-standard.section.foreword", "iso-standard.foreword")),
                "introduction" => Some((
                    "iso-standard.section.introduction",
                    "iso-standard.introduction",
                )),
                "scope" => Some(("iso-standard.section.scope", "iso-standard.scope")),
                "normative references" => {
                    Some(("iso-standard.section.normref", "iso-standard.normref"))
                }
                "terms and definitions" => {
                    Some(("iso-standard.section.terms", "iso-standard.terms"))
                }
                "bibliography" => Some((
                    "iso-standard.section.bibliography",
                    "iso-standard.bibliography",
                )),
                _ => None,
            };
            if let Some((type_value, region)) = region {
                return (type_value.to_string(), Some(region));
            }
        }
        if depth == 2 && (normalized.starts_with("annex") || normalized.starts_with("appendix")) {
            return ("iso-standard.section.annex".to_string(), None);
        }
        ("iso-standard.section.clause".to_string(), None)
    }
}

/// Render a surface document as a Selagraph document (syntax v2).
///
/// The output parses cleanly through [`crate::parser::parse`] and checks
/// clean (`selagraph check`): its sections are typed with the ISO document
/// model where the mappings fit, its inline text is in the native syntax and
/// every literal brace is escaped so evaluation never reads it as an
/// interpolation.
pub fn render_sel(doc: &SurfaceDoc) -> (String, Vec<Loss>) {
    let mut out = String::new();
    let mut losses = doc.losses.clone();
    for module in &doc.uses {
        out.push_str(&format!("use {module}\n"));
    }
    if !doc.uses.is_empty() {
        out.push('\n');
    }
    if !doc.prefixes.is_empty() {
        out.push_str("prefixes {\n");
        for (prefix, iri) in &doc.prefixes {
            out.push_str(&format!(
                "  {prefix}: {}\n",
                crate::interop::inline::quote_sel_string(iri)
            ));
        }
        out.push_str("}\n\n");
    }
    if let Some(title) = &doc.title {
        out.push_str(&format!(
            "title: {}\n",
            crate::interop::inline::quote_sel_string(title.trim())
        ));
    }
    out.push_str(&format!(
        "type: {}\n",
        doc.root_type.as_deref().unwrap_or("iso-standard.document")
    ));
    for (key, value) in &doc.root_slots {
        out.push_str(&format!("{key}: {value}\n"));
    }
    if !doc.meta.is_empty() {
        out.push_str("\nmeta {\n");
        for (key, value) in &doc.meta {
            out.push_str(&format!("  {key}: {value}\n"));
        }
        out.push_str("}\n");
    }
    for block in &doc.blocks {
        out.push('\n');
        render_block(block, 0, &mut out, &mut losses);
    }
    (out, losses)
}

fn indent(level: usize) -> String {
    "  ".repeat(level)
}

fn render_block(block: &Block, level: usize, out: &mut String, losses: &mut Vec<Loss>) {
    let pad = indent(level);
    match block {
        Block::Section {
            depth,
            title,
            id,
            type_value,
            slots,
            blocks,
        } => {
            let tildes = "~".repeat((*depth).clamp(2, 6));
            match title {
                Some(title) if !title.trim().is_empty() => {
                    out.push_str(&format!("{pad}{tildes} {}\n", title.trim()));
                }
                _ => out.push_str(&format!("{pad}{tildes}\n")),
            }
            out.push_str(&format!("{pad}type: {type_value}\n"));
            if let Some(id) = id {
                out.push_str(&format!("{pad}id: {id}\n"));
            }
            for (key, value) in slots {
                out.push_str(&format!("{pad}{key}: {value}\n"));
            }
            for child in blocks {
                out.push('\n');
                render_block(child, level, out, losses);
            }
        }
        Block::Paragraph { text } => {
            for line in text.split('\n') {
                let line = protect_paragraph_line(line);
                if line.is_empty() {
                    out.push('\n');
                } else {
                    out.push_str(&format!("{pad}{line}\n"));
                }
            }
        }
        Block::List { ordered, items } => {
            for item in items {
                let marker = if *ordered { "1." } else { "-" };
                let item = item.replace('\n', " ");
                out.push_str(&format!("{pad}{marker} {}\n", protect_list_item(&item)));
            }
        }
        Block::Table {
            id,
            title,
            header_rows,
            rows,
        } => {
            let inner = indent(level + 1);
            out.push_str(&format!("{pad}{{\n"));
            out.push_str(&format!("{inner}type: table\n"));
            if let Some(id) = id {
                out.push_str(&format!("{inner}id: {id}\n"));
            }
            if let Some(title) = title {
                out.push_str(&format!("{inner}title: {title}\n"));
            }
            if let Some(header_rows) = header_rows {
                out.push_str(&format!("{inner}header-rows: {header_rows}\n"));
            }
            if !rows.is_empty() {
                out.push('\n');
                for row in rows {
                    out.push_str(&format!("{inner}| {row}\n"));
                }
            }
            out.push_str(&format!("{pad}}}\n"));
        }
        Block::Code {
            id,
            title,
            language,
            text,
        } => {
            let close_collision = text.split('\n').any(|line| line.trim() == "```");
            let block_safe = !close_collision
                && text
                    .split('\n')
                    .all(|line| !line.trim().is_empty() && protect_paragraph_line(line) == line);
            if id.is_some() || title.is_some() {
                if block_safe {
                    let inner = indent(level + 1);
                    out.push_str(&format!("{pad}{{\n"));
                    out.push_str(&format!("{inner}type: code\n"));
                    if let Some(id) = id {
                        out.push_str(&format!("{inner}id: {id}\n"));
                    }
                    if let Some(title) = title {
                        out.push_str(&format!("{inner}title: {title}\n"));
                    }
                    if let Some(language) = language {
                        out.push_str(&format!("{inner}surface: {language}\n"));
                    }
                    if !text.is_empty() {
                        out.push('\n');
                        for line in text.split('\n') {
                            if line_trips_syntax_check(line) {
                                losses.push(Loss {
                                    path: "document".to_string(),
                                    reason: "a code line holds a brace span the edition-5 lexer rejects; its braces are written as fullwidth".to_string(),
                                });
                                out.push_str(&format!(
                                    "{inner}{}\n",
                                    escape_sel_inline(&neutralize_brace_span(line))
                                ));
                            } else {
                                out.push_str(&format!("{inner}{}\n", escape_sel_inline(line)));
                            }
                        }
                    }
                    out.push_str(&format!("{pad}}}\n"));
                    return;
                }
                losses.push(Loss {
                    path: "document".to_string(),
                    reason: "the code block metadata (id, title) is dropped because its content cannot be carried in a Selagraph brace block".to_string(),
                });
            }
            let fence = match language {
                Some(language) => format!("```{language}"),
                None => "```".to_string(),
            };
            out.push_str(&format!("{pad}{fence}\n"));
            for line in text.split('\n') {
                if line.trim() == "```" {
                    losses.push(Loss {
                        path: "document".to_string(),
                        reason: "a code line would close the Selagraph fence; it is escaped with a leading backslash".to_string(),
                    });
                    out.push_str(&format!("\\{line}\n"));
                } else if line_trips_syntax_check(line) {
                    losses.push(Loss {
                        path: "document".to_string(),
                        reason: "a code line holds a brace span the edition-5 lexer rejects; its braces are written as fullwidth".to_string(),
                    });
                    out.push_str(&format!(
                        "{}\n",
                        escape_sel_code(&neutralize_brace_span(line))
                    ));
                } else {
                    out.push_str(&format!("{}\n", escape_sel_code(line)));
                }
            }
            out.push_str(&format!("{pad}```\n"));
        }
        Block::Admonition {
            kind,
            id,
            title,
            blocks,
        } => {
            let inner = indent(level + 1);
            out.push_str(&format!("{pad}{{\n"));
            out.push_str(&format!("{inner}type: admonition\n"));
            out.push_str(&format!("{inner}kind: {kind}\n"));
            if let Some(id) = id {
                out.push_str(&format!("{inner}id: {id}\n"));
            }
            if let Some(title) = title {
                out.push_str(&format!("{inner}title: {title}\n"));
            }
            render_nested(blocks, level + 1, out, losses);
            out.push_str(&format!("{pad}}}\n"));
        }
        Block::Example { id, title, blocks } => {
            let inner = indent(level + 1);
            out.push_str(&format!("{pad}{{\n"));
            out.push_str(&format!("{inner}type: example\n"));
            if let Some(id) = id {
                out.push_str(&format!("{inner}id: {id}\n"));
            }
            if let Some(title) = title {
                out.push_str(&format!("{inner}title: {title}\n"));
            }
            render_nested(blocks, level + 1, out, losses);
            out.push_str(&format!("{pad}}}\n"));
        }
        Block::Figure {
            id,
            title,
            path,
            alt,
        } => {
            let inner = indent(level + 1);
            out.push_str(&format!("{pad}{{\n"));
            out.push_str(&format!("{inner}type: figure\n"));
            if let Some(id) = id {
                out.push_str(&format!("{inner}id: {id}\n"));
            }
            if let Some(title) = title {
                out.push_str(&format!("{inner}title: {title}\n"));
            }
            out.push_str(&format!(
                "{inner}path: {}\n",
                crate::interop::inline::quote_sel_string(path)
            ));
            let alt = if alt.trim().is_empty() { "image" } else { alt };
            out.push_str(&format!(
                "{inner}alt: {}\n",
                crate::interop::inline::quote_sel_string(alt)
            ));
            out.push_str(&format!("{pad}}}\n"));
        }
        Block::BibliographyEntry { id, title, text } => {
            let inner = indent(level + 1);
            out.push_str(&format!("{pad}{{\n"));
            out.push_str(&format!("{inner}type: relaton.bibliographic-item\n"));
            out.push_str(&format!("{inner}id: {id}\n"));
            out.push_str(&format!(
                "{inner}title: {}\n",
                crate::interop::inline::quote_sel_string(title)
            ));
            if !text.trim().is_empty() {
                out.push('\n');
                for line in text.split('\n').collect::<Vec<_>>().iter() {
                    let line = protect_paragraph_line(line);
                    out.push_str(&format!("{inner}{line}\n"));
                }
            }
            out.push_str(&format!("{pad}}}\n"));
        }
        Block::Quote {
            id,
            author,
            source,
            locality,
            blocks,
        } => {
            let inner = indent(level + 1);
            out.push_str(&format!("{pad}{{\n"));
            out.push_str(&format!("{inner}type: quote\n"));
            if let Some(id) = id {
                out.push_str(&format!("{inner}id: {id}\n"));
            }
            if let Some(author) = author {
                out.push_str(&format!("{inner}author: {author}\n"));
            }
            if let Some(source) = source {
                out.push_str(&format!("{inner}source: {source}\n"));
            }
            if let Some(locality) = locality {
                out.push_str(&format!(
                    "{inner}locality: {}\n",
                    crate::interop::inline::quote_sel_string(locality)
                ));
            }
            render_nested(blocks, level + 1, out, losses);
            out.push_str(&format!("{pad}}}\n"));
        }
        Block::Raw { target, text } => {
            let inner = indent(level + 1);
            out.push_str(&format!("{pad}{{\n"));
            out.push_str(&format!("{inner}type: raw\n"));
            out.push_str(&format!("{inner}target: {target}\n"));
            out.push('\n');
            for line in text.split('\n') {
                out.push_str(&format!("{inner}{}\n", escape_sel_code(line)));
            }
            out.push_str(&format!("{pad}}}\n"));
        }
        Block::Include { path } => {
            out.push_str(&format!(
                "{pad}include {}\n",
                crate::interop::inline::quote_sel_string(path)
            ));
        }
        Block::Typed {
            type_value,
            id,
            title,
            slots,
            blocks,
        } => {
            let inner = indent(level + 1);
            out.push_str(&format!("{pad}{{\n"));
            out.push_str(&format!("{inner}type: {type_value}\n"));
            if let Some(id) = id {
                out.push_str(&format!("{inner}id: {id}\n"));
            }
            if let Some(title) = title {
                out.push_str(&format!("{inner}title: {title}\n"));
            }
            for (key, value) in slots {
                out.push_str(&format!("{inner}{key}: {value}\n"));
            }
            render_nested(blocks, level + 1, out, losses);
            out.push_str(&format!("{pad}}}\n"));
        }
    }
}

/// Render the nested blocks of a typed block, separated from the slots by a
/// blank line.
fn render_nested(blocks: &[Block], level: usize, out: &mut String, losses: &mut Vec<Loss>) {
    for block in blocks {
        out.push('\n');
        render_block(block, level, out, losses);
    }
}

/// Escape a paragraph line whose start would be read as another block item
/// (`~~ heading`, `key: value`, `- item`, `1. item`, `| row`, `// comment`,
/// `[[anchor]]`, a code fence or a statement keyword).
fn protect_paragraph_line(line: &str) -> String {
    if line.is_empty() || line.starts_with('\\') {
        return line.to_string();
    }
    let risky = line.starts_with("~~")
        || line.starts_with("= ")
        || line.starts_with("```")
        || line.starts_with('|')
        || line.starts_with("//")
        || line.starts_with("[[")
        || is_list_marker(line)
        || is_declaration_start(line)
        || starts_with_keyword(line);
    if risky {
        format!("\\{line}")
    } else {
        line.to_string()
    }
}

fn protect_list_item(item: &str) -> String {
    if item.starts_with("~~") || item.starts_with("//") {
        format!("\\{item}")
    } else {
        item.to_string()
    }
}

fn is_list_marker(line: &str) -> bool {
    if line.starts_with("* ") || line.starts_with("- ") {
        return true;
    }
    let digits: String = line.chars().take_while(|c| c.is_ascii_digit()).collect();
    !digits.is_empty() && line[digits.len()..].starts_with(". ")
}

fn is_declaration_start(line: &str) -> bool {
    let mut rest = line;
    loop {
        let segment: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            .collect();
        if segment.is_empty() {
            return false;
        }
        rest = &rest[segment.len()..];
        let after_spaces = rest.trim_start_matches(' ');
        if after_spaces.starts_with(':') {
            return true;
        }
        if let Some(next) = rest.strip_prefix('.') {
            rest = next;
        } else {
            return false;
        }
    }
}

fn starts_with_keyword(line: &str) -> bool {
    for keyword in ["use ", "include ", "data ", "let ", "assert ", "rule "] {
        if let Some(rest) = line.strip_prefix(keyword) {
            if !rest.trim().is_empty() {
                return true;
            }
        }
    }
    false
}

fn escape_sel_code(line: &str) -> String {
    crate::interop::inline::escape_sel_code(line)
}

fn escape_sel_inline(line: &str) -> String {
    crate::interop::inline::escape_sel_inline(line)
}

/// Whether a line would trip the edition-5 lexer's brace-span check: a brace
/// span on one line that carries a single bar and is not an inline construct
/// (`{ type: … }`) or a CHAM annotation entry.
fn line_trips_syntax_check(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] != '{' {
            index += 1;
            continue;
        }
        let mut depth = 0usize;
        let mut end = None;
        for (offset, character) in chars[index..].iter().enumerate() {
            match character {
                '{' => depth += 1,
                '}' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(index + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            break;
        };
        let body: String = chars[index + 1..end].iter().collect();
        let trimmed = body.trim();
        let annotation = {
            let head: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
            !head.is_empty() && trimmed[head.len()..].starts_with('|')
        };
        if !trimmed.starts_with("type:") && !annotation {
            let single_bar = {
                let bytes = trimmed.as_bytes();
                let mut found = false;
                let mut cursor = 0usize;
                while cursor < bytes.len() {
                    if bytes[cursor] == b'|' {
                        if bytes.get(cursor + 1) == Some(&b'>') {
                            cursor += 2;
                            continue;
                        }
                        found = true;
                        break;
                    }
                    cursor += 1;
                }
                found
            };
            let when = trimmed
                .split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|token| token == "when");
            if single_bar || when {
                return true;
            }
        }
        index = end + 1;
    }
    false
}

/// Replace the braces of a line with their fullwidth forms so the lexer does
/// not read them as a brace span.
fn neutralize_brace_span(line: &str) -> String {
    line.replace('{', "｛").replace('}', "｝")
}

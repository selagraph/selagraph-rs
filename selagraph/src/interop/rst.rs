//! The reStructuredText surface (Selagraph Extension 2, *Document surfaces*;
//! R2, *Rosetta*).
//!
//! [`parse`] reads a reStructuredText document — underlined and
//! overline-and-underlined headings, paragraphs, literal blocks, bullet and
//! enumerated lists, field lists, directives (`note`, `warning`, `code-block`,
//! `image`, `figure`, `epigraph`, `list-table`, `include`, `raw`, …),
//! interpreted text roles, links, footnotes and inline literals — into a
//! [`SurfaceDoc`]. A heading underline shorter than its title, a malformed
//! directive or an unclosed role is reported as `SG-Surface-001` (R3) and the
//! document is not converted.
//!
//! The declared round-trip classes (Extension 2, *Declared classes per
//! surface*): directives with a model construct (note, warning, code) are
//! lossless; interpreted text roles with no graph equivalent are lossy and
//! name the role and the text it interpreted in the loss report.

use std::collections::BTreeMap;

use crate::core::{Diagnostic, Span};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline::{self, Construct, Xref};
use crate::projections::Loss;

/// Read a reStructuredText document into the surface document model.
///
/// A malformed surface text is an `SG-Surface-001` diagnostic naming the line
/// and column and the text that did not read.
pub fn parse(source: &str) -> Result<SurfaceDoc, Vec<Diagnostic>> {
    let lines: Vec<&str> = source
        .lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let mut line_starts = Vec::with_capacity(lines.len());
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        line_starts.push(offset);
        offset += line.len();
    }
    let mut doc = SurfaceDoc::iso_standard();
    let definitions = collect_footnote_definitions(&lines, &mut doc);
    let mut parser = Parser {
        source,
        line_starts: &line_starts,
        doc: &mut doc,
        definitions: &definitions,
        diagnostics: Vec::new(),
        styles: Vec::new(),
        any_heading: false,
    };
    let flat = parser.parse_blocks(&lines);
    if !parser.diagnostics.is_empty() {
        return Err(parser.diagnostics);
    }
    doc.blocks = nest_flat(flat);
    Ok(doc)
}

struct Parser<'a> {
    source: &'a str,
    line_starts: &'a [usize],
    doc: &'a mut SurfaceDoc,
    definitions: &'a BTreeMap<String, String>,
    diagnostics: Vec<Diagnostic>,
    /// The heading styles seen, in order of first appearance: the underline
    /// character and whether the heading is overlined. Section depth is two
    /// plus the style's position in this list.
    styles: Vec<(char, bool)>,
    any_heading: bool,
}

impl Parser<'_> {
    fn error(&mut self, line: usize, message: String) {
        let start = self.line_starts.get(line).copied().unwrap_or(0);
        let text = self
            .source
            .get(start..)
            .and_then(|rest| rest.lines().next())
            .unwrap_or("");
        let end = start + text.len();
        let span = Span::from_offsets(self.source, start, end);
        let number = span.line;
        self.diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Surface-001".to_string(),
            path: "document".to_string(),
            slot: None,
            value: None,
            message: format!("line {number}: {message}"),
            span: Some(span),
        });
    }

    fn parse_blocks(&mut self, lines: &[&str]) -> Vec<Flat> {
        let mut flat: Vec<Flat> = Vec::new();
        let mut pending_id: Option<String> = None;
        let mut index = 0usize;
        while index < lines.len() {
            let line = lines[index];
            let trimmed = line.trim();
            if trimmed.is_empty() {
                index += 1;
                continue;
            }
            // An overline-and-underlined heading: a punctuation run, the
            // title, then the same run.
            if let Some(character) = underline_char(trimmed) {
                if let Some(title) = lines.get(index + 1).and_then(|next| {
                    let next = next.trim();
                    (!next.is_empty()).then_some(next)
                }) {
                    if underline_char(lines.get(index + 2).copied().unwrap_or("").trim())
                        == Some(character)
                    {
                        let under = lines.get(index + 2).copied().unwrap_or("").trim();
                        if under.chars().count() < title.chars().count() {
                            self.error(
                                index + 2,
                                format!(
                                    "the heading underline is shorter than its title `{title}`"
                                ),
                            );
                        }
                        self.push_heading(&mut flat, title, (character, true), pending_id.take());
                        index += 3;
                        continue;
                    }
                }
            }
            // An underlined heading: the title, then an underline.
            if !trimmed.starts_with(".. ")
                && !trimmed.starts_with("| ")
                && list_marker(trimmed).is_none()
                && underline_char(trimmed).is_none()
            {
                if let Some(under) = lines.get(index + 1).map(|line| line.trim()) {
                    if let Some(character) = underline_char(under) {
                        if under.chars().count() < trimmed.chars().count() {
                            self.error(
                                index + 1,
                                format!(
                                    "the heading underline is shorter than its title `{trimmed}`"
                                ),
                            );
                        }
                        self.push_heading(
                            &mut flat,
                            trimmed,
                            (character, false),
                            pending_id.take(),
                        );
                        index += 2;
                        continue;
                    }
                }
            }
            // An anchor: `.. _name:`.
            if let Some(name) = anchor_name(trimmed) {
                pending_id = Some(name);
                index += 1;
                continue;
            }
            // A footnote definition: `.. [label] text`.
            if trimmed.starts_with(".. [") {
                index = skip_footnote_definition(lines, index);
                continue;
            }
            // A directive: `.. name:: argument`.
            if let Some((name, argument)) = parse_directive(trimmed) {
                let (options, body, next) = collect_directive(lines, index + 1);
                self.handle_directive(
                    &name,
                    &argument,
                    &options,
                    &body,
                    lines,
                    index,
                    &mut flat,
                    &mut pending_id,
                );
                index = next;
                continue;
            }
            // A comment: `.. text`.
            if trimmed.starts_with("..") {
                index += 1;
                while index < lines.len()
                    && (lines[index].trim().is_empty() || is_indented(lines[index]))
                {
                    index += 1;
                }
                continue;
            }
            // A transition: a punctuation run of four or more characters.
            if let Some(character) = underline_char(trimmed) {
                if trimmed.chars().filter(|c| *c == character).count() >= 4 {
                    self.doc.losses.push(Loss {
                        path: "document".to_string(),
                        reason: "the transition has no graph equivalent".to_string(),
                    });
                    index += 1;
                    continue;
                }
            }
            // A field list: `:key: value`. Before any content it is the
            // document metadata.
            if let Some((key, value)) = field_line(trimmed) {
                let mut fields = vec![(key, value)];
                index += 1;
                while index < lines.len() {
                    let next = lines[index].trim();
                    if let Some((key, value)) = field_line(next) {
                        fields.push((key, value));
                        index += 1;
                    } else {
                        break;
                    }
                }
                if flat.is_empty() {
                    for (key, value) in fields {
                        let converted = self.inline(&value);
                        self.doc
                            .meta
                            .push((key, inline::quote_sel_string(&plain_text(&converted))));
                    }
                } else {
                    for (key, value) in fields {
                        let converted = self.inline(&value);
                        self.doc.losses.push(Loss {
                            path: "document".to_string(),
                            reason: format!(
                                "the field `{key}` in the body has no graph equivalent"
                            ),
                        });
                        flat.push(Flat::Block(Block::Paragraph {
                            text: format!("{key}: {converted}"),
                        }));
                    }
                }
                continue;
            }
            // A line block: `| text`.
            if trimmed.starts_with("| ") {
                let mut block = Vec::new();
                while index < lines.len() {
                    let current = lines[index].trim();
                    if let Some(rest) = current.strip_prefix("| ") {
                        block.push(self.inline(rest.trim()));
                        index += 1;
                    } else {
                        break;
                    }
                }
                flat.push(Flat::Block(Block::Paragraph {
                    text: block.join("\n"),
                }));
                continue;
            }
            // A bullet list.
            if let Some((false, _)) = list_marker(trimmed) {
                let (items, next) = self.parse_list(lines, index, false);
                flat.push(Flat::Block(Block::List {
                    ordered: false,
                    items,
                }));
                index = next;
                continue;
            }
            // An enumerated list.
            if let Some((true, _)) = list_marker(trimmed) {
                let (items, next) = self.parse_list(lines, index, true);
                flat.push(Flat::Block(Block::List {
                    ordered: true,
                    items,
                }));
                index = next;
                continue;
            }
            // A paragraph, with a trailing `::` opening a literal block.
            let mut paragraph: Vec<String> = vec![trimmed.to_string()];
            index += 1;
            while index < lines.len() {
                let next = lines[index];
                let next_trimmed = next.trim();
                if next_trimmed.is_empty() || starts_block(lines, index) {
                    break;
                }
                paragraph.push(next_trimmed.to_string());
                index += 1;
            }
            let raw = paragraph.join("\n");
            let mut literal_block = false;
            let trimmed_raw = raw.trim_end();
            let raw = if let Some(stripped) = trimmed_raw.strip_suffix(" ::") {
                literal_block = true;
                stripped.trim_end().to_string()
            } else if let Some(stripped) = trimmed_raw.strip_suffix("::") {
                literal_block = true;
                let mut stripped = stripped.to_string();
                if !stripped.ends_with(':') {
                    // `text::` keeps one colon; `text:::` keeps two.
                    stripped.push(':');
                }
                stripped
            } else {
                trimmed_raw.to_string()
            };
            if !raw.trim().is_empty() {
                let text = self.inline(&raw);
                flat.push(Flat::Block(Block::Paragraph { text }));
            }
            if literal_block {
                // Skip the blank line after `::`.
                let mut body_start = index;
                while body_start < lines.len() && lines[body_start].trim().is_empty() {
                    body_start += 1;
                }
                if body_start < lines.len() && is_indented(lines[body_start]) {
                    let mut end = body_start;
                    while end < lines.len()
                        && (lines[end].trim().is_empty() || is_indented(lines[end]))
                    {
                        end += 1;
                    }
                    let text = dedent(&lines[body_start..end]);
                    let id = pending_id.take();
                    flat.push(Flat::Block(Block::Code {
                        id,
                        title: None,
                        language: None,
                        text,
                    }));
                    index = end;
                }
            }
            let _ = pending_id.take();
        }
        flat
    }

    fn parse_list(&mut self, lines: &[&str], start: usize, ordered: bool) -> (Vec<String>, usize) {
        let mut items = Vec::new();
        let mut index = start;
        while index < lines.len() {
            let current = lines[index].trim();
            if current.is_empty() {
                break;
            }
            if let Some((item_ordered, text)) = list_marker(current) {
                if item_ordered != ordered {
                    break;
                }
                items.push(self.inline(text));
                index += 1;
                continue;
            }
            if is_indented(lines[index]) {
                if let Some(last) = items.last_mut() {
                    last.push(' ');
                    last.push_str(&self.inline(current));
                    index += 1;
                    continue;
                }
            }
            break;
        }
        (items, index)
    }

    fn push_heading(
        &mut self,
        flat: &mut Vec<Flat>,
        title: &str,
        style: (char, bool),
        id: Option<String>,
    ) {
        let title = title.trim().to_string();
        let overline = style.1;
        // The first underlined-only heading of a document is its title;
        // an overline-and-underlined heading is always a section.
        if !overline && !self.any_heading && self.doc.title.is_none() {
            self.any_heading = true;
            let converted = self.inline(&title);
            self.doc.title = Some(converted);
            return;
        }
        self.any_heading = true;
        let position = match self.styles.iter().position(|seen| *seen == style) {
            Some(position) => position,
            None => {
                self.styles.push(style);
                self.styles.len() - 1
            }
        };
        let depth = (2 + position).min(6);
        if 2 + position > 6 {
            self.doc.losses.push(Loss {
                path: "document".to_string(),
                reason: format!(
                    "the heading `{title}` has depth beyond six; the excess depth is lost"
                ),
            });
        }
        let converted = self.inline(&title);
        let (type_value, region) = Block::heading_type(&title, depth);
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

    #[allow(clippy::too_many_arguments)]
    fn handle_directive(
        &mut self,
        name: &str,
        argument: &str,
        options: &BTreeMap<String, String>,
        body: &[String],
        lines: &[&str],
        line: usize,
        flat: &mut Vec<Flat>,
        pending_id: &mut Option<String>,
    ) {
        let name = name.to_ascii_lowercase();
        let id = options.get("name").cloned().or_else(|| pending_id.take());
        let caption = options
            .get("caption")
            .or_else(|| options.get("title"))
            .map(|title| self.inline(title));
        let body_joined = body.join("\n");
        let body_lines: Vec<&str> = body.iter().map(String::as_str).collect();
        let admonition_kinds = [
            ("note", "note"),
            ("warning", "warning"),
            ("tip", "tip"),
            ("important", "important"),
            ("caution", "caution"),
            ("danger", "caution"),
            ("attention", "caution"),
            ("error", "caution"),
            ("hint", "tip"),
            ("seealso", "note"),
            ("example", "example"),
        ];
        if let Some((directive, kind)) = admonition_kinds
            .iter()
            .find(|(directive, _)| *directive == name)
        {
            if !matches!(
                *directive,
                "note" | "warning" | "tip" | "important" | "caution" | "example"
            ) {
                self.doc.losses.push(Loss {
                    path: "document".to_string(),
                    reason: format!(
                        "the directive `{name}` is read as the admonition kind `{kind}`"
                    ),
                });
            }
            let blocks = if body.is_empty() {
                Vec::new()
            } else {
                self.block_tree(&body_lines)
            };
            flat.push(Flat::Block(Block::Admonition {
                kind: (*kind).to_string(),
                id,
                title: caption,
                blocks,
            }));
            return;
        }
        match name.as_str() {
            "admonition" => {
                let title = if argument.trim().is_empty() {
                    caption
                } else {
                    Some(self.inline(argument.trim()))
                };
                let blocks = if body.is_empty() {
                    Vec::new()
                } else {
                    self.block_tree(&body_lines)
                };
                flat.push(Flat::Block(Block::Admonition {
                    kind: "note".to_string(),
                    id,
                    title,
                    blocks,
                }));
            }
            "code-block" | "code" | "sourcecode" => {
                let language = options.get("language").cloned().or_else(|| {
                    argument
                        .split_whitespace()
                        .next()
                        .filter(|token| !token.is_empty())
                        .map(str::to_string)
                });
                let text = body_joined;
                if text.trim().is_empty() && body.is_empty() {
                    self.error(line, "the code directive has no content".to_string());
                }
                flat.push(Flat::Block(Block::Code {
                    id,
                    title: caption,
                    language,
                    text,
                }));
            }
            "image" => {
                let path = argument.trim().to_string();
                if path.is_empty() {
                    self.error(line, "the image directive names no path".to_string());
                    return;
                }
                let alt = options
                    .get("alt")
                    .map(|alt| self.inline(alt))
                    .unwrap_or_default();
                flat.push(Flat::Block(Block::Figure {
                    id,
                    title: caption,
                    path,
                    alt,
                }));
            }
            "figure" => {
                let path = argument.trim().to_string();
                if path.is_empty() {
                    self.error(line, "the figure directive names no path".to_string());
                    return;
                }
                let mut title = caption;
                let mut blocks = Vec::new();
                if !body.is_empty() {
                    let paragraphs: Vec<&[&str]> = body_lines
                        .split(|line| line.trim().is_empty())
                        .filter(|paragraph| !paragraph.iter().all(|line| line.trim().is_empty()))
                        .collect();
                    if let Some(first) = paragraphs.first() {
                        let text = first.join(" ").trim().to_string();
                        if title.is_none() && !text.is_empty() {
                            title = Some(self.inline(&text));
                        }
                    }
                    if paragraphs.len() > 1 {
                        self.doc.losses.push(Loss {
                            path: "document".to_string(),
                            reason:
                                "the figure legend has no graph equivalent underneath the caption"
                                    .to_string(),
                        });
                        let legend: Vec<String> = paragraphs[1..]
                            .iter()
                            .map(|lines| lines.join("\n"))
                            .collect();
                        let legend_refs: Vec<&str> = legend.iter().map(String::as_str).collect();
                        blocks = self.block_tree(&legend_refs);
                    }
                }
                let alt = options
                    .get("alt")
                    .map(|alt| self.inline(alt))
                    .unwrap_or_default();
                if blocks.is_empty() {
                    flat.push(Flat::Block(Block::Figure {
                        id,
                        title,
                        path,
                        alt,
                    }));
                } else {
                    flat.push(Flat::Block(Block::Typed {
                        type_value: "figure".to_string(),
                        id,
                        title,
                        slots: vec![
                            ("path".to_string(), inline::quote_sel_string(&path)),
                            ("alt".to_string(), inline::quote_sel_string(&alt)),
                        ],
                        blocks,
                    }));
                }
            }
            "epigraph" | "highlights" | "pull-quote" | "blockquote" => {
                let mut attribution = None;
                let mut body_end = body.len();
                while body_end > 0 {
                    let last = body[body_end - 1].trim();
                    if last.is_empty() {
                        body_end -= 1;
                        continue;
                    }
                    if let Some(author) = last
                        .strip_prefix("-- ")
                        .or_else(|| last.strip_prefix("--- "))
                        .or_else(|| last.strip_prefix('—'))
                    {
                        attribution = Some(self.inline(author.trim()));
                        body_end -= 1;
                        continue;
                    }
                    break;
                }
                let inner_lines: Vec<&str> = body[..body_end].iter().map(String::as_str).collect();
                let blocks = if inner_lines.is_empty() {
                    Vec::new()
                } else {
                    self.block_tree(&inner_lines)
                };
                flat.push(Flat::Block(Block::Quote {
                    id,
                    author: attribution,
                    source: None,
                    locality: None,
                    blocks,
                }));
            }
            "list-table" => {
                let header_rows = options
                    .get("header-rows")
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .filter(|rows| *rows > 0);
                let title = if argument.trim().is_empty() {
                    caption
                } else {
                    Some(self.inline(argument.trim()))
                };
                let rows = parse_list_table(&body_lines, self);
                flat.push(Flat::Block(Block::Table {
                    id,
                    title,
                    header_rows,
                    rows,
                }));
            }
            "raw" => {
                let target = argument.trim().to_string();
                if target.is_empty() {
                    self.error(line, "the raw directive names no target".to_string());
                    return;
                }
                flat.push(Flat::Block(Block::Raw {
                    target,
                    text: body_joined,
                }));
            }
            "include" => {
                let path = argument.trim().trim_matches('"').to_string();
                if path.is_empty() {
                    self.error(line, "the include directive names no file".to_string());
                    return;
                }
                flat.push(Flat::Block(Block::Include { path }));
            }
            "contents" | "sectnum" | "header" | "footer" => {
                self.doc.losses.push(Loss {
                    path: "document".to_string(),
                    reason: format!("the directive `{name}` has no graph equivalent"),
                });
            }
            _ => {
                self.doc.losses.push(Loss {
                    path: "document".to_string(),
                    reason: format!(
                        "the directive `{name}` has no model construct; it is kept as a raw block"
                    ),
                });
                let mut text = String::new();
                if !argument.trim().is_empty() {
                    text.push_str(argument.trim());
                    text.push('\n');
                }
                text.push_str(&body_joined);
                flat.push(Flat::Block(Block::Raw {
                    target: format!("rst:{name}"),
                    text,
                }));
            }
        }
        let _ = lines;
    }

    fn block_tree(&mut self, lines: &[&str]) -> Vec<Block> {
        let flat = self.parse_blocks(lines);
        nest_flat(flat)
    }

    fn inline(&mut self, text: &str) -> String {
        rst_inline_to_sel(text, self.definitions, &mut self.doc.losses)
    }
}

fn plain_text(converted: &str) -> String {
    inline::unescape_sel(converted)
}

fn is_indented(line: &str) -> bool {
    line.starts_with(' ') || line.starts_with('\t')
}

fn indent_width(line: &str) -> usize {
    line.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

/// Dedent a block of indented lines by their common indentation.
fn dedent(lines: &[&str]) -> String {
    let minimum = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| indent_width(line))
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else {
                let skip: usize = line
                    .chars()
                    .take(minimum)
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .count();
                line.chars().skip(skip).collect()
            }
        })
        .collect::<Vec<String>>()
        .join("\n")
        .trim_end_matches('\n')
        .to_string()
}

/// A line that is a run of one punctuation character: a heading underline, an
/// overline or a transition.
fn underline_char(trimmed: &str) -> Option<char> {
    let trimmed = trimmed.trim();
    if trimmed.chars().count() < 3 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if !first.is_ascii_punctuation() {
        return None;
    }
    if trimmed.chars().all(|c| c == first) {
        Some(first)
    } else {
        None
    }
}

fn anchor_name(trimmed: &str) -> Option<String> {
    let rest = trimmed.strip_prefix(".. _")?;
    if rest.contains("::") {
        return None;
    }
    let name = rest.strip_suffix(':')?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn field_line(trimmed: &str) -> Option<(String, String)> {
    let rest = trimmed.strip_prefix(':')?;
    let (key, value) = rest.split_once(": ")?;
    let key = key.trim();
    if key.is_empty() || key.chars().any(|c| c.is_whitespace() || c == ':') {
        return None;
    }
    Some((key.to_string(), value.trim().to_string()))
}

fn parse_directive(trimmed: &str) -> Option<(String, String)> {
    let rest = trimmed.strip_prefix(".. ")?;
    let (name, argument) = rest.split_once("::")?;
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_whitespace) {
        return None;
    }
    Some((name.to_string(), argument.trim().to_string()))
}

/// Collect the options and the indented body of a directive, returning the
/// index of the first line after it.
fn collect_directive(
    lines: &[&str],
    start: usize,
) -> (BTreeMap<String, String>, Vec<String>, usize) {
    let mut options = BTreeMap::new();
    let mut body: Vec<String> = Vec::new();
    let mut index = start;
    // Find the indented body (a blank line may separate the directive from its
    // body).
    while index < lines.len() && lines[index].trim().is_empty() {
        index += 1;
    }
    let base_indent = lines.get(index).map(|line| indent_width(line)).unwrap_or(0);
    if index >= lines.len() || base_indent == 0 {
        return (options, body, index);
    }
    let mut block_lines: Vec<&str> = Vec::new();
    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() {
            block_lines.push("");
            index += 1;
            continue;
        }
        if !is_indented(line) {
            break;
        }
        block_lines.push(line);
        index += 1;
    }
    // Parse leading option lines (`:key: value`).
    let mut body_start = 0usize;
    while body_start < block_lines.len() {
        let line = block_lines[body_start];
        if line.trim().is_empty() {
            if options.is_empty() {
                body_start += 1;
                continue;
            }
            break;
        }
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(':') {
            if let Some((key, value)) = rest.split_once(':') {
                let key = key.trim();
                if !key.is_empty() && !key.contains(char::is_whitespace) {
                    options.insert(key.to_ascii_lowercase(), value.trim().to_string());
                    body_start += 1;
                    continue;
                }
            }
        }
        break;
    }
    while body_start < block_lines.len() && block_lines[body_start].trim().is_empty() {
        body_start += 1;
    }
    if body_start < block_lines.len() {
        let body_slice = &block_lines[body_start..];
        let text = dedent(body_slice);
        body = text.split('\n').map(str::to_string).collect();
        while body.last().is_some_and(|line| line.trim().is_empty()) {
            body.pop();
        }
    }
    (options, body, index)
}

fn parse_list_table(lines: &[&str], parser: &mut Parser<'_>) -> Vec<String> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "* -" || trimmed.starts_with("* - ") {
            let rest = trimmed.strip_prefix("* - ").map(str::trim).unwrap_or("");
            rows.push(vec![rest.to_string()]);
            continue;
        }
        if trimmed == "-" || trimmed.starts_with("- ") {
            let rest = trimmed.strip_prefix("- ").map(str::trim).unwrap_or("");
            if let Some(row) = rows.last_mut() {
                row.push(rest.to_string());
            }
            continue;
        }
        if let Some(row) = rows.last_mut() {
            if let Some(last) = row.last_mut() {
                if !last.is_empty() {
                    last.push(' ');
                }
                last.push_str(trimmed);
            }
        }
    }
    rows.into_iter()
        .map(|row| {
            let cells: Vec<String> = row.iter().map(|cell| parser.inline(cell)).collect();
            format!("{} |", cells.join(" | "))
        })
        .collect()
}

/// Collect the footnote definitions `.. [label] text` of a document, with
/// their text converted to the native inline syntax.
fn collect_footnote_definitions(lines: &[&str], doc: &mut SurfaceDoc) -> BTreeMap<String, String> {
    let mut definitions = BTreeMap::new();
    let mut index = 0usize;
    while index < lines.len() {
        let trimmed = lines[index].trim();
        if let Some(rest) = trimmed.strip_prefix(".. [") {
            if let Some((label, text)) = rest.split_once(']') {
                let label = label.trim().to_string();
                let mut body = vec![text.trim().to_string()];
                index += 1;
                while index < lines.len()
                    && !lines[index].trim().is_empty()
                    && is_indented(lines[index])
                {
                    body.push(lines[index].trim().to_string());
                    index += 1;
                }
                let converted = rst_inline_to_sel(&body.join("\n"), &definitions, &mut doc.losses);
                definitions.insert(label, converted);
                continue;
            }
        }
        index += 1;
    }
    definitions
}

fn skip_footnote_definition(lines: &[&str], start: usize) -> usize {
    let mut index = start + 1;
    while index < lines.len() && !lines[index].trim().is_empty() && is_indented(lines[index]) {
        index += 1;
    }
    index
}

fn list_marker(trimmed: &str) -> Option<(bool, &str)> {
    for marker in ["* ", "- ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some((false, rest.trim()));
        }
    }
    for marker in ["#. ", "#) "] {
        if let Some(rest) = trimmed.strip_prefix(marker) {
            return Some((true, rest.trim()));
        }
    }
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() {
        let rest = &trimmed[digits.len()..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((true, rest.trim()));
        }
    }
    if let Some(rest) = trimmed.strip_prefix('(') {
        let inside: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if !inside.is_empty() {
            if let Some(after) = rest[inside.len()..].strip_prefix(") ") {
                return Some((true, after.trim()));
            }
        }
    }
    None
}

fn starts_block(lines: &[&str], index: usize) -> bool {
    let line = lines[index];
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with(".. ")
        || trimmed.starts_with("..")
        || trimmed.starts_with("| ")
        || list_marker(trimmed).is_some()
        || underline_char(trimmed).is_some()
    {
        return true;
    }
    if let Some(next) = lines.get(index + 1) {
        if underline_char(next.trim()).is_some() && !trimmed.starts_with(".. ") {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone)]
enum Flat {
    Depth(usize),
    Block(Block),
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

// --- inline ----------------------------------------------------------------

/// Convert a reStructuredText inline text run to the native Selagraph inline
/// syntax.
pub fn rst_inline_to_sel(
    text: &str,
    definitions: &BTreeMap<String, String>,
    losses: &mut Vec<Loss>,
) -> String {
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
        // An inline literal: ``code``.
        if rest.starts_with("``") {
            if let Some(end) = find_double_backtick(&chars, index + 2) {
                let content: String = chars[index + 2..end].iter().collect();
                if !content.is_empty() {
                    out.push('`');
                    out.push_str(&inline::escape_sel_inline(&content));
                    out.push('`');
                    index = end + 2;
                    continue;
                }
            }
        }
        // An interpreted text role with its role first: :role:`text`.
        if chars[index] == ':' {
            if let Some((role, content, end)) = parse_prefix_role(&chars, index) {
                out.push_str(&role_to_sel(&role, &content, definitions, losses));
                index = end;
                continue;
            }
        }
        // An interpreted text with its role after: `text`:role:, a link
        // `text <url>`_ or the default role `text`.
        if chars[index] == '`' {
            if let Some((content, end, role)) = parse_interpreted(&chars, index) {
                if let Some(role) = role {
                    out.push_str(&role_to_sel(&role, &content, definitions, losses));
                } else {
                    // A reference: `text <url>`_ or `text`_.
                    let trailing = chars.get(end).copied();
                    if matches!(trailing, Some('_')) {
                        let anonymous = chars.get(end + 1) == Some(&'_');
                        let after = end + if anonymous { 2 } else { 1 };
                        if let Some((label, target)) = split_link_target(&content) {
                            let construct = Construct {
                                type_value: "link".to_string(),
                                slots: vec![("target".to_string(), target)],
                                content: Some(rst_inline_to_sel(&label, definitions, losses)),
                            };
                            out.push_str(&inline::render_construct(&construct));
                            index = after;
                            continue;
                        }
                        losses.push(Loss {
                            path: "document".to_string(),
                            reason: format!(
                                "the named reference `{content}` has no graph equivalent"
                            ),
                        });
                        out.push_str(&rst_inline_to_sel(&content, definitions, losses));
                        index = after;
                        continue;
                    }
                    losses.push(Loss {
                        path: "document".to_string(),
                        reason: format!(
                            "the interpreted text role `default` on `{content}` has no graph equivalent"
                        ),
                    });
                    out.push_str(&rst_inline_to_sel(&content, definitions, losses));
                    index = end + 1;
                    continue;
                }
                index = end;
                continue;
            }
        }
        // Strong and emphasis.
        if rest.starts_with("**") {
            if let Some(end) = find_delimiter(&chars, index + 2, '*', 2) {
                let content: String = chars[index + 2..end].iter().collect();
                if !content.is_empty() {
                    let converted = rst_inline_to_sel(&content, definitions, losses);
                    out.push_str(&format!("**{converted}**"));
                    index = end + 2;
                    continue;
                }
            }
        }
        if chars[index] == '*' && chars.get(index + 1) != Some(&'*') {
            if let Some(end) = find_delimiter(&chars, index + 1, '*', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty()
                    && !content.starts_with(' ')
                    && !content.ends_with(' ')
                    && !content.contains('\n')
                {
                    let converted = rst_inline_to_sel(&content, definitions, losses);
                    out.push_str(&format!("_{converted}_"));
                    index = end + 1;
                    continue;
                }
            }
        }
        // A footnote reference: [label]_.
        if chars[index] == '[' {
            if let Some((label, end)) = parse_footnote_reference(&chars, index) {
                if let Some(content) = definitions.get(&label) {
                    let construct = Construct::with_content("footnote", content.clone());
                    out.push_str(&inline::render_construct(&construct));
                    index = end;
                    continue;
                } else if let Some(reuse) = label.strip_prefix('#') {
                    let construct = Construct {
                        type_value: "footnote".to_string(),
                        slots: vec![("reuse".to_string(), reuse.to_string())],
                        content: Some(String::new()),
                    };
                    out.push_str(&inline::render_construct(&construct));
                    index = end;
                    continue;
                } else {
                    losses.push(Loss {
                        path: "document".to_string(),
                        reason: format!(
                            "the footnote reference `[{label}]_` has no definition and no graph equivalent"
                        ),
                    });
                    out.push_str(&format!("[{label}]_"));
                    index = end;
                    continue;
                }
            }
        }
        // A substitution reference: |name|.
        if chars[index] == '|' {
            if let Some(end) = (index + 1..chars.len()).find(|i| chars[*i] == '|') {
                let name: String = chars[index + 1..end].iter().collect();
                if !name.is_empty()
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'))
                {
                    losses.push(Loss {
                        path: "document".to_string(),
                        reason: format!("the substitution `|{name}|` has no graph equivalent"),
                    });
                    out.push_str(&rst_inline_to_sel(&name, definitions, losses));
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

fn role_to_sel(
    role: &str,
    content: &str,
    definitions: &BTreeMap<String, String>,
    losses: &mut Vec<Loss>,
) -> String {
    let lower = role.to_ascii_lowercase();
    match lower.as_str() {
        "math" => {
            let construct = Construct {
                type_value: "math.formula".to_string(),
                slots: vec![("surface".to_string(), "asciimath".to_string())],
                content: Some(inline::escape_sel_inline(content.trim())),
            };
            inline::render_construct(&construct)
        }
        "sup" | "superscript" => format!("^{}^", inline::escape_sel_inline(content)),
        "sub" | "subscript" => format!("~{}~", inline::escape_sel_inline(content)),
        "code" | "literal" => format!("`{}`", inline::escape_sel_inline(content)),
        "emphasis" | "em" => format!("_{}_", rst_inline_to_sel(content, definitions, losses)),
        "strong" => format!("**{}**", rst_inline_to_sel(content, definitions, losses)),
        "ref" | "numref" | "doc" | "download" => {
            let (label, target) = match split_link_target(content) {
                Some((label, target)) => (label, target),
                None => (content.to_string(), content.to_string()),
            };
            let target = target
                .trim()
                .trim_start_matches('#')
                .trim_start_matches('~')
                .to_string();
            if lower == "doc" || lower == "download" {
                let construct = Construct {
                    type_value: "link".to_string(),
                    slots: vec![("target".to_string(), target)],
                    content: Some(rst_inline_to_sel(&label, definitions, losses)),
                };
                inline::render_construct(&construct)
            } else {
                let xref = Xref {
                    target,
                    slot: None,
                    locality: None,
                    style: None,
                };
                inline::render_xref(&xref)
            }
        }
        _ => {
            losses.push(Loss {
                path: "document".to_string(),
                reason: format!(
                    "the interpreted text role `{role}` on `{content}` has no graph equivalent"
                ),
            });
            rst_inline_to_sel(content, definitions, losses)
        }
    }
}

/// Parse `:role:`text`` starting at `start` (a colon).
fn parse_prefix_role(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let role_start = start + 1;
    let mut cursor = role_start;
    while cursor < chars.len()
        && (chars[cursor].is_ascii_alphanumeric() || matches!(chars[cursor], '-' | '_' | '+'))
    {
        cursor += 1;
    }
    if cursor == role_start {
        return None;
    }
    let role_end = cursor;
    // The role is spelled `:role:` followed by the quoted text.
    if chars.get(cursor) == Some(&':') {
        cursor += 1;
    }
    if chars.get(cursor) != Some(&'`') {
        return None;
    }
    let role: String = chars[role_start..role_end].iter().collect();
    let mut content = String::new();
    let mut index = cursor + 1;
    while index < chars.len() {
        if chars[index] == '\\' && index + 1 < chars.len() {
            content.push(chars[index]);
            content.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if chars[index] == '`' {
            return Some((role, content, index + 1));
        }
        if chars[index] == '\n' {
            return None;
        }
        content.push(chars[index]);
        index += 1;
    }
    None
}

/// Parse `` `text` ``, `` `text`:role: `` or `` `text <url>`__ `` starting at
/// a backtick. Returns the content, the index after the closing backtick (or
/// after the role suffix) and the suffix role where one is written.
fn parse_interpreted(chars: &[char], start: usize) -> Option<(String, usize, Option<String>)> {
    if chars.get(start + 1) == Some(&'`') {
        return None;
    }
    let mut content = String::new();
    let mut index = start + 1;
    while index < chars.len() {
        if chars[index] == '\\' && index + 1 < chars.len() {
            content.push(chars[index]);
            content.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if chars[index] == '`' {
            let after = index + 1;
            // A suffix role: `text`:role:
            if chars.get(after) == Some(&':') {
                let mut role_end = after + 1;
                while role_end < chars.len()
                    && (chars[role_end].is_ascii_alphanumeric()
                        || matches!(chars[role_end], '-' | '_' | '+'))
                {
                    role_end += 1;
                }
                if chars.get(role_end) == Some(&':') && role_end > after + 1 {
                    let role: String = chars[after + 1..role_end].iter().collect();
                    return Some((content, role_end + 1, Some(role)));
                }
            }
            return Some((content, index + 1, None));
        }
        if chars[index] == '\n' && chars.get(index + 1) == Some(&'\n') {
            return None;
        }
        content.push(chars[index]);
        index += 1;
    }
    None
}

fn split_link_target(content: &str) -> Option<(String, String)> {
    let trimmed = content.trim();
    let open = trimmed.rfind(" <")?;
    let target = trimmed[open + 2..].strip_suffix('>')?;
    if target.is_empty()
        || target.contains(' ') && !target.contains("://") && !target.starts_with("mailto:")
    {
        return None;
    }
    let label = trimmed[..open].trim().to_string();
    Some((label, target.to_string()))
}

fn parse_footnote_reference(chars: &[char], start: usize) -> Option<(String, usize)> {
    let close = (start + 1..chars.len()).find(|i| chars[*i] == ']')?;
    if chars.get(close + 1) != Some(&'_') {
        return None;
    }
    let label: String = chars[start + 1..close].iter().collect();
    if label.is_empty() {
        return None;
    }
    Some((label, close + 2))
}

fn find_double_backtick(chars: &[char], start: usize) -> Option<usize> {
    let mut index = start;
    while index + 1 < chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == '`' && chars[index + 1] == '`' {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn find_delimiter(chars: &[char], start: usize, needle: char, width: usize) -> Option<usize> {
    let mut index = start;
    while index + width <= chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if (0..width).all(|offset| chars.get(index + offset) == Some(&needle)) {
            if chars.get(index + width) == Some(&needle) {
                index += width;
                continue;
            }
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

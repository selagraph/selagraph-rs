//! The Selagraph parser.
//!
//! The grammar of the native syntax is written in PARG (stated in EBNF by
//! Selagraph R7, *Grammar reference*) and compiled by parsanol into the sealed
//! artifact the parser loads ([`crate::grammar`]). This module reads a
//! document through that artifact into the model graph of [`crate::core`],
//! recovering at the construct boundaries R7 names.
//!
//! A `use <module> from "<path>.lml"` declaration loads an LML model schema
//! through [`crate::lml`] relative to the document's base directory; the
//! vocabulary attaches to the returned [`Document`] and the document's typed
//! nodes are validated against it.

use std::path::Path;

use serde_json::Value as Json;

use crate::core::{Diagnostic, Document, Node, Value};

/// The options of a parse entry point.
///
/// The built-in modules the engine ships with ([`crate::modules`]) are
/// selected by name: a module named in `modules` is loaded for the document
/// beyond the modules its own `use` declarations name. `schemas` names the
/// schema files the document declares, relative to `base`; a data block that
/// names a schema the document does not declare is `SG-Schema-003`.
#[derive(Debug, Clone, Default)]
pub struct ParseOptions<'a> {
    /// The directory of the document: model imports, schemas and collection
    /// members resolve relative to it.
    pub base: Option<&'a Path>,
    /// The built-in modules loaded for the document.
    pub modules: &'a [String],
    /// The schema files the document declares, relative to `base`.
    pub schemas: &'a [String],
}

/// The result of reading a document: the model graph and the diagnostics the
/// reader recovered from (R7, *Error recovery*).
#[derive(Debug, Clone, PartialEq)]
pub struct ParseOutput {
    /// The model graph the reader built.
    pub document: Document,
    /// The diagnostics the reader reported, in document order.
    pub diagnostics: Vec<Diagnostic>,
}

/// Parse a Selagraph document into its model graph.
///
/// Every construct the reader could not read is a diagnostic with a stable
/// code; the text of the construct is preserved in the graph (R7, *Error
/// recovery*).
///
/// A `use <module> from "<path>.lml"` declaration cannot be resolved without
/// a base directory; use [`parse_with_base`] to give the directory of the
/// document.
pub fn parse(source: &str) -> Result<Document, Vec<Diagnostic>> {
    parse_with_base(source, None)
}

/// Parse a Selagraph document, resolving the paths of its model imports
/// relative to `base`, the directory of the document.
///
/// The vocabulary of the loaded LML model schemas attaches to the returned
/// [`Document`]; a path that cannot be resolved (`SG-Unresolved-003`,
/// `SG-IO-001`, `SG-IO-002`), a model file that does not load
/// (`SG-Lex-001`), and a typed node that violates the loaded vocabulary
/// (`SG-Unresolved-001`, `SG-Type-002`, `SG-Type-004`), and a media node
/// without alternative text (`SG-IO-005`) are diagnostics.
pub fn parse_with_base(source: &str, base: Option<&Path>) -> Result<Document, Vec<Diagnostic>> {
    let options = ParseOptions {
        base,
        ..ParseOptions::default()
    };
    parse_with_options(source, &options)
}

/// Parse a document with the modules and schemas the options select.
pub fn parse_with_options(
    source: &str,
    options: &ParseOptions<'_>,
) -> Result<Document, Vec<Diagnostic>> {
    let output = parse_recovering(source, options)?;
    if output.diagnostics.is_empty() {
        Ok(output.document)
    } else {
        Err(output.diagnostics)
    }
}

/// Parse a document and return both the model graph and the diagnostics.
///
/// Recovery continues at the construct boundaries R7 names: a heading whose
/// depth is outside two to six tildes is reported as `SG-Lex-008` and read as
/// a section, an unclosed brace block is reported as `SG-Lex-002` with its
/// text preserved in the graph, and validation, schema and collection
/// diagnostics are reported alongside the document they belong to.
pub fn parse_recovering(
    source: &str,
    options: &ParseOptions<'_>,
) -> Result<ParseOutput, Vec<Diagnostic>> {
    let rejected = edition_four_forms(source);
    if !rejected.is_empty() {
        return Err(rejected);
    }
    let artifact = crate::grammar::artifact().map_err(|message| {
        vec![diagnostic(format!(
            "the grammar artifact does not load: {message}"
        ))]
    })?;
    let mut diagnostics = Vec::new();
    let shape = match artifact.parse_shape("document", source) {
        Ok(shape) => shape,
        Err(error) => {
            let Some((line, unclosed)) = unclosed_braces(source) else {
                return Err(vec![syntax_diagnostic(&error)]);
            };
            diagnostics.push(Diagnostic {
                code: "SG-Lex-002".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: format!("line {line}: a brace block is opened and not closed"),
            });
            let mut recovered = source.to_string();
            if !recovered.ends_with('\n') {
                recovered.push('\n');
            }
            for _ in 0..unclosed {
                recovered.push_str("}\n");
            }
            match artifact.parse_shape("document", &recovered) {
                Ok(shape) => shape,
                Err(recovered_error) => {
                    if let Ok(shape) = artifact.parse_shape_recovering("document", &recovered) {
                        shape
                    } else {
                        return Err(vec![syntax_diagnostic(&recovered_error)]);
                    }
                }
            }
        }
    };
    let mut document = build_document(&shape, &mut diagnostics);
    let mut vocabulary = crate::lml::load_imports(&document.root, options.base, &mut diagnostics);
    let library = crate::modules::ModuleLibrary::builtin();
    let active = active_modules(&library, &document.root, options.modules);
    for module in active.modules() {
        if let Some(schema) = &module.schema {
            vocabulary
                .modules
                .entry(module.name.clone())
                .or_insert_with(|| schema.clone());
        }
    }
    document.vocabulary = vocabulary;
    document.vocabulary.resolve_inheritance();
    crate::lml::resolve_slot_components(&mut document);
    crate::data::read_data_blocks(&mut document, options, &mut diagnostics);
    let locale = document_locale(&document.root);
    resolve_titles(&mut document.root, &active, &document.vocabulary, &locale);
    crate::lml::validate(&document, &mut diagnostics);
    crate::collection::validate(&document, options.base, &mut diagnostics);
    crate::projections::validate_fonts(&document, &mut diagnostics);
    Ok(ParseOutput {
        document,
        diagnostics,
    })
}

/// The modules active for a document: the ones the options select and the
/// built-in modules the document's `use` declarations name without a path.
fn active_modules(
    library: &crate::modules::ModuleLibrary,
    root: &Node,
    selected: &[String],
) -> crate::modules::ModuleLibrary {
    let mut active = library.select(selected);
    let mut uses = Vec::new();
    collect_use_nodes(root, &mut uses);
    for node in uses {
        let Some(Value::Text(text)) = node.content.first() else {
            continue;
        };
        let Some(statement) = crate::lml::parse_use_statement(text) else {
            continue;
        };
        if library.has_module(&statement.module) {
            active.extend(&library.select(&[statement.module]));
        }
    }
    active
}

fn collect_use_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == "use" {
                out.push(child);
            }
            collect_use_nodes(child, out);
        }
    }
}

pub(crate) fn document_locale(root: &Node) -> String {
    if let Some(locale) = &root.locale {
        return locale.clone();
    }
    for value in root.content.iter().chain(root.slots.values()) {
        if let Value::Node(child) = value {
            if child.type_value == "meta" {
                if let Some(locale) = &child.locale {
                    return locale.clone();
                }
            }
        }
    }
    "en".to_string()
}

/// Resolve a `title-from` slot (or the region a class binds its title to) to
/// the title of the named region in the locale of the node (Core I, *Title
/// delegation to a region*); a literal title stays the override. The region
/// is looked up in the loaded model that declares it, then in the built-in
/// module library.
fn resolve_titles(
    node: &mut Node,
    library: &crate::modules::ModuleLibrary,
    vocabulary: &crate::lml::Vocabulary,
    document_locale: &str,
) {
    if !node.slots.contains_key("title") {
        let region = match node.slots.get("title-from") {
            Some(Value::Text(region)) => Some(region.trim().to_string()),
            _ => vocabulary.class_title_region(&node.type_value),
        };
        if let Some(region) = region {
            let locale = node
                .locale
                .clone()
                .unwrap_or_else(|| document_locale.to_string());
            if let Some(title) = vocabulary
                .region_title(&region, &locale)
                .or_else(|| library.region_title(&region, &locale))
            {
                node.slots.insert("title".to_string(), Value::Text(title));
            }
        }
    }
    for value in node.slots.values_mut() {
        resolve_titles_in_value(value, library, vocabulary, document_locale);
    }
    for value in node.content.iter_mut() {
        resolve_titles_in_value(value, library, vocabulary, document_locale);
    }
}

fn resolve_titles_in_value(
    value: &mut Value,
    library: &crate::modules::ModuleLibrary,
    vocabulary: &crate::lml::Vocabulary,
    document_locale: &str,
) {
    match value {
        Value::Node(child) => resolve_titles(child, library, vocabulary, document_locale),
        Value::List(items) => {
            for item in items {
                resolve_titles_in_value(item, library, vocabulary, document_locale);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                resolve_titles_in_value(item, library, vocabulary, document_locale);
            }
        }
        _ => {}
    }
}

fn diagnostic(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        code: "SG-Lex-001".to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message: message.into(),
    }
}

/// The line of the outermost unclosed brace block and the number of braces
/// left open outside code fences and strings (R3, SG-Lex-002).
fn unclosed_braces(source: &str) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut opened_at = 0usize;
    let mut in_fence = false;
    for (index, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut in_quotes = false;
        let mut chars = line.chars();
        while let Some(character) = chars.next() {
            match character {
                '\\' => {
                    chars.next();
                }
                '"' => in_quotes = !in_quotes,
                '{' if !in_quotes => {
                    if depth == 0 {
                        opened_at = index + 1;
                    }
                    depth += 1;
                }
                '}' if !in_quotes => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    (depth > 0).then_some((opened_at, depth))
}

fn syntax_diagnostic(error: &parsanol::parg::PargError) -> Diagnostic {
    match error {
        parsanol::parg::PargError::ParseWire {
            line,
            column,
            message,
            ..
        } => diagnostic(format!("line {line}, column {column}: {message}")),
        other => diagnostic(other.to_string()),
    }
}

/// Syntax v1 forms removed in edition 5, reported with SG-Lex-001 and the
/// edition-5 spelling (Core I; G1).
fn edition_four_forms(source: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim_start();
        if is_preamble_marker(trimmed) {
            found.push(diagnostic(format!(
                "line {number}: a backtick preamble marker was removed in edition 5 — \
                 the preamble is the declarations before the title"
            )));
        }
        if let Some(value) = trimmed.strip_prefix("mode:") {
            let value = value.trim();
            if value == "interpretive" || value == "markup" {
                found.push(diagnostic(format!(
                    "line {number}: the mode directive was removed in edition 5 — \
                     a document is one model graph"
                )));
            }
        }
    }
    for (line, column, span) in braced_spans(source) {
        let body = span.trim();
        if body.starts_with("type:") || is_annotation_entry(body) {
            continue;
        }
        if has_single_bar(body) {
            found.push(diagnostic(format!(
                "line {line}, column {column}: a brace span is neither an inline construct \
                 nor an interpolation — a pipeline is written with |>"
            )));
        }
        if contains_word(body, "when") {
            found.push(diagnostic(format!(
                "line {line}, column {column}: `when` was replaced by `if` in edition 5"
            )));
        }
    }
    found
}

/// A syntax-v1 preamble marker: a line holding a backtick, a name and nothing
/// else (`` `preamble ``). Code fences and inline code are not markers.
fn is_preamble_marker(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix('`') else {
        return false;
    };
    let name: String = rest
        .chars()
        .take_while(|character| {
            character.is_ascii_alphanumeric() || *character == '_' || *character == '-'
        })
        .collect();
    !name.is_empty() && rest[name.len()..].trim().is_empty()
}

/// A CHAM annotation entry: `{1|pron|學而|xué ér}` — a numeric target, then
/// bars (Extension 9). Its bars are separators of the annotation model, not
/// pipelines.
fn is_annotation_entry(body: &str) -> bool {
    let target: String = body
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    !target.is_empty() && body[target.len()..].starts_with('|')
}

/// The top-level brace spans of a source: the text between a `{` and its
/// matching `}` on one line. Nested braces are not reported separately.
fn braced_spans(source: &str) -> Vec<(usize, usize, String)> {
    let mut spans = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let mut depth = 0usize;
        let mut start = 0usize;
        for (offset, character) in line.char_indices() {
            match character {
                '{' => {
                    if depth == 0 {
                        start = offset;
                    }
                    depth += 1;
                }
                '}' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        spans.push((index + 1, start + 1, line[start + 1..offset].to_string()));
                    }
                }
                _ => {}
            }
        }
    }
    spans
}

/// A single bar that is not the pipeline `|>`.
fn has_single_bar(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'|' {
            if bytes.get(index + 1) == Some(&b'>') {
                index += 2;
                continue;
            }
            return true;
        }
        index += 1;
    }
    false
}

fn contains_word(text: &str, word: &str) -> bool {
    let predicate = |candidate: &str| {
        candidate
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|token| token == word)
    };
    predicate(text)
}

#[derive(Debug, Clone)]
enum Item {
    Blank,
    Comment,
    DocumentTitle {
        title: String,
    },
    Heading {
        indent: usize,
        depth: usize,
        title: Option<String>,
    },
    BadHeading {
        indent: usize,
        depth: usize,
        title: Option<String>,
    },
    Anchor {
        id: String,
    },
    CodeFence {
        language: Option<String>,
        lines: Vec<String>,
    },
    TableRow {
        text: String,
    },
    List {
        text: String,
    },
    Declaration {
        indent: usize,
        key: String,
        value: String,
    },
    Statement {
        keyword: String,
        text: String,
    },
    Paragraph {
        indent: usize,
        text: String,
    },
    BraceBlock {
        indent: usize,
        body: Vec<Item>,
    },
    MapBlock {
        indent: usize,
        key: String,
        body: Vec<Item>,
    },
    GroupBlock {
        indent: usize,
        head: String,
        body: Vec<Item>,
    },
    OneLineBlock {
        indent: usize,
        body: String,
    },
    OneLineMap {
        indent: usize,
        key: String,
        body: String,
    },
    OneLineGroup {
        indent: usize,
        head: String,
        body: String,
    },
}

impl Item {
    fn indent(&self) -> Option<usize> {
        match self {
            Item::Heading { indent, .. }
            | Item::BadHeading { indent, .. }
            | Item::Declaration { indent, .. }
            | Item::Paragraph { indent, .. }
            | Item::BraceBlock { indent, .. }
            | Item::MapBlock { indent, .. }
            | Item::GroupBlock { indent, .. }
            | Item::OneLineBlock { indent, .. }
            | Item::OneLineMap { indent, .. }
            | Item::OneLineGroup { indent, .. } => Some(*indent),
            Item::CodeFence { .. }
            | Item::TableRow { .. }
            | Item::List { .. }
            | Item::Statement { .. }
            | Item::Blank
            | Item::Comment
            | Item::DocumentTitle { .. }
            | Item::Anchor { .. } => None,
        }
    }
}

fn slice_text(value: &Json) -> Option<String> {
    match value {
        Json::String(text) => Some(text.clone()),
        Json::Object(map) => map.get("value").and_then(Json::as_str).map(str::to_string),
        Json::Array(items) if items.is_empty() => Some(String::new()),
        _ => None,
    }
}

fn field_text(fields: &Json, name: &str) -> Option<String> {
    fields.get(name).and_then(slice_text)
}

fn field_indent(fields: &Json) -> usize {
    field_text(fields, "indent")
        .map(|text| text.chars().count())
        .unwrap_or(0)
}

fn parse_items(json: Option<&Json>) -> Vec<Item> {
    json.and_then(Json::as_array)
        .map(|items| items.iter().filter_map(parse_item).collect())
        .unwrap_or_default()
}

fn parse_item(value: &Json) -> Option<Item> {
    let map = value.as_object()?;
    let (kind, fields) = map.iter().next()?;
    let item = match kind.as_str() {
        "blank" => Item::Blank,
        "comment" => Item::Comment,
        "document_title" => Item::DocumentTitle {
            title: field_text(fields, "title")?.trim().to_string(),
        },
        "heading" => Item::Heading {
            indent: field_indent(fields),
            depth: field_text(fields, "depth")?.chars().count(),
            title: field_text(fields, "title").map(|title| title.trim().to_string()),
        },
        "bare_heading" => Item::Heading {
            indent: field_indent(fields),
            depth: field_text(fields, "depth")?.chars().count(),
            title: None,
        },
        "bad_heading" => Item::BadHeading {
            indent: field_indent(fields),
            depth: field_text(fields, "depth")?.chars().count(),
            title: field_text(fields, "title").map(|title| title.trim().to_string()),
        },
        "anchor" => Item::Anchor {
            id: field_text(fields, "id")?.trim().to_string(),
        },
        "code_fence" => Item::CodeFence {
            language: field_text(fields, "language"),
            lines: fields
                .get("lines")
                .and_then(Json::as_array)
                .map(|lines| {
                    lines
                        .iter()
                        .filter_map(|line| line.get("text").and_then(slice_text))
                        .collect()
                })
                .unwrap_or_default(),
        },
        "table_row" => Item::TableRow {
            text: field_text(fields, "text")
                .unwrap_or_default()
                .trim()
                .to_string(),
        },
        "list_item" => Item::List {
            text: field_text(fields, "text")
                .unwrap_or_default()
                .trim()
                .to_string(),
        },
        "declaration" => Item::Declaration {
            indent: field_indent(fields),
            key: field_text(fields, "key")?.trim().to_string(),
            value: field_text(fields, "value").unwrap_or_default(),
        },
        "statement_line" => Item::Statement {
            keyword: field_text(fields, "keyword")
                .unwrap_or_default()
                .trim()
                .to_string(),
            text: field_text(fields, "text")
                .unwrap_or_default()
                .trim()
                .to_string(),
        },
        "paragraph" => Item::Paragraph {
            indent: field_indent(fields),
            text: field_text(fields, "text").unwrap_or_default(),
        },
        "brace_block" => Item::BraceBlock {
            indent: field_indent(fields),
            body: parse_items(fields.get("body")),
        },
        "map_block" => Item::MapBlock {
            indent: field_indent(fields),
            key: field_text(fields, "key")?.trim().to_string(),
            body: parse_items(fields.get("body")),
        },
        "group_block" => Item::GroupBlock {
            indent: field_indent(fields),
            head: field_text(fields, "head")?.trim().to_string(),
            body: parse_items(fields.get("body")),
        },
        "one_line_block" => Item::OneLineBlock {
            indent: field_indent(fields),
            body: field_text(fields, "body")?.trim().to_string(),
        },
        "one_line_map" => Item::OneLineMap {
            indent: field_indent(fields),
            key: field_text(fields, "key")?.trim().to_string(),
            body: field_text(fields, "body")?.trim().to_string(),
        },
        "one_line_group" => Item::OneLineGroup {
            indent: field_indent(fields),
            head: field_text(fields, "head")?.trim().to_string(),
            body: field_text(fields, "body")?.trim().to_string(),
        },
        _ => return None,
    };
    Some(item)
}

fn build_document(shape: &Json, diagnostics: &mut Vec<Diagnostic>) -> Document {
    let items = parse_items(shape.get("body"));
    let mut root = Node::new("document");
    let style = document_style(&items);
    fill(&mut root, &items, style, diagnostics);
    Document {
        root,
        vocabulary: crate::lml::Vocabulary::default(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nesting {
    Delimiters,
    Indentation,
}

fn document_style(items: &[Item]) -> Nesting {
    let mut style = Nesting::Delimiters;
    for item in items {
        match item {
            Item::Declaration { key, value, .. } if key == "nesting" => {
                if value.trim() == "indentation" {
                    style = Nesting::Indentation;
                }
            }
            Item::GroupBlock { head, body, .. } if head == "document" => {
                for nested in body {
                    if let Item::Declaration { key, value, .. } = nested {
                        if key == "nesting" && value.trim() == "indentation" {
                            style = Nesting::Indentation;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    style
}

fn fill(node: &mut Node, items: &[Item], style: Nesting, diagnostics: &mut Vec<Diagnostic>) {
    let mut index = 0usize;
    let mut paragraph_open = false;
    let mut pending_anchor: Option<String> = None;
    while index < items.len() {
        match &items[index] {
            Item::Blank => {
                paragraph_open = false;
                index += 1;
            }
            Item::Comment => {
                index += 1;
            }
            Item::Anchor { id } => {
                pending_anchor = Some(id.clone());
                index += 1;
            }
            Item::DocumentTitle { title } => {
                node.slots
                    .insert("title".to_string(), Value::Text(title.clone()));
                index += 1;
            }
            Item::Heading { .. } | Item::BadHeading { .. } => {
                if matches!(&items[index], Item::BadHeading { .. }) {
                    diagnostics.push(Diagnostic {
                        code: "SG-Lex-008".to_string(),
                        path: String::new(),
                        slot: None,
                        value: None,
                        message: "a heading has a depth outside two to six tildes".to_string(),
                    });
                }
                let end = section_end(items, index, style);
                let mut section = build_section(&items[index..end], style, diagnostics);
                if section.id.is_none() {
                    section.id = pending_anchor.take();
                }
                node.content.push(Value::Node(Box::new(section)));
                paragraph_open = false;
                index = end;
            }
            Item::Declaration { indent, key, value } => {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    if let Some((run, next)) = indented_run(items, index, *indent) {
                        let nested = build_opened(key, run, style, diagnostics);
                        attach_slot(node, key, nested);
                        index = next;
                        continue;
                    }
                }
                if trimmed == "|" {
                    let (text, next) = text_block(items, index, *indent);
                    node.slots.insert(key.clone(), Value::Text(text));
                    index = next;
                    continue;
                }
                let value = if trimmed.is_empty() {
                    Value::Boolean(true)
                } else {
                    parse_value(trimmed)
                };
                match key.as_str() {
                    "type" => node.type_value = trimmed.to_string(),
                    "id" => node.id = Some(declaration_name(trimmed)),
                    "locale" => node.locale = Some(declaration_name(trimmed)),
                    "nesting" => {}
                    _ => insert_slot(node, key, value),
                }
                paragraph_open = false;
                index += 1;
            }
            Item::OneLineMap { key, body, .. } => {
                let value = brace_value(body);
                node.slots.insert(key.clone(), value);
                paragraph_open = false;
                index += 1;
            }
            Item::MapBlock { key, body, .. } => {
                let value = map_from_items(body);
                node.slots.insert(key.clone(), value);
                paragraph_open = false;
                index += 1;
            }
            Item::BraceBlock { body, .. } => {
                let mut child = Node::new("block");
                fill(&mut child, body, style, diagnostics);
                node.content.push(Value::Node(Box::new(child)));
                paragraph_open = false;
                index += 1;
            }
            Item::OneLineBlock { body, .. } => {
                if node.slots.contains_key("format") {
                    // The content line of a data block: keep the raw data
                    // (`{ … }` included) for the data reader.
                    node.content.push(Value::Text(format!("{{{body}}}")));
                } else {
                    match interpolation_line(body) {
                        Some(text) => node.content.push(Value::Text(text)),
                        None => {
                            let child = build_one_line_block(body);
                            node.content.push(Value::Node(Box::new(child)));
                        }
                    }
                }
                paragraph_open = false;
                index += 1;
            }
            Item::GroupBlock { head, body, .. } => {
                if head == "document" && node.type_value == "document" {
                    // The document context group fills the document node: its
                    // declarations configure the document (an `output`
                    // directive, `toc`, …). `nesting` is read by
                    // `document_style` and ignored here.
                    fill(node, body, style, diagnostics);
                    paragraph_open = false;
                    index += 1;
                    continue;
                }
                let child = build_group(head, body, style, diagnostics);
                attach_group(node, head, child);
                paragraph_open = false;
                index += 1;
            }
            Item::OneLineGroup { head, body, .. } => {
                let child = build_one_line_group(head, body);
                attach_group(node, head, child);
                paragraph_open = false;
                index += 1;
            }
            Item::Paragraph { text, .. } => {
                if !paragraph_open {
                    if let Some(name) = rule_name(text.trim()) {
                        node.content
                            .push(Value::Node(Box::new(rule_invocation(&name))));
                        paragraph_open = false;
                        index += 1;
                        continue;
                    }
                }
                if paragraph_open {
                    if let Some(Value::Text(previous)) = node.content.last_mut() {
                        previous.push('\n');
                        previous.push_str(text);
                    }
                } else {
                    node.content.push(Value::Text(text.clone()));
                }
                paragraph_open = true;
                index += 1;
            }
            Item::List { text, .. } => {
                node.content.push(Value::Text(text.clone()));
                paragraph_open = false;
                index += 1;
            }
            Item::TableRow { text, .. } => {
                node.content.push(Value::Text(text.clone()));
                paragraph_open = false;
                index += 1;
            }
            Item::CodeFence { language, lines } => {
                let mut code = Node::new("code");
                if let Some(language) = language {
                    code.slots
                        .insert("surface".to_string(), Value::Text(language.clone()));
                }
                code.content.push(Value::Text(lines.join("\n")));
                node.content.push(Value::Node(Box::new(code)));
                paragraph_open = false;
                index += 1;
            }
            Item::Statement { keyword, text } => {
                node.content
                    .push(Value::Node(Box::new(statement_node(keyword, text))));
                paragraph_open = false;
                index += 1;
            }
        }
    }
}

fn section_end(items: &[Item], start: usize, style: Nesting) -> usize {
    let (depth, base_indent) = match &items[start] {
        Item::Heading { depth, indent, .. } | Item::BadHeading { depth, indent, .. } => {
            (*depth, *indent)
        }
        _ => return start + 1,
    };
    let mut index = start + 1;
    while index < items.len() {
        match &items[index] {
            Item::Blank | Item::Comment => index += 1,
            Item::Heading { depth: nested, .. } | Item::BadHeading { depth: nested, .. } => {
                if *nested <= depth {
                    break;
                }
                index += 1;
            }
            other => {
                if style == Nesting::Indentation {
                    if let Some(indent) = other.indent() {
                        if indent <= base_indent {
                            break;
                        }
                    }
                }
                index += 1;
            }
        }
    }
    index
}

fn build_section(slice: &[Item], style: Nesting, diagnostics: &mut Vec<Diagnostic>) -> Node {
    let (depth, title) = match &slice[0] {
        Item::Heading { depth, title, .. } | Item::BadHeading { depth, title, .. } => {
            (*depth, title.clone())
        }
        _ => (2, None),
    };
    let mut node = Node::new("section");
    if let Some(title) = title {
        if !title.is_empty() {
            node.slots.insert("title".to_string(), Value::Text(title));
        }
    }
    node.slots
        .insert("depth".to_string(), Value::Number(depth as f64));
    let mut index = 1;
    while index < slice.len() {
        if let Item::Declaration { key, value, .. } = &slice[index] {
            attach_declaration(&mut node, key, value.trim());
            index += 1;
        } else {
            break;
        }
    }
    fill(&mut node, &slice[index..], style, diagnostics);
    node
}

/// The text of a structural declaration (`id`, `locale`): a quoted string is
/// unquoted, a phrase stays as written.
fn declaration_name(raw: &str) -> String {
    match parse_value(raw) {
        Value::Text(text) => text,
        _ => raw.trim().to_string(),
    }
}

fn attach_declaration(node: &mut Node, key: &str, value: &str) {
    match key {
        "type" => node.type_value = value.to_string(),
        "id" => node.id = Some(declaration_name(value)),
        "locale" => node.locale = Some(declaration_name(value)),
        "nesting" => {}
        _ => {
            let parsed = parse_value(value);
            insert_slot(node, key, parsed);
        }
    }
}

fn insert_slot(node: &mut Node, key: &str, value: Value) {
    match key.split_once('.') {
        Some((head, rest)) => {
            let entry = node
                .slots
                .entry(head.to_string())
                .or_insert_with(|| Value::Map(Default::default()));
            match entry {
                Value::Map(map) => {
                    map.insert(rest.to_string(), value);
                }
                other => *other = value,
            }
        }
        None => {
            node.slots.insert(key.to_string(), value);
        }
    }
}

fn attach_slot(node: &mut Node, key: &str, value: Value) {
    let existing = node.slots.remove(key);
    node.slots.insert(
        key.to_string(),
        match existing {
            None => value,
            Some(Value::List(mut list)) => {
                list.push(value);
                Value::List(list)
            }
            Some(previous) => Value::List(vec![previous, value]),
        },
    );
}

fn attach_group(node: &mut Node, head: &str, child: Node) {
    let slot = head.split_whitespace().next().unwrap_or(head);
    if is_dotted_name(head) {
        attach_slot(node, head, Value::Node(Box::new(child)));
    } else {
        node.content.push(Value::Node(Box::new(child)));
        let _ = slot;
    }
}

fn is_dotted_name(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

/// A `key:` optionally followed by an indented run: collect the run and the
/// index after it.
fn indented_run(items: &[Item], index: usize, indent: usize) -> Option<(&[Item], usize)> {
    let mut end = index + 1;
    let mut has_body = false;
    while end < items.len() {
        match &items[end] {
            Item::Blank => end += 1,
            other => match other.indent() {
                Some(item_indent) if item_indent > indent => {
                    has_body = true;
                    end += 1;
                }
                _ => break,
            },
        }
    }
    if has_body {
        Some((&items[index + 1..end], end))
    } else {
        None
    }
}

fn build_opened(
    key: &str,
    run: &[Item],
    style: Nesting,
    diagnostics: &mut Vec<Diagnostic>,
) -> Value {
    let mut child = Node::new(key);
    fill(&mut child, run, style, diagnostics);
    Value::Node(Box::new(child))
}

fn text_block(items: &[Item], index: usize, indent: usize) -> (String, usize) {
    let mut lines: Vec<String> = Vec::new();
    let mut end = index + 1;
    while end < items.len() {
        match &items[end] {
            Item::Blank => {
                lines.push(String::new());
                end += 1;
            }
            Item::Paragraph {
                indent: line_indent,
                text,
            } if *line_indent > indent => {
                lines.push(text.clone());
                end += 1;
            }
            _ => break,
        }
    }
    while lines.last().map(|line| line.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    (lines.join("\n"), end)
}

fn parse_value(raw: &str) -> Value {
    let text = raw.trim();
    if text.is_empty() {
        return Value::Nil;
    }
    if let Some(rest) = text.strip_prefix('=') {
        return Value::Expression(rest.trim().to_string());
    }
    if text == "true" {
        return Value::Boolean(true);
    }
    if text == "false" {
        return Value::Boolean(false);
    }
    if text == "nil" {
        return Value::Nil;
    }
    if let Some(reference) = text.strip_prefix('#') {
        return Value::Reference(reference.to_string());
    }
    if let Some(inner) = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        return Value::List(
            split_top_level(inner)
                .into_iter()
                .map(|part| parse_value(&part))
                .collect(),
        );
    }
    if text.starts_with('{') && text.ends_with('}') {
        return brace_value(&text[1..text.len() - 1]);
    }
    if text.starts_with('"') && text.ends_with('"') && text.len() >= 2 {
        return Value::Text(unescape(&text[1..text.len() - 1]));
    }
    if let Ok(number) = text.parse::<f64>() {
        return Value::Number(number);
    }
    Value::Text(text.to_string())
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        if character == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
                continue;
            }
        }
        out.push(character);
    }
    out
}

fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut current = String::new();
    for character in text.chars() {
        match character {
            '"' => {
                in_quotes = !in_quotes;
                current.push(character);
            }
            '[' | '{' if !in_quotes => {
                depth += 1;
                current.push(character);
            }
            ']' | '}' if !in_quotes => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            ',' if !in_quotes && depth == 0 => {
                parts.push(current.clone());
                current.clear();
            }
            other => current.push(other),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
        .into_iter()
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// The value of a brace span: a map literal when it has entries (`k: v`), and
/// an expression value when it is a bare expression (`{ i.index }`).
fn brace_value(inner: &str) -> Value {
    if inner.trim().is_empty() {
        return Value::Map(std::collections::BTreeMap::new());
    }
    if split_top_level(inner).iter().any(|part| part.contains(':')) {
        return parse_map(inner);
    }
    Value::Expression(inner.trim().to_string())
}

fn parse_map(body: &str) -> Value {
    let mut entries = Vec::new();
    for part in split_top_level(body) {
        if let Some((key, value)) = part.split_once(':') {
            entries.push((key.trim().to_string(), parse_value(value)));
        }
    }
    value_from_entries(entries)
}

fn map_from_items(items: &[Item]) -> Value {
    let mut entries = Vec::new();
    for item in items {
        match item {
            Item::Declaration { key, value, .. } => {
                entries.push((key.clone(), parse_value(value)));
            }
            Item::OneLineMap { key, body, .. } => {
                entries.push((key.clone(), brace_value(body)));
            }
            Item::MapBlock { key, body, .. } => {
                entries.push((key.clone(), map_from_items(body)));
            }
            _ => {}
        }
    }
    value_from_entries(entries)
}

fn value_from_entries(entries: Vec<(String, Value)>) -> Value {
    let localized = !entries.is_empty()
        && entries
            .iter()
            .all(|(key, value)| matches!(value, Value::Text(_)) && looks_like_locale(key));
    if localized {
        let mut map = std::collections::BTreeMap::new();
        for (key, value) in entries {
            if let Value::Text(text) = value {
                map.insert(key, text);
            }
        }
        return Value::Localized(map);
    }
    let mut map = std::collections::BTreeMap::new();
    for (key, value) in entries {
        map.insert(key, value);
    }
    Value::Map(map)
}

fn looks_like_locale(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let language = parts.next().unwrap_or_default();
    let valid_language = language.len() >= 2
        && language.len() <= 3
        && language.chars().all(|c| c.is_ascii_alphabetic());
    valid_language
        && parts.all(|part| {
            !part.is_empty() && part.len() <= 8 && part.chars().all(|c| c.is_ascii_alphanumeric())
        })
}

/// A one-line brace span that declares nothing and carries no bar is an
/// interpolation (`{ expr }`, Core I): the line is content whose text is the
/// span, evaluated with the enclosing node in scope.
fn interpolation_line(body: &str) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() || trimmed.starts_with("type:") || is_annotation_entry(trimmed) {
        return None;
    }
    let (head, content) = split_inline_bar(trimmed);
    if content.is_some() || !declaration_pairs(head).is_empty() {
        return None;
    }
    Some(format!("{{{trimmed}}}"))
}

fn build_one_line_block(body: &str) -> Node {
    let (head, content) = split_inline_bar(body);
    let mut node = Node::new("block");
    for (key, value) in declaration_pairs(head) {
        attach_declaration(&mut node, &key, &value);
    }
    if let Some(content) = content {
        node.content.push(Value::Text(content.trim().to_string()));
    }
    node
}

fn build_one_line_group(head: &str, body: &str) -> Node {
    let mut node = Node::new(head.split_whitespace().next().unwrap_or("group"));
    for (key, value) in declaration_pairs(body) {
        attach_declaration(&mut node, &key, &value);
    }
    node
}

fn build_group(
    head: &str,
    items: &[Item],
    style: Nesting,
    diagnostics: &mut Vec<Diagnostic>,
) -> Node {
    let mut node = Node::new(head.split_whitespace().next().unwrap_or("group"));
    if !is_dotted_name(head) {
        node.slots
            .insert("head".to_string(), Value::Text(head.to_string()));
    }
    fill(&mut node, items, style, diagnostics);
    node
}

/// Split `key: value, key: value` declarations on top-level commas.
fn declaration_pairs(head: &str) -> Vec<(String, String)> {
    split_top_level(head)
        .into_iter()
        .filter_map(|part| {
            part.split_once(':')
                .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        })
        .collect()
}

fn split_inline_bar(body: &str) -> (&str, Option<&str>) {
    let bytes = body.as_bytes();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => in_quotes = !in_quotes,
            b'{' if !in_quotes => depth += 1,
            b'}' if !in_quotes => depth = depth.saturating_sub(1),
            b'|' if !in_quotes && depth == 0 => {
                if bytes.get(index + 1) == Some(&b'>') {
                    index += 2;
                    continue;
                }
                return (&body[..index], Some(&body[index + 1..]));
            }
            _ => {}
        }
        index += 1;
    }
    (body, None)
}

/// The name of a `rule <name>` head or invocation line (Core II, *Rules and
/// derivation*).
///
/// A line that is exactly `rule <name>` — a rule declaration head or a rule
/// invocation — names the rule; any other prose stays prose.
pub(crate) fn rule_name(head: &str) -> Option<String> {
    let rest = head.trim().strip_prefix("rule")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let name = rest.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return None;
    }
    Some(name.to_string())
}

/// A rule invocation node: `rule <name>` writes the derivation of the named
/// rule at this position. The `invoke` slot distinguishes it from the rule
/// declaration, whose head is the same text and whose content is the body.
fn rule_invocation(name: &str) -> Node {
    let mut node = Node::new("rule");
    node.slots
        .insert("head".to_string(), Value::Text(format!("rule {name}")));
    node.slots
        .insert("invoke".to_string(), Value::Boolean(true));
    node
}

/// A statement line (`use`, `include`, `data`, `let`, `assert`) as a node of
/// its own type: `let` carries its binding name and its expression, `assert`
/// its expression, the others their rest-of-line.
fn statement_node(keyword: &str, text: &str) -> Node {
    match keyword {
        "let" => {
            let mut node = Node::new("let");
            let (name, value) = let_binding(text);
            node.slots
                .insert("name".to_string(), Value::Text(name.to_string()));
            node.content.push(Value::Text(value.to_string()));
            node
        }
        other => {
            let mut node = Node::new(other);
            node.content.push(Value::Text(text.to_string()));
            node
        }
    }
}

/// Split `let name = expr` / `let name: expr` into the binding name and the
/// expression text.
fn let_binding(text: &str) -> (&str, &str) {
    let trimmed = text.trim();
    match trimmed.find(['=', ':']) {
        Some(index) => (trimmed[..index].trim(), trimmed[index + 1..].trim()),
        None => (trimmed, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section_from(source: &str) -> Node {
        let document = parse(source).expect("the document parses");
        match document.root.content.into_iter().next() {
            Some(Value::Node(node)) => *node,
            other => panic!("expected a node, got {other:?}"),
        }
    }

    #[test]
    fn a_heading_becomes_a_section_node() {
        let section = section_from(
            "~~ Scope\ntype: iso-standard.section.scope\nid: clause-1\n\nRice is a grain.\n",
        );
        assert_eq!(section.type_value, "iso-standard.section.scope");
        assert_eq!(section.id.as_deref(), Some("clause-1"));
        assert_eq!(
            section.slots.get("title"),
            Some(&Value::Text("Scope".to_string()))
        );
        assert_eq!(section.slots.get("depth"), Some(&Value::Number(2.0)));
        assert_eq!(
            section.content,
            vec![Value::Text("Rice is a grain.".to_string())]
        );
    }

    #[test]
    fn headings_nest_by_depth() {
        let document = parse("~~ Scope\n\n~~~ Clause\n\nBody.\n").unwrap();
        let scope = match &document.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        match &scope.content[0] {
            Value::Node(clause) => assert_eq!(clause.slots.get("depth"), Some(&Value::Number(3.0))),
            other => panic!("expected a nested node, got {other:?}"),
        }
    }

    #[test]
    fn a_brace_block_is_a_typed_node() {
        let document = parse(
            "{\ntype: rice.sample\nid: sample-1\nmass: 2.5 µg\ntags: [a, b]\norigin: { x: 1, y: 2 }\n\nRice.\n}\n",
        )
        .unwrap();
        let sample = match &document.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(sample.type_value, "rice.sample");
        assert_eq!(sample.id.as_deref(), Some("sample-1"));
        assert_eq!(
            sample.slots.get("mass"),
            Some(&Value::Text("2.5 µg".to_string()))
        );
        assert_eq!(
            sample.slots.get("tags"),
            Some(&Value::List(vec![
                Value::Text("a".to_string()),
                Value::Text("b".to_string())
            ]))
        );
        assert_eq!(
            sample.slots.get("origin"),
            Some(&Value::Map(std::collections::BTreeMap::from([
                ("x".to_string(), Value::Number(1.0)),
                ("y".to_string(), Value::Number(2.0)),
            ])))
        );
    }

    #[test]
    fn a_localized_value_is_a_map_of_locale_tags() {
        let document =
            parse("{\ntype: rice.entry\ntitle: {\n  en: \"Scope\"\n  fr: \"Domaine\"\n}\n}\n")
                .unwrap();
        let entry = match &document.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            entry.slots.get("title"),
            Some(&Value::Localized(std::collections::BTreeMap::from([
                ("en".to_string(), "Scope".to_string()),
                ("fr".to_string(), "Domaine".to_string()),
            ])))
        );
    }

    #[test]
    fn editions_four_forms_are_rejected() {
        for source in [
            "`preamble\nuse iso-standard\n",
            "mode: interpretive\n",
            "There are { sections | count } clauses.\n",
            "There are { match kind { \"a\" when true -> 1, else -> 2 } } clauses.\n",
        ] {
            let error = parse(source).unwrap_err();
            assert!(
                error
                    .iter()
                    .any(|diagnostic| diagnostic.code == "SG-Lex-001"),
                "source: {source:?}, diagnostics: {error:?}"
            );
        }
    }

    #[test]
    fn an_unclosed_brace_block_is_sg_lex_002() {
        let error = parse("{\ntype: note\n\nThe block never closes.\n").unwrap_err();
        assert_eq!(error.len(), 1);
        assert_eq!(error[0].code, "SG-Lex-002");
    }

    #[test]
    fn a_code_fence_is_not_a_preamble_marker() {
        let document = parse("```\nputs 1\n```\n").expect("the fence parses");
        assert_eq!(document.root.content.len(), 1);
    }
}

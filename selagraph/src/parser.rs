//! The Selagraph parser.
//!
//! The grammar of the native syntax is written in PARG (stated in EBNF by
//! Selagraph R7, *Grammar reference*) and compiled by parsanol into the sealed
//! artifact the parser loads ([`crate::grammar`]). This module reads a
//! document through that artifact into the model graph of [`crate::core`],
//! recovering at the construct boundaries R7 names.
//!
//! A `use <module> from "<path>"` declaration loads a model file — a plain
//! LutaML LML schema (`.lml`) or a Selagraph model file (`.selm`) — through
//! [`crate::lml`] relative to the document's base directory; the vocabulary
//! attaches to the returned [`Document`] and the document's typed nodes are
//! validated against it.

use std::path::Path;

use serde_json::Value as Json;

use crate::algebra::temporal;
use crate::core::{Diagnostic, Document, Node, Span, Value};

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
    let mut recovered_source: Option<String> = None;
    let shape = match artifact.parse_shape("document", source) {
        Ok(shape) => shape,
        Err(error) => {
            let (shape, recovered) = recover_unclosed(artifact, source, &error, &mut diagnostics)?;
            recovered_source = recovered;
            shape
        }
    };
    let source_for_spans = recovered_source.as_deref().unwrap_or(source);
    let mut document = build_document(&shape, source_for_spans, &mut diagnostics);
    let import_diagnostics_start = diagnostics.len();
    let vocabulary = crate::lml::load_imports(&document.root, options.base, &mut diagnostics);
    annotate_import_spans(&document.root, &mut diagnostics[import_diagnostics_start..]);
    document.vocabulary = vocabulary;
    // Resolve includes before the vocabulary-dependent passes: the included
    // root instance takes the include position and its imported models join
    // the document's vocabulary (Extension 2, *Include*).
    crate::surface::resolve_includes(&mut document, options, &mut diagnostics);
    let library = crate::modules::ModuleLibrary::builtin();
    let active = active_modules(&library, &document.root, options.modules);
    for module in active.modules() {
        if let Some(schema) = &module.schema {
            document
                .vocabulary
                .modules
                .entry(module.name.clone())
                .or_insert_with(|| schema.clone());
        }
    }
    // An annotation profile extends the base annotation model: the profile's
    // classes inherit the base classes even when the document does not name
    // `annotation` in a `use` of its own (Extension 8, *The extension
    // contract*: the profile reuses the classes of the base model).
    activate_annotation_base(&library, &mut document.vocabulary);
    document.vocabulary.resolve_inheritance();
    crate::lml::resolve_slot_components(&mut document);
    crate::data::read_data_blocks(&mut document, options, &mut diagnostics);
    let locale = document_locale(&document.root);
    resolve_titles(&mut document.root, &active, &document.vocabulary, &locale);
    crate::annotation::read(&mut document, &mut diagnostics);
    crate::lml::validate(&document, &mut diagnostics);
    crate::collection::validate(&document, options.base, &mut diagnostics);
    crate::projections::validate_fonts(&document, &mut diagnostics);
    crate::projections::validate_output_targets(&document, &mut diagnostics);
    crate::surface::validate_surfaces(&mut document, options.base, &mut diagnostics);
    crate::algebra::diagram::validate_diagrams(&document, &mut diagnostics);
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

/// The built-in modules a loaded model depends on: an annotation profile
/// class names its parent in the base annotation model (`annotation.entry`,
/// `annotation.registry`), and a CHAM profile is a profile of the same base
/// model. Activate the built-in base module so the profile classes inherit
/// its slots and the base type values resolve.
fn activate_annotation_base(
    library: &crate::modules::ModuleLibrary,
    vocabulary: &mut crate::lml::Vocabulary,
) {
    if vocabulary.has_module("annotation") || !library.has_module("annotation") {
        return;
    }
    let needs_base = vocabulary.modules.values().any(|module| {
        let cham_shape = module.class("annotation").is_some()
            && (module.class("piece").is_some()
                || module.class("book").is_some()
                || module.class("frontmatter").is_some()
                || module.class("annotation-section").is_some());
        let profile_class = module.profiles.iter().any(|profile| {
            profile.classes.iter().any(|class| {
                class.kind.is_some()
                    || class.nature.is_some()
                    || class.layer.is_some()
                    || !class.attributes.is_empty()
                    || class
                        .parent
                        .as_deref()
                        .is_some_and(|parent| parent.trim().starts_with("annotation"))
            })
        });
        let base_parent = module.classes.values().any(|class| {
            class
                .parent
                .as_deref()
                .is_some_and(|parent| parent.trim().starts_with("annotation."))
        });
        cham_shape || profile_class || base_parent
    });
    if needs_base {
        if let Some(builtin) = library.module("annotation") {
            if let Some(schema) = &builtin.schema {
                vocabulary
                    .modules
                    .insert("annotation".to_string(), schema.clone());
            }
        }
    }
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

/// The locale a document selects: the `locale` of its root node, else the
/// `locale` of its `meta` node, else `en` (Core I, *Locale and localized
/// values*).
pub fn document_locale(root: &Node) -> String {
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
    Diagnostic::new("SG-Lex-001", message)
}

/// A brace block the source opens and does not close: the one-based line,
/// character column and byte offset of the outermost `{` and the number of
/// braces left open.
struct UnclosedBrace {
    line: usize,
    column: usize,
    offset: usize,
    depth: usize,
}

/// The outermost unclosed brace block and the number of braces left open
/// outside code fences and strings (R3, SG-Lex-002).
fn unclosed_braces(source: &str) -> Option<UnclosedBrace> {
    let mut depth = 0usize;
    let mut opened: Option<(usize, usize, usize)> = None;
    let mut in_fence = false;
    let mut line_offset = 0usize;
    for (index, chunk) in source.split_inclusive('\n').enumerate() {
        let line = chunk.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            line_offset += chunk.len();
            continue;
        }
        if in_fence {
            line_offset += chunk.len();
            continue;
        }
        let mut in_quotes = false;
        let mut characters = line.char_indices();
        while let Some((byte_index, character)) = characters.next() {
            match character {
                '\\' => {
                    characters.next();
                }
                '"' => in_quotes = !in_quotes,
                '{' if !in_quotes => {
                    if depth == 0 {
                        let column = line[..byte_index].chars().count() + 1;
                        opened = Some((index + 1, column, line_offset + byte_index));
                    }
                    depth += 1;
                }
                '}' if !in_quotes => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        line_offset += chunk.len();
    }
    (depth > 0).then(|| {
        let (line, column, offset) = opened.unwrap_or((1, 1, 0));
        UnclosedBrace {
            line,
            column,
            offset,
            depth,
        }
    })
}

/// Recover a source whose grammar parse failed at a construct the reader
/// closes and re-reads: an unclosed triple-braced span (`SG-Lex-007`) or an
/// unclosed brace block (`SG-Lex-002`). Returns the recovered shape and the
/// recovered source the spans map to.
fn recover_unclosed(
    artifact: &parsanol::parg::PargArtifact,
    source: &str,
    error: &parsanol::parg::PargError,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(Json, Option<String>), Vec<Diagnostic>> {
    let triples = unclosed_triple_braces(source);
    if !triples.is_empty() {
        for triple in &triples {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Lex-007".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: format!(
                    "line {}: a triple-braced span is opened and not closed",
                    triple.line
                ),
                span: Some(Span::new(
                    triple.offset,
                    triple.offset + 3,
                    triple.line,
                    triple.column,
                )),
            });
        }
        let recovered = close_triple_braces(source, &triples);
        let reparsed = artifact
            .parse_shape("document", &recovered)
            .or_else(|_| artifact.parse_shape_recovering("document", &recovered));
        if let Ok(shape) = reparsed {
            return Ok((shape, Some(recovered)));
        }
        return recover_unclosed_braces(artifact, &recovered, error, diagnostics);
    }
    recover_unclosed_braces(artifact, source, error, diagnostics)
}

/// Close the open brace blocks of a source that failed its grammar parse
/// (`SG-Lex-002`) and re-read it.
fn recover_unclosed_braces(
    artifact: &parsanol::parg::PargArtifact,
    source: &str,
    error: &parsanol::parg::PargError,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<(Json, Option<String>), Vec<Diagnostic>> {
    let Some(unclosed) = unclosed_braces(source) else {
        return Err(vec![syntax_diagnostic(error, source)]);
    };
    diagnostics.push(Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Lex-002".to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message: format!(
            "line {}: a brace block is opened and not closed",
            unclosed.line
        ),
        span: Some(Span::new(
            unclosed.offset,
            unclosed.offset + 1,
            unclosed.line,
            unclosed.column,
        )),
    });
    let mut recovered = source.to_string();
    if !recovered.ends_with('\n') {
        recovered.push('\n');
    }
    for _ in 0..unclosed.depth {
        recovered.push_str("}\n");
    }
    let shape = match artifact.parse_shape("document", &recovered) {
        Ok(shape) => shape,
        Err(recovered_error) => {
            if let Ok(shape) = artifact.parse_shape_recovering("document", &recovered) {
                shape
            } else {
                return Err(vec![syntax_diagnostic(&recovered_error, &recovered)]);
            }
        }
    };
    Ok((shape, Some(recovered)))
}

/// A triple-braced span `{{{` opened on a line outside code fences and not
/// closed by `}}}` later on the same line: its one-based line and character
/// column, the byte offset of the opening and the byte offset of the line's
/// end.
struct UnclosedTripleBrace {
    line: usize,
    column: usize,
    offset: usize,
    line_end: usize,
}

/// Every `{{{` opened on a line outside code fences and not closed by `}}}`
/// before the end of the line (R3, SG-Lex-007).
fn unclosed_triple_braces(source: &str) -> Vec<UnclosedTripleBrace> {
    let mut found = Vec::new();
    let mut line_offset = 0usize;
    let mut in_fence = false;
    for (index, chunk) in source.split_inclusive('\n').enumerate() {
        let line = chunk.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            line_offset += chunk.len();
            continue;
        }
        if in_fence {
            line_offset += chunk.len();
            continue;
        }
        let bytes = line.as_bytes();
        let mut at = 0usize;
        let mut in_quotes = false;
        while at + 2 < bytes.len() {
            match bytes[at] {
                b'\\' => {
                    at += 2;
                    continue;
                }
                b'"' => in_quotes = !in_quotes,
                b'{' if !in_quotes && bytes[at + 1] == b'{' && bytes[at + 2] == b'{' => {
                    if !line[at + 3..].contains("}}}") {
                        found.push(UnclosedTripleBrace {
                            line: index + 1,
                            column: line[..at].chars().count() + 1,
                            offset: line_offset + at,
                            line_end: line_offset + line.len(),
                        });
                        break;
                    }
                    at += 3;
                    continue;
                }
                _ => {}
            }
            at += 1;
        }
        line_offset += chunk.len();
    }
    found
}

/// Close each unclosed triple-braced span at the end of its line.
fn close_triple_braces(source: &str, triples: &[UnclosedTripleBrace]) -> String {
    let mut positions: Vec<usize> = triples.iter().map(|triple| triple.line_end).collect();
    positions.sort_unstable();
    positions.dedup();
    let mut recovered = String::with_capacity(source.len() + positions.len() * 3);
    let mut cursor = 0usize;
    for position in positions {
        let position = position.min(source.len());
        recovered.push_str(&source[cursor..position]);
        recovered.push_str("}}}");
        cursor = position;
    }
    recovered.push_str(&source[cursor..]);
    recovered
}

fn syntax_diagnostic(error: &parsanol::parg::PargError, source: &str) -> Diagnostic {
    match error {
        parsanol::parg::PargError::ParseWire {
            offset,
            line,
            column,
            message,
            ..
        } => {
            let end = source
                .get(*offset..)
                .and_then(|rest| rest.chars().next())
                .map(|character| offset + character.len_utf8())
                .unwrap_or(*offset);
            let span = Some(Span::new(*offset, end, *line, *column));
            Diagnostic::new(
                "SG-Lex-001",
                format!("line {line}, column {column}: {message}"),
            )
            .with_span(span)
        }
        other => diagnostic(other.to_string()),
    }
}

/// Syntax v1 forms removed in edition 5, reported with SG-Lex-001 and the
/// edition-5 spelling (Core I; G1).
fn edition_four_forms(source: &str) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    let mut line_offset = 0usize;
    for (index, chunk) in source.split_inclusive('\n').enumerate() {
        let line = chunk.trim_end_matches(['\n', '\r']);
        let number = index + 1;
        let trimmed = line.trim_start();
        if is_preamble_marker(trimmed) {
            let start = line_offset + (line.len() - trimmed.len());
            let end = start + trimmed.len();
            found.push(
                Diagnostic::new(
                    "SG-Lex-001",
                    format!(
                        "line {number}: a backtick preamble marker was removed in edition 5 — \
                         the preamble is the declarations before the title"
                    ),
                )
                .with_span(Some(Span::from_offsets(source, start, end))),
            );
        }
        if let Some(value) = trimmed.strip_prefix("mode:") {
            let value = value.trim();
            if value == "interpretive" || value == "markup" {
                let start = line_offset + (line.len() - trimmed.len());
                let end = start + trimmed.len();
                found.push(
                    Diagnostic::new(
                        "SG-Lex-001",
                        format!(
                            "line {number}: the mode directive was removed in edition 5 — \
                             a document is one model graph"
                        ),
                    )
                    .with_span(Some(Span::from_offsets(source, start, end))),
                );
            }
        }
        line_offset += chunk.len();
    }
    for braced in braced_spans(source) {
        let body = braced.inner.trim();
        if body.starts_with("type:") || body.starts_with('{') || crate::annotation::is_entry(body) {
            continue;
        }
        let span = Span::new(braced.start, braced.end, braced.line, braced.column);
        if has_single_bar(body) {
            found.push(
                Diagnostic::new(
                    "SG-Lex-001",
                    format!(
                        "line {}, column {}: a brace span is neither an inline construct \
                         nor an interpolation — a pipeline is written with |>",
                        braced.line, braced.column
                    ),
                )
                .with_span(Some(span)),
            );
        }
        if contains_word(body, "when") {
            found.push(
                Diagnostic::new(
                    "SG-Lex-001",
                    format!(
                        "line {}, column {}: `when` was replaced by `if` in edition 5",
                        braced.line, braced.column
                    ),
                )
                .with_span(Some(span)),
            );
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

/// A top-level brace span on one line: its one-based line and character
/// column, its byte range and its inner text.
struct BracedSpan {
    line: usize,
    column: usize,
    start: usize,
    end: usize,
    inner: String,
}

/// The top-level brace spans of a source: the text between a `{` and its
/// matching `}` on one line. Nested braces are not reported separately.
fn braced_spans(source: &str) -> Vec<BracedSpan> {
    let mut spans = Vec::new();
    let mut line_offset = 0usize;
    for (index, chunk) in source.split_inclusive('\n').enumerate() {
        let line = chunk.trim_end_matches(['\n', '\r']);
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
                        let column = line[..start].chars().count() + 1;
                        spans.push(BracedSpan {
                            line: index + 1,
                            column,
                            start: line_offset + start,
                            end: line_offset + offset + 1,
                            inner: line[start + 1..offset].to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
        line_offset += chunk.len();
    }
    spans
}

/// Attach the span of the `use` declaration to the diagnostics of loading
/// its imported model, where the loader does not know the document source.
fn annotate_import_spans(root: &Node, diagnostics: &mut [Diagnostic]) {
    if diagnostics.is_empty() {
        return;
    }
    let mut uses: Vec<(String, Option<String>, Span)> = Vec::new();
    collect_use_spans(root, &mut uses);
    for diagnostic in diagnostics.iter_mut() {
        if diagnostic.span.is_some() || !diagnostic.path.is_empty() {
            continue;
        }
        let value = diagnostic.value.as_deref().unwrap_or("");
        let matched = uses.iter().find(|(module, from, _)| {
            from.as_deref() == Some(value)
                || module == value
                || value.starts_with(&format!("{module}@"))
                || diagnostic.message.contains(&format!("`use {module}"))
        });
        if let Some((_, _, span)) = matched {
            diagnostic.span = Some(*span);
        }
    }
}

fn collect_use_spans(node: &Node, out: &mut Vec<(String, Option<String>, Span)>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == "use" {
                if let Some(Value::Text(text)) = child.content.first() {
                    if let Some(statement) = crate::lml::parse_use_statement(text) {
                        if let Some(span) = child.content_span(0).or(child.span) {
                            out.push((statement.module, statement.from, span));
                        }
                    }
                }
            }
            collect_use_spans(child, out);
        }
    }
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
        title_span: Option<Span>,
    },
    Heading {
        indent: usize,
        depth: usize,
        title: Option<String>,
        span: Span,
        title_span: Option<Span>,
    },
    BadHeading {
        indent: usize,
        depth: usize,
        title: Option<String>,
        span: Span,
        depth_span: Option<Span>,
        title_span: Option<Span>,
    },
    Anchor {
        id: String,
        span: Span,
    },
    CodeFence {
        language: Option<String>,
        lines: Vec<String>,
        span: Span,
        language_span: Option<Span>,
        line_spans: Vec<Option<Span>>,
    },
    TableRow {
        text: String,
        span: Span,
    },
    List {
        text: String,
        span: Span,
    },
    Declaration {
        indent: usize,
        key: String,
        value: String,
        span: Span,
        key_span: Span,
        value_span: Span,
    },
    Statement {
        keyword: String,
        text: String,
        span: Span,
        keyword_span: Option<Span>,
        text_span: Option<Span>,
    },
    Paragraph {
        indent: usize,
        text: String,
        span: Span,
    },
    BraceBlock {
        indent: usize,
        span: Span,
        body: Vec<Item>,
    },
    MapBlock {
        indent: usize,
        key: String,
        span: Span,
        key_span: Option<Span>,
        body: Vec<Item>,
    },
    GroupBlock {
        indent: usize,
        head: String,
        span: Span,
        head_span: Option<Span>,
        body: Vec<Item>,
    },
    OneLineBlock {
        indent: usize,
        body: String,
        span: Span,
        body_span: Span,
    },
    OneLineMap {
        indent: usize,
        key: String,
        body: String,
        span: Span,
        body_span: Span,
    },
    OneLineGroup {
        indent: usize,
        head: String,
        body: String,
        span: Span,
        head_span: Option<Span>,
        body_span: Span,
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

    /// The source span of the item, where it has one.
    fn span(&self) -> Option<Span> {
        match self {
            Item::DocumentTitle { title_span, .. } => *title_span,
            Item::Heading { span, .. }
            | Item::BadHeading { span, .. }
            | Item::Anchor { span, .. }
            | Item::CodeFence { span, .. }
            | Item::TableRow { span, .. }
            | Item::List { span, .. }
            | Item::Declaration { span, .. }
            | Item::Statement { span, .. }
            | Item::Paragraph { span, .. }
            | Item::BraceBlock { span, .. }
            | Item::MapBlock { span, .. }
            | Item::GroupBlock { span, .. }
            | Item::OneLineBlock { span, .. }
            | Item::OneLineMap { span, .. }
            | Item::OneLineGroup { span, .. } => Some(*span),
            Item::Blank | Item::Comment => None,
        }
    }
}

/// A captured slice of the source: its text and its span.
#[derive(Debug, Clone)]
struct Capture {
    text: String,
    span: Span,
}

impl Capture {
    /// The capture with leading and trailing whitespace trimmed and its span
    /// narrowed to the trimmed text.
    fn trimmed(&self) -> Capture {
        let text = self.text.trim();
        let leading_bytes = self.text.len() - self.text.trim_start().len();
        let start = self.span.start + leading_bytes;
        let end = start + text.len();
        let mut line = self.span.line;
        let mut column = self.span.column;
        for character in self.text[..leading_bytes].chars() {
            if character == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        Capture {
            text: text.to_string(),
            span: Span::new(start, end, line, column),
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

fn capture_from_value(value: &Json) -> Option<Capture> {
    let map = value.as_object()?;
    let text = map.get("value")?.as_str()?.to_string();
    let offset = map.get("offset")?.as_u64()? as usize;
    let line = map.get("line")?.as_u64()? as usize;
    let column = map.get("column")?.as_u64()? as usize;
    let end = offset + text.len();
    Some(Capture {
        text,
        span: Span::new(offset, end, line, column),
    })
}

fn field_capture(fields: &Json, name: &str) -> Option<Capture> {
    fields.get(name).and_then(capture_from_value)
}

fn field_text(fields: &Json, name: &str) -> Option<String> {
    fields.get(name).and_then(slice_text)
}

fn field_indent(fields: &Json) -> usize {
    field_text(fields, "indent")
        .map(|text| text.chars().count())
        .unwrap_or(0)
}

/// The span of the whole line of `source` that contains `offset` (without
/// indentation and trailing whitespace).
fn line_span(source: &str, offset: usize) -> Span {
    let offset = offset.min(source.len());
    let start_line = source[..offset]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let end_line = source[offset..]
        .find('\n')
        .map(|index| offset + index)
        .unwrap_or(source.len());
    let raw = &source[start_line..end_line];
    let raw = raw.strip_suffix('\r').unwrap_or(raw);
    let leading = raw.len() - raw.trim_start().len();
    let text = raw.trim();
    let start = start_line + leading;
    let end = start + text.len();
    Span::from_offsets(source, start, end)
}

/// The byte offset of the start of the zero-based line `line_index` of
/// `source`.
fn line_start(source: &str, line_index: usize) -> usize {
    if line_index == 0 {
        return 0;
    }
    let mut offset = 0usize;
    for (index, chunk) in source.split_inclusive('\n').enumerate() {
        if index == line_index {
            return offset;
        }
        offset += chunk.len();
    }
    source.len()
}

/// The span of the opening line of a block whose body starts before
/// `before_offset` (or whose closing brace is at `before_offset`): the
/// nearest line before it at the block's indentation that ends with `{`.
fn opener_line_span(source: &str, before_offset: usize, indent: usize) -> Option<Span> {
    let before = before_offset.min(source.len());
    let line_index = source[..before].matches('\n').count();
    let lines: Vec<&str> = source.lines().collect();
    let mut index = line_index.min(lines.len().saturating_sub(1));
    while index > 0 {
        index -= 1;
        let line = lines[index];
        let trimmed = line.trim();
        let leading = line.len() - line.trim_start().len();
        if leading == indent && trimmed.ends_with('{') {
            let start = line_start(source, index);
            let trimmed_start = start + leading;
            let end = start + line.trim_end().len();
            return Some(Span::from_offsets(source, trimmed_start, end));
        }
    }
    None
}

fn body_start(body: &[Item]) -> Option<usize> {
    body.iter().find_map(Item::span).map(|span| span.start)
}

fn parse_items(source: &str, json: Option<&Json>) -> Vec<Item> {
    json.and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| parse_item(source, item))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_item(source: &str, value: &Json) -> Option<Item> {
    let map = value.as_object()?;
    let (kind, fields) = map.iter().next()?;
    let item = match kind.as_str() {
        "blank" => Item::Blank,
        "comment" => Item::Comment,
        "document_title" => {
            let title = field_capture(fields, "title").map(|capture| capture.trimmed());
            Item::DocumentTitle {
                title: title
                    .as_ref()
                    .map(|capture| capture.text.clone())
                    .or_else(|| field_text(fields, "title"))?
                    .trim()
                    .to_string(),
                title_span: title.map(|capture| capture.span),
            }
        }
        "heading" | "bare_heading" | "bad_heading" => {
            let depth_capture = field_capture(fields, "depth");
            let depth_text = depth_capture
                .as_ref()
                .map(|capture| capture.text.clone())
                .or_else(|| field_text(fields, "depth"))?;
            let title_capture = field_capture(fields, "title").map(|capture| capture.trimmed());
            let title = title_capture
                .as_ref()
                .map(|capture| capture.text.clone())
                .or_else(|| field_text(fields, "title").map(|title| title.trim().to_string()));
            let anchor_offset = depth_capture
                .as_ref()
                .map(|capture| capture.span.start)
                .or_else(|| title_capture.as_ref().map(|capture| capture.span.start))
                .unwrap_or(0);
            let span = line_span(source, anchor_offset);
            if kind == "bad_heading" {
                Item::BadHeading {
                    indent: field_indent(fields),
                    depth: depth_text.chars().count(),
                    title,
                    span,
                    depth_span: depth_capture.map(|capture| capture.span),
                    title_span: title_capture.map(|capture| capture.span),
                }
            } else {
                Item::Heading {
                    indent: field_indent(fields),
                    depth: depth_text.chars().count(),
                    title,
                    span,
                    title_span: title_capture.map(|capture| capture.span),
                }
            }
        }
        "anchor" => {
            let id = field_capture(fields, "id")
                .map(|capture| capture.trimmed())
                .map(|capture| {
                    let span = capture.span;
                    (capture.text, span)
                });
            let (id, span) = match id {
                Some((id, span)) => (id, span),
                None => (
                    field_text(fields, "id")?.trim().to_string(),
                    Span::new(0, 0, 1, 1),
                ),
            };
            Item::Anchor { id, span }
        }
        "code_fence" => {
            let language_capture =
                field_capture(fields, "language").map(|capture| capture.trimmed());
            let language = language_capture
                .as_ref()
                .map(|capture| capture.text.clone())
                .or_else(|| field_text(fields, "language"));
            let mut lines = Vec::new();
            let mut line_spans = Vec::new();
            if let Some(items) = fields.get("lines").and_then(Json::as_array) {
                for line in items {
                    let capture = line.get("text").and_then(capture_from_value);
                    if let Some(text) = line.get("text").and_then(slice_text) {
                        lines.push(text);
                        line_spans.push(capture.map(|capture| capture.span));
                    }
                }
            }
            let anchor_offset = language_capture
                .as_ref()
                .map(|capture| capture.span.start)
                .or_else(|| line_spans.first().copied().flatten().map(|span| span.start))
                .unwrap_or(0);
            let start_line = source[..anchor_offset.min(source.len())]
                .matches('\n')
                .count();
            Item::CodeFence {
                language,
                lines,
                span: line_span(source, anchor_offset),
                language_span: language_capture.map(|capture| capture.span),
                line_spans,
            }
            .with_code_fence_span(source, start_line)
        }
        "table_row" | "list_item" => {
            let capture = field_capture(fields, "text").map(|capture| capture.trimmed());
            let text = capture
                .as_ref()
                .map(|capture| capture.text.clone())
                .or_else(|| field_text(fields, "text").map(|text| text.trim().to_string()))
                .unwrap_or_default();
            let span = capture
                .map(|capture| capture.span)
                .unwrap_or_else(|| line_span(source, 0));
            if kind == "table_row" {
                Item::TableRow { text, span }
            } else {
                Item::List { text, span }
            }
        }
        "declaration" => {
            let key_capture = field_capture(fields, "key")?.trimmed();
            let value_capture = field_capture(fields, "value");
            let value_trimmed = value_capture.as_ref().map(|capture| capture.trimmed());
            let value = value_capture
                .as_ref()
                .map(|capture| capture.text.clone())
                .or_else(|| field_text(fields, "value"))
                .unwrap_or_default();
            let value_span = value_trimmed
                .as_ref()
                .map(|capture| capture.span)
                .unwrap_or(key_capture.span);
            Item::Declaration {
                indent: field_indent(fields),
                key: key_capture.text.clone(),
                value,
                span: line_span(source, key_capture.span.start),
                key_span: key_capture.span,
                value_span,
            }
        }
        "statement_line" => {
            let keyword_capture = field_capture(fields, "keyword").map(|capture| capture.trimmed());
            let text_capture = field_capture(fields, "text").map(|capture| capture.trimmed());
            let keyword = keyword_capture
                .as_ref()
                .map(|capture| capture.text.clone())
                .or_else(|| field_text(fields, "keyword"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let text = text_capture
                .as_ref()
                .map(|capture| capture.text.clone())
                .or_else(|| field_text(fields, "text"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let anchor_offset = keyword_capture
                .as_ref()
                .map(|capture| capture.span.start)
                .or_else(|| text_capture.as_ref().map(|capture| capture.span.start))
                .unwrap_or(0);
            Item::Statement {
                keyword,
                text,
                span: line_span(source, anchor_offset),
                keyword_span: keyword_capture.map(|capture| capture.span),
                text_span: text_capture.map(|capture| capture.span),
            }
        }
        "paragraph" => {
            let capture = field_capture(fields, "text");
            let text = capture
                .as_ref()
                .map(|capture| capture.text.clone())
                .or_else(|| field_text(fields, "text"))
                .unwrap_or_default();
            let span = capture
                .map(|capture| capture.span)
                .unwrap_or_else(|| line_span(source, 0));
            Item::Paragraph {
                indent: field_indent(fields),
                text,
                span,
            }
        }
        "brace_block" => {
            let indent = field_indent(fields);
            let body = parse_items(source, fields.get("body"));
            let close = field_capture(fields, "close_brace");
            let before = body_start(&body)
                .or_else(|| close.as_ref().map(|capture| capture.span.start))
                .unwrap_or(0);
            let span = opener_line_span(source, before, indent)
                .unwrap_or_else(|| line_span(source, before));
            Item::BraceBlock { indent, span, body }
        }
        "map_block" => {
            let indent = field_indent(fields);
            let key_capture = field_capture(fields, "key")?.trimmed();
            let body = parse_items(source, fields.get("body"));
            let close = field_capture(fields, "close_brace");
            let before = body_start(&body)
                .or_else(|| close.as_ref().map(|capture| capture.span.start))
                .unwrap_or(key_capture.span.start);
            let span = opener_line_span(source, before, indent)
                .unwrap_or_else(|| line_span(source, key_capture.span.start));
            Item::MapBlock {
                indent,
                key: key_capture.text.clone(),
                span,
                key_span: Some(key_capture.span),
                body,
            }
        }
        "group_block" => {
            let indent = field_indent(fields);
            let head_capture = field_capture(fields, "head")?.trimmed();
            let body = parse_items(source, fields.get("body"));
            let close = field_capture(fields, "close_brace");
            let before = body_start(&body)
                .or_else(|| close.as_ref().map(|capture| capture.span.start))
                .unwrap_or(head_capture.span.start);
            let span = opener_line_span(source, before, indent)
                .unwrap_or_else(|| line_span(source, head_capture.span.start));
            Item::GroupBlock {
                indent,
                head: head_capture.text.clone(),
                span,
                head_span: Some(head_capture.span),
                body,
            }
        }
        "one_line_block" => {
            let body_capture = field_capture(fields, "body")?;
            let body_trimmed = body_capture.trimmed();
            let span = line_span(source, body_capture.span.start);
            Item::OneLineBlock {
                indent: field_indent(fields),
                body: body_capture.text.trim().to_string(),
                span,
                body_span: body_trimmed.span,
            }
        }
        "one_line_map" | "one_line_group" => {
            let body_capture = field_capture(fields, "body")?;
            let body_trimmed = body_capture.trimmed();
            let span = line_span(source, body_capture.span.start);
            if kind == "one_line_map" {
                let key_capture = field_capture(fields, "key")?.trimmed();
                Item::OneLineMap {
                    indent: field_indent(fields),
                    key: key_capture.text.clone(),
                    body: body_capture.text.trim().to_string(),
                    span,
                    body_span: body_trimmed.span,
                }
            } else {
                let head_capture = field_capture(fields, "head")?.trimmed();
                Item::OneLineGroup {
                    indent: field_indent(fields),
                    head: head_capture.text.clone(),
                    body: body_capture.text.trim().to_string(),
                    span,
                    head_span: Some(head_capture.span),
                    body_span: body_trimmed.span,
                }
            }
        }
        _ => return None,
    };
    Some(item)
}

impl Item {
    /// A code fence spans from its opening line to its closing line; the
    /// span of the whole fence covers every line of it.
    fn with_code_fence_span(mut self, source: &str, start_line: usize) -> Item {
        if let Item::CodeFence {
            span,
            lines,
            line_spans,
            ..
        } = &mut self
        {
            let end = line_spans
                .last()
                .copied()
                .flatten()
                .map(|span| span.end)
                .unwrap_or(span.end);
            let closing_index = start_line + lines.len() + 1;
            let closing_end = source
                .lines()
                .nth(closing_index)
                .map(|line| line_start(source, closing_index) + line.len())
                .unwrap_or(span.end);
            *span = Span::new(span.start, closing_end.max(end), span.line, span.column);
        }
        self
    }
}

fn build_document(shape: &Json, source: &str, diagnostics: &mut Vec<Diagnostic>) -> Document {
    let items = parse_items(source, shape.get("body"));
    let mut root = Node::new("document");
    let style = document_style(&items);
    fill(&mut root, &items, style, source, diagnostics);
    Document {
        root,
        vocabulary: crate::lml::Vocabulary::default(),
    }
}

/// Read the model graph of a document without resolving its imports or
/// validating it: the anchors a collection member carries are the node
/// identifiers of its graph. Returns `None` where the text does not read.
pub(crate) fn parse_document_structure(source: &str) -> Option<Document> {
    let artifact = crate::grammar::artifact().ok()?;
    let shape = artifact
        .parse_shape("document", source)
        .or_else(|_| artifact.parse_shape_recovering("document", source))
        .ok()?;
    let mut diagnostics = Vec::new();
    Some(build_document(&shape, source, &mut diagnostics))
}

/// Read the structure of an included document: the model graph without its
/// imports, data or validation, which the including document's passes run
/// over the spliced graph. A syntax error is reported as a diagnostic.
pub(crate) fn parse_included_structure(
    source: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<Document> {
    let artifact = match crate::grammar::artifact() {
        Ok(artifact) => artifact,
        Err(message) => {
            diagnostics.push(diagnostic(format!(
                "the grammar artifact does not load: {message}"
            )));
            return None;
        }
    };
    let shape = match artifact.parse_shape("document", source) {
        Ok(shape) => shape,
        Err(error) => match artifact.parse_shape_recovering("document", source) {
            Ok(shape) => shape,
            Err(_) => {
                diagnostics.push(syntax_diagnostic(&error, source));
                return None;
            }
        },
    };
    Some(build_document(&shape, source, diagnostics))
}

/// Parse the body of a template declaration a model profile declares into
/// the declaration node the document template machinery reads. The synthetic
/// document holds the one template block; no import, validation or evaluation
/// runs on it.
pub(crate) fn parse_model_template_declaration(head: &str, body: &str) -> Option<Node> {
    let source = format!("{head} {{\n{body}\n}}\n");
    let artifact = crate::grammar::artifact().ok()?;
    let shape = artifact.parse_shape("document", &source).ok()?;
    let mut diagnostics = Vec::new();
    let document = build_document(&shape, &source, &mut diagnostics);
    find_template_node(&document.root)
}

fn find_template_node(node: &Node) -> Option<Node> {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == "template" {
                return Some((**child).clone());
            }
            if let Some(found) = find_template_node(child) {
                return Some(found);
            }
        }
    }
    None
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

fn slot_name(key: &str) -> String {
    key.split_once('.')
        .map(|(head, _)| head)
        .unwrap_or(key)
        .to_string()
}

fn slot_value_span(raw: &str, value: &Value, span: Span, fallback: Span) -> Span {
    if raw.is_empty() {
        return fallback;
    }
    if matches!(value, Value::Expression(_)) {
        if let Some(rest) = raw.strip_prefix('=') {
            let trimmed = rest.trim();
            let leading = rest.len() - rest.trim_start().len();
            let byte_offset = 1 + leading;
            let char_offset = raw[..byte_offset].chars().count();
            return span
                .subspan(raw, char_offset, trimmed.chars().count())
                .unwrap_or(span);
        }
    }
    span
}

/// Whether `node` is a data block whose content is raw text in its format: a
/// node carrying a `format` other than `table` (Extension 2, *Data blocks and
/// formats*).
fn is_raw_data_block_format(node: &Node) -> bool {
    matches!(
        node.slots.get("format"),
        Some(Value::Text(format)) if !format.trim().eq_ignore_ascii_case("table")
    )
}

/// The raw text of an item of a data block: a line as written, or a block
/// with its head, its raw body and its closing brace (the block span records
/// only its opening line).
fn raw_item_text(item: &Item, source: &str) -> Option<String> {
    match item {
        Item::GroupBlock { span, body, .. }
        | Item::BraceBlock { span, body, .. }
        | Item::MapBlock { span, body, .. } => {
            let head = source.get(span.start..span.end)?;
            let body = raw_items_text(body, source);
            if body.is_empty() {
                Some(format!("{head}\n}}"))
            } else {
                Some(format!("{head}\n{body}\n}}"))
            }
        }
        other => {
            let span = other.span()?;
            source
                .get(span.start..span.end)
                .map(|text| text.trim_end_matches(['\n', '\r']).to_string())
        }
    }
}

fn raw_items_text(items: &[Item], source: &str) -> String {
    items
        .iter()
        .filter_map(|item| raw_item_text(item, source))
        .filter(|text| !text.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `item` is a declaration of the head of a data block (`type`,
/// `format`, `schema`), which is read as a declaration and not as raw data.
fn is_data_block_meta_declaration(item: &Item) -> bool {
    matches!(
        item,
        Item::Declaration { key, .. }
            if matches!(key.as_str(), "type" | "format" | "schema")
    )
}

fn fill(
    node: &mut Node,
    items: &[Item],
    style: Nesting,
    source: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut index = 0usize;
    let mut paragraph_open = false;
    let mut pending_anchor: Option<(String, Option<Span>)> = None;
    while index < items.len() {
        match &items[index] {
            Item::Blank => {
                paragraph_open = false;
                index += 1;
            }
            Item::Comment => {
                index += 1;
            }
            Item::Anchor { id, span } => {
                pending_anchor = Some((id.clone(), Some(*span)));
                index += 1;
            }
            // A data block in a format other than `table` keeps its content as
            // written: every content line (a nested brace block, a group, a
            // declaration) is raw data, not a construct of the document. The
            // declaration head (`type`, `format`, `schema`) is still read as a
            // declaration.
            _ if is_raw_data_block_format(node)
                && !is_data_block_meta_declaration(&items[index]) =>
            {
                if let Some(span) = items[index].span() {
                    if let Some(raw) = raw_item_text(&items[index], source) {
                        let raw = raw.trim_end_matches(['\n', '\r']);
                        if !raw.trim().is_empty() {
                            node.content.push(Value::Text(raw.to_string()));
                            node.content_spans.push(Some(span));
                        }
                    }
                    paragraph_open = false;
                    index += 1;
                    continue;
                }
            }
            Item::DocumentTitle { title, title_span } => {
                node.slots
                    .insert("title".to_string(), Value::Text(title.clone()));
                if let Some(span) = title_span {
                    node.slot_spans.insert("title".to_string(), *span);
                }
                index += 1;
            }
            Item::Heading { .. } | Item::BadHeading { .. } => {
                if let Item::BadHeading {
                    span, depth_span, ..
                } = &items[index]
                {
                    diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Lex-008".to_string(),
                        path: String::new(),
                        slot: None,
                        value: None,
                        message: "a heading has a depth outside two to six tildes".to_string(),
                        span: depth_span.or(Some(*span)),
                    });
                }
                let end = section_end(items, index, style);
                let mut section = build_section(&items[index..end], style, source, diagnostics);
                if section.id.is_none() {
                    if let Some((id, span)) = pending_anchor.take() {
                        section.id = Some(id);
                        if let Some(span) = span {
                            section.slot_spans.insert("id".to_string(), span);
                        }
                    }
                }
                let span = section.span;
                node.content.push(Value::Node(Box::new(section)));
                node.content_spans.push(span);
                paragraph_open = false;
                index = end;
            }
            Item::Declaration {
                indent,
                key,
                value,
                span,
                key_span,
                value_span,
            } => {
                check_declaration_key(key, *key_span, diagnostics);
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    if let Some((run, next)) = indented_run(items, index, *indent) {
                        let nested = build_opened(key, run, style, source, diagnostics);
                        let child_span = match &nested {
                            Value::Node(child) => child.span,
                            _ => None,
                        }
                        .or(Some(*key_span));
                        attach_slot(node, key, nested);
                        if let Some(child_span) = child_span {
                            node.slot_spans.entry(slot_name(key)).or_insert(child_span);
                        }
                        index = next;
                        continue;
                    }
                }
                if trimmed == "|" {
                    let (text, next) = text_block(items, index, *indent);
                    let block_span = text_block_span(items, index, next, *span);
                    node.slots.insert(key.clone(), Value::Text(text));
                    node.slot_spans.entry(slot_name(key)).or_insert(block_span);
                    index = next;
                    continue;
                }
                let value = if trimmed.is_empty() {
                    Value::Boolean(true)
                } else {
                    parse_slot_value(key, trimmed)
                };
                let value_span = slot_value_span(trimmed, &value, *value_span, *key_span);
                match key.as_str() {
                    "type" => {
                        node.type_value = trimmed.to_string();
                        node.type_span = Some(value_span);
                    }
                    "id" => {
                        node.id = Some(declaration_name(trimmed));
                        node.slot_spans.insert("id".to_string(), value_span);
                    }
                    "locale" => {
                        node.locale = Some(declaration_name(trimmed));
                        node.slot_spans.insert("locale".to_string(), value_span);
                    }
                    "nesting" => {}
                    _ => {
                        insert_slot(node, key, value);
                        node.slot_spans.entry(slot_name(key)).or_insert(value_span);
                    }
                }
                paragraph_open = false;
                index += 1;
            }
            Item::OneLineMap {
                key,
                body,
                body_span,
                ..
            } => {
                if split_top_level(body).iter().any(|part| part.contains(':')) {
                    check_declaration_list(body, *body_span, diagnostics);
                }
                let value = brace_value(body);
                node.slots.insert(key.clone(), value);
                node.slot_spans.entry(key.clone()).or_insert(*body_span);
                paragraph_open = false;
                index += 1;
            }
            Item::MapBlock {
                key,
                span,
                key_span,
                body,
                ..
            } => {
                check_map_body(body, diagnostics);
                let value = map_from_items(body);
                node.slots.insert(key.clone(), value);
                let slot_span = (*key_span).unwrap_or(*span);
                node.slot_spans.entry(key.clone()).or_insert(slot_span);
                paragraph_open = false;
                index += 1;
            }
            Item::BraceBlock { span, body, .. } => {
                let mut child = Node::new("block");
                child.span = Some(*span);
                fill(&mut child, body, style, source, diagnostics);
                node.content.push(Value::Node(Box::new(child)));
                node.content_spans.push(Some(*span));
                paragraph_open = false;
                index += 1;
            }
            Item::OneLineBlock {
                body,
                span,
                body_span,
                ..
            } => {
                if node.slots.contains_key("format") {
                    // The content line of a data block: keep the raw data
                    // (`{ … }` included) for the data reader, as written in
                    // the source so its span maps exactly to the text.
                    let raw = source
                        .get(span.start..span.end)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("{{{body}}}"));
                    node.content.push(Value::Text(raw));
                    node.content_spans.push(Some(*span));
                } else if let Some(entry) =
                    crate::annotation::entry_node(body, Some(*span), Some(*body_span))
                {
                    node.content.push(Value::Node(Box::new(entry)));
                    node.content_spans.push(Some(*span));
                } else {
                    match interpolation_line(body) {
                        Some(text) => {
                            node.content.push(Value::Text(text));
                            node.content_spans
                                .push(Some(interpolation_content_span(*span, *body_span)));
                        }
                        None => {
                            if !crate::annotation::is_entry(body.trim()) {
                                let (head, _) = split_inline_bar(body);
                                check_declaration_list(head, *body_span, diagnostics);
                            }
                            let mut child = build_one_line_block(body, *span, *body_span);
                            child.span = Some(*span);
                            node.content.push(Value::Node(Box::new(child)));
                            node.content_spans.push(Some(*span));
                        }
                    }
                }
                paragraph_open = false;
                index += 1;
            }
            Item::GroupBlock {
                head,
                body,
                span,
                head_span,
                ..
            } => {
                if head == "document" && node.type_value == "document" {
                    // The document context group fills the document node: its
                    // declarations configure the document (an `output`
                    // directive, `toc`, …). `nesting` is read by
                    // `document_style` and ignored here.
                    fill(node, body, style, source, diagnostics);
                    paragraph_open = false;
                    index += 1;
                    continue;
                }
                let child = build_group(head, body, style, source, diagnostics, *span, *head_span);
                attach_group(node, head, child);
                paragraph_open = false;
                index += 1;
            }
            Item::OneLineGroup {
                head,
                body,
                span,
                head_span,
                body_span,
                ..
            } => {
                check_declaration_list(body, *body_span, diagnostics);
                let child = build_one_line_group(
                    head,
                    body,
                    *span,
                    (*head_span).unwrap_or(*span),
                    *body_span,
                );
                attach_group(node, head, child);
                paragraph_open = false;
                index += 1;
            }
            Item::Paragraph { text, span, .. } => {
                if !paragraph_open
                    && matches!(
                        node.type_value.as_str(),
                        "document" | "section" | "block" | "group"
                    )
                    && text.trim_start().starts_with(':')
                {
                    diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Lex-005".to_string(),
                        path: String::new(),
                        slot: None,
                        value: Some(text.trim().to_string()),
                        message: format!("line {}: a declaration line has no key", span.line),
                        span: Some(*span),
                    });
                }
                if !paragraph_open {
                    if let Some(name) = rule_name(text.trim()) {
                        let invocation = rule_invocation(&name, *span);
                        node.content.push(Value::Node(Box::new(invocation)));
                        node.content_spans.push(Some(*span));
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
                    if let Some(Some(last)) = node.content_spans.last_mut() {
                        last.end = last.end.max(span.end);
                    } else {
                        node.content_spans.push(Some(*span));
                    }
                } else {
                    node.content.push(Value::Text(text.clone()));
                    node.content_spans.push(Some(*span));
                }
                paragraph_open = true;
                index += 1;
            }
            Item::List { text, span } => {
                node.content.push(Value::Text(text.clone()));
                node.content_spans.push(Some(*span));
                paragraph_open = false;
                index += 1;
            }
            Item::TableRow { text, span } => {
                node.content.push(Value::Text(text.clone()));
                node.content_spans.push(Some(*span));
                paragraph_open = false;
                index += 1;
            }
            Item::CodeFence {
                language,
                lines,
                span,
                language_span,
                line_spans,
            } => {
                let mut code = Node::new("code");
                code.span = Some(*span);
                if let Some(language) = language {
                    code.slots
                        .insert("surface".to_string(), Value::Text(language.clone()));
                    if let Some(span) = language_span {
                        code.slot_spans.insert("surface".to_string(), *span);
                    }
                }
                let content_span = match (
                    line_spans.first().copied().flatten(),
                    line_spans.last().copied().flatten(),
                ) {
                    (Some(first), Some(last)) => {
                        Some(Span::new(first.start, last.end, first.line, first.column))
                    }
                    _ => Some(*span),
                };
                code.content.push(Value::Text(lines.join("\n")));
                code.content_spans.push(content_span);
                node.content.push(Value::Node(Box::new(code)));
                node.content_spans.push(Some(*span));
                paragraph_open = false;
                index += 1;
            }
            Item::Statement {
                keyword,
                text,
                span,
                keyword_span,
                text_span,
            } => {
                let statement = statement_node(
                    keyword,
                    text,
                    *span,
                    (*keyword_span).unwrap_or(*span),
                    (*text_span).unwrap_or(*span),
                );
                node.content.push(Value::Node(Box::new(statement)));
                node.content_spans.push(Some(*span));
                paragraph_open = false;
                index += 1;
            }
        }
    }
}

/// The span of a one-line interpolation's content text `{ expr }`: the
/// normalized text omits the whitespace inside the braces, so the span starts
/// at the brace immediately before the trimmed body where there is one.
fn interpolation_content_span(line_span: Span, body_span: Span) -> Span {
    let start = body_span.start.saturating_sub(1).max(line_span.start);
    let column = body_span.column.saturating_sub(1).max(1);
    Span::new(start, line_span.end.max(start), line_span.line, column)
}

fn text_block_span(items: &[Item], index: usize, next: usize, declaration: Span) -> Span {
    let end = items[index + 1..next]
        .iter()
        .rev()
        .find_map(Item::span)
        .map(|span| span.end)
        .unwrap_or(declaration.end);
    Span::new(
        declaration.start,
        end.max(declaration.end),
        declaration.line,
        declaration.column,
    )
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

fn build_section(
    slice: &[Item],
    style: Nesting,
    source: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Node {
    let (depth, title, heading_span, title_span, depth_span) = match &slice[0] {
        Item::Heading {
            depth,
            title,
            span,
            title_span,
            ..
        } => (*depth, title.clone(), Some(*span), *title_span, None),
        Item::BadHeading {
            depth,
            title,
            span,
            depth_span,
            title_span,
            ..
        } => (*depth, title.clone(), Some(*span), *title_span, *depth_span),
        _ => (2, None, None, None, None),
    };
    let mut node = Node::new("section");
    node.span = heading_span;
    if let Some(title) = title {
        if !title.is_empty() {
            node.slots.insert("title".to_string(), Value::Text(title));
            if let Some(span) = title_span {
                node.slot_spans.insert("title".to_string(), span);
            }
        }
    }
    node.slots
        .insert("depth".to_string(), Value::Number(depth as f64));
    if let Some(span) = depth_span {
        node.slot_spans.insert("depth".to_string(), span);
    }
    let mut index = 1;
    while index < slice.len() {
        if let Item::Declaration {
            key,
            value,
            span,
            key_span,
            value_span,
            ..
        } = &slice[index]
        {
            check_declaration_key(key, *key_span, diagnostics);
            attach_declaration(&mut node, key, value.trim(), *span, *key_span, *value_span);
            index += 1;
        } else {
            break;
        }
    }
    fill(&mut node, &slice[index..], style, source, diagnostics);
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

fn attach_declaration(
    node: &mut Node,
    key: &str,
    value: &str,
    line_span: Span,
    key_span: Span,
    value_span: Span,
) {
    match key {
        "type" => {
            node.type_value = value.to_string();
            node.type_span = Some(if value.is_empty() {
                key_span
            } else {
                value_span
            });
        }
        "id" => {
            node.id = Some(declaration_name(value));
            node.slot_spans.insert(
                "id".to_string(),
                if value.is_empty() {
                    line_span
                } else {
                    value_span
                },
            );
        }
        "locale" => {
            node.locale = Some(declaration_name(value));
            node.slot_spans.insert(
                "locale".to_string(),
                if value.is_empty() {
                    line_span
                } else {
                    value_span
                },
            );
        }
        "nesting" => {}
        _ => {
            let parsed = parse_slot_value(key, value);
            let span = slot_value_span(value, &parsed, value_span, key_span);
            insert_slot(node, key, parsed);
            node.slot_spans.entry(slot_name(key)).or_insert(span);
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
    let child_span = child.span;
    if is_dotted_name(head) {
        attach_slot(node, head, Value::Node(Box::new(child)));
        if let Some(span) = child_span {
            node.slot_spans.entry(slot_name(head)).or_insert(span);
        }
    } else {
        node.content.push(Value::Node(Box::new(child)));
        node.content_spans.push(child_span);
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

/// Whether `text` is a declaration key: a dotted name of Core I, *Declarations*
/// and R7, *Names and identifiers* (a segment starts with a letter or `_`,
/// followed by letters, digits, `_` or `-`; segments are joined by dots).
pub(crate) fn is_valid_key(text: &str) -> bool {
    !text.is_empty()
        && text.split('.').all(|segment| {
            let mut characters = segment.chars();
            match characters.next() {
                Some(first) if first.is_alphabetic() || first == '_' => {}
                _ => return false,
            }
            characters
                .all(|character| character.is_alphanumeric() || matches!(character, '_' | '-'))
        })
}

/// Report a declaration key that is not a dotted name (`SG-Lex-005`, R3).
fn check_declaration_key(key: &str, key_span: Span, diagnostics: &mut Vec<Diagnostic>) {
    let key = key.trim();
    if is_valid_key(key) {
        return;
    }
    let message = if key.is_empty() {
        format!("line {}: a declaration line has no key", key_span.line)
    } else {
        format!(
            "line {}: the declaration key `{key}` is invalid; a key is a dotted name",
            key_span.line
        )
    };
    diagnostics.push(Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Lex-005".to_string(),
        path: String::new(),
        slot: None,
        value: (!key.is_empty()).then(|| key.to_string()),
        message,
        span: Some(key_span),
    });
}

/// Report the declaration list `head` (the comma-separated head of a one-line
/// block, group or map) for a part with no key, no colon or an invalid key
/// (`SG-Lex-005`, R3).
fn check_declaration_list(head: &str, head_span: Span, diagnostics: &mut Vec<Diagnostic>) {
    let mut search_from = 0usize;
    for part in split_top_level(head) {
        let Some(relative) = head.get(search_from..).and_then(|rest| rest.find(&part)) else {
            continue;
        };
        let byte_start = search_from + relative;
        search_from = byte_start + part.len();
        if has_top_level_brace(&part) {
            // A group `key { … }` has no colon before its brace (Core I,
            // *Groups*): it is a group, not a declaration line.
            continue;
        }
        let message = match part.split_once(':') {
            None => "a declaration line has no colon".to_string(),
            Some((key, _)) => {
                let key = key.trim();
                if key.is_empty() {
                    "a declaration line has no key".to_string()
                } else if !is_valid_key(key) {
                    format!("the declaration key `{key}` is invalid; a key is a dotted name")
                } else {
                    continue;
                }
            }
        };
        let span = head_span
            .subspan(
                head,
                head[..byte_start].chars().count(),
                part.chars().count(),
            )
            .unwrap_or(head_span);
        let message = format!("line {}: {message}", span.line);
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Lex-005".to_string(),
            path: String::new(),
            slot: None,
            value: Some(part.clone()),
            message,
            span: Some(span),
        });
    }
}

/// Whether `text` opens a brace at its top level: a group (`key { … }`) or a
/// component rather than a `key: value` declaration.
fn has_top_level_brace(text: &str) -> bool {
    let mut depth = 0usize;
    let mut in_quotes = false;
    for character in text.chars() {
        match character {
            '"' => in_quotes = !in_quotes,
            '{' if !in_quotes => {
                if depth == 0 {
                    return true;
                }
                depth += 1;
            }
            '}' if !in_quotes => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

/// Report a non-empty paragraph line inside a map block: a map block holds
/// declarations, so a line with no colon is `SG-Lex-005` (R3).
fn check_map_body(items: &[Item], diagnostics: &mut Vec<Diagnostic>) {
    for item in items {
        match item {
            Item::Declaration { key, key_span, .. } => {
                check_declaration_key(key, *key_span, diagnostics)
            }
            Item::OneLineMap {
                key,
                body,
                body_span,
                span,
                ..
            } => {
                check_declaration_key(key, *span, diagnostics);
                if split_top_level(body).iter().any(|part| part.contains(':')) {
                    check_declaration_list(body, *body_span, diagnostics);
                }
            }
            Item::MapBlock {
                key,
                span,
                key_span,
                body,
                ..
            } => {
                check_declaration_key(key, (*key_span).unwrap_or(*span), diagnostics);
                check_map_body(body, diagnostics);
            }
            Item::Paragraph { text, span, .. } if !text.trim().is_empty() => {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Lex-005".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(text.trim().to_string()),
                    message: format!("line {}: a declaration line has no colon", span.line),
                    span: Some(*span),
                });
            }
            _ => {}
        }
    }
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
    source: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Value {
    let mut child = Node::new(key);
    child.span = run.first().and_then(Item::span);
    fill(&mut child, run, style, source, diagnostics);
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
                ..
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
    if let Some(value) = parse_temporal_value(text) {
        return value;
    }
    if let Ok(number) = text.parse::<f64>() {
        if number.is_finite() {
            return Value::Number(number);
        }
    }
    Value::Text(text.to_string())
}

/// Parse a temporal literal (`2016-05-01`, `2016-05-01T09:00:00Z`, `P30D`,
/// `2016-01-01/2017-01-01`) from a phrase. A bare four-digit year is a date
/// only where the key names a date; elsewhere `2016` stays a number.
fn parse_temporal_value(text: &str) -> Option<Value> {
    if let Some(interval) = temporal::parse_interval(text) {
        return Some(Value::Interval(Box::new(interval)));
    }
    let temporal = temporal::parse_temporal(text)?;
    if matches!(
        &temporal,
        temporal::Temporal::Date(date) if date.month.is_none()
    ) {
        return None;
    }
    Some(Value::Temporal(Box::new(temporal)))
}

/// Parse a slot value, where the slot key names a date and a bare year is a
/// date at year precision (`year: 2016`, `date: 2009`).
fn parse_slot_value(key: &str, raw: &str) -> Value {
    let text = raw.trim();
    let key = key.rsplit('.').next().unwrap_or(key);
    if matches!(
        key,
        "date" | "revdate" | "created" | "updated" | "issued" | "year" | "period" | "interval"
    ) && text.len() == 4
        && text.chars().all(|character| character.is_ascii_digit())
    {
        if let Some(date) = temporal::parse_date(text) {
            return Value::Temporal(Box::new(temporal::Temporal::Date(date)));
        }
    }
    parse_value(raw)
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
    if trimmed.is_empty() || trimmed.starts_with("type:") || crate::annotation::is_entry(trimmed) {
        return None;
    }
    let (head, content) = split_inline_bar(trimmed);
    if content.is_some() || !declaration_pairs(head).is_empty() {
        return None;
    }
    Some(format!("{{{trimmed}}}"))
}

fn build_one_line_block(body: &str, line_span: Span, body_span: Span) -> Node {
    let (head, content) = split_inline_bar(body);
    let mut node = Node::new("block");
    node.span = Some(line_span);
    for (key, value) in declaration_pairs(head) {
        attach_declaration(&mut node, &key, &value, line_span, body_span, body_span);
    }
    if let Some(content) = content {
        node.content.push(Value::Text(content.trim().to_string()));
        node.content_spans.push(Some(line_span));
    }
    node
}

fn build_one_line_group(
    head: &str,
    body: &str,
    line_span: Span,
    head_span: Span,
    body_span: Span,
) -> Node {
    let mut node = Node::new(head.split_whitespace().next().unwrap_or("group"));
    node.span = Some(line_span);
    for (key, value) in declaration_pairs(body) {
        attach_declaration(&mut node, &key, &value, line_span, body_span, body_span);
    }
    if !is_dotted_name(head) {
        node.slot_spans.insert("head".to_string(), head_span);
    }
    node
}

fn build_group(
    head: &str,
    items: &[Item],
    style: Nesting,
    source: &str,
    diagnostics: &mut Vec<Diagnostic>,
    span: Span,
    head_span: Option<Span>,
) -> Node {
    let mut node = Node::new(head.split_whitespace().next().unwrap_or("group"));
    node.span = Some(span);
    if !is_dotted_name(head) {
        node.slots
            .insert("head".to_string(), Value::Text(head.to_string()));
        if let Some(head_span) = head_span {
            node.slot_spans.insert("head".to_string(), head_span);
        }
    }
    fill(&mut node, items, style, source, diagnostics);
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
fn rule_invocation(name: &str, span: Span) -> Node {
    let mut node = Node::new("rule");
    node.span = Some(span);
    node.slots
        .insert("head".to_string(), Value::Text(format!("rule {name}")));
    node.slots
        .insert("invoke".to_string(), Value::Boolean(true));
    node.slot_spans.insert("head".to_string(), span);
    node
}

/// A statement line (`use`, `include`, `data`, `let`, `assert`) as a node of
/// its own type: `let` carries its binding name and its expression, `assert`
/// its expression, the others their rest-of-line.
fn statement_node(
    keyword: &str,
    text: &str,
    line_span: Span,
    keyword_span: Span,
    text_span: Span,
) -> Node {
    match keyword {
        "let" => {
            let mut node = Node::new("let");
            node.span = Some(line_span);
            let (name, value) = let_binding(text);
            let name_span = subspan_of(text_span, text, name).unwrap_or(text_span);
            let value_span = subspan_of(text_span, text, value).unwrap_or(text_span);
            node.slots
                .insert("name".to_string(), Value::Text(name.to_string()));
            node.slot_spans.insert("name".to_string(), name_span);
            node.slot_spans.insert("keyword".to_string(), keyword_span);
            node.content.push(Value::Text(value.to_string()));
            node.content_spans.push(Some(value_span));
            node
        }
        other => {
            let mut node = Node::new(other);
            node.span = Some(line_span);
            node.slot_spans.insert("keyword".to_string(), keyword_span);
            node.content.push(Value::Text(text.to_string()));
            node.content_spans.push(Some(text_span));
            node
        }
    }
}

fn subspan_of(span: Span, text: &str, needle: &str) -> Option<Span> {
    let byte = text.find(needle)?;
    let char_offset = text[..byte].chars().count();
    span.subspan(text, char_offset, needle.chars().count())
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
    fn non_finite_words_are_text_not_numbers() {
        assert_eq!(parse_value("nan"), Value::Text("nan".to_string()));
        assert_eq!(parse_value("inf"), Value::Text("inf".to_string()));
        assert_eq!(parse_value("42"), Value::Number(42.0));
    }

    #[test]
    fn diagnostics_and_nodes_carry_source_spans() {
        let error = parse("{\ntype: note\n").unwrap_err();
        assert_eq!(error[0].code, "SG-Lex-002");
        assert_eq!(error[0].span, Some(Span::new(0, 1, 1, 1)));

        let error = parse("~~~~~~~ Bad\n\nBody.\n").unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Lex-008")
            .unwrap_or_else(|| panic!("expected SG-Lex-008, got {error:?}"));
        assert_eq!(diagnostic.span, Some(Span::new(0, 7, 1, 1)));

        let document = parse("~~ Scope\ntype: m.sample\nid: scope\n\nBody.\n").unwrap();
        let scope = match &document.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            scope.span.map(|span| (span.line, span.column)),
            Some((1, 1))
        );
        assert_eq!(
            scope.type_span.map(|span| (span.line, span.column)),
            Some((2, 7))
        );
        assert_eq!(
            scope
                .slot_spans
                .get("id")
                .map(|span| (span.line, span.column)),
            Some((3, 5))
        );
        assert_eq!(
            scope.content_span(0).map(|span| (span.line, span.column)),
            Some((5, 1))
        );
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

    #[test]
    fn temporal_literals_are_read_from_slot_declarations() {
        let document = parse(
            "{\ntype: demo.sample\nrevdate: 2016-05-01\ncreated: 2016-05-01T09:00:00Z\nperiod: P30D\ninterval: 2016-01-01/P1Y\ndate: 2009\ncopyright-year: 2026\n}\n",
        )
        .expect("the document parses");
        let sample = match &document.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        let render = |slot: &str| match sample.slots.get(slot) {
            Some(Value::Temporal(temporal)) => temporal.render(),
            Some(Value::Interval(interval)) => interval.render(),
            other => panic!("expected a temporal value in `{slot}`, got {other:?}"),
        };
        assert_eq!(render("revdate"), "2016-05-01");
        assert_eq!(render("created"), "2016-05-01T09:00:00Z");
        assert_eq!(render("period"), "P30D");
        assert_eq!(render("interval"), "2016-01-01/P1Y");
        assert_eq!(render("date"), "2009");
        assert_eq!(
            sample.slots.get("copyright-year"),
            Some(&Value::Number(2026.0)),
            "a bare year outside a date slot stays a number"
        );
        let json = crate::projections::to_json(&document);
        assert!(json.contains("\"revdate\":\"2016-05-01\""), "{json}");
        assert!(json.contains("\"period\":\"P30D\""), "{json}");
    }
}

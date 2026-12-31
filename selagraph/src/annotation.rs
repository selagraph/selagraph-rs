//! Annotation profiles (Selagraph Extension 8).
//!
//! This module reads the annotation constructs of a document and checks them
//! against the annotation profile in scope:
//!
//! * the bracket entry `{1|pron|學而|xué ér}` — target, kind, parameters and
//!   bracket values — is read as an `annotation.entry` node;
//! * the markers `{1}` and `{/1}` delimit an annotation target; the text
//!   between them becomes a `cham.marker` (or `annotation.marker`) node;
//! * a marker that does not close is `SG-Lex-006`;
//! * a kind, nature or registry name that resolves to no entry of the profile
//!   or registry is `SG-Unresolved-008`;
//! * an annotation target, override or hierarchy-path reference that resolves
//!   to no marker or node is `SG-Ref-001`.
//!
//! The CHAM profile (Extension 8, *CHAM*) contributes the kinds, natures,
//! layers and hierarchy levels; a `cham.registry` (or `annotation.registry`)
//! node narrows the kinds, natures and named entities. A domain profile that
//! declares `kind: enum(…)` on a profile class closes the kinds of its own
//! annotation class.
//!
//! # Where the diagnostics are reported
//!
//! [`read`] runs at parse time. It rewrites the text of the graph into the
//! structured marker and entry nodes and reports the lexical marker error
//! (`SG-Lex-006`) together with the profile diagnostics that a read must not
//! see as valid (`SG-Unresolved-008`, an unresolved bracket-entry target).
//! [`validate`] runs in the static checker; it reports the reference
//! diagnostics (`SG-Ref-001`) of the typed annotation and reference nodes, so
//! a document that reads with an unresolved `#target` still parses.
//!
//! [`frontmatter`], [`hierarchy`], [`registries`], [`annotations`] and
//! [`markers`] read the CHAM structure back from the graph.

use std::collections::{BTreeMap, BTreeSet};

use crate::core::{child_path, nearest_candidate, Diagnostic, Document, Node, Span, Value};
use crate::lml::Vocabulary;

/// The annotation kinds of the CHAM profile and the parameters each kind
/// declares (Extension 8, *The kinds*).
pub const CHAM_KINDS: &[(&str, &[&str])] = &[
    ("pron", &["reading", "romanization"]),
    ("meaning", &["meaning"]),
    ("person", &["name", "western"]),
    ("place", &["name", "modern"]),
    ("event", &["description"]),
    ("date", &["date"]),
    ("allusion", &["source"]),
    ("commentary", &["commentary"]),
    ("translation", &["translation"]),
    ("collation", &["witness", "reading"]),
    ("variant", &["reading"]),
    ("see-also", &["target"]),
    ("speaker", &["speaker"]),
    ("skqs-variant", &["reading"]),
];

/// The natures of a CHAM annotation section (Extension 8, *Layers, sections
/// and natures*).
pub const CHAM_NATURES: &[&str] = &["commentary", "textual", "translation", "reference"];

/// The three annotation layers of CHAM (Extension 8, *The three layers*).
pub const CHAM_LAYERS: &[&str] = &["author", "commentator", "editor"];

/// The hierarchy levels of a CHAM text, from the root down (Extension 8,
/// *The file structure*).
pub const CHAM_HIERARCHY: &[&str] = &["book", "piece", "part", "subordinate"];

/// The reference kinds of the CHAM profile.
pub const CHAM_REFERENCE_KINDS: &[&str] = &["see-also", "see", "compare"];

/// The kinds whose parameters name an entity of a registry (`speaker` names a
/// person; `collation` witnesses are checked separately).
const NAMED_KINDS: &[&str] = &["person", "place", "event", "date", "allusion", "speaker"];

/// The kind names of the CHAM profile.
pub fn cham_kind_names() -> Vec<&'static str> {
    CHAM_KINDS.iter().map(|(kind, _)| *kind).collect()
}

/// The parameter names a CHAM kind declares, in bracket order.
pub fn cham_kind_parameters(kind: &str) -> Option<&'static [&'static str]> {
    CHAM_KINDS
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, parameters)| *parameters)
}

/// An annotation entry read from the bracket form `{target|kind|values…}`
/// (Extension 8, *Entries and kinds*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The target identifier: the marker id the entry annotates.
    pub target: String,
    /// The kind of the annotation (`pron`, `meaning`, `person`, …).
    pub kind: String,
    /// The bracket values after the kind: the parameters of the kind.
    pub parameters: Vec<String>,
}

impl Entry {
    /// Read an entry from the inside of its braces (`1|pron|學而|xué ér`); a
    /// text with its surrounding braces is also accepted.
    ///
    /// The target is a marker identifier, the kind a name and the remaining
    /// top-level bar-separated segments the parameters. A braced span that is
    /// an inline construct (`type:` first) or an expression is not an entry.
    pub fn parse(text: &str) -> Option<Entry> {
        let trimmed = text.trim();
        let inner = trimmed
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
            .unwrap_or(trimmed)
            .trim();
        let segments = split_top_level_bars(inner);
        if segments.len() < 2 {
            return None;
        }
        let target = segments[0].trim();
        if !is_entry_target(target) {
            return None;
        }
        let kind = segments[1].trim();
        if !is_kind_name(kind) {
            return None;
        }
        let parameters = segments[2..]
            .iter()
            .map(|segment| segment.trim().to_string())
            .collect();
        Some(Entry {
            target: target.to_string(),
            kind: kind.to_string(),
            parameters,
        })
    }

    /// The annotation text: the parameters joined by one space.
    pub fn text(&self) -> String {
        self.parameters.join(" ")
    }

    /// The value of the named parameter of the kind, where the kind declares
    /// one (`pron` declares `reading` and `romanization`).
    pub fn parameter(&self, name: &str) -> Option<&str> {
        let names = cham_kind_parameters(&self.kind)?;
        let index = names.iter().position(|candidate| *candidate == name)?;
        self.parameters.get(index).map(String::as_str)
    }

    /// The graph node of the entry: an `annotation.entry` with the `target`,
    /// `kind`, `parameters` and `text` slots.
    pub fn to_node(&self) -> Node {
        let mut node = Node::new("annotation.entry");
        node.slots
            .insert("target".to_string(), Value::Text(self.target.clone()));
        node.slots
            .insert("kind".to_string(), Value::Text(self.kind.clone()));
        node.slots.insert(
            "parameters".to_string(),
            Value::List(
                self.parameters
                    .iter()
                    .map(|parameter| Value::Text(parameter.clone()))
                    .collect(),
            ),
        );
        let text = self.text();
        if !text.is_empty() {
            node.slots.insert("text".to_string(), Value::Text(text));
        }
        node
    }
}

/// Whether a brace span body is an annotation entry (`1|pron|學而|xué ér`).
pub fn is_entry(text: &str) -> bool {
    Entry::parse(text).is_some()
}

/// The node of an annotation entry read from the body of a one-line brace
/// block (`1|pron|學而|xué ér`), with the source spans of its target and kind.
pub fn entry_node(body: &str, span: Option<Span>, body_span: Option<Span>) -> Option<Node> {
    let entry = Entry::parse(body)?;
    let mut node = entry.to_node();
    node.span = span;
    if let Some(body_span) = body_span {
        let leading = body.chars().take_while(|c| c.is_whitespace()).count();
        if let Some(target_span) = body_span.subspan(body, leading, entry.target.chars().count()) {
            node.slot_spans.insert("target".to_string(), target_span);
        }
        if let Some(bar) = body.find('|') {
            let after = &body[bar + 1..];
            let kind_leading = after.chars().take_while(|c| c.is_whitespace()).count();
            let kind_start = body[..bar].chars().count() + 1 + kind_leading;
            if let Some(kind_span) = body_span.subspan(body, kind_start, entry.kind.chars().count())
            {
                node.slot_spans.insert("kind".to_string(), kind_span);
            }
        }
    }
    Some(node)
}

fn is_entry_target(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|character| character.is_ascii_digit())
}

fn is_kind_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|character| character.is_alphanumeric() || character == '_' || character == '-')
}

/// Split an entry body on its top-level bars (`|` not `|>`), respecting
/// quoted strings and nested brackets and braces.
fn split_top_level_bars(text: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => {
                current.push(character);
                escaped = true;
            }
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
            '|' if !in_quotes && depth == 0 => {
                if chars.peek() == Some(&'>') {
                    current.push('|');
                    current.push(chars.next().unwrap_or('>'));
                } else {
                    segments.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }
    segments.push(current);
    segments
}

/// A marker token read from inside its braces: `1` opens marker 1 and `/1`
/// closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerKind {
    /// `{1}`: opens the target of marker 1.
    Open,
    /// `{/1}`: closes the target of marker 1.
    Close,
}

/// A marker token (Extension 8, *Markers and targets*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkerToken {
    /// Whether the token opens or closes the marker.
    pub kind: MarkerKind,
    /// The marker identifier (`1`).
    pub id: String,
}

/// Read the inside of a brace span as a marker token (`1` or `/1`).
///
/// Marker identifiers are decimal digits: a bare name `{foo}` is an
/// interpolation, not a marker.
pub fn parse_marker_token(inner: &str) -> Option<MarkerToken> {
    let trimmed = inner.trim();
    if let Some(rest) = trimmed.strip_prefix('/') {
        if is_marker_id(rest) {
            return Some(MarkerToken {
                kind: MarkerKind::Close,
                id: rest.to_string(),
            });
        }
        return None;
    }
    if is_marker_id(trimmed) {
        return Some(MarkerToken {
            kind: MarkerKind::Open,
            id: trimmed.to_string(),
        });
    }
    None
}

/// Whether a brace span body is a marker token (`{N}` or `{/N}`).
pub fn is_marker_token(inner: &str) -> bool {
    parse_marker_token(inner).is_some()
}

fn is_marker_id(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|character| character.is_ascii_digit())
}

/// A closed marker span of a text block: the target text between `{N}` and
/// `{/N}`, the character offsets of the tokens in the block and the range of
/// the target in the plain text of the block.
///
/// Marker ranges may nest and overlap (`{1}奈{2}若何{/2}{/1}`,
/// `{1}力拔{2}山兮{/1}氣蓋{/2}`): the text of a range is the plain text
/// between its markers with the nested marker syntax removed, and `offset`
/// and `length` are the zero-based character position and length in the
/// plain text of the block after all marker syntax is removed (Extension 8,
/// *Text blocks and markers* and *Markers and targets*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkerSpan {
    /// The marker identifier (`1`).
    pub id: String,
    /// The plain text between the opening and the closing marker.
    pub text: String,
    /// Character offset of the opening `{`.
    pub open_start: usize,
    /// Character offset after the opening `}`.
    pub open_end: usize,
    /// Character offset after the opening `}` (start of the target text).
    pub inner_start: usize,
    /// Character offset of the closing `{` (end of the target text).
    pub inner_end: usize,
    /// Character offset of the closing `{`.
    pub close_start: usize,
    /// Character offset after the closing `}`.
    pub close_end: usize,
    /// Zero-based character offset of the target in the plain text of the
    /// block (the block text with all marker and entry syntax removed).
    pub offset: usize,
    /// Character length of the target in the plain text of the block.
    pub length: usize,
}

/// A text block of an annotation text: a run of text separated by blank
/// lines, with its markers and entries (Extension 8, *Text blocks and
/// markers*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBlock {
    /// The raw text of the block.
    pub text: String,
    /// The text with the marker tokens removed and the target text kept.
    pub plain: String,
    /// The closed marker spans of the block.
    pub markers: Vec<MarkerSpan>,
    /// The annotation entries written in the block.
    pub entries: Vec<Entry>,
}

/// Read the text blocks of an annotation text and their markers and entries.
///
/// A blank line separates text blocks. Every marker opened in a block must
/// close before the end of the block: an unclosed marker (or a closing marker
/// with no opening) is reported as `SG-Lex-006`.
pub fn read_text_blocks(source: &str) -> Result<Vec<TextBlock>, Vec<Diagnostic>> {
    let mut blocks = Vec::new();
    let mut diagnostics = Vec::new();
    for (offset, paragraph) in split_blocks(source) {
        let chars: Vec<char> = paragraph.chars().collect();
        let tokens = scan_tokens(&chars);
        let (markers, issues, _) = pair_markers(&chars, &tokens);
        let (plain_chars, _) = plain_text_with_map(&chars, &tokens);
        let plain: String = plain_chars.iter().collect();
        let entries = tokens
            .iter()
            .filter_map(|token| match &token.kind {
                TokenKind::Entry(entry) => Some(entry.clone()),
                TokenKind::Marker(_) => None,
            })
            .collect();
        for issue in issues {
            let span = span_range(
                Some(Span::from_offsets(source, offset, offset + paragraph.len())),
                paragraph,
                issue.start,
                issue.end - issue.start,
            );
            diagnostics.push(marker_diagnostic(&issue, "").with_span(span));
        }
        blocks.push(TextBlock {
            text: paragraph.to_string(),
            plain,
            markers,
            entries,
        });
    }
    if diagnostics.is_empty() {
        Ok(blocks)
    } else {
        Err(diagnostics)
    }
}

/// The text of a blank-line-separated block list; each block keeps its
/// trailing newline where the source carries one.
fn split_blocks(source: &str) -> Vec<(usize, &str)> {
    let mut blocks = Vec::new();
    let mut current_start: Option<usize> = None;
    let mut offset = 0usize;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let Some(start) = current_start.take() {
                let text = source[start..offset].trim_end_matches(['\n', '\r']);
                blocks.push((start, text));
            }
        } else if current_start.is_none() {
            current_start = Some(offset);
        }
        offset += line.len();
    }
    if let Some(start) = current_start {
        blocks.push((start, source[start..].trim_end_matches(['\n', '\r'])));
    }
    blocks
}

/// The frontmatter of a CHAM text (Extension 8, *Frontmatter*).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frontmatter {
    /// The identifier of the text.
    pub id: Option<String>,
    /// The title of the text.
    pub title: Option<String>,
    /// The contributors of the text.
    pub contributors: Vec<String>,
    /// The date of the text.
    pub date: Option<String>,
    /// The genre of the text.
    pub genre: Option<String>,
    /// The source of the text.
    pub source: Option<String>,
    /// The hierarchy levels the text declares, from the root down.
    pub hierarchy: Vec<String>,
}

/// The frontmatter of a document, where it carries a `cham.frontmatter` (or
/// `annotation.frontmatter`) node.
pub fn frontmatter(document: &Document) -> Option<Frontmatter> {
    let mut node = None;
    find_first_type(&document.root, "frontmatter", &mut node);
    let node = node?;
    Some(Frontmatter {
        id: node.id.clone().or_else(|| slot_string(node, "id")),
        title: slot_string(node, "title"),
        contributors: slot_strings(node, "contributors"),
        date: slot_string(node, "date"),
        genre: slot_string(node, "genre"),
        source: slot_string(node, "source"),
        hierarchy: slot_strings(node, "hierarchy"),
    })
}

/// The hierarchy levels of a document (Extension 8, *Registries and
/// hierarchy*): the levels of a `cham.frontmatter` or `annotation.hierarchy`
/// node, else the CHAM levels `book`, `piece`, `part` and `subordinate`.
pub fn hierarchy(document: &Document) -> Vec<String> {
    if let Some(frontmatter) = frontmatter(document) {
        if !frontmatter.hierarchy.is_empty() {
            return frontmatter.hierarchy;
        }
    }
    let mut node = None;
    find_first_type(&document.root, "hierarchy", &mut node);
    if let Some(node) = node {
        let levels = slot_strings(node, "levels");
        if !levels.is_empty() {
            return levels;
        }
    }
    CHAM_HIERARCHY
        .iter()
        .map(|level| level.to_string())
        .collect()
}

/// A registry node of an annotation profile (Extension 8, *Registries and
/// textual criticism*).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registry {
    /// The identifier of the registry.
    pub id: Option<String>,
    /// The kinds the registry declares.
    pub kinds: Vec<String>,
    /// The named entities the registry recognises.
    pub names: Vec<String>,
    /// The natures the registry declares.
    pub natures: Vec<String>,
}

/// Every registry node of a document, in graph order.
pub fn registries(document: &Document) -> Vec<Registry> {
    let profile = Profile::detect(&document.vocabulary);
    let mut out = Vec::new();
    collect_registries(&document.root, &profile, &mut out);
    out
}

/// A marker node read from the graph: the marker id and the text it
/// delimits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkerNode {
    /// The marker identifier (`1`).
    pub id: String,
    /// The text between `{N}` and `{/N}` (plain text, nested markers
    /// removed).
    pub text: String,
    /// The node's identifier in the graph (`m1`).
    pub node_id: Option<String>,
}

/// Every marker node of the graph, in document order.
pub fn markers(document: &Document) -> Vec<MarkerNode> {
    let profile = Profile::detect(&document.vocabulary);
    let mut out = Vec::new();
    collect_markers(&document.root, &profile, &mut out);
    out
}

/// An annotation read from the graph: a bracket entry or a typed annotation
/// node, with its target, kind, layer, overrides and text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    /// The path of the node in the graph.
    pub path: String,
    /// The target the annotation attaches to (`1` or `#m1`).
    pub target: String,
    /// The kind of the annotation.
    pub kind: String,
    /// The layer of the annotation, where it names one.
    pub layer: Option<String>,
    /// The annotation it overrides, where it names one (`#annotation-1`).
    pub overrides: Option<String>,
    /// The annotation text.
    pub text: String,
    /// The bracket values of an entry.
    pub parameters: Vec<String>,
    /// The witnesses a textual-criticism annotation names: the `witnesses`
    /// slot of a typed annotation, or the witness parameter of a `collation`
    /// entry.
    pub witnesses: Vec<String>,
}

impl Annotation {
    /// The named parameter of the kind, where the kind declares one.
    pub fn parameter(&self, name: &str) -> Option<&str> {
        let names = cham_kind_parameters(&self.kind)?;
        let index = names.iter().position(|candidate| *candidate == name)?;
        self.parameters.get(index).map(String::as_str)
    }
}

/// Every annotation of the graph — bracket entries and typed annotation
/// nodes — in document order.
pub fn annotations(document: &Document) -> Vec<Annotation> {
    let profile = Profile::detect(&document.vocabulary);
    let mut out = Vec::new();
    collect_annotations(&document.root, "document", &profile, &mut out);
    out
}

/// The annotation profile in scope: the CHAM module, where one is loaded
/// (under its own name or under an imported alias), and every module that
/// declares a domain annotation profile (Extension 8, *Declaring a new
/// profile*).
struct Profile {
    cham_module: Option<String>,
    annotation_modules: BTreeSet<String>,
    marker_type: String,
}

/// Whether a module declares a domain annotation profile: a profile class
/// with a `kind`, `nature` or `layer` enum, profile-class attributes, or a
/// parent in the base annotation model, or the CHAM hierarchy shape.
pub(crate) fn module_declares_annotation_profile(module: &crate::lml::ModuleSchema) -> bool {
    let cham_shape = module.class("annotation").is_some()
        && (module.class("piece").is_some()
            || module.class("book").is_some()
            || module.class("frontmatter").is_some()
            || module.class("annotation-section").is_some());
    if cham_shape {
        return true;
    }
    module.profiles.iter().any(|profile| {
        profile.name.to_ascii_lowercase().contains("annotation")
            || profile.classes.iter().any(|class| {
                class.kind.is_some()
                    || class.nature.is_some()
                    || class.layer.is_some()
                    || !class.attributes.is_empty()
                    || class
                        .parent
                        .as_deref()
                        .is_some_and(|parent| parent.to_ascii_lowercase().contains("annotation"))
            })
    })
}

impl Profile {
    fn detect(vocabulary: &Vocabulary) -> Profile {
        let mut cham_module = None;
        if vocabulary.has_module("cham") {
            cham_module = Some("cham".to_string());
        } else {
            for (name, module) in &vocabulary.modules {
                let has_annotation = module.class("annotation").is_some();
                let has_cham_shape = module.class("piece").is_some()
                    || module.class("book").is_some()
                    || module.class("frontmatter").is_some();
                if has_annotation && has_cham_shape {
                    cham_module = Some(name.clone());
                    break;
                }
            }
        }
        let mut annotation_modules: BTreeSet<String> = BTreeSet::new();
        annotation_modules.insert("annotation".to_string());
        annotation_modules.insert("cham".to_string());
        if let Some(module) = &cham_module {
            annotation_modules.insert(module.clone());
        }
        for (name, module) in &vocabulary.modules {
            if module_declares_annotation_profile(module) {
                annotation_modules.insert(name.clone());
            }
        }
        let mut marker_type = match &cham_module {
            Some(module) => format!("{module}.marker"),
            None => "annotation.marker".to_string(),
        };
        for (name, module) in &vocabulary.modules {
            let declares_marker = module.profiles.iter().any(|profile| {
                profile
                    .classes
                    .iter()
                    .any(|class| crate::lml::class_path(&class.name) == "marker")
            });
            if declares_marker {
                marker_type = format!("{name}.marker");
                break;
            }
        }
        Profile {
            cham_module,
            annotation_modules,
            marker_type,
        }
    }

    fn marker_type(&self) -> String {
        self.marker_type.clone()
    }

    fn is_annotation_module(&self, type_value: &str) -> bool {
        let module = module_of(type_value);
        self.annotation_modules.contains(module)
    }
}

fn module_of(type_value: &str) -> &str {
    type_value
        .split_once('.')
        .map(|(module, _)| module)
        .unwrap_or("")
}

fn leaf_of(type_value: &str) -> &str {
    type_value.rsplit('.').next().unwrap_or(type_value)
}

/// Read the annotation constructs of a parsed document: rewrite the text
/// content into structured marker and entry nodes, assign the annotation
/// identifiers, and report the lexical (`SG-Lex-006`) and parse-time profile
/// (`SG-Unresolved-008`, `SG-Ref-001` for bracket entry targets) diagnostics.
pub fn read(document: &mut Document, diagnostics: &mut Vec<Diagnostic>) {
    let profile = Profile::detect(&document.vocabulary);
    read_node(&mut document.root, "document", &profile, diagnostics);
    assign_annotation_ids(&mut document.root);
    diagnostics.extend(collect_diagnostics(document, false));
}

/// Check the annotation constructs of a document and report the reference
/// diagnostics (`SG-Ref-001`) of its typed annotation and reference nodes.
pub fn validate(document: &Document) -> Vec<Diagnostic> {
    collect_diagnostics(document, true)
}

// ---- rewriting ----

#[derive(Debug, Clone)]
enum TokenKind {
    Marker(MarkerToken),
    Entry(Entry),
}

#[derive(Debug, Clone)]
struct BracketToken {
    start: usize,
    end: usize,
    inner_start: usize,
    inner_end: usize,
    kind: TokenKind,
}

#[derive(Debug, Clone)]
struct MarkerIssue {
    id: String,
    start: usize,
    end: usize,
    unclosed: bool,
}

fn read_node(node: &mut Node, path: &str, profile: &Profile, diagnostics: &mut Vec<Diagnostic>) {
    if node.type_value == "annotation.entry" && node.slots.contains_key("parameters") {
        if let Some(module) = &profile.cham_module {
            node.type_value = format!("{module}.annotation");
        }
    }
    let leaf = leaf_of(&node.type_value).to_string();
    let literal = matches!(
        node.type_value.as_str(),
        "code" | "verbatim" | "raw" | "pseudocode"
    );
    let skip_text = literal || matches!(leaf.as_str(), "marker" | "entry" | "annotation");
    let content = std::mem::take(&mut node.content);
    let spans = std::mem::take(&mut node.content_spans);
    let mut new_content = Vec::with_capacity(content.len());
    let mut new_spans = Vec::with_capacity(spans.len());
    for (index, value) in content.into_iter().enumerate() {
        let span = spans.get(index).copied().flatten();
        match value {
            Value::Text(text) if !skip_text => {
                let (values, value_spans) = rewrite_text(&text, span, profile, path, diagnostics);
                new_content.extend(values);
                new_spans.extend(value_spans);
            }
            Value::Node(mut child) => {
                let child_path = child_path(path, &child);
                read_node(&mut child, &child_path, profile, diagnostics);
                new_content.push(Value::Node(child));
                new_spans.push(span);
            }
            Value::List(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    let mut item = item;
                    if let Value::Node(child) = &mut item {
                        let child_path = child_path(path, child);
                        read_node(child, &child_path, profile, diagnostics);
                    }
                    values.push(item);
                }
                new_content.push(Value::List(values));
                new_spans.push(span);
            }
            Value::Map(map) => {
                let mut entries = BTreeMap::new();
                for (key, mut item) in map {
                    if let Value::Node(child) = &mut item {
                        let child_path = format!("{path}.{key}");
                        read_node(child, &child_path, profile, diagnostics);
                    }
                    entries.insert(key, item);
                }
                new_content.push(Value::Map(entries));
                new_spans.push(span);
            }
            other => {
                new_content.push(other);
                new_spans.push(span);
            }
        }
    }
    node.content = new_content;
    node.content_spans = new_spans;
    for (key, value) in node.slots.iter_mut() {
        let slot_path = format!("{path}.{key}");
        walk_slot_nodes(value, &slot_path, profile, diagnostics);
    }
}

fn walk_slot_nodes(
    value: &mut Value,
    path: &str,
    profile: &Profile,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(child) => {
            let child_path = child_path(path, child);
            read_node(child, &child_path, profile, diagnostics);
        }
        Value::List(items) => {
            for item in items {
                walk_slot_nodes(item, path, profile, diagnostics);
            }
        }
        Value::Map(map) => {
            for (key, item) in map.iter_mut() {
                walk_slot_nodes(item, &format!("{path}.{key}"), profile, diagnostics);
            }
        }
        _ => {}
    }
}

fn rewrite_text(
    text: &str,
    base_span: Option<Span>,
    profile: &Profile,
    path: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> (Vec<Value>, Vec<Option<Span>>) {
    if !text.contains('{') {
        return (vec![Value::Text(text.to_string())], vec![base_span]);
    }
    let chars: Vec<char> = text.chars().collect();
    let tokens = scan_tokens(&chars);
    let (markers, issues, _) = pair_markers(&chars, &tokens);
    if tokens.is_empty() && markers.is_empty() {
        return (vec![Value::Text(text.to_string())], vec![base_span]);
    }
    for issue in &issues {
        let span = span_range(base_span, text, issue.start, issue.end - issue.start);
        diagnostics.push(marker_diagnostic(issue, path).with_span(span));
    }
    let mut out_values: Vec<Value> = Vec::new();
    let mut out_spans: Vec<Option<Span>> = Vec::new();
    let mut marker_index = 0usize;
    let mut token_index = 0usize;
    let mut index = 0usize;
    let mut buffer = String::new();
    let mut buffer_start = 0usize;
    let mut buffer_end = 0usize;
    macro_rules! flush_buffer {
        () => {
            if !buffer.is_empty() {
                let span = span_range(base_span, text, buffer_start, buffer_end - buffer_start);
                out_values.push(Value::Text(std::mem::take(&mut buffer)));
                out_spans.push(span);
            }
        };
    }
    while index < chars.len() {
        if let Some(token) = tokens.get(token_index) {
            if token.start == index {
                match &token.kind {
                    TokenKind::Marker(marker) => {
                        if marker.kind == MarkerKind::Open {
                            flush_buffer!();
                            while marker_index < markers.len()
                                && markers[marker_index].open_start == index
                            {
                                let marker = &markers[marker_index];
                                let node = marker_node(marker, profile, text, base_span);
                                let span = span_range(
                                    base_span,
                                    text,
                                    marker.open_start,
                                    marker.close_end - marker.open_start,
                                );
                                out_values.push(Value::Node(Box::new(node)));
                                out_spans.push(span);
                                marker_index += 1;
                            }
                        } else {
                            flush_buffer!();
                        }
                        index = token.end;
                        token_index += 1;
                        continue;
                    }
                    TokenKind::Entry(entry) => {
                        // An entry inside a marker span is part of the marker
                        // text, not a node of the graph.
                        let inside_marker = markers.iter().any(|marker| {
                            token.start >= marker.open_start && token.end <= marker.close_end
                        });
                        if !inside_marker {
                            flush_buffer!();
                            let node = entry_node_at(entry, token, text, base_span);
                            let span =
                                span_range(base_span, text, token.start, token.end - token.start);
                            out_values.push(Value::Node(Box::new(node)));
                            out_spans.push(span);
                        }
                        index = token.end;
                        token_index += 1;
                        continue;
                    }
                }
            }
        }
        let in_marker_range = markers
            .iter()
            .any(|marker| index >= marker.open_end && index < marker.close_start);
        if !in_marker_range {
            if buffer.is_empty() {
                buffer_start = index;
            }
            buffer.push(chars[index]);
            buffer_end = index + 1;
        }
        index += 1;
    }
    flush_buffer!();
    if out_values.len() == 1 {
        if let Value::Text(only) = &out_values[0] {
            if only == text {
                return (out_values, out_spans);
            }
        }
    }
    (out_values, out_spans)
}

fn marker_node(
    marker: &MarkerSpan,
    profile: &Profile,
    text: &str,
    base_span: Option<Span>,
) -> Node {
    let mut node = Node::new(profile.marker_type());
    node.id = Some(format!("m{}", marker.id));
    node.slots
        .insert("target".to_string(), Value::Text(marker.id.clone()));
    node.slots
        .insert("text".to_string(), Value::Text(marker.text.clone()));
    node.span = span_range(
        base_span,
        text,
        marker.open_start,
        marker.close_end - marker.open_start,
    );
    if let Some(span) = span_range(
        base_span,
        text,
        marker.open_start,
        marker.open_end - marker.open_start,
    ) {
        node.slot_spans.insert("target".to_string(), span);
    }
    if let Some(span) = span_range(
        base_span,
        text,
        marker.inner_start,
        marker.inner_end - marker.inner_start,
    ) {
        node.slot_spans.insert("text".to_string(), span);
    }
    node
}

fn entry_node_at(entry: &Entry, token: &BracketToken, text: &str, base_span: Option<Span>) -> Node {
    let mut node = entry.to_node();
    let span = span_range(base_span, text, token.start, token.end - token.start);
    node.span = span;
    let inner: String = text
        .chars()
        .skip(token.inner_start)
        .take(token.inner_end - token.inner_start)
        .collect();
    let leading = inner.chars().take_while(|c| c.is_whitespace()).count();
    if let Some(target_span) = span_range(
        base_span,
        text,
        token.inner_start + leading,
        entry.target.chars().count(),
    ) {
        node.slot_spans.insert("target".to_string(), target_span);
    }
    if let Some(bar) = inner.find('|') {
        let after = &inner[bar + 1..];
        let kind_leading = after.chars().take_while(|c| c.is_whitespace()).count();
        let kind_start = token.inner_start + inner[..bar].chars().count() + 1 + kind_leading;
        if let Some(kind_span) = span_range(base_span, text, kind_start, entry.kind.chars().count())
        {
            node.slot_spans.insert("kind".to_string(), kind_span);
        }
    }
    node
}

fn span_range(
    base: Option<Span>,
    text: &str,
    start_char: usize,
    char_length: usize,
) -> Option<Span> {
    base.and_then(|span| span.subspan(text, start_char, char_length))
}

fn marker_diagnostic(issue: &MarkerIssue, path: &str) -> Diagnostic {
    let message = if issue.unclosed {
        format!(
            "annotation marker `{{{}}}` is opened and not closed",
            issue.id
        )
    } else {
        format!(
            "annotation marker `{{/{}}}` closes a marker that is not open",
            issue.id
        )
    };
    let mut diagnostic = Diagnostic::new("SG-Lex-006", message);
    diagnostic.path = path.to_string();
    diagnostic.value = Some(issue.id.clone());
    diagnostic
}

fn scan_tokens(chars: &[char]) -> Vec<BracketToken> {
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] != '{' {
            index += 1;
            continue;
        }
        let Some(close) = matching_brace(chars, index) else {
            index += 1;
            continue;
        };
        let inner: String = chars[index + 1..close].iter().collect();
        let kind = if let Some(token) = parse_marker_token(&inner) {
            Some(TokenKind::Marker(token))
        } else {
            Entry::parse(&inner).map(TokenKind::Entry)
        };
        if let Some(kind) = kind {
            tokens.push(BracketToken {
                start: index,
                end: close + 1,
                inner_start: index + 1,
                inner_end: close,
                kind,
            });
            index = close + 1;
            continue;
        }
        index += 1;
    }
    tokens
}

fn matching_brace(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for (offset, character) in chars[start..].iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '{' if !in_quotes => depth += 1,
            '}' if !in_quotes => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

struct OpenMarker {
    token_index: usize,
    start: usize,
    end: usize,
    /// The token indices inside this open marker's span.
    inner_tokens_start: usize,
}

/// The plain text of a block (its marker tokens and entry tokens removed)
/// together with a map from each raw character position to its position in
/// the plain text.
fn plain_text_with_map(chars: &[char], tokens: &[BracketToken]) -> (Vec<char>, Vec<usize>) {
    let mut plain = Vec::new();
    let mut map = vec![0usize; chars.len() + 1];
    let mut token_index = 0usize;
    let mut index = 0usize;
    while index < chars.len() {
        map[index] = plain.len();
        if let Some(token) = tokens.get(token_index) {
            if token.start == index {
                let end = token.end.min(chars.len());
                map[token.start..end].fill(plain.len());
                index = end;
                token_index += 1;
                continue;
            }
        }
        plain.push(chars[index]);
        index += 1;
    }
    map[chars.len()] = plain.len();
    (plain, map)
}

/// Pair the marker tokens of a text and report the unclosed openings and
/// stray closings. Pairing is by identifier, so nested and overlapping
/// ranges (`{1}奈{2}若何{/2}{/1}`, `{1}力拔{2}山兮{/1}氣蓋{/2}`) pair both
/// markers; the text and range of each marker are those of the plain text of
/// the block.
fn pair_markers(
    chars: &[char],
    tokens: &[BracketToken],
) -> (Vec<MarkerSpan>, Vec<MarkerIssue>, Vec<bool>) {
    let mut pending: BTreeMap<String, OpenMarker> = BTreeMap::new();
    let mut spans = Vec::new();
    let mut issues = Vec::new();
    let mut consumed = vec![false; tokens.len()];
    for (token_index, token) in tokens.iter().enumerate() {
        let TokenKind::Marker(marker) = &token.kind else {
            continue;
        };
        match marker.kind {
            MarkerKind::Open => {
                if let Some(previous) = pending.insert(
                    marker.id.clone(),
                    OpenMarker {
                        token_index,
                        start: token.start,
                        end: token.end,
                        inner_tokens_start: token_index,
                    },
                ) {
                    issues.push(MarkerIssue {
                        id: marker.id.clone(),
                        start: previous.start,
                        end: previous.end,
                        unclosed: true,
                    });
                }
            }
            MarkerKind::Close => {
                if let Some(open) = pending.remove(&marker.id) {
                    spans.push(MarkerSpan {
                        id: marker.id.clone(),
                        text: String::new(),
                        open_start: open.start,
                        open_end: open.end,
                        inner_start: open.end,
                        inner_end: token.start,
                        close_start: token.start,
                        close_end: token.end,
                        offset: 0,
                        length: 0,
                    });
                    consumed[open.token_index] = true;
                    consumed[token_index] = true;
                    for index in open.inner_tokens_start..token_index {
                        if tokens[index].start >= open.end && tokens[index].end <= token.start {
                            consumed[index] = true;
                        }
                    }
                } else {
                    issues.push(MarkerIssue {
                        id: marker.id.clone(),
                        start: token.start,
                        end: token.end,
                        unclosed: false,
                    });
                }
            }
        }
    }
    for (id, open) in pending {
        issues.push(MarkerIssue {
            id,
            start: open.start,
            end: open.end,
            unclosed: true,
        });
    }
    spans.sort_by_key(|span| span.open_start);
    issues.sort_by_key(|issue| issue.start);
    let (plain, map) = plain_text_with_map(chars, tokens);
    for span in &mut spans {
        let start = map
            .get(span.inner_start)
            .copied()
            .unwrap_or(plain.len())
            .min(plain.len());
        let end = map
            .get(span.inner_end)
            .copied()
            .unwrap_or(start)
            .min(plain.len())
            .max(start);
        span.offset = start;
        span.length = end - start;
        span.text = plain[start..end].iter().collect();
    }
    (spans, issues, consumed)
}

fn is_marker_node(node: &Node) -> bool {
    leaf_of(&node.type_value) == "marker"
        && node.slots.contains_key("target")
        && node.slots.contains_key("text")
}

fn assign_annotation_ids(root: &mut Node) {
    let mut existing = BTreeSet::new();
    collect_ids(root, &mut existing);
    let mut claimed = BTreeSet::new();
    collect_non_marker_ids(root, &mut claimed);
    let mut next = 1usize;
    assign_ids_in_node(root, &mut existing, &mut claimed, &mut next);
}

fn collect_non_marker_ids(node: &Node, ids: &mut BTreeSet<String>) {
    if !is_marker_node(node) {
        if let Some(id) = &node.id {
            ids.insert(id.clone());
        }
    }
    for value in node.slots.values() {
        collect_non_marker_ids_in_value(value, ids);
    }
    for value in &node.content {
        collect_non_marker_ids_in_value(value, ids);
    }
}

fn collect_non_marker_ids_in_value(value: &Value, ids: &mut BTreeSet<String>) {
    match value {
        Value::Node(node) => collect_non_marker_ids(node, ids),
        Value::List(items) => {
            for item in items {
                collect_non_marker_ids_in_value(item, ids);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_non_marker_ids_in_value(item, ids);
            }
        }
        _ => {}
    }
}

fn collect_ids(node: &Node, ids: &mut BTreeSet<String>) {
    if let Some(id) = &node.id {
        ids.insert(id.clone());
    }
    for value in node.slots.values() {
        collect_ids_in_value(value, ids);
    }
    for value in &node.content {
        collect_ids_in_value(value, ids);
    }
}

fn collect_ids_in_value(value: &Value, ids: &mut BTreeSet<String>) {
    match value {
        Value::Node(node) => collect_ids(node, ids),
        Value::List(items) => {
            for item in items {
                collect_ids_in_value(item, ids);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_ids_in_value(item, ids);
            }
        }
        _ => {}
    }
}

fn assign_ids_in_node(
    node: &mut Node,
    existing: &mut BTreeSet<String>,
    claimed: &mut BTreeSet<String>,
    next: &mut usize,
) {
    let leaf = leaf_of(&node.type_value);
    if is_marker_node(node) {
        if let Some(id) = node.id.clone() {
            if claimed.contains(&id) {
                let mut suffix = 2usize;
                loop {
                    let candidate = format!("{id}-{suffix}");
                    suffix += 1;
                    if !claimed.contains(&candidate) && !existing.contains(&candidate) {
                        node.id = Some(candidate.clone());
                        claimed.insert(candidate.clone());
                        existing.insert(candidate);
                        break;
                    }
                }
            } else {
                claimed.insert(id);
            }
        }
    }
    let annotation_node =
        matches!(leaf, "entry" | "annotation") && node.slots.contains_key("parameters");
    if annotation_node && node.id.is_none() {
        loop {
            let candidate = format!("annotation-{}", *next);
            *next += 1;
            if existing.insert(candidate.clone()) {
                node.id = Some(candidate);
                break;
            }
        }
    }
    for value in node.slots.values_mut() {
        assign_ids_in_value(value, existing, claimed, next);
    }
    for value in &mut node.content {
        assign_ids_in_value(value, existing, claimed, next);
    }
}

fn assign_ids_in_value(
    value: &mut Value,
    existing: &mut BTreeSet<String>,
    claimed: &mut BTreeSet<String>,
    next: &mut usize,
) {
    match value {
        Value::Node(node) => assign_ids_in_node(node, existing, claimed, next),
        Value::List(items) => {
            for item in items {
                assign_ids_in_value(item, existing, claimed, next);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                assign_ids_in_value(item, existing, claimed, next);
            }
        }
        _ => {}
    }
}

// ---- reading the graph ----

fn find_first_type<'a>(node: &'a Node, leaf: &str, found: &mut Option<&'a Node>) {
    if found.is_some() {
        return;
    }
    if leaf_of(&node.type_value) == leaf && !module_of(&node.type_value).is_empty() {
        *found = Some(node);
        return;
    }
    for value in &node.content {
        find_first_type_in_value(value, leaf, found);
    }
    for value in node.slots.values() {
        find_first_type_in_value(value, leaf, found);
    }
}

fn find_first_type_in_value<'a>(value: &'a Value, leaf: &str, found: &mut Option<&'a Node>) {
    match value {
        Value::Node(node) => find_first_type(node, leaf, found),
        Value::List(items) => {
            for item in items {
                find_first_type_in_value(item, leaf, found);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                find_first_type_in_value(item, leaf, found);
            }
        }
        _ => {}
    }
}

fn slot_string(node: &Node, name: &str) -> Option<String> {
    node.slots.get(name).and_then(value_string)
}

fn slot_strings(node: &Node, name: &str) -> Vec<String> {
    node.slots.get(name).map(value_texts).unwrap_or_default()
}

fn number_text(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

fn value_string(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Reference(reference) => Some(format!("#{reference}")),
        Value::Number(number) => Some(number_text(*number)),
        Value::Temporal(temporal) => Some(temporal.render()),
        Value::Localized(map) => map.values().next().cloned(),
        _ => None,
    }
}

fn value_texts(value: &Value) -> Vec<String> {
    match value {
        Value::Text(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![trimmed.to_string()]
            }
        }
        Value::Number(number) => vec![number_text(*number)],
        Value::Temporal(temporal) => vec![temporal.render()],
        Value::Reference(reference) => vec![format!("#{reference}")],
        Value::List(items) => items.iter().flat_map(value_texts).collect(),
        Value::Localized(map) => map.values().cloned().collect(),
        Value::Map(map) => map.values().flat_map(value_texts).collect(),
        _ => Vec::new(),
    }
}

fn collect_registries(node: &Node, profile: &Profile, out: &mut Vec<Registry>) {
    if leaf_of(&node.type_value) == "registry"
        && (profile.is_annotation_module(&node.type_value)
            || node.type_value == "cham.registry"
            || node.type_value == "annotation.registry")
    {
        out.push(Registry {
            id: node.id.clone().or_else(|| slot_string(node, "id")),
            kinds: slot_strings(node, "kinds"),
            names: slot_strings(node, "names"),
            natures: slot_strings(node, "natures"),
        });
    }
    for value in &node.content {
        collect_registries_in_value(value, profile, out);
    }
    for value in node.slots.values() {
        collect_registries_in_value(value, profile, out);
    }
}

fn collect_registries_in_value(value: &Value, profile: &Profile, out: &mut Vec<Registry>) {
    match value {
        Value::Node(node) => collect_registries(node, profile, out),
        Value::List(items) => {
            for item in items {
                collect_registries_in_value(item, profile, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_registries_in_value(item, profile, out);
            }
        }
        _ => {}
    }
}

fn marker_id_from_node_id(id: Option<&str>) -> Option<String> {
    let rest = id?.strip_prefix('m')?;
    (!rest.is_empty() && rest.chars().all(|character| character.is_ascii_digit()))
        .then(|| rest.to_string())
}

fn collect_markers(node: &Node, profile: &Profile, out: &mut Vec<MarkerNode>) {
    if leaf_of(&node.type_value) == "marker"
        && (profile.is_annotation_module(&node.type_value)
            || node.type_value == "annotation.marker"
            || node.type_value == "cham.marker")
    {
        let id = slot_string(node, "target")
            .or_else(|| marker_id_from_node_id(node.id.as_deref()))
            .unwrap_or_default();
        let text = slot_string(node, "text").unwrap_or_else(|| content_text(&node.content));
        out.push(MarkerNode {
            id,
            text,
            node_id: node.id.clone(),
        });
    }
    for value in &node.content {
        collect_markers_in_value(value, profile, out);
    }
    for value in node.slots.values() {
        collect_markers_in_value(value, profile, out);
    }
}

fn collect_markers_in_value(value: &Value, profile: &Profile, out: &mut Vec<MarkerNode>) {
    match value {
        Value::Node(node) => collect_markers(node, profile, out),
        Value::List(items) => {
            for item in items {
                collect_markers_in_value(item, profile, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_markers_in_value(item, profile, out);
            }
        }
        _ => {}
    }
}

fn collect_annotations(node: &Node, path: &str, profile: &Profile, out: &mut Vec<Annotation>) {
    let leaf = leaf_of(&node.type_value);
    let annotation_node = matches!(leaf, "entry" | "annotation")
        || (node.slots.contains_key("kind")
            && !matches!(
                leaf,
                "reference" | "registry" | "frontmatter" | "hierarchy" | "section" | "marker"
            ));
    if annotation_node && profile.is_annotation_module(&node.type_value) {
        let target = node
            .slots
            .get("target")
            .and_then(value_string)
            .unwrap_or_default();
        let kind = slot_string(node, "kind").unwrap_or_default();
        let layer = slot_string(node, "layer");
        let overrides = node.slots.get("overrides").and_then(value_string);
        let parameters = node
            .slots
            .get("parameters")
            .map(value_texts)
            .unwrap_or_default();
        let text = slot_string(node, "text").unwrap_or_else(|| content_text(&node.content));
        let mut witnesses = node
            .slots
            .get("witnesses")
            .map(value_texts)
            .unwrap_or_default();
        if witnesses.is_empty() && kind == "collation" {
            if let Some(witness) = parameters.first() {
                witnesses.push(witness.clone());
            }
        }
        out.push(Annotation {
            path: path.to_string(),
            target,
            kind,
            layer,
            overrides,
            text,
            parameters,
            witnesses,
        });
    }
    for value in &node.content {
        collect_annotations_in_value(value, path, profile, out);
    }
    for (key, value) in &node.slots {
        collect_annotations_in_value(value, &format!("{path}.{key}"), profile, out);
    }
}

fn collect_annotations_in_value(
    value: &Value,
    path: &str,
    profile: &Profile,
    out: &mut Vec<Annotation>,
) {
    match value {
        Value::Node(node) => {
            let child = child_path(path, node);
            collect_annotations(node, &child, profile, out);
        }
        Value::List(items) => {
            for item in items {
                collect_annotations_in_value(item, path, profile, out);
            }
        }
        Value::Map(map) => {
            for (key, item) in map {
                collect_annotations_in_value(item, &format!("{path}.{key}"), profile, out);
            }
        }
        _ => {}
    }
}

fn content_text(content: &[Value]) -> String {
    content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ---- validation ----

struct ValidationContext<'a> {
    document: &'a Document,
    profile: Profile,
    registry_kinds: Vec<String>,
    registry_natures: Vec<String>,
    registry_names: BTreeSet<String>,
    marker_targets: BTreeSet<String>,
    hierarchy_levels: Vec<String>,
    custom_kinds: BTreeMap<String, Vec<String>>,
    custom_natures: BTreeMap<String, Vec<String>>,
}

fn collect_diagnostics(document: &Document, include_references: bool) -> Vec<Diagnostic> {
    let profile = Profile::detect(&document.vocabulary);
    let registries = registries(document);
    let registry_kinds: Vec<String> = registries
        .iter()
        .flat_map(|registry| registry.kinds.clone())
        .collect();
    let registry_natures: Vec<String> = registries
        .iter()
        .flat_map(|registry| registry.natures.clone())
        .collect();
    let registry_names: BTreeSet<String> = registries
        .iter()
        .flat_map(|registry| registry.names.clone())
        .collect();
    let mut marker_targets = BTreeSet::new();
    collect_marker_targets(&document.root, &profile, &mut marker_targets);
    let mut hierarchy_levels: Vec<String> = Vec::new();
    collect_declared_hierarchy(&document.root, &profile, &mut hierarchy_levels);
    if hierarchy_levels.is_empty() {
        hierarchy_levels = CHAM_HIERARCHY
            .iter()
            .map(|level| level.to_string())
            .collect();
    } else {
        for level in CHAM_HIERARCHY {
            if !hierarchy_levels.iter().any(|candidate| candidate == level) {
                hierarchy_levels.push(level.to_string());
            }
        }
    }
    let custom_kinds = crate::lml::profile_enums(&document.vocabulary, "kind");
    let custom_natures = crate::lml::profile_enums(&document.vocabulary, "nature");
    let context = ValidationContext {
        document,
        profile,
        registry_kinds,
        registry_natures,
        registry_names,
        marker_targets,
        hierarchy_levels,
        custom_kinds,
        custom_natures,
    };
    let mut diagnostics = Vec::new();
    validate_node(
        &document.root,
        "document",
        &context,
        include_references,
        &mut diagnostics,
    );
    diagnostics
}

fn collect_marker_targets(node: &Node, profile: &Profile, targets: &mut BTreeSet<String>) {
    if leaf_of(&node.type_value) == "marker"
        && (profile.is_annotation_module(&node.type_value)
            || node.type_value == "annotation.marker"
            || node.type_value == "cham.marker")
    {
        if let Some(target) =
            slot_string(node, "target").or_else(|| marker_id_from_node_id(node.id.as_deref()))
        {
            targets.insert(target);
        }
    }
    for value in &node.content {
        collect_marker_targets_in_value(value, profile, targets);
    }
    for value in node.slots.values() {
        collect_marker_targets_in_value(value, profile, targets);
    }
}

fn collect_marker_targets_in_value(
    value: &Value,
    profile: &Profile,
    targets: &mut BTreeSet<String>,
) {
    match value {
        Value::Node(node) => collect_marker_targets(node, profile, targets),
        Value::List(items) => {
            for item in items {
                collect_marker_targets_in_value(item, profile, targets);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_marker_targets_in_value(item, profile, targets);
            }
        }
        _ => {}
    }
}

fn collect_declared_hierarchy(node: &Node, profile: &Profile, out: &mut Vec<String>) {
    if leaf_of(&node.type_value) == "hierarchy"
        && (profile.is_annotation_module(&node.type_value)
            || node.type_value == "annotation.hierarchy")
    {
        let levels = slot_strings(node, "levels");
        for level in levels {
            if !out.contains(&level) {
                out.push(level);
            }
        }
    }
    for value in &node.content {
        collect_declared_hierarchy_in_value(value, profile, out);
    }
    for value in node.slots.values() {
        collect_declared_hierarchy_in_value(value, profile, out);
    }
}

fn collect_declared_hierarchy_in_value(value: &Value, profile: &Profile, out: &mut Vec<String>) {
    match value {
        Value::Node(node) => collect_declared_hierarchy(node, profile, out),
        Value::List(items) => {
            for item in items {
                collect_declared_hierarchy_in_value(item, profile, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_declared_hierarchy_in_value(item, profile, out);
            }
        }
        _ => {}
    }
}

/// A suggestion naming the nearest node identifier in the document for an
/// unresolved reference target (`SG-Ref-001`).
fn reference_suggestion(context: &ValidationContext<'_>, target: &str) -> Option<String> {
    let mut ids = BTreeSet::new();
    collect_ids(&context.document.root, &mut ids);
    nearest_candidate(target, ids.iter().map(String::as_str))
        .map(|nearest| format!("Use \"{nearest}\"."))
}

/// A suggestion naming the nearest marker of the text for an unresolved
/// bracket-entry target (`SG-Ref-001`).
fn marker_suggestion(context: &ValidationContext<'_>, target: &str) -> Option<String> {
    nearest_candidate(target, context.marker_targets.iter().map(String::as_str))
        .map(|nearest| format!("Use \"{nearest}\"."))
}

/// A suggestion naming the nearest permitted value of an enum-like set
/// (`SG-Unresolved-008`).
fn candidate_suggestion(value: &str, allowed: &[String]) -> Option<String> {
    nearest_candidate(value, allowed.iter().map(String::as_str))
        .map(|nearest| format!("Use \"{nearest}\"."))
}

/// A suggestion naming the nearest named entity of the annotation registry
/// (`SG-Unresolved-008`).
fn registry_suggestion(context: &ValidationContext<'_>, value: &str) -> Option<String> {
    nearest_candidate(value, context.registry_names.iter().map(String::as_str))
        .map(|nearest| format!("Use \"{nearest}\"."))
}

fn find_node_by_id<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    for value in &node.content {
        if let Some(found) = find_node_by_id_in_value(value, id) {
            return Some(found);
        }
    }
    for value in node.slots.values() {
        if let Some(found) = find_node_by_id_in_value(value, id) {
            return Some(found);
        }
    }
    None
}

fn find_node_by_id_in_value<'a>(value: &'a Value, id: &str) -> Option<&'a Node> {
    match value {
        Value::Node(node) => find_node_by_id(node, id),
        Value::List(items) => items
            .iter()
            .find_map(|item| find_node_by_id_in_value(item, id)),
        Value::Map(map) => map
            .values()
            .find_map(|item| find_node_by_id_in_value(item, id)),
        _ => None,
    }
}

fn contains_marker(node: &Node, profile: &Profile, marker_id: &str) -> bool {
    if leaf_of(&node.type_value) == "marker" && profile.is_annotation_module(&node.type_value) {
        if slot_string(node, "target").as_deref() == Some(marker_id) {
            return true;
        }
        let marker_node_id = format!("m{marker_id}");
        if node.id.as_deref() == Some(marker_node_id.as_str()) {
            return true;
        }
    }
    node.content
        .iter()
        .any(|value| contains_marker_in_value(value, profile, marker_id))
        || node
            .slots
            .values()
            .any(|value| contains_marker_in_value(value, profile, marker_id))
}

fn contains_marker_in_value(value: &Value, profile: &Profile, marker_id: &str) -> bool {
    match value {
        Value::Node(node) => contains_marker(node, profile, marker_id),
        Value::List(items) => items
            .iter()
            .any(|item| contains_marker_in_value(item, profile, marker_id)),
        Value::Map(map) => map
            .values()
            .any(|item| contains_marker_in_value(item, profile, marker_id)),
        _ => false,
    }
}

fn effective_kinds(context: &ValidationContext<'_>, node: &Node) -> Option<Vec<String>> {
    let custom = context.custom_kinds.get(&node.type_value).cloned();
    let registry = (!context.registry_kinds.is_empty()).then(|| context.registry_kinds.clone());
    let module = module_of(&node.type_value);
    let cham = (context.profile.cham_module.as_deref() == Some(module)).then(|| {
        CHAM_KINDS
            .iter()
            .map(|(kind, _)| kind.to_string())
            .collect::<Vec<_>>()
    });
    match (custom, registry, cham) {
        (Some(custom), Some(registry), _) => Some(
            custom
                .into_iter()
                .filter(|kind| registry.contains(kind))
                .collect(),
        ),
        (Some(custom), None, _) => Some(custom),
        (None, Some(registry), _) => Some(registry),
        (None, None, Some(cham)) => Some(cham),
        (None, None, None) => None,
    }
}

fn effective_natures(context: &ValidationContext<'_>, node: &Node) -> Option<Vec<String>> {
    let custom = context.custom_natures.get(&node.type_value).cloned();
    let registry = (!context.registry_natures.is_empty()).then(|| context.registry_natures.clone());
    let module = module_of(&node.type_value);
    let cham = (context.profile.cham_module.as_deref() == Some(module)
        || module == "annotation"
        || leaf_of(&node.type_value) == "annotation-section")
        .then(|| {
            CHAM_NATURES
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
        });
    match (custom, registry, cham) {
        (Some(custom), Some(registry), _) => Some(
            custom
                .into_iter()
                .filter(|nature| registry.contains(nature))
                .collect(),
        ),
        (Some(custom), None, _) => Some(custom),
        (None, Some(registry), _) => Some(registry),
        (None, None, Some(cham)) => Some(cham),
        (None, None, None) => None,
    }
}

fn validate_node(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    include_references: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let leaf = leaf_of(&node.type_value);
    let annotation_module = context.profile.is_annotation_module(&node.type_value)
        || context.custom_kinds.contains_key(&node.type_value)
        || context.custom_natures.contains_key(&node.type_value)
        || matches!(
            node.type_value.as_str(),
            "annotation.entry"
                | "annotation.marker"
                | "annotation.registry"
                | "annotation.hierarchy"
                | "annotation.section"
                | "annotation.annotation-section"
                | "annotation.reference"
                | "annotation.text"
                | "annotation.text-block"
        );
    if annotation_module {
        match leaf {
            "registry" => validate_registry_node(node, path, context, diagnostics),
            "annotation-section" | "section" => {
                validate_annotation_section(node, path, context, diagnostics)
            }
            "entry" | "annotation" => {
                validate_annotation_node(node, path, context, include_references, diagnostics)
            }
            "hierarchy" => validate_hierarchy_node(node, path, context, diagnostics),
            "frontmatter" => validate_frontmatter_node(node, path, context, diagnostics),
            "reference" if include_references => {
                validate_reference_node(node, path, context, diagnostics);
            }
            _ if context.custom_kinds.contains_key(&node.type_value)
                || context.custom_natures.contains_key(&node.type_value) =>
            {
                if node.slots.contains_key("nature") && !node.slots.contains_key("kind") {
                    validate_annotation_section(node, path, context, diagnostics);
                } else {
                    validate_annotation_node(node, path, context, include_references, diagnostics);
                }
            }
            _ => {}
        }
    }
    for value in &node.content {
        validate_node_in_value(value, path, context, include_references, diagnostics);
    }
    for (key, value) in &node.slots {
        validate_node_in_value(
            value,
            &format!("{path}.{key}"),
            context,
            include_references,
            diagnostics,
        );
    }
}

fn validate_node_in_value(
    value: &Value,
    path: &str,
    context: &ValidationContext<'_>,
    include_references: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(node) => {
            let child = child_path(path, node);
            validate_node(node, &child, context, include_references, diagnostics);
        }
        Value::List(items) => {
            for item in items {
                validate_node_in_value(item, path, context, include_references, diagnostics);
            }
        }
        Value::Map(map) => {
            for (key, item) in map {
                validate_node_in_value(
                    item,
                    &format!("{path}.{key}"),
                    context,
                    include_references,
                    diagnostics,
                );
            }
        }
        _ => {}
    }
}

fn profile_values_of_module(values: &BTreeMap<String, Vec<String>>, module: &str) -> Vec<String> {
    values
        .iter()
        .filter(|(type_value, _)| module_of(type_value) == module)
        .flat_map(|(_, values)| values.iter().cloned())
        .collect()
}

fn validate_registry_node(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let module = module_of(&node.type_value);
    let module_kinds = profile_values_of_module(&context.custom_kinds, module);
    let allowed_kinds: Vec<String> = if module_kinds.is_empty() {
        CHAM_KINDS
            .iter()
            .map(|(kind, _)| kind.to_string())
            .chain(
                context
                    .custom_kinds
                    .values()
                    .flat_map(|kinds| kinds.iter().cloned()),
            )
            .collect()
    } else {
        module_kinds
    };
    for kind in slot_strings(node, "kinds") {
        if !allowed_kinds.iter().any(|candidate| candidate == &kind) {
            diagnostics.push(Diagnostic {
                constraint: Some(format!("kind: enum({})", allowed_kinds.join(", "))),
                suggestion: candidate_suggestion(&kind, &allowed_kinds),
                code: "SG-Unresolved-008".to_string(),
                path: format!("{path}.kinds"),
                slot: Some("kinds".to_string()),
                value: Some(kind.clone()),
                message: format!(
                    "`{kind}` is not a kind of the annotation profile: {}",
                    allowed_kinds.join(", ")
                ),
                span: node.slot_span("kinds"),
            });
        }
    }
    let module_natures = profile_values_of_module(&context.custom_natures, module);
    let allowed_natures: Vec<String> = if module_natures.is_empty() {
        CHAM_NATURES
            .iter()
            .map(|nature| nature.to_string())
            .chain(
                context
                    .custom_natures
                    .values()
                    .flat_map(|natures| natures.iter().cloned()),
            )
            .collect()
    } else {
        module_natures
    };
    for nature in slot_strings(node, "natures") {
        if !allowed_natures.iter().any(|candidate| candidate == &nature) {
            diagnostics.push(Diagnostic {
                constraint: Some(format!("nature: enum({})", allowed_natures.join(", "))),
                suggestion: candidate_suggestion(&nature, &allowed_natures),
                code: "SG-Unresolved-008".to_string(),
                path: format!("{path}.natures"),
                slot: Some("natures".to_string()),
                value: Some(nature.clone()),
                message: format!(
                    "`{nature}` is not a nature of the annotation profile: {}",
                    allowed_natures.join(", ")
                ),
                span: node.slot_span("natures"),
            });
        }
    }
}

fn validate_annotation_section(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(nature) = slot_string(node, "nature") else {
        return;
    };
    let Some(allowed) = effective_natures(context, node) else {
        return;
    };
    if !allowed.iter().any(|candidate| candidate == &nature) {
        diagnostics.push(Diagnostic {
            constraint: Some(format!("nature: enum({})", allowed.join(", "))),
            suggestion: candidate_suggestion(&nature, &allowed),
            code: "SG-Unresolved-008".to_string(),
            path: format!("{path}.nature"),
            slot: Some("nature".to_string()),
            value: Some(nature.clone()),
            message: format!(
                "`{nature}` is not a nature of the annotation profile: {}",
                allowed.join(", ")
            ),
            span: node.slot_span("nature"),
        });
    }
}

fn validate_annotation_node(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    include_references: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let leaf = leaf_of(&node.type_value);
    let bracket_entry =
        matches!(leaf, "entry" | "annotation") && node.slots.contains_key("parameters");
    let kind = slot_string(node, "kind");
    if let Some(kind) = &kind {
        let check_kind = if bracket_entry || leaf == "entry" || !context.registry_kinds.is_empty() {
            // A typed annotation class with an enum validates its kind at
            // parse time as SG-Type-004; a registry narrows it further.
            effective_kinds(context, node)
        } else {
            context.custom_kinds.get(&node.type_value).cloned()
        };
        if let Some(allowed) = check_kind {
            if !allowed.iter().any(|candidate| candidate == kind) {
                diagnostics.push(Diagnostic {
                    constraint: Some(format!("kind: enum({})", allowed.join(", "))),
                    suggestion: candidate_suggestion(kind, &allowed),
                    code: "SG-Unresolved-008".to_string(),
                    path: format!("{path}.kind"),
                    slot: Some("kind".to_string()),
                    value: Some(kind.clone()),
                    message: format!(
                        "`{kind}` is not a kind of the annotation profile: {}",
                        allowed.join(", ")
                    ),
                    span: node.slot_span("kind"),
                });
            }
        }
    }
    if bracket_entry {
        if let Some(Value::Text(target)) = node.slots.get("target") {
            if !context.marker_targets.contains(target) {
                diagnostics.push(Diagnostic {
                    constraint: Some("target: a marker of the text".to_string()),
                    suggestion: marker_suggestion(context, target),
                    code: "SG-Ref-001".to_string(),
                    path: format!("{path}.target"),
                    slot: Some("target".to_string()),
                    value: Some(target.clone()),
                    message: format!(
                        "the annotation target `{target}` resolves to no marker of the text"
                    ),
                    span: node.slot_span("target"),
                });
            }
        }
    }
    validate_named_entities(
        node,
        path,
        context,
        kind.as_deref(),
        bracket_entry,
        diagnostics,
    );
    validate_witnesses(
        node,
        path,
        context,
        kind.as_deref(),
        bracket_entry,
        diagnostics,
    );
    if include_references {
        if let Some(target_value) = node.slots.get("target") {
            if !annotation_target_resolves(context, target_value) {
                let target = value_string(target_value).unwrap_or_default();
                let value = if target.starts_with('#') {
                    target.clone()
                } else {
                    format!("#{target}")
                };
                diagnostics.push(Diagnostic {
                    constraint: Some("target: a node identifier of the document".to_string()),
                    suggestion: reference_suggestion(context, &target),
                    code: "SG-Ref-001".to_string(),
                    path: format!("{path}.target"),
                    slot: Some("target".to_string()),
                    value: Some(value),
                    message: format!(
                        "the annotation target `{target}` resolves to no node of the document"
                    ),
                    span: node.slot_span("target"),
                });
            }
        }
        if let Some(overrides_value) = node.slots.get("overrides") {
            let overridden = match overrides_value {
                Value::Reference(id) => Some(id.clone()),
                Value::Text(text) => text.trim().strip_prefix('#').map(|id| id.to_string()),
                _ => None,
            };
            if let Some(overridden) = overridden {
                match find_node_by_id(&context.document.root, &overridden) {
                    None => diagnostics.push(Diagnostic {
                        constraint: Some(
                            "overrides: a node identifier of the document".to_string(),
                        ),
                        suggestion: reference_suggestion(context, &overridden),
                        code: "SG-Ref-001".to_string(),
                        path: format!("{path}.overrides"),
                        slot: Some("overrides".to_string()),
                        value: Some(format!("#{overridden}")),
                        message: format!(
                            "the overridden annotation `#{overridden}` resolves to no node of the document"
                        ),
                        span: node.slot_span("overrides"),
                    }),
                    Some(target) => {
                        if !matches!(leaf_of(&target.type_value), "annotation" | "entry") {
                            diagnostics.push(Diagnostic {
                                constraint: Some("overrides: an annotation".to_string()),
                                suggestion: None,
                                code: "SG-Ref-005".to_string(),
                                path: format!("{path}.overrides"),
                                slot: Some("overrides".to_string()),
                                value: Some(format!("#{overridden}")),
                                message: format!(
                                    "the overridden node `#{overridden}` is a `{}`, not an annotation",
                                    target.type_value
                                ),
                                span: node.slot_span("overrides"),
                            });
                        }
                    }
                }
            }
        }
    }
}

/// Whether a typed annotation target resolves: a node identifier, a marker
/// identifier (`m1` or `1`), or a hierarchy path (`piece#marker`).
fn annotation_target_resolves(context: &ValidationContext<'_>, value: &Value) -> bool {
    match value {
        Value::Reference(id) => {
            find_node_by_id(&context.document.root, id).is_some()
                || context.marker_targets.contains(id)
                || id
                    .strip_prefix('m')
                    .is_some_and(|marker| context.marker_targets.contains(marker))
                || resolve_hierarchy_path(context, id)
        }
        Value::Text(text) => {
            let trimmed = text.trim();
            let id = trimmed.strip_prefix('#').unwrap_or(trimmed);
            if id.is_empty() {
                return true;
            }
            find_node_by_id(&context.document.root, id).is_some()
                || context.marker_targets.contains(id)
                || id
                    .strip_prefix('m')
                    .is_some_and(|marker| context.marker_targets.contains(marker))
                || resolve_hierarchy_path(context, trimmed)
        }
        Value::Number(number) => context.marker_targets.contains(&number_text(*number)),
        Value::Nil => true,
        _ => true,
    }
}

/// The name values the annotation of `kind` carries: every bracket parameter
/// for a bracket entry (any of them may name the entity), and for a typed
/// annotation the slots named by the kind's parameters, its `name`/`names`
/// and `content` text.
fn named_entity_candidates(
    node: &Node,
    kind: &str,
    bracket_entry: bool,
) -> Vec<(String, Option<String>)> {
    let mut candidates = Vec::new();
    let mut add_value = |value: &Value, slot: &str| {
        for text in value_texts(value) {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                candidates.push((trimmed.to_string(), Some(slot.to_string())));
            }
        }
    };
    if bracket_entry {
        if let Some(value) = node.slots.get("parameters") {
            add_value(value, "parameters");
        }
        return candidates;
    }
    if let Some(value) = node.slots.get("parameters") {
        add_value(value, "parameters");
    }
    if let Some(parameters) = cham_kind_parameters(kind) {
        for parameter in parameters {
            if let Some(value) = node.slots.get(*parameter) {
                add_value(value, parameter);
            }
        }
    }
    for slot in ["name", "names", "speaker", "text"] {
        if let Some(value) = node.slots.get(slot) {
            add_value(value, slot);
        }
    }
    for value in &node.content {
        if let Value::Text(text) = value {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                candidates.push((trimmed.to_string(), None));
            }
        }
    }
    candidates
}

/// Check that a named-entity annotation names at least one entity the
/// registry declares (`SG-Unresolved-008`): all the parameters of the named
/// kinds are looked up, and any form the registry lists resolves the entity.
fn validate_named_entities(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    kind: Option<&str>,
    bracket_entry: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(kind) = kind else {
        return;
    };
    if !NAMED_KINDS.contains(&kind) || context.registry_names.is_empty() {
        return;
    }
    let candidates = named_entity_candidates(node, kind, bracket_entry);
    let Some((first, slot)) = candidates.first() else {
        return;
    };
    if candidates
        .iter()
        .any(|(candidate, _)| context.registry_names.contains(candidate))
    {
        return;
    }
    let slot = slot.clone().unwrap_or_else(|| "parameters".to_string());
    let names: Vec<&str> = context.registry_names.iter().map(String::as_str).collect();
    diagnostics.push(Diagnostic {
        constraint: Some(format!("name: registry({})", names.join(", "))),
        suggestion: registry_suggestion(context, first),
        code: "SG-Unresolved-008".to_string(),
        path: format!("{path}.{slot}"),
        slot: Some(slot.clone()),
        value: Some(first.clone()),
        message: format!(
            "the name `{first}` is not in the annotation registry: {}",
            names.join(", ")
        ),
        span: node.slot_span(&slot),
    });
}

/// Check the witnesses of a textual-criticism annotation against the
/// registry's named entities: the `witnesses` slot of a typed annotation and
/// the witness parameter of a `collation` entry (`SG-Unresolved-008`).
fn validate_witnesses(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    kind: Option<&str>,
    bracket_entry: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if context.registry_names.is_empty() {
        return;
    }
    if bracket_entry {
        if kind != Some("collation") {
            return;
        }
        let parameters = node
            .slots
            .get("parameters")
            .map(value_texts)
            .unwrap_or_default();
        if let Some(witness) = parameters.first() {
            if !context.registry_names.contains(witness) {
                let names: Vec<&str> = context.registry_names.iter().map(String::as_str).collect();
                diagnostics.push(Diagnostic {
                    constraint: Some(format!("name: registry({})", names.join(", "))),
                    suggestion: registry_suggestion(context, witness),
                    code: "SG-Unresolved-008".to_string(),
                    path: format!("{path}.parameters"),
                    slot: Some("parameters".to_string()),
                    value: Some(witness.clone()),
                    message: format!(
                        "the witness `{witness}` is not in the annotation registry: {}",
                        names.join(", ")
                    ),
                    span: node.slot_span("parameters"),
                });
            }
        }
        return;
    }
    for witness in node
        .slots
        .get("witnesses")
        .map(value_texts)
        .unwrap_or_default()
    {
        if !context.registry_names.contains(&witness) {
            let names: Vec<&str> = context.registry_names.iter().map(String::as_str).collect();
            diagnostics.push(Diagnostic {
                constraint: Some(format!("name: registry({})", names.join(", "))),
                suggestion: registry_suggestion(context, &witness),
                code: "SG-Unresolved-008".to_string(),
                path: format!("{path}.witnesses"),
                slot: Some("witnesses".to_string()),
                value: Some(witness.clone()),
                message: format!(
                    "the witness `{witness}` is not in the annotation registry: {}",
                    names.join(", ")
                ),
                span: node.slot_span("witnesses"),
            });
        }
    }
}

fn validate_hierarchy_node(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for level in slot_strings(node, "levels") {
        if !context
            .hierarchy_levels
            .iter()
            .any(|candidate| candidate == &level)
        {
            diagnostics.push(Diagnostic {
                constraint: Some(format!(
                    "level: enum({})",
                    context.hierarchy_levels.join(", ")
                )),
                suggestion: candidate_suggestion(&level, &context.hierarchy_levels),
                code: "SG-Unresolved-008".to_string(),
                path: format!("{path}.levels"),
                slot: Some("levels".to_string()),
                value: Some(level.clone()),
                message: format!(
                    "`{level}` is not a level of the annotation hierarchy: {}",
                    context.hierarchy_levels.join(", ")
                ),
                span: node.slot_span("levels"),
            });
        }
    }
}

fn validate_frontmatter_node(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for level in slot_strings(node, "hierarchy") {
        if !context
            .hierarchy_levels
            .iter()
            .any(|candidate| candidate == &level)
        {
            diagnostics.push(Diagnostic {
                constraint: Some(format!(
                    "level: enum({})",
                    context.hierarchy_levels.join(", ")
                )),
                suggestion: candidate_suggestion(&level, &context.hierarchy_levels),
                code: "SG-Unresolved-008".to_string(),
                path: format!("{path}.hierarchy"),
                slot: Some("hierarchy".to_string()),
                value: Some(level.clone()),
                message: format!(
                    "`{level}` is not a level of the annotation hierarchy: {}",
                    context.hierarchy_levels.join(", ")
                ),
                span: node.slot_span("hierarchy"),
            });
        }
    }
    if !context.registry_names.is_empty() {
        for contributor in slot_strings(node, "contributors") {
            if !context.registry_names.contains(&contributor) {
                let names: Vec<&str> = context.registry_names.iter().map(String::as_str).collect();
                diagnostics.push(Diagnostic {
                    constraint: Some(format!("name: registry({})", names.join(", "))),
                    suggestion: registry_suggestion(context, &contributor),
                    code: "SG-Unresolved-008".to_string(),
                    path: format!("{path}.contributors"),
                    slot: Some("contributors".to_string()),
                    value: Some(contributor.clone()),
                    message: format!(
                        "the name `{contributor}` is not in the annotation registry: {}",
                        names.join(", ")
                    ),
                    span: node.slot_span("contributors"),
                });
            }
        }
    }
}

fn validate_reference_node(
    node: &Node,
    path: &str,
    context: &ValidationContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(target_value) = node.slots.get("target") else {
        return;
    };
    let Some(target) = value_string(target_value) else {
        return;
    };
    let resolved = match target_value {
        Value::Reference(id) => {
            find_node_by_id(&context.document.root, id).is_some()
                || context.marker_targets.contains(id)
                || resolve_hierarchy_path(context, id)
        }
        _ => resolve_hierarchy_path(context, &target),
    };
    if !resolved {
        diagnostics.push(Diagnostic {
            constraint: Some("target: a node identifier or hierarchy path".to_string()),
            suggestion: reference_suggestion(context, &target),
            code: "SG-Ref-001".to_string(),
            path: format!("{path}.target"),
            slot: Some("target".to_string()),
            value: Some(target.clone()),
            message: format!(
                "the annotation reference `{target}` resolves to no target of the document"
            ),
            span: node.slot_span("target"),
        });
    }
}

fn find_descendant_by_id<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    for value in &node.content {
        if let Some(found) = find_node_by_id_in_value(value, id) {
            return Some(found);
        }
    }
    for value in node.slots.values() {
        if let Some(found) = find_node_by_id_in_value(value, id) {
            return Some(found);
        }
    }
    None
}

/// Resolve a reference target: the identifier of a node, a marker identifier,
/// a hierarchy path `piece#marker`, or a multi-level hierarchy path
/// `book#piece#part#marker` (Extension 8, *Registries and hierarchy*).
fn resolve_hierarchy_path(context: &ValidationContext<'_>, target: &str) -> bool {
    let trimmed = target.trim();
    let raw = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if raw.is_empty() {
        return false;
    }
    let segments: Vec<&str> = raw.split('#').collect();
    if segments.iter().any(|segment| segment.is_empty()) {
        return false;
    }
    if segments.len() == 1 {
        return find_node_by_id(&context.document.root, raw).is_some()
            || context.marker_targets.contains(raw)
            || raw
                .strip_prefix('m')
                .is_some_and(|marker| context.marker_targets.contains(marker));
    }
    let Some(mut node) = find_node_by_id(&context.document.root, segments[0]) else {
        return find_node_by_id(&context.document.root, raw).is_some();
    };
    for (index, segment) in segments.iter().enumerate().skip(1) {
        let last = index == segments.len() - 1;
        if last {
            return contains_marker(node, &context.profile, segment)
                || find_descendant_by_id(node, segment).is_some();
        }
        match find_descendant_by_id(node, segment) {
            Some(child) => node = child,
            None => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{parse_recovering, ParseOptions};

    fn parse(source: &str) -> crate::parser::ParseOutput {
        parse_recovering(source, &ParseOptions::default()).expect("the document recovers")
    }

    fn codes(diagnostics: &[Diagnostic]) -> Vec<&str> {
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect()
    }

    #[test]
    fn reads_an_annotation_entry_from_its_bracket_form() {
        let entry = Entry::parse("1|pron|學而|xué ér").expect("the entry reads");
        assert_eq!(entry.target, "1");
        assert_eq!(entry.kind, "pron");
        assert_eq!(entry.parameters, vec!["學而", "xué ér"]);
        assert_eq!(entry.text(), "學而 xué ér");
        assert_eq!(entry.parameter("reading"), Some("學而"));
        assert_eq!(entry.parameter("romanization"), Some("xué ér"));
        assert!(Entry::parse("type: ruby, annotation: とうきょう | 東京").is_none());
        assert!(Entry::parse("1 + 2").is_none());
        assert!(is_entry("{2|meaning|學習}"));
    }

    #[test]
    fn reads_marker_tokens_but_not_interpolations() {
        assert_eq!(
            parse_marker_token("1"),
            Some(MarkerToken {
                kind: MarkerKind::Open,
                id: "1".to_string()
            })
        );
        assert_eq!(
            parse_marker_token("/1"),
            Some(MarkerToken {
                kind: MarkerKind::Close,
                id: "1".to_string()
            })
        );
        assert!(parse_marker_token("title").is_none());
        assert!(parse_marker_token("1 + 1").is_none());
        assert!(is_marker_token("12"));
    }

    #[test]
    fn a_marker_span_keeps_the_text_it_delimits() {
        let blocks = read_text_blocks("子曰{1}學{/1}而時習之").expect("the markers pair");
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].markers.len(), 1);
        assert_eq!(blocks[0].markers[0].id, "1");
        assert_eq!(blocks[0].markers[0].text, "學");
        assert_eq!(blocks[0].plain, "子曰學而時習之");
    }

    #[test]
    fn an_unclosed_marker_is_sg_lex_006() {
        let blocks = read_text_blocks("子曰{1}學而時習之").expect_err("the marker is unclosed");
        let codes: Vec<&str> = blocks.iter().map(|d| d.code.as_str()).collect();
        assert_eq!(codes, vec!["SG-Lex-006"]);
        assert_eq!(blocks[0].value.as_deref(), Some("1"));
        assert!(blocks[0].message.contains("{1}"), "{}", blocks[0].message);
    }

    #[test]
    fn parsing_rewrites_markers_and_entries_into_annotation_nodes() {
        let source = "use annotation\nuse cham\n\n~~ 論語\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}而時習之，不亦說乎。\n\n{1|pron|學而|xué ér}\n{1|meaning|學習}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let piece = output
            .document
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "cham.piece" => Some(node),
                _ => None,
            })
            .expect("the piece is in the graph");
        let marker = piece
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "cham.marker" => Some(node),
                _ => None,
            })
            .expect("the marker becomes a node");
        assert_eq!(marker.id.as_deref(), Some("m1"));
        assert_eq!(marker.slots["target"], Value::Text("1".to_string()));
        assert_eq!(marker.slots["text"], Value::Text("學".to_string()));
        let entries: Vec<&Node> = piece
            .content
            .iter()
            .filter_map(|value| match value {
                Value::Node(node)
                    if node.type_value == "cham.annotation"
                        && node.slots.contains_key("parameters") =>
                {
                    Some(node.as_ref())
                }
                _ => None,
            })
            .collect();
        assert_eq!(entries.len(), 2, "{entries:?}");
        assert_eq!(entries[0].slots["target"], Value::Text("1".to_string()));
        assert_eq!(entries[0].slots["kind"], Value::Text("pron".to_string()));
        assert_eq!(
            entries[0].slots["parameters"],
            Value::List(vec![
                Value::Text("學而".to_string()),
                Value::Text("xué ér".to_string())
            ])
        );
        assert_eq!(entries[0].id.as_deref(), Some("annotation-1"));
        assert_eq!(entries[1].slots["kind"], Value::Text("meaning".to_string()));
        let annotations = annotations(&output.document);
        assert_eq!(annotations.len(), 2);
        assert_eq!(annotations[0].target, "1");
        assert_eq!(annotations[0].kind, "pron");
        let markers = markers(&output.document);
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].text, "學");
    }

    #[test]
    fn the_paragraph_text_around_a_marker_stays_text() {
        let source = "use cham\n\n子曰{1}學{/1}而時習之\n";
        let output = parse(source);
        let texts: Vec<&str> = output
            .document
            .root
            .content
            .iter()
            .filter_map(|value| match value {
                Value::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["子曰", "而時習之"]);
    }

    #[test]
    fn parsing_an_unclosed_marker_reports_sg_lex_006() {
        let output = parse("use cham\n\n子曰{1}學而時習之\n");
        assert!(
            output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Lex-006"),
            "{:?}",
            output.diagnostics
        );
    }

    #[test]
    fn an_unknown_kind_of_a_bracket_entry_is_sg_unresolved_008() {
        let output = parse("use cham\n\n{1}學{/1}\n\n{1|nosuchkind|學而}\n");
        assert!(
            output
                .diagnostics
                .iter()
                .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("nosuchkind")),
            "{:?}",
            output.diagnostics
        );
    }

    #[test]
    fn a_bracket_entry_whose_target_resolves_is_valid() {
        let output = parse("use cham\n\n{1}學{/1}\n\n{1|pron|學而|xué ér}\n");
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    }

    #[test]
    fn a_bracket_entry_whose_target_does_not_resolve_is_sg_ref_001() {
        let output = parse("use cham\n\n{1}學{/1}\n\n{2|meaning|學習}\n");
        assert!(
            output
                .diagnostics
                .iter()
                .any(|d| d.code == "SG-Ref-001" && d.value.as_deref() == Some("2")),
            "{:?}",
            output.diagnostics
        );
    }

    #[test]
    fn an_unknown_nature_of_an_annotation_section_is_sg_unresolved_008() {
        let source = "use cham\n\n{\ntype: cham.annotation-section\nnature: nosuchnature\n}\n";
        let output = parse(source);
        assert_eq!(
            codes(&output.diagnostics),
            vec!["SG-Unresolved-008"],
            "{:?}",
            output.diagnostics
        );
        assert_eq!(output.diagnostics[0].slot.as_deref(), Some("nature"));
    }

    #[test]
    fn a_known_nature_of_an_annotation_section_is_valid() {
        let source = "use cham\n\n{\ntype: cham.annotation-section\nnature: commentary\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    }

    #[test]
    fn a_registry_declares_its_kinds_and_natures_and_validates_them() {
        let valid = "use cham\n\n{\ntype: cham.registry\nkinds: [pron, meaning, person]\nnames: [孔子, 朱熹]\nnatures: [commentary]\n}\n";
        assert!(
            parse(valid).diagnostics.is_empty(),
            "{:?}",
            parse(valid).diagnostics
        );
        let invalid = "use cham\n\n{\ntype: cham.registry\nkinds: [pron, nosuchkind]\nnatures: [nosuchnature]\n}\n";
        let output = parse(invalid);
        let codes = codes(&output.diagnostics);
        assert_eq!(codes, vec!["SG-Unresolved-008", "SG-Unresolved-008"]);
        assert_eq!(output.diagnostics[0].value.as_deref(), Some("nosuchkind"));
        assert_eq!(output.diagnostics[1].value.as_deref(), Some("nosuchnature"));
    }

    #[test]
    fn a_registry_narrows_the_kinds_and_names_of_the_annotations() {
        let source = "use cham\n\n{\ntype: cham.registry\nkinds: [pron]\nnames: [孔子]\n}\n\n{1}學{/1}\n\n{1|meaning|學習}\n";
        let output = parse(source);
        assert!(
            output
                .diagnostics
                .iter()
                .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("meaning")),
            "{:?}",
            output.diagnostics
        );
        let source = "use cham\n\n{\ntype: cham.registry\nkinds: [pron, person]\nnames: [孔子]\n}\n\n{1}孔子{/1}\n\n{1|person|孟子|Mencius}\n";
        let output = parse(source);
        assert!(
            output
                .diagnostics
                .iter()
                .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("孟子")),
            "{:?}",
            output.diagnostics
        );
    }

    #[test]
    fn a_named_entity_in_the_registry_is_valid() {
        let source = "use cham\n\n{\ntype: cham.registry\nkinds: [pron, person]\nnames: [孔子]\n}\n\n{1}孔子{/1}\n\n{1|person|孔子|Confucius}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    }

    #[test]
    fn an_unresolved_typed_annotation_target_is_sg_ref_001_at_check() {
        let source = "use cham\n\n{\ntype: cham.annotation\ntarget: #missing\nkind: meaning\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == "SG-Ref-001" && d.slot.as_deref() == Some("target")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn a_typed_annotation_target_resolves_a_marker_by_its_base_identifier() {
        let source =
            "use cham\n\n{1}學{/1}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: meaning\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        assert!(validate(&output.document).is_empty());
    }

    #[test]
    fn an_override_preserves_the_overridden_annotation_and_resolves_it() {
        let source = "use cham\n\n{1}學{/1}\n\n{1|meaning|學習}\n\n{\ntype: cham.annotation\nid: annotation-1\ntarget: #m1\nkind: meaning\nlayer: commentator\n}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: meaning\nlayer: editor\noverrides: #annotation-1\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        assert!(validate(&output.document).is_empty());
        let annotations = annotations(&output.document);
        assert!(
            annotations
                .iter()
                .any(|annotation| annotation.overrides.as_deref() == Some("#annotation-1")),
            "{annotations:?}"
        );
        assert!(
            annotations
                .iter()
                .any(|annotation| annotation.path.ends_with("#annotation-1")),
            "the overridden annotation is preserved: {annotations:?}"
        );
    }

    #[test]
    fn an_override_of_no_annotation_is_sg_ref_001_at_check() {
        let source = "use cham\n\n{1}學{/1}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: meaning\noverrides: #annotation-404\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == "SG-Ref-001" && d.slot.as_deref() == Some("overrides")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn a_hierarchy_path_reference_resolves_the_piece_and_the_marker() {
        let source = "use cham\n\n~~ 學而\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}而時習之\n\n{\ntype: cham.reference\ntarget: \"xue-er#1\"\nkind: see-also\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        assert!(validate(&output.document).is_empty());
        let missing = "use cham\n\n~~ 學而\ntype: cham.piece\nid: xue-er\n\n{\ntype: cham.reference\ntarget: \"xue-er#2\"\nkind: see-also\n}\n";
        let output = parse(missing);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == "SG-Ref-001" && d.slot.as_deref() == Some("target")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn reads_frontmatter_hierarchy_and_registry() {
        let source = "use cham\n\n{\ntype: cham.frontmatter\nid: analects\ntitle: 論語\ncontributors: [孔子, 朱熹]\ndate: 前475\ngenre: classical\nsource: 四書章句集注\nhierarchy: [book, piece, part]\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let frontmatter = frontmatter(&output.document).expect("the frontmatter reads");
        assert_eq!(frontmatter.id.as_deref(), Some("analects"));
        assert_eq!(frontmatter.title.as_deref(), Some("論語"));
        assert_eq!(frontmatter.contributors, vec!["孔子", "朱熹"]);
        assert_eq!(frontmatter.date.as_deref(), Some("前475"));
        assert_eq!(frontmatter.genre.as_deref(), Some("classical"));
        assert_eq!(frontmatter.source.as_deref(), Some("四書章句集注"));
        assert_eq!(frontmatter.hierarchy, vec!["book", "piece", "part"]);
        assert_eq!(hierarchy(&output.document), vec!["book", "piece", "part"]);
    }

    #[test]
    fn a_frontmatter_hierarchy_level_outside_the_hierarchy_is_sg_unresolved_008() {
        let source = "use cham\n\n{\ntype: cham.frontmatter\nhierarchy: [book, chapter]\n}\n";
        let output = parse(source);
        assert!(
            output
                .diagnostics
                .iter()
                .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("chapter")),
            "{:?}",
            output.diagnostics
        );
    }

    #[test]
    fn reads_the_worked_example_and_resolves_its_target_and_reference() {
        let source = "use annotation\nuse cham\n\n~~ 論語\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}而時習之，不亦說乎。\n\n{1|pron|學而|xué ér}\n{1|meaning|學習}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: commentary\nlayer: commentator\noverrides: #annotation-1\n}\n\n{ type: cham.reference, target: \"xue-er#1\", kind: see-also | }\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }

    #[test]
    fn a_marker_span_reports_its_range_in_the_plain_text() {
        let blocks = read_text_blocks("子曰{1}學{/1}而時習之").expect("the markers pair");
        let marker = &blocks[0].markers[0];
        assert_eq!(marker.offset, 2);
        assert_eq!(marker.length, 1);
        assert_eq!(marker.text, "學");
        assert_eq!(blocks[0].plain, "子曰學而時習之");
    }

    #[test]
    fn nested_and_overlapping_markers_pair_by_identifier() {
        let blocks = read_text_blocks("{1}奈{2}若何{/2}{/1}").expect("both markers pair");
        assert_eq!(blocks[0].plain, "奈若何");
        let one = blocks[0]
            .markers
            .iter()
            .find(|marker| marker.id == "1")
            .expect("marker 1");
        let two = blocks[0]
            .markers
            .iter()
            .find(|marker| marker.id == "2")
            .expect("marker 2");
        assert_eq!(
            (one.offset, one.length, one.text.as_str()),
            (0, 3, "奈若何")
        );
        assert_eq!((two.offset, two.length, two.text.as_str()), (1, 2, "若何"));

        let blocks = read_text_blocks("{1}力拔{2}山兮{/1}氣蓋{/2}").expect("both markers pair");
        assert_eq!(blocks[0].plain, "力拔山兮氣蓋");
        let one = blocks[0]
            .markers
            .iter()
            .find(|marker| marker.id == "1")
            .expect("marker 1");
        let two = blocks[0]
            .markers
            .iter()
            .find(|marker| marker.id == "2")
            .expect("marker 2");
        assert_eq!(
            (one.offset, one.length, one.text.as_str()),
            (0, 4, "力拔山兮")
        );
        assert_eq!(
            (two.offset, two.length, two.text.as_str()),
            (2, 4, "山兮氣蓋")
        );

        let output = parse("use cham\n\n{1}奈{2}若何{/2}{/1}\n");
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let markers = markers(&output.document);
        assert_eq!(markers.len(), 2, "{markers:?}");
        let one = markers.iter().find(|marker| marker.id == "1").unwrap();
        let two = markers.iter().find(|marker| marker.id == "2").unwrap();
        assert_eq!(one.text, "奈若何");
        assert_eq!(two.text, "若何");
    }

    #[test]
    fn text_blocks_are_separated_by_blank_lines() {
        let blocks = read_text_blocks("子曰{1}學{/1}而時習之\n\n{1|pron|學而|xué ér}\n")
            .expect("the blocks read");
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].plain, "子曰學而時習之");
        assert_eq!(blocks[0].markers.len(), 1);
        assert_eq!(blocks[1].plain, "");
        assert_eq!(blocks[1].entries.len(), 1);
        assert_eq!(blocks[1].entries[0].kind, "pron");
    }

    #[test]
    fn the_base_annotation_model_keeps_the_kind_open() {
        let source = "use annotation\n\n{1}學{/1}\n\n{1|anything|學}\n\n{\ntype: annotation.entry\ntarget: #m1\nkind: anything\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }

    #[test]
    fn a_registry_named_entity_is_checked_for_every_named_kind_and_parameter() {
        // Every named kind is checked through its bracket parameters: the
        // first parameter of each entry names an entity of the registry.
        let valid = "use cham\n\n{\ntype: cham.registry\nnames: [孔子, 曲阜, 春秋, 前551, 論語]\n}\n\n{1}學{/1}\n\n{1|person|孔子|Confucius}\n{1|place|曲阜|Qufu}\n{1|event|春秋|Spring and Autumn}\n{1|date|前551|551 BCE}\n{1|allusion|論語|Analects}\n{1|speaker|孔子}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: person\ntext: 孔子\n}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: date\ntext: 前551\n}\n";
        let output = parse(valid);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);

        let invalid = "use cham\n\n{\ntype: cham.registry\nnames: [孔子]\n}\n\n{1}學{/1}\n\n{1|person|子思|Mencius}\n{1|place|趙國|Zhao}\n{1|event|未知|Unknown}\n{1|date|1900|1900}\n{1|allusion|無|None}\n{1|speaker|老子}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: person\ntext: 子思\n}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: date\ndate: 2020\n}\n";
        let output = parse(invalid);
        for value in ["子思", "趙國", "未知", "1900", "無", "老子", "2020"] {
            assert!(
                output
                    .diagnostics
                    .iter()
                    .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some(value)),
                "`{value}` is reported: {:?}",
                output.diagnostics
            );
        }
    }

    #[test]
    fn a_collation_witness_outside_the_registry_is_sg_unresolved_008() {
        let valid = "use cham\n\n{\ntype: cham.registry\nnames: [A, B]\n}\n\n{1}學{/1}\n\n{1|collation|A|學}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: collation\nwitnesses: [A, B]\n}\n";
        let output = parse(valid);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);

        let invalid = "use cham\n\n{\ntype: cham.registry\nnames: [A]\n}\n\n{1}學{/1}\n\n{1|collation|C|學}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: collation\nwitnesses: [D]\n}\n";
        let output = parse(invalid);
        for value in ["C", "D"] {
            assert!(
                output.diagnostics.iter().any(|d| {
                    d.code == "SG-Unresolved-008" && d.value.as_deref() == Some(value)
                }),
                "the witness `{value}` is reported: {:?}",
                output.diagnostics
            );
        }
    }

    #[test]
    fn a_layer_outside_the_cham_layers_is_reported() {
        let source = "use cham\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: meaning\nlayer: nosuchlayer\n}\n";
        let output = parse(source);
        assert!(
            output
                .diagnostics
                .iter()
                .any(|d| d.value.as_deref() == Some("nosuchlayer")),
            "{:?}",
            output.diagnostics
        );
    }

    #[test]
    fn an_override_of_a_node_that_is_not_an_annotation_is_sg_ref_005() {
        let source = "use cham\n\n~~ 論語\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: meaning\noverrides: #xue-er\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == "SG-Ref-005" && d.slot.as_deref() == Some("overrides")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn reads_annotation_text_blocks_markers_and_entries_from_typed_nodes() {
        let source = "use annotation\n\n{\ntype: annotation.text\n\n{\ntype: annotation.text-block\ntext: \"子曰學而時習之\"\n\n{ type: annotation.marker, id: m1 | 學 }\n{ type: annotation.entry, target: #m1, kind: pron | 學習 }\n}\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let nodes = markers(&output.document);
        assert_eq!(nodes.len(), 1, "{nodes:?}");
        assert_eq!(nodes[0].node_id.as_deref(), Some("m1"));
        assert_eq!(nodes[0].id, "1");
        assert_eq!(nodes[0].text, "學");
        let annotations = annotations(&output.document);
        assert_eq!(annotations.len(), 1, "{annotations:?}");
        assert_eq!(annotations[0].kind, "pron");
        assert_eq!(annotations[0].text, "學習");
    }

    #[test]
    fn a_multi_level_hierarchy_path_resolves_the_piece_and_marker() {
        let source = "use cham\n\n~~ 論語\ntype: cham.book\nid: analects\n\n~~~ 學而\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}\n\n{\ntype: cham.reference\ntarget: \"analects#xue-er#1\"\nkind: see-also\n}\n";
        let output = parse(source);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");

        let missing = "use cham\n\n~~ 論語\ntype: cham.book\nid: analects\n\n~~~ 學而\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}\n\n{\ntype: cham.reference\ntarget: \"analects#nope#1\"\nkind: see-also\n}\n";
        let output = parse(missing);
        assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
        let diagnostics = validate(&output.document);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == "SG-Ref-001" && d.slot.as_deref() == Some("target")),
            "{diagnostics:?}"
        );
    }
}

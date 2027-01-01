//! Section, figure, table and formula numbering, cross-reference labels and
//! the table of contents of the presentation projections
//! (selagraph/selagraph#70).
//!
//! Numbering is one pass over the graph in document order, computed before a
//! target renders, so a cross-reference and its target always agree and every
//! target renders the same numbers. The pass is driven by the document's
//! `output` directive:
//!
//! ```text
//! document {
//!   output {
//!     numbering { sections: true, figures: true, tables: true }
//!   }
//!   toc: true
//! }
//! ```
//!
//! A `numbering` declaration enables numbering; each field defaults to `true`
//! when the declaration omits it (`sections`, `figures`, `tables`,
//! `formulas`). A document that declares no numbering directive is not
//! numbered, so its projection stays the structural output it has always
//! been. `toc: true` — in the `document` group, on the `output` directive or
//! on a target's directive — emits a table of contents in the `html`, `text`,
//! `pdf` and `svg` projections.
//!
//! A cross-reference (`{ xref(#id) }` or a reference `#id` in content)
//! resolves to the target's label — `Clause 5.2`, `Figure 3`, `Table 2`,
//! `Formula 1` — or to the target's title when the reference names a slot
//! (`#id.title`). The label words are the target kinds' standard names.

use std::collections::{BTreeMap, HashMap};

use super::theme::Theme;
use crate::core::{Node, Value};

/// The kinds of graph node numbering counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetKind {
    Section,
    Figure,
    Table,
    Formula,
}

impl TargetKind {
    /// The word a cross-reference label uses for the kind: `Clause`,
    /// `Figure`, `Table`, `Formula`.
    pub(crate) fn word(self) -> &'static str {
        match self {
            TargetKind::Section => "Clause",
            TargetKind::Figure => "Figure",
            TargetKind::Table => "Table",
            TargetKind::Formula => "Formula",
        }
    }
}

/// Which kinds of node the document's `numbering` directive numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct NumberingConfig {
    pub sections: bool,
    pub figures: bool,
    pub tables: bool,
    pub formulas: bool,
}

impl NumberingConfig {
    /// Numbering off: the default of a document that declares no numbering
    /// directive.
    pub(crate) fn disabled() -> Self {
        NumberingConfig {
            sections: false,
            figures: false,
            tables: false,
            formulas: false,
        }
    }

    /// Numbering with every kind on: the default of a `numbering`
    /// declaration that omits its fields.
    pub(crate) fn all() -> Self {
        NumberingConfig {
            sections: true,
            figures: true,
            tables: true,
            formulas: true,
        }
    }
}

/// The numbering and table-of-contents options of one target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Presentation {
    pub numbering: NumberingConfig,
    pub toc: bool,
}

/// One numbered (or numberless) node of the graph.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    /// The kind of node the entry numbers.
    pub kind: TargetKind,
    /// The number (`1.2`, `3`), when numbering is on for the kind.
    pub number: Option<String>,
    /// The node's title, where it carries one.
    pub title: Option<String>,
    /// The node itself, to resolve a named slot (`#id.title`).
    pub node: Node,
}

impl Entry {
    /// The text of a named slot of the target: `title`, `id`, or any slot
    /// value rendered inline.
    pub(crate) fn slot_text(&self, slot: &str) -> Option<String> {
        match slot {
            "title" => self.title.clone(),
            "id" => self.node.id.clone(),
            other => self
                .node
                .slots
                .get(other)
                .map(super::value_inline)
                .filter(|text| !text.is_empty()),
        }
    }

    /// The caption of a table, figure or formula: `Table 2: Title`, or
    /// `Table 2` when the node has no title.
    pub(crate) fn caption(&self, word: &str, title: Option<&str>) -> String {
        match (
            self.number.as_deref(),
            title.filter(|title| !title.is_empty()),
        ) {
            (Some(number), Some(title)) => format!("{word} {number}: {title}"),
            (Some(number), None) => format!("{word} {number}"),
            (None, Some(title)) => format!("{word} {title}"),
            (None, None) => word.to_string(),
        }
    }
}

/// One entry of the table of contents: a titled section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TocEntry {
    /// The nesting level, `0` for the shallowest heading.
    pub level: usize,
    /// The entry text: the numbered title when numbered, else the title.
    pub label: String,
    /// The section's identifier, for a link.
    pub id: Option<String>,
}

/// The numbering pass over a graph: the number, kind and title of every
/// section, figure, table and formula, by node and by identifier, and the
/// table of contents of its sections.
#[derive(Debug, Default)]
pub(crate) struct Numbering {
    entries: HashMap<usize, Entry>,
    by_id: BTreeMap<String, Entry>,
    toc: Vec<TocEntry>,
}

impl Numbering {
    /// Walk the graph once in document order and number its sections,
    /// figures, tables and formulas according to `config`.
    pub(crate) fn compute(root: &Node, config: NumberingConfig) -> Numbering {
        let min_depth = min_section_depth(root).unwrap_or(2);
        let mut state = ComputeState {
            config,
            min_depth,
            counters: Vec::new(),
            figures: 0,
            tables: 0,
            formulas: 0,
            numbering: Numbering::default(),
        };
        state.walk(root);
        state.numbering
    }

    /// The entry of a node of the graph, by graph identity.
    pub(crate) fn entry(&self, node: &Node) -> Option<&Entry> {
        self.entries.get(&node_key(node))
    }

    /// The number of a node, when numbering is on for its kind.
    pub(crate) fn number(&self, node: &Node) -> Option<&str> {
        self.entry(node).and_then(|entry| entry.number.as_deref())
    }

    /// The heading text of a section: `1.2 Title` when numbered, else the
    /// title.
    pub(crate) fn heading_text(&self, node: &Node, title: &str) -> String {
        match self.number(node) {
            Some(number) if !title.is_empty() => format!("{number} {title}"),
            Some(number) => number.to_string(),
            None => title.to_string(),
        }
    }

    /// The table-of-contents entries of the document's sections.
    pub(crate) fn toc(&self) -> &[TocEntry] {
        &self.toc
    }

    /// The label of a cross-reference: the target's numbered label
    /// (`Clause 5.2`, `Table 2`, `Figure 3`, `Formula 1`), its title when the
    /// reference names a slot or the kind is not numbered, and the raw
    /// reference `#id` when the target is unknown.
    ///
    /// `style: short` gives the number alone (or the title when not
    /// numbered); a `locality` is appended in parentheses.
    pub(crate) fn reference_label(
        &self,
        reference: &str,
        slot: Option<&str>,
        locality: Option<&str>,
        style: Option<&str>,
    ) -> String {
        let (id, embedded_slot) = match self.by_id.get(reference) {
            Some(_) => (reference, None),
            None => match reference.split_once('.') {
                Some((id, slot)) => (id, Some(slot)),
                None => (reference, None),
            },
        };
        let slot = slot.or(embedded_slot);
        let text = match self.by_id.get(id) {
            Some(entry) => {
                if let Some(slot) = slot {
                    entry
                        .slot_text(slot)
                        .unwrap_or_else(|| format!("#{reference}"))
                } else if style == Some("short") {
                    entry
                        .number
                        .clone()
                        .or_else(|| entry.title.clone())
                        .unwrap_or_else(|| format!("#{id}"))
                } else {
                    match (&entry.number, entry.kind) {
                        (Some(number), kind) => format!("{} {number}", kind.word()),
                        (None, _) => entry
                            .title
                            .clone()
                            .filter(|title| !title.is_empty())
                            .unwrap_or_else(|| entry.kind.word().to_string()),
                    }
                }
            }
            None => format!("#{reference}"),
        };
        match locality
            .map(str::trim)
            .filter(|locality| !locality.is_empty())
        {
            Some(locality) => format!("{text} ({locality})"),
            None => text,
        }
    }
}

fn node_key(node: &Node) -> usize {
    node as *const Node as usize
}

struct ComputeState {
    config: NumberingConfig,
    min_depth: usize,
    counters: Vec<usize>,
    figures: usize,
    tables: usize,
    formulas: usize,
    numbering: Numbering,
}

impl ComputeState {
    fn walk(&mut self, node: &Node) {
        self.visit(node);
        for value in node.slots.values() {
            self.walk_value(value);
        }
        for value in &node.content {
            self.walk_value(value);
        }
    }

    fn walk_value(&mut self, value: &Value) {
        match value {
            Value::Node(child) => self.walk(child),
            Value::List(items) => {
                for item in items {
                    self.walk_value(item);
                }
            }
            Value::Map(map) => {
                for item in map.values() {
                    self.walk_value(item);
                }
            }
            _ => {}
        }
    }

    fn visit(&mut self, node: &Node) {
        let Some(kind) = classify(node) else {
            return;
        };
        let depth = section_depth(node);
        let number = match kind {
            TargetKind::Section => {
                let depth = depth.unwrap_or(self.min_depth);
                let level = depth
                    .saturating_sub(self.min_depth)
                    .min(self.counters.len());
                if self.counters.len() <= level {
                    self.counters.resize(level + 1, 0);
                }
                self.counters.truncate(level + 1);
                self.counters[level] += 1;
                self.config.sections.then(|| {
                    self.counters
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join(".")
                })
            }
            TargetKind::Figure => {
                self.figures += 1;
                self.config.figures.then(|| self.figures.to_string())
            }
            TargetKind::Table => {
                self.tables += 1;
                self.config.tables.then(|| self.tables.to_string())
            }
            TargetKind::Formula => {
                self.formulas += 1;
                self.config.formulas.then(|| self.formulas.to_string())
            }
        };
        let title = match kind {
            TargetKind::Figure => node_title(node).or_else(|| slot_text(node, "alt")),
            _ => node_title(node),
        };
        if kind == TargetKind::Section {
            if let Some(title) = title.clone() {
                let label = match &number {
                    Some(number) => format!("{number} {title}"),
                    None => title,
                };
                let depth = depth.unwrap_or(self.min_depth);
                self.numbering.toc.push(TocEntry {
                    level: depth.saturating_sub(self.min_depth),
                    label,
                    id: node.id.clone(),
                });
            }
        }
        let entry = Entry {
            kind,
            number,
            title,
            node: node.clone(),
        };
        self.numbering.entries.insert(node_key(node), entry.clone());
        if let Some(id) = &node.id {
            self.numbering.by_id.entry(id.clone()).or_insert(entry);
        }
    }
}

/// The kind of node numbering counts, if any.
pub(crate) fn classify(node: &Node) -> Option<TargetKind> {
    if node.slots.contains_key("depth") {
        return Some(TargetKind::Section);
    }
    let segment = super::type_segment(&node.type_value);
    if segment == "figure" {
        return Some(TargetKind::Figure);
    }
    if segment == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
    {
        return Some(TargetKind::Table);
    }
    if segment == "formula" {
        return Some(TargetKind::Formula);
    }
    None
}

/// The text of a node's `title` slot, where non-empty.
fn node_title(node: &Node) -> Option<String> {
    slot_text(node, "title")
}

fn slot_text(node: &Node, slot: &str) -> Option<String> {
    match node.slots.get(slot) {
        Some(Value::Text(text)) if !text.trim().is_empty() => Some(text.trim().to_string()),
        _ => None,
    }
}

fn section_depth(node: &Node) -> Option<usize> {
    match node.slots.get("depth") {
        Some(Value::Number(depth)) => Some((*depth as i64).max(0) as usize),
        _ => None,
    }
}

fn min_section_depth(root: &Node) -> Option<usize> {
    let mut minimum: Option<usize> = None;
    walk_nodes(root, &mut |node| {
        if let Some(depth) = section_depth(node) {
            minimum = Some(minimum.map_or(depth, |current| current.min(depth)));
        }
    });
    minimum
}

fn walk_nodes<'a>(node: &'a Node, visit: &mut impl FnMut(&'a Node)) {
    visit(node);
    for value in node.slots.values() {
        walk_value_nodes(value, visit);
    }
    for value in &node.content {
        walk_value_nodes(value, visit);
    }
}

fn walk_value_nodes<'a>(value: &'a Value, visit: &mut impl FnMut(&'a Node)) {
    match value {
        Value::Node(child) => walk_nodes(child, visit),
        Value::List(items) => {
            for item in items {
                walk_value_nodes(item, visit);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                walk_value_nodes(item, visit);
            }
        }
        _ => {}
    }
}

/// The numbering and table-of-contents options of `document` for `target`.
pub(crate) fn presentation(document: &crate::core::Document, target: &str) -> Presentation {
    let root = &document.root;
    let mut numbering = NumberingConfig::disabled();
    let mut declared = false;
    if let Some(value) = root.slots.get("numbering") {
        let directive = directive_from_value(value);
        if let Some(parsed) = parse_numbering_directive(&directive, NumberingConfig::all()) {
            numbering = parsed;
            declared = true;
        }
    }
    let mut toc = match root.slots.get("toc") {
        Some(Value::Boolean(flag)) => *flag,
        _ => false,
    };
    if let Some(output) = output_value(root) {
        let output = directive_from_value(output);
        if let Some(directive) = output.get("numbering") {
            if let Some(parsed) = parse_numbering_directive(directive, NumberingConfig::all()) {
                numbering = parsed;
                declared = true;
            }
        }
        if let Some(flag) = output.bool("toc") {
            toc = flag;
        }
        if let Some(target_directive) = output.get(target) {
            if let Some(directive) = target_directive.get("numbering") {
                let base = if declared {
                    numbering
                } else {
                    NumberingConfig::all()
                };
                if let Some(parsed) = parse_numbering_directive(directive, base) {
                    numbering = parsed;
                }
            }
            if let Some(flag) = target_directive.bool("toc") {
                toc = flag;
            }
        }
    }
    Presentation { numbering, toc }
}

/// Whether the document asks for the accessible SVG output
/// (`output { svg { accessible: true } }` or `a11y: true`).
///
/// The default SVG output keeps the historical bytes the conformance suite
/// pins; setting `accessible: true` adds the `role="img"`, `aria-labelledby`,
/// `lang` / `xml:lang` attributes and the `<title>` and `<desc>` elements the
/// WCAG 2.2 AA checks require.
pub(crate) fn svg_accessible(document: &crate::core::Document) -> bool {
    if let Some(output) = output_value(&document.root) {
        let output = directive_from_value(output);
        if let Some(svg) = output.get("svg") {
            return svg
                .bool("accessible")
                .or_else(|| svg.bool("a11y"))
                .unwrap_or(false);
        }
    }
    false
}

/// The `theme:` and `highlight:` options of the document's `output { html { … } }`
/// directive, where it declares them.
pub(crate) fn html_directive(document: &crate::core::Document) -> (Option<Theme>, Option<bool>) {
    let mut theme = None;
    let mut highlight = None;
    if let Some(output) = output_value(&document.root) {
        let output = directive_from_value(output);
        if let Some(html) = output.get("html") {
            if let Some(name) = html.text("theme") {
                theme = Theme::from_name(name);
            }
            highlight = html.bool("highlight");
        }
    }
    (theme, highlight)
}

/// A directive read from the document's `output` declaration: a boolean, a
/// text, or a group of directives.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Directive {
    Bool(bool),
    Text(String),
    Group(BTreeMap<String, Directive>),
}

impl Directive {
    fn get(&self, name: &str) -> Option<&Directive> {
        match self {
            Directive::Group(fields) => fields.get(name),
            _ => None,
        }
    }

    fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name) {
            Some(Directive::Bool(flag)) => Some(*flag),
            _ => None,
        }
    }

    fn text(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Some(Directive::Text(text)) => Some(text.as_str()),
            _ => None,
        }
    }
}

/// Read a directive from a graph value.
///
/// A block directive (`output { html { … } }`) is a node of fields; a
/// one-line group (`html { theme: dark, highlight: true }`) the parser leaves
/// as a flattened slot key (or content text) is parsed from its text, so the
/// one-line spelling of a directive reads the same as the block spelling.
fn directive_from_value(value: &Value) -> Directive {
    match value {
        Value::Boolean(flag) => Directive::Bool(*flag),
        Value::Text(text) => match parse_directive_text(text) {
            Some((name, fields)) => {
                let mut map = BTreeMap::new();
                merge_group(&mut map, name, fields);
                Directive::Group(map)
            }
            None => Directive::Text(text.clone()),
        },
        Value::Number(number) => Directive::Text(super::number_text(*number)),
        Value::Node(node) => {
            let mut map = BTreeMap::new();
            for (key, slot) in &node.slots {
                if let Some((name, fields)) = parse_flattened_slot(key, slot) {
                    merge_group(&mut map, name, fields);
                } else {
                    map.insert(key.clone(), directive_from_value(slot));
                }
            }
            for content in &node.content {
                match content {
                    Value::Text(text) => {
                        if let Some((name, fields)) = parse_directive_text(text) {
                            merge_group(&mut map, name, fields);
                        }
                    }
                    Value::Node(child) => {
                        map.insert(child.type_value.clone(), directive_from_value(content));
                    }
                    _ => {}
                }
            }
            Directive::Group(map)
        }
        Value::Map(map) => {
            let mut group = BTreeMap::new();
            for (key, slot) in map {
                if let Some((name, fields)) = parse_flattened_slot(key, slot) {
                    merge_group(&mut group, name, fields);
                } else {
                    group.insert(key.clone(), directive_from_value(slot));
                }
            }
            Directive::Group(group)
        }
        other => Directive::Text(super::value_inline(other)),
    }
}

fn merge_group(
    map: &mut BTreeMap<String, Directive>,
    name: String,
    fields: BTreeMap<String, Directive>,
) {
    match map.get_mut(&name) {
        Some(Directive::Group(existing)) => {
            for (key, value) in fields {
                existing.insert(key, value);
            }
        }
        _ => {
            map.insert(name, Directive::Group(fields));
        }
    }
}

/// A flattened one-line group slot (`"html { theme"` → `"dark, … }"`):
/// reassemble `name { first: value, … }` and parse it.
fn parse_flattened_slot(key: &str, value: &Value) -> Option<(String, BTreeMap<String, Directive>)> {
    if !key.contains('{') {
        return None;
    }
    let value_text = match value {
        Value::Text(text) => text.clone(),
        Value::Boolean(flag) => flag.to_string(),
        _ => return None,
    };
    parse_directive_text(&format!("{key}: {value_text}"))
}

/// Parse `name { field: value, … }` (one line, nested groups allowed) into
/// the group name and its fields.
fn parse_directive_text(text: &str) -> Option<(String, BTreeMap<String, Directive>)> {
    let chars: Vec<char> = text.trim().chars().collect();
    let open = chars.iter().position(|character| *character == '{')?;
    let name: String = chars[..open].iter().collect::<String>().trim().to_string();
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_alphanumeric() || matches!(character, '_' | '-'))
    {
        return None;
    }
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut close = None;
    for (offset, character) in chars[open..].iter().enumerate() {
        if let Some(active) = quote {
            if *character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(*character),
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(open + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let inner: String = chars[open + 1..close].iter().collect();
    let mut fields = BTreeMap::new();
    for piece in split_top_level(&inner) {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        if piece.contains('{') {
            if let Some((nested, nested_fields)) = parse_directive_text(piece) {
                merge_group(&mut fields, nested, nested_fields);
            }
            continue;
        }
        if let Some((key, value)) = split_key_value(piece) {
            fields.insert(key, parse_scalar(value));
        }
    }
    Some((name, fields))
}

/// Split a one-line directive body into fields at top-level commas and
/// line breaks, respecting nested braces and quotes.
fn split_top_level(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for character in text.chars() {
        if let Some(active) = quote {
            current.push(character);
            if character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                quote = Some(character);
                current.push(character);
            }
            '{' => {
                depth += 1;
                current.push(character);
            }
            '}' => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            ',' | '\n' if depth == 0 => pieces.push(std::mem::take(&mut current)),
            _ => current.push(character),
        }
    }
    pieces.push(current);
    pieces
}

fn split_key_value(piece: &str) -> Option<(String, &str)> {
    let mut quote: Option<char> = None;
    for (index, character) in piece.char_indices() {
        if let Some(active) = quote {
            if character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            ':' => {
                let key = piece[..index].trim();
                if key.is_empty()
                    || !key.chars().all(|character| {
                        character.is_alphanumeric() || matches!(character, '_' | '-')
                    })
                {
                    return None;
                }
                return Some((key.to_string(), piece[index + 1..].trim()));
            }
            _ => {}
        }
    }
    None
}

fn parse_scalar(value: &str) -> Directive {
    let value = value.trim();
    match value {
        "true" => Directive::Bool(true),
        "false" => Directive::Bool(false),
        quoted
            if quoted.len() >= 2
                && ((quoted.starts_with('"') && quoted.ends_with('"'))
                    || (quoted.starts_with('\'') && quoted.ends_with('\''))) =>
        {
            Directive::Text(quoted[1..quoted.len() - 1].to_string())
        }
        other => Directive::Text(other.to_string()),
    }
}

fn parse_numbering_directive(
    directive: &Directive,
    base: NumberingConfig,
) -> Option<NumberingConfig> {
    match directive {
        Directive::Bool(true) => Some(NumberingConfig::all()),
        Directive::Bool(false) => Some(NumberingConfig::disabled()),
        Directive::Group(fields) => {
            let mut config = base;
            for (key, value) in fields {
                if let Directive::Bool(flag) = value {
                    apply_numbering_flag(&mut config, key, *flag);
                }
            }
            Some(config)
        }
        Directive::Text(_) => None,
    }
}

fn apply_numbering_flag(config: &mut NumberingConfig, key: &str, flag: bool) {
    match key {
        "sections" => config.sections = flag,
        "figures" => config.figures = flag,
        "tables" => config.tables = flag,
        "formulas" => config.formulas = flag,
        _ => {}
    }
}

/// The `output` directive of the document, where it declares one.
fn output_value(root: &Node) -> Option<&Value> {
    if let Some(value @ Value::Node(_)) = root.slots.get("output") {
        return Some(value);
    }
    root.content
        .iter()
        .find(|value| matches!(value, Value::Node(child) if child.type_value == "output"))
}

/// The parts of a cross-reference placeholder node: the target identifier,
/// the named slot, the locality and the style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct XrefParts<'a> {
    pub target: &'a str,
    pub slot: Option<&'a str>,
    pub locality: Option<&'a str>,
    pub style: Option<&'a str>,
}

/// Read the parts of a cross-reference placeholder node, where the node is
/// one.
pub(crate) fn xref_parts(node: &Node) -> Option<XrefParts<'_>> {
    if super::type_segment(&node.type_value) != "xref" {
        return None;
    }
    let target = match node.slots.get("target") {
        Some(Value::Reference(id)) => id.as_str(),
        Some(Value::Text(id)) => id.as_str(),
        _ => return None,
    };
    let slot = match node.slots.get("slot") {
        Some(Value::Text(slot)) => Some(slot.as_str()),
        _ => None,
    };
    let locality = match node.slots.get("locality") {
        Some(Value::Text(locality)) => Some(locality.as_str()),
        _ => None,
    };
    let style = match node.slots.get("style") {
        Some(Value::Text(style)) => Some(style.as_str()),
        _ => None,
    };
    Some(XrefParts {
        target,
        slot,
        locality,
        style,
    })
}

/// The value a cross-reference evaluates to: a placeholder `xref` node
/// carrying the target identifier and its options, which the presentation
/// projections resolve with the numbering pass.
pub(crate) fn xref_value(
    target: &str,
    slot: Option<&str>,
    locality: Option<&str>,
    style: Option<&str>,
) -> Value {
    let mut slots = BTreeMap::new();
    slots.insert("target".to_string(), Value::Reference(target.to_string()));
    if let Some(slot) = slot {
        slots.insert("slot".to_string(), Value::Text(slot.to_string()));
    }
    if let Some(locality) = locality {
        slots.insert("locality".to_string(), Value::Text(locality.to_string()));
    }
    if let Some(style) = style {
        slots.insert("style".to_string(), Value::Text(style.to_string()));
    }
    let mut node = Node::new("xref");
    node.slots = slots;
    Value::Node(Box::new(node))
}

/// A piece of an inline text: literal text, or a cross-reference resolved to
/// the target's label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InlinePart {
    /// Literal text.
    Text(String),
    /// A cross-reference to `id`, with its resolved label.
    Reference { id: String, label: String },
}

/// The inline parts of a text, resolving any written cross-reference
/// (`{ xref(#id) }`, `{ #id }`, `{ #id.title }`) against the numbering pass.
///
/// An evaluated graph carries cross-references as `xref` nodes; this resolves
/// the same syntax when a text was not evaluated, so a projection of a parsed
/// document still resolves its references. A span that is not a reference to a
/// known node is kept verbatim.
pub(crate) fn inline_parts(text: &str, numbering: &Numbering) -> Vec<InlinePart> {
    if !text.contains('{') {
        return vec![InlinePart::Text(text.to_string())];
    }
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut literal = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character == '\\' && index + 1 < chars.len() {
            literal.push(character);
            literal.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if character != '{' {
            literal.push(character);
            index += 1;
            continue;
        }
        let Some(end) = matching_brace(&chars, index) else {
            literal.push(character);
            index += 1;
            continue;
        };
        let inner: String = chars[index + 1..end].iter().collect();
        if let Some((id, label)) = resolve_inline_reference(inner.trim(), numbering) {
            if !literal.is_empty() {
                parts.push(InlinePart::Text(std::mem::take(&mut literal)));
            }
            parts.push(InlinePart::Reference { id, label });
        } else {
            literal.extend(&chars[index..=end]);
        }
        index = end + 1;
    }
    if !literal.is_empty() || parts.is_empty() {
        parts.push(InlinePart::Text(literal));
    }
    parts
}

/// A text with its written cross-references replaced by their labels.
pub(crate) fn resolve_inline_text(text: &str, numbering: &Numbering) -> String {
    if !text.contains('{') {
        return text.to_string();
    }
    inline_parts(text, numbering)
        .into_iter()
        .map(|part| match part {
            InlinePart::Text(text) => text,
            InlinePart::Reference { label, .. } => label,
        })
        .collect()
}

fn matching_brace(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, character) in chars[start..].iter().enumerate() {
        match character {
            '{' => depth += 1,
            '}' => {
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

/// Resolve the expression of a brace span to `(id, label)` when it is a
/// cross-reference to a known node.
fn resolve_inline_reference(inner: &str, numbering: &Numbering) -> Option<(String, String)> {
    let expression = crate::eval::expr::parse(inner).ok()?;
    resolve_inline_expression(&expression, numbering)
}

fn resolve_inline_expression(
    expression: &crate::eval::expr::Expr,
    numbering: &Numbering,
) -> Option<(String, String)> {
    use crate::eval::expr::Expr;
    match expression {
        Expr::Reference(id) if numbering.by_id.contains_key(id) => {
            let label = numbering.reference_label(id, None, None, None);
            Some((id.clone(), label))
        }
        Expr::Step { target, name } => match target.as_ref() {
            Expr::Reference(id) if numbering.by_id.contains_key(id) => {
                let label = numbering.reference_label(id, Some(name), None, None);
                Some((id.clone(), label))
            }
            _ => None,
        },
        Expr::Call {
            callee,
            args,
            block: None,
        } => {
            let Expr::Name(name) = callee.as_ref() else {
                return None;
            };
            if name != "xref" {
                return None;
            }
            let target = args.iter().find(|argument| argument.name.is_none())?;
            let (id, slot) = match &target.value {
                Expr::Reference(id) => (id.clone(), None),
                Expr::Step { target, name } => match target.as_ref() {
                    Expr::Reference(id) => (id.clone(), Some(name.clone())),
                    _ => return None,
                },
                _ => return None,
            };
            if !numbering.by_id.contains_key(&id) {
                return None;
            }
            let mut locality = None;
            let mut style = None;
            for argument in args {
                let text = match &argument.value {
                    Expr::Text(text) => Some(text.clone()),
                    Expr::Name(name) => Some(name.clone()),
                    _ => None,
                };
                match argument.name.as_deref() {
                    Some("locality") => locality = text,
                    Some("style") => style = text,
                    _ => {}
                }
            }
            let label = numbering.reference_label(
                &id,
                slot.as_deref(),
                locality.as_deref(),
                style.as_deref(),
            );
            Some((id, label))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> crate::core::Document {
        crate::parser::parse(source).expect("the document parses")
    }

    #[test]
    fn numbering_is_off_without_a_directive() {
        let document = parse("~~ Scope\n\n~~~ Clause\n\nBody.\n");
        let presentation = presentation(&document, "html");
        assert!(!presentation.numbering.sections);
        assert!(!presentation.toc);
        let numbering = Numbering::compute(&document.root, presentation.numbering);
        assert_eq!(
            numbering
                .toc()
                .iter()
                .map(|entry| entry.label.as_str())
                .collect::<Vec<_>>(),
            vec!["Scope", "Clause"],
            "sections are listed by title without numbers"
        );
        assert_eq!(
            numbering.reference_label("scope-none", None, None, None),
            "#scope-none"
        );
    }

    #[test]
    fn sections_are_numbered_by_depth() {
        let document = parse(
            "document {\n  output {\n    numbering { sections: true }\n  }\n}\n\n~~ Scope\nid: s1\n\n~~~ Clause\nid: c1\n\n~~~~ Sub\nid: c2\n\n~~~ Clause two\nid: c3\n\n~~ Second\nid: s2\n",
        );
        let presentation = presentation(&document, "html");
        assert!(presentation.numbering.sections);
        assert!(
            presentation.numbering.figures,
            "declared fields default to on"
        );
        let numbering = Numbering::compute(&document.root, presentation.numbering);
        let labels: Vec<&str> = numbering
            .toc()
            .iter()
            .map(|entry| entry.label.as_str())
            .collect();
        assert_eq!(
            labels,
            vec![
                "1 Scope",
                "1.1 Clause",
                "1.1.1 Sub",
                "1.2 Clause two",
                "2 Second"
            ]
        );
        assert_eq!(
            numbering.reference_label("c2", None, None, None),
            "Clause 1.1.1"
        );
        assert_eq!(
            numbering.reference_label("s2", None, None, None),
            "Clause 2"
        );
        assert_eq!(
            numbering.reference_label("s2", Some("title"), None, None),
            "Second"
        );
        assert_eq!(
            numbering.reference_label("s2", None, None, Some("short")),
            "2"
        );
    }

    #[test]
    fn figures_tables_and_formulas_are_numbered_in_graph_order() {
        let document = parse(
            "document {\n  output {\n    numbering: true\n  }\n}\n\n~~ Scope\nid: scope\n\n{\ntype: table\nid: t1\ntitle: First\n\n| a |\n}\n\n{\ntype: figure\nid: f1\ntitle: Pic\nalt: A picture\n\n! a.png\n}\n\n{\ntype: table\nid: t2\n\n| b |\n}\n\n{ type: math.formula, id: eq1 | x = 1 }\n",
        );
        let presentation = presentation(&document, "html");
        let numbering = Numbering::compute(&document.root, presentation.numbering);
        assert_eq!(numbering.reference_label("t1", None, None, None), "Table 1");
        assert_eq!(numbering.reference_label("t2", None, None, None), "Table 2");
        assert_eq!(
            numbering.reference_label("f1", None, None, None),
            "Figure 1"
        );
        assert_eq!(
            numbering.reference_label("eq1", None, None, None),
            "Formula 1"
        );
        assert_eq!(
            numbering.reference_label("t1", Some("title"), None, None),
            "First"
        );
    }

    #[test]
    fn a_numbering_flag_can_be_turned_off() {
        let document = parse(
            "document {\n  output {\n    numbering { sections: false, tables: true }\n  }\n}\n\n~~ Scope\nid: scope\n\n{\ntype: table\nid: t1\n\n| a |\n}\n",
        );
        let presentation = presentation(&document, "html");
        assert!(!presentation.numbering.sections);
        assert!(presentation.numbering.tables);
        let numbering = Numbering::compute(&document.root, presentation.numbering);
        assert_eq!(
            numbering.reference_label("scope", None, None, None),
            "Scope"
        );
        assert_eq!(numbering.reference_label("t1", None, None, None), "Table 1");
    }

    #[test]
    fn toc_follows_the_document_output_and_target_directives() {
        let document = parse(
            "document {\n  toc: true\n  output {\n    html { toc: false }\n  }\n}\n\n~~ Scope\n\nBody.\n",
        );
        assert!(!presentation(&document, "html").toc);
        assert!(presentation(&document, "text").toc);
    }

    #[test]
    fn html_directive_reads_theme_and_highlight() {
        let document = parse(
            "document {\n  output {\n    html { theme: dark, highlight: true }\n  }\n}\n\n~~ Scope\n",
        );
        assert_eq!(html_directive(&document), (Some(Theme::Dark), Some(true)));
        let plain = parse("~~ Scope\n");
        assert_eq!(html_directive(&plain), (None, None));
    }

    #[test]
    fn a_target_level_numbering_directive_defaults_the_other_kinds_on() {
        let document = parse(
            "document {\n  output { html { numbering { sections: true } } }\n}\n\n~~ Scope\nid: scope\n\n{\ntype: table\nid: t1\n\n| a |\n}\n",
        );
        let presentation = presentation(&document, "html");
        assert!(presentation.numbering.sections);
        assert!(presentation.numbering.tables);
        assert!(presentation.numbering.figures);
        assert!(presentation.numbering.formulas);
        let numbering = Numbering::compute(&document.root, presentation.numbering);
        assert_eq!(
            numbering.reference_label("scope", None, None, None),
            "Clause 1"
        );
        assert_eq!(numbering.reference_label("t1", None, None, None), "Table 1");
    }

    #[test]
    fn a_one_line_html_directive_reads_its_theme_and_highlight() {
        let document = parse(
            "document {\n  output { html { theme: dark, highlight: true } }\n}\n\n~~ Scope\n",
        );
        assert_eq!(html_directive(&document), (Some(Theme::Dark), Some(true)));
    }

    #[test]
    fn a_one_line_numbering_directive_reads_its_fields() {
        let document = parse(
            "document {\n  output { numbering { sections: true, figures: true, tables: true } }\n  toc: true\n}\n\n~~ Scope\nid: scope\n\n{\ntype: table\nid: t1\n\n| a |\n}\n",
        );
        let presentation = presentation(&document, "html");
        assert!(presentation.numbering.sections);
        assert!(presentation.numbering.figures);
        assert!(presentation.numbering.tables);
        assert!(presentation.toc);
        let numbering = Numbering::compute(&document.root, presentation.numbering);
        assert_eq!(
            numbering.reference_label("scope", None, None, None),
            "Clause 1"
        );
        assert_eq!(numbering.reference_label("t1", None, None, None), "Table 1");
    }
}

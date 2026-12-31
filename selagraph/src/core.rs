//! The Selagraph model graph.
//!
//! A Selagraph document is a model graph (Selagraph Core 0, *The model
//! graph*): typed nodes — the text model, LutaML models and imported models —
//! joined by containment, slot, reference and relation edges. This crate holds
//! the graph the parser fills, the evaluator computes over and the projections
//! read. Nothing here parses, evaluates or projects: those are the
//! `selagraph-parser`, `selagraph-eval` and `selagraph-projections` crates.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::algebra::{Formula, Interval, Temporal, Version};
use crate::lml::Vocabulary;

/// A type value: a dotted name whose first segment names a model and whose
/// remaining segments name a class of that model (Core I, *Type values*).
pub type TypeValue = String;

/// A quantity: a number with a unit, an optional uncertainty and the
/// significant figures the literal carries (Core I, *Quantities and units*).
#[derive(Debug, Clone, PartialEq)]
pub struct Quantity {
    /// The numeric value.
    pub number: f64,
    /// The unit expression: `%`, `µg`, `m/s²`.
    pub unit: String,
    /// The uncertainty, in the same unit, where the literal states one.
    pub uncertainty: Option<f64>,
    /// The number of significant figures the literal carries, where known.
    pub significant_figures: Option<usize>,
}

impl Quantity {
    /// A quantity of `number` in `unit`.
    pub fn new(number: f64, unit: impl Into<String>) -> Self {
        Quantity {
            number,
            unit: unit.into(),
            uncertainty: None,
            significant_figures: None,
        }
    }

    /// The same quantity with an uncertainty, in the same unit.
    pub fn with_uncertainty(mut self, uncertainty: f64) -> Self {
        self.uncertainty = Some(uncertainty);
        self
    }

    /// The same quantity with `significant_figures` significant figures.
    pub fn with_significant_figures(mut self, significant_figures: usize) -> Self {
        self.significant_figures = Some(significant_figures);
        self
    }

    /// The canonical text of the quantity: `30 %`, `2.5 ± 0.1 µg`.
    pub fn render(&self) -> String {
        match self.uncertainty {
            Some(uncertainty) => format!(
                "{} ± {} {}",
                render_number(self.number),
                render_number(uncertainty),
                self.unit
            ),
            None => format!("{} {}", render_number(self.number), self.unit),
        }
    }
}

fn render_number(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// A source span: the byte offsets of a construct in the document source and
/// the one-based line and column of its start (the column counts Unicode
/// scalar values, as the parser's diagnostics do).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// The byte offset of the first byte of the span.
    pub start: usize,
    /// The byte offset one past the last byte of the span.
    pub end: usize,
    /// The one-based line of the start of the span.
    pub line: usize,
    /// The one-based column of the start of the span, in characters.
    pub column: usize,
}

impl Span {
    /// A span of the byte range `start..end` at `line` and `column`.
    pub fn new(start: usize, end: usize, line: usize, column: usize) -> Self {
        Span {
            start,
            end: end.max(start),
            line: line.max(1),
            column: column.max(1),
        }
    }

    /// The span of the byte range `start..end` of `source`, with its one-based
    /// line and character column computed from the text.
    pub fn from_offsets(source: &str, start: usize, end: usize) -> Self {
        let start = floor_boundary(source, start.min(source.len()));
        let end = floor_boundary(source, end.max(start).min(source.len()));
        let before = &source[..start];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        Span::new(start, end, line, column)
    }

    /// The span of the substring of `text` that starts `char_offset`
    /// characters into it and is `char_length` characters long, where `self`
    /// is `text`'s span. Returns `None` where the offsets are outside `text`.
    pub fn subspan(self, text: &str, char_offset: usize, char_length: usize) -> Option<Span> {
        let byte_start = text
            .char_indices()
            .nth(char_offset)
            .map(|(index, _)| index)
            .or_else(|| (char_offset == text.chars().count()).then_some(text.len()))?;
        let byte_end = if char_length == 0 {
            byte_start
        } else {
            text.char_indices()
                .nth(char_offset + char_length)
                .map(|(index, _)| index)
                .unwrap_or(text.len())
        };
        let prefix = &text[..byte_start];
        let newlines = prefix.matches('\n').count();
        let (line, column) = if newlines == 0 {
            (self.line, self.column + prefix.chars().count())
        } else {
            (
                self.line + newlines,
                prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1,
            )
        };
        Some(Span::new(
            self.start + byte_start,
            self.start + byte_end,
            line,
            column,
        ))
    }
}

fn floor_boundary(source: &str, mut index: usize) -> usize {
    while index > 0 && !source.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// A value of a slot (Extension 6, *Types and values*).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A text run.
    Text(String),
    /// A locale-neutral number.
    Number(f64),
    /// A quantity: a number with a unit (Core I, *Quantities and units*).
    Quantity(Quantity),
    /// A boolean.
    Boolean(bool),
    /// The absence of a value.
    Nil,
    /// A localized value: a map from locale tags to strings (Core I, *Locale
    /// and localized values*).
    Localized(BTreeMap<String, String>),
    /// A list of values, in list order.
    List(Vec<Value>),
    /// An ordered map of key-value entries.
    Map(BTreeMap<String, Value>),
    /// A reference to a node by identifier: `#id`, `#id.slot` or
    /// `#alias#anchor` (Core I, *References*).
    Reference(String),
    /// An expression value: the expression of `key: = expr` (Core I,
    /// *Expression values*), evaluated by the evaluator.
    Expression(String),
    /// A temporal value: a date, a time, a datetime or a duration (Core I,
    /// *Dates, times and intervals*; Extension 6, *Dates, intervals and
    /// eras*).
    Temporal(Box<Temporal>),
    /// An interval: a span between two temporal values (Extension 6, *An
    /// interval*).
    Interval(Box<Interval>),
    /// A version: a version string parsed under its scheme (Extension 6,
    /// *Versions*).
    Version(Box<Version>),
    /// A semantic formula value (Extension 6, *Formulas*).
    Formula(Box<Formula>),
    /// A nested node.
    Node(Box<Node>),
}

/// A node of the graph: a typed model instance carrying its slots and its
/// content.
///
/// The source metadata — the span of the construct, the span of its `type:`
/// value, the span of each slot value and the span of each content value —
/// records where the node was written. It is not part of the graph: node
/// equality ignores it.
#[derive(Debug, Clone)]
pub struct Node {
    /// The type value of the node.
    pub type_value: TypeValue,
    /// The identifier of the node, where it carries one.
    pub id: Option<String>,
    /// The locale of the node, where it declares one.
    pub locale: Option<String>,
    /// The scalar slots of the node, by slot name.
    pub slots: BTreeMap<String, Value>,
    /// The content of the node, in graph order.
    pub content: Vec<Value>,
    /// The source span of the node's construct, where it came from source.
    pub span: Option<Span>,
    /// The source span of the node's `type:` value, where it declares one.
    pub type_span: Option<Span>,
    /// The source span of each slot value, by slot name.
    pub slot_spans: BTreeMap<String, Span>,
    /// The source span of each content value, in content order.
    pub content_spans: Vec<Option<Span>>,
    /// The directory of the document that declares the node: the base a path
    /// the node names resolves against (Extension 2, *Inclusion and
    /// embedding*: a path is relative to the document that declares it).
    ///
    /// It is source metadata, not part of the graph: node equality ignores it.
    /// A node of the including document has no base of its own and resolves
    /// against the parse's base directory; a node spliced from an included
    /// document keeps the directory of the document that declared it.
    pub base: Option<PathBuf>,
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.type_value == other.type_value
            && self.id == other.id
            && self.locale == other.locale
            && self.slots == other.slots
            && self.content == other.content
    }
}

impl Node {
    /// A node of a type value with no identifier, no slots and no content.
    pub fn new(type_value: impl Into<TypeValue>) -> Self {
        Node {
            type_value: type_value.into(),
            id: None,
            locale: None,
            slots: BTreeMap::new(),
            content: Vec::new(),
            span: None,
            type_span: None,
            slot_spans: BTreeMap::new(),
            content_spans: Vec::new(),
            base: None,
        }
    }

    /// The directory of the document that declares the node, where the node
    /// came from another document ([`Node::base`]).
    pub fn base_dir(&self) -> Option<&std::path::Path> {
        self.base.as_deref()
    }

    /// The span of the node's construct, falling back to the `type:` value
    /// where the construct carries none.
    pub fn type_span_or_span(&self) -> Option<Span> {
        self.type_span.or(self.span)
    }

    /// The span of a slot's value, falling back to the node's span.
    pub fn slot_span(&self, slot: &str) -> Option<Span> {
        self.slot_spans.get(slot).copied().or(self.span)
    }

    /// The span of the `index`th content value, falling back to the node's
    /// span.
    pub fn content_span(&self, index: usize) -> Option<Span> {
        self.content_spans
            .get(index)
            .copied()
            .flatten()
            .or(self.span)
    }
}

/// The path of a child node from the path of its parent: `.#id` where the
/// child carries an identifier, `.type_value` otherwise.
///
/// This is the path form diagnostics name (`document.#clause-1`,
/// `document.iso-standard.section.scope`) and [`node_path`] reports for
/// `this.path` (Core II, *Introspection*): one path language for a node, its
/// diagnostics and its reports.
pub fn child_path(path: &str, child: &Node) -> String {
    match &child.id {
        Some(id) => format!("{path}.#{id}"),
        None => format!("{path}.{}", child.type_value),
    }
}

/// The path of a node from the document root: `document`, then `.#id` for a
/// node carrying an identifier and `.type_value` otherwise, and `.slot` for a
/// nested node held in a slot — the form [`crate::lml::validate`] reports.
///
/// Returns `None` when the node is not in the graph.
pub fn node_path(root: &Node, target: &Node) -> Option<String> {
    find_path_in_node(root, target, "document")
}

fn find_path_in_node(node: &Node, target: &Node, path: &str) -> Option<String> {
    if node == target {
        return Some(path.to_string());
    }
    for (slot, value) in &node.slots {
        let base = format!("{path}.{slot}");
        if let Some(found) = find_path_in_value(value, target, &base) {
            return Some(found);
        }
    }
    for value in &node.content {
        if let Some(found) = find_path_in_value(value, target, path) {
            return Some(found);
        }
    }
    None
}

fn find_path_in_value(value: &Value, target: &Node, base: &str) -> Option<String> {
    match value {
        Value::Node(node) => find_path_in_node(node, target, &child_path(base, node)),
        Value::List(items) => items
            .iter()
            .find_map(|item| find_path_in_value(item, target, base)),
        Value::Map(map) => map
            .values()
            .find_map(|item| find_path_in_value(item, target, base)),
        _ => None,
    }
}

/// The graph of a document: its root node and its vocabulary.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    /// The root node of the document.
    pub root: Node,
    /// The vocabulary the document's model imports loaded: its classes and
    /// slots, by type value.
    pub vocabulary: Vocabulary,
}

/// A diagnostic: a stable code, the path of the node, the slot, the value and
/// the constraint it names, a message, the first candidate that would satisfy
/// the constraint (Extension 5, *The fields of a diagnostic*; R3,
/// *Diagnostics catalogue*) and, where the source is known, the span of the
/// offending text.
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    /// The stable code of the diagnostic.
    pub code: String,
    /// The path of the node the diagnostic names.
    pub path: String,
    /// The slot the diagnostic names, where it names one.
    pub slot: Option<String>,
    /// The value the diagnostic names, where it names one.
    pub value: Option<String>,
    /// The constraint the value violates, where the diagnostic names one:
    /// the rule, the permitted value set, the pattern or the cardinality the
    /// model declares.
    pub constraint: Option<String>,
    /// The message.
    pub message: String,
    /// The first candidate that would satisfy the constraint, where one
    /// exists (Extension 5, *The fields of a diagnostic*).
    pub suggestion: Option<String>,
    /// The source span the diagnostic points at, where it carries one.
    pub span: Option<Span>,
}

impl Diagnostic {
    /// A diagnostic of `code` and `message` with no path, slot, value,
    /// constraint, suggestion or span.
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Diagnostic {
            code: code.into(),
            path: String::new(),
            slot: None,
            value: None,
            constraint: None,
            message: message.into(),
            suggestion: None,
            span: None,
        }
    }

    /// The same diagnostic carrying `constraint` where it carries none.
    pub fn with_constraint(mut self, constraint: impl Into<String>) -> Self {
        if self.constraint.is_none() {
            self.constraint = Some(constraint.into());
        }
        self
    }

    /// The same diagnostic carrying `suggestion` where it carries none.
    pub fn with_suggestion(mut self, suggestion: impl Into<String>) -> Self {
        if self.suggestion.is_none() {
            self.suggestion = Some(suggestion.into());
        }
        self
    }

    /// The same diagnostic carrying `constraint` where it carries none and
    /// `constraint` is present.
    pub fn with_constraint_option(mut self, constraint: Option<String>) -> Self {
        if self.constraint.is_none() && constraint.is_some() {
            self.constraint = constraint;
        }
        self
    }

    /// The same diagnostic carrying `suggestion` where it carries none and
    /// `suggestion` is present.
    pub fn with_suggestion_option(mut self, suggestion: Option<String>) -> Self {
        if self.suggestion.is_none() && suggestion.is_some() {
            self.suggestion = suggestion;
        }
        self
    }

    /// Set the constraint of the diagnostic where it names none.
    pub fn set_constraint(&mut self, constraint: impl Into<String>) {
        if self.constraint.is_none() {
            self.constraint = Some(constraint.into());
        }
    }

    /// Set the suggestion of the diagnostic where it carries none.
    pub fn set_suggestion(&mut self, suggestion: impl Into<String>) {
        if self.suggestion.is_none() {
            self.suggestion = Some(suggestion.into());
        }
    }

    /// The same diagnostic carrying `span` where it carries none.
    pub fn with_span(mut self, span: Option<Span>) -> Self {
        if self.span.is_none() {
            self.span = span;
        }
        self
    }

    /// Set the span of the diagnostic where it carries none.
    pub fn set_span(&mut self, span: Option<Span>) {
        if self.span.is_none() {
            self.span = span;
        }
    }
}

/// The candidate of `candidates` nearest to `value` by case-insensitive edit
/// distance: the first candidate that would satisfy a diagnostic's constraint
/// where one is close to the written value. An equal distance keeps the
/// earlier candidate.
pub fn nearest_candidate<'a>(
    value: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let written = value.trim().to_lowercase();
    let mut best: Option<(usize, &'a str)> = None;
    for candidate in candidates {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        let distance = edit_distance(&written, &trimmed.to_lowercase());
        if best.is_none_or(|(nearest, _)| distance < nearest) {
            best = Some((distance, trimmed));
        }
    }
    best.map(|(_, candidate)| candidate)
}

/// The Levenshtein edit distance between two strings, by characters.
fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0; right.len() + 1];
    for (i, left_char) in left.iter().enumerate() {
        current[0] = i + 1;
        for (j, right_char) in right.iter().enumerate() {
            let substitution = previous[j] + usize::from(left_char != right_char);
            let insertion = current[j] + 1;
            let deletion = previous[j + 1] + 1;
            current[j + 1] = substitution.min(insertion).min(deletion);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

/// A suggestion naming the candidates that would satisfy a constraint:
/// `Use "normative" or "informative".` (Extension 5, *The fields of a
/// diagnostic*).
pub fn use_candidates(candidates: &[&str]) -> String {
    match candidates {
        [] => "Use a permitted value.".to_string(),
        [only] => format!("Use \"{only}\"."),
        [first, second] => format!("Use \"{first}\" or \"{second}\"."),
        many => {
            let (last, rest) = many.split_last().expect("more than two candidates");
            let quoted: Vec<String> = rest.iter().map(|value| format!("\"{value}\"")).collect();
            format!("Use {} or \"{last}\".", quoted.join(", "))
        }
    }
}

/// Compare two graphs by graph equality and name every difference (Core II,
/// *Round trip*, *A loss report*).
///
/// The report names each difference by the path of the node, slot or content
/// value where the graphs differ: `document.#scope.title` for a slot,
/// `document.#scope.content[2]` for a content value, and the path of the node
/// itself (`document.#scope`) when a node is present on one side only. A node
/// carrying an identifier is named `.#id`, a node without one `.type-value`
/// (the paths of [`child_path`]); a repeated sibling of the same name is
/// indexed (`document.type-value[1]`). An equal graph has an empty report;
/// two graphs that are semantically equal but not equal (a normalized graph
/// against its authored graph) report their differences.
pub fn graph_differences(left: &Node, right: &Node) -> Vec<String> {
    let mut differences = Vec::new();
    diff_node(left, right, "document", &mut differences);
    differences
}

fn diff_node(left: &Node, right: &Node, path: &str, out: &mut Vec<String>) {
    if left.type_value != right.type_value {
        out.push(format!("{path}.type"));
    }
    if left.id != right.id {
        out.push(format!("{path}.id"));
    }
    if left.locale != right.locale {
        out.push(format!("{path}.locale"));
    }
    for (slot, left_value) in &left.slots {
        match right.slots.get(slot) {
            Some(right_value) => {
                diff_value(left_value, right_value, &format!("{path}.{slot}"), out)
            }
            None => out.push(format!("{path}.{slot}")),
        }
    }
    for slot in right.slots.keys() {
        if !left.slots.contains_key(slot) {
            out.push(format!("{path}.{slot}"));
        }
    }
    let length = left.content.len().max(right.content.len());
    for index in 0..length {
        match (left.content.get(index), right.content.get(index)) {
            (Some(Value::Node(left_node)), Some(Value::Node(right_node)))
                if left_node.type_value == right_node.type_value
                    && left_node.id == right_node.id =>
            {
                let child = indexed_child_path(path, &left.content, index, left_node);
                diff_node(left_node, right_node, &child, out);
            }
            (Some(left_value), Some(right_value)) => diff_value(
                left_value,
                right_value,
                &format!("{path}.content[{index}]"),
                out,
            ),
            _ => out.push(format!("{path}.content[{index}]")),
        }
    }
}

/// The path of a content node: the path of [`child_path`], plus `[n]` where
/// the node is the `n`th (zero-based) same-named sibling before it in the
/// content and `n` is greater than zero.
fn indexed_child_path(path: &str, content: &[Value], index: usize, node: &Node) -> String {
    let mut occurrence = 0usize;
    for value in content.iter().take(index) {
        if let Value::Node(sibling) = value {
            if sibling.type_value == node.type_value && sibling.id == node.id {
                occurrence += 1;
            }
        }
    }
    let base = child_path(path, node);
    if occurrence == 0 {
        base
    } else {
        format!("{base}[{occurrence}]")
    }
}

fn diff_value(left: &Value, right: &Value, path: &str, out: &mut Vec<String>) {
    if left == right {
        return;
    }
    match (left, right) {
        (Value::Node(left_node), Value::Node(right_node)) => {
            diff_node(left_node, right_node, path, out)
        }
        (Value::List(left_items), Value::List(right_items)) => {
            let length = left_items.len().max(right_items.len());
            for index in 0..length {
                match (left_items.get(index), right_items.get(index)) {
                    (Some(left_item), Some(right_item)) => {
                        diff_value(left_item, right_item, &format!("{path}[{index}]"), out)
                    }
                    _ => out.push(format!("{path}[{index}]")),
                }
            }
        }
        (Value::Map(left_map), Value::Map(right_map)) => diff_map(left_map, right_map, path, out),
        (Value::Localized(left_map), Value::Localized(right_map)) => {
            for (locale, value) in left_map {
                match right_map.get(locale) {
                    Some(right_value) if right_value == value => {}
                    _ => out.push(format!("{path}.{locale}")),
                }
            }
            for locale in right_map.keys() {
                if !left_map.contains_key(locale) {
                    out.push(format!("{path}.{locale}"));
                }
            }
        }
        _ => out.push(path.to_string()),
    }
}

fn diff_map(
    left: &BTreeMap<String, Value>,
    right: &BTreeMap<String, Value>,
    path: &str,
    out: &mut Vec<String>,
) {
    for (key, left_value) in left {
        match right.get(key) {
            Some(right_value) => diff_value(left_value, right_value, &format!("{path}.{key}"), out),
            None => out.push(format!("{path}.{key}")),
        }
    }
    for key in right.keys() {
        if !left.contains_key(key) {
            out.push(format!("{path}.{key}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_starts_empty() {
        let node = Node::new("iso-standard.section.scope");
        assert_eq!(node.type_value, "iso-standard.section.scope");
        assert_eq!(node.id, None);
        assert!(node.slots.is_empty());
        assert!(node.content.is_empty());
    }

    #[test]
    fn a_localized_value_is_a_map() {
        let mut title = BTreeMap::new();
        title.insert("en".to_string(), "Scope".to_string());
        let value = Value::Localized(title);
        assert_eq!(
            value,
            Value::Localized(BTreeMap::from([("en".to_string(), "Scope".to_string())]))
        );
    }

    #[test]
    fn a_node_path_names_its_type_or_identifier_from_the_root() {
        let mut root = Node::new("document");
        let mut scope = Node::new("iso-standard.section.scope");
        scope
            .slots
            .insert("title".to_string(), Value::Text("Scope".to_string()));
        let mut clause = Node::new("iso-standard.section.clause");
        clause.id = Some("clause-1".to_string());
        scope.content.push(Value::Node(Box::new(clause.clone())));
        root.content.push(Value::Node(Box::new(scope.clone())));
        assert_eq!(node_path(&root, &root).as_deref(), Some("document"));
        assert_eq!(
            node_path(&root, &scope).as_deref(),
            Some("document.iso-standard.section.scope")
        );
        assert_eq!(
            node_path(&root, &clause).as_deref(),
            Some("document.iso-standard.section.scope.#clause-1")
        );
        assert_eq!(
            child_path("document", &scope),
            "document.iso-standard.section.scope"
        );
        assert_eq!(child_path("document", &clause), "document.#clause-1");
        assert_eq!(node_path(&root, &Node::new("elsewhere")), None);
    }

    #[test]
    fn equal_graphs_have_no_differences() {
        let document = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n",
        )
        .expect("the document parses");
        assert!(graph_differences(&document.root, &document.root).is_empty());
        let again = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n",
        )
        .expect("the document parses");
        assert!(graph_differences(&document.root, &again.root).is_empty());
    }

    #[test]
    fn a_loss_report_names_every_difference_by_path() {
        let left = crate::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n\n{\ntype: note\n\nA.\n}\n",
        )
        .expect("the document parses");
        let right = crate::parser::parse(
            "~~ Scope 2\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n\n{\ntype: note\n\nA.\n}\n\n{\ntype: note\n\nB.\n}\n",
        )
        .expect("the document parses");
        let differences = graph_differences(&left.root, &right.root);
        assert!(
            differences.contains(&"document.#scope.title".to_string()),
            "{differences:?}"
        );
        assert!(
            differences.contains(&"document.#scope.content[2]".to_string()),
            "the added content node is named by its index: {differences:?}"
        );
        assert_eq!(differences.len(), 2, "{differences:?}");
    }

    #[test]
    fn a_repeated_sibling_is_indexed_in_the_report() {
        let left = crate::parser::parse("{\ntype: note\n\nA.\n}\n\n{\ntype: note\n\nA.\n}\n")
            .expect("the document parses");
        let right = crate::parser::parse("{\ntype: note\n\nA.\n}\n\n{\ntype: note\n\nB.\n}\n")
            .expect("the document parses");
        let differences = graph_differences(&left.root, &right.root);
        assert_eq!(
            differences,
            vec!["document.note[1].content[0]".to_string()],
            "{differences:?}"
        );
    }
}

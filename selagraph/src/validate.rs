//! Document-level validation (Extension 5, *The constraints checked*; R3,
//! *Diagnostics catalogue*).
//!
//! Beyond the class-slot checks of [`crate::lml::validate`] this pass checks
//! the constraints that range over the graph, its values and its text:
//!
//! * `SG-Lex-005` — a declaration line of an inline construct has no key, no
//!   colon, or an invalid key;
//! * `SG-Lex-007` — a triple-braced span `{{{` is opened and not closed;
//! * `SG-Lex-009` — a table row has a different number of cells from its
//!   header row;
//! * `SG-Ref-002` — a reference chain that follows a slot the model declares
//!   acyclic (Extension 1, *Constraints*) revisits a node;
//! * `SG-Ref-003` — two nodes carry the same identifier;
//! * `SG-Ref-004` — two attachments carry the same resource identifier (the
//!   resource groups are checked by `crate::surface::validate_surfaces`);
//! * `SG-Ref-005` — a reference names a node of a type the reference does not
//!   admit;
//! * `SG-Unresolved-007` — a CURIE names a prefix with no binding;
//! * `SG-Unresolved-009` — a language code or script code is not in its
//!   register.
//!
//! `SG-Ref-002` is emitted only where the model declares the traversed slot
//! acyclic (`acyclic: [slot, …]` in a profile class block; Extension 1,
//! *Constraints*; Extension 5, *The constraints checked*): a chain that
//! follows such a slot and revisits a node is reported, naming the repeated
//! node. A model that declares no acyclic slot admits every reference chain,
//! including a legitimate bidirectional one (Core II, *References and
//! back-references*; Extension 9, *Terminology*).
//!
//! A value that fails a check is preserved as authored: no diagnostic removes
//! content (Extension 5, *Validation*).

use std::collections::{BTreeMap, BTreeSet};

use crate::core::{child_path, nearest_candidate, Diagnostic, Document, Node, Span, Value};
use crate::lml::slot_class_type;
use crate::registers;

/// Run every document-level validation pass over `document`, appending the
/// diagnostics to `diagnostics` in document order.
pub fn validate(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    let mut validator = Validator {
        document,
        diagnostics,
        identifiers: BTreeMap::new(),
        resources: BTreeMap::new(),
        prefixes: collect_prefixes(document),
    };
    validator.node(&document.root, "document");
    check_acyclic_references(document, diagnostics);
}

/// A node of the document graph with its path, for the acyclic reference
/// check.
struct AcyclicNode<'a> {
    path: String,
    node: &'a Node,
}

/// The colours of the depth-first search over the acyclic reference edges.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AcyclicColor {
    White,
    Gray,
    Black,
}

/// Report every reference chain that follows a slot the model declares acyclic
/// (Extension 1, *Constraints*) and revisits a node (`SG-Ref-002`, Extension 5,
/// *The constraints checked*; R3).
///
/// The graph is walked in document order and the edges are the reference
/// values of the acyclic slots of the node's class: the class's `acyclic`
/// declaration, inherited along the profile class parent chain and the model
/// superclass chain. A depth-first search over those edges finds every back
/// edge to a node on the current chain; the diagnostic names the repeated
/// node. A model that declares no acyclic slot has no edges and admits every
/// chain, including a bidirectional one.
fn check_acyclic_references(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    // Most documents load models that declare no acyclic slot: no edge
    // exists, so the pass has nothing to check.
    let declares_acyclic = document.vocabulary.modules.values().any(|module| {
        module
            .classes
            .values()
            .any(|class| !class.acyclic.is_empty())
            || module
                .profiles
                .iter()
                .flat_map(|profile| profile.classes.iter())
                .any(|class| {
                    class
                        .acyclic
                        .as_ref()
                        .is_some_and(|slots| !slots.is_empty())
                })
    });
    if !declares_acyclic {
        return;
    }
    let mut nodes: Vec<AcyclicNode> = Vec::new();
    collect_acyclic_nodes(&document.root, "document", &mut nodes);
    let mut by_id: BTreeMap<String, usize> = BTreeMap::new();
    for (index, entry) in nodes.iter().enumerate() {
        if let Some(id) = &entry.node.id {
            by_id.entry(id.clone()).or_insert(index);
        }
    }
    let mut edges: Vec<Vec<(String, usize)>> = Vec::with_capacity(nodes.len());
    for entry in &nodes {
        let mut out = Vec::new();
        let mut seen: BTreeSet<(String, usize)> = BTreeSet::new();
        for slot in document
            .vocabulary
            .class_acyclic_slots(&entry.node.type_value)
        {
            let Some(value) = entry.node.slots.get(&slot) else {
                continue;
            };
            for reference in reference_values(value) {
                if reference.contains('#') {
                    // A cross-document reference `#alias#anchor` resolves
                    // through the collection, not the document graph.
                    continue;
                }
                let id = reference.split('.').next().unwrap_or(reference.as_str());
                let Some(&target) = by_id.get(id) else {
                    continue;
                };
                if seen.insert((slot.clone(), target)) {
                    out.push((slot.clone(), target));
                }
            }
        }
        edges.push(out);
    }
    let mut color = vec![AcyclicColor::White; nodes.len()];
    for start in 0..nodes.len() {
        if color[start] == AcyclicColor::White {
            visit_acyclic(start, &nodes, &edges, &mut color, diagnostics);
        }
    }
}

fn visit_acyclic(
    index: usize,
    nodes: &[AcyclicNode],
    edges: &[Vec<(String, usize)>],
    color: &mut [AcyclicColor],
    diagnostics: &mut Vec<Diagnostic>,
) {
    color[index] = AcyclicColor::Gray;
    for (slot, target) in &edges[index] {
        match color[*target] {
            AcyclicColor::White => visit_acyclic(*target, nodes, edges, color, diagnostics),
            AcyclicColor::Gray => {
                let from = &nodes[index];
                let repeated = &nodes[*target];
                let repeated_id = repeated.node.id.as_deref().unwrap_or(&repeated.path);
                diagnostics.push(Diagnostic {
                    constraint: Some(format!("{slot}: acyclic in {}", from.node.type_value)),
                    suggestion: Some(format!(
                        "Break the cycle at the node `{}`.",
                        repeated.path
                    )),
                    code: "SG-Ref-002".to_string(),
                    path: from.path.clone(),
                    slot: Some(slot.clone()),
                    value: Some(format!("#{repeated_id}")),
                    message: format!(
                        "the reference chain through the acyclic slot `{slot}` revisits the node `{}`; the model declares `{slot}` acyclic",
                        repeated.path
                    ),
                    span: from.node.slot_span(slot).or(from.node.span),
                });
            }
            AcyclicColor::Black => {}
        }
    }
    color[index] = AcyclicColor::Black;
}

/// Index every node of the graph with its path (the paths
/// [`crate::lml::validate`] and [`Validator`] report) in document order.
fn collect_acyclic_nodes<'a>(node: &'a Node, path: &str, nodes: &mut Vec<AcyclicNode<'a>>) {
    nodes.push(AcyclicNode {
        path: path.to_string(),
        node,
    });
    for value in &node.content {
        if let Value::Node(child) = value {
            collect_acyclic_nodes(child, &child_path(path, child), nodes);
        }
    }
    for (name, value) in &node.slots {
        let slot_path = format!("{path}.{name}");
        collect_acyclic_nodes_in_value(value, &slot_path, nodes);
    }
}

fn collect_acyclic_nodes_in_value<'a>(
    value: &'a Value,
    path: &str,
    nodes: &mut Vec<AcyclicNode<'a>>,
) {
    match value {
        Value::Node(child) => {
            collect_acyclic_nodes(child, &child_path(path, child), nodes);
        }
        Value::List(items) => {
            for item in items {
                collect_acyclic_nodes_in_value(item, path, nodes);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_acyclic_nodes_in_value(item, path, nodes);
            }
        }
        _ => {}
    }
}

/// The state of one validation pass: the graph, the diagnostics collected and
/// the identifier, resource and prefix registries the graph declares.
struct Validator<'a> {
    document: &'a Document,
    diagnostics: &'a mut Vec<Diagnostic>,
    identifiers: BTreeMap<String, String>,
    resources: BTreeMap<String, String>,
    prefixes: BTreeSet<String>,
}

impl Validator<'_> {
    fn node(&mut self, node: &Node, path: &str) {
        self.node_with_parent(node, path, None);
    }

    /// Visit a node; `parent_id` is the identifier of the node that holds this
    /// one in a slot. A slot-held group that restates its parent's identifier
    /// (`collection { id: specs }` inside the collection node `id: specs`) is
    /// a component of the parent, not a second node carrying the identifier.
    fn node_with_parent(&mut self, node: &Node, path: &str, parent_id: Option<&str>) {
        let alias_of_parent = node.id.is_some() && node.id.as_deref() == parent_id;
        if alias_of_parent {
            // The identifier belongs to the parent node; keep the first
            // registration and do not report a duplicate.
        } else {
            self.check_identifier(node, path);
        }
        self.check_resource(node, path);
        if let Some(locale) = &node.locale {
            self.check_locale_code(
                locale,
                "locale",
                path,
                node.slot_span("locale").or(node.span),
            );
        }
        for (name, value) in &node.slots {
            let slot_path = format!("{path}.{name}");
            self.slot_value(node, &slot_path, name, node.slot_span(name), value);
        }
        self.check_class_slots(node, path);

        let leaf = type_leaf(node);
        if leaf == "table" && !node.slots.contains_key("format") {
            self.check_table_rows(node, path);
        }
        let code_like = matches!(leaf, "code" | "verbatim" | "raw" | "pseudocode");
        let data_block = node.slots.contains_key("format");
        for (index, value) in node.content.iter().enumerate() {
            if let Value::Text(text) = value {
                let span = node
                    .content_spans
                    .get(index)
                    .copied()
                    .flatten()
                    .or(node.span);
                if code_like {
                    self.check_triple_braces(text, span, path);
                } else if !data_block {
                    self.check_inline_constructs(text, span, path);
                }
            }
        }
        for value in &node.content {
            if let Value::Node(child) = value {
                let child_path = child_path(path, child);
                self.node(child, &child_path);
            }
        }
    }

    /// Check a value held by the slot `name` of a node at `path`: the
    /// slot-level checks of its text values, the locales of a localized
    /// value, and recursion into nested nodes, lists and maps.
    fn slot_value(
        &mut self,
        node: &Node,
        path: &str,
        name: &str,
        span: Option<Span>,
        value: &Value,
    ) {
        match value {
            Value::Text(text) => {
                if name != "prefixes" && type_leaf(node) != "prefixes" {
                    self.check_curie(text, name, path, span);
                }
                self.check_slot_text(text, name, path, span);
            }
            Value::Localized(map) => {
                for locale in map.keys() {
                    self.check_locale_code(locale, name, path, span);
                }
            }
            Value::List(items) => {
                for item in items {
                    self.slot_value(node, path, name, span, item);
                }
            }
            Value::Map(map) => {
                for item in map.values() {
                    self.slot_value(node, path, name, span, item);
                }
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                self.node_with_parent(child, &child_path, node.id.as_deref());
            }
            Value::Number(_)
            | Value::Quantity(_)
            | Value::Boolean(_)
            | Value::Nil
            | Value::Reference(_)
            | Value::Expression(_)
            | Value::Temporal(_)
            | Value::Interval(_)
            | Value::Version(_)
            | Value::Formula(_) => {}
        }
    }

    /// The slot-level checks of a text value: language, script and locale
    /// codes.
    fn check_slot_text(&mut self, text: &str, name: &str, path: &str, span: Option<Span>) {
        match name {
            "locale" | "language" => self.check_locale_code(text, name, path, span),
            "script" => {
                if let Err(error) = registers::check_script_code(text) {
                    self.unregistered_code(&error, name, path, span);
                }
            }
            _ => {}
        }
    }

    /// Report an unregistered language or script code (`SG-Unresolved-009`,
    /// R3).
    fn check_locale_code(&mut self, tag: &str, slot: &str, path: &str, span: Option<Span>) {
        if let Err(error) = registers::check_locale_tag(tag) {
            self.unregistered_code(&error, slot, path, span);
        }
    }

    fn unregistered_code(
        &mut self,
        error: &registers::UnregisteredCode,
        slot: &str,
        path: &str,
        span: Option<Span>,
    ) {
        self.diagnostics
            .push(registers::unregistered_code_diagnostic(
                error, slot, path, span,
            ));
    }

    /// Check a slot text for a CURIE whose prefix has no binding
    /// (`SG-Unresolved-007`, R3): the prefix is bound by a `prefixes`
    /// declaration of the document or by the prefix or name of a namespace of
    /// a loaded model.
    fn check_curie(&mut self, text: &str, slot: &str, path: &str, span: Option<Span>) {
        if matches!(
            slot,
            "locale" | "language" | "script" | "scheme" | "format" | "path" | "id"
        ) || slot.ends_with("-hash")
            || matches!(
                slot,
                "hash" | "checksum" | "digest" | "signature" | "algorithm"
            )
        {
            return;
        }
        let Some(prefix) = curie_prefix(text) else {
            return;
        };
        let prefix = prefix.to_string();
        if self.prefixes.contains(&prefix) {
            return;
        }
        let suggestion = Some(
            nearest_candidate(&prefix, self.prefixes.iter().map(String::as_str))
                .map(|nearest| format!("Bind the prefix `{nearest}`, or use the full IRI."))
                .unwrap_or_else(|| format!("Bind the prefix `{prefix}`, or use the full IRI.")),
        );
        self.diagnostics.push(Diagnostic {
            constraint: Some("prefix: bound in `prefixes` or a model namespace".to_string()),
            suggestion,
            code: "SG-Unresolved-007".to_string(),
            path: path.to_string(),
            slot: Some(slot.to_string()),
            value: Some(text.trim().to_string()),
            message: format!(
                "the CURIE `{}` names the prefix `{prefix}`, which has no binding; \
                 bind the prefix in `prefixes`, or use the full IRI",
                text.trim()
            ),
            span,
        });
    }

    /// Duplicate node identifiers (`SG-Ref-003`, Core I, *Identifiers*): an
    /// identifier is unique in a document, and the message names both nodes.
    fn check_identifier(&mut self, node: &Node, path: &str) {
        if matches!(type_leaf(node), "resource" | "attachment" | "member") {
            // Resources carry their identifier under SG-Ref-004 and
            // collection members under SG-Collection-002.
            return;
        }
        let Some(id) = node.id.as_deref() else {
            return;
        };
        if let Some(first) = self.identifiers.get(id) {
            let first = first.clone();
            self.diagnostics.push(Diagnostic {
                constraint: Some("id: unique in a document".to_string()),
                suggestion: Some(format!(
                    "Rename one of the identifiers; `{id}` is also carried by `{first}`."
                )),
                code: "SG-Ref-003".to_string(),
                path: path.to_string(),
                slot: Some("id".to_string()),
                value: Some(id.to_string()),
                message: format!(
                    "the identifier `{id}` is carried by both `{first}` and `{path}`; \
                     rename one of the identifiers"
                ),
                span: node.slot_span("id").or(node.span),
            });
        } else {
            self.identifiers.insert(id.to_string(), path.to_string());
        }
    }

    /// Duplicate attachment resource identifiers (`SG-Ref-004`, R3). The
    /// `resource <id>` groups are checked by
    /// `crate::surface::validate_surfaces`; an attachment is a resource too
    /// and carries its identifier in `id`.
    fn check_resource(&mut self, node: &Node, path: &str) {
        let Some(id) = resource_identifier(node) else {
            return;
        };
        if let Some(first) = self.resources.get(&id) {
            let first = first.clone();
            self.diagnostics.push(Diagnostic {
                constraint: Some("resource id: unique in a document".to_string()),
                suggestion: Some(format!(
                    "Rename one of the resource identifiers; `{id}` is also carried by `{first}`."
                )),
                code: "SG-Ref-004".to_string(),
                path: path.to_string(),
                slot: Some("id".to_string()),
                value: Some(id.clone()),
                message: format!(
                    "the attachment identifier `{id}` is carried by both `{first}` and `{path}`; \
                     rename one of the resource identifiers"
                ),
                span: node.slot_span("id").or(node.span),
            });
        } else {
            self.resources.insert(id, path.to_string());
        }
    }

    /// The class-slot constraints of the node: a reference names a node of
    /// the type its slot admits (`SG-Ref-005`). Cardinality and pattern
    /// constraints are checked at materialization (`SG-Type-003`,
    /// `SG-Type-005`).
    fn check_class_slots(&mut self, node: &Node, path: &str) {
        if crate::lml::is_table_data_block(node) || crate::lml::is_unsupported_data_block(node) {
            return;
        }
        let Some(class) = self.document.vocabulary.class(&node.type_value).cloned() else {
            return;
        };
        for slot in class.slots.values() {
            let Some(value) = node.slots.get(&slot.name) else {
                continue;
            };
            if matches!(value, Value::Nil) {
                continue;
            }
            let slot_path = format!("{path}.{}", slot.name);
            let span = node.slot_span(&slot.name).or(node.span);
            if let Some(expected) = slot_class_type(
                &self.document.vocabulary,
                &node.type_value,
                slot.type_name.as_deref(),
            ) {
                for reference in reference_values(value) {
                    self.check_reference_type(&reference, &expected, &slot.name, &slot_path, span);
                }
            }
        }
    }

    fn check_reference_type(
        &mut self,
        reference: &str,
        expected: &str,
        slot: &str,
        path: &str,
        span: Option<Span>,
    ) {
        if reference.contains('#') {
            // A cross-document reference `#alias#anchor` resolves through the
            // collection, not the document graph.
            return;
        }
        let id = reference.split('.').next().unwrap_or(reference);
        let Some(target) = find_node_by_id(&self.document.root, id) else {
            return;
        };
        if self
            .document
            .vocabulary
            .is_subtype(&target.type_value, expected)
        {
            return;
        }
        let mut admitted = Vec::new();
        collect_admitted_ids(
            &self.document.root,
            expected,
            &self.document.vocabulary,
            &mut admitted,
        );
        let suggestion = if admitted.is_empty() {
            None
        } else {
            let nearest =
                nearest_candidate(id, admitted.iter().map(String::as_str)).unwrap_or(&admitted[0]);
            Some(format!("Point at the node `#{nearest}`."))
        };
        self.diagnostics.push(Diagnostic {
            constraint: Some(format!("{slot}: {expected}")),
            suggestion,
            code: "SG-Ref-005".to_string(),
            path: path.to_string(),
            slot: Some(slot.to_string()),
            value: Some(format!("#{reference}")),
            message: format!(
                "the reference `#{reference}` names a node of type `{}`, which is not a \
                 `{expected}`, the type of slot `{slot}`",
                target.type_value
            ),
            span,
        });
    }

    /// A triple-braced span `{{{` opened and not closed before the end of the
    /// block is `SG-Lex-007` (R3).
    fn check_triple_braces(&mut self, text: &str, span: Option<Span>, path: &str) {
        let Some((start, _)) = unclosed_triple_brace(text) else {
            return;
        };
        let opening_span = span.and_then(|span| span.subspan(text, start, 3)).or(span);
        let message = match opening_span {
            Some(span) => format!(
                "line {}: a triple-braced span is opened and not closed",
                span.line
            ),
            None => "a triple-braced span is opened and not closed".to_string(),
        };
        self.diagnostics.push(Diagnostic {
            constraint: Some("triple-braced span: opened and closed with `}}}`".to_string()),
            suggestion: Some("Close the span with `}}}`.".to_string()),
            code: "SG-Lex-007".to_string(),
            path: path.to_string(),
            slot: None,
            value: None,
            message,
            span: opening_span,
        });
    }

    /// A table row with a different number of cells from its header row is
    /// `SG-Lex-009` (Core I, *Tables*; R3).
    fn check_table_rows(&mut self, node: &Node, path: &str) {
        if matches!(node.slots.get("header-rows"), Some(Value::Number(number)) if *number <= 0.0) {
            return;
        }
        let rows: Vec<(&str, Option<Span>)> = node
            .content
            .iter()
            .enumerate()
            .filter_map(|(index, value)| match value {
                Value::Text(text) if !text.trim().is_empty() => Some((
                    text.as_str(),
                    node.content_spans
                        .get(index)
                        .copied()
                        .flatten()
                        .or(node.span),
                )),
                _ => None,
            })
            .collect();
        let Some((header, _)) = rows.first() else {
            return;
        };
        let header_cells = table_cells(header).len();
        for (row, span) in rows.iter().skip(1) {
            let cells = table_cells(row).len();
            if cells == header_cells {
                continue;
            }
            let line = span.map(|span| span.line).unwrap_or(1);
            self.diagnostics.push(Diagnostic {
                constraint: Some(format!("table row: {header_cells} cell(s) as the header row")),
                suggestion: Some(format!(
                    "Make the row {header_cells} cell(s) long, as the header row."
                )),
                code: "SG-Lex-009".to_string(),
                path: path.to_string(),
                slot: None,
                value: Some(row.trim().to_string()),
                message: format!(
                    "line {line}: a table row has {cells} cell(s); the header row has {header_cells}"
                ),
                span: *span,
            });
        }
    }

    /// The declaration heads of the inline constructs in content text: a head
    /// part with no key, no colon or an invalid key is `SG-Lex-005`; a
    /// `locale`, `language` or `script` declaration is checked against its
    /// register (`SG-Unresolved-009`).
    fn check_inline_constructs(&mut self, text: &str, span: Option<Span>, path: &str) {
        let chars: Vec<char> = text.chars().collect();
        let mut index = 0usize;
        while index < chars.len() {
            match chars[index] {
                '\\' => index += 2,
                '{' => {
                    let Some(end) = matching_brace(&chars, index) else {
                        break;
                    };
                    let inner: String = chars[index + 1..end].iter().collect();
                    if inner.trim_start().starts_with("type:") {
                        let inner_start = index + 1;
                        let leading = inner.chars().take_while(|c| c.is_whitespace()).count();
                        let trimmed = inner.trim();
                        let head_len = inline_head_len(trimmed);
                        let head = &trimmed[..head_len];
                        self.check_inline_head(head, inner_start + leading, span, text, path);
                    }
                    index = end + 1;
                }
                _ => index += 1,
            }
        }
    }

    fn check_inline_head(
        &mut self,
        head: &str,
        head_start: usize,
        span: Option<Span>,
        text: &str,
        path: &str,
    ) {
        let mut search_from = 0usize;
        for part in split_comma_parts(head) {
            let Some(relative) = head[search_from..].find(part) else {
                continue;
            };
            let part_byte = search_from + relative;
            let trimmed = part.trim();
            let leading = part.len() - part.trim_start().len();
            let char_offset = head_start + head[..part_byte + leading].chars().count();
            let part_len = trimmed.chars().count();
            let part_span = span.and_then(|span| span.subspan(text, char_offset, part_len));
            if !trimmed.is_empty() {
                match trimmed.split_once(':') {
                    None => self.inline_declaration_diagnostic(
                        "a declaration line has no colon",
                        trimmed,
                        part_span,
                        path,
                    ),
                    Some((key, value)) => {
                        let key = key.trim();
                        if key.is_empty() {
                            self.inline_declaration_diagnostic(
                                "a declaration line has no key",
                                trimmed,
                                part_span,
                                path,
                            );
                        } else if !crate::parser::is_valid_key(key) {
                            self.inline_declaration_diagnostic(
                                &format!("the declaration key `{key}` is invalid"),
                                key,
                                part_span,
                                path,
                            );
                        } else {
                            let value = value.trim();
                            let value = value
                                .strip_prefix('"')
                                .and_then(|text| text.strip_suffix('"'))
                                .unwrap_or(value);
                            match key {
                                "locale" | "language" => {
                                    self.check_locale_code(value, key, path, part_span);
                                }
                                "script" => {
                                    if let Err(error) = registers::check_script_code(value) {
                                        self.unregistered_code(&error, key, path, part_span);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            search_from = part_byte + part.len();
        }
    }

    fn inline_declaration_diagnostic(
        &mut self,
        message: &str,
        value: &str,
        span: Option<Span>,
        path: &str,
    ) {
        let message = match span {
            Some(span) => format!("line {}: {message}", span.line),
            None => message.to_string(),
        };
        self.diagnostics.push(Diagnostic {
            constraint: Some("declaration: `key: value` with a valid dotted key".to_string()),
            suggestion: Some("Write `key: value` with a dotted name as the key.".to_string()),
            code: "SG-Lex-005".to_string(),
            path: path.to_string(),
            slot: None,
            value: Some(value.trim().to_string()),
            message,
            span,
        });
    }
}

/// The last segment of a node's type value (`units.quantity` → `quantity`).
fn type_leaf(node: &Node) -> &str {
    node.type_value
        .rsplit('.')
        .next()
        .unwrap_or(node.type_value.as_str())
}

/// The reference values of a slot value, held directly, in a list or in a map.
fn reference_values(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_references(value, &mut out);
    out
}

fn collect_references(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Reference(reference) => out.push(reference.clone()),
        Value::List(items) => {
            for item in items {
                collect_references(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_references(item, out);
            }
        }
        _ => {}
    }
}

/// The identifier an attachment carries (`id`); the `resource <name>` groups
/// are checked by `crate::surface::validate_surfaces`.
fn resource_identifier(node: &Node) -> Option<String> {
    if type_leaf(node) != "attachment" {
        return None;
    }
    node.id.clone()
}

/// The identifiers of the nodes whose type is a subtype of `expected`:
/// the candidates a `SG-Ref-005` suggestion may point at.
fn collect_admitted_ids(
    node: &Node,
    expected: &str,
    vocabulary: &crate::lml::Vocabulary,
    out: &mut Vec<String>,
) {
    if vocabulary.is_subtype(&node.type_value, expected) {
        if let Some(id) = &node.id {
            if !out.contains(id) {
                out.push(id.clone());
            }
        }
    }
    for value in &node.content {
        collect_admitted_ids_in_value(value, expected, vocabulary, out);
    }
    for value in node.slots.values() {
        collect_admitted_ids_in_value(value, expected, vocabulary, out);
    }
}

fn collect_admitted_ids_in_value(
    value: &Value,
    expected: &str,
    vocabulary: &crate::lml::Vocabulary,
    out: &mut Vec<String>,
) {
    match value {
        Value::Node(node) => collect_admitted_ids(node, expected, vocabulary, out),
        Value::List(items) => {
            for item in items {
                collect_admitted_ids_in_value(item, expected, vocabulary, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_admitted_ids_in_value(item, expected, vocabulary, out);
            }
        }
        _ => {}
    }
}

/// The node carrying the identifier `id`, where the graph holds one.
fn find_node_by_id<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    for value in &node.content {
        if let Some(found) = find_node_in_value(value, id) {
            return Some(found);
        }
    }
    for value in node.slots.values() {
        if let Some(found) = find_node_in_value(value, id) {
            return Some(found);
        }
    }
    None
}

fn find_node_in_value<'a>(value: &'a Value, id: &str) -> Option<&'a Node> {
    match value {
        Value::Node(node) => find_node_by_id(node, id),
        Value::List(items) => items.iter().find_map(|item| find_node_in_value(item, id)),
        Value::Map(map) => map.values().find_map(|value| find_node_in_value(value, id)),
        _ => None,
    }
}

/// The prefixes bound for the document: the aliases of its `prefixes`
/// declarations and the prefixes and names of the namespaces of the loaded
/// models.
fn collect_prefixes(document: &Document) -> BTreeSet<String> {
    let mut prefixes = BTreeSet::new();
    for module in document.vocabulary.modules.values() {
        prefixes.insert(module.name.clone());
        for namespace in module.namespaces.values() {
            prefixes.insert(namespace.name.clone());
            if let Some(prefix) = &namespace.prefix {
                prefixes.insert(prefix.clone());
            }
        }
    }
    collect_prefix_declarations(&document.root, &mut prefixes);
    prefixes
}

fn collect_prefix_declarations(node: &Node, out: &mut BTreeSet<String>) {
    if node.type_value == "prefixes" {
        for key in node.slots.keys() {
            out.insert(key.clone());
        }
    }
    for value in node.slots.values() {
        collect_prefix_value(value, out);
    }
    for value in &node.content {
        if let Value::Node(child) = value {
            collect_prefix_declarations(child, out);
        } else {
            collect_prefix_value(value, out);
        }
    }
}

fn collect_prefix_value(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Node(child) => collect_prefix_declarations(child, out),
        Value::Map(map) => {
            for key in map.keys() {
                out.insert(key.clone());
            }
            for item in map.values() {
                collect_prefix_value(item, out);
            }
        }
        Value::List(items) => {
            for item in items {
                collect_prefix_value(item, out);
            }
        }
        _ => {}
    }
}

/// The prefix of a CURIE `prefix:local` (draft Extension 1, *CURIE*), where
/// the local name is a name and not an IRI path; a URI scheme, a time or a
/// path is not a CURIE.
fn curie_prefix(text: &str) -> Option<&str> {
    let text = text.trim();
    let (prefix, local) = text.split_once(':')?;
    if prefix.is_empty() || local.is_empty() {
        return None;
    }
    let mut prefix_chars = prefix.chars();
    match prefix_chars.next() {
        Some(character) if character.is_ascii_alphabetic() => {}
        _ => return None,
    }
    if !prefix_chars
        .all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-')
    {
        return None;
    }
    let mut local_chars = local.chars();
    match local_chars.next() {
        Some(character) if character.is_ascii_alphabetic() || character == '_' => {}
        _ => return None,
    }
    if !local_chars
        .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.'))
    {
        return None;
    }
    if matches!(
        prefix.to_ascii_lowercase().as_str(),
        "http" | "https" | "urn" | "mailto" | "tag" | "data" | "file" | "ftp" | "tel"
    ) {
        return None;
    }
    Some(prefix)
}

/// The first triple-braced span `{{{` of a text with no closing `}}}`: its
/// character offset and character length.
fn unclosed_triple_brace(text: &str) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0usize;
    while index + 3 <= chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == '{' && chars[index + 1] == '{' && chars[index + 2] == '{' {
            let mut cursor = index + 3;
            let mut closed = false;
            while cursor + 3 <= chars.len() {
                if chars[cursor] == '}' && chars[cursor + 1] == '}' && chars[cursor + 2] == '}' {
                    closed = true;
                    break;
                }
                cursor += 1;
            }
            if !closed {
                return Some((index, 3));
            }
            index = cursor + 3;
            continue;
        }
        index += 1;
    }
    None
}

/// Split a table row into its cells at unescaped bars outside brace spans (a
/// bar in an inline construct is its content separator, not a cell
/// separator). The cell after a trailing bar is not a cell; an empty cell
/// between bars (`| | |`) is a cell.
fn table_cells(text: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        match character {
            '\\' => {
                current.push(character);
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            '"' if depth == 0 => {
                in_quotes = !in_quotes;
                current.push(character);
            }
            '{' if !in_quotes => {
                depth += 1;
                current.push(character);
            }
            '}' if !in_quotes => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            '|' if !in_quotes && depth == 0 => {
                cells.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(character),
        }
    }
    cells.push(current.trim().to_string());
    // A trailing bar terminates the row: the empty cell after it is not a
    // cell. An empty cell between bars (`| | |`) is a cell.
    if text.trim_end().ends_with('|') && cells.last().is_some_and(String::is_empty) {
        cells.pop();
    }
    cells
}

/// The index of the `}` matching the `{` at `start` in `chars`, respecting
/// nested braces and quotes.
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

/// The length in bytes of an inline construct's declaration head: the text
/// before the first unquoted `|`.
fn inline_head_len(trimmed: &str) -> usize {
    let bytes = trimmed.as_bytes();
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
                return index;
            }
            _ => {}
        }
        index += 1;
    }
    trimmed.len()
}

/// Split an inline declaration head on top-level commas.
fn split_comma_parts(head: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut start = 0usize;
    for (index, character) in head.char_indices() {
        match character {
            '"' => in_quotes = !in_quotes,
            '[' | '{' if !in_quotes => depth += 1,
            ']' | '}' if !in_quotes => depth = depth.saturating_sub(1),
            ',' if !in_quotes && depth == 0 => {
                parts.push(&head[start..index]);
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    if start <= head.len() {
        parts.push(&head[start..]);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{parse_recovering, ParseOptions};

    fn diagnostics(source: &str) -> Vec<Diagnostic> {
        parse_recovering(source, &ParseOptions::default())
            .expect("the document recovers")
            .diagnostics
    }

    fn codes(source: &str) -> Vec<String> {
        diagnostics(source)
            .into_iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    }

    fn temp_model(lml: &str, file: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-validate-{}-{unique}",
            std::process::id()
        ));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join(file), lml).expect("the model file is written");
        dir
    }

    fn model_codes(source: &str, dir: &std::path::Path) -> Vec<Diagnostic> {
        parse_recovering(
            source,
            &ParseOptions {
                base: Some(dir),
                ..ParseOptions::default()
            },
        )
        .expect("the document recovers")
        .diagnostics
    }

    #[test]
    fn a_duplicate_node_identifier_is_sg_ref_003_naming_both_nodes() {
        let source = "{\ntype: rice.note\nid: note-1\n}\n\n{\ntype: rice.note\nid: note-1\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Ref-003"]
        );
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic.value.as_deref(), Some("note-1"));
        assert_eq!(diagnostic.slot.as_deref(), Some("id"));
        assert_eq!(diagnostic.path, "document.#note-1");
        assert!(diagnostic.message.contains("document.#note-1"));
        assert!(diagnostic.span.is_some());
    }

    #[test]
    fn distinct_identifiers_are_clean() {
        let source = "{\ntype: rice.note\nid: note-1\n}\n\n{\ntype: rice.note\nid: note-2\n}\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn two_resources_with_the_same_identifier_are_sg_ref_004() {
        let source = "resource grain-png {\n  path: \"img/grain.png\"\n}\n\nresource grain-png {\n  path: \"img/other.png\"\n}\n";
        let diagnostics = diagnostics(source);
        let duplicates: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.code == "SG-Ref-004")
            .collect();
        assert_eq!(duplicates.len(), 1, "{diagnostics:?}");
        assert_eq!(duplicates[0].value.as_deref(), Some("grain-png"));
        assert!(duplicates[0].message.contains("grain-png"));
    }

    #[test]
    fn two_attachments_with_the_same_identifier_are_sg_ref_004() {
        let source = "{\ntype: attachment\nid: att-1\npath: \"a.csv\"\n}\n\n{\ntype: attachment\nid: att-1\npath: \"b.csv\"\n}\n";
        let diagnostics = diagnostics(source);
        let duplicates: Vec<_> = diagnostics
            .iter()
            .filter(|d| d.code == "SG-Ref-004")
            .collect();
        assert_eq!(duplicates.len(), 1, "{diagnostics:?}");
        assert_eq!(duplicates[0].value.as_deref(), Some("att-1"));
    }

    #[test]
    fn an_unclosed_triple_brace_span_in_a_code_block_is_sg_lex_007() {
        let source = "{\ntype: code\n\nputs{{{x\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Lex-007"]
        );
        assert!(diagnostics[0].message.contains("triple-braced"));
        assert!(diagnostics[0].span.is_some());
    }

    #[test]
    fn a_closed_triple_brace_span_in_code_is_clean() {
        let source = "{\ntype: code\n\n{{{ term: paddy | paddy }}}\n}\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn a_table_row_with_a_different_cell_count_is_sg_lex_009() {
        let source = "{\ntype: table\nheader-rows: 1\n\n| Defect | in husked rice | in milled rice |\n| Extraneous matter | 1,0 |\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Lex-009"]
        );
        assert!(diagnostics[0].message.contains('2'));
        assert!(diagnostics[0].message.contains('3'));
        assert!(diagnostics[0].span.is_some());
    }

    #[test]
    fn a_bar_inside_an_inline_construct_is_not_a_cell_separator() {
        let source = "{\ntype: table\nheader-rows: 1\n\n| Defect | Limit |\n| Extraneous { type: footnote | Organic matter. } | 1,0 |\n}\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn empty_cells_between_bars_are_cells() {
        let source = "{\ntype: table\nheader-rows: 2\n\n| Defect | Maximum permissible mass fraction | | |\n| Extraneous matter: organic | 1,0 | 0,5 | 1,0 |\n}\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn an_inline_construct_head_without_a_colon_is_sg_lex_005() {
        let source = "The mass{ type: footnote, bad | determined as in ISO 712 }.\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Lex-005"]
        );
        assert!(diagnostics[0].message.contains("colon"));
    }

    #[test]
    fn an_invalid_declaration_key_is_sg_lex_005() {
        let source = "{\ntype: rice.sample\n1st: value\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Lex-005"]
        );
        assert!(diagnostics[0].message.contains("1st"));
    }

    #[test]
    fn one_line_declaration_lists_check_keys_and_colons() {
        let source = "{ type: rice.sample, bad | text }\n";
        assert_eq!(codes(source), vec!["SG-Lex-005"]);
        let source = "{ type: footnote, : value | text }\n";
        assert_eq!(codes(source), vec!["SG-Lex-005"]);
    }

    #[test]
    fn a_curie_with_an_unbound_prefix_is_sg_unresolved_007() {
        let source = "{\ntype: rice.note\nalignment: skos:prefLabel\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Unresolved-007"]
        );
        assert_eq!(diagnostics[0].slot.as_deref(), Some("alignment"));
        assert!(diagnostics[0].message.contains("skos"));
    }

    #[test]
    fn a_curie_with_a_bound_prefix_is_clean() {
        let source = "prefixes {\n  skos: \"http://www.w3.org/2004/02/skos/core#\"\n}\n\n{\ntype: rice.note\nalignment: skos:prefLabel\n}\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn a_signature_with_an_algorithm_prefix_is_not_a_curie() {
        let source = "security.chain-anchor {\n  id: anchor-1\n  payload-hash: \"sha3-256:b94d27b9934d3e08\"\n  signature: \"ml-dsa:00\"\n}\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn an_unregistered_language_code_is_sg_unresolved_009() {
        let source = "{\ntype: rice.note\nlanguage: zz\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Unresolved-009"]
        );
        assert_eq!(diagnostics[0].slot.as_deref(), Some("language"));
        assert_eq!(diagnostics[0].value.as_deref(), Some("zz"));
    }

    #[test]
    fn an_unregistered_locale_script_is_sg_unresolved_009() {
        let source = "{\ntype: rice.ruby\nlocale: \"ja-Hirx\"\ntext: 東京\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Unresolved-009"]
        );
        assert_eq!(diagnostics[0].slot.as_deref(), Some("locale"));
        assert_eq!(diagnostics[0].value.as_deref(), Some("Hirx"));
        assert!(diagnostics[0].message.contains("script"));
    }

    #[test]
    fn an_unregistered_script_slot_is_sg_unresolved_009() {
        let source = "{\ntype: rice.note\nscript: Cyrlx\n}\n";
        assert_eq!(codes(source), vec!["SG-Unresolved-009"]);
    }

    #[test]
    fn a_registered_locale_and_script_are_clean() {
        let source = "{\ntype: rice.ruby\nlocale: \"ja-Hira\"\nlanguage: en\nscript: Latn\n}\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn an_unregistered_inline_locale_is_sg_unresolved_009() {
        let source = "See { type: ruby, annotation: とうきょう, locale: \"ja-Hirx\" | 東京 }.\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Unresolved-009"]
        );
        assert_eq!(diagnostics[0].slot.as_deref(), Some("locale"));
        assert_eq!(diagnostics[0].value.as_deref(), Some("Hirx"));
    }

    #[test]
    fn a_registered_inline_locale_is_clean() {
        let source = "See { type: ruby, annotation: とうきょう, locale: \"ja-Hira\" | 東京 }.\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn data_text_its_surface_cannot_parse_is_sg_surface_001() {
        let source = "{\ntype: rice.sample\nformat: json\n\n{ \"mass\": }\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Surface-001"]
        );
        assert!(diagnostics[0].message.contains("JSON"));
        assert!(diagnostics[0].span.is_some());
    }

    #[test]
    fn a_reference_to_a_node_of_an_inadmitted_type_is_sg_ref_005() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Holder {\n    attribute target, Target\n  }\n  class Target {\n    attribute name, String\n  }\n  class Sample {\n    attribute name, String\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.holder\ntarget: #other\n}\n\n{\ntype: m.sample\nid: other\n}\n\n{\ntype: m.target\nid: tgt-1\n}\n";
        let diagnostics = model_codes(source, &dir);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Ref-005"]
        );
        assert_eq!(diagnostics[0].value.as_deref(), Some("#other"));
        assert!(diagnostics[0].message.contains("m.target"));
        assert_eq!(
            diagnostics[0].constraint.as_deref(),
            Some("target: m.target")
        );
        assert_eq!(
            diagnostics[0].suggestion.as_deref(),
            Some("Point at the node `#tgt-1`.")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_reference_to_a_node_of_an_admitted_type_is_clean() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Holder {\n    attribute target, Target\n  }\n  class Target {\n    attribute name, String\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.holder\ntarget: #other\n}\n\n{\ntype: m.target\nid: other\n}\n";
        let diagnostics = model_codes(source, &dir);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bidirectional_references_are_not_a_cycle_diagnostic() {
        // A model that declares no acyclic slot admits every reference chain,
        // including a legitimate bidirectional one (Core II, *References and
        // back-references*).
        let source = "{\ntype: note\nid: a\nnext: #b\n}\n\n{\ntype: note\nid: b\nnext: #a\n}\n";
        assert!(codes(source).is_empty());
    }

    /// A model whose `Concept` class declares `broader` acyclic (Extension 1,
    /// *Constraints*).
    const ACYCLIC_MODEL: &str = "lml \"1.0\"\n\nmodels M {\n  class Concept {\n    attribute name, String\n    attribute broader, Concept\n    attribute related, Concept\n  }\n}\n\nprofile m {\n  class Concept {\n    acyclic: [broader]\n  }\n}\n";

    fn acyclic_model_document(body: &str) -> Vec<Diagnostic> {
        let dir = temp_model(ACYCLIC_MODEL, "m.selm");
        let source = format!("use m from \"models/m.selm\"\n\n{body}");
        let diagnostics = model_codes(&source, &dir);
        std::fs::remove_dir_all(&dir).ok();
        diagnostics
    }

    #[test]
    fn a_cycle_through_an_acyclic_slot_is_sg_ref_002_naming_the_repeated_node() {
        let diagnostics = acyclic_model_document(
            "{\ntype: m.concept\nid: a\nbroader: #b\n}\n\n{\ntype: m.concept\nid: b\nbroader: #c\n}\n\n{\ntype: m.concept\nid: c\nbroader: #a\n}\n",
        );
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Ref-002"]
        );
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic.path, "document.#c");
        assert_eq!(diagnostic.slot.as_deref(), Some("broader"));
        assert_eq!(diagnostic.value.as_deref(), Some("#a"));
        assert_eq!(
            diagnostic.constraint.as_deref(),
            Some("broader: acyclic in m.concept")
        );
        assert_eq!(
            diagnostic.suggestion.as_deref(),
            Some("Break the cycle at the node `document.#a`.")
        );
        assert!(
            diagnostic.message.contains("document.#a"),
            "{}",
            diagnostic.message
        );
        assert!(diagnostic.span.is_some());
    }

    #[test]
    fn a_self_reference_through_an_acyclic_slot_is_sg_ref_002() {
        let diagnostics = acyclic_model_document("{\ntype: m.concept\nid: a\nbroader: #a\n}\n");
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Ref-002"]
        );
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic.path, "document.#a");
        assert_eq!(diagnostic.slot.as_deref(), Some("broader"));
        assert_eq!(diagnostic.value.as_deref(), Some("#a"));
        assert!(diagnostic.message.contains("document.#a"));
    }

    #[test]
    fn every_cycle_through_an_acyclic_slot_is_reported() {
        let diagnostics = acyclic_model_document(
            "{\ntype: m.concept\nid: a\nbroader: #b\n}\n\n{\ntype: m.concept\nid: b\nbroader: #a\n}\n\n{\ntype: m.concept\nid: c\nbroader: #d\n}\n\n{\ntype: m.concept\nid: d\nbroader: #c\n}\n",
        );
        let cycles: Vec<(&str, Option<&str>)> = diagnostics
            .iter()
            .filter(|d| d.code == "SG-Ref-002")
            .map(|d| (d.path.as_str(), d.value.as_deref()))
            .collect();
        assert_eq!(
            cycles,
            vec![("document.#b", Some("#a")), ("document.#d", Some("#c"))],
            "{diagnostics:?}"
        );
    }

    #[test]
    fn an_acyclic_slot_without_a_cycle_is_clean() {
        let diagnostics = acyclic_model_document(
            "{\ntype: m.concept\nid: a\nbroader: #b\n}\n\n{\ntype: m.concept\nid: b\n}\n",
        );
        // The chain a → b ends at b and does not revisit a node.
        assert!(
            diagnostics.iter().all(|d| d.code != "SG-Ref-002"),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn a_cycle_through_a_slot_not_declared_acyclic_is_clean() {
        // `related` is not declared acyclic: the bidirectional chain is
        // admitted even though the class declares `broader` acyclic.
        let diagnostics = acyclic_model_document(
            "{\ntype: m.concept\nid: a\nrelated: #b\n}\n\n{\ntype: m.concept\nid: b\nrelated: #a\n}\n",
        );
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }

    #[test]
    fn an_acyclic_declaration_of_an_unknown_slot_is_sg_model_004() {
        let model = "lml \"1.0\"\n\nmodels M {\n  class Concept {\n    attribute broader, Concept\n  }\n}\n\nprofile m {\n  class Concept {\n    acyclic: [nosuch]\n  }\n}\n";
        let dir = temp_model(model, "m.selm");
        let diagnostics = model_codes("use m from \"models/m.selm\"\n", &dir);
        std::fs::remove_dir_all(&dir).ok();
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == "SG-Model-004" && d.message.contains("nosuch")),
            "{diagnostics:?}"
        );
    }

    #[test]
    fn an_unresolved_curie_prefix_names_a_suggestion_and_constraint() {
        let source = "\u{7b}\ntype: rice.note\nsee: ricex:thing\n\u{7d}\n";
        let diagnostics = diagnostics(source);
        let curie = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Unresolved-007")
            .unwrap_or_else(|| panic!("expected SG-Unresolved-007, got {diagnostics:?}"));
        assert_eq!(
            curie.constraint.as_deref(),
            Some("prefix: bound in `prefixes` or a model namespace")
        );
        assert!(
            curie
                .suggestion
                .as_deref()
                .is_some_and(|suggestion| suggestion.starts_with("Bind the prefix `")),
            "{curie:?}"
        );
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    }

    #[test]
    fn an_unregistered_language_code_carries_the_register_as_constraint() {
        let source = "{\ntype: rice.note\nlanguage: zz\n}\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics[0].constraint.as_deref(),
            Some("language: ISO 639 code")
        );
        assert_eq!(diagnostics[0].suggestion.as_deref(), Some("Use \"az\"."));
    }
}

//! Document-level validation (Extension 5, *The constraints checked*; R3,
//! *Diagnostics catalogue*).
//!
//! Beyond the class-slot checks of [`crate::lml::validate`] this pass checks
//! the constraints that range over the graph, its values and its text:
//!
//! * `SG-Lex-005` — a declaration line of an inline construct has no key, no
//!   colon, or an invalid key;
//! * `SG-Lex-006` — an annotation marker `{N}` is opened and not closed;
//! * `SG-Lex-007` — a triple-braced span `{{{` is opened and not closed;
//! * `SG-Lex-009` — a table row has a different number of cells from its
//!   header row;
//! * `SG-Type-003` — a slot has more or fewer values than its cardinality
//!   admits;
//! * `SG-Type-005` — a value does not match the pattern of its slot;
//! * `SG-Ref-003` — two nodes carry the same identifier;
//! * `SG-Ref-004` — two resources carry the same identifier;
//! * `SG-Ref-005` — a reference names a node of a type the reference does not
//!   admit;
//! * `SG-Unresolved-004` — a unit resolves to no unit of the units model;
//! * `SG-Unresolved-005` — a scheme resolves to no conversion system or
//!   version scheme;
//! * `SG-Unresolved-007` — a CURIE names a prefix with no binding;
//! * `SG-Unresolved-009` — a language code or script code is not in its
//!   register.
//!
//! A value that fails a check is preserved as authored: no diagnostic removes
//! content (Extension 5, *Validation*).

use std::collections::{BTreeMap, BTreeSet};

use crate::core::{child_path, Diagnostic, Document, Node, Quantity, Span, Value};
use crate::eval::expr::Expr;
use crate::lml::{slot_class_type, SlotSchema};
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
        schemes: collect_version_schemes(&document.root),
    };
    validator.node(&document.root, "document");
}

/// The state of one validation pass: the graph, the diagnostics collected and
/// the identifier, prefix and scheme registries the graph declares.
struct Validator<'a> {
    document: &'a Document,
    diagnostics: &'a mut Vec<Diagnostic>,
    identifiers: BTreeMap<String, String>,
    resources: BTreeMap<String, String>,
    prefixes: BTreeSet<String>,
    schemes: BTreeSet<String>,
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
                    self.check_annotation_markers(text, span, path);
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
            Value::Quantity(quantity) => {
                if self.slot_is_quantity(node, name) {
                    self.check_unit(quantity, name, path, span);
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
            | Value::Boolean(_)
            | Value::Nil
            | Value::Reference(_)
            | Value::Expression(_) => {}
        }
    }

    /// Whether the slot `name` of `node` is declared with a quantity type.
    fn slot_is_quantity(&self, node: &Node, name: &str) -> bool {
        self.document
            .vocabulary
            .class(&node.type_value)
            .and_then(|class| class.slots.get(name))
            .is_some_and(|slot| is_quantity_type(slot.type_name.as_deref()))
    }

    /// The slot-level checks of a text value: language, script, locale and
    /// scheme codes.
    fn check_slot_text(&mut self, text: &str, name: &str, path: &str, span: Option<Span>) {
        match name {
            "locale" | "language" => self.check_locale_code(text, name, path, span),
            "script" => {
                if let Err(error) = registers::check_script_code(text) {
                    self.unregistered_code(&error, name, path, span);
                }
            }
            "scheme" => self.check_scheme(text, name, path, span),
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
        let register = if error.field == "language" {
            "ISO 639"
        } else {
            "ISO 15924"
        };
        self.diagnostics.push(Diagnostic {
            code: "SG-Unresolved-009".to_string(),
            path: path.to_string(),
            slot: Some(slot.to_string()),
            value: Some(error.code.clone()),
            message: format!(
                "the {} code `{}` is not in the {register} register",
                error.field, error.code
            ),
            span,
        });
    }

    /// Check a `scheme` value: a version scheme (`semver`, or a scheme the
    /// document declares) or an ISO 24229 conversion system code; anything
    /// else is `SG-Unresolved-005`.
    fn check_scheme(&mut self, scheme: &str, slot: &str, path: &str, span: Option<Span>) {
        let scheme = scheme.trim();
        if scheme.is_empty() {
            return;
        }
        let resolved = if scheme.contains(':') {
            registers::is_conversion_system_code(scheme)
        } else {
            registers::is_version_scheme(scheme, &self.schemes)
        };
        if resolved {
            return;
        }
        self.diagnostics.push(Diagnostic {
            code: "SG-Unresolved-005".to_string(),
            path: path.to_string(),
            slot: Some(slot.to_string()),
            value: Some(scheme.to_string()),
            message: format!(
                "the scheme `{scheme}` resolves to no conversion system or version scheme: \
                 a conversion system code reads `CC:source:target:YYYY` (ISO 24229) and the \
                 version schemes are semver and the schemes the document declares"
            ),
            span,
        });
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
            || matches!(slot, "hash" | "checksum" | "digest")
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
        self.diagnostics.push(Diagnostic {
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

    /// Duplicate resource identifiers (`SG-Ref-004`, R3): a `resource <id>`
    /// group and an `attachment` node both carry a resource identifier.
    fn check_resource(&mut self, node: &Node, path: &str) {
        let Some(id) = resource_identifier(node) else {
            return;
        };
        if let Some(first) = self.resources.get(&id) {
            let first = first.clone();
            self.diagnostics.push(Diagnostic {
                code: "SG-Ref-004".to_string(),
                path: path.to_string(),
                slot: Some("id".to_string()),
                value: Some(id.clone()),
                message: format!(
                    "the resource identifier `{id}` is carried by both `{first}` and `{path}`; \
                     rename one of the resource identifiers"
                ),
                span: node.slot_span("id").or(node.span),
            });
        } else {
            self.resources.insert(id, path.to_string());
        }
    }

    /// The class-slot constraints of the node: cardinality (`SG-Type-003`),
    /// pattern (`SG-Type-005`), quantity unit (`SG-Unresolved-004`) and
    /// reference target type (`SG-Ref-005`).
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
            self.check_cardinality(slot, &class.type_value, value, &slot_path, span);
            self.check_pattern(slot, &class.type_value, value, &slot_path, span);
            if is_quantity_type(slot.type_name.as_deref()) {
                for quantity in quantity_values(value) {
                    self.check_unit(&quantity, &slot.name, &slot_path, span);
                }
            }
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

    fn check_cardinality(
        &mut self,
        slot: &SlotSchema,
        class_type: &str,
        value: &Value,
        path: &str,
        span: Option<Span>,
    ) {
        let Some(cardinality) = &slot.cardinality else {
            return;
        };
        let count = match value {
            Value::List(items) => items.len(),
            _ => 1,
        };
        let lower = cardinality_bound(cardinality.min.as_deref());
        let upper = cardinality_bound(cardinality.max.as_deref());
        let message = if let Some(lower) = lower.filter(|lower| count < *lower) {
            format!(
                "`{}` of `{class_type}` has {count} value(s): expected at least {lower}",
                slot.name
            )
        } else if let Some(upper) = upper.filter(|upper| count > *upper) {
            format!(
                "`{}` of `{class_type}` has {count} value(s): expected at most {upper}",
                slot.name
            )
        } else {
            return;
        };
        self.diagnostics.push(Diagnostic {
            code: "SG-Type-003".to_string(),
            path: path.to_string(),
            slot: Some(slot.name.clone()),
            value: Some(count.to_string()),
            message,
            span,
        });
    }

    fn check_pattern(
        &mut self,
        slot: &SlotSchema,
        class_type: &str,
        value: &Value,
        path: &str,
        span: Option<Span>,
    ) {
        let Some(pattern) = slot
            .pattern
            .as_deref()
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
        else {
            return;
        };
        let Ok(regex) = regex::Regex::new(pattern) else {
            return;
        };
        for candidate in text_values(value) {
            if regex.is_match(&candidate) {
                continue;
            }
            self.diagnostics.push(Diagnostic {
                code: "SG-Type-005".to_string(),
                path: path.to_string(),
                slot: Some(slot.name.clone()),
                value: Some(candidate.clone()),
                message: format!(
                    "`{candidate}` does not match the pattern `{pattern}` of `{}` of `{class_type}`",
                    slot.name
                ),
                span,
            });
        }
    }

    fn check_unit(&mut self, quantity: &Quantity, slot: &str, path: &str, span: Option<Span>) {
        if crate::eval::expr::unit_resolves(&quantity.unit) {
            return;
        }
        self.diagnostics.push(Diagnostic {
            code: "SG-Unresolved-004".to_string(),
            path: path.to_string(),
            slot: Some(slot.to_string()),
            value: Some(quantity.unit.clone()),
            message: format!(
                "the unit `{}` resolves to no unit of the units model",
                quantity.unit
            ),
            span,
        });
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
        self.diagnostics.push(Diagnostic {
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

    /// An annotation marker `{N}` opened and not closed before the end of the
    /// text is `SG-Lex-006` (Extension 8, *Text blocks and markers*; R3).
    fn check_annotation_markers(&mut self, text: &str, span: Option<Span>, path: &str) {
        for (id, start, length) in unclosed_annotation_markers(text) {
            let marker_span = span.and_then(|span| span.subspan(text, start, length));
            let message = match marker_span {
                Some(span) => format!(
                    "line {}: annotation marker `{{{id}}}` is opened and not closed",
                    span.line
                ),
                None => format!("annotation marker `{{{id}}}` is opened and not closed"),
            };
            self.diagnostics.push(Diagnostic {
                code: "SG-Lex-006".to_string(),
                path: path.to_string(),
                slot: None,
                value: Some(id),
                message,
                span: marker_span.or(span),
            });
        }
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

/// Whether a slot type name is a quantity (`quantity`, `Quantity`,
/// `quantity[]`).
fn is_quantity_type(type_name: Option<&str>) -> bool {
    let Some(type_name) = type_name else {
        return false;
    };
    let type_name = type_name.trim();
    let base = type_name.strip_suffix("[]").unwrap_or(type_name).trim();
    base.eq_ignore_ascii_case("quantity")
}

/// The quantity values of a slot value: a `Value::Quantity`, or a text value
/// that reads as a quantity literal (`2.5 µg`, `5 blorps`).
fn quantity_values(value: &Value) -> Vec<Quantity> {
    let mut out = Vec::new();
    collect_quantities(value, &mut out);
    out
}

fn collect_quantities(value: &Value, out: &mut Vec<Quantity>) {
    match value {
        Value::Quantity(quantity) => out.push(quantity.clone()),
        Value::Text(text) => {
            if let Ok(Expr::Quantity(quantity)) = crate::eval::expr::parse(text) {
                out.push(quantity);
            }
        }
        Value::List(items) => {
            for item in items {
                collect_quantities(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_quantities(item, out);
            }
        }
        _ => {}
    }
}

/// The text values of a slot value, in order.
fn text_values(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_text_values(value, &mut out);
    out
}

fn collect_text_values(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Text(text) => out.push(text.clone()),
        Value::List(items) => {
            for item in items {
                collect_text_values(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_text_values(item, out);
            }
        }
        _ => {}
    }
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

/// A cardinality token: a number, or `None` for `n`, `*` and `unbounded`.
fn cardinality_bound(token: Option<&str>) -> Option<usize> {
    let token = token?.trim();
    if token.is_empty() || matches!(token.to_ascii_lowercase().as_str(), "n" | "*" | "unbounded") {
        return None;
    }
    token.parse::<usize>().ok()
}

/// The identifier a resource node carries: its `id`, or the name a
/// `resource <name> { … }` group writes after `resource`.
fn resource_identifier(node: &Node) -> Option<String> {
    let leaf = type_leaf(node);
    if leaf != "resource" && leaf != "attachment" {
        return None;
    }
    if let Some(id) = &node.id {
        return Some(id.clone());
    }
    if let Some(Value::Text(head)) = node.slots.get("head") {
        let rest = head
            .trim()
            .strip_prefix("resource")
            .map(str::trim)
            .unwrap_or("");
        let name = rest.split_whitespace().next().unwrap_or("");
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }
    None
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

/// The version schemes the document declares in `version-scheme` nodes.
fn collect_version_schemes(root: &Node) -> BTreeSet<String> {
    let mut schemes = BTreeSet::new();
    collect_schemes_in_node(root, &mut schemes);
    schemes
}

fn collect_schemes_in_node(node: &Node, out: &mut BTreeSet<String>) {
    if type_leaf(node) == "version-scheme" {
        if let Some(id) = &node.id {
            out.insert(id.clone());
        }
    }
    for value in node.slots.values() {
        collect_schemes_in_value(value, out);
    }
    for value in &node.content {
        collect_schemes_in_value(value, out);
    }
}

fn collect_schemes_in_value(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Node(child) => collect_schemes_in_node(child, out),
        Value::List(items) => {
            for item in items {
                collect_schemes_in_value(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_schemes_in_value(item, out);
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
        Some(character) if character.is_ascii_alphanumeric() || character == '_' => {}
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

/// The annotation markers `{N}` of a text that have no closing `{/N}` before
/// the end of the text: the marker identifier, its character offset and its
/// character length.
fn unclosed_annotation_markers(text: &str) -> Vec<(String, usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let mut open: Vec<(String, usize, usize)> = Vec::new();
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
        let escaped_script = index > 0 && matches!(chars[index - 1], '^' | '_');
        if !escaped_script {
            let mut cursor = index + 1;
            let closing = chars.get(cursor) == Some(&'/');
            if closing {
                cursor += 1;
            }
            let digits_start = cursor;
            while cursor < chars.len() && chars[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor > digits_start && chars.get(cursor) == Some(&'}') {
                let id: String = chars[digits_start..cursor].iter().collect();
                let length = cursor + 1 - index;
                if closing {
                    if let Some(position) = open.iter().rposition(|(open_id, _, _)| *open_id == id)
                    {
                        open.remove(position);
                    }
                } else {
                    open.push((id, index, length));
                }
                index = cursor + 1;
                continue;
            }
        }
        // A brace span that is not a marker (an inline construct, an
        // interpolation, a script subscript) is skipped as a whole: annotation
        // markers inside it are not markers of the text.
        if let Some(end) = matching_brace(&chars, index) {
            index = end + 1;
        } else {
            index += 1;
        }
    }
    open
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
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Ref-004"]
        );
        assert_eq!(diagnostics[0].value.as_deref(), Some("grain-png"));
        assert!(diagnostics[0].message.contains("grain-png"));
    }

    #[test]
    fn two_attachments_with_the_same_identifier_are_sg_ref_004() {
        let source = "{\ntype: attachment\nid: att-1\npath: \"a.csv\"\n}\n\n{\ntype: attachment\nid: att-1\npath: \"b.csv\"\n}\n";
        assert_eq!(codes(source), vec!["SG-Ref-004"]);
    }

    #[test]
    fn an_unclosed_annotation_marker_is_sg_lex_006() {
        let source = "子曰{1}學而時習之\n";
        let diagnostics = diagnostics(source);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Lex-006"]
        );
        assert_eq!(diagnostics[0].value.as_deref(), Some("1"));
        assert!(diagnostics[0].message.contains("{1}"));
        assert!(diagnostics[0].span.is_some());
    }

    #[test]
    fn a_closed_annotation_marker_is_clean() {
        let source = "子曰{1}學{/1}而時習之\n";
        assert!(codes(source).is_empty());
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
    fn a_quantity_literal_with_an_unknown_unit_is_sg_unresolved_004() {
        let document = crate::parser::parse("~~ Scope\n").expect("the document parses");
        let error = crate::eval::evaluate_expression(&document, "5 blorps")
            .expect_err("the unit does not resolve");
        assert_eq!(error[0].code, "SG-Unresolved-004");
        assert!(error[0].message.contains("blorps"));
    }

    #[test]
    fn a_conversion_to_an_unknown_unit_is_sg_unresolved_004() {
        let document = crate::parser::parse("~~ Scope\n").expect("the document parses");
        let error = crate::eval::evaluate_expression(&document, "convert(2.5 µg, to: \"blorps\")")
            .expect_err("the unit does not resolve");
        assert_eq!(error[0].code, "SG-Unresolved-004");
        assert!(error[0].message.contains("blorps"));
    }

    #[test]
    fn a_compound_unit_expression_resolves() {
        let document = crate::parser::parse("~~ Scope\n").expect("the document parses");
        let value = crate::eval::evaluate_expression(&document, "1 m/s²")
            .expect("the unit expression resolves");
        assert_eq!(crate::eval::render_value(&value), "1 m/s²");
    }

    #[test]
    fn an_unresolved_unit_in_a_quantity_slot_is_sg_unresolved_004() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, Quantity\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 5 blorps\n}\n";
        let diagnostics = model_codes(source, &dir);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Unresolved-004"]
        );
        assert_eq!(diagnostics[0].value.as_deref(), Some("blorps"));
        assert_eq!(diagnostics[0].slot.as_deref(), Some("mass"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_unit_of_the_units_model_is_clean() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, Quantity\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n}\n";
        let diagnostics = model_codes(source, &dir);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unknown_scheme_is_sg_unresolved_005() {
        let source = "{\ntype: version\nscheme: calver\nvalue: \"2026.1\"\n}\n";
        assert_eq!(codes(source), vec!["SG-Unresolved-005"]);
    }

    #[test]
    fn a_known_version_scheme_and_conversion_system_code_are_clean() {
        let source = "{\ntype: version\nscheme: semver\nvalue: \"1.2.3\"\n}\n\n{\ntype: version\nscheme: \"US:ja-Jpan:ja-Latn:2010\"\nvalue: \"1.2.3\"\n}\n";
        assert!(codes(source).is_empty());
    }

    #[test]
    fn a_pattern_mismatch_is_sg_type_005() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Requirement {\n    attribute code, String { pattern /^REQ-[0-9]+$/ }\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.requirement\ncode: BAD-1\n}\n";
        let diagnostics = model_codes(source, &dir);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Type-005"]
        );
        assert_eq!(diagnostics[0].value.as_deref(), Some("BAD-1"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_matching_pattern_is_clean() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Requirement {\n    attribute code, String { pattern /^REQ-[0-9]+$/ }\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.requirement\ncode: REQ-12\n}\n";
        let diagnostics = model_codes(source, &dir);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_cardinality_violation_is_sg_type_003() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute tags, String { cardinality 0..2 }\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\ntags: [a, b, c]\n}\n";
        let diagnostics = model_codes(source, &dir);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Type-003"]
        );
        assert_eq!(diagnostics[0].value.as_deref(), Some("3"));
        assert!(diagnostics[0].message.contains("at most 2"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_cardinality_below_the_minimum_is_sg_type_003() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute tags, String { cardinality 2..n }\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\ntags: [a]\n}\n";
        let diagnostics = model_codes(source, &dir);
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            vec!["SG-Type-003"]
        );
        assert!(diagnostics[0].message.contains("at least 2"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_reference_to_a_node_of_an_inadmitted_type_is_sg_ref_005() {
        let dir = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class Holder {\n    attribute target, Target\n  }\n  class Target {\n    attribute name, String\n  }\n  class Sample {\n    attribute name, String\n  }\n}\n",
            "m.lml",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.holder\ntarget: #other\n}\n\n{\ntype: m.sample\nid: other\n}\n";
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
}

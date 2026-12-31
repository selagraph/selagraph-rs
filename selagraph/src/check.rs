//! Static checking of expressions and template calls (Core II, *Static
//! checking*).
//!
//! [`check`] checks the expressions and template calls of a parsed document
//! against the resolved vocabulary before evaluation: a path step naming a
//! slot the receiver's class does not declare is `SG-Unresolved-002`, an
//! operation whose statically known operand types do not fit is
//! `SG-Type-001` (or `SG-Type-010` for a condition), a template call whose
//! argument does not fit its parameter type is `SG-Type-011`, and a `match`
//! over a closed type that omits a permitted value and has no `else` is
//! `SG-Type-014`.
//!
//! Where a type is not known — an unresolved name, a class the vocabulary
//! does not declare, a collection element whose type the document does not
//! determine — the check is deferred to evaluation (Core II, *Static
//! checking*): the static check never reports what evaluation may accept.

use std::collections::{BTreeMap, BTreeSet};

use crate::algebra::version::{Version, VersionError};
use crate::core::{
    child_path, nearest_candidate, node_path, Diagnostic, Document, Node, Span, Value,
};
use crate::eval::expr::{self, Argument, BinaryOperator, Expr, Pattern, UnaryOperator};
use crate::eval::templates::{Parameter, Template, Templates};
use crate::lml::{SlotSchema, Vocabulary};

/// Statically check the expressions and template calls of a parsed document
/// against its resolved vocabulary, without evaluating it.
///
/// The check covers the `Value::Expression` slot values, the interpolations
/// of content and slot text, `let` bindings, `assert` expressions, loop and
/// conditional heads, and the bodies of `template` declarations. A document
/// with a type error reports it here without evaluating; a correct document
/// reports no diagnostic and evaluates unchanged.
pub fn check(document: &Document) -> Vec<Diagnostic> {
    let mut checker = Checker::new(document);
    checker.run();
    checker
        .diagnostics
        .extend(deprecation_diagnostics(document));
    checker
        .diagnostics
        .extend(crate::security::classify(document).diagnostics);
    checker
        .diagnostics
        .extend(crate::annotation::validate(document));
    checker.diagnostics
}

/// Report a use of a deprecated class or slot (`SG-Type-013`, R3; Extension 1,
/// *Versioning*): the message names the replacement the model declares, where
/// it names one, and the use remains valid. The check runs here, in the static
/// checker, and not at parse time, so a document using a deprecated
/// declaration still parses for the formatter and the language server.
fn deprecation_diagnostics(document: &Document) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    check_node_deprecation(
        &document.root,
        "document",
        &document.vocabulary,
        &mut diagnostics,
    );
    diagnostics
}

fn check_node_deprecation(
    node: &Node,
    path: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !crate::lml::is_table_data_block(node) && !crate::lml::is_unsupported_data_block(node) {
        if let Some((module_name, class_path)) = node.type_value.split_once('.') {
            if let Some(module) = vocabulary.module(module_name) {
                if let Some(class) = module.class(class_path) {
                    if let Some(deprecation) = &class.deprecation {
                        diagnostics.push(crate::lml::deprecation_diagnostic(
                            path,
                            None,
                            &node.type_value,
                            &format!("the class `{}`", node.type_value),
                            deprecation,
                            node.type_span_or_span(),
                        ));
                    }
                    for slot in class.slots.values() {
                        let Some(deprecation) = &slot.deprecation else {
                            continue;
                        };
                        let filled = node
                            .slots
                            .get(&slot.name)
                            .is_some_and(|value| !matches!(value, Value::Nil));
                        if !filled {
                            continue;
                        }
                        diagnostics.push(crate::lml::deprecation_diagnostic(
                            &format!("{path}.{}", slot.name),
                            Some(slot.name.clone()),
                            &class.type_value,
                            &format!("the slot `{}` of `{}`", slot.name, class.type_value),
                            deprecation,
                            node.slot_span(&slot.name),
                        ));
                    }
                }
            }
        }
    }
    for (slot, value) in &node.slots {
        check_value_deprecation(value, &format!("{path}.{slot}"), vocabulary, diagnostics);
    }
    for value in &node.content {
        match value {
            Value::Node(child) => {
                check_node_deprecation(child, &child_path(path, child), vocabulary, diagnostics)
            }
            other => check_value_deprecation(other, path, vocabulary, diagnostics),
        }
    }
}

fn check_value_deprecation(
    value: &Value,
    path: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(child) => {
            check_node_deprecation(child, &child_path(path, child), vocabulary, diagnostics)
        }
        Value::List(items) => {
            for item in items {
                check_value_deprecation(item, path, vocabulary, diagnostics);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                check_value_deprecation(item, path, vocabulary, diagnostics);
            }
        }
        _ => {}
    }
}

/// A static type inferred for an expression.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StaticType {
    Text,
    Number,
    Quantity,
    Boolean,
    Nil,
    Date,
    Time,
    DateTime,
    Duration,
    Interval,
    Version,
    Formula,
    List(Box<StaticType>),
    Map,
    Node(NodeType),
    Unknown,
}

impl StaticType {
    /// The description of the type in a diagnostic, matching the evaluator's
    /// `describe_value`.
    fn describe(&self) -> &'static str {
        match self {
            StaticType::Text => "a text",
            StaticType::Number => "a number",
            StaticType::Quantity => "a quantity",
            StaticType::Boolean => "a boolean",
            StaticType::Nil => "nil",
            StaticType::Date => "a date",
            StaticType::Time => "a time",
            StaticType::DateTime => "a datetime",
            StaticType::Duration => "a duration",
            StaticType::Interval => "an interval",
            StaticType::Version => "a version",
            StaticType::Formula => "a formula",
            StaticType::List(_) => "a list",
            StaticType::Map => "a map",
            StaticType::Node(_) => "a node",
            StaticType::Unknown => "a value",
        }
    }
}

/// The type of a node-typed value: its type value and the slots the concrete
/// nodes the value came from carry (the intersection, where there are
/// several).
#[derive(Debug, Clone, PartialEq, Eq)]
struct NodeType {
    type_value: String,
    known_slots: BTreeSet<String>,
}

impl NodeType {
    fn plain(type_value: impl Into<String>) -> Self {
        NodeType {
            type_value: type_value.into(),
            known_slots: BTreeSet::new(),
        }
    }

    fn from_node(node: &Node) -> Self {
        NodeType {
            type_value: node.type_value.clone(),
            known_slots: node.slots.keys().cloned().collect(),
        }
    }

    /// The common type of a set of concrete nodes: their type value when they
    /// share one, and the slots they all carry.
    fn from_nodes(nodes: &[&Node]) -> Option<Self> {
        let first = nodes.first()?;
        let type_value = first.type_value.clone();
        if !nodes.iter().all(|node| node.type_value == type_value) {
            return None;
        }
        let mut known_slots: BTreeSet<String> = first.slots.keys().cloned().collect();
        for node in &nodes[1..] {
            let slots: BTreeSet<String> = node.slots.keys().cloned().collect();
            known_slots = known_slots.intersection(&slots).cloned().collect();
        }
        Some(NodeType {
            type_value,
            known_slots,
        })
    }
}

/// The static result of an expression: its type and, where the expression
/// selects a slot of a closed enumeration type, the permitted values.
#[derive(Debug, Clone)]
struct Checked {
    ty: StaticType,
    closed: Option<Vec<String>>,
}

impl Checked {
    fn new(ty: StaticType) -> Self {
        Checked { ty, closed: None }
    }

    fn unknown() -> Self {
        Checked::new(StaticType::Unknown)
    }
}

/// One visible binding: its static type and, where known, its closed set of
/// permitted values.
#[derive(Debug, Clone)]
struct Binding {
    ty: StaticType,
    closed: Option<Vec<String>>,
}

/// The bindings visible to an expression: the document's `let` bindings, the
/// parameters of a template, loop variables and lambda parameters.
#[derive(Debug, Clone, Default)]
struct Env {
    bindings: BTreeMap<String, Binding>,
}

impl Env {
    fn insert(&mut self, name: impl Into<String>, ty: StaticType, closed: Option<Vec<String>>) {
        self.bindings.insert(name.into(), Binding { ty, closed });
    }
}

/// What `this` is in a static context.
#[derive(Debug, Clone)]
enum ThisRef<'a> {
    /// The concrete node in scope.
    Node(&'a Node),
    /// A type known without a concrete node (an element of a collection, a
    /// template parameter, a predicate's item).
    Static(StaticType),
    /// Not known statically: the caller's context (a template body).
    Unknown,
}

/// Where an expression is evaluated: `this`, `parent` and the path
/// diagnostics name.
#[derive(Debug, Clone)]
struct Site<'a> {
    this: ThisRef<'a>,
    parent: Option<&'a Node>,
    path: String,
}

impl<'a> Site<'a> {
    fn node(node: &'a Node, parent: Option<&'a Node>, path: String) -> Self {
        Site {
            this: ThisRef::Node(node),
            parent,
            path,
        }
    }

    fn this_node(&self) -> Option<&'a Node> {
        match self.this {
            ThisRef::Node(node) => Some(node),
            _ => None,
        }
    }

    fn this_type(&self) -> StaticType {
        match &self.this {
            ThisRef::Node(node) => StaticType::Node(NodeType::from_node(node)),
            ThisRef::Static(ty) => ty.clone(),
            ThisRef::Unknown => StaticType::Unknown,
        }
    }

    fn parent_type(&self) -> StaticType {
        match self.parent {
            Some(node) => StaticType::Node(NodeType::from_node(node)),
            None => StaticType::Unknown,
        }
    }
}

struct Checker<'a> {
    document: &'a Document,
    templates: Templates,
    functions: BTreeMap<String, crate::lml::FunctionSchema>,
    diagnostics: Vec<Diagnostic>,
    /// The source span of the expression or value being checked.
    current_span: Option<Span>,
}

impl<'a> Checker<'a> {
    fn new(document: &'a Document) -> Self {
        let mut functions = BTreeMap::new();
        for function in document.vocabulary.functions() {
            functions.entry(function.name.clone()).or_insert(function);
        }
        Checker {
            document,
            templates: Templates::from_document(document),
            functions,
            diagnostics: Vec::new(),
            current_span: None,
        }
    }

    /// Run `check` with the current span set to `span` where it is known.
    fn with_span<T>(&mut self, span: Option<Span>, check: impl FnOnce(&mut Self) -> T) -> T {
        let previous = self.current_span;
        if span.is_some() {
            self.current_span = span;
        }
        let result = check(self);
        self.current_span = previous;
        result
    }

    fn vocabulary(&self) -> &'a Vocabulary {
        &self.document.vocabulary
    }

    fn push_diagnostic(
        &mut self,
        code: &str,
        path: &str,
        slot: Option<String>,
        value: Option<String>,
        message: String,
    ) {
        self.push_diagnostic_with(code, path, slot, value, message, None, None);
    }

    /// Push a diagnostic carrying its constraint and suggestion (Extension 5,
    /// *The fields of a diagnostic*).
    #[allow(clippy::too_many_arguments)]
    fn push_diagnostic_with(
        &mut self,
        code: &str,
        path: &str,
        slot: Option<String>,
        value: Option<String>,
        message: String,
        constraint: Option<String>,
        suggestion: Option<String>,
    ) {
        self.diagnostics.push(Diagnostic {
            constraint,
            suggestion,
            code: code.to_string(),
            path: path.to_string(),
            slot,
            value,
            message,
            span: self.current_span,
        });
    }

    fn run(&mut self) {
        let document = self.document;
        crate::projections::validate_fonts(document, &mut self.diagnostics);
        crate::projections::validate_output_targets(document, &mut self.diagnostics);
        let mut env = Env::default();
        let mut lets: Vec<(&'a Node, String)> = Vec::new();
        collect_typed_with_path(&document.root, "let", "document", &mut lets);
        for (node, path) in lets {
            self.check_let(node, &path, &mut env);
        }
        self.check_templates(&env);
        self.check_model_functions();
        self.check_version_schemes();
        let root_site = Site::node(&document.root, None, "document".to_string());
        self.check_model_assertions(&root_site, &env);
        self.walk_node(&document.root, &root_site, &env);
    }

    /// Check the version-scheme declarations of the document (Extension 6,
    /// *Versions*): a scheme needs an identifier and a valid pattern
    /// (`SG-Type-002` for a missing required slot, `SG-Type-005` for a pattern
    /// or order that does not hold).
    fn check_version_schemes(&mut self) {
        let nodes = crate::algebra::version::scheme_nodes(self.document);
        for node in nodes {
            if let Err(error) = crate::algebra::VersionScheme::from_node(node) {
                let path =
                    node_path(&self.document.root, node).unwrap_or_else(|| "document".to_string());
                let code = if error.value.is_none() {
                    "SG-Type-002"
                } else {
                    "SG-Type-005"
                };
                self.diagnostics.push(Diagnostic {
                    constraint: Some(if error.value.is_none() {
                        format!("version.scheme.{}: required", error.slot)
                    } else {
                        format!("version.scheme.{}: a valid value", error.slot)
                    }),
                    suggestion: Some(match error.slot {
                        "id" => "Give the scheme an identifier.".to_string(),
                        "pattern" => {
                            "Write a pattern naming the components, e.g. major.minor.patch."
                                .to_string()
                        }
                        _ => "Name components of the pattern in comparison order.".to_string(),
                    }),
                    code: code.to_string(),
                    path: format!("{path}.{}", error.slot),
                    slot: Some(error.slot.to_string()),
                    value: error.value,
                    message: error.message,
                    span: node.slot_span(error.slot).or(node.span),
                });
            }
        }
    }

    /// Statically check the bodies of the functions the loaded model profiles
    /// declare, in an environment of their parameters.
    fn check_model_functions(&mut self) {
        let functions: Vec<crate::lml::FunctionSchema> = self.functions.values().cloned().collect();
        for function in functions {
            let mut env = Env::default();
            for (name, type_name) in &function.parameters {
                let ty = static_type_from_type_name(
                    self.vocabulary(),
                    "",
                    type_name.as_deref().unwrap_or(""),
                );
                env.insert(name.clone(), ty, None);
            }
            let path = format!("document.{}", function.name);
            let site = Site {
                this: ThisRef::Unknown,
                parent: None,
                path,
            };
            match expr::parse(&function.body) {
                Ok(expression) => {
                    self.check_expression(&expression, &site, &env, &site.path);
                }
                Err(diagnostic) => {
                    self.current_span = None;
                    self.diagnostics.push(diagnostic);
                }
            }
        }
    }

    /// Statically check the assertion expressions the loaded model profiles
    /// declare, in the document context.
    fn check_model_assertions(&mut self, site: &Site<'_>, env: &Env) {
        let assertions: Vec<(String, String)> =
            self.document
                .vocabulary
                .modules
                .values()
                .flat_map(|module| {
                    module.profiles.iter().flat_map(move |profile| {
                        profile.assertions.iter().map(move |assertion| {
                            (module.name.clone(), assertion.expression.clone())
                        })
                    })
                })
                .collect();
        for (module, text) in assertions {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            match expr::parse(text) {
                Ok(expression) => {
                    let path = format!("document.{module}.assert");
                    self.check_expression(&expression, site, env, &path);
                }
                Err(diagnostic) => {
                    self.current_span = None;
                    self.diagnostics.push(diagnostic);
                }
            }
        }
    }

    // ---- collecting the expressions of the document ----

    fn check_let(&mut self, node: &'a Node, path: &str, env: &mut Env) {
        let Some(Value::Text(name)) = node.slots.get("name") else {
            return;
        };
        let Some(Value::Text(text)) = node.content.first() else {
            return;
        };
        let site = Site {
            this: ThisRef::Node(&self.document.root),
            parent: None,
            path: path.to_string(),
        };
        let span = node.content_span(0).or(node.slot_span("name"));
        let checked = self.check_expression_text(text, &site, env, path, span);
        env.insert(name.clone(), checked.ty, checked.closed);
    }

    fn check_templates(&mut self, base_env: &Env) {
        let templates: Vec<Template> = self.templates.templates.values().cloned().collect();
        for template in templates {
            let declaration = &template.declaration;
            let path = node_path(&self.document.root, declaration)
                .unwrap_or_else(|| format!("document.{}", template.name));
            let mut env = base_env.clone();
            for parameter in &template.parameters {
                let ty = parameter_static_type(self.vocabulary(), parameter);
                env.insert(parameter.name.clone(), ty, None);
            }
            let site = Site {
                this: ThisRef::Unknown,
                parent: None,
                path: path.clone(),
            };
            for (key, value) in template.body_entries() {
                let span = declaration
                    .slot_spans
                    .get(&key)
                    .copied()
                    .or(declaration.span);
                self.walk_template_body_value(&value, &site, &env, &path, span);
            }
            for (index, value) in declaration.content.iter().enumerate() {
                let span = declaration.content_span(index);
                self.walk_content_value(value, &site, &env, false, span);
            }
        }
    }

    fn walk_node<'n>(&mut self, node: &'n Node, site: &Site<'n>, env: &Env) {
        self.check_algebra_values(node, &site.path);
        for (slot, value) in &node.slots {
            let slot_base = format!("{}.{}", site.path, slot);
            let span = node.slot_span(slot);
            self.walk_slot_value(value, site, env, &slot_base, span);
        }
        let literal_content = matches!(
            node.type_value.as_str(),
            "code" | "verbatim" | "raw" | "pseudocode"
        );
        for (index, value) in node.content.iter().enumerate() {
            let span = node.content_span(index);
            self.walk_content_value(value, site, env, literal_content, span);
        }
    }

    /// Check the values of Extension 6: a version node's scheme and value
    /// (`SG-Unresolved-005`, `SG-Type-005`), and the units of quantities the
    /// units model types (`SG-Unresolved-004`).
    fn check_algebra_values(&mut self, node: &Node, path: &str) {
        if node.type_value == "version" || node.type_value.ends_with(".version") {
            if let Some(Value::Text(scheme)) = node.slots.get("scheme") {
                let registry = crate::algebra::VersionRegistry::from_document(self.document);
                if !registry.is_known(scheme) {
                    let listing = registry.listing();
                    let suggestion = nearest_candidate(scheme, listing.split(", "))
                        .map(|nearest| format!("Use \"{nearest}\"."));
                    self.diagnostics.push(Diagnostic {
                        constraint: Some(format!("scheme: enum({listing})")),
                        suggestion,
                        code: "SG-Unresolved-005".to_string(),
                        path: format!("{path}.scheme"),
                        slot: Some("scheme".to_string()),
                        value: Some(scheme.clone()),
                        message: format!(
                            "the scheme `{scheme}` resolves to no version scheme; registered version schemes: {listing}"
                        ),
                        span: node.slot_span("scheme"),
                    });
                } else if let Some(Value::Text(value)) = node.slots.get("value") {
                    if let Err(VersionError::Invalid {
                        scheme,
                        value,
                        reason,
                    }) = Version::parse_in(&registry, scheme, value)
                    {
                        self.diagnostics.push(Diagnostic {
                            constraint: Some(format!("version({scheme})")),
                            suggestion: Some(format!("Correct the version: {reason}.")),
                            code: "SG-Type-005".to_string(),
                            path: format!("{path}.value"),
                            slot: Some("value".to_string()),
                            value: Some(value.clone()),
                            message: format!(
                                "the version string `{value}` does not parse under the `{scheme}` scheme: {reason}"
                            ),
                            span: node.slot_span("value"),
                        });
                    }
                }
            }
        }
        if let Some(class) = self.vocabulary().class(&node.type_value) {
            for slot in class.slots.values() {
                let type_name = slot.type_name.as_deref().unwrap_or("").trim();
                let base = type_name
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .trim_end_matches("[]")
                    .trim();
                if !base.eq_ignore_ascii_case("quantity") {
                    continue;
                }
                if let Some(value) = node.slots.get(&slot.name) {
                    self.check_quantity_value(
                        value,
                        &format!("{path}.{}", slot.name),
                        Some(slot.name.clone()),
                        node.slot_span(&slot.name),
                    );
                }
            }
        }
        if node.type_value == "units.quantity" || node.type_value == "unitsml.quantity" {
            for value in &node.content {
                if let Value::Text(text) = value {
                    self.check_quantity_text(text, path, None, node.span);
                }
            }
            if let Some(Value::Text(unit)) = node.slots.get("unit") {
                self.check_unit(
                    unit,
                    &format!("{path}.unit"),
                    Some("unit".to_string()),
                    node.slot_span("unit"),
                );
            }
        }
    }

    fn check_quantity_value(
        &mut self,
        value: &Value,
        path: &str,
        slot: Option<String>,
        span: Option<Span>,
    ) {
        match value {
            Value::Quantity(quantity) => {
                self.check_unit(&quantity.unit, path, slot, span);
            }
            Value::Text(text) => {
                self.check_quantity_text(text, path, slot, span);
            }
            Value::List(items) => {
                for item in items {
                    self.check_quantity_value(item, path, slot.clone(), span);
                }
            }
            _ => {}
        }
    }

    fn check_quantity_text(
        &mut self,
        text: &str,
        path: &str,
        slot: Option<String>,
        span: Option<Span>,
    ) {
        if let Ok(Expr::Quantity(quantity)) = expr::parse(text.trim()) {
            self.check_unit(&quantity.unit, path, slot, span);
        }
    }

    fn check_unit(&mut self, unit: &str, path: &str, slot: Option<String>, span: Option<Span>) {
        if let Some(unknown) = crate::algebra::units::unknown_unit(unit, self.document) {
            let candidates = crate::algebra::units::unit_candidates(self.document);
            let suggestion = nearest_candidate(&unknown, candidates.iter().map(String::as_str))
                .map(|nearest| format!("Use \"{nearest}\"."));
            self.diagnostics.push(Diagnostic {
                constraint: Some("unit: a unit symbol of the units model".to_string()),
                suggestion,
                code: "SG-Unresolved-004".to_string(),
                path: path.to_string(),
                slot,
                value: Some(unknown.clone()),
                message: format!("the unit `{unknown}` resolves to no unit of the units model"),
                span,
            });
        }
    }

    /// Walk a value held in a slot: an expression value, the interpolations
    /// of a text, or a nested node (whose path adds the slot name).
    fn walk_slot_value<'n>(
        &mut self,
        value: &'n Value,
        site: &Site<'n>,
        env: &Env,
        slot_base: &str,
        span: Option<Span>,
    ) {
        match value {
            Value::Expression(text) => {
                self.check_expression_text(text, site, env, &site.path, span);
            }
            Value::Text(text) => {
                self.check_text_interpolations(text, site, env, &site.path, span);
            }
            Value::List(items) => {
                for item in items {
                    self.walk_slot_value(item, site, env, slot_base, span);
                }
            }
            Value::Map(map) => {
                for item in map.values() {
                    self.walk_slot_value(item, site, env, slot_base, span);
                }
            }
            Value::Node(child) => {
                if matches!(child.type_value.as_str(), "template" | "view") {
                    return;
                }
                let path = child_path(slot_base, child);
                let child_site = Site {
                    this: ThisRef::Node(child),
                    parent: site.this_node(),
                    path,
                };
                self.walk_node(child, &child_site, env);
            }
            _ => {}
        }
    }

    fn walk_content_value<'n>(
        &mut self,
        value: &'n Value,
        site: &Site<'n>,
        env: &Env,
        literal: bool,
        span: Option<Span>,
    ) {
        match value {
            Value::Text(text) => {
                if !literal {
                    self.check_text_interpolations(text, site, env, &site.path, span);
                }
            }
            Value::Expression(text) => {
                self.check_expression_text(text, site, env, &site.path, span);
            }
            Value::List(items) => {
                for item in items {
                    self.walk_content_value(item, site, env, false, span);
                }
            }
            Value::Map(map) => {
                for item in map.values() {
                    self.walk_content_value(item, site, env, false, span);
                }
            }
            Value::Node(child) => self.walk_content_node(child, site, env),
            _ => {}
        }
    }

    fn walk_content_node<'n>(&mut self, child: &'n Node, site: &Site<'n>, env: &Env) {
        match child.type_value.as_str() {
            "template" | "view" | "let" => {}
            "assert" => {
                let path = child_path(&site.path, child);
                let Some(Value::Text(text)) = child.content.first() else {
                    return;
                };
                let assert_site = Site {
                    this: ThisRef::Unknown,
                    parent: None,
                    path: path.clone(),
                };
                let span = child.content_span(0);
                self.check_expression_text(text, &assert_site, env, &path, span);
            }
            "for" => self.check_for(child, site, env),
            "repeat" => self.check_repeat(child, site, env),
            "if" => self.check_if(child, site, env),
            "rule" => {
                if !matches!(child.slots.get("invoke"), Some(Value::Boolean(true))) {
                    for (index, value) in child.content.iter().enumerate() {
                        let span = child.content_span(index);
                        self.walk_content_value(value, site, env, false, span);
                    }
                }
            }
            _ => {
                let path = child_path(&site.path, child);
                let child_site = Site {
                    this: ThisRef::Node(child),
                    parent: site.this_node(),
                    path,
                };
                self.walk_node(child, &child_site, env);
            }
        }
    }

    fn check_for<'n>(&mut self, child: &'n Node, site: &Site<'n>, env: &Env) {
        let Some(Value::Text(head)) = child.slots.get("head") else {
            return;
        };
        let Some((variable, expression_text)) = parse_for_head(head) else {
            return;
        };
        let path = child_path(&site.path, child);
        let head_span = child.slot_span("head");
        let span = subspan_in(head_span, head, &expression_text);
        let checked = self.check_expression_text(&expression_text, site, env, &path, span);
        let element = match checked.ty {
            StaticType::List(element) => *element,
            _ => StaticType::Unknown,
        };
        let mut inner = env.clone();
        inner.insert(variable, element, None);
        inner.insert("loop", StaticType::Map, None);
        for (index, value) in child.content.iter().enumerate() {
            let span = child.content_span(index);
            self.walk_content_value(value, site, &inner, false, span);
        }
    }

    fn check_repeat<'n>(&mut self, child: &'n Node, site: &Site<'n>, env: &Env) {
        let Some(Value::Text(head)) = child.slots.get("head") else {
            return;
        };
        let Some((count_text, name)) = parse_repeat_head(head) else {
            return;
        };
        let path = child_path(&site.path, child);
        let head_span = child.slot_span("head");
        let span = subspan_in(head_span, head, &count_text);
        let _ = self.check_expression_text(&count_text, site, env, &path, span);
        let mut inner = env.clone();
        inner.insert("loop", StaticType::Map, None);
        if !name.is_empty() {
            inner.insert(name, StaticType::Map, None);
        }
        for (index, value) in child.content.iter().enumerate() {
            let span = child.content_span(index);
            self.walk_content_value(value, site, &inner, false, span);
        }
    }

    fn check_if<'n>(&mut self, child: &'n Node, site: &Site<'n>, env: &Env) {
        let Some(Value::Text(head)) = child.slots.get("head") else {
            return;
        };
        let Some(condition_text) = head.trim().strip_prefix("if") else {
            return;
        };
        let path = child_path(&site.path, child);
        let head_span = child.slot_span("head");
        let span = subspan_in(head_span, head, condition_text.trim());
        let checked = self.check_expression_text(condition_text.trim(), site, env, &path, span);
        self.with_span(span, |checker| checker.check_condition(&checked.ty, &path));
        for (index, value) in child.content.iter().enumerate() {
            let span = child.content_span(index);
            self.walk_content_value(value, site, env, false, span);
        }
    }

    fn walk_template_body_value<'n>(
        &mut self,
        value: &'n Value,
        site: &Site<'n>,
        env: &Env,
        path: &str,
        span: Option<Span>,
    ) {
        match value {
            Value::Expression(text) => {
                self.check_expression_text(text, site, env, path, span);
            }
            Value::Text(text) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    return;
                }
                if let Ok(expression) = expr::parse(trimmed) {
                    self.with_span(span, |checker| {
                        let _ = checker.check_expression(&expression, site, env, path);
                    });
                }
            }
            Value::List(items) => {
                for item in items {
                    self.walk_template_body_value(item, site, env, path, span);
                }
            }
            Value::Map(map) => {
                for item in map.values() {
                    self.walk_template_body_value(item, site, env, path, span);
                }
            }
            _ => {}
        }
    }

    fn check_text_interpolations(
        &mut self,
        text: &str,
        site: &Site<'_>,
        env: &Env,
        path: &str,
        span: Option<Span>,
    ) {
        if !text.contains('{') {
            return;
        }
        let chars: Vec<char> = text.chars().collect();
        let mut index = 0usize;
        while index < chars.len() {
            let character = chars[index];
            if character == '\\' && index + 1 < chars.len() {
                index += 2;
                continue;
            }
            if character != '{' {
                index += 1;
                continue;
            }
            let Some(end) = matching_brace(&chars, index) else {
                return;
            };
            let inner: String = chars[index + 1..end].iter().collect();
            let trimmed = inner.trim();
            if !trimmed.is_empty()
                && !trimmed.starts_with("type:")
                && !crate::annotation::is_entry(trimmed)
                && !crate::annotation::is_marker_token(trimmed)
            {
                let inner_start = index + 1;
                let leading = inner.chars().take_while(|c| c.is_whitespace()).count();
                let expression_span = span.and_then(|span| {
                    span.subspan(text, inner_start + leading, trimmed.chars().count())
                });
                self.check_expression_text(trimmed, site, env, path, expression_span.or(span));
            }
            index = end + 1;
        }
    }

    // ---- expression checking ----

    fn check_expression_text(
        &mut self,
        text: &str,
        site: &Site<'_>,
        env: &Env,
        path: &str,
        span: Option<Span>,
    ) -> Checked {
        self.with_span(span, |checker| match expr::parse(text) {
            Ok(expression) => checker.check_expression(&expression, site, env, path),
            Err(_) => Checked::unknown(),
        })
    }

    fn check_expression(
        &mut self,
        expression: &Expr,
        site: &Site<'_>,
        env: &Env,
        path: &str,
    ) -> Checked {
        match expression {
            Expr::Number(_) => Checked::new(StaticType::Number),
            Expr::Quantity(quantity) => {
                if let Some(unit) =
                    crate::algebra::units::unknown_unit(&quantity.unit, self.document)
                {
                    let candidates = crate::algebra::units::unit_candidates(self.document);
                    let suggestion =
                        nearest_candidate(&unit, candidates.iter().map(String::as_str))
                            .map(|nearest| format!("Use \"{nearest}\"."));
                    self.push_diagnostic_with(
                        "SG-Unresolved-004",
                        path,
                        None,
                        Some(unit.clone()),
                        format!("the unit `{unit}` resolves to no unit of the units model"),
                        Some("unit: a unit symbol of the units model".to_string()),
                        suggestion,
                    );
                }
                Checked::new(StaticType::Quantity)
            }
            Expr::Temporal(temporal) => Checked::new(static_type_of_temporal(temporal)),
            Expr::Interval(_) => Checked::new(StaticType::Interval),
            Expr::Text(_) => Checked::new(StaticType::Text),
            Expr::Boolean(_) => Checked::new(StaticType::Boolean),
            Expr::Nil => Checked::new(StaticType::Nil),
            Expr::Reference(reference) => match find_node_by_id(&self.document.root, reference) {
                Some(node) => Checked::new(StaticType::Node(NodeType::from_node(node))),
                None => Checked::unknown(),
            },
            Expr::List(items) => {
                let mut element: Option<StaticType> = None;
                for item in items {
                    let checked = self.check_expression(item, site, env, path);
                    element = Some(match element {
                        None => checked.ty,
                        Some(previous) => join_types(previous, checked.ty),
                    });
                }
                Checked::new(StaticType::List(Box::new(
                    element.unwrap_or(StaticType::Unknown),
                )))
            }
            Expr::Name(name) => self.check_name(name, site, env),
            Expr::Step { target, name } => {
                let target_checked = self.check_expression(target, site, env, path);
                self.step_checked(target_checked, name, path)
            }
            Expr::Index { target, index } => {
                let target_checked = self.check_expression(target, site, env, path);
                let index_checked = self.check_expression(index, site, env, path);
                if !matches!(index_checked.ty, StaticType::Number | StaticType::Unknown) {
                    self.push_diagnostic(
                        "SG-Type-001",
                        path,
                        None,
                        None,
                        "an index must be an integer".to_string(),
                    );
                }
                match target_checked.ty {
                    StaticType::List(element) => Checked {
                        ty: *element,
                        closed: target_checked.closed,
                    },
                    _ => Checked::unknown(),
                }
            }
            Expr::Predicate { target, predicate } | Expr::Where { target, predicate } => {
                let target_checked = self.check_expression(target, site, env, path);
                let element = match target_checked.ty {
                    StaticType::List(element) => *element,
                    _ => StaticType::Unknown,
                };
                let inner_site = Site {
                    this: ThisRef::Static(element.clone()),
                    parent: site.parent,
                    path: site.path.clone(),
                };
                let predicate_checked = self.check_expression(predicate, &inner_site, env, path);
                self.check_condition(&predicate_checked.ty, path);
                Checked::new(StaticType::List(Box::new(element)))
            }
            Expr::Call {
                callee,
                args,
                block,
            } => self.check_call(callee, args, block.as_deref(), site, env, path),
            Expr::Unary { operator, operand } => {
                let checked = self.check_expression(operand, site, env, path);
                match operator {
                    UnaryOperator::Negate => {
                        let ty = match checked.ty {
                            StaticType::Number => StaticType::Number,
                            StaticType::Quantity => StaticType::Quantity,
                            StaticType::Unknown => StaticType::Unknown,
                            other => {
                                self.push_diagnostic(
                                    "SG-Type-001",
                                    path,
                                    None,
                                    None,
                                    format!("expected a number, got {}", other.describe()),
                                );
                                StaticType::Unknown
                            }
                        };
                        Checked::new(ty)
                    }
                    UnaryOperator::Not => {
                        self.check_condition(&checked.ty, path);
                        Checked::new(StaticType::Boolean)
                    }
                }
            }
            Expr::Binary {
                operator,
                left,
                right,
            } => self.check_binary(*operator, left, right, site, env, path),
            Expr::Pipeline { value, operation } => {
                self.check_pipeline(value, operation, site, env, path)
            }
            Expr::If {
                condition,
                then,
                otherwise,
            } => {
                let condition_checked = self.check_expression(condition, site, env, path);
                self.check_condition(&condition_checked.ty, path);
                let then_checked = self.check_expression(then, site, env, path);
                let otherwise_checked = self.check_expression(otherwise, site, env, path);
                Checked::new(join_types(then_checked.ty, otherwise_checked.ty))
            }
            Expr::Match {
                value,
                arms,
                otherwise,
            } => {
                let value_checked = self.check_expression(value, site, env, path);
                let mut result: Option<StaticType> = None;
                for arm in arms {
                    let arm_checked = self.check_expression(&arm.result, site, env, path);
                    result = Some(match result {
                        None => arm_checked.ty,
                        Some(previous) => join_types(previous, arm_checked.ty),
                    });
                }
                if let Some(otherwise) = otherwise {
                    let otherwise_checked = self.check_expression(otherwise, site, env, path);
                    result = Some(match result {
                        None => otherwise_checked.ty,
                        Some(previous) => join_types(previous, otherwise_checked.ty),
                    });
                }
                if otherwise.is_none() {
                    if let Some(values) = &value_checked.closed {
                        let missing: Vec<String> = values
                            .iter()
                            .filter(|permitted| {
                                !arms.iter().any(|arm| {
                                    let Pattern::Literal(literal) = &arm.pattern;
                                    literal_covers(literal, permitted)
                                })
                            })
                            .cloned()
                            .collect();
                        if !missing.is_empty() {
                            let listed = missing
                                .iter()
                                .map(|value| format!("`{value}`"))
                                .collect::<Vec<_>>()
                                .join(", ");
                            self.push_diagnostic_with(
                                "SG-Type-014",
                                path,
                                None,
                                Some(missing.join(", ")),
                                format!(
                                    "the match is not exhaustive: no arm matches {listed} \
                                     and there is no `else`"
                                ),
                                Some(format!(
                                    "match: exhaustive over enum({})",
                                    values.join(", ")
                                )),
                                Some(format!("Add an arm for `{}` or an `else`.", missing[0])),
                            );
                        }
                    }
                }
                Checked::new(result.unwrap_or(StaticType::Unknown))
            }
            Expr::Lambda { parameters, body } => {
                let mut inner = env.clone();
                for parameter in parameters {
                    inner.insert(parameter.clone(), StaticType::Unknown, None);
                }
                let _ = self.check_expression(body, site, &inner, path);
                Checked::unknown()
            }
        }
    }

    fn check_name(&mut self, name: &str, site: &Site<'_>, env: &Env) -> Checked {
        match name {
            "this" | "self" => return Checked::new(site.this_type()),
            "root" | "doc" => {
                return Checked::new(StaticType::Node(NodeType::from_node(&self.document.root)));
            }
            "parent" => return Checked::new(site.parent_type()),
            "sections" => {
                return Checked::new(StaticType::List(Box::new(sections_element_type(
                    self.document,
                ))));
            }
            "modules" | "types" => return Checked::new(StaticType::Map),
            _ => {}
        }
        if let Some(binding) = env.bindings.get(name) {
            return Checked {
                ty: binding.ty.clone(),
                closed: binding.closed.clone(),
            };
        }
        let vocabulary = self.vocabulary();
        match &site.this {
            ThisRef::Node(node) => {
                if let Some(slot) = vocabulary
                    .class(&node.type_value)
                    .and_then(|class| class.slots.get(name))
                {
                    return Checked {
                        ty: slot_static_type(vocabulary, &node.type_value, slot),
                        closed: slot_closed_values(slot),
                    };
                }
                if let Some(value) = node.slots.get(name) {
                    return Checked::new(static_type_of_value(value, &self.document.root));
                }
                if matches!(name, "type" | "id" | "locale") {
                    return Checked::new(StaticType::Text);
                }
            }
            ThisRef::Static(StaticType::Node(node_type)) => {
                if let Some(slot) = vocabulary
                    .class(&node_type.type_value)
                    .and_then(|class| class.slots.get(name))
                {
                    return Checked {
                        ty: slot_static_type(vocabulary, &node_type.type_value, slot),
                        closed: slot_closed_values(slot),
                    };
                }
                if matches!(name, "type" | "id" | "locale") {
                    return Checked::new(StaticType::Text);
                }
            }
            ThisRef::Static(StaticType::List(element)) => {
                // An unqualified name on a list applies the step over the
                // items, as the evaluator does for `sections.title`.
                if matches!(element.as_ref(), StaticType::Node(_)) {
                    let checked = self.step_checked(
                        Checked::new(StaticType::List(element.clone())),
                        name,
                        &site.path,
                    );
                    return checked;
                }
            }
            _ => {}
        }
        Checked::unknown()
    }

    fn step_checked(&mut self, receiver: Checked, name: &str, path: &str) -> Checked {
        match receiver.ty {
            StaticType::Node(node_type) => self.step_node(&node_type, name, path),
            StaticType::List(element) => match element.as_ref() {
                StaticType::Node(node_type) => {
                    let stepped = self.step_node(node_type, name, path);
                    Checked::new(StaticType::List(Box::new(stepped.ty)))
                }
                _ => Checked::unknown(),
            },
            _ => Checked::unknown(),
        }
    }

    fn step_node(&mut self, node_type: &NodeType, name: &str, path: &str) -> Checked {
        if name == "*" {
            return Checked::new(StaticType::List(Box::new(StaticType::Unknown)));
        }
        match name {
            "type" | "id" | "locale" | "path" => return Checked::new(StaticType::Text),
            "sections" => {
                return Checked::new(StaticType::List(Box::new(StaticType::Unknown)));
            }
            _ => {}
        }
        let vocabulary = self.vocabulary();
        match vocabulary.class(&node_type.type_value) {
            Some(class) => {
                if let Some(slot) = class.slots.get(name) {
                    return Checked {
                        ty: slot_static_type(vocabulary, &node_type.type_value, slot),
                        closed: slot_closed_values(slot),
                    };
                }
                if node_type.known_slots.contains(name) {
                    return Checked::unknown();
                }
                let declared: Vec<&str> = class.slots.keys().map(String::as_str).collect();
                let suggestion = nearest_candidate(name, declared.iter().copied())
                    .map(|nearest| format!("Use \"{nearest}\"."));
                self.push_diagnostic_with(
                    "SG-Unresolved-002",
                    path,
                    Some(name.to_string()),
                    None,
                    format!("`{name}` resolves to no slot of the node's type"),
                    Some(format!(
                        "{}.slots: enum({})",
                        class.type_value,
                        declared.join(", ")
                    )),
                    suggestion,
                );
                Checked::unknown()
            }
            None => Checked::unknown(),
        }
    }

    fn check_condition(&mut self, ty: &StaticType, path: &str) {
        if !matches!(ty, StaticType::Boolean | StaticType::Unknown) {
            self.push_diagnostic_with(
                "SG-Type-010",
                path,
                None,
                None,
                format!("a condition is not a boolean (got {})", ty.describe()),
                Some("condition: boolean".to_string()),
                Some("Write an expression that yields `true` or `false`.".to_string()),
            );
        }
    }

    fn check_binary(
        &mut self,
        operator: BinaryOperator,
        left: &Expr,
        right: &Expr,
        site: &Site<'_>,
        env: &Env,
        path: &str,
    ) -> Checked {
        if operator == BinaryOperator::Subtype {
            // The right side names a type value, not a value to walk.
            let left_checked = self.check_expression(left, site, env, path);
            if !matches!(left_checked.ty, StaticType::Text | StaticType::Unknown) {
                self.push_diagnostic(
                    "SG-Type-001",
                    path,
                    None,
                    None,
                    "`<:` tests a type value".to_string(),
                );
            }
            return Checked::new(StaticType::Boolean);
        }
        let left_checked = self.check_expression(left, site, env, path);
        let right_checked = self.check_expression(right, site, env, path);
        let left_ty = left_checked.ty;
        let right_ty = right_checked.ty;
        match operator {
            BinaryOperator::Coalesce => {
                let ty = if matches!(left_ty, StaticType::Nil) {
                    right_ty
                } else if matches!(left_ty, StaticType::Unknown) {
                    StaticType::Unknown
                } else {
                    left_ty
                };
                Checked::new(ty)
            }
            BinaryOperator::And | BinaryOperator::Or => {
                self.check_condition(&left_ty, path);
                self.check_condition(&right_ty, path);
                Checked::new(StaticType::Boolean)
            }
            BinaryOperator::Subtype => Checked::new(StaticType::Boolean),
            BinaryOperator::Matches => {
                if !matches!(left_ty, StaticType::Text | StaticType::Unknown)
                    || !matches!(right_ty, StaticType::Text | StaticType::Unknown)
                {
                    self.push_diagnostic(
                        "SG-Type-001",
                        path,
                        None,
                        None,
                        "`~=` compares a type value with a type pattern".to_string(),
                    );
                }
                Checked::new(StaticType::Boolean)
            }
            BinaryOperator::In | BinaryOperator::NotIn => {
                if !matches!(
                    right_ty,
                    StaticType::List(_)
                        | StaticType::Text
                        | StaticType::Interval
                        | StaticType::Unknown
                ) {
                    self.push_diagnostic(
                        "SG-Type-001",
                        path,
                        None,
                        None,
                        format!(
                            "`in` looks in a list, a text or an interval, not {}",
                            right_ty.describe()
                        ),
                    );
                }
                Checked::new(StaticType::Boolean)
            }
            BinaryOperator::Eq | BinaryOperator::Ne => Checked::new(StaticType::Boolean),
            BinaryOperator::Lt | BinaryOperator::Le | BinaryOperator::Gt | BinaryOperator::Ge => {
                if !matches!(left_ty, StaticType::Unknown)
                    && !matches!(right_ty, StaticType::Unknown)
                {
                    let ordered = matches!(
                        (&left_ty, &right_ty),
                        (StaticType::Number, StaticType::Number)
                            | (StaticType::Text, StaticType::Text)
                            | (StaticType::Quantity, StaticType::Quantity)
                            | (StaticType::Date, StaticType::Date)
                            | (StaticType::Time, StaticType::Time)
                            | (StaticType::DateTime, StaticType::DateTime)
                            | (StaticType::Duration, StaticType::Duration)
                            | (StaticType::Version, StaticType::Version)
                    );
                    if !ordered {
                        self.push_diagnostic(
                            "SG-Type-001",
                            path,
                            None,
                            None,
                            format!(
                                "cannot order {} and {}",
                                left_ty.describe(),
                                right_ty.describe()
                            ),
                        );
                    }
                }
                Checked::new(StaticType::Boolean)
            }
            BinaryOperator::Add
            | BinaryOperator::Subtract
            | BinaryOperator::Multiply
            | BinaryOperator::Divide
            | BinaryOperator::Modulo
            | BinaryOperator::Power => {
                let symbol = binary_symbol(operator);
                match arithmetic_result(operator, &left_ty, &right_ty) {
                    Some(ty) => Checked::new(ty),
                    None => {
                        if !matches!(left_ty, StaticType::Unknown)
                            && !matches!(right_ty, StaticType::Unknown)
                        {
                            self.push_diagnostic(
                                "SG-Type-001",
                                path,
                                None,
                                None,
                                format!(
                                    "`{symbol}` cannot apply to {} and {}",
                                    left_ty.describe(),
                                    right_ty.describe()
                                ),
                            );
                        }
                        Checked::unknown()
                    }
                }
            }
            BinaryOperator::Range | BinaryOperator::RangeExclusive => {
                let valid = matches!(
                    (&left_ty, &right_ty),
                    (StaticType::Number, StaticType::Number)
                        | (StaticType::Date, StaticType::Date)
                        | (StaticType::Unknown, _)
                        | (_, StaticType::Unknown)
                );
                if !valid {
                    self.push_diagnostic(
                        "SG-Type-001",
                        path,
                        None,
                        None,
                        format!(
                            "`{}` takes a number or a date at both ends, not {} and {}",
                            binary_symbol(operator),
                            left_ty.describe(),
                            right_ty.describe()
                        ),
                    );
                }
                let element = if matches!(left_ty, StaticType::Date)
                    || matches!(right_ty, StaticType::Date)
                {
                    StaticType::Date
                } else {
                    StaticType::Number
                };
                Checked::new(StaticType::List(Box::new(element)))
            }
        }
    }

    fn check_pipeline(
        &mut self,
        value: &Expr,
        operation: &Expr,
        site: &Site<'_>,
        env: &Env,
        path: &str,
    ) -> Checked {
        let value_checked = self.check_expression(value, site, env, path);
        match operation {
            Expr::Name(name) => Checked::new(builtin_function_result(name, &[value_checked.ty])),
            Expr::Call { callee, args, .. } => {
                let Expr::Name(name) = callee.as_ref() else {
                    return Checked::unknown();
                };
                let has_lambda = args
                    .iter()
                    .any(|argument| matches!(argument.value, Expr::Lambda { .. }));
                if has_lambda || name == "sort" {
                    return self.check_list_function(
                        name,
                        args,
                        site,
                        env,
                        path,
                        Some(value_checked),
                    );
                }
                let mut types = vec![value_checked.ty];
                for argument in args {
                    let checked = self.check_expression(&argument.value, site, env, path);
                    types.push(checked.ty);
                }
                Checked::new(builtin_function_result(name, &types))
            }
            _ => Checked::unknown(),
        }
    }

    fn check_call(
        &mut self,
        callee: &Expr,
        args: &[Argument],
        block: Option<&str>,
        site: &Site<'_>,
        env: &Env,
        path: &str,
    ) -> Checked {
        if let Expr::Name(name) = callee {
            if let Some(template) = self.templates.template(name).cloned() {
                let mut checks = Vec::new();
                for argument in args {
                    checks.push(self.check_expression(&argument.value, site, env, path));
                }
                self.check_template_call(&template, args, &checks, block, path);
                return Checked::new(self.template_result_type(&template));
            }
            if name == "project" && block.is_none() {
                for argument in args {
                    let _ = self.check_expression(&argument.value, site, env, path);
                }
                return Checked::unknown();
            }
            if let Some(function) = self.functions.get(name).cloned() {
                return self.check_model_function_call(&function, args, site, env, path);
            }
            let has_lambda = args
                .iter()
                .any(|argument| matches!(argument.value, Expr::Lambda { .. }));
            if has_lambda {
                return self.check_list_function(name, args, site, env, path, None);
            }
            let mut types = Vec::new();
            for argument in args {
                let checked = self.check_expression(&argument.value, site, env, path);
                types.push(checked.ty);
            }
            return Checked::new(builtin_function_result(name, &types));
        }
        if let Expr::Step { target, name } = callee {
            if let Some(dotted) = type_name(callee) {
                if let Some(function) = self.functions.get(&dotted).cloned() {
                    return self.check_model_function_call(&function, args, site, env, path);
                }
                if let Some(template) = self.templates.template(&dotted).cloned() {
                    let mut checks = Vec::new();
                    for argument in args {
                        checks.push(self.check_expression(&argument.value, site, env, path));
                    }
                    self.check_template_call(&template, args, &checks, block, path);
                    return Checked::new(self.template_result_type(&template));
                }
            }
            if type_name(callee).as_deref() == Some("model.describe") {
                for argument in args {
                    let _ = self.check_expression(&argument.value, site, env, path);
                }
                return Checked::new(StaticType::Map);
            }
            if let Some(dotted) = type_name(callee) {
                if let Some((root, _)) = dotted.split_once('.') {
                    if self.vocabulary().has_module(root)
                        && !self.callee_root_is_bound(root, site, env)
                    {
                        for argument in args {
                            let _ = self.check_expression(&argument.value, site, env, path);
                        }
                        let declared: Vec<&str> = self
                            .functions
                            .keys()
                            .map(String::as_str)
                            .filter(|function| !function.starts_with("builtin"))
                            .collect();
                        let called = dotted.strip_prefix(&format!("{root}.")).unwrap_or(&dotted);
                        let suggestion = nearest_candidate(called, declared.iter().copied())
                            .map(|nearest| format!("Use \"{root}.{nearest}\"."));
                        self.push_diagnostic_with(
                            "SG-Unresolved-010",
                            path,
                            None,
                            Some(dotted.clone()),
                            format!(
                                "`{dotted}` resolves to no function declared by the model `{root}`"
                            ),
                            Some(format!("{root}.function: enum({})", declared.join(", "))),
                            suggestion,
                        );
                        return Checked::unknown();
                    }
                }
            }
            let receiver = self.check_expression(target, site, env, path);
            let mut types = vec![receiver.ty];
            for argument in args {
                let checked = self.check_expression(&argument.value, site, env, path);
                types.push(checked.ty);
            }
            return Checked::new(builtin_function_result(name, &types));
        }
        let _ = self.check_expression(callee, site, env, path);
        for argument in args {
            let _ = self.check_expression(&argument.value, site, env, path);
        }
        Checked::unknown()
    }

    /// Whether the root name of a dotted callee is bound in the checked
    /// context, so it is a receiver expression rather than a model module.
    fn callee_root_is_bound(&self, name: &str, site: &Site<'_>, env: &Env) -> bool {
        if env.bindings.contains_key(name)
            || matches!(
                name,
                "this" | "self" | "root" | "doc" | "parent" | "sections" | "modules" | "types"
            )
        {
            return true;
        }
        if let Some(node) = site.this_node() {
            if node.slots.contains_key(name) {
                return true;
            }
        }
        if let ThisRef::Static(StaticType::Node(node_type)) = &site.this {
            if node_type.known_slots.contains(name) {
                return true;
            }
        }
        false
    }

    /// Check a call of a function a loaded model profile declares against its
    /// signature (`SG-Type-011`): named and positional arguments, arity and
    /// parameter types; the checked type is the declared result type.
    fn check_model_function_call(
        &mut self,
        function: &crate::lml::FunctionSchema,
        args: &[Argument],
        site: &Site<'_>,
        env: &Env,
        path: &str,
    ) -> Checked {
        let mut checks = Vec::new();
        for argument in args {
            checks.push(self.check_expression(&argument.value, site, env, path));
        }
        let parameters = &function.parameters;
        if args.len() > parameters.len() {
            self.push_diagnostic(
                "SG-Type-011",
                path,
                None,
                Some(function.name.clone()),
                format!(
                    "the function `{}` takes {} parameter(s), got {} argument(s)",
                    function.name,
                    parameters.len(),
                    args.len()
                ),
            );
        }
        let mut bound: BTreeMap<String, StaticType> = BTreeMap::new();
        let mut positional = 0usize;
        for (index, argument) in args.iter().enumerate() {
            let ty = checks
                .get(index)
                .map(|checked| checked.ty.clone())
                .unwrap_or(StaticType::Unknown);
            match argument.name.as_ref() {
                Some(name) => {
                    if !parameters.iter().any(|(parameter, _)| parameter == name) {
                        self.push_diagnostic(
                            "SG-Type-011",
                            path,
                            Some(name.clone()),
                            Some(function.name.clone()),
                            format!("the function `{}` has no parameter `{name}`", function.name),
                        );
                    } else {
                        bound.insert(name.clone(), ty);
                    }
                }
                None => {
                    while positional < parameters.len()
                        && bound.contains_key(&parameters[positional].0)
                    {
                        positional += 1;
                    }
                    if positional < parameters.len() {
                        bound.insert(parameters[positional].0.clone(), ty);
                    }
                }
            }
        }
        for (name, type_name) in parameters {
            let Some(ty) = bound.get(name) else {
                self.push_diagnostic(
                    "SG-Type-011",
                    path,
                    Some(name.clone()),
                    Some(function.name.clone()),
                    format!(
                        "the function `{}` requires the argument `{name}`",
                        function.name
                    ),
                );
                continue;
            };
            if let Some(type_name) = type_name {
                if let Err(required) = check_static_argument(self.vocabulary(), ty, type_name) {
                    self.push_diagnostic(
                        "SG-Type-011",
                        path,
                        Some(name.clone()),
                        Some(function.name.clone()),
                        format!(
                            "the argument `{name}` of `{}` is {}, not a `{required}`",
                            function.name,
                            static_value_description(ty)
                        ),
                    );
                }
            }
        }
        let result = match function.returns.as_deref() {
            Some(returns) if !returns.trim().is_empty() => {
                static_type_from_type_name(self.vocabulary(), "", returns)
            }
            _ => StaticType::Unknown,
        };
        Checked::new(result)
    }

    /// The higher-order functions: `filter(list, (x) -> …)`,
    /// `map(list, (x) -> …)` and `sort(list, by: …)`, in the call form
    /// (`pipeline` is `None`) or the pipeline form.
    fn check_list_function(
        &mut self,
        name: &str,
        args: &[Argument],
        site: &Site<'_>,
        env: &Env,
        path: &str,
        pipeline: Option<Checked>,
    ) -> Checked {
        let mut value_ty: Option<StaticType> = pipeline.as_ref().map(|checked| checked.ty.clone());
        let mut lambda: Option<(&Vec<String>, &Expr)> = None;
        for argument in args {
            match &argument.value {
                Expr::Lambda { parameters, body } => {
                    if lambda.is_none() {
                        lambda = Some((parameters, body));
                    }
                }
                _ => {
                    let checked = self.check_expression(&argument.value, site, env, path);
                    if value_ty.is_none() {
                        value_ty = Some(checked.ty);
                    }
                }
            }
        }
        let list_element = match value_ty {
            Some(StaticType::List(element)) => *element,
            _ => StaticType::Unknown,
        };
        if name == "sort" {
            return Checked::new(StaticType::List(Box::new(list_element)));
        }
        if !matches!(name, "filter" | "map") {
            if let Some((parameters, body)) = lambda {
                let mut inner = env.clone();
                for parameter in parameters {
                    inner.insert(parameter.clone(), StaticType::Unknown, None);
                }
                let _ = self.check_expression(body, site, &inner, path);
            }
            return Checked::unknown();
        }
        let Some((parameters, body)) = lambda else {
            return Checked::unknown();
        };
        let parameter = parameters
            .first()
            .cloned()
            .unwrap_or_else(|| "it".to_string());
        let mut inner = env.clone();
        inner.insert(parameter, list_element.clone(), None);
        let body_checked = self.check_expression(body, site, &inner, path);
        if name == "filter" {
            self.check_condition(&body_checked.ty, path);
            Checked::new(StaticType::List(Box::new(list_element)))
        } else {
            Checked::new(StaticType::List(Box::new(body_checked.ty)))
        }
    }

    fn check_template_call(
        &mut self,
        template: &Template,
        args: &[Argument],
        checks: &[Checked],
        block: Option<&str>,
        path: &str,
    ) {
        let parameters = &template.parameters;
        if checks.len() > parameters.len() {
            self.push_diagnostic(
                "SG-Type-011",
                path,
                None,
                Some(template.name.clone()),
                format!(
                    "the template `{}` takes {} parameter(s), got {} argument(s)",
                    template.name,
                    parameters.len(),
                    checks.len()
                ),
            );
            return;
        }
        let mut bound: Vec<Option<usize>> = vec![None; parameters.len()];
        let mut positional = 0usize;
        for (index, argument) in args.iter().enumerate() {
            match &argument.name {
                Some(name) => {
                    if let Some(position) = parameters
                        .iter()
                        .position(|parameter| &parameter.name == name)
                    {
                        bound[position] = Some(index);
                    } else {
                        self.push_diagnostic(
                            "SG-Type-011",
                            path,
                            Some(name.clone()),
                            Some(template.name.clone()),
                            format!("the template `{}` has no parameter `{name}`", template.name),
                        );
                    }
                }
                None => {
                    while positional < parameters.len() && bound[positional].is_some() {
                        positional += 1;
                    }
                    if positional >= parameters.len() {
                        self.push_diagnostic(
                            "SG-Type-011",
                            path,
                            None,
                            Some(template.name.clone()),
                            format!(
                                "the template `{}` takes {} parameter(s), got {} argument(s)",
                                template.name,
                                parameters.len(),
                                checks.len()
                            ),
                        );
                        return;
                    }
                    bound[positional] = Some(index);
                    positional += 1;
                }
            }
        }
        for (position, parameter) in parameters.iter().enumerate() {
            if bound[position].is_some() {
                continue;
            }
            if parameter.default.is_some() || parameter.is_content() {
                continue;
            }
            self.push_diagnostic(
                "SG-Type-011",
                path,
                Some(parameter.name.clone()),
                Some(template.name.clone()),
                format!(
                    "the template `{}` is missing the parameter `{}`",
                    template.name, parameter.name
                ),
            );
        }
        if block.is_some() && !parameters.iter().any(|parameter| parameter.is_content()) {
            self.push_diagnostic(
                "SG-Type-011",
                path,
                None,
                Some(template.name.clone()),
                format!(
                    "the template `{}` declares no block parameter",
                    template.name
                ),
            );
        }
        for (position, parameter) in parameters.iter().enumerate() {
            let Some(index) = bound[position] else {
                continue;
            };
            let type_name = parameter.type_name.as_deref().unwrap_or("");
            if let Err(required) =
                check_static_argument(self.vocabulary(), &checks[index].ty, type_name)
            {
                let found = static_value_description(&checks[index].ty);
                self.push_diagnostic(
                    "SG-Type-011",
                    path,
                    Some(parameter.name.clone()),
                    Some(required.clone()),
                    format!(
                        "the parameter `{}` of the template `{}` requires `{required}`, got {found}",
                        parameter.name, template.name
                    ),
                );
            }
        }
    }

    fn template_result_type(&self, template: &Template) -> StaticType {
        let result = template.result_type.trim();
        let ty = if result.is_empty() || result == "node" {
            StaticType::Unknown
        } else {
            static_type_from_type_name(self.vocabulary(), "", result)
        };
        if template.result_is_list {
            StaticType::List(Box::new(ty))
        } else {
            ty
        }
    }
}

// ---- type helpers ----

fn subspan_in(span: Option<Span>, text: &str, needle: &str) -> Option<Span> {
    let span = span?;
    let byte = text.find(needle)?;
    let char_offset = text[..byte].chars().count();
    span.subspan(text, char_offset, needle.chars().count())
}

fn join_types(left: StaticType, right: StaticType) -> StaticType {
    if left == right {
        left
    } else {
        StaticType::Unknown
    }
}

fn collection_type_name(type_name: &str) -> (&str, bool) {
    let trimmed = type_name.trim();
    if let Some(inner) = trimmed.strip_suffix("[]") {
        return (inner.trim(), true);
    }
    if let Some(inner) = trimmed
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
    {
        return (inner.trim(), true);
    }
    (trimmed, false)
}

/// The static type a declared type name names.
fn static_type_from_type_name(
    vocabulary: &Vocabulary,
    owner_type: &str,
    type_name: &str,
) -> StaticType {
    let (base, is_collection) = collection_type_name(type_name);
    let element = static_type_from_plain_type_name(vocabulary, owner_type, base);
    if is_collection {
        StaticType::List(Box::new(element))
    } else {
        element
    }
}

fn static_type_from_plain_type_name(
    vocabulary: &Vocabulary,
    owner_type: &str,
    name: &str,
) -> StaticType {
    let name = name.trim();
    if name.is_empty() {
        return StaticType::Unknown;
    }
    match name.to_ascii_lowercase().as_str() {
        "string" | "str" | "text" | "uri" | "token" | "email" | "hostname" | "ip" | "qname"
        | "q_name" | "symbol" | "email_address" | "ip_v4_address" | "ip_v6_address"
        | "base64_binary" | "hex_binary" => StaticType::Text,
        "date" | "date_with_timezone" => StaticType::Date,
        "time" => StaticType::Time,
        "datetime" | "date_time" | "date_time_with_timezone" => StaticType::DateTime,
        "duration" | "day_time_duration" | "year_month_duration" => StaticType::Duration,
        "interval" => StaticType::Interval,
        "version" => StaticType::Version,
        "formula" => StaticType::Formula,
        "integer"
        | "int"
        | "float"
        | "double"
        | "decimal"
        | "number"
        | "positive_integer"
        | "non_negative_integer"
        | "rational" => StaticType::Number,
        "boolean" | "bool" => StaticType::Boolean,
        "quantity" => StaticType::Quantity,
        "map" | "hash" | "object" => StaticType::Map,
        "nil" | "null" => StaticType::Nil,
        "content" | "any" | "value" => StaticType::Unknown,
        _ => {
            if name.contains('.') {
                let canonical = vocabulary
                    .class(name)
                    .map(|class| class.type_value.clone())
                    .unwrap_or_else(|| name.to_string());
                StaticType::Node(NodeType::plain(canonical))
            } else if let Some((module, _)) = owner_type.split_once('.') {
                match vocabulary.resolve_type_name(module, name) {
                    Some(resolved) => StaticType::Node(NodeType::plain(resolved)),
                    None => StaticType::Unknown,
                }
            } else {
                StaticType::Unknown
            }
        }
    }
}

fn slot_static_type(vocabulary: &Vocabulary, owner_type: &str, slot: &SlotSchema) -> StaticType {
    let type_name = slot.type_name.as_deref().unwrap_or("").trim();
    let (base, marked_collection) = collection_type_name(type_name);
    let mut element = static_type_from_plain_type_name(vocabulary, owner_type, base);
    if element == StaticType::Unknown && !slot.values.is_empty() {
        element = StaticType::Text;
    }
    if slot.collection || marked_collection {
        StaticType::List(Box::new(element))
    } else {
        element
    }
}

fn slot_closed_values(slot: &SlotSchema) -> Option<Vec<String>> {
    if slot.values.is_empty() {
        return None;
    }
    let (_, marked_collection) = collection_type_name(slot.type_name.as_deref().unwrap_or(""));
    if slot.collection || marked_collection {
        return None;
    }
    Some(slot.values.clone())
}

fn parameter_static_type(vocabulary: &Vocabulary, parameter: &Parameter) -> StaticType {
    static_type_from_type_name(vocabulary, "", parameter.type_name.as_deref().unwrap_or(""))
}

fn static_type_of_temporal(temporal: &crate::algebra::Temporal) -> StaticType {
    match temporal {
        crate::algebra::Temporal::Date(_) => StaticType::Date,
        crate::algebra::Temporal::Time(_) => StaticType::Time,
        crate::algebra::Temporal::DateTime(_) => StaticType::DateTime,
        crate::algebra::Temporal::Duration(_) => StaticType::Duration,
    }
}

fn static_type_of_value(value: &Value, root: &Node) -> StaticType {
    match value {
        Value::Text(_) => StaticType::Text,
        Value::Number(_) => StaticType::Number,
        Value::Quantity(_) => StaticType::Quantity,
        Value::Temporal(temporal) => static_type_of_temporal(temporal),
        Value::Interval(_) => StaticType::Interval,
        Value::Version(_) => StaticType::Version,
        Value::Formula(_) => StaticType::Formula,
        Value::Boolean(_) => StaticType::Boolean,
        Value::Nil => StaticType::Nil,
        Value::Localized(_) => StaticType::Map,
        Value::Map(_) => StaticType::Map,
        Value::List(items) => {
            let mut element: Option<StaticType> = None;
            for item in items {
                let ty = static_type_of_value(item, root);
                element = Some(match element {
                    None => ty,
                    Some(previous) => join_types(previous, ty),
                });
            }
            StaticType::List(Box::new(element.unwrap_or(StaticType::Unknown)))
        }
        Value::Node(node) => StaticType::Node(NodeType::from_node(node)),
        Value::Reference(reference) => match find_node_by_id(root, reference) {
            Some(node) => StaticType::Node(NodeType::from_node(node)),
            None => StaticType::Unknown,
        },
        Value::Expression(_) => StaticType::Unknown,
    }
}

/// The static argument check of a template call: `Ok(())` when the argument
/// type fits the declared type, `Err(required)` naming the required type
/// otherwise (matching `eval::templates::check_argument_type`).
fn check_static_argument(
    vocabulary: &Vocabulary,
    ty: &StaticType,
    type_name: &str,
) -> Result<(), String> {
    let type_name = type_name.trim();
    if type_name.is_empty() || matches!(type_name, "content" | "any" | "value") {
        return Ok(());
    }
    let (base, is_list) = collection_type_name(type_name);
    if is_list {
        return match ty {
            StaticType::Unknown => Ok(()),
            StaticType::List(element) => check_static_argument(vocabulary, element, base),
            _ => Err(type_name.to_string()),
        };
    }
    match type_name {
        "string" | "text" | "String" | "Text" => match ty {
            StaticType::Text | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "number" | "integer" | "int" | "float" | "Number" | "Integer" => match ty {
            StaticType::Number | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "quantity" | "Quantity" => match ty {
            StaticType::Quantity | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "boolean" | "bool" | "Boolean" => match ty {
            StaticType::Boolean | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "date" | "Date" => match ty {
            StaticType::Date | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "time" | "Time" => match ty {
            StaticType::Time | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "datetime" | "date_time" | "DateTime" => match ty {
            StaticType::DateTime | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "duration" | "Duration" => match ty {
            StaticType::Duration | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "interval" | "Interval" => match ty {
            StaticType::Interval | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "version" | "Version" => match ty {
            StaticType::Version | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "formula" | "Formula" => match ty {
            StaticType::Formula | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "nil" | "null" => match ty {
            StaticType::Nil | StaticType::Unknown => Ok(()),
            _ => Err(type_name.to_string()),
        },
        "content" | "any" | "value" => Ok(()),
        _ => match ty {
            StaticType::Unknown => Ok(()),
            StaticType::Node(node_type) => {
                let actual = &node_type.type_value;
                let fits = actual == type_name
                    || actual.starts_with(&format!("{type_name}."))
                    || vocabulary.is_subtype(actual, type_name)
                    || actual.split_once('.').is_some_and(|(module, _)| {
                        vocabulary
                            .resolve_type_name(module, type_name)
                            .is_some_and(|expected| vocabulary.is_subtype(actual, &expected))
                    });
                if fits {
                    Ok(())
                } else {
                    Err(type_name.to_string())
                }
            }
            _ => Err(type_name.to_string()),
        },
    }
}

fn static_value_description(ty: &StaticType) -> String {
    match ty {
        StaticType::Node(node_type) => format!("a node of type `{}`", node_type.type_value),
        other => other.describe().to_string(),
    }
}

fn binary_symbol(operator: BinaryOperator) -> &'static str {
    match operator {
        BinaryOperator::Add => "+",
        BinaryOperator::Subtract => "-",
        BinaryOperator::Multiply => "*",
        BinaryOperator::Divide => "/",
        BinaryOperator::Modulo => "mod",
        BinaryOperator::Power => "^",
        BinaryOperator::Range => "..",
        BinaryOperator::RangeExclusive => "..<",
        _ => "",
    }
}

/// The result type of an arithmetic operator, or `None` when the operands are
/// known and the operator cannot apply to them (`Some(Unknown)` when an
/// operand type is not known).
fn arithmetic_result(
    operator: BinaryOperator,
    left: &StaticType,
    right: &StaticType,
) -> Option<StaticType> {
    use StaticType::{Date, DateTime, Duration, Number, Quantity, Text, Unknown};
    if matches!(left, Unknown) || matches!(right, Unknown) {
        return Some(Unknown);
    }
    match operator {
        BinaryOperator::Add => match (left, right) {
            (Number, Number) => Some(Number),
            (Text, Text) => Some(Text),
            (Quantity, Quantity) => Some(Quantity),
            (Date, Duration) | (Duration, Date) => Some(Date),
            (DateTime, Duration) | (Duration, DateTime) => Some(DateTime),
            (Duration, Duration) => Some(Duration),
            _ => None,
        },
        BinaryOperator::Subtract => match (left, right) {
            (Number, Number) => Some(Number),
            (Quantity, Quantity) => Some(Quantity),
            (Date, Duration) => Some(Date),
            (DateTime, Duration) => Some(DateTime),
            (Date, Date) | (DateTime, DateTime) => Some(Duration),
            (Duration, Duration) => Some(Duration),
            _ => None,
        },
        BinaryOperator::Multiply => match (left, right) {
            (Number, Number) => Some(Number),
            (Number, Quantity) | (Quantity, Number) => Some(Quantity),
            (Quantity, Quantity) => Some(Quantity),
            _ => None,
        },
        BinaryOperator::Divide => match (left, right) {
            (Number, Number) => Some(Number),
            (Quantity, Number) => Some(Quantity),
            (Quantity, Quantity) => Some(Unknown),
            _ => None,
        },
        BinaryOperator::Modulo | BinaryOperator::Power => match (left, right) {
            (Number, Number) => Some(Number),
            _ => None,
        },
        _ => Some(Unknown),
    }
}

fn builtin_function_result(name: &str, args: &[StaticType]) -> StaticType {
    match name {
        "count" => StaticType::Number,
        "join" => StaticType::Text,
        "sum" => StaticType::Number,
        "exists" | "empty" => StaticType::Boolean,
        "first" | "last" => match args.first() {
            Some(StaticType::List(element)) => element.as_ref().clone(),
            _ => StaticType::Unknown,
        },
        "backrefs" => StaticType::List(Box::new(StaticType::Unknown)),
        "convert" => StaticType::Quantity,
        "transliterate" => StaticType::Text,
        "version" => StaticType::Version,
        "math" => StaticType::Formula,
        "number" => StaticType::Number,
        "string" => StaticType::Text,
        "date" => StaticType::Date,
        "round" => StaticType::Number,
        _ => StaticType::Unknown,
    }
}

fn type_name(expression: &Expr) -> Option<String> {
    match expression {
        Expr::Name(name) => Some(name.clone()),
        Expr::Step { target, name } => Some(format!("{}.{name}", type_name(target)?)),
        _ => None,
    }
}

fn literal_covers(literal: &Value, permitted: &str) -> bool {
    match literal {
        Value::Text(text) => text == permitted,
        Value::Number(number) => permitted
            .parse::<f64>()
            .map(|value| value == *number)
            .unwrap_or(false),
        Value::Boolean(flag) => flag.to_string() == permitted,
        Value::Quantity(quantity) => quantity.render() == permitted,
        Value::Nil => permitted == "nil",
        _ => false,
    }
}

// ---- graph helpers ----

fn find_node_by_id<'n>(node: &'n Node, id: &str) -> Option<&'n Node> {
    if node_has_id(node, id) {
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

/// Whether `node` carries `id`: its identifier as written, or an anchor of an
/// included document under the include name (`#alias#anchor`).
fn node_has_id(node: &Node, id: &str) -> bool {
    match node.id.as_deref() {
        Some(node_id) => {
            node_id == id
                || (!id.contains('#')
                    && node_id
                        .strip_suffix(&format!("#{id}"))
                        .is_some_and(|prefix| !prefix.is_empty()))
        }
        None => false,
    }
}

fn find_node_in_value<'n>(value: &'n Value, id: &str) -> Option<&'n Node> {
    match value {
        Value::Node(node) => find_node_by_id(node, id),
        Value::List(items) => items.iter().find_map(|item| find_node_in_value(item, id)),
        Value::Map(map) => map.values().find_map(|value| find_node_in_value(value, id)),
        _ => None,
    }
}

fn is_section(node: &Node) -> bool {
    node.slots.contains_key("depth") || node.type_value.contains("section")
}

fn collect_sections<'n>(node: &'n Node, out: &mut Vec<&'n Node>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            // A loop body is a template until the evaluator expands it.
            if matches!(child.type_value.as_str(), "for" | "repeat" | "if") {
                continue;
            }
            if is_section(child) {
                out.push(child);
            }
            collect_sections(child, out);
        }
    }
}

fn sections_element_type(document: &Document) -> StaticType {
    let mut sections = Vec::new();
    collect_sections(&document.root, &mut sections);
    match NodeType::from_nodes(&sections) {
        Some(node_type) => StaticType::Node(node_type),
        None => StaticType::Unknown,
    }
}

fn collect_typed_with_path<'n>(
    node: &'n Node,
    type_value: &str,
    path: &str,
    out: &mut Vec<(&'n Node, String)>,
) {
    for value in &node.content {
        if let Value::Node(child) = value {
            let route = child_path(path, child);
            if child.type_value == type_value {
                out.push((child.as_ref(), route.clone()));
            }
            collect_typed_with_path(child, type_value, &route, out);
        }
    }
}

fn parse_for_head(head: &str) -> Option<(String, String)> {
    let rest = head.trim().strip_prefix("for ")?;
    let (variable, after) = rest.split_once(" in ")?;
    let variable = variable.trim();
    if variable.is_empty() {
        return None;
    }
    let (expression, _) = split_loop_modifiers(after);
    Some((variable.to_string(), expression.trim().to_string()))
}

fn parse_repeat_head(head: &str) -> Option<(String, String)> {
    let rest = head.trim().strip_prefix("repeat ")?;
    let (count, name) = match rest.split_once(" as ") {
        Some((count, name)) => (count, name),
        None => (rest, ""),
    };
    Some((count.trim().to_string(), name.trim().to_string()))
}

/// Split a `for` expression from its trailing loop modifiers at depth zero.
fn split_loop_modifiers(text: &str) -> (&str, &str) {
    let mut depth = 0usize;
    let mut in_quotes = false;
    for (index, character) in text.char_indices() {
        match character {
            '"' => in_quotes = !in_quotes,
            '[' | '(' | '{' if !in_quotes => depth += 1,
            ']' | ')' | '}' if !in_quotes => depth = depth.saturating_sub(1),
            ' ' if !in_quotes && depth == 0 => {
                let rest = &text[index..];
                if rest.starts_with(" limit:")
                    || rest.starts_with(" offset:")
                    || rest == " reversed"
                    || rest.starts_with(" reversed ")
                {
                    return (&text[..index], rest);
                }
            }
            _ => {}
        }
    }
    (text, "")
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// A fresh temporary directory with `models/m.lml` written under it.
    fn temp_model(lml: &str) -> (PathBuf, PathBuf) {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-check-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join("m.lml"), lml).expect("the model file is written");
        (dir, models.join("m.lml"))
    }

    const MODEL: &str = r#"lml "1.0"

models M {
  class Sample {
    attribute mass, String { cardinality 1 }
    attribute kind, String { values { general, special } }
    attribute note, String
  }

  class Requirement {
    attribute obligation, Obligation { cardinality 1 }
    attribute statement, String
  }

  class Term {
    attribute term, String
    attribute definition, String
  }

  class Concept {
    attribute designation, String
    attribute definition, String
  }

  class Holder {
    attribute item, Sample
    attribute items, Sample { cardinality 0..n }
  }

  enum Obligation {
    value normative
    value informative
  }
}
"#;

    fn document_from(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    fn document_with_model(source: &str) -> (Document, PathBuf) {
        let (dir, _) = temp_model(MODEL);
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        (document, dir)
    }

    fn codes(diagnostics: &[Diagnostic]) -> Vec<&str> {
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect()
    }

    #[test]
    fn a_step_on_this_naming_an_unknown_slot_is_sg_unresolved_002() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

~~ Scope
type: m.sample
id: scope
mass: 2.5 µg

{ this.nosuch }
",
        );
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-002"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("nosuch"));
        assert_eq!(diagnostics[0].path, "document.#scope");
        assert!(
            diagnostics[0].message.contains("nosuch"),
            "{}",
            diagnostics[0].message
        );
        assert_eq!(
            diagnostics[0].span.map(|span| (span.line, span.column)),
            Some((8, 3)),
            "the span points at the interpolation expression: {:?}",
            diagnostics[0]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_step_on_a_typed_slot_value_naming_an_unknown_slot_is_sg_unresolved_002() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

~~ Scope
type: m.sample
id: scope
mass: 2.5 µg

subject: = this.nosuch
",
        );
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-002"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("nosuch"));
        assert_eq!(diagnostics[0].path, "document.#scope");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_declared_slot_of_the_nodes_type_is_accepted() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

~~ Scope
type: m.sample
id: scope
mass: 2.5 µg

The mass is { this.mass }.
",
        );
        assert!(check(&document).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_sections_step_over_a_known_section_class_checks_the_slot() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

~~ Scope
type: m.sample
id: scope
mass: 2.5 µg

{ sections.name }
",
        );
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-002"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("name"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_step_over_an_unknown_receiver_type_is_deferred() {
        let document = document_from(
            "\
~~ Scope
type: iso-standard.section.scope

{ sections.name }
{ nosuch.name }
{ modules.loaded }
",
        );
        assert!(check(&document).is_empty());
    }

    #[test]
    fn arithmetic_on_a_text_literal_is_sg_type_001() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\nValue: = 1 + \"a\"\n");
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-001"]);
        assert!(
            diagnostics[0].message.contains("cannot apply"),
            "{}",
            diagnostics[0].message
        );
        assert_eq!(
            diagnostics[0].span.map(|span| (span.line, span.column)),
            Some((4, 10)),
            "the span points at the offending expression: {:?}",
            diagnostics[0]
        );
    }

    #[test]
    fn an_unary_operation_on_a_known_wrong_operand_is_sg_type_001() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\nValue: = -\"a\"\n");
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-001"]);
    }

    #[test]
    fn a_non_boolean_condition_is_sg_type_010() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\nValue: = 1 and true\n");
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-010"]);
    }

    #[test]
    fn an_operation_on_known_correct_operands_is_accepted() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = 1 + 2\nText: = \"a\" + \"b\"\nCheck: = 1 < 2\n",
        );
        assert!(check(&document).is_empty());
    }

    #[test]
    fn a_match_omitting_an_enumeration_value_is_sg_type_014() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

{
type: m.requirement
obligation: normative
statement: Rice.

verdict: = match obligation { \"normative\" -> 1 }
}
",
        );
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-014"]);
        assert!(
            diagnostics[0].message.contains("informative"),
            "{}",
            diagnostics[0].message
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_match_with_an_else_or_every_member_is_accepted() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

{
type: m.requirement
obligation: normative
statement: Rice.

with_else: = match obligation { \"normative\" -> 1, else -> 2 }
every_member: = match obligation { \"normative\" -> 1, \"informative\" -> 2 }
}
",
        );
        assert!(check(&document).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_match_over_an_open_type_is_not_reported() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

{
type: m.sample
mass: 2.5 µg

verdict: = match mass { \"x\" -> 1 }
}
",
        );
        assert!(check(&document).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_template_call_with_a_wrong_argument_type_is_sg_type_011() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

template entry(c: m.concept) -> m.term {
  term: c.designation
}

~~ Scope
type: m.sample
id: scope
mass: 2.5 µg

{ entry(42) }
",
        );
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-011"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("c"));
        assert!(
            diagnostics[0].message.contains("m.concept"),
            "{}",
            diagnostics[0].message
        );
        assert!(
            diagnostics[0].message.contains("a number"),
            "{}",
            diagnostics[0].message
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_template_call_with_a_matching_argument_type_is_accepted() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

template entry(c: m.concept) -> m.term {
  term: c.designation
}

~~ Scope
type: m.sample
id: scope
mass: 2.5 µg

{ entry(#paddy) }

{
type: m.concept
id: paddy
designation: paddy
}
",
        );
        assert!(check(&document).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_template_body_step_naming_an_unknown_slot_is_sg_unresolved_002() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

template entry(c: m.concept) -> m.term {
  term: c.nosuch
}
",
        );
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-002"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("nosuch"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_correct_document_has_no_diagnostics_and_evaluates_the_same() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

~~ Scope
type: m.sample
id: scope
mass: 2.5 µg
kind: general

The mass is { this.mass } and the kind is { kind }.

total: = 1 + 2
verdict: = match kind { \"general\" -> 1, \"special\" -> 2 }
",
        );
        assert!(check(&document).is_empty());
        let before = crate::eval::evaluate(&document).expect("the document evaluates");
        let after = crate::eval::evaluate(&document).expect("the document evaluates again");
        assert_eq!(before, after);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_step_on_a_class_typed_slot_checks_the_slot() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

{
type: m.holder
item { type: m.sample, mass: 2.5 µg }
subject: = item.nosuch
}
",
        );
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-002"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("nosuch"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_step_on_an_element_of_a_collection_slot_checks_the_slot() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

{
type: m.holder
items { type: m.sample, mass: 2.5 µg }
subject: = items[0].nosuch
}
",
        );
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-002"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("nosuch"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_declared_slot_on_a_class_typed_slot_is_accepted() {
        let (document, dir) = document_with_model(
            "\
use m from \"models/m.lml\"

{
type: m.holder
item { type: m.sample, mass: 2.5 µg }
subject: = item.mass
}
",
        );
        assert!(check(&document).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_expression_value_is_checked_and_evaluation_is_not_run() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\nValue: = \"a\" - 1\n");
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-001"]);
        assert_eq!(diagnostics[0].path, "document.iso-standard.section.scope");
    }

    #[test]
    fn a_range_is_a_number_sequence_and_its_ends_must_be_numbers() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = 1..5\nPairs: = count(1..<10)\nFirst: = (1..10)[0]\nFiltered: = count((1..10)[? this > 8])\n",
        );
        assert!(check(&document).is_empty(), "{:?}", check(&document));
        let bad =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\nValue: = \"a\"..5\n");
        let diagnostics = check(&bad);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-001"]);
    }

    #[test]
    fn a_deprecated_use_is_sg_type_013_from_the_static_check_not_the_parse() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-check-deprecation-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("models")).expect("the models directory creates");
        std::fs::write(
            dir.join("models/m.selm"),
            "lml \"1.0\"\n\nmodels M {\n  /// A retired class.\n  @deprecated: \"1.2\", replacement: sample\n  class Legacy {\n    attribute note, String\n  }\n\n  class Sample {\n    attribute mass, String { cardinality 1 }\n    /// A retired slot.\n    @deprecated: \"1.1\", replacement: mass\n    attribute kind, String\n  }\n}\n",
        )
        .expect("the model writes");
        let source = "use m from \"models/m.selm\"\n\n{\ntype: m.legacy\nnote: old\n}\n\n{\ntype: m.sample\nmass: 2.5 µg\nkind: general\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the deprecated uses still parse; the use remains valid");
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-013", "SG-Type-013"]);
        assert_eq!(diagnostics[0].value.as_deref(), Some("m.legacy"));
        assert_eq!(diagnostics[1].slot.as_deref(), Some("kind"));
        assert_eq!(diagnostics[1].value.as_deref(), Some("m.sample"));
        assert!(
            diagnostics[1].message.contains("mass"),
            "{}",
            diagnostics[1].message
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn temporal_version_formula_and_interval_values_are_statically_typed() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nDate: = 2016-05-01\nOrder: = 2016-05-01 < 2016-06-01\nRange: = 2016-01-01..2016-12-31\nInterval: = 2016-01-01/2017-01-01\nIn: = 2016-05-01 in 2016-01-01/2017-01-01\nVersion: = version(\"1.2.3\") < version(\"1.3.0\")\nText: = transliterate(\"東京\", to: \"Latn\", scheme: \"US:ja-Jpan:ja-Latn:2010\")\nFormula: = math(\"x\") == math(\"x\")\nDuration: = 2016-05-01 + P1Y\n",
        );
        let diagnostics = check(&document);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let bad = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nBad: = 2016-05-01 + 1\nMixed: = 2016-05-01 < 2016-05-01T00:00:00Z\n",
        );
        let diagnostics = check(&bad);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-001", "SG-Type-001"]);
    }

    #[test]
    fn an_unknown_unit_is_sg_unresolved_004_in_a_slot_and_in_a_let() {
        let document = document_from("use rice\n\n{\ntype: rice.sample\nmass: 5 blorps\n}\n");
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-004"]);
        assert_eq!(diagnostics[0].value.as_deref(), Some("blorps"));
        assert_eq!(diagnostics[0].path, "document.rice.sample.mass");
        let document = document_from("let a = 5 blorps\n");
        let diagnostics = check(&document);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-004"]);
        let known = document_from("use rice\n\n{\ntype: rice.sample\nmass: 25 °C\n}\n");
        assert!(check(&known).is_empty(), "{:?}", check(&known));
    }

    #[test]
    fn a_version_node_checks_its_scheme_and_value() {
        let valid = document_from("{\ntype: version\nscheme: semver\nvalue: \"1.2.3\"\n}\n");
        assert!(check(&valid).is_empty(), "{:?}", check(&valid));
        let unknown = document_from("{\ntype: version\nscheme: nosuch\nvalue: \"1.2.3\"\n}\n");
        let diagnostics = check(&unknown);
        assert_eq!(codes(&diagnostics), vec!["SG-Unresolved-005"]);
        assert_eq!(diagnostics[0].path, "document.version.scheme");
        assert!(diagnostics[0].message.contains("semver"));
        let invalid =
            document_from("{\ntype: version\nscheme: semver\nvalue: \"one.two.three\"\n}\n");
        let diagnostics = check(&invalid);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-005"]);
        assert_eq!(diagnostics[0].path, "document.version.value");
    }

    #[test]
    fn a_version_scheme_node_checks_its_declaration() {
        let valid = document_from(
            "{\ntype: version.scheme\nid: release\npattern: \"major.minor.patch\"\norder: [minor, major, patch]\n}\n",
        );
        assert!(check(&valid).is_empty(), "{:?}", check(&valid));
        let missing = document_from("{\ntype: version.scheme\nid: release\norder: [major]\n}\n");
        let diagnostics = check(&missing);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-002"]);
        assert_eq!(diagnostics[0].path, "document.#release.pattern");
        assert_eq!(diagnostics[0].slot.as_deref(), Some("pattern"));
        let empty_pattern =
            document_from("{\ntype: version.scheme\nid: release\npattern: \"\"\n}\n");
        let diagnostics = check(&empty_pattern);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-005"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("pattern"));
        let bad_order = document_from(
            "{\ntype: version.scheme\nid: release\npattern: \"major.minor\"\norder: [patch]\n}\n",
        );
        let diagnostics = check(&bad_order);
        assert_eq!(codes(&diagnostics), vec!["SG-Type-005"]);
        assert_eq!(diagnostics[0].slot.as_deref(), Some("order"));
        let version = document_from(
            "{\ntype: version.scheme\nid: release\npattern: \"major.minor.patch\"\n}\n\n{\ntype: version\nscheme: release\nvalue: \"1.2.3\"\n}\n",
        );
        assert!(check(&version).is_empty(), "{:?}", check(&version));
    }
}

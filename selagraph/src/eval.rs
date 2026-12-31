//! The Selagraph evaluator.
//!
//! Evaluation is a pure function of the document, its loaded models, its
//! declared inputs and its options (Core II, *Models and evaluation*):
//! expressions walk the graph, contexts name where a program stands,
//! introspection asks the graph what it holds, rules derive content spliced as
//! authored, and `assert` checks a property of the document.
//!
//! The expression language is in [`expr`]: `parse` reads an expression into
//! its tree and the tree evaluates over a [`expr::Context`].
//!
//! A message value (`message(plural(…))` or `message(select(…))`, Extension 6,
//! *Message formatting*) is resolved in the locale of the node — its `locale`,
//! inherited from the nearest enclosing node that declares one, else the
//! document's locale, else `en` — and the selected text replaces the value as
//! a [`Value::Text`]; see [`crate::message`].
//!
//! Introspection reports the path of the node in scope (`this.path`) in the
//! form diagnostics name — `document`, then `.#id` for a node carrying an
//! identifier and `.type_value` otherwise, and `.slot` for a nested node held
//! in a slot (see [`crate::core::node_path`]) — alongside `this.type`,
//! `types.available`, `modules.loaded`, `model.describe` and `backrefs`.
//!
//! Evaluation is bounded by the budgets a document declares in `limits { … }`
//! over [`Limits::default`] (Core II, *Purity, determinism and budgets*): an
//! exceeded budget is `SG-Eval-001`, and a rule or a template recursing past
//! the depth bound is `SG-Eval-003`.
//!
//! # Incremental evaluation
//!
//! Evaluation is incremental (Core II, *Incremental and streaming
//! evaluation*): [`IncrementalEvaluator`] keeps the evaluation of every node
//! of the graph under the tuple of its inputs `(document, modules, inputs,
//! options, path)` and, on a later evaluation, re-evaluates only the nodes
//! whose tuple changed and the nodes that depend on them — through `let`
//! bindings, rules, templates, references or the document globals. An
//! unchanged node is reused with its values and its diagnostics, so the
//! result is exactly the result of [`evaluate`]; [`IncrementalStats`] counts
//! the hits, the misses, the re-evaluated nodes and the dropped entries. See
//! [`incremental`].
//!
//! The evaluator is tracked in selagraph/selagraph#18.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::core::{Diagnostic, Document, Node, Span, Value};
use expr::Context;

pub mod expr;
pub mod incremental;
pub mod templates;

pub use expr::Limits;
pub use expr::{TraceKind, TraceSink, TraceStep};
pub use incremental::{Evaluation, IncrementalEvaluator, IncrementalStats};

use incremental::RunRef;

/// The diagnostic with `span` attached where it carries none.
fn located(mut diagnostic: Diagnostic, span: Option<Span>) -> Diagnostic {
    diagnostic.set_span(span);
    diagnostic
}

/// Evaluate a document over its own graph.
///
/// `let` bindings are evaluated in document order into the context; the
/// expression values (`key: = expr`) and the interpolations of text
/// (`{ expr }`) are evaluated in that context; every `assert` must be the
/// boolean `true` (Core II, *Assertions*).
///
/// The evaluation is bounded by the budgets the document declares in
/// `limits { … }` over [`Limits::default`] (Core II, *Purity, determinism and
/// budgets*).
pub fn evaluate(document: &Document) -> Result<Document, Vec<Diagnostic>> {
    evaluate_with_limits(document, &Limits::default())
}

/// Evaluate a document with external input bindings in scope.
///
/// The inputs are bound before the document's own `let` bindings are
/// evaluated, so a binding can read an input, and a `let` of the same name
/// shadows the input. The evaluation is otherwise [`evaluate`].
pub fn evaluate_with_inputs(
    document: &Document,
    inputs: &BTreeMap<String, Value>,
) -> Result<Document, Vec<Diagnostic>> {
    evaluate_inner(document, &Limits::default(), None, None, inputs).0
}

/// Evaluate a document over its own graph with explicit budgets.
///
/// `limits` is the baseline; a `limits { … }` node of the document overrides
/// the fields it names (Core II, *Purity, determinism and budgets*).
pub fn evaluate_with_limits(
    document: &Document,
    limits: &Limits,
) -> Result<Document, Vec<Diagnostic>> {
    evaluate_traced_with_limits(document, limits, None).0
}

/// Evaluate a document with external input bindings and explicit budgets.
///
/// The inputs are bound before the document's own `let` bindings, as in
/// [`evaluate_with_inputs`]; `limits` is the baseline budgets, overridden by a
/// `limits { … }` node of the document, as in [`evaluate_with_limits`]. The
/// evaluation is otherwise [`evaluate`].
pub fn evaluate_with_inputs_and_limits(
    document: &Document,
    inputs: &BTreeMap<String, Value>,
    limits: &Limits,
) -> Result<Document, Vec<Diagnostic>> {
    evaluate_inner(document, limits, None, None, inputs).0
}

/// Evaluate a document over its own graph and record its evaluation steps.
///
/// The trace records the `let` bindings the evaluation binds, every rule and
/// template it applies, and every expression it evaluates, each with the
/// value after it (or the diagnostic it failed with), in evaluation order.
/// The result is the same as [`evaluate`], and the trace is a pure function
/// of the document: the same document yields the same steps.
pub fn evaluate_traced(document: &Document) -> (Result<Document, Vec<Diagnostic>>, Vec<TraceStep>) {
    evaluate_traced_with_limits(document, &Limits::default(), Some(TraceSink::default()))
}

fn evaluate_traced_with_limits(
    document: &Document,
    limits: &Limits,
    trace: Option<TraceSink>,
) -> (Result<Document, Vec<Diagnostic>>, Vec<TraceStep>) {
    evaluate_inner(document, limits, trace, None, &BTreeMap::new())
}

/// Evaluate a document incrementally over the run `incremental` (Core II,
/// *Incremental and streaming evaluation*): every node is looked up under the
/// tuple of its evaluation inputs and re-evaluated only where the tuple
/// changed or depends on a changed input; the result is exactly the result of
/// [`evaluate_with_limits`].
pub(crate) fn evaluate_incrementally(
    document: &Document,
    limits: &Limits,
    incremental: &RunRef,
) -> Result<Document, Vec<Diagnostic>> {
    let (result, _) = evaluate_inner(document, limits, None, Some(incremental), &BTreeMap::new());
    result
}

fn evaluate_inner(
    document: &Document,
    limits: &Limits,
    trace: Option<TraceSink>,
    incremental: Option<&RunRef>,
    inputs: &BTreeMap<String, Value>,
) -> (Result<Document, Vec<Diagnostic>>, Vec<TraceStep>) {
    let limits = Limits::for_document_over(document, *limits);
    let context = match context_for_traced(document, limits, trace.clone(), incremental, inputs) {
        Ok(context) => context,
        Err(diagnostic) => {
            if let Some(incremental) = incremental {
                // A failing `let` binding aborts the evaluation before the
                // nodes: no cached node is invalidated by the abort.
                incremental.borrow_mut().abort();
            }
            return (
                Err(vec![diagnostic]),
                trace.map(|s| s.borrow().clone()).unwrap_or_default(),
            );
        }
    };
    // The root node becomes `this` in `evaluate_node`, with no parent.
    let context = Context {
        this: None,
        ..context
    };
    let mut evaluated = document.clone();
    let mut errors = Vec::new();
    evaluate_node(&mut evaluated.root, &context, &mut errors);
    check_assertions(&evaluated, &context, &mut errors);
    let result = if errors.is_empty() {
        Ok(evaluated)
    } else {
        Err(errors)
    };
    let steps = trace.map(|s| s.borrow().clone()).unwrap_or_default();
    (result, steps)
}

/// Evaluate one expression over a document.
///
/// The document's `let` bindings are in scope, the document root is `this`
/// and `sections` walks the document's sections.
pub fn evaluate_expression(
    document: &Document,
    expression: &str,
) -> Result<Value, Vec<Diagnostic>> {
    evaluate_expression_traced(document, expression).0
}

/// Evaluate one expression over a document with external input bindings in
/// scope.
///
/// The inputs are bound before the document's `let` bindings, as in
/// [`evaluate_with_inputs`]; the expression is otherwise evaluated as
/// [`evaluate_expression`] does.
pub fn evaluate_expression_with_inputs(
    document: &Document,
    expression: &str,
    inputs: &BTreeMap<String, Value>,
) -> Result<Value, Vec<Diagnostic>> {
    evaluate_expression_traced_with_inputs(document, expression, inputs).0
}

/// Evaluate one expression over a document and record the steps of its
/// evaluation.
///
/// Returns the result and the steps recorded, in evaluation order. The steps
/// are recorded up to and including the failing step when the expression
/// fails, so a caller can report where it stopped. The result is the same as
/// [`evaluate_expression`], and the trace is a pure function of the document
/// and the expression: the same expression yields the same steps.
pub fn evaluate_expression_traced(
    document: &Document,
    expression: &str,
) -> (Result<Value, Vec<Diagnostic>>, Vec<TraceStep>) {
    evaluate_expression_traced_with_inputs(document, expression, &BTreeMap::new())
}

fn evaluate_expression_traced_with_inputs(
    document: &Document,
    expression: &str,
    inputs: &BTreeMap<String, Value>,
) -> (Result<Value, Vec<Diagnostic>>, Vec<TraceStep>) {
    let trace: TraceSink = TraceSink::default();
    let result = match context_for_traced(
        document,
        Limits::for_document(document),
        Some(trace.clone()),
        None,
        inputs,
    ) {
        Err(diagnostic) => Err(vec![diagnostic]),
        Ok(context) => match expr::parse(expression) {
            Err(diagnostic) => {
                context.record(
                    TraceKind::Expression,
                    expression.to_string(),
                    None,
                    Some(diagnostic.clone()),
                );
                Err(vec![diagnostic])
            }
            Ok(parsed) => parsed.evaluate(&context).map_err(|d| vec![d]),
        },
    };
    let steps = trace.borrow().clone();
    (result, steps)
}

/// The machine-readable description of a type value over a document: the
/// value the evaluator's `model.describe(<type>)` computes (Core II,
/// *Machine-readable model descriptions*).
///
/// The description is [`crate::schema::describe`] of the document's
/// vocabulary, with the type values under the type's dotted prefix that occur
/// in the document's graph added to `subtypes` before the vocabulary's own, in
/// document order.
pub fn describe(document: &Document, type_value: &str) -> Value {
    let mut description =
        expr::value_from_json(&crate::schema::describe(&document.vocabulary, type_value));
    let prefix = format!("{type_value}.");
    let mut subtypes: Vec<Value> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    expr::collect_type_values(&document.root, &mut |found| {
        if found.starts_with(&prefix) && seen.insert(found.to_string()) {
            subtypes.push(Value::Text(found.to_string()));
        }
    });
    if let Value::Map(map) = &mut description {
        let vocabulary_subtypes = match map.get("subtypes") {
            Some(Value::List(items)) => items.clone(),
            _ => Vec::new(),
        };
        for item in vocabulary_subtypes {
            let keep = match &item {
                Value::Text(text) => seen.insert(text.clone()),
                _ => true,
            };
            if keep {
                subtypes.push(item);
            }
        }
        map.insert("subtypes".to_string(), Value::List(subtypes));
    }
    description
}

/// Every type value a document has available: the type values its nodes
/// carry in document order, then the type values of its vocabulary not
/// already seen — the `types.available` introspection.
pub fn available_types(document: &Document) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    expr::collect_type_values(&document.root, &mut |type_value| {
        if seen.insert(type_value.to_string()) {
            out.push(type_value.to_string());
        }
    });
    for type_value in document.vocabulary.type_values() {
        if seen.insert(type_value.clone()) {
            out.push(type_value);
        }
    }
    out
}

/// The values of the document's interpolations (`{ expr }`), in document
/// order (Core I, *Interpolation*).
///
/// The document's `let` bindings are in scope and each interpolation is
/// evaluated with its enclosing node as `this`, as [`evaluate`] does; the
/// values are returned as evaluated, before rendering into the surrounding
/// text.
pub fn interpolation_values(document: &Document) -> Result<Vec<Value>, Vec<Diagnostic>> {
    interpolation_values_with_inputs(document, &BTreeMap::new())
}

/// The values of the document's interpolations with external input bindings
/// in scope.
///
/// The inputs are bound as in [`evaluate_with_inputs`]; the values are
/// otherwise those of [`interpolation_values`].
pub fn interpolation_values_with_inputs(
    document: &Document,
    inputs: &BTreeMap<String, Value>,
) -> Result<Vec<Value>, Vec<Diagnostic>> {
    let context = context_for_traced(document, Limits::for_document(document), None, None, inputs)
        .map_err(|diagnostic| vec![diagnostic])?;
    let context = Context {
        this: None,
        ..context
    };
    let mut values = Vec::new();
    let mut errors = Vec::new();
    collect_interpolations_in_node(&document.root, &context, &mut values, &mut errors);
    if errors.is_empty() {
        Ok(values)
    } else {
        Err(errors)
    }
}

fn collect_interpolations_in_node(
    node: &Node,
    context: &Context<'_>,
    values: &mut Vec<Value>,
    errors: &mut Vec<Diagnostic>,
) {
    let path = if context.this.is_none() {
        "document".to_string()
    } else {
        crate::core::child_path(&context.path, node)
    };
    collect_interpolations_in_node_at(node, context, path, values, errors);
}

fn collect_interpolations_in_node_at(
    node: &Node,
    context: &Context<'_>,
    path: String,
    values: &mut Vec<Value>,
    errors: &mut Vec<Diagnostic>,
) {
    if matches!(node.type_value.as_str(), "template" | "view") {
        return;
    }
    let node_context = Context {
        document: context.document,
        this: Some(Value::Node(Box::new(node.clone()))),
        parent: context.this.clone(),
        path,
        locale: node
            .locale
            .clone()
            .unwrap_or_else(|| context.locale.clone()),
        bindings: context.bindings.clone(),
        templates: context.templates.clone(),
        functions: Rc::clone(&context.functions),
        rules: context.rules.clone(),
        pure: context.pure,
        depth: context.depth,
        limits: context.limits,
        usage: Rc::clone(&context.usage),
        trace: context.trace.clone(),
        trace_path: context.trace_path.clone(),
        incremental: context.incremental.clone(),
        derived: Rc::clone(&context.derived),
    };
    for (slot, value) in &node.slots {
        let base = format!("{}.{}", node_context.path, slot);
        let span = node.slot_span(slot);
        collect_interpolations_in_value(value, &node_context, &base, values, errors, span);
    }
    for (index, value) in node.content.iter().enumerate() {
        let span = node.content_span(index);
        collect_interpolations_in_value(
            value,
            &node_context,
            &node_context.path,
            values,
            errors,
            span,
        );
    }
}

fn collect_interpolations_in_value(
    value: &Value,
    context: &Context<'_>,
    base: &str,
    values: &mut Vec<Value>,
    errors: &mut Vec<Diagnostic>,
    span: Option<Span>,
) {
    match value {
        Value::Text(text) => collect_text_interpolations(text, context, values, errors, span),
        Value::Node(child) => {
            let path = crate::core::child_path(base, child);
            collect_interpolations_in_node_at(child, context, path, values, errors);
        }
        Value::List(items) => {
            for item in items {
                collect_interpolations_in_value(item, context, base, values, errors, span);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_interpolations_in_value(item, context, base, values, errors, span);
            }
        }
        _ => {}
    }
}

fn collect_text_interpolations(
    text: &str,
    context: &Context<'_>,
    values: &mut Vec<Value>,
    errors: &mut Vec<Diagnostic>,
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
            errors.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Lex-004".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: "a brace span is opened and not closed".to_string(),
                span,
            });
            return;
        };
        let inner: String = chars[index + 1..end].iter().collect();
        let trimmed = inner.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("type:")
            && !crate::annotation::is_entry(trimmed)
            && !crate::annotation::is_marker_token(trimmed)
        {
            match expr::parse(trimmed).and_then(|expression| expression.evaluate(context)) {
                Ok(value) => values.push(value),
                Err(diagnostic) => {
                    let expression_span = span.and_then(|span| {
                        let inner_start = index + 1;
                        let leading = inner.chars().take_while(|c| c.is_whitespace()).count();
                        span.subspan(text, inner_start + leading, trimmed.chars().count())
                    });
                    errors.push(located(diagnostic, expression_span.or(span)));
                }
            }
        }
        index = end + 1;
    }
}

/// The evaluation context of a document: the document root in scope and its
/// `let` bindings, evaluated in document order. Where `trace` is attached,
/// each binding is recorded with the value it takes.
///
/// Where an incremental evaluation `run` is attached, each binding is looked
/// up under its own input tuple and reused where that tuple is unchanged;
/// `let` bindings outside the root node's content are also visited, with the
/// location that keys them.
fn context_for_traced<'a>(
    document: &'a Document,
    limits: Limits,
    trace: Option<TraceSink>,
    incremental: Option<&RunRef>,
    inputs: &BTreeMap<String, Value>,
) -> Result<Context<'a>, Diagnostic> {
    let mut context = Context::new(document);
    context.limits = limits;
    context.trace = trace;
    context.incremental = incremental.cloned();
    // The external inputs are bound first; a `let` binding of the document
    // shadows an input of the same name.
    for (name, value) in inputs {
        context.bindings.insert(name.clone(), value.clone());
    }
    // The data declarations of the document bind the data their files carry
    // (Extension 2, *Data from a file*); a `let` binding of the same name
    // shadows one.
    for (name, value) in crate::data::data_bindings(&document.root) {
        context.bindings.insert(name, value);
    }
    let mut let_nodes: Vec<(&Node, Option<String>, Option<String>)> = Vec::new();
    if incremental.is_some() {
        collect_let_sites(&document.root, "document", "document", &mut let_nodes);
    } else {
        let mut found = Vec::new();
        collect_typed(&document.root, "let", &mut found);
        let_nodes.extend(found.into_iter().map(|node| (node, None, None)));
    }
    if let Some(run) = incremental {
        let locations: BTreeSet<String> = let_nodes
            .iter()
            .filter_map(|(_, location, _)| location.clone())
            .collect();
        let names: BTreeSet<String> = let_nodes
            .iter()
            .filter_map(|(binding, _, _)| match binding.slots.get("name") {
                Some(Value::Text(name)) => Some(name.clone()),
                _ => None,
            })
            .collect();
        run.borrow_mut().begin(locations, names);
    }
    for (binding, location, path) in let_nodes {
        let Some(Value::Text(name)) = binding.slots.get("name") else {
            continue;
        };
        let Some(Value::Text(text)) = binding.content.first() else {
            continue;
        };
        let label = format!("let {name} = {text}");
        let span = binding.content_span(0).or(binding.slot_span("name"));
        let text = text.clone();
        let result = match (incremental, &location, &path) {
            (Some(run), Some(location), Some(path)) => {
                evaluate_let_incrementally(run, location, path, binding, &text, &context)
            }
            _ => expr::parse(&text).and_then(|expression| expression.evaluate(&context)),
        };
        match result {
            Ok(value) => {
                context.record(
                    TraceKind::Let,
                    label,
                    Some(expr::render_trace_value(&value)),
                    None,
                );
                context.bindings.insert(name.clone(), value);
            }
            Err(diagnostic) => {
                let diagnostic = located(diagnostic, span);
                context.record(TraceKind::Let, label, None, Some(diagnostic.clone()));
                return Err(diagnostic);
            }
        }
    }
    if let Some(run) = incremental {
        // The `let` bindings are the document inputs every node sees.
        run.borrow_mut().set_base(context.bindings.clone());
    }
    Ok(context)
}

/// Collect the `let` nodes of a document in document order with the location
/// and path of each: a location keys the binding's evaluation in an
/// incremental run.
fn collect_let_sites<'a>(
    node: &'a Node,
    location: &str,
    path: &str,
    out: &mut Vec<(&'a Node, Option<String>, Option<String>)>,
) {
    for (index, value) in node.content.iter().enumerate() {
        if let Value::Node(child) = value {
            let child_location = format!("{location}/content:{index}");
            let child_path = crate::core::child_path(path, child);
            if child.type_value == "let" {
                out.push((
                    child,
                    Some(child_location.clone()),
                    Some(child_path.clone()),
                ));
            }
            collect_let_sites(child, &child_location, &child_path, out);
        }
    }
}

/// Evaluate one `let` binding under the incremental run: the cached value is
/// reused where the binding's input tuple is unchanged, and the evaluation is
/// otherwise performed with a fresh dependency frame.
fn evaluate_let_incrementally(
    run: &RunRef,
    location: &str,
    path: &str,
    binding: &Node,
    text: &str,
    context: &Context<'_>,
) -> Result<Value, Diagnostic> {
    // The borrow of the run ends before the binding is evaluated: evaluation
    // records its dependencies in the run.
    let lookup = run
        .borrow_mut()
        .lookup_let(location, path, binding, context);
    match lookup {
        incremental::LetLookup::Reuse { value, usage } => {
            *context.usage.borrow_mut() += usage;
            *value
        }
        incremental::LetLookup::Evaluate => {
            let before = context.usage.borrow().clone();
            run.borrow_mut().push_frame(true);
            let result = expr::parse(text).and_then(|expression| expression.evaluate(context));
            let usage = context.usage.borrow().delta_since(&before);
            run.borrow_mut()
                .store_let(location, path, binding, context, &result, usage);
            result
        }
    }
}

/// Evaluate the expression values and interpolations of a node and its
/// descendants; a loop node in the content is expanded in place.
///
/// A `template` or `view` declaration is not evaluated: its body is a
/// declaration evaluated at the call site of the template.
fn evaluate_node(node: &mut Node, context: &Context<'_>, errors: &mut Vec<Diagnostic>) {
    if matches!(node.type_value.as_str(), "template" | "view") {
        return;
    }
    let path = if context.this.is_none() {
        "document".to_string()
    } else {
        crate::core::child_path(&context.path, node)
    };
    evaluate_node_at(node, context, path, Some("document"), errors);
}

/// Evaluate one node of the graph. `location` is the node's structural place
/// in the document (`document/content:2/slot:title`), which keys an
/// incremental evaluation; `None` for a node produced while evaluating (a
/// loop iteration, a rule or template body).
fn evaluate_node_at(
    node: &mut Node,
    context: &Context<'_>,
    path: String,
    location: Option<&str>,
    errors: &mut Vec<Diagnostic>,
) {
    if matches!(node.type_value.as_str(), "template" | "view") {
        return;
    }
    let Some(incremental) = context.incremental.clone() else {
        evaluate_node_body(node, context, &path, location, errors);
        return;
    };
    // The node is cached under the tuple of its evaluation inputs (Core II,
    // *Incremental and streaming evaluation*): reuse its cached evaluation
    // where the tuple is unchanged, and re-evaluate it otherwise.
    let raw = location.map(|location| incremental.borrow_mut().node_inputs(node, location));
    // The node's `parent` is the node this context puts in scope as `this`.
    let lookup = incremental.borrow_mut().lookup_node(
        location,
        &path,
        node,
        &raw,
        context,
        context.this.as_ref(),
    );
    match lookup {
        incremental::NodeLookup::Reuse {
            node: evaluated,
            diagnostics,
            usage,
        } => {
            *node = *evaluated;
            errors.extend(diagnostics);
            *context.usage.borrow_mut() += usage;
        }
        incremental::NodeLookup::Evaluate => {
            let errors_from = errors.len();
            let before = context.usage.borrow().clone();
            incremental.borrow_mut().push_frame(location.is_some());
            evaluate_node_body(node, context, &path, location, errors);
            let usage = context.usage.borrow().delta_since(&before);
            incremental.borrow_mut().store_node(
                location,
                &path,
                raw,
                node,
                context,
                &errors[errors_from..],
                usage,
            );
        }
    }
}

/// Evaluate the slots and the content of one node in the scope of the node.
fn evaluate_node_body(
    node: &mut Node,
    context: &Context<'_>,
    path: &str,
    location: Option<&str>,
    errors: &mut Vec<Diagnostic>,
) {
    // This node is in scope: `this` is the node and `parent` is the node the
    // context named before it; `path` is the node's path from the root. The
    // locale of the node, where it declares one, is the locale in scope for
    // its messages; otherwise the enclosing locale is inherited.
    let node_context = Context {
        document: context.document,
        this: Some(Value::Node(Box::new(node.clone()))),
        parent: context.this.clone(),
        path: path.to_string(),
        locale: node
            .locale
            .clone()
            .unwrap_or_else(|| context.locale.clone()),
        bindings: context.bindings.clone(),
        templates: context.templates.clone(),
        functions: Rc::clone(&context.functions),
        rules: context.rules.clone(),
        pure: context.pure,
        depth: context.depth,
        limits: context.limits,
        usage: Rc::clone(&context.usage),
        trace: context.trace.clone(),
        trace_path: None,
        incremental: context.incremental.clone(),
        derived: Rc::clone(&context.derived),
    };
    let keys: Vec<String> = node.slots.keys().cloned().collect();
    for key in keys {
        let slot_base = format!("{}.{}", node_context.path, key);
        let span = node.slot_span(&key);
        let slot_location = location.map(|location| format!("{location}/slot:{key}"));
        if let Some(value) = node.slots.get_mut(&key) {
            evaluate_value(
                value,
                &node_context,
                &slot_base,
                Some(&key),
                errors,
                span,
                slot_location.as_deref(),
            );
        }
    }
    let type_value = node.type_value.clone();
    resolve_era_date(node, context.document);
    let content = std::mem::take(&mut node.content);
    let content_spans = node.content_spans.clone();
    node.content = evaluate_content(
        &type_value,
        content,
        &content_spans,
        &node_context,
        errors,
        location,
    );
    // A node that declares `transform: <name>` carries the instances the
    // declared transform names: the node itself where it is a source
    // instance, its descendant source instances otherwise.
    crate::transform::apply_inline_declarations(context.document, node, errors);
}

/// Resolve a date expressed in an era against the era model (Extension 6,
/// *Dates, intervals and eras*): a node of type `date.*` with an `era`,
/// `year`, `month` and `day` resolves through the matching `era.era` node
/// of the document and carries the resolved ISO 8601 date in its `date`
/// slot.
fn resolve_era_date(node: &mut Node, document: &Document) {
    if !node.type_value.starts_with("date.") {
        return;
    }
    let Some(Value::Text(era_name)) = node.slots.get("era") else {
        return;
    };
    let Some(Value::Number(year)) = node.slots.get("year") else {
        return;
    };
    let Some(era) = find_era(document, era_name) else {
        return;
    };
    let month = era_number(&node.slots, "month");
    let day = era_number(&node.slots, "day");
    let year = if *year >= 0.0 && year.fract() == 0.0 {
        *year as u32
    } else {
        return;
    };
    if let Some(date) = era.resolve(year, month, day) {
        node.slots.insert(
            "date".to_string(),
            Value::Temporal(Box::new(crate::algebra::Temporal::Date(date))),
        );
    }
}

fn era_number(slots: &BTreeMap<String, Value>, name: &str) -> Option<u8> {
    match slots.get(name) {
        Some(Value::Number(number))
            if *number >= 0.0 && number.fract() == 0.0 && *number <= 255.0 =>
        {
            Some(*number as u8)
        }
        _ => None,
    }
}

fn find_era(document: &Document, name: &str) -> Option<crate::algebra::Era> {
    fn date_of(value: Option<&Value>) -> Option<crate::algebra::Date> {
        match value {
            Some(Value::Temporal(temporal)) => match temporal.as_ref() {
                crate::algebra::Temporal::Date(date) => Some(date.clone()),
                _ => None,
            },
            Some(Value::Text(text)) => match crate::algebra::temporal::parse_temporal(text) {
                Some(crate::algebra::Temporal::Date(date)) => Some(date),
                _ => None,
            },
            _ => None,
        }
    }
    fn find(node: &Node, name: &str) -> Option<crate::algebra::Era> {
        if node.type_value == "era.era" {
            if let Some(Value::Text(found)) = node.slots.get("name") {
                if found == name {
                    let start = date_of(node.slots.get("start"))?;
                    let end = date_of(node.slots.get("end"))?;
                    return Some(crate::algebra::Era {
                        name: found.clone(),
                        start,
                        end,
                    });
                }
            }
        }
        for value in node.slots.values() {
            if let Some(found) = find_in_value(value, name) {
                return Some(found);
            }
        }
        node.content
            .iter()
            .find_map(|value| find_in_value(value, name))
    }
    fn find_in_value(value: &Value, name: &str) -> Option<crate::algebra::Era> {
        match value {
            Value::Node(node) => find(node, name),
            Value::List(items) => items.iter().find_map(|item| find_in_value(item, name)),
            Value::Map(map) => map.values().find_map(|item| find_in_value(item, name)),
            _ => None,
        }
    }
    find(&document.root, name)
}

/// Evaluate the content of a node of `type_value`: code, pseudocode,
/// verbatim and raw content is literal and never evaluated, a loop node is
/// expanded into its product, an interpolation is spliced as content.
pub(super) fn evaluate_content(
    type_value: &str,
    content: Vec<Value>,
    content_spans: &[Option<Span>],
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    location: Option<&str>,
) -> Vec<Value> {
    let literal_content = matches!(type_value, "code" | "verbatim" | "raw" | "pseudocode");
    let mut out = Vec::new();
    for (index, value) in content.into_iter().enumerate() {
        if literal_content && matches!(value, Value::Text(_)) {
            out.push(value);
            continue;
        }
        let span = content_spans.get(index).and_then(Option::as_ref);
        let child_location = location.map(|location| format!("{location}/content:{index}"));
        evaluate_content_value(
            value,
            context,
            errors,
            &mut out,
            span,
            child_location.as_deref(),
        );
    }
    out
}

/// Evaluate one content value: a loop node (`for`, `repeat`, `if`) is expanded
/// into its product; a message is resolved to its selected text; a text is
/// interpolated and a node result spliced in place of the interpolation;
/// anything else is evaluated and pushed.
fn evaluate_content_value(
    mut value: Value,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
    span: Option<&Span>,
    location: Option<&str>,
) {
    if let Value::Text(text) = &mut value {
        if !crate::message::is_message(text) {
            match interpolate_values(text, context) {
                Ok(values) => {
                    if let Err(diagnostic) = context.produce(values.len()) {
                        errors.push(located(diagnostic, span.copied()));
                        return;
                    }
                    out.extend(values);
                }
                Err(diagnostic) => errors.push(located(diagnostic, span.copied())),
            }
            return;
        }
    }
    evaluate_other_content_value(value, context, errors, out, span, location);
}

/// Evaluate a content value that is not a plain interpolated text: a control
/// node, a message, or another value evaluated in the node's scope.
fn evaluate_other_content_value(
    mut value: Value,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
    span: Option<&Span>,
    location: Option<&str>,
) {
    match &mut value {
        Value::Node(child)
            if matches!(child.type_value.as_str(), "for" | "repeat" | "if" | "rule") =>
        {
            evaluate_control_node(&mut value, context, errors, out);
        }
        Value::Text(text) if crate::message::is_message(text) => {
            evaluate_message_text(text, context, errors, out, span);
        }
        Value::Text(text) => evaluate_interpolated_text(text, context, errors, out, span),
        _ => {
            evaluate_value(
                &mut value,
                context,
                &context.path,
                None,
                errors,
                span.copied(),
                location,
            );
            if let Err(diagnostic) = context.produce(1) {
                errors.push(located(diagnostic, span.copied()));
                return;
            }
            out.push(value);
        }
    }
}

/// Evaluate a control node of content (`for`, `repeat`, `if` or `rule`).
fn evaluate_control_node(
    value: &mut Value,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    let Value::Node(child) = value else {
        return;
    };
    match child.type_value.as_str() {
        "for" => expand_for(child, context, errors, out),
        "repeat" => expand_repeat(child, context, errors, out),
        "if" => expand_if(child, context, errors, out),
        "rule" => expand_rule(child, context, errors, out),
        _ => {}
    }
}

/// Resolve a message text into the value it selects.
fn evaluate_message_text(
    text: &str,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
    span: Option<&Span>,
) {
    match crate::message::resolve(&Value::Text(text.to_string()), &context.locale, context) {
        Ok(resolved) => {
            if let Err(diagnostic) = context.produce(1) {
                errors.push(located(diagnostic, span.copied()));
                return;
            }
            out.push(resolved);
        }
        Err(mut diagnostic) => {
            if diagnostic.path.is_empty() {
                diagnostic.path = context.path.clone();
            }
            if let Some(span) = span {
                diagnostic.span = Some(*span);
            }
            errors.push(diagnostic);
        }
    }
}

/// Interpolate a text into its segments, splicing a node result in place.
fn evaluate_interpolated_text(
    text: &str,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
    span: Option<&Span>,
) {
    match interpolate_values(text, context) {
        Ok(values) => {
            if let Err(diagnostic) = context.produce(values.len()) {
                errors.push(located(diagnostic, span.copied()));
                return;
            }
            out.extend(values);
        }
        Err(diagnostic) => errors.push(located(diagnostic, span.copied())),
    }
}

/// Whether a value is a message expression to resolve: a message text, or a
/// localized value carrying a message in one of its locales.
pub(super) fn is_message_value(value: &Value) -> bool {
    match value {
        Value::Text(text) => crate::message::is_message(text),
        Value::Localized(map) => map.values().any(|text| crate::message::is_message(text)),
        _ => false,
    }
}

/// Resolve a message value in the locale in scope; the selected text
/// replaces the value as a [`Value::Text`], and a diagnostic names the path
/// and slot of the value.
fn resolve_message(
    value: &mut Value,
    context: &Context<'_>,
    base_path: &str,
    slot: Option<&str>,
    errors: &mut Vec<Diagnostic>,
    span: Option<Span>,
) {
    match crate::message::resolve(value, &context.locale, context) {
        Ok(resolved) => *value = resolved,
        Err(mut diagnostic) => {
            diagnostic.path = base_path.to_string();
            if diagnostic.slot.is_none() {
                diagnostic.slot = slot.map(str::to_string);
            }
            if span.is_some() {
                diagnostic.span = span;
            }
            errors.push(diagnostic);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_value(
    value: &mut Value,
    context: &Context<'_>,
    base_path: &str,
    slot: Option<&str>,
    errors: &mut Vec<Diagnostic>,
    span: Option<Span>,
    location: Option<&str>,
) {
    // A traced evaluation names the slot path in the steps of its expression
    // and interpolation, without changing the path a diagnostic names.
    let traced_context = context.is_traced().then(|| Context {
        trace_path: Some(base_path.to_string()),
        ..context.clone()
    });
    let context = traced_context.as_ref().unwrap_or(context);
    if is_message_value(value) {
        resolve_message(value, context, base_path, slot, errors, span);
        return;
    }
    match value {
        Value::Expression(text) => match expr::parse(text) {
            Ok(expression) => match expression.evaluate(context) {
                Ok(result) => *value = result,
                Err(diagnostic) => errors.push(located(diagnostic, span)),
            },
            Err(diagnostic) => {
                let diagnostic = located(diagnostic, span);
                context.record(
                    TraceKind::Expression,
                    format!("= {text}"),
                    None,
                    Some(diagnostic.clone()),
                );
                errors.push(diagnostic);
            }
        },
        Value::Text(text) => match interpolate(text, context) {
            Ok(result) => *text = result,
            Err(diagnostic) => {
                let diagnostic = located(diagnostic, span);
                context.record(
                    TraceKind::Expression,
                    text.clone(),
                    None,
                    Some(diagnostic.clone()),
                );
                errors.push(diagnostic);
            }
        },
        Value::List(items) => {
            for (index, item) in items.iter_mut().enumerate() {
                let item_location = location.map(|location| format!("{location}[{index}]"));
                evaluate_value(
                    item,
                    context,
                    base_path,
                    slot,
                    errors,
                    span,
                    item_location.as_deref(),
                );
            }
        }
        Value::Map(map) => {
            for (key, item) in map.iter_mut() {
                let item_location = location.map(|location| format!("{location}.{key}"));
                evaluate_value(
                    item,
                    context,
                    base_path,
                    slot,
                    errors,
                    span,
                    item_location.as_deref(),
                );
            }
        }
        Value::Node(child) => {
            let path = crate::core::child_path(base_path, child);
            evaluate_node_at(child, context, path, location, errors);
        }
        _ => {}
    }
}

fn head_of(child: &Node) -> &str {
    match child.slots.get("head") {
        Some(Value::Text(head)) => head.as_str(),
        _ => "",
    }
}

/// The loop object of an iteration: `index`, `first`, `last` and `length`
/// (Core II, *Iteration*).
fn loop_object(index: usize, length: usize) -> Value {
    let mut map = std::collections::BTreeMap::new();
    map.insert("index".to_string(), Value::Number((index + 1) as f64));
    map.insert("first".to_string(), Value::Boolean(index == 0));
    map.insert("last".to_string(), Value::Boolean(index + 1 == length));
    map.insert("length".to_string(), Value::Number(length as f64));
    Value::Map(map)
}

fn loop_diagnostic(message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Eval-005".to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message: message.into(),
        span: None,
    }
}

/// Push the loop body, evaluated in the given context (once per iteration).
fn push_body(
    child: &Node,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    for (index, value) in child.content.iter().enumerate() {
        let span = child.content_spans.get(index).and_then(Option::as_ref);
        evaluate_content_value(value.clone(), context, errors, out, span, None);
    }
}

/// `for name in expression [limit: n] [offset: n] [reversed] { body }`:
/// evaluate the body for each element of the list.
fn expand_for(
    child: &Node,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    let head_span = child.slot_span("head");
    let Some((variable, expression_text, modifiers)) = parse_for_head(head_of(child)) else {
        errors.push(located(
            loop_diagnostic("a for loop is written `for name in expression`"),
            head_span,
        ));
        return;
    };
    let mut items = match expr::parse(&expression_text).and_then(|e| e.evaluate(context)) {
        Ok(Value::List(items)) => items,
        Ok(other) => {
            errors.push(located(
                loop_diagnostic(format!(
                    "a for loop walks a list, not {}",
                    expr::describe_value(&other)
                )),
                head_span,
            ));
            return;
        }
        Err(diagnostic) => {
            errors.push(located(diagnostic, head_span));
            return;
        }
    };
    if let Some(offset) = modifiers.offset {
        items = items.into_iter().skip(offset).collect();
    }
    if modifiers.reversed {
        items.reverse();
    }
    if let Some(limit) = modifiers.limit {
        items.truncate(limit);
    }
    let length = items.len();
    for (index, item) in items.into_iter().enumerate() {
        if let Err(diagnostic) = context.iteration() {
            errors.push(diagnostic);
            return;
        }
        let mut inner = context.clone();
        inner.bindings.insert(variable.clone(), item);
        inner
            .bindings
            .insert("loop".to_string(), loop_object(index, length));
        push_body(child, &inner, errors, out);
    }
}

/// `repeat n as name { body }`: evaluate the body n times, binding the loop
/// object to `name`.
fn expand_repeat(
    child: &Node,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    let head_span = child.slot_span("head");
    let Some((count_text, name)) = parse_repeat_head(head_of(child)) else {
        errors.push(located(
            loop_diagnostic("a repeat loop is written `repeat n as name`"),
            head_span,
        ));
        return;
    };
    let count = match expr::parse(&count_text).and_then(|e| e.evaluate(context)) {
        Ok(Value::Number(number)) if number >= 0.0 => number as usize,
        Ok(other) => {
            errors.push(located(
                loop_diagnostic(format!(
                    "a repeat loop repeats a number, not {}",
                    expr::describe_value(&other)
                )),
                head_span,
            ));
            return;
        }
        Err(diagnostic) => {
            errors.push(located(diagnostic, head_span));
            return;
        }
    };
    for index in 0..count {
        if let Err(diagnostic) = context.iteration() {
            errors.push(diagnostic);
            return;
        }
        let mut inner = context.clone();
        let object = loop_object(index, count);
        if !name.is_empty() {
            inner.bindings.insert(name.clone(), object.clone());
        }
        inner.bindings.insert("loop".to_string(), object);
        push_body(child, &inner, errors, out);
    }
}

/// `rule name { body }`: the rule's body is the derivation, spliced at the
/// position of the rule (Core II, *Rules and derivation*).
///
/// A `rule name` line inside a body — or at any position — invokes the
/// declared rule: its body is spliced again, at one more depth. A recursion
/// past the depth budget is `SG-Eval-003`; a `rule name` line that names no
/// declared rule stays the text it was written as.
fn expand_rule(
    child: &Node,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    let name = crate::parser::rule_name(head_of(child)).unwrap_or_default();
    if is_rule_invocation(child) {
        // A rule invocation reads the declaration it names.
        context.depend(incremental::Dependency::Rule(name.clone()));
        match context.rules.get(&name) {
            Some(declaration) => {
                expand_rule_body(&name, &declaration.content, context, errors, out)
            }
            None => {
                if let Some(Value::Text(head)) = child.slots.get("head") {
                    out.push(Value::Text(head.clone()));
                }
            }
        }
        return;
    }
    expand_rule_body(&name, &child.content, context, errors, out);
}

fn is_rule_invocation(node: &Node) -> bool {
    matches!(node.slots.get("invoke"), Some(Value::Boolean(true)))
}

/// Splice a rule body at one more depth; the depth budget bounds the recursion
/// (R3, `SG-Eval-003`).
fn expand_rule_body(
    name: &str,
    body: &[Value],
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    let label = format!("rule {name}");
    if context.depth >= context.limits.depth {
        let diagnostic = context.depth_exceeded("rule", name);
        context.record(TraceKind::Rule, label, None, Some(diagnostic.clone()));
        errors.push(diagnostic);
        return;
    }
    if let Err(diagnostic) = context.tick() {
        context.record(TraceKind::Rule, label, None, Some(diagnostic.clone()));
        errors.push(diagnostic);
        return;
    }
    let mut inner = context.clone();
    inner.depth = context.depth + 1;
    let start_values = out.len();
    let start_errors = errors.len();
    for value in body {
        evaluate_content_value(value.clone(), &inner, errors, out, None, None);
    }
    if errors.len() > start_errors {
        let diagnostic = errors[start_errors].clone();
        context.record(TraceKind::Rule, label, None, Some(diagnostic));
    } else {
        context.record(
            TraceKind::Rule,
            label,
            Some(trace_values(&out[start_values..])),
            None,
        );
    }
}

/// The value a rule step records: the content values the body spliced, each
/// rendered for a trace, bounded to the first eight.
fn trace_values(values: &[Value]) -> String {
    if values.is_empty() {
        return "0 content values".to_string();
    }
    let shown: Vec<String> = values
        .iter()
        .take(8)
        .map(expr::render_trace_value)
        .collect();
    let noun = if values.len() == 1 { "value" } else { "values" };
    if values.len() > shown.len() {
        format!("{} {noun}: {}, …", values.len(), shown.join(", "))
    } else {
        format!("{} {noun}: {}", values.len(), shown.join(", "))
    }
}

/// The rule declarations of a document, by name: `rule <name> { body }` nodes,
/// not the `rule <name>` invocations that call them.
pub(crate) fn collect_rule_declarations(document: &Document) -> BTreeMap<String, Node> {
    let mut rules = BTreeMap::new();
    collect_rules_in_node(&document.root, &mut rules);
    rules
}

fn collect_rules_in_node(node: &Node, rules: &mut BTreeMap<String, Node>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == "rule" && !is_rule_invocation(child) {
                if let Some(Value::Text(head)) = child.slots.get("head") {
                    if let Some(name) = crate::parser::rule_name(head) {
                        rules.entry(name).or_insert_with(|| (**child).clone());
                    }
                }
            }
            collect_rules_in_node(child, rules);
        }
    }
}

/// `if condition { body }`: keep the body when the condition is true.
fn expand_if(
    child: &Node,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    let head_span = child.slot_span("head");
    let Some(condition_text) = head_of(child).trim().strip_prefix("if") else {
        errors.push(located(
            loop_diagnostic("an if block is written `if condition`"),
            head_span,
        ));
        return;
    };
    match expr::parse(condition_text.trim()).and_then(|e| e.evaluate(context)) {
        Ok(Value::Boolean(true)) => push_body(child, context, errors, out),
        Ok(Value::Boolean(false)) => {}
        Ok(other) => errors.push(Diagnostic {
            constraint: Some("condition: boolean".to_string()),
            suggestion: Some("Write an expression that yields `true` or `false`.".to_string()),
            code: "SG-Type-010".to_string(),
            path: String::new(),
            slot: None,
            value: None,
            message: format!(
                "a condition is not a boolean (got {})",
                expr::describe_value(&other)
            ),
            span: head_span,
        }),
        Err(diagnostic) => errors.push(located(diagnostic, head_span)),
    }
}

#[derive(Default)]
struct LoopModifiers {
    limit: Option<usize>,
    offset: Option<usize>,
    reversed: bool,
}

fn parse_for_head(head: &str) -> Option<(String, String, LoopModifiers)> {
    let rest = head.trim().strip_prefix("for ")?;
    let (variable, after) = rest.split_once(" in ")?;
    let variable = variable.trim();
    if variable.is_empty() {
        return None;
    }
    let (expression, modifiers) = split_loop_modifiers(after);
    Some((
        variable.to_string(),
        expression.trim().to_string(),
        parse_loop_modifiers(modifiers),
    ))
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

fn parse_loop_modifiers(text: &str) -> LoopModifiers {
    let mut modifiers = LoopModifiers::default();
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut index = 0usize;
    while index < tokens.len() {
        match tokens[index] {
            "limit:" => {
                if let Some(value) = tokens.get(index + 1).and_then(|t| t.parse().ok()) {
                    modifiers.limit = Some(value);
                }
                index += 2;
            }
            "offset:" => {
                if let Some(value) = tokens.get(index + 1).and_then(|t| t.parse().ok()) {
                    modifiers.offset = Some(value);
                }
                index += 2;
            }
            "reversed" => {
                modifiers.reversed = true;
                index += 1;
            }
            _ => index += 1,
        }
    }
    modifiers
}

/// Evaluate the interpolations of a text into segments: a brace span whose
/// first declaration is not `type:` is an expression; an inline construct and
/// a CHAM annotation entry are left as written. A node result stands as a
/// `Value::Node` segment where the interpolation stood; any other result is
/// rendered into the surrounding text.
fn interpolate_values(text: &str, context: &Context<'_>) -> Result<Vec<Value>, Diagnostic> {
    if !text.contains('{') {
        return Ok(vec![Value::Text(text.to_string())]);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Value> = Vec::new();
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
            return Err(expr::unterminated_span_diagnostic());
        };
        let inner: String = chars[index + 1..end].iter().collect();
        let trimmed = inner.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("type:")
            || crate::annotation::is_entry(trimmed)
            || crate::annotation::is_marker_token(trimmed)
        {
            literal.extend(&chars[index..=end]);
        } else {
            let expression = expr::parse(trimmed)?;
            let value = match &expression {
                // A bare reference in text stands as a cross-reference to
                // its target, not as a splice of the whole target node.
                expr::Expr::Reference(reference) => {
                    expression.evaluate(context)?;
                    crate::projections::xref_value(reference, None, None, None)
                }
                _ => expression.evaluate(context)?,
            };
            match value {
                Value::Node(node) => {
                    if !literal.is_empty() {
                        out.push(Value::Text(std::mem::take(&mut literal)));
                    }
                    out.push(Value::Node(node));
                }
                other => literal.push_str(&render_value(&other)),
            }
        }
        index = end + 1;
    }
    if !literal.is_empty() || out.is_empty() {
        out.push(Value::Text(literal));
    }
    Ok(out)
}

/// Evaluate the interpolations of a text into one string.
fn interpolate(text: &str, context: &Context<'_>) -> Result<String, Diagnostic> {
    if !text.contains('{') {
        return Ok(text.to_string());
    }
    let mut out = String::new();
    for value in interpolate_values(text, context)? {
        out.push_str(&render_value(&value));
    }
    Ok(out)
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

/// Render a value as content text.
pub fn render_value(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Number(number) => {
            if number.fract() == 0.0 {
                format!("{}", *number as i64)
            } else {
                format!("{number}")
            }
        }
        Value::Quantity(quantity) => quantity.render(),
        Value::Temporal(temporal) => temporal.render(),
        Value::Interval(interval) => interval.render(),
        Value::Version(version) => version.render(),
        Value::Formula(formula) => formula.render(),
        Value::Boolean(boolean) => boolean.to_string(),
        Value::Nil => String::new(),
        Value::List(items) => items
            .iter()
            .map(render_value)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Node(node) => node_text(node),
        other => format!("{other:?}"),
    }
}

/// The text contents of a node: its `text` slot, else its content, else its
/// `title` slot, else its text-bearing slot values.
fn node_text(node: &Node) -> String {
    if let Some(Value::Text(text)) = node.slots.get("text") {
        return text.clone();
    }
    if !node.content.is_empty() {
        let parts: Vec<String> = node
            .content
            .iter()
            .filter_map(node_part_text)
            .filter(|text| !text.is_empty())
            .collect();
        if !parts.is_empty() {
            return parts.join(" ");
        }
    }
    if let Some(Value::Text(title)) = node.slots.get("title") {
        return title.clone();
    }
    let parts: Vec<String> = node
        .slots
        .values()
        .filter_map(node_part_text)
        .filter(|text| !text.is_empty())
        .collect();
    parts.join(" ")
}

/// The text of a value inside a node, where it has one.
fn node_part_text(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Number(_)
        | Value::Quantity(_)
        | Value::Temporal(_)
        | Value::Interval(_)
        | Value::Version(_)
        | Value::Formula(_)
        | Value::Boolean(_) => Some(render_value(value)),
        Value::List(items) => {
            let parts: Vec<String> = items.iter().filter_map(node_part_text).collect();
            (!parts.is_empty()).then(|| parts.join(" "))
        }
        Value::Map(map) => {
            let parts: Vec<String> = map.values().filter_map(node_part_text).collect();
            (!parts.is_empty()).then(|| parts.join(" "))
        }
        Value::Localized(map) => {
            let parts: Vec<&String> = map.values().filter(|text| !text.is_empty()).collect();
            (!parts.is_empty()).then(|| {
                parts
                    .iter()
                    .map(|text| text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
        }
        Value::Node(node) => Some(node_text(node)),
        Value::Nil | Value::Reference(_) | Value::Expression(_) => None,
    }
}

/// Check the document's `assert` nodes: each must evaluate to the boolean
/// `true` (Core II, *Assertions*).
fn check_assertions(document: &Document, context: &Context<'_>, errors: &mut Vec<Diagnostic>) {
    let mut assert_nodes = Vec::new();
    collect_typed(&document.root, "assert", &mut assert_nodes);
    for assertion in assert_nodes {
        let Some(Value::Text(text)) = assertion.content.first() else {
            continue;
        };
        let span = assertion.content_span(0);
        match expr::parse(text).and_then(|expression| expression.evaluate(context)) {
            Ok(Value::Boolean(true)) => {}
            Ok(Value::Boolean(false)) => errors.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Eval-002".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: format!("the assertion is false: {text}"),
                span,
            }),
            Ok(other) => errors.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Eval-002".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: format!("the assertion is not a boolean: {text} evaluates to {other:?}"),
                span,
            }),
            Err(diagnostic) => errors.push(located(diagnostic, span)),
        }
    }
    for module in document.vocabulary.modules.values() {
        for profile in &module.profiles {
            for assertion in &profile.assertions {
                let text = assertion.expression.trim();
                if text.is_empty() {
                    continue;
                }
                match expr::parse(text).and_then(|expression| expression.evaluate(context)) {
                    Ok(Value::Boolean(true)) => {}
                    Ok(Value::Boolean(false)) => errors.push(Diagnostic { constraint: None, suggestion: None,
                        code: "SG-Eval-002".to_string(),
                        path: "document".to_string(),
                        slot: None,
                        value: Some(module.name.clone()),
                        message: format!(
                            "the assertion `{text}` declared by the model `{}` is false",
                            module.name
                        ),
                        span: None,
                    }),
                    Ok(other) => errors.push(Diagnostic { constraint: None, suggestion: None,
                        code: "SG-Eval-002".to_string(),
                        path: "document".to_string(),
                        slot: None,
                        value: Some(module.name.clone()),
                        message: format!(
                            "the assertion `{text}` declared by the model `{}` is not a boolean: it evaluates to {}",
                            module.name,
                            expr::describe_value(&other)
                        ),
                        span: None,
                    }),
                    Err(diagnostic) => errors.push(Diagnostic {
                        message: format!(
                            "the assertion `{text}` declared by the model `{}` could not be evaluated: {}",
                            module.name, diagnostic.message
                        ),
                        path: "document".to_string(),
                        ..diagnostic
                    }),
                }
            }
        }
    }
}

/// Collect the descendant nodes of a type value, in document order.
fn collect_typed<'a>(node: &'a Node, type_value: &str, out: &mut Vec<&'a Node>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == type_value {
                out.push(child);
            }
            collect_typed(child, type_value, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document_from(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    #[test]
    fn an_assert_that_holds_passes() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nassert count(sections) >= 1\n",
        );
        assert!(evaluate(&document).is_ok());
    }

    #[test]
    fn an_assert_that_fails_is_sg_eval_002() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nassert count(sections) == 0\n",
        );
        let error = evaluate(&document).unwrap_err();
        assert_eq!(error[0].code, "SG-Eval-002");
    }

    #[test]
    fn a_let_binding_is_in_scope() {
        let document = document_from("let kind: \"annex\"\n");
        let value = evaluate_expression(
            &document,
            "match kind { \"clause\" -> 1, \"annex\" -> 2, else -> 3 }",
        )
        .unwrap();
        assert_eq!(value, Value::Number(2.0));
    }

    #[test]
    fn an_expression_evaluates_over_the_graph() {
        let document = document_from(
            "~~ Normative references\ntype: iso-standard.section.normref\nobligation: normative\n\n~~ Terms\ntype: iso-standard.section.terms\nobligation: informative\n",
        );
        let value = evaluate_expression(
            &document,
            "sections[? obligation == \"normative\"] |> count",
        )
        .unwrap();
        assert_eq!(value, Value::Number(1.0));
    }

    #[test]
    fn a_step_that_names_no_slot_is_sg_unresolved_002() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let error = evaluate_expression(&document, "sections.name").unwrap_err();
        assert_eq!(error[0].code, "SG-Unresolved-002");
    }

    #[test]
    fn an_expression_value_is_evaluated() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\ncount: = count(sections)\n");
        let evaluated = evaluate(&document).unwrap();
        let section = match &evaluated.root.content[0] {
            Value::Node(section) => section,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            section.slots.get("count"),
            Some(&Value::Number(1.0)),
            "the expression value is replaced by its result"
        );
    }

    #[test]
    fn interpolations_are_evaluated() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nThere are { count(sections) } sections.\n",
        );
        let evaluated = evaluate(&document).unwrap();
        let section = match &evaluated.root.content[0] {
            Value::Node(section) => section,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            section.content,
            vec![Value::Text("There are 1 sections.".to_string())]
        );
    }

    #[test]
    fn an_inline_construct_span_is_left_as_written() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nThe { type: strong | value } stays.\n",
        );
        let evaluated = evaluate(&document).unwrap();
        let section = match &evaluated.root.content[0] {
            Value::Node(section) => section,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            section.content,
            vec![Value::Text(
                "The { type: strong | value } stays.".to_string()
            )]
        );
    }

    #[test]
    fn a_for_loop_expands_its_body() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\n~~ Terms\ntype: iso-standard.section.terms\n\nfor c in sections {\n  ~~ { c.title } clone\n  type: iso-standard.section.clause\n}\n",
        );
        let evaluated = evaluate(&document).unwrap();
        let terms = match &evaluated.root.content[1] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(terms.type_value, "iso-standard.section.terms");
        assert_eq!(terms.content.len(), 2, "one clause per section");
        let mut titles = Vec::new();
        for value in &terms.content {
            let Value::Node(node) = value else {
                panic!("expected a node, got {value:?}")
            };
            assert_eq!(node.type_value, "iso-standard.section.clause");
            titles.push(node.slots.get("title").cloned().unwrap_or(Value::Nil));
        }
        assert_eq!(
            titles,
            vec![
                Value::Text("Scope clone".to_string()),
                Value::Text("Terms clone".to_string())
            ]
        );
    }

    #[test]
    fn a_for_loop_iterates_a_range() {
        let document =
            document_from("for i in 1..3 {\n  {\n  type: note\n  index: { i }\n  }\n}\n");
        let evaluated = evaluate(&document).unwrap();
        assert_eq!(evaluated.root.content.len(), 3);
        for (position, value) in evaluated.root.content.iter().enumerate() {
            let Value::Node(node) = value else {
                panic!("expected a node, got {value:?}")
            };
            assert_eq!(
                node.slots.get("index"),
                Some(&Value::Number((position + 1) as f64))
            );
        }
    }

    #[test]
    fn a_repeat_loop_expands_its_loop_object() {
        let document =
            document_from("repeat 3 as i {\n  {\n  type: note\n  index: { i.index }\n  }\n}\n");
        let evaluated = evaluate(&document).unwrap();
        assert_eq!(evaluated.root.content.len(), 3);
        for (position, value) in evaluated.root.content.iter().enumerate() {
            let Value::Node(node) = value else {
                panic!("expected a node, got {value:?}")
            };
            assert_eq!(node.type_value, "note");
            assert_eq!(
                node.slots.get("index"),
                Some(&Value::Number((position + 1) as f64))
            );
        }
    }

    #[test]
    fn an_if_block_keeps_its_body_when_true_and_drops_it_when_false() {
        let kept = document_from("if count(sections) == 0 {\n  {\n  type: note\n  }\n}\n");
        assert_eq!(evaluate(&kept).unwrap().root.content.len(), 1);
        let dropped = document_from("if count(sections) > 0 {\n  {\n  type: note\n  }\n}\n");
        assert_eq!(evaluate(&dropped).unwrap().root.content.len(), 0);
    }

    #[test]
    fn a_rule_splices_its_derivation() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nrule copy {\n  for s in sections {\n    {\n    type: outline.entry\n    title: { s.title }\n    }\n  }\n}\n",
        );
        let evaluated = evaluate(&document).unwrap();
        let scope = match &evaluated.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        let entry = scope
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "outline.entry" => Some(node),
                _ => None,
            })
            .expect("the derived entry is spliced inside the scope");
        assert_eq!(
            entry.slots.get("title"),
            Some(&Value::Text("Scope".to_string()))
        );
    }

    #[test]
    fn this_is_the_node_in_scope() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\nAt { this.type }.\n");
        let evaluated = evaluate(&document).unwrap();
        let scope = match &evaluated.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            scope.content,
            vec![Value::Text("At iso-standard.section.scope.".to_string())]
        );
    }

    #[test]
    fn parent_is_the_parent_node() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\n~~~ Inner\ntype: iso-standard.section.clause\n\nParent is { parent.type }.\n",
        );
        let evaluated = evaluate(&document).unwrap();
        let scope = match &evaluated.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        let inner = match &scope.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            inner.content,
            vec![Value::Text(
                "Parent is iso-standard.section.scope.".to_string()
            )]
        );
    }

    #[test]
    fn a_pipeline_filters_with_a_lambda() {
        let document = document_from(
            "~~ Normative references\ntype: iso-standard.section.normref\nobligation: normative\n\n~~ Terms\ntype: iso-standard.section.terms\nobligation: informative\n",
        );
        let value = evaluate_expression(
            &document,
            "sections |> filter((s) -> s.obligation == \"normative\") |> count",
        )
        .unwrap();
        assert_eq!(value, Value::Number(1.0));
    }

    #[test]
    fn a_pipeline_maps_and_joins_with_lambdas() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let value =
            evaluate_expression(&document, "sections |> map((s) -> s.title) |> join(\", \")")
                .unwrap();
        assert_eq!(value, Value::Text("Scope".to_string()));
    }

    #[test]
    fn a_sort_orders_by_a_slot() {
        let document = document_from(
            "~~ Zebra\ntype: iso-standard.section.clause\norder: 2\n\n~~ Alpha\ntype: iso-standard.section.clause\norder: 1\n",
        );
        let value = evaluate_expression(
            &document,
            "sections |> sort(by: \"title\") |> map((s) -> s.title) |> join(\", \")",
        )
        .unwrap();
        assert_eq!(value, Value::Text("Alpha, Zebra".to_string()));
    }

    #[test]
    fn modules_loaded_lists_the_use_modules() {
        let document = document_from("use iso-standard\nuse glossarist\n");
        let value = evaluate_expression(&document, "modules.loaded |> join(\", \")").unwrap();
        assert_eq!(value, Value::Text("iso-standard, glossarist".to_string()));
    }

    #[test]
    fn types_available_lists_the_document_types() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let value = evaluate_expression(&document, "types.available |> count").unwrap();
        assert_eq!(value, Value::Number(1.0));
    }

    #[test]
    fn model_describe_reports_the_type_and_its_slots() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let value =
            evaluate_expression(&document, "model.describe(this.type).slots |> count").unwrap();
        assert_eq!(value, Value::Number(0.0));
        let value = evaluate_expression(
            &document,
            "model.describe(\"iso-standard.section.scope\").type",
        )
        .unwrap();
        assert_eq!(value, Value::Text("iso-standard.section.scope".to_string()));
    }

    #[test]
    fn a_method_call_passes_its_receiver_as_the_first_argument() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n");
        let value = evaluate_expression(&document, "sections.count()").unwrap();
        assert_eq!(value, Value::Number(1.0));
    }

    #[test]
    fn this_path_is_the_path_of_the_node_from_the_document_root() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nAt { this.path }.\n\n~~~ Clause\ntype: iso-standard.section.clause\n\nHere { this.path }.\n",
        );
        let evaluated = evaluate(&document).unwrap();
        assert_eq!(
            evaluate_expression(&document, "this.path").unwrap(),
            Value::Text("document".to_string()),
            "the document root is `document`"
        );
        let scope = match &evaluated.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            scope.content[0],
            Value::Text("At document.iso-standard.section.scope.".to_string())
        );
        let clause = match &scope.content[1] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            clause.content[0],
            Value::Text(
                "Here document.iso-standard.section.scope.iso-standard.section.clause.".to_string()
            )
        );
    }

    #[test]
    fn this_path_is_reported_by_the_interpolation_values() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nAt { this.path }.\n\n~~~ Clause\ntype: iso-standard.section.clause\n\nHere { this.path }.\n",
        );
        let values = interpolation_values(&document).unwrap();
        assert_eq!(
            values,
            vec![
                Value::Text("document.iso-standard.section.scope".to_string()),
                Value::Text(
                    "document.iso-standard.section.scope.iso-standard.section.clause".to_string()
                ),
            ]
        );
    }

    #[test]
    fn a_node_with_an_identifier_is_named_by_it_in_its_path() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope-1\n\nAt { this.path }.\n",
        );
        let evaluated = evaluate(&document).unwrap();
        let scope = match &evaluated.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            scope.content[0],
            Value::Text("At document.#scope-1.".to_string())
        );
        assert_eq!(
            evaluate_expression(&document, "sections[0].path").unwrap(),
            Value::Text("document.#scope-1".to_string())
        );
    }

    #[test]
    fn self_root_and_doc_are_the_current_node_the_root_and_the_document() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nSelf is { self.type }, root is { root.type }, doc is { doc.type }, parent is { parent.type }.\n",
        );
        let evaluated = evaluate(&document).unwrap();
        let scope = match &evaluated.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(
            scope.content[0],
            Value::Text(
                "Self is iso-standard.section.scope, root is document, doc is document, parent is document."
                    .to_string()
            )
        );
    }

    #[test]
    fn a_nodes_sections_are_its_descendant_sections() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\n~~~ Clause\ntype: iso-standard.section.clause\n\nBody.\n",
        );
        assert_eq!(
            evaluate_expression(&document, "sections[0].sections |> count").unwrap(),
            Value::Number(1.0)
        );
        assert_eq!(
            evaluate_expression(&document, "this.sections |> count").unwrap(),
            Value::Number(2.0)
        );
    }

    #[test]
    fn backrefs_are_the_nodes_that_reference_a_node() {
        let document = document_from(
            "~~ Target\ntype: iso-standard.section.clause\nid: target\n\nReferenced by { backrefs(this) |> count } nodes.\n\n~~ Source\ntype: iso-standard.section.clause\nid: source\nrelated: #target\n\nSee { type: citation, target: #target | ISO }.\n",
        );
        let evaluated = evaluate(&document).unwrap();
        let target = match &evaluated.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(target.id.as_deref(), Some("target"));
        assert_eq!(
            target.content.last(),
            Some(&Value::Text("Referenced by 1 nodes.".to_string()))
        );
    }

    #[test]
    fn an_interpolated_reference_is_a_cross_reference_not_a_spliced_node() {
        let document = document_from(
            "~~ Target\ntype: iso-standard.section.clause\nid: target\n\nBody.\n\n~~ Source\ntype: iso-standard.section.clause\nid: source\n\nSee { #target }.\n",
        );
        let evaluated = evaluate(&document).expect("the document evaluates");
        let source = evaluated
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.id.as_deref() == Some("source") => Some(node.as_ref()),
                _ => None,
            })
            .expect("the source section is in the graph");
        let xref = source
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "xref" => Some(node.as_ref()),
                _ => None,
            })
            .expect("the bare reference evaluates to an xref placeholder");
        assert_eq!(
            xref.slots.get("target"),
            Some(&Value::Reference("target".to_string()))
        );
        assert!(
            !source.content.iter().any(|value| match value {
                Value::Node(node) => node.id.as_deref() == Some("target"),
                _ => false,
            }),
            "the target node is not spliced into the source's content"
        );
    }

    #[test]
    fn backrefs_count_xref_references_in_text() {
        let document = document_from(
            "~~ Target\ntype: iso-standard.section.clause\nid: target\n\n~~ Source\ntype: iso-standard.section.clause\n\nSee { xref(#target) }.\n",
        );
        assert_eq!(
            evaluate_expression(&document, "backrefs(#target) |> count").unwrap(),
            Value::Number(1.0)
        );
        let unreferenced =
            document_from("~~ Alone\ntype: iso-standard.section.clause\nid: alone\n");
        assert_eq!(
            evaluate_expression(&unreferenced, "backrefs(#alone) |> count").unwrap(),
            Value::Number(0.0)
        );
    }

    #[test]
    fn a_declared_limits_node_sets_the_budgets() {
        let document = document_from("limits {\n  steps: 3\n}\n");
        let error = evaluate_expression(&document, "1 + 2 + 3").unwrap_err();
        assert_eq!(error[0].code, "SG-Eval-001");
        assert!(error[0].message.contains("steps"));
        assert!(
            evaluate_expression(&document, "1 + 2").is_ok(),
            "the budget is what the document declares"
        );
    }

    #[test]
    fn evaluate_with_limits_sets_the_budget_the_document_does_not_declare() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\n{ count(sections) }\n");
        let limits = Limits {
            steps: 1,
            ..Limits::default()
        };
        let error = evaluate_with_limits(&document, &limits).unwrap_err();
        assert_eq!(error[0].code, "SG-Eval-001");
    }

    #[test]
    fn evaluate_with_inputs_and_limits_binds_inputs_and_applies_the_budget() {
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\n{ count(sections) }\n");
        let limits = Limits {
            steps: 1,
            ..Limits::default()
        };
        let error =
            evaluate_with_inputs_and_limits(&document, &BTreeMap::new(), &limits).unwrap_err();
        assert_eq!(error[0].code, "SG-Eval-001");
        let document =
            document_from("~~ Scope\ntype: iso-standard.section.scope\n\nvalue: = name\n");
        let mut inputs = BTreeMap::new();
        inputs.insert("name".to_string(), Value::Text("World".to_string()));
        let evaluated =
            evaluate_with_inputs_and_limits(&document, &inputs, &Limits::default()).unwrap();
        assert!(crate::projections::to_json(&evaluated).contains("World"));
    }

    #[test]
    fn an_iteration_budget_exceeded_is_sg_eval_001() {
        let document = document_from(
            "limits {\n  iterations: 2\n}\n\nrepeat 5 {\n  {\n  type: note\n  }\n}\n",
        );
        let error = evaluate(&document).unwrap_err();
        assert_eq!(error[0].code, "SG-Eval-001");
        assert!(error[0].message.contains("iterations"));
    }

    #[test]
    fn a_recursive_rule_is_bound_by_the_depth_budget() {
        let document = document_from(
            "limits {\n  depth: 3\n}\n\n~~ Scope\ntype: iso-standard.section.scope\n\nrule outline {\n  for s in sections {\n    {\n    type: outline.entry\n    title: { s.title }\n    }\n\n    rule outline\n  }\n}\n",
        );
        let error = evaluate(&document).unwrap_err();
        assert_eq!(error[0].code, "SG-Eval-003");
        assert!(error[0].message.contains("outline"));
    }

    #[test]
    fn a_terminating_recursive_rule_splices_its_derivation_at_each_depth() {
        let document = document_from(
            "let current: nil\n\n~~ Scope\ntype: iso-standard.section.scope\n\n~~~ Clause\ntype: iso-standard.section.clause\n\nrule walk {\n  for current in (if current == nil then sections else current.sections) {\n    {\n    type: outline.entry\n    title: { current.title }\n    }\n\n    rule walk\n  }\n}\n",
        );
        let evaluated = evaluate(&document).expect("the recursion terminates");
        let scope = match &evaluated.root.content[1] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        let clause = match &scope.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        let titles: Vec<Value> = clause
            .content
            .iter()
            .filter_map(|value| match value {
                Value::Node(node) if node.type_value == "outline.entry" => {
                    Some(node.slots.get("title").cloned().unwrap_or(Value::Nil))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            titles,
            vec![
                Value::Text("Scope".to_string()),
                Value::Text("Clause".to_string()),
                Value::Text("Clause".to_string())
            ]
        );
    }

    fn node_slot<'a>(document: &'a Document, type_value: &str, slot: &str) -> &'a Value {
        fn find<'a>(node: &'a Node, type_value: &str, slot: &str) -> Option<&'a Value> {
            if node.type_value == type_value {
                return node.slots.get(slot);
            }
            for value in &node.content {
                if let Value::Node(child) = value {
                    if let Some(found) = find(child, type_value, slot) {
                        return Some(found);
                    }
                }
            }
            None
        }
        find(&document.root, type_value, slot).expect("the slot is in the evaluated graph")
    }

    #[test]
    fn a_slot_message_is_resolved_in_the_locale_of_the_node() {
        let document = document_from(
            "{\ntype: demo.requirement\nobligation: normative\ntext: message(select(obligation) { normative: \"shall\", recommended: \"should\" })\n}\n",
        );
        let evaluated = evaluate(&document).expect("the document evaluates");
        assert_eq!(
            node_slot(&evaluated, "demo.requirement", "text"),
            &Value::Text("shall".to_string())
        );
    }

    #[test]
    fn a_localized_message_resolves_the_entry_of_the_node_locale() {
        let document = document_from(
            "{\ntype: demo.section\nid: s1\nlocale: \"fr\"\ntitle: {\n  en: message(plural(1) { one: \"1 clause\", other: \"{n} clauses\" })\n  fr: message(plural(1) { one: \"1 article\", other: \"{n} articles\" })\n}\n}\n",
        );
        let evaluated = evaluate(&document).expect("the document evaluates");
        assert_eq!(
            node_slot(&evaluated, "demo.section", "title"),
            &Value::Text("1 article".to_string())
        );
    }

    #[test]
    fn a_plural_message_substitutes_the_count_and_selects_the_category() {
        let document = document_from(
            "{\ntype: demo.section\nid: s1\ncount: 5\ntitle: message(plural(count) { one: \"1 clause\", other: \"{n} clauses\" })\n}\n",
        );
        let evaluated = evaluate(&document).expect("the document evaluates");
        assert_eq!(
            node_slot(&evaluated, "demo.section", "title"),
            &Value::Text("5 clauses".to_string())
        );
        let japanese = document_from(
            "{\ntype: demo.section\nid: s1\nlocale: \"ja\"\ntitle: message(plural(1) { one: \"1 clause\", other: \"{n} clauses\" })\n}\n",
        );
        let evaluated = evaluate(&japanese).expect("the document evaluates");
        assert_eq!(
            node_slot(&evaluated, "demo.section", "title"),
            &Value::Text("1 clauses".to_string())
        );
    }

    #[test]
    fn a_message_inherits_the_locale_of_its_ancestor_and_the_document() {
        let document = document_from(
            "meta { locale: \"fr\" }\n\n{\ntype: demo.section\nid: s1\ntitle: {\n  en: message(plural(1) { one: \"1 clause\", other: \"{n} clauses\" })\n  fr: message(plural(1) { one: \"1 article\", other: \"{n} articles\" })\n}\n}\n",
        );
        let evaluated = evaluate(&document).expect("the document evaluates");
        assert_eq!(
            node_slot(&evaluated, "demo.section", "title"),
            &Value::Text("1 article".to_string())
        );
        let nested = document_from(
            "~~ Scope\ntype: demo.section\nlocale: fr\n\n{\ntype: demo.subsection\ntitle: {\n  en: message(plural(1) { one: \"1 clause\", other: \"{n} clauses\" })\n  fr: message(plural(1) { one: \"1 article\", other: \"{n} articles\" })\n}\n}\n",
        );
        let evaluated = evaluate(&nested).expect("the document evaluates");
        assert_eq!(
            node_slot(&evaluated, "demo.subsection", "title"),
            &Value::Text("1 article".to_string())
        );
    }

    #[test]
    fn a_nested_message_resolves_in_the_selected_variant() {
        let document = document_from(
            "{\ntype: demo.section\nid: s1\nlocale: \"en\"\ncount: 5\nkind: five\ntitle: message(plural(count) { one: \"one clause\", other: message(select(kind) { five: \"five clauses\", other: \"{n} clauses\" }) })\n}\n",
        );
        let evaluated = evaluate(&document).expect("the document evaluates");
        assert_eq!(
            node_slot(&evaluated, "demo.section", "title"),
            &Value::Text("five clauses".to_string())
        );
    }

    #[test]
    fn a_message_in_content_is_resolved() {
        let document = document_from(
            "{\ntype: note\nmessage(plural(2) { one: \"1 clause\", other: \"{n} clauses\" })\n}\n",
        );
        let evaluated = evaluate(&document).expect("the document evaluates");
        let note = match &evaluated.root.content[0] {
            Value::Node(node) => node,
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(note.content, vec![Value::Text("2 clauses".to_string())]);
    }

    #[test]
    fn a_plural_message_without_other_is_sg_type_002_at_the_slot() {
        let document = document_from(
            "{\ntype: demo.section\nid: s1\ntitle: message(plural(1) { one: \"1 clause\" })\n}\n",
        );
        let error = evaluate(&document).unwrap_err();
        assert!(
            error.iter().any(|diagnostic| {
                diagnostic.code == "SG-Type-002"
                    && diagnostic.slot.as_deref() == Some("other")
                    && diagnostic.path == "document.#s1.title"
            }),
            "{error:?}"
        );
    }

    #[test]
    fn an_unreadable_message_is_sg_lex_003_at_the_slot() {
        let document = document_from(
            "{\ntype: demo.section\nid: s1\ntitle: message(plural(1) { one: \"1 clause\", other: \"clauses\" }\n}\n",
        );
        let error = evaluate(&document).unwrap_err();
        assert!(
            error.iter().any(|diagnostic| {
                diagnostic.code == "SG-Lex-003"
                    && diagnostic.slot.as_deref() == Some("title")
                    && diagnostic.path == "document.#s1.title"
            }),
            "{error:?}"
        );
    }

    #[test]
    fn a_traced_expression_records_its_steps_and_value() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\n~~ Terms\ntype: iso-standard.section.terms\n",
        );
        let (result, trace) = evaluate_expression_traced(&document, "count(sections)");
        assert_eq!(result.unwrap(), Value::Number(2.0));
        assert!(
            trace.iter().any(|step| step.kind == TraceKind::Expression
                && step.label == "sections"
                && step.value.is_some()),
            "{trace:?}"
        );
        let last = trace.last().expect("the trace records the final step");
        assert_eq!(last.label, "count(sections)");
        assert_eq!(last.value.as_deref(), Some("2"));
        let (_, again) = evaluate_expression_traced(&document, "count(sections)");
        assert_eq!(trace, again, "the trace is a pure function of the input");
    }

    #[test]
    fn a_failing_expression_records_the_failing_step() {
        let document = document_from("~~ Scope\ntype: iso-standard.section.scope\n");
        let (result, trace) = evaluate_expression_traced(&document, "sections.nope");
        assert!(result.is_err());
        let last = trace.last().expect("the trace records the failing step");
        assert_eq!(last.label, "sections.nope");
        assert!(last.value.is_none());
        assert!(last.diagnostic.is_some(), "{trace:?}");
    }

    #[test]
    fn a_traced_evaluation_records_rule_applications_and_keeps_the_result() {
        let document = document_from(
            "~~ Scope\ntype: iso-standard.section.scope\n\nrule copy {\n  for s in sections {\n    {\n    type: outline.entry\n    title: { s.title }\n    }\n  }\n}\n",
        );
        let (result, trace) = evaluate_traced(&document);
        let evaluated = result.expect("the document evaluates");
        assert_eq!(evaluated, evaluate(&document).unwrap());
        let rule = trace
            .iter()
            .find(|step| step.kind == TraceKind::Rule)
            .unwrap_or_else(|| panic!("a rule step: {trace:?}"));
        assert_eq!(rule.label, "rule copy");
        assert!(
            rule.value
                .as_deref()
                .is_some_and(|value| value.contains("outline.entry")),
            "{rule:?}"
        );
        assert!(
            trace
                .iter()
                .any(|step| step.kind == TraceKind::Expression && step.label.contains("s.title")),
            "{trace:?}"
        );
    }

    #[test]
    fn a_traced_expression_records_a_template_call() {
        let document =
            document_from("template note(text: string) -> iso-standard.note {\n  text: text\n}\n");
        let (result, trace) = evaluate_expression_traced(&document, "note(\"hi\")");
        assert!(result.is_ok(), "{result:?}");
        let template = trace
            .iter()
            .find(|step| step.kind == TraceKind::Template)
            .unwrap_or_else(|| panic!("a template step: {trace:?}"));
        assert_eq!(template.label, "template note");
    }

    #[test]
    fn a_traced_evaluation_names_a_slot_path_in_its_steps() {
        let document = document_from("{\ntype: demo.section\nid: s1\nvalue: = 1 + 2\n}\n");
        let (result, trace) = evaluate_traced(&document);
        assert!(result.is_ok());
        let step = trace
            .iter()
            .find(|step| step.kind == TraceKind::Expression && step.label == "1 + 2")
            .unwrap_or_else(|| panic!("an expression step: {trace:?}"));
        assert_eq!(step.path, "document.#s1.value");
        assert_eq!(step.value.as_deref(), Some("3"));
    }

    #[test]
    fn an_era_date_resolves_through_the_era_model() {
        let document = document_from(
            "{\ntype: era.era\nid: heisei\nname: Heisei\nstart: 1989-01-08\nend: 2019-04-30\n}\n\n{\ntype: date.han\nid: date-1\nera: \"Heisei\"\nyear: 1\nmonth: 1\nday: 8\n}\n",
        );
        let evaluated = evaluate(&document).expect("the document evaluates");
        let date_node = evaluated
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.id.as_deref() == Some("date-1") => Some(node),
                _ => None,
            })
            .expect("the date node is in the evaluated graph");
        match date_node.slots.get("date") {
            Some(Value::Temporal(temporal)) => {
                assert_eq!(temporal.render(), "1989-01-08");
            }
            other => panic!("expected a resolved date, got {other:?}"),
        }
    }
}

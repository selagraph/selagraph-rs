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
//! The evaluator is tracked in selagraph/selagraph#18.

use crate::core::{Diagnostic, Document, Node, Value};
use expr::Context;

pub mod expr;
pub mod templates;

/// Evaluate a document over its own graph.
///
/// `let` bindings are evaluated in document order into the context; the
/// expression values (`key: = expr`) and the interpolations of text
/// (`{ expr }`) are evaluated in that context; every `assert` must be the
/// boolean `true` (Core II, *Assertions*).
pub fn evaluate(document: &Document) -> Result<Document, Vec<Diagnostic>> {
    let context = match context_for(document) {
        Ok(context) => context,
        Err(diagnostic) => return Err(vec![diagnostic]),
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
    if errors.is_empty() {
        Ok(evaluated)
    } else {
        Err(errors)
    }
}

/// Evaluate one expression over a document.
///
/// The document's `let` bindings are in scope, the document root is `this`
/// and `sections` walks the document's sections.
pub fn evaluate_expression(
    document: &Document,
    expression: &str,
) -> Result<Value, Vec<Diagnostic>> {
    let context = context_for(document).map_err(|diagnostic| vec![diagnostic])?;
    let expression = expr::parse(expression).map_err(|diagnostic| vec![diagnostic])?;
    expression
        .evaluate(&context)
        .map_err(|diagnostic| vec![diagnostic])
}

/// The values of the document's interpolations (`{ expr }`), in document
/// order (Core I, *Interpolation*).
///
/// The document's `let` bindings are in scope and each interpolation is
/// evaluated with its enclosing node as `this`, as [`evaluate`] does; the
/// values are returned as evaluated, before rendering into the surrounding
/// text.
pub fn interpolation_values(document: &Document) -> Result<Vec<Value>, Vec<Diagnostic>> {
    let context = context_for(document).map_err(|diagnostic| vec![diagnostic])?;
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
    if matches!(node.type_value.as_str(), "template" | "view") {
        return;
    }
    let node_context = Context {
        document: context.document,
        this: Some(Value::Node(Box::new(node.clone()))),
        parent: context.this.clone(),
        bindings: context.bindings.clone(),
        templates: context.templates.clone(),
        depth: context.depth,
    };
    for value in node.slots.values() {
        collect_interpolations_in_value(value, &node_context, values, errors);
    }
    for value in &node.content {
        collect_interpolations_in_value(value, &node_context, values, errors);
    }
}

fn collect_interpolations_in_value(
    value: &Value,
    context: &Context<'_>,
    values: &mut Vec<Value>,
    errors: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Text(text) => collect_text_interpolations(text, context, values, errors),
        Value::Node(child) => collect_interpolations_in_node(child, context, values, errors),
        Value::List(items) => {
            for item in items {
                collect_interpolations_in_value(item, context, values, errors);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_interpolations_in_value(item, context, values, errors);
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
                code: "SG-Lex-004".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: "a brace span is opened and not closed".to_string(),
            });
            return;
        };
        let inner: String = chars[index + 1..end].iter().collect();
        let trimmed = inner.trim();
        if !trimmed.is_empty() && !trimmed.starts_with("type:") && !is_annotation_entry(trimmed) {
            match expr::parse(trimmed).and_then(|expression| expression.evaluate(context)) {
                Ok(value) => values.push(value),
                Err(diagnostic) => errors.push(diagnostic),
            }
        }
        index = end + 1;
    }
}

/// The evaluation context of a document: the document root in scope and its
/// `let` bindings, evaluated in document order.
fn context_for(document: &Document) -> Result<Context<'_>, Diagnostic> {
    let mut context = Context::new(document);
    let mut let_nodes = Vec::new();
    collect_typed(&document.root, "let", &mut let_nodes);
    for binding in let_nodes {
        let Some(Value::Text(name)) = binding.slots.get("name") else {
            continue;
        };
        let Some(Value::Text(text)) = binding.content.first() else {
            continue;
        };
        let value = expr::parse(text)?.evaluate(&context)?;
        context.bindings.insert(name.clone(), value);
    }
    Ok(context)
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
    // This node is in scope: `this` is the node and `parent` is the node the
    // context named before it.
    let node_context = Context {
        document: context.document,
        this: Some(Value::Node(Box::new(node.clone()))),
        parent: context.this.clone(),
        bindings: context.bindings.clone(),
        templates: context.templates.clone(),
        depth: context.depth,
    };
    let context = &node_context;
    let keys: Vec<String> = node.slots.keys().cloned().collect();
    for key in keys {
        if let Some(value) = node.slots.get_mut(&key) {
            evaluate_value(value, context, errors);
        }
    }
    let type_value = node.type_value.clone();
    let content = std::mem::take(&mut node.content);
    node.content = evaluate_content(&type_value, content, context, errors);
}

/// Evaluate the content of a node of `type_value`: code, pseudocode,
/// verbatim and raw content is literal and never evaluated, a loop node is
/// expanded into its product, an interpolation is spliced as content.
pub(super) fn evaluate_content(
    type_value: &str,
    content: Vec<Value>,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
) -> Vec<Value> {
    let literal_content = matches!(type_value, "code" | "verbatim" | "raw" | "pseudocode");
    let mut out = Vec::new();
    for value in content {
        if literal_content && matches!(value, Value::Text(_)) {
            out.push(value);
            continue;
        }
        evaluate_content_value(value, context, errors, &mut out);
    }
    out
}

/// Evaluate one content value: a loop node (`for`, `repeat`, `if`) is expanded
/// into its product; a text is interpolated and a node result spliced in place
/// of the interpolation; anything else is evaluated and pushed.
fn evaluate_content_value(
    mut value: Value,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    match &mut value {
        Value::Node(child) if child.type_value == "for" => expand_for(child, context, errors, out),
        Value::Node(child) if child.type_value == "repeat" => {
            expand_repeat(child, context, errors, out)
        }
        Value::Node(child) if child.type_value == "if" => expand_if(child, context, errors, out),
        Value::Node(child) if child.type_value == "rule" => {
            expand_rule(child, context, errors, out)
        }
        Value::Text(text) => match interpolate_values(text, context) {
            Ok(values) => out.extend(values),
            Err(diagnostic) => errors.push(diagnostic),
        },
        _ => {
            evaluate_value(&mut value, context, errors);
            out.push(value);
        }
    }
}

fn evaluate_value(value: &mut Value, context: &Context<'_>, errors: &mut Vec<Diagnostic>) {
    match value {
        Value::Expression(text) => match expr::parse(text).and_then(|e| e.evaluate(context)) {
            Ok(result) => *value = result,
            Err(diagnostic) => errors.push(diagnostic),
        },
        Value::Text(text) => match interpolate(text, context) {
            Ok(result) => *text = result,
            Err(diagnostic) => errors.push(diagnostic),
        },
        Value::List(items) => {
            for item in items {
                evaluate_value(item, context, errors);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                evaluate_value(item, context, errors);
            }
        }
        Value::Node(child) => evaluate_node(child, context, errors),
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
        code: "SG-Eval-005".to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message: message.into(),
    }
}

/// Push the loop body, evaluated in the given context (once per iteration).
fn push_body(
    child: &Node,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    for value in &child.content {
        evaluate_content_value(value.clone(), context, errors, out);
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
    let Some((variable, expression_text, modifiers)) = parse_for_head(head_of(child)) else {
        errors.push(loop_diagnostic(
            "a for loop is written `for name in expression`",
        ));
        return;
    };
    let mut items = match expr::parse(&expression_text).and_then(|e| e.evaluate(context)) {
        Ok(Value::List(items)) => items,
        Ok(other) => {
            errors.push(loop_diagnostic(format!(
                "a for loop walks a list, not {}",
                expr::describe_value(&other)
            )));
            return;
        }
        Err(diagnostic) => {
            errors.push(diagnostic);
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
    let Some((count_text, name)) = parse_repeat_head(head_of(child)) else {
        errors.push(loop_diagnostic(
            "a repeat loop is written `repeat n as name`",
        ));
        return;
    };
    let count = match expr::parse(&count_text).and_then(|e| e.evaluate(context)) {
        Ok(Value::Number(number)) if number >= 0.0 => number as usize,
        Ok(other) => {
            errors.push(loop_diagnostic(format!(
                "a repeat loop repeats a number, not {}",
                expr::describe_value(&other)
            )));
            return;
        }
        Err(diagnostic) => {
            errors.push(diagnostic);
            return;
        }
    };
    for index in 0..count {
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
fn expand_rule(
    child: &Node,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    push_body(child, context, errors, out);
}

/// `if condition { body }`: keep the body when the condition is true.
fn expand_if(
    child: &Node,
    context: &Context<'_>,
    errors: &mut Vec<Diagnostic>,
    out: &mut Vec<Value>,
) {
    let Some(condition_text) = head_of(child).trim().strip_prefix("if") else {
        errors.push(loop_diagnostic("an if block is written `if condition`"));
        return;
    };
    match expr::parse(condition_text.trim()).and_then(|e| e.evaluate(context)) {
        Ok(Value::Boolean(true)) => push_body(child, context, errors, out),
        Ok(Value::Boolean(false)) => {}
        Ok(other) => errors.push(Diagnostic {
            code: "SG-Type-010".to_string(),
            path: String::new(),
            slot: None,
            value: None,
            message: format!(
                "a condition is not a boolean (got {})",
                expr::describe_value(&other)
            ),
        }),
        Err(diagnostic) => errors.push(diagnostic),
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
    let (count, name) = rest.split_once(" as ")?;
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
            return Err(Diagnostic {
                code: "SG-Lex-004".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: "a brace span is opened and not closed".to_string(),
            });
        };
        let inner: String = chars[index + 1..end].iter().collect();
        let trimmed = inner.trim();
        if trimmed.is_empty() || trimmed.starts_with("type:") || is_annotation_entry(trimmed) {
            literal.extend(&chars[index..=end]);
        } else {
            let value = expr::parse(trimmed)?.evaluate(context)?;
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

/// A CHAM annotation entry (`{1|pron|…}`): a numeric target then bars.
fn is_annotation_entry(text: &str) -> bool {
    let target: String = text
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    !target.is_empty() && text[target.len()..].starts_with('|')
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
        Value::Number(_) | Value::Quantity(_) | Value::Boolean(_) => Some(render_value(value)),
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
        match expr::parse(text).and_then(|expression| expression.evaluate(context)) {
            Ok(Value::Boolean(true)) => {}
            Ok(Value::Boolean(false)) => errors.push(Diagnostic {
                code: "SG-Eval-002".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: format!("the assertion is false: {text}"),
            }),
            Ok(other) => errors.push(Diagnostic {
                code: "SG-Eval-002".to_string(),
                path: String::new(),
                slot: None,
                value: None,
                message: format!("the assertion is not a boolean: {text} evaluates to {other:?}"),
            }),
            Err(diagnostic) => errors.push(diagnostic),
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
}

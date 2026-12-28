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
/// descendants.
fn evaluate_node(node: &mut Node, context: &Context<'_>, errors: &mut Vec<Diagnostic>) {
    // Code, pseudocode, verbatim and raw content is literal: never evaluated.
    let literal_content = matches!(
        node.type_value.as_str(),
        "code" | "verbatim" | "raw" | "pseudocode"
    );
    let keys: Vec<String> = node.slots.keys().cloned().collect();
    for key in keys {
        if let Some(value) = node.slots.get_mut(&key) {
            evaluate_value(value, context, errors);
        }
    }
    for value in &mut node.content {
        if literal_content && matches!(value, Value::Text(_)) {
            continue;
        }
        evaluate_value(value, context, errors);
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

/// Evaluate the interpolations of a text: a brace span whose first declaration
/// is not `type:` is an expression; an inline construct and a CHAM annotation
/// entry are left as written.
fn interpolate(text: &str, context: &Context<'_>) -> Result<String, Diagnostic> {
    if !text.contains('{') {
        return Ok(text.to_string());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        let character = chars[index];
        if character == '\\' && index + 1 < chars.len() {
            out.push(character);
            out.push(chars[index + 1]);
            index += 2;
            continue;
        }
        if character != '{' {
            out.push(character);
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
            out.extend(&chars[index..=end]);
        } else {
            let value = expr::parse(trimmed)?.evaluate(context)?;
            out.push_str(&render_value(&value));
        }
        index = end + 1;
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
        Value::Boolean(boolean) => boolean.to_string(),
        Value::Nil => String::new(),
        Value::List(items) => items
            .iter()
            .map(render_value)
            .collect::<Vec<_>>()
            .join(", "),
        other => format!("{other:?}"),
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
}

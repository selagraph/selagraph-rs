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

/// Evaluate a document's assertions over its own graph.
///
/// `let` bindings are evaluated in document order into the context; every
/// `assert` is evaluated there and must be the boolean `true` (Core II,
/// *Assertions*).
pub fn evaluate(document: &Document) -> Result<Document, Vec<Diagnostic>> {
    let context = match context_for(document) {
        Ok(context) => context,
        Err(diagnostic) => return Err(vec![diagnostic]),
    };
    let mut assert_nodes = Vec::new();
    collect_typed(&document.root, "assert", &mut assert_nodes);
    let mut errors = Vec::new();
    for assertion in assert_nodes {
        let Some(Value::Text(text)) = assertion.content.first() else {
            continue;
        };
        match expr::parse(text).and_then(|expression| expression.evaluate(&context)) {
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
    if errors.is_empty() {
        Ok(document.clone())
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
}

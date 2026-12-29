//! Expression and document explanation: `selagraph explain <file>`.
//!
//! The verb evaluates an expression — or the whole document — through the
//! engine's traced evaluation ([`selagraph::eval::evaluate_expression_traced`],
//! [`selagraph::eval::evaluate_traced`]) and prints the steps it recorded:
//! each expression, each `let` binding, each rule and template application,
//! with the value after it (or the diagnostic it failed with). A trace is a
//! pure function of the document and the expression: the same input yields
//! the same output.
//!
//! The forms:
//!
//! * `selagraph explain <file> --expr "<expression>"` — evaluate the
//!   expression against the document and print its trace and its value;
//! * `selagraph explain <file> --slot <path>` — evaluate the document, print
//!   the steps of the node or slot at `<path>` (a diagnostic path such as
//!   `document.#scope.title`; a relative path is rooted at `document`) and
//!   its final value;
//! * `selagraph explain <file>` — evaluate the document and print every step
//!   and the evaluated graph.
//!
//! A failing expression prints the steps up to the failing one, the
//! diagnostic on standard error and exits 1.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use selagraph::core::{child_path, Document, Node, Value};
use selagraph::eval::{TraceKind, TraceStep};

/// Explain an expression, a slot or a document evaluation.
pub fn run(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph explain <file> [--expr <expression> | --slot <path>]";
    let mut file: Option<String> = None;
    let mut expression: Option<String> = None;
    let mut slot: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--expr" {
            let Some(value) = args.get(index + 1) else {
                return crate::usage(USAGE);
            };
            expression = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--expr=") {
            expression = Some(value.to_string());
            index += 1;
        } else if argument == "--slot" {
            let Some(value) = args.get(index + 1) else {
                return crate::usage(USAGE);
            };
            slot = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--slot=") {
            slot = Some(value.to_string());
            index += 1;
        } else if argument.starts_with("--") {
            return crate::usage(USAGE);
        } else if file.is_none() {
            file = Some(argument.to_string());
            index += 1;
        } else {
            return crate::usage(USAGE);
        }
    }
    let Some(file) = file else {
        return crate::usage(USAGE);
    };
    if expression.is_some() && slot.is_some() {
        return crate::usage(USAGE);
    }
    let path = Path::new(&file);
    let (_, document) = match crate::load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            crate::print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    if let Some(expression) = expression {
        return explain_expression(&document, &expression);
    }
    if let Some(slot) = slot {
        return explain_slot(&document, &slot);
    }
    explain_document(&document)
}

fn explain_expression(document: &Document, expression: &str) -> ExitCode {
    let _ = writeln!(std::io::stdout(), "expression: {expression}");
    let (result, steps) = selagraph::eval::evaluate_expression_traced(document, expression);
    print_steps(&steps, &|_| true);
    match result {
        Ok(value) => {
            let _ = writeln!(
                std::io::stdout(),
                "result: {}",
                crate::output::render_result(&value)
            );
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            report_errors(&diagnostics);
            ExitCode::from(1)
        }
    }
}

fn explain_slot(document: &Document, slot: &str) -> ExitCode {
    let target = normalize_path(slot);
    let _ = writeln!(std::io::stdout(), "slot: {target}");
    let (result, steps) = selagraph::eval::evaluate_traced(document);
    let evaluated = match result {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_steps(&steps, &|_| true);
            report_errors(&diagnostics);
            return ExitCode::from(1);
        }
    };
    let Some(value) = find_value(&evaluated.root, &target) else {
        print_steps(&steps, &|step| relevant(step, &target));
        eprintln!("error: SG-Unresolved-002: no node or slot at path `{target}`");
        return ExitCode::from(1);
    };
    print_steps(&steps, &|step| relevant(step, &target));
    let _ = writeln!(
        std::io::stdout(),
        "result: {}",
        crate::output::render_result(&value)
    );
    ExitCode::from(0)
}

fn explain_document(document: &Document) -> ExitCode {
    let (result, steps) = selagraph::eval::evaluate_traced(document);
    print_steps(&steps, &|_| true);
    match result {
        Ok(evaluated) => {
            let _ = writeln!(
                std::io::stdout(),
                "result: {}",
                selagraph::projections::to_json(&evaluated)
            );
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            report_errors(&diagnostics);
            ExitCode::from(1)
        }
    }
}

fn report_errors(diagnostics: &[selagraph::core::Diagnostic]) {
    for diagnostic in diagnostics {
        eprintln!("error: {}: {}", diagnostic.code, diagnostic.message);
    }
}

fn print_steps(steps: &[TraceStep], keep: &dyn Fn(&TraceStep) -> bool) {
    let selected: Vec<&TraceStep> = steps.iter().filter(|step| keep(step)).collect();
    if selected.is_empty() {
        let _ = writeln!(std::io::stdout(), "steps: none");
        return;
    }
    let _ = writeln!(std::io::stdout(), "steps:");
    for (index, step) in selected.iter().enumerate() {
        let indent = "  ".repeat(step.depth);
        let kind = step.kind.name();
        let subject = if step.label.starts_with(&format!("{kind} ")) {
            step.label.clone()
        } else {
            format!("{kind} {}", step.label)
        };
        let mut line = format!("{:>3}. {indent}{subject}", index + 1);
        match (&step.value, &step.diagnostic) {
            (Some(value), _) => line.push_str(&format!(" => {value}")),
            (None, Some(diagnostic)) => {
                line.push_str(&format!(" ! {}: {}", diagnostic.code, diagnostic.message));
            }
            (None, None) => {}
        }
        if step.path != "document" {
            line.push_str(&format!("  (at {})", step.path));
        }
        let _ = writeln!(std::io::stdout(), "{line}");
    }
}

/// The path of a slot or node, rooted at `document`.
fn normalize_path(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() {
        "document".to_string()
    } else if path == "document" || path.starts_with("document.") {
        path.to_string()
    } else {
        format!("document.{path}")
    }
}

/// Whether a step is part of the evaluation of the node or slot at `target`:
/// its path is the target or inside it, or it is a rule or template applied in
/// scope of the target.
fn relevant(step: &TraceStep, target: &str) -> bool {
    if step.path == target || step.path.starts_with(&format!("{target}.")) {
        return true;
    }
    matches!(step.kind, TraceKind::Rule | TraceKind::Template)
        && (target == step.path || target.starts_with(&format!("{}.", step.path)))
}

/// The value at a diagnostic path in the graph: the node whose path is
/// `target`, or the slot value named by a slot path.
fn find_value(root: &Node, target: &str) -> Option<Value> {
    find_in_node(root, "document", target)
}

fn find_in_node(node: &Node, path: &str, target: &str) -> Option<Value> {
    if path == target {
        return Some(Value::Node(Box::new(node.clone())));
    }
    for (slot, value) in &node.slots {
        let slot_path = format!("{path}.{slot}");
        if slot_path == target {
            return Some(value.clone());
        }
        if let Some(found) = find_in_value(value, &slot_path, target) {
            return Some(found);
        }
    }
    for value in &node.content {
        let found = match value {
            Value::Node(child) => find_in_node(child, &child_path(path, child), target),
            other => find_in_value(other, path, target),
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn find_in_value(value: &Value, base: &str, target: &str) -> Option<Value> {
    match value {
        Value::Node(node) => find_in_node(node, &child_path(base, node), target),
        Value::List(items) => items
            .iter()
            .find_map(|item| find_in_value(item, base, target)),
        Value::Map(map) => map
            .values()
            .find_map(|item| find_in_value(item, base, target)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_path_is_rooted_at_the_document() {
        assert_eq!(normalize_path("#scope.title"), "document.#scope.title");
        assert_eq!(normalize_path("document.#scope"), "document.#scope");
        assert_eq!(normalize_path(""), "document");
    }

    #[test]
    fn a_slot_value_is_found_by_its_path() {
        let document = selagraph::parser::parse(
            "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nBody.\n",
        )
        .expect("the document parses");
        assert_eq!(
            find_value(&document.root, "document.#scope.title"),
            Some(Value::Text("Scope".to_string()))
        );
        assert!(
            matches!(
                find_value(&document.root, "document.#scope"),
                Some(Value::Node(node)) if node.type_value == "iso-standard.section.scope"
            ),
            "the node is found by its path"
        );
        assert!(find_value(&document.root, "document.#missing").is_none());
    }
}

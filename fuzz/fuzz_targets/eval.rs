#![no_main]

//! Fuzz target `eval`: the document evaluator over bounded budgets, and the
//! projections of what it evaluates.
//!
//! A document that declares its own `limits` node is not evaluated: its
//! budgets would override the base limits and the target must stay bounded.

use libfuzzer_sys::fuzz_target;

use selagraph::core::{Document, Node, Value};
use selagraph::eval::expr::Limits;
use selagraph::parser::{parse_recovering, ParseOptions};
use selagraph::projections::{loss_report, project, TARGETS};

fn declares_limits(document: &Document) -> bool {
    fn in_value(value: &Value) -> bool {
        match value {
            Value::Node(node) => in_node(node),
            Value::List(items) => items.iter().any(in_value),
            Value::Map(map) => map.values().any(in_value),
            _ => false,
        }
    }
    fn in_node(node: &Node) -> bool {
        node.type_value == "limits"
            || node.slots.values().any(in_value)
            || node.content.iter().any(in_value)
    }
    in_node(&document.root)
}

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    let options = ParseOptions::default();
    let Ok(output) = parse_recovering(&source, &options) else {
        return;
    };
    let document = &output.document;
    let _ = selagraph::canonical::canonical(document);
    if declares_limits(document) {
        return;
    }
    let limits = Limits {
        steps: 10_000,
        iterations: 1_000,
        depth: 32,
        output: 10_000,
    };
    let evaluated = selagraph::eval::evaluate_with_limits(document, &limits);
    if let Ok(evaluated) = &evaluated {
        for target in TARGETS {
            let _ = project(evaluated, target);
            let _ = loss_report(evaluated, target);
        }
    }
    for target in TARGETS {
        let _ = project(document, target);
    }
});

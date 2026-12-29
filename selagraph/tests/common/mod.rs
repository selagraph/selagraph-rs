//! Helpers shared by the property and fuzz smoke test crates.
//!
//! `tests/common/mod.rs` is a module, not a test target: Cargo only discovers
//! `tests/*.rs` and `tests/*/main.rs`.

#![allow(dead_code)]

use selagraph::core::{Document, Node, Value};
use selagraph::eval::expr::Limits;

/// Whether the graph declares a `limits` node.
///
/// The evaluator lets a document's own limits override the base budgets
/// (`evaluate_with_limits`, Core II, *Purity, determinism and budgets*), so a
/// fuzz or property input that sets its own budgets would run with them. The
/// bounded tests skip evaluation and projection for such a document: the
/// property is bounded work, not a way to run an arbitrary loop count.
pub fn declares_limits(document: &Document) -> bool {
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

/// The small evaluation budgets the bounded tests use.
pub fn small_limits() -> Limits {
    Limits {
        steps: 2_000,
        iterations: 100,
        depth: 16,
        output: 1_000,
    }
}

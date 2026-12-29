#![no_main]

//! Fuzz target `expr`: the expression parser, the quantity literal lexer and
//! the expression evaluator.
//!
//! An expression that parses is evaluated over an empty document with small
//! explicit budgets, so a long loop cannot hang the target; a quantity result
//! is rendered as well.

use libfuzzer_sys::fuzz_target;

use selagraph::core::{Document, Node, Value};
use selagraph::eval::expr::{self, Limits};
use selagraph::Vocabulary;

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    let Ok(expression) = expr::parse(&source) else {
        return;
    };
    let document = Document {
        root: Node::new("document"),
        vocabulary: Vocabulary::default(),
    };
    let mut context = expr::Context::new(&document);
    context.limits = Limits {
        steps: 10_000,
        iterations: 1_000,
        depth: 32,
        output: 10_000,
    };
    if let Ok(Value::Quantity(quantity)) = expression.evaluate(&context) {
        let _ = quantity.render();
    }
});

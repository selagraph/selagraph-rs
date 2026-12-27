//! The Selagraph evaluator.
//!
//! Evaluation is a pure function of the document, its loaded models, its
//! declared inputs and its options (Core II, *Models and evaluation*):
//! expressions walk the graph, contexts name where a program stands,
//! introspection asks the graph what it holds, rules derive content spliced as
//! authored, and `assert` checks a property of the document.
//!
//! The evaluator is tracked in selagraph/selagraph#18. Until it lands,
//! `evaluate` reports `SG-Eval` for every document.

use selagraph_core::{Diagnostic, Document};

/// Evaluate a document into its evaluated graph.
pub fn evaluate(document: &Document) -> Result<Document, Vec<Diagnostic>> {
    let _ = document;
    Err(vec![Diagnostic {
        code: "SG-Eval".to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message: "the evaluator is not implemented yet (selagraph/selagraph#18)".to_string(),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use selagraph_core::Node;

    #[test]
    fn an_unbuilt_evaluator_is_one_stable_diagnostic() {
        let doc = Document {
            root: Node::new("iso-standard.document"),
        };
        let err = evaluate(&doc).unwrap_err();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].code, "SG-Eval");
    }
}

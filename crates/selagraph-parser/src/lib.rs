//! The Selagraph parser.
//!
//! The grammar of the native syntax is written in PARG (stated in EBNF by
//! Selagraph R7, *Grammar reference*) and compiled by parsanol into the sealed
//! artifact the parser loads. This crate reads a document through that
//! artifact into the model graph of `selagraph-core`, recovering at the
//! construct boundaries R7 names.
//!
//! The edition-5 grammar is tracked in selagraph/selagraph#16. The edition-4
//! baseline it starts from is under `grammar/edition-4/`. Until the edition-5
//! artifact exists, `parse` reports `SG-Parser` for every input.

use selagraph_core::{Diagnostic, Document};

/// Parse a Selagraph document into its model graph.
///
/// Every construct the reader could not read is a diagnostic with a stable
/// code; the text of the construct is preserved in the graph (R7, *Error
/// recovery*).
pub fn parse(source: &str) -> Result<Document, Vec<Diagnostic>> {
    let _ = source;
    Err(vec![Diagnostic {
        code: "SG-Parser".to_string(),
        path: String::new(),
        slot: None,
        value: None,
        message: "the edition-5 grammar is not compiled yet (selagraph/selagraph#16)".to_string(),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_uncompiled_grammar_is_one_stable_diagnostic() {
        let err = parse("~~ Scope\ntype: iso-standard.section.scope\n").unwrap_err();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].code, "SG-Parser");
    }
}

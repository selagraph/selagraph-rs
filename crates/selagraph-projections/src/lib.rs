//! Selagraph projections and flattening.
//!
//! Every output is a projection of the model graph: a projection carries the
//! graph to an output representation — HTML, PDF, SVG, JSON-LD — and a
//! flattening carries it to a flat, configurable format — JSON, YAML, XML,
//! CSV, a text report — according to a declared mapping (Core 0; Extension 3,
//! *Projections and output*).
//!
//! The projector is tracked in selagraph/selagraph#20. Until it lands,
//! `project` reports `SG-Proj` for every target.

use selagraph_core::{Diagnostic, Document};

/// Project a document to a target, as the bytes of the output.
pub fn project(document: &Document, target: &str) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let _ = document;
    Err(vec![Diagnostic {
        code: "SG-Proj".to_string(),
        path: String::new(),
        slot: None,
        value: Some(target.to_string()),
        message: "the projector is not implemented yet (selagraph/selagraph#20)".to_string(),
    }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use selagraph_core::Node;

    #[test]
    fn an_unbuilt_projector_names_its_target() {
        let doc = Document {
            root: Node::new("iso-standard.document"),
        };
        let err = project(&doc, "html").unwrap_err();
        assert_eq!(err[0].code, "SG-Proj");
        assert_eq!(err[0].value.as_deref(), Some("html"));
    }
}

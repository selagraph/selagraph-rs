#![no_main]

//! Fuzz target `projections` (selagraph/selagraph-rs#152): every projection
//! target, the accessibility reports, the localization interchange and the
//! provenance manifest over arbitrary documents, with bounded budgets.
//!
//! A document that declares its own `limits` node is not evaluated: its
//! budgets would override the base limits and the target must stay bounded.
//! The unevaluated document is still projected to every target and sent
//! through the localization and provenance entry points.

use libfuzzer_sys::fuzz_target;

use selagraph::core::{Document, Node, Value};
use selagraph::eval::expr::Limits;
use selagraph::parser::{parse_recovering, ParseOptions};
use selagraph::projections::{loss_report, project, project_with_map, ProjectOptions, TARGETS};
use selagraph::provenance::{create_manifest, verify_manifest, ProvenanceOptions, VerifyOptions};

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

fn exercise(document: &Document, evaluated: bool) {
    for &target in TARGETS {
        let bytes = project(document, target).unwrap_or_default();
        let _ = loss_report(document, target);
        if target == "html" {
            if let Ok(report) = selagraph::a11y::check_document(document, "html") {
                let _ = report.to_json();
                let _ = report.passed();
                let _ = selagraph::a11y::acr(&[report], Some("fuzz"));
            }
        }
        if target == "svg" {
            let _ = selagraph::a11y::check_document(document, "svg");
        }
        if target == "pdf" {
            let _ = selagraph::a11y::check_document(document, "pdf");
        }
        if target == "epub" {
            let _ = selagraph::a11y::check_document(document, "epub");
        }
        if evaluated && matches!(target, "html" | "svg" | "pdf") {
            let _ = project_with_map(document, target);
        }
        if target == "html" {
            let options = ProjectOptions::default();
            let _ = project(document, target);
            let _ = options;
            let _ = selagraph::localization::export_xliff(document);
            let _ = selagraph::localization::translation_units(document);
            let _ = selagraph::localization::mf2_for_locale(document, "en");
            let _ = selagraph::localization::mf2_for_locale(document, "fr");
            let _ = selagraph::localization::mf2_for_locale(document, "ja");
            if let Ok(outcome) = selagraph::localization::import_xliff(
                document,
                &selagraph::localization::export_xliff(document),
            ) {
                let _ = selagraph::localization::export_xliff(&outcome.document);
            }
            let options = ProjectOptions::default();
            let _ = selagraph::projections::project_with_options(document, "html", &options);
            let manifest_options =
                ProvenanceOptions::default().with_timestamp("1970-01-01T00:00:00Z");
            if let Ok(manifest) = create_manifest(document, "html", &bytes, &manifest_options) {
                let canonical = selagraph::canonical::canonical(document);
                let report = verify_manifest(
                    &manifest,
                    &VerifyOptions {
                        projection: Some(bytes.clone()),
                        source_canonical: Some(canonical),
                        public_key: None,
                    },
                );
                let _ = report.to_json();
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    let options = ParseOptions::default();
    let Ok(output) = parse_recovering(&source, &options) else {
        return;
    };
    let document = &output.document;
    let _ = selagraph::canonical::canonical(document);
    let _ = selagraph::check::check(document);
    exercise(document, false);
    if declares_limits(document) {
        return;
    }
    let limits = Limits {
        steps: 5_000,
        iterations: 200,
        depth: 24,
        output: 5_000,
    };
    if let Ok(evaluated) = selagraph::eval::evaluate_with_limits(document, &limits) {
        exercise(&evaluated, true);
    }
    let _ = selagraph::localization::localization_guide();
    let _ = selagraph::localization::mf2_diagnostic_bundle("en");
});

//! The sample corpus parses and the reference document checks clean (Selagraph G4).
//!
//! The samples live in the conformance suite (`testsuite/samples/`, the
//! `testsuite/` submodule of selagraph/testsuite): the 21 syntax-v2 samples
//! and the reference document `rice.sel`, every runtime parses every sample
//! green.

use std::fs;
use std::path::PathBuf;

fn samples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite/samples")
}

#[test]
fn every_syntax_v2_sample_parses() {
    let dir = samples_dir();
    let entries = fs::read_dir(&dir).unwrap_or_else(|error| {
        panic!(
            "{}: {error} — is the testsuite submodule checked out?",
            dir.display()
        )
    });
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .map(|extension| extension == "sel")
                .unwrap_or(false)
        })
        .map(|path| {
            let source = fs::read_to_string(&path).expect("the sample reads");
            selagraph::parser::parse_with_base(&source, Some(&dir))
                .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
            path.file_name().unwrap().to_string_lossy().to_string()
        })
        .collect();
    names.sort();
    assert_eq!(
        names.len(),
        22,
        "the sample corpus (21 syntax-v2 samples and the reference document rice.sel) has 22 documents: {names:?}"
    );
}

#[test]
fn the_reference_document_checks_clean_and_evaluates() {
    let dir = samples_dir();
    let path = dir.join("rice.sel");
    let source = fs::read_to_string(&path).expect("the reference document reads");
    let document = selagraph::parser::parse_with_base(&source, Some(&dir))
        .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
    let diagnostics = selagraph::check::check(&document);
    assert!(
        diagnostics.is_empty(),
        "{}: the reference document checks clean: {diagnostics:?}",
        path.display()
    );
    let evaluated = selagraph::eval::evaluate(&document)
        .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
    for target in ["json", "jsonld", "html"] {
        selagraph::projections::project(&evaluated, target).unwrap_or_else(|diagnostics| {
            panic!("{} -> {target}: {diagnostics:?}", path.display())
        });
    }
}

#[test]
fn the_fill_in_and_nesting_samples_load_the_rice_model() {
    let dir = samples_dir();
    for name in ["fill-in.sel", "nesting.sel"] {
        let source = fs::read_to_string(dir.join(name)).expect("the sample reads");
        let document = selagraph::parser::parse_with_base(&source, Some(&dir))
            .unwrap_or_else(|diagnostics| panic!("{name}: {diagnostics:?}"));
        let rice = document.vocabulary.module("rice").unwrap_or_else(|| {
            panic!("{name}: `use rice from \"models/rice.selm\"` loads the rice model")
        });
        for class in ["limit", "sample", "grain", "requirement"] {
            assert!(
                rice.class(class).is_some(),
                "{name}: rice.{class} is a class"
            );
        }
        assert!(
            rice.class("sample").unwrap().slots["mass"].required,
            "{name}: rice.sample requires mass"
        );
    }
}

#[test]
fn the_templating_sample_evaluates_and_splices_its_term_nodes() {
    let path = samples_dir().join("templating.sel");
    let source = fs::read_to_string(&path).expect("the sample reads");
    let document = selagraph::parser::parse(&source)
        .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
    let evaluated = selagraph::eval::evaluate(&document)
        .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
    let terms = evaluated
        .root
        .content
        .iter()
        .find_map(|value| match value {
            selagraph::Value::Node(node) if node.type_value == "iso-standard.section.terms" => {
                Some(node)
            }
            _ => None,
        })
        .expect("the terms section is in the evaluated graph");
    let count = terms
        .content
        .iter()
        .filter(|value| {
            matches!(value, selagraph::Value::Node(node) if node.type_value == "iso-standard.term")
        })
        .count();
    assert_eq!(count, 2, "one term node per template call");
}

#[test]
fn the_template_sample_reports_its_unresolved_reference() {
    // `template.sel` calls `{ term-entry(#paddy) }` without declaring a node
    // with the identifier `paddy`: the call is a reference to no node
    // (SG-Ref-001).
    let path = samples_dir().join("template.sel");
    let source = fs::read_to_string(&path).expect("the sample reads");
    let document = selagraph::parser::parse(&source)
        .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
    let diagnostics = selagraph::eval::evaluate(&document).expect_err("the call names no node");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Ref-001"),
        "{}: {diagnostics:?}",
        path.display()
    );
}

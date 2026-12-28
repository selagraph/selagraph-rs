//! The syntax-v2 sample corpus parses (Selagraph G4).
//!
//! The samples live in the conformance suite (`testsuite/samples/`, the
//! `testsuite/` submodule of selagraph/testsuite): one document per feature,
//! every runtime parses every sample green.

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
            selagraph::parser::parse(&source)
                .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:?}", path.display()));
            path.file_name().unwrap().to_string_lossy().to_string()
        })
        .collect();
    names.sort();
    assert_eq!(
        names.len(),
        21,
        "the syntax-v2 sample corpus has 21 documents: {names:?}"
    );
}

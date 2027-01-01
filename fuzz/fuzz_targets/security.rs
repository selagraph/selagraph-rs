#![no_main]

//! Fuzz target `security` (selagraph/selagraph-rs#152): the Extension 7
//! security boundary, path confinement and provenance manifests over
//! arbitrary documents.
//!
//! The inputs never hold private key material or a hardware key, so
//! protection cannot encrypt and signing cannot sign: every entry point
//! either reports a diagnostic or returns its classification/view/verification
//! result — it never panics.

use libfuzzer_sys::fuzz_target;

use selagraph::confine::PathConfinement;
use selagraph::parser::{parse_recovering, ParseOptions};
use selagraph::provenance::{create_manifest, verify_manifest, ProvenanceOptions, VerifyOptions};
use selagraph::security::{self, SecurityOptions, View};

fuzz_target!(|data: &[u8]| {
    let source = String::from_utf8_lossy(data);
    let options = ParseOptions::default();
    let Ok(output) = parse_recovering(&source, &options) else {
        return;
    };
    let document = &output.document;
    let security_options = SecurityOptions::default();
    let _ = security::classify(document);
    let _ = security::validate(document, &security_options);
    let _ = security::default_view(document);
    let _ = security::verify_chain(document, &security_options);
    let _ = security::project_view(document, "json", View::Sanitized, &security_options);
    let _ = security::protect(document, &security_options);
    // Path confinement is lexical and must not panic on arbitrary declarations.
    let paths = selagraph::confine::declared_paths(&source);
    for path in &paths {
        let _ = selagraph::confine::resolve_for_check(std::path::Path::new(path));
        let _ = selagraph::confine::normalize_lexically(std::path::Path::new(path));
    }
    let confinement = PathConfinement::unrestricted();
    let _ = confinement.check_source_references(&source, None);
    let _ = confinement.check_path(std::path::Path::new("/nonexistent/selagraph-fuzz"), "file");
    // Provenance manifests over the parsed (unevaluated) graph.
    let bytes = selagraph::projections::project(document, "json").unwrap_or_default();
    let manifest_options = ProvenanceOptions::default().with_timestamp("1970-01-01T00:00:00Z");
    if let Ok(manifest) = create_manifest(document, "json", &bytes, &manifest_options) {
        let _ = verify_manifest(
            &manifest,
            &VerifyOptions {
                projection: Some(bytes),
                source_canonical: Some(selagraph::canonical::canonical(document)),
                public_key: None,
            },
        );
    }
});

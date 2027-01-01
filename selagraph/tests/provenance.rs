//! Content provenance manifests (selagraph/selagraph-rs#151): signed
//! manifests, verification, tampering detection, the AI-use disclosure and
//! the NISO TRACE / C2PA compatibility mapping.

use selagraph::core::Document;
use selagraph::provenance::{
    compatibility_mapping, create_manifest, verify_manifest, AiDisclosure, ProvenanceOptions,
    VerifyOptions, MANIFEST_KIND, MANIFEST_VERSION,
};
use selagraph::security::{generate_signing_key, verify_message, SigningKeyPair};
use selagraph::VERSION;

fn document() -> Document {
    let source = "document {\n  title: \"Rice — Specification\"\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain.\n\n~~~ Clause\ntype: iso-standard.section.clause\nid: clause-1\n\nMoisture shall not exceed 15 %.\n";
    let parsed = selagraph::parser::parse(source).expect("the document parses");
    selagraph::eval::evaluate(&parsed).expect("the document evaluates")
}

fn projection(document: &Document) -> Vec<u8> {
    selagraph::projections::project(document, "html").expect("the document projects")
}

fn manifest_for(document: &Document, key: Option<&SigningKeyPair>) -> serde_json::Value {
    let bytes = projection(document);
    let mut options = ProvenanceOptions::default()
        .with_timestamp("2027-01-01T12:00:00Z")
        .with_source_path("document.sel")
        .with_ai_disclosure(
            AiDisclosure::used(&["example-model"])
                .with_purpose("drafting")
                .with_human_reviewed(true),
        );
    if let Some(key) = key {
        options.signing_key = Some(key.private_key.clone());
    }
    create_manifest(document, "html", &bytes, &options).expect("the manifest is created")
}

#[test]
fn a_manifest_carries_the_source_identity_components_projection_and_generation() {
    let document = document();
    let bytes = projection(&document);
    let manifest = manifest_for(&document, None);
    assert_eq!(manifest["kind"], MANIFEST_KIND);
    assert_eq!(manifest["manifest_version"], MANIFEST_VERSION);
    assert_eq!(manifest["projection"]["target"], "html");
    assert_eq!(
        manifest["projection"]["media_type"],
        "text/html; charset=utf-8"
    );
    assert_eq!(manifest["projection"]["byte_length"], bytes.len());
    assert_eq!(manifest["projection"]["hash"]["algorithm"], "sha3-256");
    let projection_hash = manifest["projection"]["hash"]["value"].as_str().unwrap();
    assert_eq!(projection_hash, selagraph::security::sha3_hex(&bytes));
    let source_hash = manifest["source"]["hash"]["value"].as_str().unwrap();
    assert_eq!(
        source_hash,
        selagraph::security::sha3_hex(selagraph::canonical::canonical(&document).as_bytes())
    );
    assert_eq!(
        manifest["source"]["pid"],
        format!("urn:selagraph:document:sha3-256:{source_hash}")
    );
    assert_eq!(manifest["source"]["path"], "document.sel");
    assert_eq!(manifest["generated"]["timestamp"], "2027-01-01T12:00:00Z");
    assert_eq!(manifest["generated"]["engine"]["name"], "selagraph");
    assert_eq!(manifest["generated"]["engine"]["version"], VERSION);
    // Every identified node of the graph (aliases/line IDs) is a component.
    let components = manifest["components"].as_array().expect("components");
    let ids: Vec<&str> = components
        .iter()
        .map(|component| component["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"document"), "{ids:?}");
    assert!(ids.contains(&"scope"), "{ids:?}");
    assert!(ids.contains(&"clause-1"), "{ids:?}");
    for component in components {
        assert_eq!(component["hash"]["algorithm"], "sha3-256");
        assert!(component["path"]
            .as_str()
            .is_some_and(|path| !path.is_empty()));
        assert!(component["type"]
            .as_str()
            .is_some_and(|value| !value.is_empty()));
    }
    // The AI-use disclosure is recorded as declared.
    assert_eq!(manifest["ai_disclosure"]["used"], true);
    assert_eq!(manifest["ai_disclosure"]["models"][0], "example-model");
    assert_eq!(manifest["ai_disclosure"]["purpose"], "drafting");
    assert_eq!(manifest["ai_disclosure"]["human_reviewed"], true);
    // The standards compatibility mapping is embedded.
    assert_eq!(manifest["compatibility"], compatibility_mapping());
    assert!(
        manifest["signature"].is_null(),
        "an unsigned manifest has no signature"
    );
}

#[test]
fn a_signed_manifest_verifies_against_its_public_key() {
    let document = document();
    let key = generate_signing_key().expect("a key pair is generated");
    let bytes = projection(&document);
    let manifest = manifest_for(&document, Some(&key));
    let signature = &manifest["signature"];
    assert_eq!(signature["algorithm"], "ml-dsa");
    assert_eq!(
        signature["key_id"],
        selagraph::security::sha3_hex(key.public_key.as_bytes()).as_str()
    );
    assert!(signature["value"]
        .as_str()
        .is_some_and(|value| !value.is_empty()));

    let report = verify_manifest(
        &manifest,
        &VerifyOptions {
            projection: Some(bytes.clone()),
            source_canonical: Some(selagraph::canonical::canonical(&document)),
            public_key: Some(key.public_key.clone()),
        },
    );
    assert!(report.valid, "{:?}", report.checks);
    assert_eq!(report.signature_verified, Some(true));
    let json = report.to_json();
    assert_eq!(json["valid"], true);
    assert_eq!(json["signature_verified"], true);
    let names: Vec<&str> = report
        .checks
        .iter()
        .map(|check| check.name.as_str())
        .collect();
    for expected in [
        "manifest_shape",
        "projection_hash",
        "source_hash",
        "signature_present",
        "signature",
    ] {
        assert!(names.contains(&expected), "{names:?}");
    }

    // Without a public key the hashes are verified and the signature is not.
    let hashes_only = verify_manifest(
        &manifest,
        &VerifyOptions {
            projection: Some(bytes),
            source_canonical: Some(selagraph::canonical::canonical(&document)),
            public_key: None,
        },
    );
    assert!(hashes_only.valid, "{:?}", hashes_only.checks);
    assert_eq!(hashes_only.signature_verified, None);
}

#[test]
fn a_tampered_projection_source_or_manifest_fails_verification() {
    let document = document();
    let key = generate_signing_key().expect("a key pair is generated");
    let bytes = projection(&document);
    let manifest = manifest_for(&document, Some(&key));
    let canonical = selagraph::canonical::canonical(&document);

    // Tampered projection bytes.
    let mut tampered_projection = bytes.clone();
    tampered_projection.extend_from_slice(b"<!-- injected -->");
    let report = verify_manifest(
        &manifest,
        &VerifyOptions {
            projection: Some(tampered_projection.clone()),
            source_canonical: Some(canonical.clone()),
            public_key: Some(key.public_key.clone()),
        },
    );
    assert!(!report.valid);
    assert!(report
        .checks
        .iter()
        .any(|check| check.name == "projection_hash" && !check.ok));

    // Tampered source document.
    let mut tampered_source = document.clone();
    tampered_source.root.slots.insert(
        "title".to_string(),
        selagraph::core::Value::Text("Tampered".to_string()),
    );
    let report = verify_manifest(
        &manifest,
        &VerifyOptions {
            projection: Some(bytes.clone()),
            source_canonical: Some(selagraph::canonical::canonical(&tampered_source)),
            public_key: Some(key.public_key.clone()),
        },
    );
    assert!(!report.valid);
    assert!(report
        .checks
        .iter()
        .any(|check| check.name == "source_hash" && !check.ok));

    // A tampered manifest field invalidates the signature.
    let mut tampered_manifest = manifest.clone();
    tampered_manifest["projection"]["byte_length"] = serde_json::json!(1);
    let report = verify_manifest(
        &tampered_manifest,
        &VerifyOptions {
            projection: Some(bytes),
            source_canonical: None,
            public_key: Some(key.public_key.clone()),
        },
    );
    assert!(!report.valid);
    assert_eq!(report.signature_verified, Some(false));

    // A tampered AI disclosure invalidates the signature too.
    let mut tampered_disclosure = manifest.clone();
    tampered_disclosure["ai_disclosure"]["used"] = serde_json::json!(false);
    let report = verify_manifest(
        &tampered_disclosure,
        &VerifyOptions {
            projection: None,
            source_canonical: None,
            public_key: Some(key.public_key.clone()),
        },
    );
    assert!(!report.valid);
    assert_eq!(report.signature_verified, Some(false));

    // A manifest whose projection hash was rewritten to match a tampered
    // projection fails the signature: the hash is inside the signed bytes.
    let mut rewritten = manifest.clone();
    rewritten["projection"]["hash"]["value"] =
        serde_json::json!(selagraph::security::sha3_hex(&tampered_projection));
    let report = verify_manifest(
        &rewritten,
        &VerifyOptions {
            projection: Some(tampered_projection),
            source_canonical: None,
            public_key: Some(key.public_key.clone()),
        },
    );
    assert!(report
        .checks
        .iter()
        .any(|check| check.name == "projection_hash" && check.ok));
    assert_eq!(report.signature_verified, Some(false));
    assert!(!report.valid);
}

#[test]
fn a_manifest_signed_by_another_key_or_corrupted_does_not_verify() {
    let document = document();
    let signed = generate_signing_key().expect("a key pair is generated");
    let other = generate_signing_key().expect("another key pair is generated");
    let manifest = manifest_for(&document, Some(&signed));
    let report = verify_manifest(
        &manifest,
        &VerifyOptions {
            projection: None,
            source_canonical: None,
            public_key: Some(other.public_key.clone()),
        },
    );
    assert!(!report.valid);
    assert_eq!(report.signature_verified, Some(false));

    // A corrupted signature value fails, and the raw signing boundary agrees.
    let mut corrupted = manifest.clone();
    let original = corrupted["signature"]["value"]
        .as_str()
        .unwrap()
        .to_string();
    let mut bytes = hex::decode(&original).expect("the signature is hex");
    bytes[0] ^= 0x01;
    corrupted["signature"]["value"] = serde_json::json!(hex::encode(bytes));
    let report = verify_manifest(
        &corrupted,
        &VerifyOptions {
            projection: None,
            source_canonical: None,
            public_key: Some(signed.public_key.clone()),
        },
    );
    assert_eq!(report.signature_verified, Some(false));
    assert!(!verify_message(
        "ml-dsa",
        &signed.public_key,
        b"not the signed message",
        &original
    )
    .unwrap_or(true));
}

#[test]
fn an_unsigned_manifest_does_not_verify_against_a_public_key() {
    let document = document();
    let key = generate_signing_key().expect("a key pair is generated");
    let manifest = manifest_for(&document, None);
    let report = verify_manifest(
        &manifest,
        &VerifyOptions {
            projection: None,
            source_canonical: None,
            public_key: Some(key.public_key),
        },
    );
    assert!(!report.valid);
    assert_eq!(report.signature_verified, Some(false));
    assert!(report
        .checks
        .iter()
        .any(|check| check.name == "signature" && !check.ok));
}

#[test]
fn the_compatibility_mapping_names_niso_trace_mpp_and_c2pa_members() {
    let mapping = compatibility_mapping();
    assert_eq!(
        mapping["niso_trace_mpp"]["fields"]["source_identity"],
        "source.pid"
    );
    assert_eq!(
        mapping["niso_trace_mpp"]["fields"]["source_hash"],
        "source.hash"
    );
    assert_eq!(
        mapping["niso_trace_mpp"]["fields"]["component_ids"],
        "components[].id"
    );
    assert_eq!(
        mapping["niso_trace_mpp"]["fields"]["generation_timestamp"],
        "generated.timestamp"
    );
    assert_eq!(
        mapping["niso_trace_mpp"]["fields"]["signature"],
        "signature"
    );
    assert_eq!(
        mapping["niso_trace_mpp"]["fields"]["ai_use_disclosure"],
        "ai_disclosure"
    );
    assert_eq!(
        mapping["c2pa"]["assertions"]["c2pa.hash.data"],
        "projection.hash"
    );
    assert_eq!(
        mapping["c2pa"]["assertions"]["c2pa.training-mining.ai_disclosure"],
        "ai_disclosure"
    );
    assert_eq!(mapping["c2pa"]["signature"], "signature");
}

#[test]
fn an_unsigned_manifest_can_still_be_verified_for_integrity() {
    let document = document();
    let bytes = projection(&document);
    let manifest = manifest_for(&document, None);
    let report = verify_manifest(
        &manifest,
        &VerifyOptions {
            projection: Some(bytes),
            source_canonical: Some(selagraph::canonical::canonical(&document)),
            public_key: None,
        },
    );
    assert!(report.valid, "{:?}", report.checks);
    assert_eq!(report.signature_verified, None);
}

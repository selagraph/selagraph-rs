//! Extension 7 (Security, provenance and trust): classification, protection,
//! materialization views, chain anchors, muting and protected merge.

use selagraph::core::{Document, Value};
use selagraph::parser::parse;
use selagraph::security::{
    classify, materialize_view, merge_protected, project_view, protect, sha3_hex, verify_chain,
    Classification, SecurityOptions, View,
};

fn parse_document(source: &str) -> Document {
    parse(source).expect("the document parses")
}

fn json_text(document: &Document) -> String {
    String::from_utf8(
        selagraph::projections::project(document, "json").expect("the document projects"),
    )
    .expect("the projection is UTF-8")
}

const PROTECTED_DOCUMENT: &str = r#"security {
  classification: internal
  levels: [public, internal, confidential, secret]
}

security.cert {
  name: alice
  sha3-256: "…"
}

security.cert {
  name: bob
  sha3-256: "…"
}

~~ Restricted clause
type: demo.section

{
type: clause
id: clause-1
classification: confidential
security.protected {
  recipients: [alice, bob]
  algorithm: aes-256-gcm
}

The moisture content shall not exceed 15 %.
}
"#;

const DETERMINISTIC_DOCUMENT: &str = r#"security.cert {
  name: alice
  sha3-256: "…"
}

{
type: clause
id: clause-1
security.protected {
  recipients: [alice]
  algorithm: aes-256-siv
  deterministic: true
}

Identical plaintext, identical ciphertext.
}
"#;

#[test]
fn classification_is_inherited_and_a_lowered_child_is_reported() {
    let document = parse_document(
        r#"security {
  classification: internal
  levels: [public, internal, confidential, secret]
}

~~ Scope
type: demo.section

{
type: clause
id: clause-1
classification: confidential

{
type: note
classification: public

The note is still confidential.
}
}
"#,
    );
    let report = classify(&document);
    assert_eq!(
        report.levels.get("document"),
        Some(&Classification::Internal)
    );
    assert_eq!(
        report.levels.get("document.demo.section.#clause-1"),
        Some(&Classification::Confidential)
    );
    assert_eq!(
        report.levels.get("document.demo.section.#clause-1.note"),
        Some(&Classification::Confidential),
        "the child takes its parent's effective classification: {:?}",
        report.levels
    );
    assert!(
        report
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Type-009"),
        "{:?}",
        report.diagnostics
    );
    let checked = selagraph::check::check(&document);
    assert!(checked
        .iter()
        .any(|diagnostic| diagnostic.code == "SG-Type-009"));
}

#[test]
fn protected_content_is_ciphertext_without_a_capability_and_plaintext_with_one() {
    let document = parse_document(PROTECTED_DOCUMENT);
    let options = SecurityOptions::for_holder("alice")
        .with_capability("reader", "alice")
        .with_key("alice", "correct horse battery staple");
    let protected = protect(&document, &options).expect("the document protects");
    assert!(
        protected
            .protected
            .iter()
            .any(|path| path.ends_with("#clause-1")),
        "{:?}",
        protected.protected
    );
    assert_eq!(
        protected
            .classifications
            .get("document.demo.section.#clause-1"),
        Some(&Classification::Confidential)
    );
    let protected_json = json_text(&protected.document);
    assert!(
        !protected_json.contains("moisture"),
        "the protected projection leaks plaintext: {protected_json}"
    );

    let protected_view = materialize_view(
        &protected.document,
        View::Protected,
        &SecurityOptions::default(),
    )
    .expect("the protected view materializes without a capability");
    let protected_view_json = json_text(&protected_view);
    assert!(!protected_view_json.contains("moisture"));
    assert!(
        protected_view_json.contains("aes-256-gcm"),
        "{protected_view_json}"
    );

    let without_capability = materialize_view(
        &protected.document,
        View::Full,
        &SecurityOptions::for_holder("bob").with_key("alice", "correct horse battery staple"),
    );
    let diagnostics = without_capability.expect_err("a reader without a capability cannot read");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Security-006"),
        "{diagnostics:?}"
    );

    let full = materialize_view(&protected.document, View::Full, &options)
        .expect("a reader with a capability reads plaintext");
    let full_json = json_text(&full);
    assert!(
        full_json.contains("The moisture content shall not exceed 15 %."),
        "{full_json}"
    );

    let sanitized = materialize_view(
        &protected.document,
        View::Sanitized,
        &SecurityOptions::default(),
    )
    .expect("the sanitized view materializes");
    let sanitized_json = json_text(&sanitized);
    assert!(!sanitized_json.contains("moisture"));
    assert!(!sanitized_json.contains("ciphertext"));

    let project_without_view = selagraph::projections::project(&document, "json")
        .expect_err("a plain projection of an unprotected protected document does not leak");
    assert!(
        project_without_view
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Security-011"
                || diagnostic.code == "SG-Security-010"),
        "{project_without_view:?}"
    );

    let viewed = project_view(&document, "json", View::Protected, &options)
        .expect("the protected view projects");
    let viewed = String::from_utf8(viewed).expect("UTF-8");
    assert!(!viewed.contains("moisture"));
}

#[test]
fn deterministic_encryption_is_identical_and_requires_a_synthetic_iv() {
    let document = parse_document(DETERMINISTIC_DOCUMENT);
    let options = SecurityOptions::for_holder("alice")
        .with_capability("reader", "alice")
        .with_key("alice", "a fixed passphrase");
    let first = protect(&document, &options).expect("the first protection succeeds");
    let second = protect(&document, &options).expect("the second protection succeeds");
    assert_eq!(
        json_text(&first.document),
        json_text(&second.document),
        "deterministic encryption must yield identical ciphertext"
    );

    let bad = parse_document(
        r#"security.cert {
  name: alice
  sha3-256: "…"
}

{
type: clause
id: clause-1
security.protected {
  recipients: [alice]
  algorithm: aes-256-gcm
  deterministic: true
}
Body.
}
"#,
    );
    let diagnostics = protect(&bad, &options).expect_err("a GCM protection is not synthetic-IV");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Security-002"),
        "{diagnostics:?}"
    );

    let inadmissible = parse_document(
        r#"security.cert {
  name: alice
  sha3-256: "…"
}

{
type: clause
security.protected {
  recipients: [alice]
  algorithm: des
}
Body.
}
"#,
    );
    let diagnostics = protect(&inadmissible, &options).expect_err("DES is not admitted");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Security-005"),
        "{diagnostics:?}"
    );
}

#[test]
fn undeclared_keys_and_stored_addresses_are_reported() {
    let undeclared = parse_document(
        r#"{
type: clause
id: clause-1
security.protected {
  recipients: [carol]
  algorithm: aes-256-gcm
}
Body.
}
"#,
    );
    let diagnostics = protect(&undeclared, &SecurityOptions::default())
        .expect_err("an undeclared key is reported");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Security-001"),
        "{diagnostics:?}"
    );

    let stored = parse_document(
        r#"{
type: clause
id: clause-1
security.stored {
  algorithm: sha3-256
  address: "0000000000000000000000000000000000000000000000000000000000000000"
}
Stored content.
}
"#,
    );
    let diagnostics = protect(&stored, &SecurityOptions::default())
        .expect_err("a wrong content address is reported");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Security-003"),
        "{diagnostics:?}"
    );
}

#[test]
fn muted_content_is_held_by_address_and_produces_no_output() {
    let document = parse_document(
        r#"{
type: draft-note
id: note-1
security.muted: true

The note is preserved and produces no output.
}
"#,
    );
    let options = SecurityOptions::default();
    let protected = protect(&document, &options).expect("the document protects");
    assert!(
        protected.muted.values().any(|address| address.len() == 64),
        "{:?}",
        protected.muted
    );
    assert!(!json_text(&protected.document).contains("preserved"));
    let sanitized =
        materialize_view(&protected.document, View::Sanitized, &options).expect("the view");
    assert!(!json_text(&sanitized).contains("preserved"));
}

struct AnchorKey {
    private_pem: String,
    public_pem: String,
}

fn gen_signing_key() -> AnchorKey {
    use enprot::etree::ParseOps;
    use enprot::pki::{self, SigAlgKind};
    let policy = enprot::crypto::CryptoPolicyDefault {};
    let mut ops = ParseOps::new(Box::new(policy)).expect("enprot initializes");
    let rng = ops.crypto.rng.as_mut().expect("enprot has an RNG");
    let (private_pem, public_pem) =
        pki::keygen(SigAlgKind::MlDsa, rng).expect("the ML-DSA keypair generates");
    AnchorKey {
        private_pem,
        public_pem,
    }
}

fn anchor_document(cert_hash: &str) -> String {
    format!(
        r#"security.cert {{
  name: alice
  sha3-256: "{cert_hash}"
}}

{{
type: clause
id: clause-1
classification: confidential

Anchored clause.
}}

security.chain-anchor {{
  id: anchor-1
  parents: []
  signer: alice
  timestamp: 2026-12-27T10:00:00Z
  payload-hash: "sha3-256:…"
  signature: "ml-dsa:…"
}}
"#
    )
}

#[test]
fn anchors_are_signed_and_verified_and_tampering_is_reported() {
    let key = gen_signing_key();
    let hash = sha3_hex(key.public_pem.as_bytes());
    let document = parse_document(&anchor_document(&hash));
    let options = SecurityOptions::default().with_key("alice", &key.private_pem);
    let protected = protect(&document, &options).expect("the document protects and signs");
    assert_eq!(protected.anchors.len(), 1);
    assert!(protected.anchors[0].ok, "{:?}", protected.anchors);
    let signature = protected
        .document
        .root
        .slots
        .get("security.chain-anchor")
        .and_then(|value| match value {
            Value::Node(node) => node.slots.get("signature").and_then(|slot| match slot {
                Value::Text(text) => Some(text.clone()),
                _ => None,
            }),
            _ => None,
        })
        .expect("the anchor carries a signature");
    assert!(signature.starts_with("ml-dsa:"), "{signature}");

    let verified = verify_chain(&protected.document, &options).expect("the chain verifies");
    assert!(verified.iter().all(|status| status.ok));

    let mut tampered = protected.document.clone();
    replace_text(&mut tampered.root, "Anchored clause.", "Tampered clause.");
    let diagnostics = verify_chain(&tampered, &options).expect_err("tampering fails verification");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Security-007"),
        "{diagnostics:?}"
    );
}

fn replace_text(node: &mut selagraph::core::Node, from: &str, to: &str) {
    for value in node.slots.values_mut() {
        replace_value(value, from, to);
    }
    for value in &mut node.content {
        replace_value(value, from, to);
    }
}

fn replace_value(value: &mut Value, from: &str, to: &str) {
    match value {
        Value::Text(text) => {
            if text == from {
                *text = to.to_string();
            }
        }
        Value::Node(node) => replace_text(node, from, to),
        Value::List(items) => {
            for item in items {
                replace_value(item, from, to);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                replace_value(item, from, to);
            }
        }
        _ => {}
    }
}

const MERGE_BASE: &str = r#"security.cert {
  name: alice
  sha3-256: "…"
}

{
type: clause
id: clause-7
security.protected {
  recipients: [alice]
  algorithm: aes-256-gcm
}
Base text.
}
"#;

#[test]
fn a_protected_merge_records_both_ciphertext_sides_and_never_resolves_silently() {
    let base = parse_document(MERGE_BASE);
    let ours = parse_document(&MERGE_BASE.replace("Base text.", "Our text."));
    let theirs = parse_document(&MERGE_BASE.replace("Base text.", "Their text."));
    let options = SecurityOptions::default()
        .with_capability("reader", "alice")
        .with_key("alice", "merge passphrase");
    let merged = merge_protected(&base, &ours, &theirs, None, &options)
        .expect("the protected merge completes");
    assert_eq!(merged.conflicts.len(), 1, "{:?}", merged.conflicts);
    let conflict = &merged.conflicts[0];
    assert!(conflict.resolution.is_none());
    let ours_debug = format!("{:?}", conflict.ours);
    let theirs_debug = format!("{:?}", conflict.theirs);
    assert!(!ours_debug.contains("Our text."), "{ours_debug}");
    assert!(!theirs_debug.contains("Their text."), "{theirs_debug}");
    assert!(
        matches!(&conflict.ours, Value::Map(map) if map.contains_key("ciphertext")),
        "{ours_debug}"
    );
    assert!(
        matches!(&conflict.theirs, Value::Map(map) if map.contains_key("ciphertext")),
        "{theirs_debug}"
    );
    assert_ne!(ours_debug, theirs_debug);

    let resolved = merge_protected(
        &base,
        &ours,
        &theirs,
        Some(selagraph::change::MergePolicy::Ours),
        &options,
    )
    .expect("a stated policy resolves the conflict");
    assert_eq!(
        resolved.conflicts[0].resolution,
        Some(selagraph::change::MergePolicy::Ours)
    );
}

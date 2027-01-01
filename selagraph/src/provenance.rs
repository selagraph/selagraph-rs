//! Content provenance manifests (selagraph/selagraph-rs#151).
//!
//! A provenance manifest is the signed record emitted with a built document
//! or projection. It answers, for one projection of one document graph: what
//! the source was, which components it held, when and by which engine version
//! the output was produced, and what its bytes hash to — with an optional
//! disclosure that AI was used in its production.
//!
//! ```text
//! {
//!   "schema": "https://www.selagraph.org/ns/provenance/manifest/v1",
//!   "kind": "selagraph.provenance.manifest",
//!   "manifest_version": "1.0",
//!   "source": { "pid": "urn:selagraph:document:sha3-256:…", "hash": {…}, … },
//!   "components": [ { "id": "clause-1", "path": "document.#clause-1",
//!                     "type": "…", "hash": {…} }, … ],
//!   "projection": { "target": "html", "media_type": "…", "byte_length": …,
//!                   "hash": {…} },
//!   "generated": { "timestamp": "2027-01-01T00:00:00Z",
//!                  "engine": { "name": "selagraph", "version": "…" } },
//!   "ai_disclosure": { "used": true, "models": [ … ], "purpose": "…" },
//!   "signature": { "algorithm": "ml-dsa", "key_id": "…", "value": "…" },
//!   "compatibility": { "niso_trace_mpp": { … }, "c2pa": { … } }
//! }
//! ```
//!
//! * **Source identity.** `source.hash` is the SHA3-256 digest of the
//!   canonical serialization of the document graph ([`crate::canonical::canonical`]);
//!   `source.pid` is the persistent identifier derived from it,
//!   `urn:selagraph:document:sha3-256:<hex>`. A node identifier declared in
//!   the graph (the root `id`, or an `identifier` / `docnumber` slot) is kept
//!   beside it as `source.declared_id`.
//! * **Components.** Every node of the graph that carries an `id`, plus the
//!   document root, is a component: its identifier, path, type value and the
//!   SHA3-256 digest of its canonical node serialization
//!   ([`crate::canonical::canonical_node`]).
//! * **Projection.** The target name, media type, byte length and SHA3-256
//!   digest of the projected bytes.
//! * **Generation.** The generation timestamp (RFC 3339 UTC) and the engine
//!   name and version ([`crate::VERSION`]).
//! * **Signature.** With a signing key the manifest is signed with the
//!   Extension 7 signature boundary ([`crate::security::sign_message`]:
//!   ML-DSA) over the canonical JSON of the manifest without its `signature`
//!   field, and `signature.key_id` is the SHA3-256 fingerprint of the public
//!   key. The `signature` member is omitted when the manifest is unsigned;
//!   verification reports the manifest as unsigned.
//! * **AI-use disclosure.** `ai_disclosure` is optional and present only
//!   when declared: `used`, `models`, `purpose` and `human_reviewed`.
//! * **Standards compatibility.** Every signed manifest embeds the
//!   machine-readable [`compatibility_mapping`] from its fields to the NISO
//!   TRACE Minimum Provenance Payload and to a C2PA-style content credential.
//!
//! [`verify_manifest`] re-checks a manifest: its shape, its signature (against
//! a public key), and — where supplied — the projection bytes and the
//! canonical source graph. The command line exposes the same checks through
//! `selagraph provenance create` and `selagraph provenance verify`.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value as Json};

use crate::core::{child_path, Document, Node, Value};
use crate::security::{self, MessageSignature};
use crate::VERSION;

/// The `kind` of a Selagraph provenance manifest.
pub const MANIFEST_KIND: &str = "selagraph.provenance.manifest";

/// The version of the manifest shape.
pub const MANIFEST_VERSION: &str = "1.0";

/// The schema identifier of the manifest.
pub const MANIFEST_SCHEMA: &str = "https://www.selagraph.org/ns/provenance/manifest/v1";

/// The hash algorithm every manifest digest uses.
pub const HASH_ALGORITHM: &str = "sha3-256";

/// An AI-use disclosure: whether AI systems were used to produce the output,
/// which models, for what purpose, and whether a human reviewed the result.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AiDisclosure {
    /// Whether AI systems were used in producing the document or projection.
    pub used: bool,
    /// The model names or identifiers, where known.
    pub models: Vec<String>,
    /// What the AI contributed (`drafting`, `translation`, `review`, …).
    pub purpose: Option<String>,
    /// Whether a human reviewed the AI-assisted output.
    pub human_reviewed: Option<bool>,
}

impl AiDisclosure {
    /// A disclosure that AI systems were used, with the named models.
    pub fn used(models: &[&str]) -> Self {
        AiDisclosure {
            used: true,
            models: models.iter().map(|model| model.to_string()).collect(),
            purpose: None,
            human_reviewed: None,
        }
    }

    /// A disclosure that no AI system was used.
    pub fn not_used() -> Self {
        AiDisclosure {
            used: false,
            ..AiDisclosure::default()
        }
    }

    /// Set the purpose of the AI use.
    pub fn with_purpose(mut self, purpose: impl Into<String>) -> Self {
        self.purpose = Some(purpose.into());
        self
    }

    /// Set whether a human reviewed the output.
    pub fn with_human_reviewed(mut self, reviewed: bool) -> Self {
        self.human_reviewed = Some(reviewed);
        self
    }

    /// The JSON form of the disclosure.
    pub fn to_json(&self) -> Json {
        let mut object = Map::new();
        object.insert("used".to_string(), json!(self.used));
        if !self.models.is_empty() {
            object.insert("models".to_string(), json!(self.models));
        }
        if let Some(purpose) = &self.purpose {
            object.insert("purpose".to_string(), json!(purpose));
        }
        if let Some(reviewed) = self.human_reviewed {
            object.insert("human_reviewed".to_string(), json!(reviewed));
        }
        Json::Object(object)
    }
}

/// The options a manifest is built with.
#[derive(Debug, Clone, Default)]
pub struct ProvenanceOptions {
    /// The generation timestamp, RFC 3339 UTC; the current time when absent.
    pub timestamp: Option<String>,
    /// The optional AI-use disclosure.
    pub ai_disclosure: Option<AiDisclosure>,
    /// Private key material to sign the manifest with; unsigned when absent.
    pub signing_key: Option<String>,
    /// The signature algorithm (`ml-dsa` by default).
    pub signature_algorithm: Option<String>,
    /// The source path recorded in the manifest, where known.
    pub source_path: Option<String>,
}

impl ProvenanceOptions {
    /// A manifest generated at `timestamp`.
    pub fn with_timestamp(mut self, timestamp: impl Into<String>) -> Self {
        self.timestamp = Some(timestamp.into());
        self
    }

    /// Attach an AI-use disclosure.
    pub fn with_ai_disclosure(mut self, disclosure: AiDisclosure) -> Self {
        self.ai_disclosure = Some(disclosure);
        self
    }

    /// Sign the manifest with the private key material.
    pub fn with_signing_key(mut self, key_material: impl Into<String>) -> Self {
        self.signing_key = Some(key_material.into());
        self
    }

    /// Sign the manifest with the named signature algorithm.
    pub fn with_signature_algorithm(mut self, algorithm: impl Into<String>) -> Self {
        self.signature_algorithm = Some(algorithm.into());
        self
    }

    /// Record the source path in the manifest.
    pub fn with_source_path(mut self, path: impl Into<String>) -> Self {
        self.source_path = Some(path.into());
        self
    }
}

/// One component of the graph recorded in the manifest: a node carrying an
/// identifier (or the document root), its path, type value and digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    /// The node identifier (`document` for the root), or its type value when
    /// the node carries no identifier.
    pub id: String,
    /// The path of the node in the graph.
    pub path: String,
    /// The type value of the node.
    pub r#type: String,
    /// The SHA3-256 hex digest of the canonical node serialization.
    pub hash: String,
}

impl Component {
    /// The JSON form of the component.
    pub fn to_json(&self) -> Json {
        json!({
            "id": self.id,
            "path": self.path,
            "type": self.r#type,
            "hash": {"algorithm": HASH_ALGORITHM, "value": self.hash},
        })
    }
}

/// The media type of a projection target.
pub fn media_type(target: &str) -> &'static str {
    match target {
        "html" => "text/html; charset=utf-8",
        "xhtml" => "application/xhtml+xml",
        "pdf" => "application/pdf",
        "svg" => "image/svg+xml",
        "epub" => "application/epub+zip",
        "json" => "application/json",
        "jsonld" => "application/ld+json",
        "yaml" => "application/yaml",
        "xml" | "omml" | "rxl" => "application/xml",
        "rdf" | "skos" => "application/rdf+xml",
        "mathml" => "application/mathml+xml",
        "openmath" => "application/openmath+xml",
        "cml" => "chemical/x-cml",
        "csv" => "text/csv; charset=utf-8",
        "text" | "lml" | "urn" => "text/plain; charset=utf-8",
        "toml" => "application/toml",
        "latex" => "application/x-latex",
        _ => "application/octet-stream",
    }
}

/// The SHA3-256 hex digest of `bytes`.
pub fn hash_hex(bytes: &[u8]) -> String {
    security::sha3_hex(bytes)
}

/// The persistent identifier of a document graph: derived from the SHA3-256
/// digest of its canonical serialization.
pub fn source_pid(canonical_graph_hash: &str) -> String {
    format!("urn:selagraph:document:{HASH_ALGORITHM}:{canonical_graph_hash}")
}

/// The hash value of a document graph: its canonical serialization digested
/// with SHA3-256.
pub fn source_hash(document: &Document) -> String {
    hash_hex(crate::canonical::canonical(document).as_bytes())
}

/// A node identifier declared in the document graph itself: the root `id`,
/// else an `identifier` or `docnumber` text slot of the root. `None` where
/// the document declares none.
pub fn declared_identifier(document: &Document) -> Option<String> {
    if let Some(id) = &document.root.id {
        return Some(id.clone());
    }
    for slot in ["identifier", "docnumber", "pid"] {
        if let Some(Value::Text(text)) = document.root.slots.get(slot) {
            if !text.trim().is_empty() {
                return Some(text.trim().to_string());
            }
        }
    }
    None
}

/// The components of a document graph: the root and every node carrying an
/// identifier, in graph order, with each node's path, type and digest.
pub fn components(document: &Document) -> Vec<Component> {
    let mut out = Vec::new();
    let root = &document.root;
    let root_id = root.id.clone().unwrap_or_else(|| "document".to_string());
    out.push(Component {
        id: root_id,
        path: "document".to_string(),
        r#type: root.type_value.clone(),
        hash: hash_hex(crate::canonical::canonical_node(root, &document.vocabulary).as_bytes()),
    });
    collect_components(root, "document", document, &mut out);
    out
}

fn collect_components(node: &Node, path: &str, document: &Document, out: &mut Vec<Component>) {
    for value in &node.content {
        collect_value(value, path, document, out);
    }
    for (slot, value) in &node.slots {
        if matches!(value, Value::Node(_) | Value::List(_) | Value::Map(_)) {
            collect_value(value, &format!("{path}.{slot}"), document, out);
        }
    }
}

fn collect_value(value: &Value, path: &str, document: &Document, out: &mut Vec<Component>) {
    match value {
        Value::Node(child) => {
            let child_path = child_path(path, child);
            if let Some(id) = &child.id {
                out.push(Component {
                    id: id.clone(),
                    path: child_path.clone(),
                    r#type: child.type_value.clone(),
                    hash: hash_hex(
                        crate::canonical::canonical_node(child, &document.vocabulary).as_bytes(),
                    ),
                });
            }
            collect_components(child, &child_path, document, out);
        }
        Value::List(items) => {
            for item in items {
                collect_value(item, path, document, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_value(item, path, document, out);
            }
        }
        _ => {}
    }
}

/// The machine-readable compatibility mapping of the manifest fields to the
/// NISO TRACE Minimum Provenance Payload (MPP) and to a C2PA-style content
/// credential.
///
/// The mapping names, for each target field or assertion, the manifest member
/// that carries it. NISO TRACE's Minimum Provenance Payload is represented by
/// source identity, content hash, component identifiers, timestamp, tool
/// version, signature and the optional AI disclosure; a C2PA-style claim is
/// represented by the claim generator, the `c2pa.hash.data` assertion over
/// the projection bytes and the AI-use disclosure as an actions assertion.
pub fn compatibility_mapping() -> Json {
    json!({
        "niso_trace_mpp": {
            "standard": "NISO TRACE Minimum Provenance Payload (draft first outputs 2027)",
            "fields": {
                "source_identity": "source.pid",
                "source_hash": "source.hash",
                "declared_identifier": "source.declared_id",
                "component_ids": "components[].id",
                "component_hashes": "components[].hash",
                "generation_timestamp": "generated.timestamp",
                "engine": "generated.engine",
                "projection_media_type": "projection.media_type",
                "projection_hash": "projection.hash",
                "signature": "signature",
                "ai_use_disclosure": "ai_disclosure"
            }
        },
        "c2pa": {
            "standard": "C2PA-style content credential (claim + assertions)",
            "claim_generator": "generated.engine.name/generated.engine.version",
            "claim_generator_info": "generated.engine",
            "assertions": {
                "c2pa.hash.data": "projection.hash",
                "c2pa.hash.data.media_type": "projection.media_type",
                "c2pa.actions": "source.pid -> projection.target",
                "c2pa.training-mining.ai_disclosure": "ai_disclosure"
            },
            "signature": "signature",
            "signature_algorithm": "signature.algorithm",
            "signature_key_id": "signature.key_id"
        }
    })
}

/// The canonical JSON used as the signed bytes: object members sorted by key
/// at every depth, compact, no insignificant whitespace.
pub fn canonical_json(value: &Json) -> String {
    let mut out = String::new();
    write_canonical_json(&mut out, value);
    out
}

fn write_canonical_json(out: &mut String, value: &Json) {
    match value {
        Json::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push(':');
                if let Some(value) = map.get(key.as_str()) {
                    write_canonical_json(out, value);
                }
            }
            out.push('}');
        }
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical_json(out, item);
            }
            out.push(']');
        }
        other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
    }
}

/// The JSON form of a timestamp: RFC 3339 UTC (`2027-01-01T12:00:00Z`).
pub fn rfc3339(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let days = (seconds / 86_400) as i64;
    let rem = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// The current time as an RFC 3339 UTC timestamp.
pub fn timestamp_now() -> String {
    rfc3339(SystemTime::now())
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// Build a provenance manifest for the projection `projection` of
/// `document` to `target`.
///
/// The manifest is signed when `options.signing_key` is set; signing a
/// manifest with key material that cannot sign is an error.
pub fn create_manifest(
    document: &Document,
    target: &str,
    projection: &[u8],
    options: &ProvenanceOptions,
) -> Result<Json, String> {
    let source_hash = source_hash(document);
    let projection_hash = hash_hex(projection);
    let timestamp = options.timestamp.clone().unwrap_or_else(timestamp_now);
    let mut source = Map::new();
    source.insert("pid".to_string(), json!(source_pid(&source_hash)));
    source.insert(
        "hash".to_string(),
        json!({"algorithm": HASH_ALGORITHM, "value": source_hash}),
    );
    source.insert("canonical".to_string(), json!("graph"));
    if let Some(identifier) = declared_identifier(document) {
        source.insert("declared_id".to_string(), json!(identifier));
    }
    if let Some(path) = &options.source_path {
        source.insert("path".to_string(), json!(path));
    }
    let components: Vec<Json> = components(document)
        .iter()
        .map(Component::to_json)
        .collect();
    let mut manifest = Map::new();
    manifest.insert("schema".to_string(), json!(MANIFEST_SCHEMA));
    manifest.insert("kind".to_string(), json!(MANIFEST_KIND));
    manifest.insert("manifest_version".to_string(), json!(MANIFEST_VERSION));
    manifest.insert("source".to_string(), Json::Object(source));
    manifest.insert("components".to_string(), Json::Array(components));
    manifest.insert(
        "projection".to_string(),
        json!({
            "target": target,
            "media_type": media_type(target),
            "byte_length": projection.len(),
            "hash": {"algorithm": HASH_ALGORITHM, "value": projection_hash},
        }),
    );
    manifest.insert(
        "generated".to_string(),
        json!({
            "timestamp": timestamp,
            "engine": {"name": "selagraph", "version": VERSION},
        }),
    );
    if let Some(disclosure) = &options.ai_disclosure {
        manifest.insert("ai_disclosure".to_string(), disclosure.to_json());
    }
    manifest.insert("compatibility".to_string(), compatibility_mapping());
    let unsigned = Json::Object(manifest);
    if let Some(key) = &options.signing_key {
        let algorithm = options.signature_algorithm.as_deref().unwrap_or("ml-dsa");
        let message = canonical_json(&unsigned);
        let signature = security::sign_message_with(algorithm, key, message.as_bytes())?;
        return Ok(attach_signature(unsigned, &signature));
    }
    Ok(unsigned)
}

/// Attach a signature to an unsigned manifest: the signature covers the
/// canonical JSON of the manifest without its `signature` member.
fn attach_signature(mut manifest: Json, signature: &MessageSignature) -> Json {
    if let Some(object) = manifest.as_object_mut() {
        object.insert(
            "signature".to_string(),
            json!({
                "algorithm": signature.algorithm,
                "key_id": signature.key_id,
                "value": signature.value,
                "signed": "manifest-canonical-json",
            }),
        );
    }
    manifest
}

/// What [`verify_manifest`] checks besides the manifest's own shape.
#[derive(Debug, Clone, Default)]
pub struct VerifyOptions {
    /// The projected bytes to compare with `projection.hash`, where known.
    pub projection: Option<Vec<u8>>,
    /// The canonical serialization of the source graph to compare with
    /// `source.hash`, where known.
    pub source_canonical: Option<String>,
    /// The public key material to verify the signature with; the signature is
    /// only checked (and reported as unverified) when absent.
    pub public_key: Option<String>,
}

/// One check of a verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationCheck {
    /// The name of the check (`manifest_shape`, `projection_hash`,
    /// `source_hash`, `signature`, `signature_present`).
    pub name: String,
    /// Whether the check passed.
    pub ok: bool,
    /// What the check found.
    pub detail: String,
}

/// The result of verifying a provenance manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationReport {
    /// Whether every performed check passed.
    pub valid: bool,
    /// `Some(true)` when the signature verified against the supplied public
    /// key, `Some(false)` when it did not, `None` when no public key was
    /// supplied and the signature was not verified.
    pub signature_verified: Option<bool>,
    /// The checks, in order.
    pub checks: Vec<VerificationCheck>,
}

impl VerificationReport {
    /// The JSON form of the report.
    pub fn to_json(&self) -> Json {
        json!({
            "valid": self.valid,
            "signature_verified": self.signature_verified,
            "checks": self.checks.iter().map(|check| json!({
                "name": check.name,
                "ok": check.ok,
                "detail": check.detail,
            })).collect::<Vec<_>>(),
        })
    }
}

/// Verify a provenance manifest.
///
/// The checks are: the manifest shape (`kind`, `manifest_version`, source and
/// projection hashes); the projection hash where `options.projection` is
/// given; the source hash where `options.source_canonical` is given; the
/// presence of a signature; and, where `options.public_key` is given, the
/// signature over the canonical JSON of the manifest without its `signature`
/// member, including that the signature's `key_id` is the public key's
/// fingerprint.
pub fn verify_manifest(manifest: &Json, options: &VerifyOptions) -> VerificationReport {
    let mut checks: Vec<VerificationCheck> = Vec::new();
    let mut valid = true;
    let mut check = |name: &str, ok: bool, detail: String| {
        valid &= ok;
        checks.push(VerificationCheck {
            name: name.to_string(),
            ok,
            detail,
        });
    };
    let kind_ok = manifest.get("kind").and_then(Json::as_str) == Some(MANIFEST_KIND);
    let version_ok =
        manifest.get("manifest_version").and_then(Json::as_str) == Some(MANIFEST_VERSION);
    let source_value = manifest
        .pointer("/source/hash/value")
        .and_then(Json::as_str)
        .map(str::to_string);
    let projection_value = manifest
        .pointer("/projection/hash/value")
        .and_then(Json::as_str)
        .map(str::to_string);
    let shape_ok = kind_ok && version_ok && source_value.is_some() && projection_value.is_some();
    check(
        "manifest_shape",
        shape_ok,
        if shape_ok {
            format!("{MANIFEST_KIND} {MANIFEST_VERSION}")
        } else {
            "the manifest is not a Selagraph provenance manifest of version 1.0 with source and projection hashes".to_string()
        },
    );
    if let Some(projection) = &options.projection {
        let actual = hash_hex(projection);
        let ok = projection_value.as_deref() == Some(actual.as_str());
        check(
            "projection_hash",
            ok,
            if ok {
                format!("{HASH_ALGORITHM}:{actual}")
            } else {
                format!(
                    "the projection hashes to {HASH_ALGORITHM}:{actual}, the manifest records {}",
                    projection_value.as_deref().unwrap_or("<none>")
                )
            },
        );
    }
    if let Some(source_canonical) = &options.source_canonical {
        let actual = hash_hex(source_canonical.as_bytes());
        let ok = source_value.as_deref() == Some(actual.as_str());
        check(
            "source_hash",
            ok,
            if ok {
                format!("{HASH_ALGORITHM}:{actual}")
            } else {
                format!(
                    "the source graph hashes to {HASH_ALGORITHM}:{actual}, the manifest records {}",
                    source_value.as_deref().unwrap_or("<none>")
                )
            },
        );
    }
    let signature = manifest.get("signature").and_then(Json::as_object);
    let signature_present = signature.is_some();
    if !signature_present {
        check(
            "signature_present",
            true,
            "the manifest is unsigned".to_string(),
        );
    } else {
        check(
            "signature_present",
            true,
            "the manifest carries a signature".to_string(),
        );
    }
    let mut signature_verified = None;
    if let Some(public_key) = &options.public_key {
        let (ok, detail) = match signature {
            None => (false, "the manifest has no signature to verify".to_string()),
            Some(signature) => {
                let algorithm = signature
                    .get("algorithm")
                    .and_then(Json::as_str)
                    .unwrap_or("ml-dsa");
                let value = signature.get("value").and_then(Json::as_str).unwrap_or("");
                let key_id = signature.get("key_id").and_then(Json::as_str).unwrap_or("");
                let mut unsigned = manifest.clone();
                if let Some(object) = unsigned.as_object_mut() {
                    object.remove("signature");
                }
                let message = canonical_json(&unsigned);
                match security::verify_message(algorithm, public_key, message.as_bytes(), value) {
                    Ok(true) => {
                        let expected_key_id = security::public_key_of(public_key)
                            .map(|resolved| hash_hex(resolved.as_bytes()))
                            .unwrap_or_default();
                        if !key_id.is_empty()
                            && !expected_key_id.is_empty()
                            && key_id != expected_key_id
                        {
                            (
                                false,
                                format!(
                                    "the signature verifies but its key id {key_id} is not the public key's fingerprint {expected_key_id}"
                                ),
                            )
                        } else {
                            (true, format!("{algorithm} signature verified ({key_id})"))
                        }
                    }
                    Ok(false) => (false, "the signature does not verify".to_string()),
                    Err(error) => (
                        false,
                        format!("the signature could not be verified: {error}"),
                    ),
                }
            }
        };
        signature_verified = Some(ok);
        check("signature", ok, detail);
    }
    VerificationReport {
        valid,
        signature_verified,
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_formats_the_epoch_and_known_instants() {
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339(UNIX_EPOCH + std::time::Duration::from_secs(1_767_225_600)),
            "2026-01-01T00:00:00Z"
        );
    }

    #[test]
    fn canonical_json_sorts_members_and_omits_whitespace() {
        let value = json!({"b": 1, "a": {"z": true, "y": [1, {"b": 2, "a": 1}]}});
        assert_eq!(
            canonical_json(&value),
            r#"{"a":{"y":[1,{"a":1,"b":2}],"z":true},"b":1}"#
        );
    }

    #[test]
    fn the_compatibility_mapping_names_the_trace_and_c2pa_fields() {
        let mapping = compatibility_mapping();
        assert_eq!(
            mapping["niso_trace_mpp"]["fields"]["source_identity"],
            "source.pid"
        );
        assert_eq!(
            mapping["niso_trace_mpp"]["fields"]["projection_hash"],
            "projection.hash"
        );
        assert_eq!(
            mapping["c2pa"]["assertions"]["c2pa.hash.data"],
            "projection.hash"
        );
        assert_eq!(
            mapping["c2pa"]["assertions"]["c2pa.training-mining.ai_disclosure"],
            "ai_disclosure"
        );
    }

    #[test]
    fn media_types_cover_the_targets() {
        assert_eq!(media_type("html"), "text/html; charset=utf-8");
        assert_eq!(media_type("pdf"), "application/pdf");
        assert_eq!(media_type("epub"), "application/epub+zip");
        assert_eq!(media_type("nope"), "application/octet-stream");
    }
}

//! Security, provenance and trust (Selagraph Extension 7).
//!
//! The security layer is a model layer: classification scopes and effective
//! classifications, protected, stored, immutable and muted content, chain
//! anchors and their verification, capabilities and policy, algorithms,
//! escrow and rotation, the materialization views (`full`, `protected`,
//! `sanitized`), and conflict resolution in a protected document.
//!
//! Evaluation is pure: keys, capabilities, the clock and the content store are
//! options ([`SecurityOptions`]), never files, devices or the network read
//! during evaluation. The cryptographic work — authenticated encryption,
//! content hashing, signatures and the content-addressed store — is delegated
//! to the `enprot` crate on native targets and to a pure-Rust backend on
//! WebAssembly targets; this module reads the graph, enforces the rules of
//! Extension 7 and calls the backend for the primitives.
//!
//! On WebAssembly the admitted content algorithms (AES-256-GCM, AES-256-SIV,
//! AES-256-GCM-SIV), the key derivation functions, content addressing and the
//! signature algorithms (ML-DSA, Ed25519 and the composite Ed25519 + ML-DSA
//! construction) are implemented in pure Rust and produce ciphertexts and PHC
//! extfields compatible with the native build. Key material on WebAssembly uses
//! the single-line `selagraph-secret-v1:` / `selagraph-public-v1:` envelopes
//! documented in the `wasm_backend` module, not native PEM keys.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use std::sync::RwLock;

use serde_json::{json, Value as Json};

use crate::canonical;
use crate::core::{child_path, nearest_candidate, Diagnostic, Document, Node, Span, Value};
use crate::{eval, projections};

/// The pure-Rust cryptographic backend of the WebAssembly build (also
/// compiled for unit tests so its primitives are tested natively).
#[cfg(any(target_arch = "wasm32", test))]
mod wasm_backend;

/// The classification levels, in ascending order (Extension 7, *Levels and
/// scoping*).
pub const LEVELS: &[&str] = &["public", "internal", "confidential", "secret"];

/// The admitted content encryption algorithms (Extension 7, *The admitted
/// algorithms*).
pub const CONTENT_ALGORITHMS: &[&str] = &["aes-256-gcm", "aes-256-siv", "aes-256-gcm-siv"];

/// The algorithms with a synthetic IV: the only ones that may be declared
/// deterministic.
pub const SYNTHETIC_IV_ALGORITHMS: &[&str] = &["aes-256-siv", "aes-256-gcm-siv"];

/// The admitted hashing algorithms.
pub const HASH_ALGORITHMS: &[&str] = &["sha3-256", "sha3-512"];

/// The admitted key derivation functions.
pub const KDF_ALGORITHMS: &[&str] = &["argon2id", "scrypt", "pbkdf2"];

/// The admitted signature algorithms.
pub const SIGNATURE_ALGORITHMS: &[&str] = &["ml-dsa", "composite-ed25519-ml-dsa"];

/// The admitted key encapsulation algorithms.
pub const KEM_ALGORITHMS: &[&str] = &["ml-kem", "ml-kem-768", "ml-kem-1024"];

/// The ways a key may be obtained (Extension 7, *Key declarations*).
pub const KEY_METHODS: &[&str] = &["passphrase", "key-file", "hardware", "identity-provider"];

/// A classification level of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Classification {
    /// Public.
    Public,
    /// Internal.
    Internal,
    /// Confidential.
    Confidential,
    /// Secret.
    Secret,
}

impl Classification {
    /// Parse a level name; `None` for a name outside the four levels.
    pub fn parse(name: &str) -> Option<Classification> {
        match name.trim().to_ascii_lowercase().as_str() {
            "public" => Some(Classification::Public),
            "internal" => Some(Classification::Internal),
            "confidential" => Some(Classification::Confidential),
            "secret" => Some(Classification::Secret),
            _ => None,
        }
    }

    /// The name of the level.
    pub fn as_str(self) -> &'static str {
        match self {
            Classification::Public => "public",
            Classification::Internal => "internal",
            Classification::Confidential => "confidential",
            Classification::Secret => "secret",
        }
    }
}

/// A materialization view of a document (Extension 7, *The views*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The document as authored, available only to a holder of the required
    /// capabilities.
    Full,
    /// All content with protected content still encrypted.
    Protected,
    /// All unprotected content, with protected content removed.
    Sanitized,
}

impl View {
    /// Parse a view name.
    pub fn parse(name: &str) -> Option<View> {
        match name.trim().to_ascii_lowercase().as_str() {
            "full" => Some(View::Full),
            "protected" => Some(View::Protected),
            "sanitized" => Some(View::Sanitized),
            _ => None,
        }
    }

    /// The name of the view.
    pub fn as_str(self) -> &'static str {
        match self {
            View::Full => "full",
            View::Protected => "protected",
            View::Sanitized => "sanitized",
        }
    }
}

/// The declared content store of an evaluation: content-addressed storage for
/// stored and muted content, backed by `enprot`'s in-memory CAS on native
/// targets and a SHA3-256-keyed in-memory map on WebAssembly.
pub struct SecurityStore {
    #[cfg(not(target_arch = "wasm32"))]
    cas: enprot::cas::MemoryCas,
    #[cfg(target_arch = "wasm32")]
    blobs: RwLock<BTreeMap<String, Vec<u8>>>,
}

impl Default for SecurityStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SecurityStore {
    /// An empty store.
    pub fn new() -> Self {
        SecurityStore {
            #[cfg(not(target_arch = "wasm32"))]
            cas: enprot::cas::MemoryCas::new(),
            #[cfg(target_arch = "wasm32")]
            blobs: RwLock::new(BTreeMap::new()),
        }
    }

    /// Store a content blob and return its lowercase SHA3-256 address.
    pub fn save(&self, blob: &[u8]) -> Result<String, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use enprot::cas::CasStore;
            let policy = enprot::crypto::CryptoPolicyDefault {};
            self.cas
                .save(blob, &policy)
                .map_err(|error| error.to_string())
        }
        #[cfg(target_arch = "wasm32")]
        {
            let address = sha3_hex(blob);
            self.blobs
                .write()
                .expect("the content store lock")
                .insert(address.clone(), blob.to_vec());
            Ok(address)
        }
    }

    /// Load a blob by address, verifying the content against the address.
    pub fn load(&self, address: &str) -> Result<Vec<u8>, String> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use enprot::cas::CasStore;
            let policy = enprot::crypto::CryptoPolicyDefault {};
            self.cas
                .load(address, &policy)
                .map_err(|error| error.to_string())
        }
        #[cfg(target_arch = "wasm32")]
        {
            let blob = self
                .blobs
                .read()
                .expect("the content store lock")
                .get(address)
                .cloned()
                .ok_or_else(|| format!("no blob at address `{address}`"))?;
            let actual = sha3_hex(&blob);
            if actual != address {
                return Err(format!("the blob at `{address}` hashes to `{actual}`"));
            }
            Ok(blob)
        }
    }
}

/// The options of a security evaluation: capabilities, keys, the content
/// store and the clock. No key, capability or time is read from a file, a
/// device or the network (Extension 7, *The trust boundary*).
#[derive(Clone)]
pub struct SecurityOptions {
    /// The capabilities granted to holders, by capability name (`reader`,
    /// `decryptor`, `signer`, `verifier`, `viewer`) to holder names. Merged
    /// with the document's own `capabilities` declarations.
    pub capabilities: BTreeMap<String, Vec<String>>,
    /// The active holder whose capabilities are checked.
    pub holder: Option<String>,
    /// The key material of a holder or cert, by name: a passphrase for
    /// protected content or a PEM key for signing and verification.
    pub keys: BTreeMap<String, String>,
    /// The declared content-addressed store.
    pub store: Arc<SecurityStore>,
    /// The instant of evaluation, as an ISO date or RFC 3339 timestamp; a
    /// timed declassification applies only at or after its declared time.
    pub now: Option<String>,
}

impl Default for SecurityOptions {
    fn default() -> Self {
        SecurityOptions {
            capabilities: BTreeMap::new(),
            holder: None,
            keys: BTreeMap::new(),
            store: Arc::new(SecurityStore::new()),
            now: None,
        }
    }
}

impl SecurityOptions {
    /// The options for a holder, with its capabilities and keys.
    pub fn for_holder(holder: impl Into<String>) -> Self {
        SecurityOptions {
            holder: Some(holder.into()),
            ..SecurityOptions::default()
        }
    }

    /// Grant a capability to a holder and return `self`.
    pub fn with_capability(mut self, capability: &str, holder: impl Into<String>) -> Self {
        self.capabilities
            .entry(capability.to_string())
            .or_default()
            .push(holder.into());
        self
    }

    /// Set key material by name and return `self`.
    pub fn with_key(mut self, name: &str, material: impl Into<String>) -> Self {
        self.keys.insert(name.to_string(), material.into());
        self
    }

    /// Set the evaluation instant and return `self`.
    pub fn with_now(mut self, instant: impl Into<String>) -> Self {
        self.now = Some(instant.into());
        self
    }
}

/// The result of classification: the effective level of every node by its
/// path, and the diagnostics of the scoping rules.
#[derive(Debug, Clone, Default)]
pub struct ClassificationReport {
    /// The effective classification of every node, by path.
    pub levels: BTreeMap<String, Classification>,
    /// Diagnostics: `SG-Type-009` for a child declaring a lower level than its
    /// parent.
    pub diagnostics: Vec<Diagnostic>,
}

/// The verification status of one chain anchor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorStatus {
    /// The anchor identifier (`anchor-1`).
    pub id: String,
    /// The path of the anchor node in the graph.
    pub path: String,
    /// Whether the anchor verified.
    pub ok: bool,
    /// Why it failed, where it failed.
    pub reason: Option<String>,
}

/// The result of the protection pipeline: the protected document and what the
/// pipeline did to it.
#[derive(Debug, Clone)]
pub struct ProtectionResult {
    /// The protected document: protected content is ciphertext, muted content
    /// is held by address, and chain anchors are signed.
    pub document: Document,
    /// The effective classification of every node.
    pub classifications: BTreeMap<String, Classification>,
    /// The chain anchors after signing, in document order.
    pub anchors: Vec<AnchorStatus>,
    /// The paths of the muted nodes and the content address of each.
    pub muted: BTreeMap<String, String>,
    /// The paths of the protected nodes.
    pub protected: Vec<String>,
}

/// The result of a three-way merge of a protected document.
#[derive(Debug, Clone)]
pub struct ProtectedMergeResult {
    /// The merged document.
    pub document: Document,
    /// The conflicts: both sides of a conflict inside protected content are
    /// ciphertext sides, never plaintext.
    pub conflicts: Vec<crate::change::Conflict>,
}

// ---------------------------------------------------------------------------
// Classification
// ---------------------------------------------------------------------------

/// Compute the effective classification of every node (Extension 7, *Effective
/// classification*): the highest of the node's own level, the effective level
/// of its parent and the default level of its scope. A node that declares a
/// level lower than its parent's effective level is reported as
/// `SG-Type-009` and takes the parent's level.
pub fn classify(document: &Document) -> ClassificationReport {
    let scope = scope_default(&document.root);
    let mut report = ClassificationReport::default();
    classify_node(&document.root, "document", None, scope, &mut report);
    report
}

/// The default classification of the document scope (`security {
/// classification: … }`), if any.
fn scope_default(root: &Node) -> Option<Classification> {
    let scope = root.slots.get("security").and_then(|value| match value {
        Value::Node(node) => Some(node.as_ref()),
        _ => None,
    });
    scope
        .and_then(|node| node.slots.get("classification"))
        .and_then(text_value)
        .and_then(Classification::parse)
}

fn classify_node(
    node: &Node,
    path: &str,
    parent: Option<Classification>,
    scope: Option<Classification>,
    report: &mut ClassificationReport,
) {
    let declared = node
        .slots
        .get("classification")
        .and_then(text_value)
        .and_then(|text| {
            let level = Classification::parse(text);
            if level.is_none() {
                let suggestion = nearest_candidate(text, LEVELS.iter().copied())
                    .map(|nearest| format!("Use \"{nearest}\"."));
                report.diagnostics.push(Diagnostic {
                    constraint: Some(format!("classification: enum({})", LEVELS.join(", "))),
                    suggestion,
                    code: "SG-Type-004".to_string(),
                    path: path.to_string(),
                    slot: Some("classification".to_string()),
                    value: Some(text.to_string()),
                    message: format!(
                        "`{text}` is not a classification level: {}",
                        LEVELS.join(", ")
                    ),
                    span: node.slot_span("classification"),
                });
            }
            level
        });
    let inherited = match (parent, scope) {
        (Some(parent), Some(scope)) => Some(parent.max(scope)),
        (Some(parent), None) => Some(parent),
        (None, Some(scope)) => Some(scope),
        (None, None) => None,
    };
    if let (Some(level), Some(parent)) = (declared, parent) {
        if level < parent {
            report.diagnostics.push(Diagnostic {
                constraint: Some(format!(
                    "classification: not lower than the parent's `{}`",
                    parent.as_str()
                )),
                suggestion: Some(format!(
                    "Use \"{}\" or a higher classification level.",
                    parent.as_str()
                )),
                code: "SG-Type-009".to_string(),
                path: path.to_string(),
                slot: Some("classification".to_string()),
                value: Some(level.as_str().to_string()),
                message: format!(
                    "the node declares `{}` lower than its parent's effective classification `{}`; it takes the parent's level",
                    level.as_str(),
                    parent.as_str()
                ),
                span: node.slot_span("classification"),
            });
        }
    }
    let effective = match (inherited, declared) {
        (Some(inherited), Some(declared)) => {
            if declared < inherited {
                inherited
            } else {
                inherited.max(declared)
            }
        }
        (Some(inherited), None) => inherited,
        (None, Some(declared)) => declared,
        (None, None) => Classification::Public,
    };
    report.levels.insert(path.to_string(), effective);

    for (slot, value) in &node.slots {
        classify_value(
            value,
            &format!("{path}.{slot}"),
            Some(effective),
            scope,
            false,
            report,
        );
    }
    for value in &node.content {
        classify_value(value, path, Some(effective), scope, true, report);
    }
}

fn classify_value(
    value: &Value,
    base: &str,
    parent: Option<Classification>,
    scope: Option<Classification>,
    in_content: bool,
    report: &mut ClassificationReport,
) {
    match value {
        Value::Node(child) => {
            let child_path = if in_content {
                child_path(base, child)
            } else {
                base.to_string()
            };
            classify_node(child, &child_path, parent, scope, report)
        }
        Value::List(items) => {
            for (index, item) in items.iter().enumerate() {
                classify_value(
                    item,
                    &format!("{base}[{index}]"),
                    parent,
                    scope,
                    in_content,
                    report,
                );
            }
        }
        Value::Map(map) => {
            for (key, item) in map {
                classify_value(
                    item,
                    &format!("{base}.{key}"),
                    parent,
                    scope,
                    in_content,
                    report,
                );
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Validate the security declarations of a document (Extension 7): the
/// classification scoping rules, key declarations and uses, the admitted
/// algorithms, the deterministic-encryption rule, stored content addresses,
/// thresholds, rotations, timed declassifications and policy conditions.
pub fn validate(document: &Document, options: &SecurityOptions) -> Vec<Diagnostic> {
    let mut diagnostics = classify(document).diagnostics;
    let mut declared = BTreeSet::new();
    let key_kdfs = collect_key_kdfs(&document.root);
    validate_node(
        &document.root,
        "document",
        &mut declared,
        &key_kdfs,
        options,
        document,
        &mut diagnostics,
    );
    validate_policies(document, document, options, &mut diagnostics);
    diagnostics
}

fn validate_node(
    node: &Node,
    path: &str,
    declared: &mut BTreeSet<String>,
    key_kdfs: &BTreeMap<String, String>,
    options: &SecurityOptions,
    document: &Document,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for key in ["security.key", "security.cert"] {
        for child in slot_nodes(node, key) {
            if let Some(name) = child.slots.get("name").and_then(text_value) {
                declared.insert(name.to_string());
            }
        }
    }
    for (slot, value) in &node.slots {
        if !slot.starts_with("security.") && slot != "security" && slot != "capabilities" {
            continue;
        }
        validate_slot(
            node,
            slot,
            value,
            path,
            declared,
            key_kdfs,
            options,
            document,
            diagnostics,
        );
    }
    for (slot, value) in &node.slots {
        let base = format!("{path}.{slot}");
        validate_value(
            value,
            &base,
            false,
            declared,
            key_kdfs,
            options,
            document,
            diagnostics,
        );
    }
    for value in &node.content {
        validate_value(
            value,
            path,
            true,
            declared,
            key_kdfs,
            options,
            document,
            diagnostics,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_value(
    value: &Value,
    base: &str,
    in_content: bool,
    declared: &mut BTreeSet<String>,
    key_kdfs: &BTreeMap<String, String>,
    options: &SecurityOptions,
    document: &Document,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(child) => {
            let path = if in_content {
                child_path(base, child)
            } else {
                base.to_string()
            };
            validate_node(
                child,
                &path,
                declared,
                key_kdfs,
                options,
                document,
                diagnostics,
            )
        }
        Value::List(items) => {
            for (index, item) in items.iter().enumerate() {
                validate_value(
                    item,
                    &format!("{base}[{index}]"),
                    in_content,
                    declared,
                    key_kdfs,
                    options,
                    document,
                    diagnostics,
                );
            }
        }
        Value::Map(map) => {
            for (key, item) in map {
                validate_value(
                    item,
                    &format!("{base}.{key}"),
                    in_content,
                    declared,
                    key_kdfs,
                    options,
                    document,
                    diagnostics,
                );
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_slot(
    node: &Node,
    slot: &str,
    value: &Value,
    path: &str,
    declared: &mut BTreeSet<String>,
    key_kdfs: &BTreeMap<String, String>,
    options: &SecurityOptions,
    document: &Document,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let slot_path = format!("{path}.{slot}");
    match slot {
        "security.protected" => {
            for child in node_children(value) {
                validate_protected(node, child, &slot_path, declared, diagnostics);
            }
        }
        "security.stored" => {
            for child in node_children(value) {
                validate_stored(node, child, &slot_path, diagnostics);
            }
        }
        "security.key" => {
            for child in node_children(value) {
                validate_key(child, &slot_path, key_kdfs, diagnostics);
            }
        }
        "security.cert" => {
            for child in node_children(value) {
                validate_cert(child, &slot_path, options, diagnostics);
            }
        }
        "security.threshold" => {
            for child in node_children(value) {
                validate_threshold(child, &slot_path, declared, diagnostics);
            }
        }
        "security.rotation" => {
            for child in node_children(value) {
                for field in ["predecessor", "successor"] {
                    if let Some(name) = child.slots.get(field).and_then(text_value) {
                        if !declared.contains(name) {
                            diagnostics.push(undeclared_key(
                                &slot_path,
                                field,
                                name,
                                child.slot_span(field),
                            ));
                        }
                    }
                }
            }
        }
        "security.escrow" => {
            for child in node_children(value) {
                if let Some(algorithm) = child.slots.get("algorithm").and_then(text_value) {
                    if !KEM_ALGORITHMS.contains(&algorithm) {
                        diagnostics.push(inadmissible_algorithm(
                            &slot_path,
                            "algorithm",
                            algorithm,
                            child.slot_span("algorithm"),
                        ));
                    }
                }
                if child.slots.get("holder").and_then(text_value).is_none() {
                    diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-009".to_string(),
                        path: slot_path.clone(),
                        slot: Some("holder".to_string()),
                        value: None,
                        message: "an escrow declaration names no holder".to_string(),
                        span: child.span,
                    });
                }
            }
        }
        "security.declassify-at" => {
            for child in node_children(value) {
                match child.slots.get("time").and_then(text_value) {
                    Some(time) if parse_instant(time).is_some() => {}
                    Some(time) => diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-009".to_string(),
                        path: slot_path.clone(),
                        slot: Some("time".to_string()),
                        value: Some(time.to_string()),
                        message: format!("`{time}` is not an ISO date or RFC 3339 instant"),
                        span: child.slot_span("time"),
                    }),
                    None => diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-009".to_string(),
                        path: slot_path.clone(),
                        slot: Some("time".to_string()),
                        value: None,
                        message: "a timed declassification names no time".to_string(),
                        span: child.span,
                    }),
                }
            }
        }
        "security.chain-anchor" => {
            for child in node_children(value) {
                validate_anchor(node, child, &slot_path, declared, diagnostics);
            }
        }
        "security" => {
            if let Value::Node(scope) = value {
                if let Some(levels) = scope.slots.get("levels") {
                    if let Some(list) = text_list(levels) {
                        let unknown: Vec<String> = list
                            .iter()
                            .filter(|level| Classification::parse(level).is_none())
                            .cloned()
                            .collect();
                        if !unknown.is_empty() {
                            let suggestion = nearest_candidate(&unknown[0], LEVELS.iter().copied())
                                .map(|nearest| format!("Use \"{nearest}\"."));
                            diagnostics.push(Diagnostic {
                                constraint: Some(format!(
                                    "security.levels: enum({})",
                                    LEVELS.join(", ")
                                )),
                                suggestion,
                                code: "SG-Type-004".to_string(),
                                path: slot_path.clone(),
                                slot: Some("levels".to_string()),
                                value: Some(unknown.join(", ")),
                                message: format!(
                                    "the classification levels must be {}",
                                    LEVELS.join(", ")
                                ),
                                span: scope.slot_span("levels"),
                            });
                        }
                    }
                }
            }
        }
        "security.immutable" | "security.muted" => {}
        "capabilities" => {}
        _ => {
            if slot.starts_with("security.") {
                // An unknown security declaration is still walked for nested
                // diagnostics; nothing to validate at this level.
            }
        }
    }
    let _ = document;
}

fn validate_protected(
    node: &Node,
    child: &Node,
    path: &str,
    declared: &BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let algorithm = child.slots.get("algorithm").and_then(text_value);
    match algorithm {
        Some(algorithm) if !CONTENT_ALGORITHMS.contains(&algorithm) => {
            diagnostics.push(inadmissible_algorithm(
                path,
                "algorithm",
                algorithm,
                child.slot_span("algorithm"),
            ));
        }
        None => diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Security-005".to_string(),
            path: path.to_string(),
            slot: Some("algorithm".to_string()),
            value: None,
            message: format!(
                "a protection names no algorithm: one of {}",
                CONTENT_ALGORITHMS.join(", ")
            ),
            span: child.span,
        }),
        _ => {}
    }
    let deterministic = child
        .slots
        .get("deterministic")
        .map(bool_value)
        .unwrap_or(false);
    if deterministic {
        if let Some(algorithm) = algorithm {
            if !SYNTHETIC_IV_ALGORITHMS.contains(&algorithm) {
                diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                    code: "SG-Security-002".to_string(),
                    path: path.to_string(),
                    slot: Some("deterministic".to_string()),
                    value: Some(algorithm.to_string()),
                    message: format!(
                        "a deterministic protection names `{algorithm}`, which is not a synthetic-IV algorithm; use {}",
                        SYNTHETIC_IV_ALGORITHMS.join(" or ")
                    ),
                    span: child.slot_span("deterministic").or(child.slot_span("algorithm")),
                });
            }
        }
    }
    for recipient in child
        .slots
        .get("recipients")
        .and_then(text_list)
        .unwrap_or_default()
    {
        if !declared.contains(&recipient) {
            diagnostics.push(undeclared_key(
                path,
                "recipients",
                &recipient,
                child.slot_span("recipients"),
            ));
        }
    }
    let _ = node;
}

fn validate_stored(node: &Node, child: &Node, path: &str, diagnostics: &mut Vec<Diagnostic>) {
    let algorithm = child
        .slots
        .get("algorithm")
        .and_then(text_value)
        .unwrap_or("sha3-256");
    if !HASH_ALGORITHMS.contains(&algorithm) {
        diagnostics.push(inadmissible_algorithm(
            path,
            "algorithm",
            algorithm,
            child.slot_span("algorithm"),
        ));
    }
    if let Some(address) = child.slots.get("address").and_then(text_value) {
        if !is_content_address(address) {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Security-009".to_string(),
                path: path.to_string(),
                slot: Some("address".to_string()),
                value: Some(address.to_string()),
                message: format!(
                    "`{address}` is not a content address: 64 lowercase hex characters"
                ),
                span: child.slot_span("address"),
            });
            return;
        }
        if !node.content.is_empty() && algorithm == "sha3-256" {
            let actual = content_address(&node.content);
            if actual != address {
                diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                    code: "SG-Security-003".to_string(),
                    path: path.to_string(),
                    slot: Some("address".to_string()),
                    value: Some(address.to_string()),
                    message: format!(
                        "the content address `{address}` does not match the content it names (`{actual}`)"
                    ),
                    span: child.slot_span("address"),
                });
            }
        }
    }
}

fn validate_key(
    child: &Node,
    path: &str,
    key_kdfs: &BTreeMap<String, String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if child.slots.get("name").and_then(text_value).is_none() {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Security-009".to_string(),
            path: path.to_string(),
            slot: Some("name".to_string()),
            value: None,
            message: "a key declaration names no key".to_string(),
            span: child.span,
        });
    }
    if let Some(method) = child.slots.get("method").and_then(text_value) {
        if !KEY_METHODS.contains(&method) {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Security-009".to_string(),
                path: path.to_string(),
                slot: Some("method".to_string()),
                value: Some(method.to_string()),
                message: format!("the key method must be one of {}", KEY_METHODS.join(", ")),
                span: child.slot_span("method"),
            });
        }
    }
    if let Some(kdf) = child.slots.get("kdf").and_then(text_value) {
        if !KDF_ALGORITHMS.contains(&kdf) {
            diagnostics.push(inadmissible_algorithm(
                path,
                "kdf",
                kdf,
                child.slot_span("kdf"),
            ));
        }
    }
    let _ = key_kdfs;
}

fn validate_cert(
    child: &Node,
    path: &str,
    options: &SecurityOptions,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let name = child.slots.get("name").and_then(text_value);
    if name.is_none() {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Security-009".to_string(),
            path: path.to_string(),
            slot: Some("name".to_string()),
            value: None,
            message: "a cert declaration names no cert".to_string(),
            span: child.span,
        });
    }
    if let (Some(name), Some(declared_hash)) =
        (name, child.slots.get("sha3-256").and_then(text_value))
    {
        if is_content_address(declared_hash) {
            if let Some(material) = options.keys.get(name) {
                let actual = match derived_public_pem(material) {
                    Some(public) => sha3_hex(public.as_bytes()),
                    None => sha3_hex(material.as_bytes()),
                };
                if actual != declared_hash {
                    diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                        code: "SG-Security-003".to_string(),
                        path: path.to_string(),
                        slot: Some("sha3-256".to_string()),
                        value: Some(declared_hash.to_string()),
                        message: format!(
                            "the cert hash `{declared_hash}` does not match the key material of `{name}` (`{actual}`)"
                        ),
                        span: child.slot_span("sha3-256"),
                    });
                }
            }
        }
    }
}

/// The public key of a private key, where the key material is a signing key
/// and the cryptographic backend can parse it.
fn derived_public_pem(material: &str) -> Option<String> {
    crypto_backend::derived_public_key(material)
}

fn validate_threshold(
    child: &Node,
    path: &str,
    declared: &BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(group) = child.slots.get("group").and_then(text_value) {
        if !declared.contains(group) {
            diagnostics.push(undeclared_key(
                path,
                "group",
                group,
                child.slot_span("group"),
            ));
        }
    }
    let k = number_value(child.slots.get("k"));
    let n = number_value(child.slots.get("n"));
    match (k, n) {
        (Some(k), Some(n)) if k >= 1.0 && n >= k && n.fract() == 0.0 && k.fract() == 0.0 => {}
        _ => diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Security-009".to_string(),
            path: path.to_string(),
            slot: Some("k".to_string()),
            value: None,
            message: "a threshold must name integers k and n with 1 <= k <= n".to_string(),
            span: child.span,
        }),
    }
}

fn validate_anchor(
    node: &Node,
    child: &Node,
    path: &str,
    declared: &BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(signer) = child.slots.get("signer").and_then(text_value) {
        if !declared.contains(signer) {
            diagnostics.push(undeclared_key(
                path,
                "signer",
                signer,
                child.slot_span("signer"),
            ));
        }
    } else {
        diagnostics.push(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Security-009".to_string(),
            path: path.to_string(),
            slot: Some("signer".to_string()),
            value: None,
            message: "a chain anchor names no signer".to_string(),
            span: child.span,
        });
    }
    if let Some(timestamp) = child.slots.get("timestamp").and_then(text_value) {
        if parse_instant(timestamp).is_none() {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Security-009".to_string(),
                path: path.to_string(),
                slot: Some("timestamp".to_string()),
                value: Some(timestamp.to_string()),
                message: format!("`{timestamp}` is not an ISO date or RFC 3339 instant"),
                span: child.slot_span("timestamp"),
            });
        }
    }
    let _ = node;
}

fn validate_policies(
    document: &Document,
    scope: &Document,
    _options: &SecurityOptions,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let policies = collect_slot_nodes(&document.root, "security.policy");
    for (path, policy) in policies {
        for rule in slot_nodes(&policy, "rule") {
            let Some(when) = rule.slots.get("when").and_then(text_value) else {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Security-009".to_string(),
                    path: path.clone(),
                    slot: Some("when".to_string()),
                    value: None,
                    message: "a policy rule names no condition".to_string(),
                    span: rule.span,
                });
                continue;
            };
            match eval::expr::parse(when) {
                Err(error) => diagnostics.push(error),
                Ok(_) => {
                    if let Some(sample) = first_classified_node(scope) {
                        let temp = Document {
                            root: sample,
                            vocabulary: scope.vocabulary.clone(),
                        };
                        match eval::evaluate_expression(&temp, when) {
                            Ok(Value::Boolean(_)) => {}
                            Ok(other) => diagnostics.push(Diagnostic {
                                constraint: None,
                                suggestion: None,
                                code: "SG-Type-010".to_string(),
                                path: path.clone(),
                                slot: Some("when".to_string()),
                                value: Some(when.to_string()),
                                message: format!(
                                    "a policy rule condition must be a boolean, not {}",
                                    describe_value(&other)
                                ),
                                span: rule.slot_span("when"),
                            }),
                            Err(_) => {}
                        }
                    }
                }
            }
        }
    }
}

fn first_classified_node(document: &Document) -> Option<Node> {
    let mut found: Option<Node> = None;
    walk_node(&document.root, "document", &mut |node, _| {
        if found.is_none() && node.slots.contains_key("classification") {
            found = Some(node.clone());
        }
    });
    found
}

// ---------------------------------------------------------------------------
// Security declaration helpers
// ---------------------------------------------------------------------------

fn slot_nodes<'a>(node: &'a Node, key: &str) -> Vec<&'a Node> {
    let mut out = Vec::new();
    if let Some(value) = node.slots.get(key) {
        collect_nodes(value, &mut out);
    }
    out
}

fn collect_nodes<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => out.push(node),
        Value::List(items) => {
            for item in items {
                collect_nodes(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_nodes(item, out);
            }
        }
        _ => {}
    }
}

fn node_children(value: &Value) -> Vec<&Node> {
    let mut out = Vec::new();
    collect_nodes(value, &mut out);
    out
}

fn collect_slot_nodes(root: &Node, key: &str) -> Vec<(String, Node)> {
    let mut out = Vec::new();
    walk_node(root, "document", &mut |node, path| {
        for child in slot_nodes(node, key) {
            out.push((path.to_string(), child.clone()));
        }
    });
    out
}

fn walk_node(node: &Node, path: &str, visit: &mut dyn FnMut(&Node, &str)) {
    visit(node, path);
    for (slot, value) in &node.slots {
        walk_value(value, &format!("{path}.{slot}"), visit, false);
    }
    for value in &node.content {
        walk_value(value, path, visit, true);
    }
}

fn walk_value(value: &Value, base: &str, visit: &mut dyn FnMut(&Node, &str), in_content: bool) {
    match value {
        Value::Node(child) => {
            let path = if in_content {
                child_path(base, child)
            } else {
                base.to_string()
            };
            walk_node(child, &path, visit);
        }
        Value::List(items) => {
            for (index, item) in items.iter().enumerate() {
                walk_value(item, &format!("{base}[{index}]"), visit, in_content);
            }
        }
        Value::Map(map) => {
            for (key, item) in map {
                walk_value(item, &format!("{base}.{key}"), visit, in_content);
            }
        }
        _ => {}
    }
}

fn collect_key_kdfs(root: &Node) -> BTreeMap<String, String> {
    let mut kdfs = BTreeMap::new();
    for (_, key) in collect_slot_nodes(root, "security.key") {
        if let Some(name) = key.slots.get("name").and_then(text_value) {
            if let Some(kdf) = key.slots.get("kdf").and_then(text_value) {
                kdfs.insert(name.to_string(), kdf.to_string());
            }
        }
    }
    kdfs
}

fn capability_grants(node: &Node) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for (slot, value) in &node.slots {
        if slot != "capabilities" {
            continue;
        }
        match value {
            Value::Map(map) => {
                for (capability, holders) in map {
                    if let Some(list) = text_list(holders) {
                        out.push((capability.clone(), list));
                    }
                }
            }
            Value::Node(map_node) => {
                for (capability, value) in &map_node.slots {
                    if let Some(list) = text_list(value) {
                        out.push((capability.clone(), list));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn collect_capabilities(
    document: &Document,
    options: &SecurityOptions,
) -> BTreeMap<String, Vec<String>> {
    let mut grants = options.capabilities.clone();
    walk_node(&document.root, "document", &mut |node, _| {
        for (capability, holders) in capability_grants(node) {
            let entry = grants.entry(capability).or_default();
            for holder in holders {
                if !entry.contains(&holder) {
                    entry.push(holder);
                }
            }
        }
    });
    grants
}

fn holder_capabilities(
    grants: &BTreeMap<String, Vec<String>>,
    holder: Option<&str>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Some(holder) = holder else {
        return out;
    };
    for (capability, holders) in grants {
        if holders.iter().any(|name| name == holder) {
            out.insert(capability.clone());
        }
    }
    out
}

fn text_value(value: &Value) -> Option<&str> {
    match value {
        Value::Text(text) => Some(text.as_str()),
        _ => None,
    }
}

fn bool_value(value: &Value) -> bool {
    matches!(value, Value::Boolean(true))
}

fn number_value(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => Some(*number),
        _ => None,
    }
}

fn text_list(value: &Value) -> Option<Vec<String>> {
    match value {
        Value::List(items) => {
            let mut out = Vec::new();
            for item in items {
                out.push(text_value(item)?.to_string());
            }
            Some(out)
        }
        Value::Text(text) => Some(
            text.split(',')
                .map(|part| part.trim().trim_matches('"').to_string())
                .filter(|part| !part.is_empty())
                .collect(),
        ),
        _ => None,
    }
}

fn is_content_address(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn describe_value(value: &Value) -> &'static str {
    match value {
        Value::Text(_) => "a text",
        Value::Number(_) => "a number",
        Value::Quantity(_) => "a quantity",
        Value::Boolean(_) => "a boolean",
        Value::Nil => "nil",
        Value::Localized(_) => "a localized value",
        Value::List(_) => "a list",
        Value::Map(_) => "a map",
        Value::Reference(_) => "a reference",
        Value::Expression(_) => "an expression",
        Value::Temporal(temporal) => match temporal.as_ref() {
            crate::algebra::Temporal::Date(_) => "a date",
            crate::algebra::Temporal::Time(_) => "a time",
            crate::algebra::Temporal::DateTime(_) => "a datetime",
            crate::algebra::Temporal::Duration(_) => "a duration",
        },
        Value::Interval(_) => "an interval",
        Value::Version(_) => "a version",
        Value::Formula(_) => "a formula",
        Value::Node(_) => "a node",
    }
}

fn undeclared_key(path: &str, slot: &str, name: &str, span: Option<Span>) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Security-001".to_string(),
        path: path.to_string(),
        slot: Some(slot.to_string()),
        value: Some(name.to_string()),
        message: format!("the key `{name}` is used before it is declared"),
        span,
    }
}

fn inadmissible_algorithm(
    path: &str,
    slot: &str,
    algorithm: &str,
    span: Option<Span>,
) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Security-005".to_string(),
        path: path.to_string(),
        slot: Some(slot.to_string()),
        value: Some(algorithm.to_string()),
        message: format!("the algorithm `{algorithm}` is not admitted by Extension 7"),
        span,
    }
}

// ---------------------------------------------------------------------------
// Content address and instant helpers
// ---------------------------------------------------------------------------

/// The lowercase SHA3-256 hex digest of `data`.
pub fn sha3_hex(data: &[u8]) -> String {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let policy = enprot::crypto::CryptoPolicyDefault {};
        enprot::crypto::hexdigest("sha3-256", data, &policy)
            .unwrap_or_else(|_| hex::encode(sha3_digest(data)))
    }
    #[cfg(target_arch = "wasm32")]
    {
        hex::encode(sha3_digest(data))
    }
}

fn sha3_digest(data: &[u8]) -> Vec<u8> {
    use sha3::{Digest, Sha3_256};
    let mut hasher = Sha3_256::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

/// The content address of a node's content: the SHA3-256 of its text for a
/// single text value, or of its JSON encoding otherwise.
fn content_address(content: &[Value]) -> String {
    if content.len() == 1 {
        if let Value::Text(text) = &content[0] {
            return sha3_hex(text.as_bytes());
        }
    }
    sha3_hex(&content_payload(content))
}

/// Parse an ISO date or RFC 3339 instant to a comparable tuple.
fn parse_instant(text: &str) -> Option<(i32, u32, u32, u32, u32, u32)> {
    let text = text.trim();
    let (date, time) = match text.split_once('T') {
        Some((date, time)) => (date, Some(time.trim_end_matches('Z'))),
        None => (text, None),
    };
    let mut date_parts = date.split('-');
    let year: i32 = date_parts.next()?.parse().ok()?;
    let month: u32 = date_parts.next()?.parse().ok()?;
    let day: u32 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hour, minute, second) = match time {
        Some(time) => {
            let mut parts = time.split(':');
            let hour: u32 = parts.next()?.parse().ok()?;
            let minute: u32 = parts.next()?.parse().ok()?;
            let second_text = parts.next()?;
            let second: u32 = second_text.split('.').next()?.parse().ok()?;
            if parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
                return None;
            }
            (hour, minute, second)
        }
        None => (0, 0, 0),
    };
    Some((year, month, day, hour, minute, second))
}

// ---------------------------------------------------------------------------
// Cryptographic payloads
// ---------------------------------------------------------------------------

fn content_payload(content: &[Value]) -> Vec<u8> {
    let value = Json::Array(content.iter().map(value_to_payload).collect());
    serde_json::to_vec(&value).unwrap_or_default()
}

fn content_from_payload(bytes: &[u8]) -> Result<Vec<Value>, String> {
    let json: Json = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    match json {
        Json::Array(items) => items
            .iter()
            .map(value_from_payload)
            .collect::<Result<Vec<Value>, String>>(),
        _ => Err("the protected payload is not an array of values".to_string()),
    }
}

fn value_to_payload(value: &Value) -> Json {
    match value {
        Value::Text(text) => json!({"t": "text", "v": text}),
        Value::Number(number) => json!({"t": "number", "v": number}),
        Value::Quantity(quantity) => json!({
            "t": "quantity",
            "n": quantity.number,
            "u": quantity.unit,
            "uncertainty": quantity.uncertainty,
            "figures": quantity.significant_figures,
        }),
        Value::Boolean(flag) => json!({"t": "boolean", "v": flag}),
        Value::Nil => json!({"t": "nil"}),
        Value::Localized(map) => json!({"t": "localized", "v": map}),
        Value::List(items) => {
            json!({"t": "list", "v": items.iter().map(value_to_payload).collect::<Vec<_>>()})
        }
        Value::Map(map) => {
            let mut entries = serde_json::Map::new();
            for (key, item) in map {
                entries.insert(key.clone(), value_to_payload(item));
            }
            json!({"t": "map", "v": entries})
        }
        Value::Reference(id) => json!({"t": "reference", "v": id}),
        Value::Expression(expression) => json!({"t": "expression", "v": expression}),
        Value::Temporal(temporal) => json!({"t": "temporal", "v": temporal.render()}),
        Value::Interval(interval) => json!({"t": "interval", "v": interval.render()}),
        Value::Version(version) => {
            json!({"t": "version", "scheme": version.scheme, "v": version.value})
        }
        Value::Formula(formula) => {
            json!({"t": "formula", "surface": formula.surface, "v": formula.text})
        }
        Value::Node(node) => {
            let mut slots = serde_json::Map::new();
            for (key, item) in &node.slots {
                slots.insert(key.clone(), value_to_payload(item));
            }
            json!({
                "t": "node",
                "type": node.type_value,
                "id": node.id,
                "locale": node.locale,
                "slots": slots,
                "content": node.content.iter().map(value_to_payload).collect::<Vec<_>>(),
            })
        }
    }
}

fn value_from_payload(json: &Json) -> Result<Value, String> {
    let object = json
        .as_object()
        .ok_or_else(|| "a payload value is not an object".to_string())?;
    let kind = object
        .get("t")
        .and_then(Json::as_str)
        .ok_or_else(|| "a payload value has no kind".to_string())?;
    match kind {
        "text" => Ok(Value::Text(
            object
                .get("v")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string(),
        )),
        "number" => Ok(Value::Number(
            object.get("v").and_then(Json::as_f64).unwrap_or_default(),
        )),
        "quantity" => {
            let mut quantity = crate::core::Quantity::new(
                object.get("n").and_then(Json::as_f64).unwrap_or_default(),
                object
                    .get("u")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_string(),
            );
            quantity.uncertainty = object.get("uncertainty").and_then(Json::as_f64);
            quantity.significant_figures = object
                .get("figures")
                .and_then(Json::as_u64)
                .map(|value| value as usize);
            Ok(Value::Quantity(quantity))
        }
        "boolean" => Ok(Value::Boolean(
            object.get("v").and_then(Json::as_bool).unwrap_or(false),
        )),
        "nil" => Ok(Value::Nil),
        "localized" => {
            let mut map = BTreeMap::new();
            if let Some(Json::Object(object)) = object.get("v") {
                for (key, value) in object {
                    map.insert(key.clone(), value.as_str().unwrap_or_default().to_string());
                }
            }
            Ok(Value::Localized(map))
        }
        "list" => {
            let items = object
                .get("v")
                .and_then(Json::as_array)
                .ok_or_else(|| "a list payload has no items".to_string())?;
            Ok(Value::List(
                items
                    .iter()
                    .map(value_from_payload)
                    .collect::<Result<Vec<_>, _>>()?,
            ))
        }
        "map" => {
            let mut map = BTreeMap::new();
            if let Some(Json::Object(entries)) = object.get("v") {
                for (key, value) in entries {
                    map.insert(key.clone(), value_from_payload(value)?);
                }
            }
            Ok(Value::Map(map))
        }
        "reference" => Ok(Value::Reference(
            object
                .get("v")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string(),
        )),
        "expression" => Ok(Value::Expression(
            object
                .get("v")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string(),
        )),
        "temporal" => {
            let text = object.get("v").and_then(Json::as_str).unwrap_or_default();
            crate::algebra::temporal::parse_temporal(text)
                .map(|temporal| Value::Temporal(Box::new(temporal)))
                .ok_or_else(|| format!("the temporal payload `{text}` does not parse"))
        }
        "interval" => {
            let text = object.get("v").and_then(Json::as_str).unwrap_or_default();
            crate::algebra::temporal::parse_interval(text)
                .map(|interval| Value::Interval(Box::new(interval)))
                .ok_or_else(|| format!("the interval payload `{text}` does not parse"))
        }
        "version" => {
            let scheme = object
                .get("scheme")
                .and_then(Json::as_str)
                .unwrap_or("semver");
            let value = object.get("v").and_then(Json::as_str).unwrap_or_default();
            crate::algebra::Version::parse(scheme, value)
                .map(|version| Value::Version(Box::new(version)))
                .map_err(|error| format!("the version payload does not parse: {error:?}"))
        }
        "formula" => {
            let surface = object
                .get("surface")
                .and_then(Json::as_str)
                .unwrap_or("asciimath");
            let text = object.get("v").and_then(Json::as_str).unwrap_or_default();
            crate::algebra::Formula::parse(surface, text)
                .map(|formula| Value::Formula(Box::new(formula)))
                .map_err(|error| format!("the formula payload does not parse: {error:?}"))
        }
        "node" => {
            let mut node = Node::new(
                object
                    .get("type")
                    .and_then(Json::as_str)
                    .unwrap_or_default(),
            );
            node.id = object.get("id").and_then(Json::as_str).map(str::to_string);
            node.locale = object
                .get("locale")
                .and_then(Json::as_str)
                .map(str::to_string);
            if let Some(Json::Object(slots)) = object.get("slots") {
                for (key, value) in slots {
                    node.slots.insert(key.clone(), value_from_payload(value)?);
                }
            }
            if let Some(content) = object.get("content").and_then(Json::as_array) {
                for value in content {
                    node.content.push(value_from_payload(value)?);
                }
            }
            Ok(Value::Node(Box::new(node)))
        }
        other => Err(format!("unknown payload value kind `{other}`")),
    }
}

// ---------------------------------------------------------------------------
// Cryptographic backend: native (enprot) and WebAssembly (pure Rust)
// ---------------------------------------------------------------------------

mod crypto_backend {
    use super::*;

    /// The signature algorithms Extension 7 admits.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SigAlg {
        MlDsa,
        Ed25519,
        CompositeEd25519MlDsa,
    }

    impl SigAlg {
        /// The algorithm name `enprot` uses in signer ids and signed bytes.
        pub fn canonical_name(self) -> &'static str {
            match self {
                SigAlg::MlDsa => "mldsa",
                SigAlg::Ed25519 => "ed25519",
                SigAlg::CompositeEd25519MlDsa => "composite-ed25519-mldsa",
            }
        }
    }

    /// The signature algorithm named by a signature prefix or key envelope.
    pub fn sig_alg(name: &str) -> Option<SigAlg> {
        match name.trim().to_ascii_lowercase().as_str() {
            "ml-dsa" | "mldsa" | "ml_dsa" => Some(SigAlg::MlDsa),
            "composite" | "composite-ed25519-ml-dsa" | "composite-ed25519-mldsa" => {
                Some(SigAlg::CompositeEd25519MlDsa)
            }
            _ => None,
        }
    }

    /// The name of the signature field prefix for an algorithm.
    pub fn sig_alg_name(alg: SigAlg) -> &'static str {
        match alg {
            SigAlg::MlDsa => "ml-dsa",
            SigAlg::Ed25519 => "ed25519",
            SigAlg::CompositeEd25519MlDsa => "composite-ed25519-ml-dsa",
        }
    }

    /// The cipher name for a Selagraph algorithm and determinism flag.
    pub fn cipher_name(algorithm: &str, deterministic: bool) -> Option<&'static str> {
        match (algorithm, deterministic) {
            ("aes-256-gcm", false) => Some("aes-256-gcm"),
            ("aes-256-siv", _) => Some("aes-256-siv"),
            ("aes-256-gcm-siv", false) => Some("aes-256-gcm-siv"),
            ("aes-256-gcm-siv", true) => Some("aes-256-gcm-siv-det"),
            ("aes-256-gcm", true) => None,
            _ => None,
        }
    }

    /// The PHC algorithm name of a Selagraph key derivation function.
    pub fn pbkdf_name(kdf: Option<&str>) -> Result<&'static str, String> {
        match kdf.unwrap_or("argon2id") {
            "argon2id" | "argon2" => Ok("argon2"),
            "scrypt" => Ok("scrypt"),
            "pbkdf2" | "pbkdf2-sha256" => Ok("pbkdf2-sha256"),
            "pbkdf2-sha512" => Ok("pbkdf2-sha512"),
            other => Err(format!(
                "the key derivation function `{other}` is not admitted"
            )),
        }
    }

    /// A key resolved for signing or verification: its public form and, for a
    /// secret key, its private form.
    pub struct ResolvedKey {
        pub public: String,
        pub private: Option<String>,
    }

    pub use imp::{
        base64_decode, base64_encode, decrypt_bytes, derived_public_key, encrypt_bytes,
        resolve_key_material, sign, verify,
    };

    /// The SHA3-256 fingerprint of a public key.
    pub fn key_fingerprint(public: &str) -> [u8; 32] {
        let digest = sha3_digest(public.as_bytes());
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        out
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod imp {
        use super::{cipher_name, pbkdf_name, ResolvedKey, SigAlg};
        use std::collections::BTreeMap;

        /// The cryptographic policy of `enprot`.
        fn policy() -> enprot::crypto::CryptoPolicyDefault {
            enprot::crypto::CryptoPolicyDefault {}
        }

        fn to_enprot(alg: SigAlg) -> enprot::pki::SigAlgKind {
            match alg {
                SigAlg::MlDsa => enprot::pki::SigAlgKind::MlDsa,
                SigAlg::Ed25519 => enprot::pki::SigAlgKind::Ed25519,
                SigAlg::CompositeEd25519MlDsa => enprot::pki::SigAlgKind::CompositeEd25519MlDsa,
            }
        }

        fn deterministic_pbkdf(
            kdf: Option<&str>,
            key_name: &str,
            salt_policy: &dyn enprot::crypto::CryptoPolicy,
        ) -> Result<enprot::etree::PBKDFOptions, String> {
            let alg = pbkdf_name(kdf)?.to_string();
            let digest = enprot::crypto::digest("sha3-256", key_name.as_bytes(), salt_policy)
                .map_err(|error| error.to_string())?;
            let mut params = BTreeMap::new();
            match alg.as_str() {
                "argon2" => {
                    params.insert("m".to_string(), 65536);
                    params.insert("t".to_string(), 3);
                    params.insert("p".to_string(), 4);
                }
                "scrypt" => {
                    params.insert("ln".to_string(), 15);
                    params.insert("r".to_string(), 8);
                    params.insert("p".to_string(), 1);
                }
                "pbkdf2-sha256" | "pbkdf2-sha512" => {
                    params.insert("i".to_string(), 100_000);
                }
                _ => {
                    return Err(format!(
                        "the key derivation function `{alg}` is not admitted"
                    ))
                }
            }
            Ok(enprot::etree::PBKDFOptions {
                alg,
                saltlen: 16,
                salt: Some(digest[..16].to_vec()),
                msec: None,
                params: Some(params),
            })
        }

        /// Encrypt bytes with the named algorithm, determinism flag and the
        /// key material; returns the ciphertext and enprot's extfields.
        pub fn encrypt_bytes(
            plaintext: &[u8],
            password: &str,
            key_name: &str,
            algorithm: &str,
            deterministic: bool,
            kdf: Option<&str>,
        ) -> Result<(Vec<u8>, BTreeMap<String, String>), String> {
            let cipher = cipher_name(algorithm, deterministic).ok_or_else(|| {
                format!(
                    "the protection algorithm `{algorithm}` is not admitted or cannot be deterministic"
                )
            })?;
            let default_policy = policy();
            let mut ops = enprot::etree::ParseOps::new(Box::new(policy()))
                .map_err(|error| error.to_string())?;
            let pbkdfopts = if deterministic {
                deterministic_pbkdf(kdf, key_name, &default_policy)?
            } else {
                let mut opts = enprot::etree::PBKDFOptions::new(&default_policy);
                opts.alg = pbkdf_name(kdf)?.to_string();
                opts
            };
            let cipheropts = enprot::etree::CipherOptions {
                alg: cipher.to_string(),
                iv: None,
                compress: false,
            };
            let enprot::etree::CryptoConfig {
                policy,
                rng,
                pbkdf_cache,
                ..
            } = &mut ops.crypto;
            enprot::prot::encrypt(
                plaintext.to_vec(),
                password,
                rng,
                &pbkdfopts,
                &cipheropts,
                pbkdf_cache,
                &**policy,
            )
            .map_err(|error| error.to_string())
        }

        /// Decrypt bytes with the key material and enprot's extfields.
        pub fn decrypt_bytes(
            ciphertext: &[u8],
            password: &str,
            extfields: &BTreeMap<String, String>,
        ) -> Result<Vec<u8>, String> {
            let mut ops = enprot::etree::ParseOps::new(Box::new(policy()))
                .map_err(|error| error.to_string())?;
            let pbkdf = extfields.get("pbkdf").map(String::as_str);
            let cipher = extfields.get("cipher").map(String::as_str);
            let compress = extfields.get("compress").map(String::as_str);
            let enprot::etree::CryptoConfig {
                policy,
                pbkdf_cache,
                ..
            } = &mut ops.crypto;
            enprot::prot::decrypt(
                ciphertext.to_vec(),
                password,
                pbkdf,
                cipher,
                compress,
                pbkdf_cache,
                &**policy,
            )
            .map_err(|error| error.to_string())
        }

        pub fn base64_encode(data: &[u8]) -> Result<String, String> {
            enprot::utils::base64_encode(data).map_err(|error| error.to_string())
        }

        pub fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
            enprot::utils::base64_decode(text).map_err(|error| error.to_string())
        }

        /// Resolve key material: a PEM private key derives its public key; any
        /// other material is taken as the public key.
        pub fn resolve_key_material(alg: SigAlg, material: &str) -> Result<ResolvedKey, String> {
            if material.contains("PRIVATE KEY") {
                let public = enprot::pki::pubkey_from_priv_pem(to_enprot(alg), material)
                    .map_err(|error| error.to_string())?;
                Ok(ResolvedKey {
                    public,
                    private: Some(material.to_string()),
                })
            } else {
                Ok(ResolvedKey {
                    public: material.to_string(),
                    private: None,
                })
            }
        }

        /// The public key of a private key PEM, tried across the admitted
        /// algorithms.
        pub fn derived_public_key(material: &str) -> Option<String> {
            for alg in [
                SigAlg::MlDsa,
                SigAlg::Ed25519,
                SigAlg::CompositeEd25519MlDsa,
            ] {
                if let Ok(public) = enprot::pki::pubkey_from_priv_pem(to_enprot(alg), material) {
                    return Some(public);
                }
            }
            None
        }

        pub fn sign(
            alg: SigAlg,
            private: &str,
            _public: &str,
            message: &[u8],
        ) -> Result<Vec<u8>, String> {
            let mut ops = enprot::etree::ParseOps::new(Box::new(policy()))
                .map_err(|error| error.to_string())?;
            let rng =
                ops.crypto.rng.as_mut().ok_or_else(|| {
                    "the cryptographic backend has no random generator".to_string()
                })?;
            enprot::pki::sign(to_enprot(alg), private, message, rng)
                .map_err(|error| error.to_string())
        }

        pub fn verify(
            alg: SigAlg,
            public: &str,
            message: &[u8],
            signature: &[u8],
        ) -> Result<bool, String> {
            enprot::pki::verify(to_enprot(alg), public, message, signature)
                .map_err(|error| error.to_string())
        }
    }

    #[cfg(target_arch = "wasm32")]
    mod imp {
        pub use crate::security::wasm_backend::*;
    }
}

// ---------------------------------------------------------------------------
// Protection pipeline (shared by the native and WebAssembly backends)
// ---------------------------------------------------------------------------

mod pipeline {
    use super::crypto_backend;
    use super::crypto_backend::{
        base64_decode, base64_encode, decrypt_bytes, encrypt_bytes, resolve_key_material, sig_alg,
        sig_alg_name, SigAlg,
    };
    use super::*;

    fn prot_spec(node: &Node) -> Option<&Node> {
        node.slots
            .get("security.protected")
            .and_then(|value| match value {
                Value::Node(child) => Some(child.as_ref()),
                _ => None,
            })
    }

    fn protected_algorithm(spec: &Node) -> String {
        spec.slots
            .get("algorithm")
            .and_then(text_value)
            .unwrap_or("aes-256-gcm")
            .to_string()
    }

    fn protected_deterministic(spec: &Node) -> bool {
        spec.slots
            .get("deterministic")
            .map(bool_value)
            .unwrap_or(false)
    }

    fn protected_recipients(spec: &Node) -> Vec<String> {
        spec.slots
            .get("recipients")
            .and_then(text_list)
            .unwrap_or_default()
    }

    fn protected_payload_flag(spec: &Node) -> bool {
        spec.slots.get("protected").map(bool_value).unwrap_or(false)
    }

    fn extfields_value(extfields: &BTreeMap<String, String>) -> Value {
        Value::Map(
            extfields
                .iter()
                .map(|(key, value)| (key.clone(), Value::Text(value.clone())))
                .collect(),
        )
    }

    fn extfields_from_node(spec: &Node) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        if let Some(Value::Map(map)) = spec.slots.get("extfields") {
            for (key, value) in map {
                if let Some(text) = text_value(value) {
                    out.insert(key.clone(), text.to_string());
                }
            }
        }
        out
    }

    fn key_for(spec: &Node, options: &SecurityOptions) -> Option<(String, String)> {
        if let Some(name) = spec.slots.get("key").and_then(text_value) {
            if let Some(material) = options.keys.get(name) {
                return Some((name.to_string(), material.clone()));
            }
        }
        for recipient in protected_recipients(spec) {
            if let Some(material) = options.keys.get(&recipient) {
                return Some((recipient, material.clone()));
            }
        }
        None
    }

    fn is_encrypted(spec: &Node, node: &Node) -> bool {
        protected_payload_flag(spec)
            && matches!(node.content.first(), Some(Value::Text(_)))
            && node.content.len() == 1
    }

    /// Protect one node's content with `enprot`: the content becomes an
    /// authenticated ciphertext, the protected declaration records the
    /// enprot extfields and key name.
    fn protect_node_content(
        node: &mut Node,
        path: &str,
        options: &SecurityOptions,
        key_kdfs: &BTreeMap<String, String>,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let Some(spec) = prot_spec(node).cloned() else {
            return;
        };
        if is_encrypted(&spec, node) {
            return;
        }
        let algorithm = protected_algorithm(&spec);
        let deterministic = protected_deterministic(&spec);
        if !CONTENT_ALGORITHMS.contains(&algorithm.as_str()) {
            diagnostics.push(inadmissible_algorithm(
                path,
                "security.protected.algorithm",
                &algorithm,
                spec.slot_span("algorithm"),
            ));
            return;
        }
        if deterministic && !SYNTHETIC_IV_ALGORITHMS.contains(&algorithm.as_str()) {
            diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                code: "SG-Security-002".to_string(),
                path: path.to_string(),
                slot: Some("deterministic".to_string()),
                value: Some(algorithm.clone()),
                message: format!(
                    "a deterministic protection names `{algorithm}`, which is not a synthetic-IV algorithm"
                ),
                span: spec.slot_span("deterministic"),
            });
            return;
        }
        let Some((key_name, password)) = key_for(&spec, options) else {
            diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                code: "SG-Security-011".to_string(),
                path: path.to_string(),
                slot: Some("recipients".to_string()),
                value: None,
                message: format!(
                    "no key material for the protection at `{path}`: supply a key option for a recipient"
                ),
                span: spec.span,
            });
            return;
        };
        let kdf = key_kdfs.get(&key_name).map(String::as_str);
        let payload = content_payload(&node.content);
        match encrypt_bytes(
            &payload,
            &password,
            &key_name,
            &algorithm,
            deterministic,
            kdf,
        ) {
            Ok((ciphertext, extfields)) => {
                let encoded = match base64_encode(&ciphertext) {
                    Ok(encoded) => encoded,
                    Err(error) => {
                        diagnostics.push(Diagnostic {
                            constraint: None,
                            suggestion: None,
                            code: "SG-Security-011".to_string(),
                            path: path.to_string(),
                            slot: Some("security.protected".to_string()),
                            value: None,
                            message: format!("the protection of `{path}` failed: {error}"),
                            span: spec.span,
                        });
                        return;
                    }
                };
                let mut updated = spec;
                updated
                    .slots
                    .insert("protected".to_string(), Value::Boolean(true));
                updated
                    .slots
                    .insert("key".to_string(), Value::Text(key_name));
                updated
                    .slots
                    .insert("extfields".to_string(), extfields_value(&extfields));
                node.slots.insert(
                    "security.protected".to_string(),
                    Value::Node(Box::new(updated)),
                );
                node.content = vec![Value::Text(encoded)];
                node.content_spans = vec![None];
            }
            Err(error) => diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Security-011".to_string(),
                path: path.to_string(),
                slot: Some("security.protected".to_string()),
                value: Some(algorithm),
                message: format!("the protection of `{path}` failed: {error}"),
                span: spec.span,
            }),
        }
    }

    /// Apply muting and stored-content handling to a node.
    fn process_stored_and_muted(
        node: &mut Node,
        path: &str,
        options: &SecurityOptions,
        diagnostics: &mut Vec<Diagnostic>,
        muted: &mut BTreeMap<String, String>,
    ) {
        let muted_flag = node
            .slots
            .get("security")
            .and_then(|value| match value {
                Value::Map(map) => map.get("muted").map(bool_value),
                _ => None,
            })
            .unwrap_or(false)
            || node
                .slots
                .get("security.muted")
                .map(bool_value)
                .unwrap_or(false);
        let stored_spec = node
            .slots
            .get("security.stored")
            .and_then(|value| match value {
                Value::Node(child) => Some(child.as_ref()),
                _ => None,
            })
            .cloned();
        let stored_muted = stored_spec
            .as_ref()
            .and_then(|spec| spec.slots.get("muted"))
            .map(bool_value)
            .unwrap_or(false);
        if !muted_flag && !stored_muted {
            if let Some(spec) = stored_spec.as_ref() {
                if let Some(address) = spec.slots.get("address").and_then(text_value) {
                    if !node.content.is_empty() && is_content_address(address) {
                        let actual = content_address(&node.content);
                        if actual != address {
                            diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                                code: "SG-Security-003".to_string(),
                                path: path.to_string(),
                                slot: Some("security.stored.address".to_string()),
                                value: Some(address.to_string()),
                                message: format!(
                                    "the content address `{address}` does not match the content it names (`{actual}`)"
                                ),
                                span: spec.slot_span("address"),
                            });
                        }
                    } else if node.content.is_empty() {
                        match options.store.load(address) {
                            Ok(bytes) => {
                                if let Ok(content) = content_from_payload(&bytes) {
                                    node.content = content;
                                }
                            }
                            Err(error) => diagnostics.push(Diagnostic {
                                constraint: None,
                                suggestion: None,
                                code: "SG-Security-003".to_string(),
                                path: path.to_string(),
                                slot: Some("security.stored.address".to_string()),
                                value: Some(address.to_string()),
                                message: format!(
                                    "the content at `{address}` could not be retrieved: {error}"
                                ),
                                span: spec.slot_span("address"),
                            }),
                        }
                    }
                }
            }
            return;
        }
        if node.content.is_empty() {
            if let Some(spec) = stored_spec {
                if let Some(address) = spec.slots.get("address").and_then(text_value) {
                    muted.insert(path.to_string(), address.to_string());
                }
            }
            return;
        }
        let blob = content_payload(&node.content);
        match options.store.save(&blob) {
            Ok(address) => {
                let mut spec = stored_spec.unwrap_or_else(|| Node::new("security.stored"));
                spec.slots
                    .insert("algorithm".to_string(), Value::Text("sha3-256".to_string()));
                spec.slots
                    .insert("address".to_string(), Value::Text(address.clone()));
                spec.slots.insert("muted".to_string(), Value::Boolean(true));
                node.slots
                    .insert("security.stored".to_string(), Value::Node(Box::new(spec)));
                node.content.clear();
                node.content_spans.clear();
                muted.insert(path.to_string(), address);
            }
            Err(error) => diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Security-011".to_string(),
                path: path.to_string(),
                slot: Some("security.stored".to_string()),
                value: None,
                message: format!("the muted content of `{path}` could not be stored: {error}"),
                span: node.span,
            }),
        }
    }

    /// Strip the chain anchors from a graph before hashing its payload.
    fn strip_anchors(node: &Node) -> Node {
        let mut stripped = node.clone();
        stripped
            .slots
            .retain(|key, _| !key.starts_with("security.chain-anchor"));
        stripped.slots = stripped
            .slots
            .into_iter()
            .map(|(key, value)| (key, strip_anchors_value(value)))
            .collect();
        stripped.content = stripped
            .content
            .into_iter()
            .map(strip_anchors_value)
            .collect();
        stripped
    }

    fn strip_anchors_value(value: Value) -> Value {
        match value {
            Value::Node(child) => Value::Node(Box::new(strip_anchors(&child))),
            Value::List(items) => Value::List(items.into_iter().map(strip_anchors_value).collect()),
            Value::Map(map) => Value::Map(
                map.into_iter()
                    .map(|(key, item)| (key, strip_anchors_value(item)))
                    .collect(),
            ),
            other => other,
        }
    }

    /// The payload hash of the document state: the SHA3-256 of the canonical
    /// serialization of the graph without its chain anchors.
    fn document_payload_hash(document: &Document) -> String {
        let mut stripped = document.clone();
        stripped.root = strip_anchors(&document.root);
        let canonical = canonical::canonical(&stripped);
        format!("sha3-256:{}", sha3_hex(canonical.as_bytes()))
    }

    fn payload_hash_slot(hash: &str) -> String {
        hash.trim_start_matches("sha3-256:").to_string()
    }

    fn anchor_spec_nodes(document: &Document) -> Vec<(String, Node)> {
        collect_slot_nodes(&document.root, "security.chain-anchor")
    }

    fn anchor_id(child: &Node) -> Option<String> {
        child.id.clone().or_else(|| {
            child
                .slots
                .get("id")
                .and_then(text_value)
                .map(str::to_string)
        })
    }

    fn anchor_parents(child: &Node) -> Vec<String> {
        child
            .slots
            .get("parents")
            .and_then(text_list)
            .unwrap_or_default()
    }

    fn key_material_for_signer<'a>(signer: &str, options: &'a SecurityOptions) -> Option<&'a str> {
        options.keys.get(signer).map(String::as_str)
    }

    fn resolve_signer(
        child: &Node,
        options: &SecurityOptions,
        signature_alg: Option<&str>,
    ) -> Result<(String, SigAlg, String, Option<String>), String> {
        let signer = child
            .slots
            .get("signer")
            .and_then(text_value)
            .ok_or_else(|| "the anchor names no signer".to_string())?;
        let material = key_material_for_signer(signer, options)
            .ok_or_else(|| format!("no key material for the signer `{signer}`"))?;
        let alg = match signature_alg {
            Some(name) => sig_alg(name)
                .ok_or_else(|| format!("the signature algorithm `{name}` is not admitted"))?,
            None => SigAlg::MlDsa,
        };
        let resolved = resolve_key_material(alg, material)?;
        Ok((signer.to_string(), alg, resolved.public, resolved.private))
    }

    /// Parse a 32-byte hash from its lowercase hex form.
    fn parse_hash32(text: &str) -> Result<[u8; 32], String> {
        let bytes = hex::decode(text).map_err(|error| error.to_string())?;
        if bytes.len() != 32 {
            return Err(format!(
                "the hash must be 32 bytes (64 hex chars), got {} bytes",
                bytes.len()
            ));
        }
        let mut out = [0u8; 32];
        out.copy_from_slice(&bytes);
        Ok(out)
    }

    fn parse_payload_hash(child: &Node) -> Result<[u8; 32], String> {
        let text = child
            .slots
            .get("payload-hash")
            .and_then(text_value)
            .ok_or_else(|| "the anchor names no payload hash".to_string())?;
        parse_hash32(&payload_hash_slot(text))
    }

    fn parse_signature(child: &Node) -> Result<(SigAlg, Vec<u8>), String> {
        let text = child
            .slots
            .get("signature")
            .and_then(text_value)
            .ok_or_else(|| "the anchor carries no signature".to_string())?;
        let (alg_name, signature) = text
            .split_once(':')
            .ok_or_else(|| "the signature has no algorithm prefix".to_string())?;
        let alg = sig_alg(alg_name)
            .ok_or_else(|| format!("the signature algorithm `{alg_name}` is not admitted"))?;
        let bytes = hex::decode(signature.trim())
            .map_err(|_| "the signature is not hexadecimal".to_string())?;
        Ok((alg, bytes))
    }

    /// The canonical signer id of `enprot`'s chain anchors: `<algorithm>:<sha3-256 hex of the public key>`.
    fn anchor_signer_id(alg: SigAlg, public: &str) -> String {
        format!(
            "{}:{}",
            alg.canonical_name(),
            hex::encode(crypto_backend::key_fingerprint(public))
        )
    }

    /// The bytes a chain anchor signature commits to: the parent anchor
    /// hashes, the signer id, the timestamp and the payload hash.
    fn anchor_signing_bytes(
        parents: &[[u8; 32]],
        signer_id: &str,
        timestamp: Option<&str>,
        payload_hash: &[u8; 32],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        for parent in parents {
            out.extend_from_slice(parent);
        }
        out.extend_from_slice(signer_id.as_bytes());
        if let Some(timestamp) = timestamp {
            out.extend_from_slice(timestamp.as_bytes());
        }
        out.extend_from_slice(payload_hash);
        out
    }

    /// The anchor's DAG identity: SHA3-256 over its signing bytes and its
    /// (unsigned) mutations description.
    fn anchor_hash_from_signing(signing: &[u8], mutations: &str) -> [u8; 32] {
        let mut bytes = signing.to_vec();
        bytes.extend_from_slice(mutations.as_bytes());
        let digest = sha3_digest(&bytes);
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        out
    }

    fn parent_hashes_of(
        child: &Node,
        parents: &BTreeMap<String, [u8; 32]>,
    ) -> Result<Vec<[u8; 32]>, String> {
        let mut out = Vec::new();
        for parent in anchor_parents(child) {
            let hash = parents
                .get(&parent)
                .ok_or_else(|| format!("the parent anchor `{parent}` is not in the document"))?;
            out.push(*hash);
        }
        Ok(out)
    }

    fn topological_anchors(anchors: &[(String, Node)]) -> Result<Vec<(String, Node)>, String> {
        let by_id: BTreeMap<String, (String, Node)> = anchors
            .iter()
            .filter_map(|(path, node)| anchor_id(node).map(|id| (id, (path.clone(), node.clone()))))
            .collect();
        let mut order = Vec::new();
        let mut visiting = BTreeSet::new();
        let mut visited = BTreeSet::new();
        fn visit(
            id: &str,
            by_id: &BTreeMap<String, (String, Node)>,
            visiting: &mut BTreeSet<String>,
            visited: &mut BTreeSet<String>,
            order: &mut Vec<(String, Node)>,
        ) -> Result<(), String> {
            if visited.contains(id) {
                return Ok(());
            }
            if !visiting.insert(id.to_string()) {
                return Err(format!("the chain anchor `{id}` is part of a cycle"));
            }
            let Some((_path, node)) = by_id.get(id) else {
                return Err(format!("the anchor `{id}` is not declared"));
            };
            for parent in anchor_parents(node) {
                visit(&parent, by_id, visiting, visited, order)?;
            }
            visiting.remove(id);
            visited.insert(id.to_string());
            order.push(by_id[id].clone());
            Ok(())
        }
        for id in by_id.keys().cloned().collect::<Vec<_>>() {
            visit(&id, &by_id, &mut visiting, &mut visited, &mut order)?;
        }
        Ok(order)
    }

    fn set_anchor_field(node: &mut Node, field: &str, text: String) {
        node.slots.insert(field.to_string(), Value::Text(text));
    }

    fn update_anchor_nodes<F>(node: &mut Node, mut update: F)
    where
        F: FnMut(&mut Node),
    {
        if let Some(value) = node.slots.get_mut("security.chain-anchor") {
            match value {
                Value::Node(child) => update(child),
                Value::List(items) => {
                    for item in items {
                        if let Value::Node(child) = item {
                            update(child);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Sign the chain anchors of a protected document and write their payload
    /// hashes and signatures.
    fn sign_anchors(
        document: &mut Document,
        options: &SecurityOptions,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vec<AnchorStatus> {
        let anchors = anchor_spec_nodes(document);
        if anchors.is_empty() {
            return Vec::new();
        }
        let payload_hash_text = document_payload_hash(document);
        let payload_hash = match parse_hash32(&payload_hash_slot(&payload_hash_text)) {
            Ok(hash) => hash,
            Err(error) => {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Security-007".to_string(),
                    path: "document".to_string(),
                    slot: Some("security.chain-anchor".to_string()),
                    value: None,
                    message: format!("the payload hash could not be computed: {error}"),
                    span: None,
                });
                return Vec::new();
            }
        };
        let order = match topological_anchors(&anchors) {
            Ok(order) => order,
            Err(error) => {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Security-007".to_string(),
                    path: "document".to_string(),
                    slot: Some("security.chain-anchor".to_string()),
                    value: None,
                    message: error,
                    span: None,
                });
                return Vec::new();
            }
        };
        let mut parent_hashes: BTreeMap<String, [u8; 32]> = BTreeMap::new();
        let mut signed: BTreeMap<String, String> = BTreeMap::new();
        let mut statuses = Vec::new();
        for (path, child) in &order {
            let id = anchor_id(child).unwrap_or_default();
            let signature_text = child.slots.get("signature").and_then(text_value);
            let signature_alg =
                signature_text.and_then(|text| text.split_once(':').map(|(alg, _)| alg));
            let (_signer, alg, pub_pem, priv_pem) =
                match resolve_signer(child, options, signature_alg) {
                    Ok(value) => value,
                    Err(error) => {
                        diagnostics.push(Diagnostic {
                            constraint: None,
                            suggestion: None,
                            code: "SG-Security-007".to_string(),
                            path: path.clone(),
                            slot: Some("signer".to_string()),
                            value: Some(id.clone()),
                            message: error,
                            span: child.slot_span("signer"),
                        });
                        statuses.push(AnchorStatus {
                            id,
                            path: path.clone(),
                            ok: false,
                            reason: None,
                        });
                        continue;
                    }
                };
            let Some(priv_pem) = priv_pem else {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Security-007".to_string(),
                    path: path.clone(),
                    slot: Some("signer".to_string()),
                    value: Some(id.clone()),
                    message: "signing a chain anchor needs a private key".to_string(),
                    span: child.slot_span("signer"),
                });
                statuses.push(AnchorStatus {
                    id,
                    path: path.clone(),
                    ok: false,
                    reason: None,
                });
                continue;
            };
            let parent_hashes_for_child = match parent_hashes_of(child, &parent_hashes) {
                Ok(hashes) => hashes,
                Err(error) => {
                    diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-007".to_string(),
                        path: path.clone(),
                        slot: Some("security.chain-anchor".to_string()),
                        value: Some(id.clone()),
                        message: error,
                        span: child.span,
                    });
                    statuses.push(AnchorStatus {
                        id,
                        path: path.clone(),
                        ok: false,
                        reason: None,
                    });
                    continue;
                }
            };
            let timestamp = child.slots.get("timestamp").and_then(text_value);
            let signer_id = anchor_signer_id(alg, &pub_pem);
            let signing_bytes = anchor_signing_bytes(
                &parent_hashes_for_child,
                &signer_id,
                timestamp,
                &payload_hash,
            );
            match crypto_backend::sign(alg, &priv_pem, &pub_pem, &signing_bytes) {
                Ok(signature_bytes) => {
                    let hash = anchor_hash_from_signing(&signing_bytes, "selagraph");
                    parent_hashes.insert(id.clone(), hash);
                    let signature =
                        format!("{}:{}", sig_alg_name(alg), hex::encode(&signature_bytes));
                    signed.insert(id.clone(), signature);
                    statuses.push(AnchorStatus {
                        id,
                        path: path.clone(),
                        ok: true,
                        reason: None,
                    });
                }
                Err(error) => {
                    diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-007".to_string(),
                        path: path.clone(),
                        slot: Some("signature".to_string()),
                        value: Some(id.clone()),
                        message: format!("the chain anchor could not be signed: {error}"),
                        span: child.slot_span("signature"),
                    });
                    statuses.push(AnchorStatus {
                        id,
                        path: path.clone(),
                        ok: false,
                        reason: None,
                    });
                }
            }
        }
        fn write_anchor_fields(
            node: &mut Node,
            payload_hash: &str,
            signed: &BTreeMap<String, String>,
        ) {
            update_anchor_nodes(node, |child| {
                if let Some(id) = anchor_id(child) {
                    set_anchor_field(child, "payload-hash", payload_hash.to_string());
                    if let Some(signature) = signed.get(&id) {
                        set_anchor_field(child, "signature", signature.clone());
                    }
                }
            });
            for value in node.slots.values_mut() {
                write_anchor_fields_value(value, payload_hash, signed);
            }
            for value in &mut node.content {
                write_anchor_fields_value(value, payload_hash, signed);
            }
        }
        fn write_anchor_fields_value(
            value: &mut Value,
            payload_hash: &str,
            signed: &BTreeMap<String, String>,
        ) {
            match value {
                Value::Node(child) => write_anchor_fields(child, payload_hash, signed),
                Value::List(items) => {
                    for item in items {
                        write_anchor_fields_value(item, payload_hash, signed);
                    }
                }
                Value::Map(map) => {
                    for item in map.values_mut() {
                        write_anchor_fields_value(item, payload_hash, signed);
                    }
                }
                _ => {}
            }
        }
        write_anchor_fields(&mut document.root, &payload_hash_text, &signed);
        statuses
    }

    /// Run the protection pipeline: validate, encrypt protected content,
    /// mute muted content into the content store, and sign chain anchors.
    pub fn protect(
        document: &Document,
        options: &SecurityOptions,
    ) -> Result<ProtectionResult, Vec<Diagnostic>> {
        let mut diagnostics = validate(document, options);
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        let classifications = classify(document).levels;
        let mut transformed = document.clone();
        let mut protected = Vec::new();
        let mut muted = BTreeMap::new();
        let mut key_kdfs = collect_key_kdfs(&document.root);
        transformed.root = protect_node(
            transformed.root,
            "document",
            options,
            &mut key_kdfs,
            &mut diagnostics,
            &mut protected,
            &mut muted,
        );
        let anchors = if diagnostics.is_empty() {
            sign_anchors(&mut transformed, options, &mut diagnostics)
        } else {
            Vec::new()
        };
        if diagnostics.is_empty() {
            Ok(ProtectionResult {
                document: transformed,
                classifications,
                anchors,
                muted,
                protected,
            })
        } else {
            Err(diagnostics)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn protect_node(
        mut node: Node,
        path: &str,
        options: &SecurityOptions,
        key_kdfs: &mut BTreeMap<String, String>,
        diagnostics: &mut Vec<Diagnostic>,
        protected: &mut Vec<String>,
        muted: &mut BTreeMap<String, String>,
    ) -> Node {
        for (slot, value) in node.slots.iter_mut() {
            let base = format!("{path}.{slot}");
            let child = std::mem::replace(value, Value::Nil);
            *value = protect_value(
                child,
                &base,
                false,
                options,
                key_kdfs,
                diagnostics,
                protected,
                muted,
            );
        }
        for value in node.content.iter_mut() {
            let child = std::mem::replace(value, Value::Nil);
            *value = protect_value(
                child,
                path,
                true,
                options,
                key_kdfs,
                diagnostics,
                protected,
                muted,
            );
        }
        if prot_spec(&node).is_some() {
            protect_node_content(&mut node, path, options, key_kdfs, diagnostics);
            if prot_spec(&node)
                .map(protected_payload_flag)
                .unwrap_or(false)
            {
                protected.push(path.to_string());
            }
        }
        process_stored_and_muted(&mut node, path, options, diagnostics, muted);
        node
    }

    #[allow(clippy::too_many_arguments)]
    fn protect_value(
        value: Value,
        base: &str,
        in_content: bool,
        options: &SecurityOptions,
        key_kdfs: &mut BTreeMap<String, String>,
        diagnostics: &mut Vec<Diagnostic>,
        protected: &mut Vec<String>,
        muted: &mut BTreeMap<String, String>,
    ) -> Value {
        match value {
            Value::Node(child) => {
                let path = if in_content {
                    child_path(base, &child)
                } else {
                    base.to_string()
                };
                Value::Node(Box::new(protect_node(
                    *child,
                    &path,
                    options,
                    key_kdfs,
                    diagnostics,
                    protected,
                    muted,
                )))
            }
            Value::List(items) => Value::List(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| {
                        protect_value(
                            item,
                            &format!("{base}[{index}]"),
                            in_content,
                            options,
                            key_kdfs,
                            diagnostics,
                            protected,
                            muted,
                        )
                    })
                    .collect(),
            ),
            Value::Map(map) => Value::Map(
                map.into_iter()
                    .map(|(key, item)| {
                        (
                            key.clone(),
                            protect_value(
                                item,
                                &format!("{base}.{key}"),
                                in_content,
                                options,
                                key_kdfs,
                                diagnostics,
                                protected,
                                muted,
                            ),
                        )
                    })
                    .collect(),
            ),
            other => other,
        }
    }

    /// Apply a materialization view: `full` decrypts content for a holder of
    /// the required capabilities, `protected` keeps ciphertext (encrypting
    /// authored protected content), `sanitized` removes protected content.
    pub fn materialize_view(
        document: &Document,
        view: View,
        options: &SecurityOptions,
    ) -> Result<Document, Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        let mut transformed = document.clone();
        let grants = collect_capabilities(document, options);
        let holder_caps = holder_capabilities(&grants, options.holder.as_deref());
        let mut state = ViewState {
            view,
            options,
            diagnostics: &mut diagnostics,
            holder_caps: &holder_caps,
            key_kdfs: collect_key_kdfs(&document.root),
            policy_rules: collect_policy_rules(&document.root),
        };
        transformed.root = apply_view(transformed.root, "document", &mut state);
        if diagnostics.is_empty() {
            Ok(transformed)
        } else {
            Err(diagnostics)
        }
    }

    struct ViewState<'a> {
        view: View,
        options: &'a SecurityOptions,
        diagnostics: &'a mut Vec<Diagnostic>,
        holder_caps: &'a BTreeSet<String>,
        key_kdfs: BTreeMap<String, String>,
        policy_rules: Vec<PolicyRule>,
    }

    fn apply_view(mut node: Node, path: &str, state: &mut ViewState<'_>) -> Node {
        for (slot, value) in node.slots.iter_mut() {
            let base = format!("{path}.{slot}");
            let child = std::mem::replace(value, Value::Nil);
            *value = apply_view_value(child, &base, false, state);
        }
        for value in node.content.iter_mut() {
            let child = std::mem::replace(value, Value::Nil);
            *value = apply_view_value(child, path, true, state);
        }
        if prot_spec(&node).is_some() {
            apply_view_protected(&mut node, path, state);
        }
        remove_muted_content(&mut node, path);
        node
    }

    fn apply_view_value(
        value: Value,
        base: &str,
        in_content: bool,
        state: &mut ViewState<'_>,
    ) -> Value {
        match value {
            Value::Node(child) => {
                let path = if in_content {
                    child_path(base, &child)
                } else {
                    base.to_string()
                };
                Value::Node(Box::new(apply_view(*child, &path, state)))
            }
            Value::List(items) => Value::List(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| {
                        apply_view_value(item, &format!("{base}[{index}]"), in_content, state)
                    })
                    .collect(),
            ),
            Value::Map(map) => Value::Map(
                map.into_iter()
                    .map(|(key, item)| {
                        (
                            key.clone(),
                            apply_view_value(item, &format!("{base}.{key}"), in_content, state),
                        )
                    })
                    .collect(),
            ),
            other => other,
        }
    }

    fn declassify_instant(node: &Node, spec: &Node) -> Option<(i32, u32, u32, u32, u32, u32)> {
        let from_declaration = |key: &str, holder: &Node| match holder.slots.get(key) {
            Some(Value::Node(child)) => child
                .slots
                .get("time")
                .and_then(text_value)
                .and_then(parse_instant),
            _ => None,
        };
        from_declaration("declassify-at", spec)
            .or_else(|| from_declaration("security.declassify-at", node))
            .or_else(|| from_declaration("security.declassify-at", spec))
    }

    fn declassified_node(node: &Node, options: &SecurityOptions) -> bool {
        let Some(spec) = prot_spec(node) else {
            return false;
        };
        let instant = declassify_instant(node, spec);
        match (instant, options.now.as_deref().and_then(parse_instant)) {
            (Some(declared), Some(now)) => now >= declared,
            _ => false,
        }
    }

    fn has_read_capability(state: &ViewState<'_>) -> bool {
        state.holder_caps.contains("reader") || state.holder_caps.contains("decryptor")
    }

    fn policy_requires_capability(
        rules: &[PolicyRule],
        node: &Node,
        state: &ViewState<'_>,
    ) -> bool {
        let temp = Document {
            root: node.clone(),
            vocabulary: crate::lml::Vocabulary::default(),
        };
        for rule in rules {
            let matches = eval::evaluate_expression(&temp, &rule.when)
                .ok()
                .map(|value| matches!(value, Value::Boolean(true)))
                .unwrap_or(false);
            if !matches {
                continue;
            }
            for (capability, holder) in &rule.requirements {
                let holder_ok = match &state.options.holder {
                    Some(active) => active == holder,
                    None => false,
                };
                if holder_ok && !state.holder_caps.contains(capability) {
                    return true;
                }
            }
        }
        false
    }

    fn apply_view_protected(node: &mut Node, path: &str, state: &mut ViewState<'_>) {
        let Some(spec) = prot_spec(node).cloned() else {
            return;
        };
        match state.view {
            View::Sanitized => {
                node.content.clear();
                node.content_spans.clear();
                if let Some(Value::Node(child)) = node.slots.get_mut("security.protected") {
                    child.slots.remove("protected");
                    child.slots.remove("extfields");
                    child.slots.remove("key");
                    child
                        .slots
                        .insert("view".to_string(), Value::Text("sanitized".to_string()));
                }
            }
            View::Protected => {
                if !is_encrypted(&spec, node) {
                    if node.content.is_empty() {
                        return;
                    }
                    let algorithm = protected_algorithm(&spec);
                    let deterministic = protected_deterministic(&spec);
                    let Some((key_name, password)) = key_for(&spec, state.options) else {
                        state.diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                            code: "SG-Security-011".to_string(),
                            path: path.to_string(),
                            slot: Some("recipients".to_string()),
                            value: None,
                            message: format!(
                                "the protected document at `{path}` names no view and no key is available to protect it"
                            ),
                            span: spec.span,
                        });
                        return;
                    };
                    let payload = content_payload(&node.content);
                    let kdf = state.key_kdfs.get(&key_name).map(String::as_str);
                    match encrypt_bytes(
                        &payload,
                        &password,
                        &key_name,
                        &algorithm,
                        deterministic,
                        kdf,
                    ) {
                        Ok((ciphertext, extfields)) => {
                            if let Ok(encoded) = base64_encode(&ciphertext) {
                                let mut updated = spec;
                                updated
                                    .slots
                                    .insert("protected".to_string(), Value::Boolean(true));
                                updated.slots.insert(
                                    "view".to_string(),
                                    Value::Text("protected".to_string()),
                                );
                                updated
                                    .slots
                                    .insert("key".to_string(), Value::Text(key_name));
                                updated
                                    .slots
                                    .insert("extfields".to_string(), extfields_value(&extfields));
                                node.slots.insert(
                                    "security.protected".to_string(),
                                    Value::Node(Box::new(updated)),
                                );
                                node.content = vec![Value::Text(encoded)];
                                node.content_spans = vec![None];
                            }
                        }
                        Err(error) => state.diagnostics.push(Diagnostic {
                            constraint: None,
                            suggestion: None,
                            code: "SG-Security-011".to_string(),
                            path: path.to_string(),
                            slot: Some("security.protected".to_string()),
                            value: Some(algorithm),
                            message: format!("the protection of `{path}` failed: {error}"),
                            span: spec.span,
                        }),
                    }
                }
            }
            View::Full => {
                if !is_encrypted(&spec, node) {
                    if node.content.is_empty() {
                        if let Some(Value::Node(child)) = node.slots.get_mut("security.protected") {
                            child
                                .slots
                                .insert("view".to_string(), Value::Text("full".to_string()));
                        }
                        return;
                    }
                    let declassified = declassified_node(node, state.options);
                    if !declassified && !has_read_capability(state) {
                        let code = if declassify_instant(node, &spec).is_some() {
                            "SG-Security-004"
                        } else {
                            "SG-Security-006"
                        };
                        state.diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                            code: code.to_string(),
                            path: path.to_string(),
                            slot: Some("security.protected".to_string()),
                            value: None,
                            message: if code == "SG-Security-004" {
                                format!(
                                    "the declassification of `{path}` applies at or after its declared time"
                                )
                            } else {
                                format!(
                                    "the full view of `{path}` requires a reader or decryptor capability"
                                )
                            },
                            span: spec.span,
                        });
                    } else if policy_requires_capability(&state.policy_rules, node, state) {
                        state.diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                            code: "SG-Security-006".to_string(),
                            path: path.to_string(),
                            slot: Some("security.protected".to_string()),
                            value: None,
                            message: format!(
                                "a policy rule requires a capability for `{path}` that the holder does not have"
                            ),
                            span: spec.span,
                        });
                    } else if let Some(Value::Node(child)) =
                        node.slots.get_mut("security.protected")
                    {
                        child
                            .slots
                            .insert("view".to_string(), Value::Text("full".to_string()));
                    }
                    return;
                }
                let declassified = declassified_node(node, state.options);
                if !declassified && !has_read_capability(state) {
                    let code = if declassify_instant(node, &spec).is_some() {
                        "SG-Security-004"
                    } else {
                        "SG-Security-006"
                    };
                    state.diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                        code: code.to_string(),
                        path: path.to_string(),
                        slot: Some("security.protected".to_string()),
                        value: None,
                        message: if code == "SG-Security-004" {
                            format!(
                                "the declassification of `{path}` applies at or after its declared time"
                            )
                        } else {
                            format!(
                                "the full view of `{path}` requires a reader or decryptor capability"
                            )
                        },
                        span: spec.span,
                    });
                    return;
                }
                if policy_requires_capability(&state.policy_rules, node, state) {
                    state.diagnostics.push(Diagnostic { constraint: None, suggestion: None,
                        code: "SG-Security-006".to_string(),
                        path: path.to_string(),
                        slot: Some("security.protected".to_string()),
                        value: None,
                        message: format!(
                            "a policy rule requires a capability for `{path}` that the holder does not have"
                        ),
                        span: spec.span,
                    });
                    return;
                }
                let Some((_key_name, password)) = key_for(&spec, state.options) else {
                    state.diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-011".to_string(),
                        path: path.to_string(),
                        slot: Some("security.protected".to_string()),
                        value: None,
                        message: format!("no key material for `{path}`"),
                        span: spec.span,
                    });
                    return;
                };
                let Some(Value::Text(encoded)) = node.content.first() else {
                    return;
                };
                let ciphertext = match base64_decode(encoded) {
                    Ok(ciphertext) => ciphertext,
                    Err(error) => {
                        state.diagnostics.push(Diagnostic {
                            constraint: None,
                            suggestion: None,
                            code: "SG-Security-011".to_string(),
                            path: path.to_string(),
                            slot: Some("security.protected".to_string()),
                            value: None,
                            message: format!("the ciphertext of `{path}` cannot be read: {error}"),
                            span: spec.span,
                        });
                        return;
                    }
                };
                let extfields = extfields_from_node(&spec);
                match decrypt_bytes(&ciphertext, &password, &extfields) {
                    Ok(payload) => match content_from_payload(&payload) {
                        Ok(content) => {
                            node.content = content;
                            node.content_spans = vec![None; node.content.len()];
                            if let Some(Value::Node(child)) =
                                node.slots.get_mut("security.protected")
                            {
                                child.slots.remove("protected");
                                child.slots.remove("extfields");
                                child.slots.remove("key");
                                child
                                    .slots
                                    .insert("view".to_string(), Value::Text("full".to_string()));
                            }
                        }
                        Err(error) => state.diagnostics.push(Diagnostic {
                            constraint: None,
                            suggestion: None,
                            code: "SG-Security-011".to_string(),
                            path: path.to_string(),
                            slot: Some("security.protected".to_string()),
                            value: None,
                            message: format!(
                                "the protected payload of `{path}` is malformed: {error}"
                            ),
                            span: spec.span,
                        }),
                    },
                    Err(error) => state.diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-011".to_string(),
                        path: path.to_string(),
                        slot: Some("security.protected".to_string()),
                        value: None,
                        message: format!("the content of `{path}` could not be decrypted: {error}"),
                        span: spec.span,
                    }),
                }
            }
        }
    }

    fn remove_muted_content(node: &mut Node, _path: &str) {
        let muted = node
            .slots
            .get("security")
            .and_then(|value| match value {
                Value::Map(map) => map.get("muted").map(bool_value),
                _ => None,
            })
            .unwrap_or(false)
            || node
                .slots
                .get("security.muted")
                .map(bool_value)
                .unwrap_or(false)
            || node
                .slots
                .get("security.stored")
                .and_then(|value| match value {
                    Value::Node(child) => child.slots.get("muted").map(bool_value),
                    _ => None,
                })
                .unwrap_or(false);
        if muted {
            node.content.clear();
            node.content_spans.clear();
        }
    }

    struct PolicyRule {
        when: String,
        requirements: Vec<(String, String)>,
    }

    fn collect_policy_rules(root: &Node) -> Vec<PolicyRule> {
        let mut rules = Vec::new();
        for (_, policy) in collect_slot_nodes(root, "security.policy") {
            for rule in slot_nodes(&policy, "rule") {
                let Some(when) = rule.slots.get("when").and_then(text_value) else {
                    continue;
                };
                let raw = rule
                    .slots
                    .get("then")
                    .and_then(text_value)
                    .unwrap_or_default();
                let requirements = parse_require(raw);
                rules.push(PolicyRule {
                    when: when.to_string(),
                    requirements,
                });
            }
        }
        rules
    }

    fn parse_require(raw: &str) -> Vec<(String, String)> {
        let Some(rest) = raw.trim().strip_prefix("require") else {
            return Vec::new();
        };
        let rest = rest.trim_start_matches(':').trim();
        let inner = rest
            .strip_prefix('[')
            .and_then(|text| text.strip_suffix(']'))
            .unwrap_or(rest);
        inner
            .split(',')
            .filter_map(|part| {
                let (capability, holder) = part.split_once(':')?;
                Some((capability.trim().to_string(), holder.trim().to_string()))
            })
            .collect()
    }

    /// Verify the chain anchors of a document: parents, signer, payload hash,
    /// signature and monotonic timestamps. A failure is reported at the
    /// failing anchor as `SG-Security-007`.
    pub fn verify_chain(
        document: &Document,
        options: &SecurityOptions,
    ) -> Result<Vec<AnchorStatus>, Vec<Diagnostic>> {
        let anchors = anchor_spec_nodes(document);
        if anchors.is_empty() {
            return Ok(Vec::new());
        }
        let payload_hash_text = document_payload_hash(document);
        let expected_payload = parse_hash32(&payload_hash_slot(&payload_hash_text))
            .map_err(|error| vec![Diagnostic::new("SG-Security-007", error)])?;
        let mut diagnostics = Vec::new();
        let mut statuses = Vec::new();
        let order = match topological_anchors(&anchors) {
            Ok(order) => order,
            Err(error) => {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Security-007".to_string(),
                    path: "document".to_string(),
                    slot: Some("security.chain-anchor".to_string()),
                    value: None,
                    message: error,
                    span: None,
                });
                return Err(diagnostics);
            }
        };
        let mut hashes: BTreeMap<String, [u8; 32]> = BTreeMap::new();
        let mut timestamps: BTreeMap<String, (i32, u32, u32, u32, u32, u32)> = BTreeMap::new();
        for (path, child) in &order {
            let id = anchor_id(child).unwrap_or_default();
            let mut failures: Vec<String> = Vec::new();
            let stored_payload = parse_payload_hash(child);
            match &stored_payload {
                Ok(stored) if *stored != expected_payload => {
                    failures
                        .push("the payload hash does not match the document content".to_string());
                }
                Err(error) => failures.push(error.clone()),
                _ => {}
            }
            let signature = parse_signature(child);
            let signature_text = child.slots.get("signature").and_then(text_value);
            let signature_alg =
                signature_text.and_then(|text| text.split_once(':').map(|(alg, _)| alg));
            let (public_pem, alg) = match resolve_signer(child, options, signature_alg) {
                Ok((_signer, alg, pub_pem, _priv)) => (pub_pem, alg),
                Err(error) => {
                    failures.push(error);
                    (String::new(), SigAlg::MlDsa)
                }
            };
            let mut parent_hashes = Vec::new();
            for parent in anchor_parents(child) {
                match hashes.get(&parent) {
                    Some(hash) => parent_hashes.push(*hash),
                    None => failures.push(format!(
                        "the parent anchor `{parent}` is not in the document"
                    )),
                }
                let child_ts = child
                    .slots
                    .get("timestamp")
                    .and_then(text_value)
                    .and_then(parse_instant);
                let parent_ts = timestamps.get(&parent).copied();
                if let (Some(child_ts), Some(parent_ts)) = (child_ts, parent_ts) {
                    if child_ts < parent_ts {
                        failures.push(format!(
                            "the timestamp is earlier than the parent anchor `{parent}`'s timestamp"
                        ));
                    }
                }
            }
            if let (Ok((_sig_alg, sig_bytes)), Ok(payload)) = (signature, stored_payload) {
                if !public_pem.is_empty() {
                    let signer_id = anchor_signer_id(alg, &public_pem);
                    let timestamp = child.slots.get("timestamp").and_then(text_value);
                    let signing_bytes =
                        anchor_signing_bytes(&parent_hashes, &signer_id, timestamp, &payload);
                    let hash = anchor_hash_from_signing(&signing_bytes, "selagraph");
                    hashes.insert(id.clone(), hash);
                    match crypto_backend::verify(alg, &public_pem, &signing_bytes, &sig_bytes) {
                        Ok(true) => {}
                        Ok(false) => failures.push("the signature does not verify".to_string()),
                        Err(error) => {
                            failures.push(format!("the signature does not verify: {error}"))
                        }
                    }
                }
            }
            if let Some(timestamp) = child
                .slots
                .get("timestamp")
                .and_then(text_value)
                .and_then(parse_instant)
            {
                timestamps.insert(id.clone(), timestamp);
            }
            if failures.is_empty() {
                statuses.push(AnchorStatus {
                    id,
                    path: path.clone(),
                    ok: true,
                    reason: None,
                });
            } else {
                for failure in failures {
                    diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-007".to_string(),
                        path: path.clone(),
                        slot: Some("security.chain-anchor".to_string()),
                        value: Some(id.clone()),
                        message: format!("the chain anchor `{id}` fails verification: {failure}"),
                        span: child.span,
                    });
                }
                statuses.push(AnchorStatus {
                    id,
                    path: path.clone(),
                    ok: false,
                    reason: None,
                });
            }
        }
        if diagnostics.is_empty() {
            Ok(statuses)
        } else {
            Err(diagnostics)
        }
    }

    /// Merge a protected document through Extension 10's three-way merge. A
    /// conflict inside protected content records both sides as ciphertext.
    pub fn merge_protected(
        base: &Document,
        ours: &Document,
        theirs: &Document,
        policy: Option<crate::change::MergePolicy>,
        options: &SecurityOptions,
    ) -> Result<ProtectedMergeResult, Vec<Diagnostic>> {
        let mut result = crate::change::merge(base, ours, theirs, policy);
        let mut diagnostics = Vec::new();
        let mut updated_conflicts = Vec::new();
        for conflict in &result.conflicts {
            let mut updated = conflict.clone();
            if let Some(node) = find_target_node(&result.document.root, &conflict.target)
                .or_else(|| find_target_node(&ours.root, &conflict.target))
                .or_else(|| find_target_node(&theirs.root, &conflict.target))
            {
                if let Some(spec) = prot_spec(node) {
                    let protect_slot = conflict
                        .slot
                        .as_deref()
                        .map(|slot| !slot.starts_with("security.") && slot != "classification")
                        .unwrap_or(true);
                    if protect_slot && !is_encrypted(spec, node) {
                        updated.ours = encrypt_conflict_value(
                            &conflict.ours,
                            spec,
                            node,
                            options,
                            &mut diagnostics,
                        )?;
                        updated.theirs = encrypt_conflict_value(
                            &conflict.theirs,
                            spec,
                            node,
                            options,
                            &mut diagnostics,
                        )?;
                    }
                }
            }
            updated_conflicts.push(updated);
        }
        result.conflicts = updated_conflicts;
        for conflict in &result.conflicts {
            replace_conflict_node(&mut result.document.root, conflict);
        }
        if diagnostics.is_empty() {
            Ok(ProtectedMergeResult {
                document: result.document,
                conflicts: result.conflicts,
            })
        } else {
            Err(diagnostics)
        }
    }

    fn encrypt_conflict_value(
        value: &Value,
        spec: &Node,
        node: &Node,
        options: &SecurityOptions,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<Value, Vec<Diagnostic>> {
        let algorithm = protected_algorithm(spec);
        let deterministic = protected_deterministic(spec);
        let Some((key_name, password)) = key_for(spec, options) else {
            diagnostics.push(Diagnostic {
                constraint: None,
                suggestion: None,
                code: "SG-Security-011".to_string(),
                path: String::new(),
                slot: Some("security.protected".to_string()),
                value: None,
                message: "no key material for the protected content of a merge conflict"
                    .to_string(),
                span: node.span,
            });
            return Ok(value.clone());
        };
        let payload = serde_json::to_vec(&value_to_payload(value)).unwrap_or_default();
        match encrypt_bytes(
            &payload,
            &password,
            &key_name,
            &algorithm,
            deterministic,
            None,
        ) {
            Ok((ciphertext, extfields)) => {
                let encoded = base64_encode(&ciphertext).map_err(|error| {
                    diagnostics.push(Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-Security-011".to_string(),
                        path: String::new(),
                        slot: Some("security.protected".to_string()),
                        value: None,
                        message: format!("the conflict ciphertext could not be encoded: {error}"),
                        span: node.span,
                    });
                    Vec::new()
                })?;
                Ok(Value::Map(
                    [
                        ("algorithm".to_string(), Value::Text(algorithm)),
                        ("ciphertext".to_string(), Value::Text(encoded)),
                        ("extfields".to_string(), extfields_value(&extfields)),
                    ]
                    .into_iter()
                    .collect(),
                ))
            }
            Err(error) => {
                diagnostics.push(Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Security-011".to_string(),
                    path: String::new(),
                    slot: Some("security.protected".to_string()),
                    value: None,
                    message: format!("the conflict side could not be encrypted: {error}"),
                    span: node.span,
                });
                Ok(value.clone())
            }
        }
    }

    fn find_target_node<'a>(node: &'a Node, target: &str) -> Option<&'a Node> {
        if target == "document" {
            return Some(node);
        }
        find_node_in(node, "document", target)
    }

    fn find_node_in<'a>(node: &'a Node, path: &str, target: &str) -> Option<&'a Node> {
        if path == target {
            return Some(node);
        }
        for value in node.slots.values() {
            if let Some(found) = find_value(value, path, target, true) {
                return Some(found);
            }
        }
        for value in &node.content {
            if let Some(found) = find_value(value, path, target, false) {
                return Some(found);
            }
        }
        None
    }

    fn find_value<'a>(
        value: &'a Value,
        base: &str,
        target: &str,
        in_slot: bool,
    ) -> Option<&'a Node> {
        match value {
            Value::Node(child) => {
                let path = if in_slot {
                    base.to_string()
                } else {
                    child_path(base, child)
                };
                find_node_in(child, &path, target)
            }
            Value::List(items) => items.iter().enumerate().find_map(|(index, item)| {
                find_value(item, &format!("{base}[{index}]"), target, in_slot)
            }),
            Value::Map(map) => map.iter().find_map(|(key, item)| {
                find_value(item, &format!("{base}.{key}"), target, in_slot)
            }),
            _ => None,
        }
    }

    fn replace_conflict_node(node: &mut Node, conflict: &crate::change::Conflict) {
        for value in &mut node.content {
            if let Value::Node(child) = value {
                if child.type_value == "conflict"
                    && child.id.as_deref() == Some(conflict.id.as_str())
                {
                    **child = conflict.to_node();
                    return;
                }
                replace_conflict_node(child, conflict);
            }
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    mod tests {
        use super::*;
        use enprot::capability::KeyFp;
        use enprot::ledger::{Anchor, AnchorHash, PayloadHash, SignerId};

        /// The shared anchor encoding matches `enprot::ledger::Anchor`: the
        /// signer id, the signed bytes and the DAG identity are identical, so
        /// anchors signed natively and on WebAssembly form one chain.
        #[test]
        fn anchor_encoding_matches_enprot_ledger() {
            let parent = [3u8; 32];
            let payload = [7u8; 32];
            let public = "-----BEGIN PUBLIC KEY-----\nMIIBTEST\n-----END PUBLIC KEY-----\n";
            let fp = KeyFp::from_pem(public).expect("enprot fingerprints the public key");
            let signer = SignerId::new(enprot::pki::SigAlgKind::MlDsa, fp);
            let mut anchor = Anchor::builder(signer, PayloadHash(payload))
                .with_parents(vec![AnchorHash(parent)])
                .build();
            anchor.timestamp = Some("2026-12-27T10:00:00Z".to_string());
            anchor.mutations = "selagraph".to_string();

            let signer_id = anchor_signer_id(SigAlg::MlDsa, public);
            assert_eq!(signer_id, anchor.signer.to_string());
            let signing =
                anchor_signing_bytes(&[parent], &signer_id, anchor.timestamp.as_deref(), &payload);
            assert_eq!(signing, anchor.signing_bytes());
            assert_eq!(
                anchor_hash_from_signing(&signing, "selagraph"),
                anchor.id().expect("the anchor id computes").0
            );
        }
    }
}

pub use pipeline::{materialize_view, merge_protected, protect, verify_chain};

// ---------------------------------------------------------------------------
// Message signing for provenance manifests (selagraph/selagraph-rs#151)
// ---------------------------------------------------------------------------

/// A signature over a message: the algorithm name (`ml-dsa`), the SHA3-256
/// fingerprint of the public key that verifies it and the signature bytes as
/// lowercase hexadecimal.
///
/// This is the signing boundary the provenance manifest of
/// [`crate::provenance`] uses; it is the same admitted signature algorithm
/// and the same native/WebAssembly crypto backend Extension 7 uses for chain
/// anchors. No key is read from the environment, a file or a device here: the
/// key material is always an explicit argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageSignature {
    /// The admitted signature algorithm (`ml-dsa` or
    /// `composite-ed25519-ml-dsa`).
    pub algorithm: String,
    /// The SHA3-256 hex fingerprint of the public key.
    pub key_id: String,
    /// The signature bytes, lowercase hexadecimal.
    pub value: String,
}

/// A freshly generated signing key pair: the algorithm, the private key
/// material and the matching public key material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigningKeyPair {
    /// The signature algorithm (`ml-dsa`).
    pub algorithm: String,
    /// The private key material (native: a PEM private key).
    pub private_key: String,
    /// The public key material (native: a PEM public key).
    pub public_key: String,
}

/// The signature algorithm a key material or a signature name selects: the
/// named algorithm when one is given, else `ml-dsa` (the default of the
/// provenance manifest), the algorithm Extension 7 admits for new keys.
pub fn default_signature_algorithm() -> &'static str {
    "ml-dsa"
}

/// Derive the public key of a key material: a private key's public key where
/// the material is a private key, else the material itself when it is a
/// public key; `None` when the material is neither.
pub fn public_key_of(material: &str) -> Option<String> {
    if let Some(public) = crypto_backend::derived_public_key(material) {
        return Some(public);
    }
    crypto_backend::sig_alg(default_signature_algorithm())
        .and_then(|alg| crypto_backend::resolve_key_material(alg, material).ok())
        .map(|resolved| resolved.public)
}

/// Sign `message` with the private `key_material` under `algorithm` (`ml-dsa`
/// by default): the signature and the fingerprint of the public key.
///
/// The private key must be a signing key; signing with a public key material
/// is an error. The signing is delegated to the Extension 7 crypto backend:
/// `enprot` natively and the pure-Rust backend on WebAssembly.
pub fn sign_message(key_material: &str, message: &[u8]) -> Result<MessageSignature, String> {
    sign_message_with(default_signature_algorithm(), key_material, message)
}

/// Sign `message` with the named signature algorithm.
pub fn sign_message_with(
    algorithm: &str,
    key_material: &str,
    message: &[u8],
) -> Result<MessageSignature, String> {
    let alg = crypto_backend::sig_alg(algorithm)
        .ok_or_else(|| format!("the signature algorithm `{algorithm}` is not admitted"))?;
    let resolved = crypto_backend::resolve_key_material(alg, key_material)?;
    let private = resolved.private.as_deref().ok_or_else(|| {
        "signing needs private key material, but the material is a public key".to_string()
    })?;
    let signature = crypto_backend::sign(alg, private, &resolved.public, message)?;
    Ok(MessageSignature {
        algorithm: crypto_backend::sig_alg_name(alg).to_string(),
        key_id: sha3_hex(resolved.public.as_bytes()),
        value: hex::encode(signature),
    })
}

/// Verify a hexadecimal `signature` over `message` against a public key (the
/// public key material, or a private key whose public key is derived).
pub fn verify_message(
    algorithm: &str,
    public_key: &str,
    message: &[u8],
    signature: &str,
) -> Result<bool, String> {
    let alg = crypto_backend::sig_alg(algorithm)
        .ok_or_else(|| format!("the signature algorithm `{algorithm}` is not admitted"))?;
    let resolved = crypto_backend::resolve_key_material(alg, public_key)?;
    let bytes = hex::decode(signature.trim())
        .map_err(|_| "the signature is not hexadecimal".to_string())?;
    crypto_backend::verify(alg, &resolved.public, message, &bytes)
}

/// Generate a fresh signing key pair for tests and tooling.
///
/// The native build uses `enprot`'s ML-DSA key generation; the WebAssembly
/// build has no key-generation surface and returns an error (the key
/// envelopes of its crypto backend are built from explicit seeds by the
/// binding).
pub fn generate_signing_key() -> Result<SigningKeyPair, String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use enprot::etree::ParseOps;
        use enprot::pki::{self, SigAlgKind};
        let policy = enprot::crypto::CryptoPolicyDefault {};
        let mut ops = ParseOps::new(Box::new(policy)).map_err(|error| error.to_string())?;
        let rng = ops
            .crypto
            .rng
            .as_mut()
            .ok_or_else(|| "the cryptographic backend has no random generator".to_string())?;
        let (private_key, public_key) =
            pki::keygen(SigAlgKind::MlDsa, rng).map_err(|error| error.to_string())?;
        Ok(SigningKeyPair {
            algorithm: default_signature_algorithm().to_string(),
            private_key,
            public_key,
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        Err("key generation is not available in the WebAssembly build".to_string())
    }
}

// ---------------------------------------------------------------------------
// Default projection safety
// ---------------------------------------------------------------------------

/// Whether a node or any of its descendants carries a protective declaration
/// whose content a plain projection must not emit: protected, stored or muted
/// content.
pub fn has_protective_declarations(node: &Node) -> bool {
    if node.slots.keys().any(|slot| {
        slot == "security.protected" || slot == "security.stored" || slot == "security.muted"
    }) {
        return true;
    }
    if let Some(Value::Map(map)) = node.slots.get("security") {
        if map.contains_key("muted") {
            return true;
        }
    }
    node.slots.values().any(protective_in_value) || node.content.iter().any(protective_in_value)
}

fn protective_in_value(value: &Value) -> bool {
    match value {
        Value::Node(child) => has_protective_declarations(child),
        Value::List(items) => items.iter().any(protective_in_value),
        Value::Map(map) => map.values().any(protective_in_value),
        _ => false,
    }
}

/// Whether a node or any descendant carries a materialization view already
/// applied by [`materialize_view`].
fn has_applied_view(node: &Node) -> bool {
    fn in_value(value: &Value) -> bool {
        match value {
            Value::Node(child) => has_applied_view(child),
            Value::List(items) => items.iter().any(in_value),
            Value::Map(map) => map.values().any(in_value),
            _ => false,
        }
    }
    let own = node
        .slots
        .get("security.protected")
        .map(|value| match value {
            Value::Node(child) => child.slots.contains_key("view"),
            _ => false,
        })
        .unwrap_or(false);
    own || node.slots.values().any(in_value) || node.content.iter().any(in_value)
}

/// The view a projection applies when the caller names none: a document with
/// protected, stored or muted content is projected in the `protected` view so
/// that protected content is never emitted silently; every other document is
/// returned unchanged.
pub fn default_view(document: &Document) -> Result<Document, Vec<Diagnostic>> {
    if !has_protective_declarations(&document.root) || has_applied_view(&document.root) {
        return Ok(document.clone());
    }
    materialize_view(document, View::Protected, &SecurityOptions::default())
}

// ---------------------------------------------------------------------------
// Projection through a view
// ---------------------------------------------------------------------------

/// Project a document through a materialization view: the view is applied to
/// the graph first, then the target projection is produced. A projection of a
/// protected document names its view and never silently emits protected
/// content.
pub fn project_view(
    document: &Document,
    target: &str,
    view: View,
    options: &SecurityOptions,
) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let viewed = materialize_view(document, view, options)?;
    projections::project(&viewed, target)
}

/// Materialize a document through a view in a wire format (`json`, `yaml`,
/// `xml`, `toml`).
pub fn materialize_view_to(
    document: &Document,
    format: &str,
    view: View,
    options: &SecurityOptions,
) -> Result<Vec<crate::materialize::Materialized>, Vec<Diagnostic>> {
    let viewed = materialize_view(document, view, options)?;
    crate::materialize::materialize(&viewed, format)
}

// ---------------------------------------------------------------------------
// Cross-backend compatibility (native enprot and the pure-Rust WebAssembly
// backend compiled for tests on native targets)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod backend_compat {
    use super::{crypto_backend, wasm_backend, CONTENT_ALGORITHMS};

    const PLAINTEXT: &[u8] = b"the native and pure-Rust backends agree on this payload";

    /// Deterministic encryption with the same password, key name and plaintext
    /// yields the same ciphertext and extfields on both backends, and each
    /// decrypts the other's output.
    #[test]
    fn deterministic_content_encryption_is_identical_across_backends() {
        for algorithm in ["aes-256-siv", "aes-256-gcm-siv"] {
            let (native_ct, native_ext) = crypto_backend::encrypt_bytes(
                PLAINTEXT,
                "cross-backend",
                "alice",
                algorithm,
                true,
                Some("pbkdf2"),
            )
            .expect("native deterministic encryption");
            let (wasm_ct, wasm_ext) = wasm_backend::encrypt_bytes(
                PLAINTEXT,
                "cross-backend",
                "alice",
                algorithm,
                true,
                Some("pbkdf2"),
            )
            .expect("wasm deterministic encryption");
            assert_eq!(native_ct, wasm_ct, "{algorithm}: ciphertext");
            assert_eq!(native_ext, wasm_ext, "{algorithm}: extfields");
            assert_eq!(
                wasm_backend::decrypt_bytes(&native_ct, "cross-backend", &native_ext)
                    .expect("wasm decrypts the native ciphertext"),
                PLAINTEXT
            );
            assert_eq!(
                crypto_backend::decrypt_bytes(&wasm_ct, "cross-backend", &wasm_ext)
                    .expect("native decrypts the wasm ciphertext"),
                PLAINTEXT
            );
        }
    }

    /// Random nonce encryption is decryptable across backends for every
    /// admitted content algorithm.
    #[test]
    fn random_content_encryption_decrypts_across_backends() {
        for algorithm in CONTENT_ALGORITHMS {
            let (native_ct, native_ext) = crypto_backend::encrypt_bytes(
                PLAINTEXT,
                "cross-backend",
                "alice",
                algorithm,
                false,
                Some("pbkdf2"),
            )
            .expect("native encryption");
            assert_eq!(
                wasm_backend::decrypt_bytes(&native_ct, "cross-backend", &native_ext)
                    .expect("wasm decrypts the native ciphertext"),
                PLAINTEXT,
                "{algorithm}"
            );
            let (wasm_ct, wasm_ext) = wasm_backend::encrypt_bytes(
                PLAINTEXT,
                "cross-backend",
                "alice",
                algorithm,
                false,
                Some("pbkdf2"),
            )
            .expect("wasm encryption");
            assert_eq!(
                crypto_backend::decrypt_bytes(&wasm_ct, "cross-backend", &wasm_ext)
                    .expect("native decrypts the wasm ciphertext"),
                PLAINTEXT,
                "{algorithm}"
            );
        }
    }
}

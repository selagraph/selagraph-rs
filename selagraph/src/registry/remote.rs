//! Remote and default model registry lookup, the content-addressed cache and
//! the registry transparency record (selagraph/selagraph-rs#186).
//!
//! The registry is a static, content-addressed tree: `index.yaml` names every
//! model version with its SHA3-256 checksum, `<module>/<version>/model.selm`
//! holds the model, and `transparency.yaml` is the hash-chained publication
//! ledger of the index. A remote base URL is named by
//! [`super::REGISTRY_URL_ENV`] (`SELAGRAPH_REGISTRY_URL`) or the command
//! line's `--registry-url`; the compiled default [`DEFAULT_REGISTRY_URL`] is
//! unset until the owner pins the canonical base URL.
//!
//! Every model fetched or read from the cache is verified against the index
//! checksum (and the lockfile checksum where one pins it) before it is used.
//! A checksum or transparency mismatch is `SG-Model-002` and fails closed.
//! Verified model bytes are stored by content address under the user cache
//! directory (`sha3-256:<hex>`), so a later build resolves the locked model
//! offline without the network or a registry directory.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value as Json};

use crate::core::Diagnostic;

use super::{checksum_of, compare_versions, registry_diagnostic, version_matches, ResolvedModel};

/// The environment variable naming the remote registry base URL.
pub const REGISTRY_URL_ENV: &str = "SELAGRAPH_REGISTRY_URL";

/// The environment variable naming the content-addressed registry cache
/// directory.
pub const REGISTRY_CACHE_ENV: &str = "SELAGRAPH_REGISTRY_CACHE";

/// The environment variable that disables network access:
/// `1`, `true`, `yes` or `on` (case-insensitive).
pub const OFFLINE_ENV: &str = "SELAGRAPH_OFFLINE";

/// The published default base URL of the model registry.
///
/// The registry lookup design (`selagraph-models/docs/registry-lookup.md`)
/// leaves the canonical base URL for the owner to pin before the default is
/// enabled: while this is `None`, remote lookup runs only when
/// `SELAGRAPH_REGISTRY_URL` or `--registry-url` names a base URL.
pub const DEFAULT_REGISTRY_URL: Option<&str> = None;

/// The network timeout of a registry fetch: the whole request, including
/// reading the body.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const FETCH_TIMEOUT_SECS: u64 = 8;

static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

/// The registry lookup configuration of one resolution.
///
/// The fields hold resolved values: [`RegistryConfig::from_env`] reads the
/// `SELAGRAPH_REGISTRY`, `SELAGRAPH_REGISTRY_URL`, `SELAGRAPH_REGISTRY_CACHE`
/// and `SELAGRAPH_OFFLINE` environment variables, and the command line,
/// MCP server, C ABI and tests override the fields directly.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegistryConfig {
    /// The local registry directory (`SELAGRAPH_REGISTRY` or `--registry`).
    pub local: Option<PathBuf>,
    /// The remote registry base URL (`SELAGRAPH_REGISTRY_URL` or
    /// `--registry-url`).
    pub url: Option<String>,
    /// The content-addressed cache directory (default: the user cache
    /// directory).
    pub cache_dir: Option<PathBuf>,
    /// Whether network access is disabled (`SELAGRAPH_OFFLINE` or
    /// `--offline`).
    pub offline: bool,
    /// Whether [`RegistryConfig::url`] was named explicitly by the caller or
    /// the environment, as opposed to the compiled default.
    pub url_explicit: bool,
}

impl RegistryConfig {
    /// The configuration the environment names.
    pub fn from_env() -> Self {
        let local = non_empty_env(super::REGISTRY_ENV).map(PathBuf::from);
        let env_url = non_empty_env(REGISTRY_URL_ENV);
        let url_explicit = env_url.is_some();
        let url = env_url.or_else(|| DEFAULT_REGISTRY_URL.map(str::to_string));
        let cache_dir = non_empty_env(REGISTRY_CACHE_ENV)
            .map(PathBuf::from)
            .or_else(default_cache_dir);
        let offline = env_flag(OFFLINE_ENV);
        Self {
            local,
            url,
            cache_dir,
            offline,
            url_explicit,
        }
    }

    /// Apply the explicit options of a command line or request over this
    /// configuration.
    pub fn with_overrides(
        mut self,
        local: Option<PathBuf>,
        url: Option<String>,
        cache_dir: Option<PathBuf>,
        offline: Option<bool>,
    ) -> Self {
        if let Some(local) = local {
            self.local = Some(local);
        }
        if let Some(url) = url {
            self.url = Some(url);
            self.url_explicit = true;
        }
        if let Some(cache_dir) = cache_dir {
            self.cache_dir = Some(cache_dir);
        }
        if let Some(offline) = offline {
            self.offline = offline;
        }
        self
    }

    /// The content-addressed cache directory, creating no directory.
    pub fn cache_directory(&self) -> Option<PathBuf> {
        self.cache_dir.clone()
    }

    /// A JSON summary of the effective configuration for reports.
    pub fn to_json(&self) -> Json {
        json!({
            "local": self.local.as_ref().map(|path| path.display().to_string()),
            "url": self.url,
            "url_explicit": self.url_explicit,
            "cache_dir": self.cache_dir.as_ref().map(|path| path.display().to_string()),
            "offline": self.offline,
        })
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn env_flag(name: &str) -> bool {
    match std::env::var(name) {
        Ok(value) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => false,
    }
}

/// The user cache directory of the content-addressed registry cache:
/// `SELAGRAPH_REGISTRY_CACHE` when set, otherwise `$XDG_CACHE_HOME/selagraph`,
/// `~/Library/Caches/selagraph` on macOS, `%LOCALAPPDATA%\selagraph\cache` on
/// Windows, and `~/.cache/selagraph` elsewhere.
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(value) = non_empty_env(REGISTRY_CACHE_ENV) {
        return Some(PathBuf::from(value));
    }
    if let Some(value) = non_empty_env("XDG_CACHE_HOME") {
        return Some(PathBuf::from(value).join("selagraph"));
    }
    if cfg!(target_os = "macos") {
        if let Some(home) = home_dir() {
            return Some(home.join("Library/Caches/selagraph"));
        }
    }
    if cfg!(target_os = "windows") {
        if let Some(value) = non_empty_env("LOCALAPPDATA") {
            return Some(PathBuf::from(value).join("selagraph").join("cache"));
        }
    }
    home_dir().map(|home| home.join(".cache").join("selagraph"))
}

fn home_dir() -> Option<PathBuf> {
    non_empty_env("HOME")
        .or_else(|| non_empty_env("USERPROFILE"))
        .map(PathBuf::from)
}

/// Whether `checksum` is a canonical `sha3-256:<64 lowercase hex>` digest.
pub(crate) fn is_valid_checksum(checksum: &str) -> bool {
    checksum.strip_prefix("sha3-256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Whether `location` names an HTTP(S) URL.
pub(crate) fn is_http_url(location: &str) -> bool {
    location.starts_with("http://") || location.starts_with("https://")
}

/// The status of the registry transparency record for a resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransparencyState {
    /// The transparency record was served and verified against the index.
    Verified,
    /// The base serves no transparency record (`404`).
    Absent,
    /// The transparency record was not checked (offline without a cached
    /// record, or the fetch of the record failed while the index was served).
    NotChecked,
}

impl TransparencyState {
    /// The report name of the state.
    pub fn as_str(self) -> &'static str {
        match self {
            TransparencyState::Verified => "verified",
            TransparencyState::Absent => "absent",
            TransparencyState::NotChecked => "not-checked",
        }
    }
}

/// One entry of `registry/index.yaml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IndexEntry {
    pub module: String,
    pub version: String,
    pub checksum: String,
    pub path: String,
}

/// The verified transparency record: the number of records and the head
/// hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TransparencyReport {
    pub records: usize,
    pub head: String,
}

/// Parse `registry/index.yaml`.
pub(crate) fn parse_registry_index(
    bytes: &[u8],
    origin: &str,
) -> Result<Vec<IndexEntry>, Diagnostic> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        index_diagnostic(
            origin,
            format!("the registry index `{origin}` is not valid UTF-8: {error}"),
        )
    })?;
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(|error| {
        index_diagnostic(
            origin,
            format!("the registry index `{origin}` is not valid YAML: {error}"),
        )
    })?;
    let mapping = value.as_mapping().ok_or_else(|| {
        index_diagnostic(
            origin,
            format!("the registry index `{origin}` must be a mapping with a `models` list"),
        )
    })?;
    let models = mapping
        .get(serde_yaml_ng::Value::String("models".to_string()))
        .and_then(serde_yaml_ng::Value::as_sequence)
        .ok_or_else(|| {
            index_diagnostic(
                origin,
                format!("the registry index `{origin}` has no `models` list"),
            )
        })?;
    let mut entries = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (position, item) in models.iter().enumerate() {
        let record = item.as_mapping().ok_or_else(|| {
            index_diagnostic(
                origin,
                format!(
                    "the registry index `{origin}`: entry {} is not a mapping",
                    position + 1
                ),
            )
        })?;
        let module = yaml_string_field(record, "module", origin, position)?;
        let version = yaml_string_field(record, "version", origin, position)?;
        let checksum = yaml_string_field(record, "checksum", origin, position)?;
        let path = yaml_string_field(record, "path", origin, position)?;
        if !is_valid_checksum(&checksum) {
            return Err(index_diagnostic(
                origin,
                format!(
                    "the registry index `{origin}`: `{module}@{version}` checksum `{checksum}` is not a sha3-256 digest"
                ),
            ));
        }
        let key = format!("{module}@{version}");
        if !seen.insert(key.clone()) {
            return Err(index_diagnostic(
                origin,
                format!("the registry index `{origin}`: duplicate entry `{key}`"),
            ));
        }
        entries.push(IndexEntry {
            module,
            version,
            checksum,
            path,
        });
    }
    Ok(entries)
}

fn yaml_string_field(
    record: &serde_yaml_ng::Mapping,
    field: &str,
    origin: &str,
    position: usize,
) -> Result<String, Diagnostic> {
    let key = serde_yaml_ng::Value::String(field.to_string());
    match record.get(&key) {
        Some(serde_yaml_ng::Value::String(value)) if !value.is_empty() => Ok(value.clone()),
        Some(serde_yaml_ng::Value::Number(number)) if field == "version" => {
            Ok(number.to_string())
        }
        Some(other) => Err(index_diagnostic(
            origin,
            format!(
                "the registry index `{origin}`: entry {} `{field}` is not a non-empty string (got {})",
                position + 1,
                describe_yaml(other)
            ),
        )),
        None => Err(index_diagnostic(
            origin,
            format!(
                "the registry index `{origin}`: entry {} has no `{field}`",
                position + 1
            ),
        )),
    }
}

fn describe_yaml(value: &serde_yaml_ng::Value) -> String {
    match value {
        serde_yaml_ng::Value::Null => "null".to_string(),
        serde_yaml_ng::Value::Bool(_) => "a boolean".to_string(),
        serde_yaml_ng::Value::Number(_) => "a number".to_string(),
        serde_yaml_ng::Value::String(_) => "a string".to_string(),
        serde_yaml_ng::Value::Sequence(_) => "a sequence".to_string(),
        serde_yaml_ng::Value::Mapping(_) => "a mapping".to_string(),
        _ => "another value".to_string(),
    }
}

fn index_diagnostic(origin: &str, message: String) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-IO-002".to_string(),
        path: origin.to_string(),
        slot: None,
        value: None,
        message,
        span: None,
    }
}

fn verification_diagnostic(value: Option<String>, message: String) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Model-002".to_string(),
        path: String::new(),
        slot: None,
        value,
        message,
        span: None,
    }
}

fn download_diagnostic(value: Option<String>, message: String) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-IO-002".to_string(),
        path: String::new(),
        slot: None,
        value,
        message,
        span: None,
    }
}

/// The canonical JSON text of one transparency record, byte-for-byte the
/// `canonical_record` of selagraph-models' `tests/verify_registry.py`: keys
/// sorted, no whitespace, Unicode as UTF-8.
fn canonical_record(
    seq: u64,
    module: &str,
    version: &str,
    checksum: &str,
    path: &str,
    prev: &str,
) -> String {
    let text = |value: &str| serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "{{\"checksum\":{},\"module\":{},\"path\":{},\"prev\":{},\"seq\":{},\"version\":{}}}",
        text(checksum),
        text(module),
        text(path),
        text(prev),
        seq,
        text(version)
    )
}

/// The SHA3-256 hash of one transparency record.
pub(crate) fn transparency_record_hash(
    seq: u64,
    module: &str,
    version: &str,
    checksum: &str,
    path: &str,
    prev: &str,
) -> String {
    checksum_of(canonical_record(seq, module, version, checksum, path, prev).as_bytes())
}

/// Verify `registry/transparency.yaml` against the parsed index: the
/// hash chain from genesis to head, the record hashes, and that the ledger
/// matches the index entries exactly (selagraph-models `tools/transparency.py`).
pub(crate) fn verify_transparency_bytes(
    bytes: &[u8],
    entries: &[IndexEntry],
    origin: &str,
) -> Result<TransparencyReport, Diagnostic> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        verification_diagnostic(
            None,
            format!("the transparency record `{origin}` is not valid UTF-8: {error}"),
        )
    })?;
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(|error| {
        verification_diagnostic(
            None,
            format!("the transparency record `{origin}` is not valid YAML: {error}"),
        )
    })?;
    let mapping = value.as_mapping().ok_or_else(|| {
        verification_diagnostic(
            None,
            format!("the transparency record `{origin}` must be a mapping"),
        )
    })?;
    let schema = mapping.get(serde_yaml_ng::Value::String("schema".to_string()));
    match schema {
        Some(serde_yaml_ng::Value::Number(number)) if number.as_u64() == Some(1) => {}
        _ => {
            return Err(verification_diagnostic(
                None,
                format!("the transparency record `{origin}`: expected `schema: 1`"),
            ))
        }
    }
    match mapping.get(serde_yaml_ng::Value::String("hash".to_string())) {
        Some(serde_yaml_ng::Value::String(hash)) if hash == "sha3-256" => {}
        _ => {
            return Err(verification_diagnostic(
                None,
                format!("the transparency record `{origin}`: expected `hash: sha3-256`"),
            ))
        }
    }
    let genesis = yaml_required_string(mapping, "genesis", origin)?;
    if !is_valid_checksum(&genesis) {
        return Err(verification_diagnostic(
            None,
            format!("the transparency record `{origin}`: `genesis` is not a sha3-256 digest"),
        ));
    }
    let records = mapping
        .get(serde_yaml_ng::Value::String("entries".to_string()))
        .and_then(serde_yaml_ng::Value::as_sequence)
        .filter(|records| !records.is_empty())
        .ok_or_else(|| {
            verification_diagnostic(
                None,
                format!("the transparency record `{origin}`: expected a non-empty `entries` list"),
            )
        })?;
    let head = yaml_required_string(mapping, "head", origin)?;
    if records.len() != entries.len() {
        return Err(verification_diagnostic(
            None,
            format!(
                "the transparency record `{origin}`: {} records for {} indexed model versions",
                records.len(),
                entries.len()
            ),
        ));
    }

    let index: BTreeMap<String, &IndexEntry> = entries
        .iter()
        .map(|entry| (format!("{}@{}", entry.module, entry.version), entry))
        .collect();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut previous = genesis.clone();
    for (position, item) in records.iter().enumerate() {
        let record = item.as_mapping().ok_or_else(|| {
            verification_diagnostic(
                None,
                format!(
                    "the transparency record `{origin}`: record {} is not a mapping",
                    position + 1
                ),
            )
        })?;
        let seq = match record.get(serde_yaml_ng::Value::String("seq".to_string())) {
            Some(serde_yaml_ng::Value::Number(number)) => number.as_u64().ok_or_else(|| {
                verification_diagnostic(
                    None,
                    format!(
                        "the transparency record `{origin}`: record {} has a non-integer `seq`",
                        position + 1
                    ),
                )
            })?,
            _ => {
                return Err(verification_diagnostic(
                    None,
                    format!(
                        "the transparency record `{origin}`: record {} has no `seq`",
                        position + 1
                    ),
                ))
            }
        };
        let expected_seq = (position + 1) as u64;
        if seq != expected_seq {
            return Err(verification_diagnostic(
                None,
                format!(
                    "the transparency record `{origin}`: record seq {seq} is not {expected_seq}"
                ),
            ));
        }
        let module = yaml_required_string(record, "module", origin)?;
        let version = yaml_required_string(record, "version", origin)?;
        let checksum = yaml_required_string(record, "checksum", origin)?;
        let path = yaml_required_string(record, "path", origin)?;
        let prev = yaml_required_string(record, "prev", origin)?;
        let record_hash = yaml_required_string(record, "record_hash", origin)?;
        if prev != previous {
            return Err(verification_diagnostic(
                None,
                format!(
                    "the transparency record `{origin}`: record {position} prev `{prev}` is not the previous hash `{previous}`"
                ),
            ));
        }
        let expected_hash =
            transparency_record_hash(seq, &module, &version, &checksum, &path, &prev);
        if record_hash != expected_hash {
            return Err(verification_diagnostic(
                None,
                format!(
                    "the transparency record `{origin}`: record {} hash `{record_hash}` is not `{expected_hash}`",
                    position + 1
                ),
            ));
        }
        let key = format!("{module}@{version}");
        let Some(index_entry) = index.get(&key) else {
            return Err(verification_diagnostic(
                None,
                format!(
                    "the transparency record `{origin}`: record {} names unindexed `{key}`",
                    position + 1
                ),
            ));
        };
        for (field, left, right) in [
            ("checksum", checksum.as_str(), index_entry.checksum.as_str()),
            ("path", path.as_str(), index_entry.path.as_str()),
        ] {
            if left != right {
                return Err(verification_diagnostic(
                    None,
                    format!(
                        "the transparency record `{origin}`: record {} {field} `{left}` does not match index `{right}`",
                        position + 1
                    ),
                ));
            }
        }
        seen.insert(key);
        previous = record_hash;
    }
    if seen.len() != index.len() {
        let missing: Vec<String> = index
            .keys()
            .filter(|key| !seen.contains(*key))
            .cloned()
            .collect();
        return Err(verification_diagnostic(
            None,
            format!(
                "the transparency record `{origin}`: the index entries {} are not in the ledger",
                missing.join(", ")
            ),
        ));
    }
    if head != previous {
        return Err(verification_diagnostic(
            None,
            format!(
                "the transparency record `{origin}`: head `{head}` is not the last record hash `{previous}`"
            ),
        ));
    }
    Ok(TransparencyReport {
        records: records.len(),
        head,
    })
}

fn yaml_required_string(
    mapping: &serde_yaml_ng::Mapping,
    field: &str,
    origin: &str,
) -> Result<String, Diagnostic> {
    match mapping.get(serde_yaml_ng::Value::String(field.to_string())) {
        Some(serde_yaml_ng::Value::String(value)) if !value.is_empty() => Ok(value.clone()),
        _ => Err(verification_diagnostic(
            None,
            format!("the transparency record `{origin}`: record field `{field}` is missing or not a string"),
        )),
    }
}

/// Normalize a base URL: trim whitespace and trailing slashes.
pub(crate) fn normalize_base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

/// Join a path onto a base URL.
pub(crate) fn join_url(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// The URL of an index entry's model on the remote base.
pub(crate) fn model_url_for_entry(base: &str, entry: &IndexEntry) -> String {
    let relative = if let Some(rest) = entry.path.strip_prefix("registry/") {
        rest.to_string()
    } else if !entry.path.is_empty() {
        entry.path.clone()
    } else {
        format!("{}/{}/model.selm", entry.module, entry.version)
    };
    join_url(base, &relative)
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
enum Fetch {
    Found(Vec<u8>),
    NotFound,
    Failed(String),
}

#[cfg(target_arch = "wasm32")]
fn fetch_url(url: &str) -> Fetch {
    Fetch::Failed(format!(
        "remote registry lookup is unavailable on WebAssembly: {url}"
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn fetch_url(url: &str) -> Fetch {
    if !is_http_url(url) {
        return Fetch::Failed(format!(
            "unsupported registry URL `{url}` (expected http:// or https://)"
        ));
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(FETCH_TIMEOUT_SECS)))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();
    match agent.get(url).call() {
        Ok(mut response) => {
            let status = response.status();
            if status.as_u16() == 404 {
                return Fetch::NotFound;
            }
            if status.as_u16() >= 400 {
                return Fetch::Failed(format!("HTTP status {status}"));
            }
            match response.body_mut().read_to_vec() {
                Ok(bytes) => Fetch::Found(bytes),
                Err(error) => Fetch::Failed(error.to_string()),
            }
        }
        Err(error) => Fetch::Failed(error.to_string()),
    }
}

/// The content-addressed path of the bytes with `checksum` under `cache_dir`.
pub(crate) fn cache_path(cache_dir: &Path, checksum: &str) -> Option<PathBuf> {
    let hex = checksum.strip_prefix("sha3-256:")?;
    if !is_valid_checksum(checksum) {
        return None;
    }
    Some(cache_dir.join("sha3-256").join(hex))
}

fn registry_cache_dir(cache_dir: &Path, base: &str) -> PathBuf {
    let digest = checksum_of(base.trim_end_matches('/').as_bytes());
    let hex = digest
        .strip_prefix("sha3-256:")
        .unwrap_or(&digest)
        .to_string();
    cache_dir.join("registries").join(hex)
}

fn write_cache_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let unique = NEXT_TMP.fetch_add(1, Ordering::SeqCst);
    let tmp = path.with_extension(format!("tmp-{}-{unique}", std::process::id()));
    match std::fs::write(&tmp, bytes) {
        Ok(()) => match std::fs::rename(&tmp, path) {
            Ok(()) => Ok(()),
            Err(_) => {
                let _ = std::fs::remove_file(&tmp);
                std::fs::write(path, bytes).map_err(|error| error.to_string())
            }
        },
        Err(error) => {
            let _ = std::fs::remove_file(&tmp);
            Err(error.to_string())
        }
    }
}

/// Read a cached model by checksum and verify its content address.
pub(crate) fn cache_read(
    config: &RegistryConfig,
    checksum: &str,
) -> Result<Option<(PathBuf, Vec<u8>)>, Diagnostic> {
    let Some(cache_dir) = config.cache_dir.as_ref() else {
        return Ok(None);
    };
    let Some(path) = cache_path(cache_dir, checksum) else {
        return Ok(None);
    };
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).map_err(|error| {
        download_diagnostic(
            None,
            format!(
                "the cached model `{checksum}` at {} cannot be read: {error}",
                path.display()
            ),
        )
    })?;
    let actual = checksum_of(&bytes);
    if actual != checksum {
        return Err(verification_diagnostic(
            Some(checksum.to_string()),
            format!(
                "the cached model at {} has checksum `{actual}`, expected `{checksum}`",
                path.display()
            ),
        ));
    }
    Ok(Some((path, bytes)))
}

/// The bytes of a remote model at `url`, verified against `expected` and
/// stored in the content-addressed cache.
///
/// A cached copy is preferred when `prefer_cache` is true; when the fetch
/// fails the cached copy (if any) is the offline fallback. In offline mode
/// only the cache is consulted.
pub(crate) fn fetch_model_bytes(
    url: &str,
    module: &str,
    expected: &str,
    config: &RegistryConfig,
    prefer_cache: bool,
) -> Result<(PathBuf, Vec<u8>, bool), Diagnostic> {
    if prefer_cache {
        if let Some((path, bytes)) = cache_read(config, expected)? {
            return Ok((path, bytes, true));
        }
    }
    let offline_error = |detail: Option<String>| -> Diagnostic {
        let cache_note = match config
            .cache_dir
            .as_ref()
            .and_then(|dir| cache_path(dir, expected))
        {
            Some(path) => format!(
                "no cached copy exists at {} (offline fallback unavailable)",
                path.display()
            ),
            None => {
                "no content-addressed cache directory is configured (offline fallback unavailable)"
                    .to_string()
            }
        };
        let message = match detail {
            Some(detail) => format!(
                "the model `{module}` cannot be fetched from `{url}`: {detail}; {cache_note}"
            ),
            None => format!(
                "the model `{module}` cannot be fetched from `{url}` in offline mode; {cache_note}"
            ),
        };
        download_diagnostic(Some(module.to_string()), message)
    };
    if config.offline {
        return Err(offline_error(None));
    }
    match fetch_url(url) {
        Fetch::Found(bytes) => {
            let actual = checksum_of(&bytes);
            if actual != expected {
                return Err(verification_diagnostic(
                    Some(module.to_string()),
                    format!(
                        "the model `{module}` fetched from `{url}` has checksum `{actual}`, expected `{expected}`"
                    ),
                ));
            }
            let path = config
                .cache_dir
                .as_ref()
                .and_then(|dir| cache_path(dir, expected))
                .filter(|path| write_cache_file(path, &bytes).is_ok())
                .unwrap_or_else(|| PathBuf::from(url));
            Ok((path, bytes, false))
        }
        Fetch::NotFound => Err(download_diagnostic(
            Some(module.to_string()),
            format!("the model `{module}` was not found at `{url}`"),
        )),
        Fetch::Failed(detail) => {
            if let Some((path, bytes)) = cache_read(config, expected)? {
                return Ok((path, bytes, true));
            }
            Err(offline_error(Some(detail)))
        }
    }
}

/// A loaded registry index: its entries, transparency state, index checksum
/// and whether it came from the cache.
#[derive(Debug, Clone)]
pub(crate) struct LoadedIndex {
    pub base: String,
    pub entries: Vec<IndexEntry>,
    pub transparency: TransparencyState,
    pub transparency_head: Option<String>,
    pub transparency_records: usize,
    pub index_checksum: String,
    pub from_cache: bool,
}

fn load_cached_index(
    base: &str,
    config: &RegistryConfig,
    missing_is_error: bool,
) -> Result<Option<LoadedIndex>, Diagnostic> {
    let Some(cache_dir) = config.cache_dir.as_ref() else {
        if missing_is_error {
            return Err(download_diagnostic(
                None,
                format!(
                    "the registry index at `{base}/index.yaml` cannot be read and no content-addressed cache directory is configured (offline fallback unavailable)"
                ),
            ));
        }
        return Ok(None);
    };
    let directory = registry_cache_dir(cache_dir, base);
    let index_path = directory.join("index.yaml");
    let bytes = match std::fs::read(&index_path) {
        Ok(bytes) => bytes,
        Err(_) => {
            if missing_is_error {
                return Err(download_diagnostic(
                    None,
                    format!(
                        "the registry index at `{base}/index.yaml` cannot be read and no cached index exists at {} (offline fallback unavailable)",
                        index_path.display()
                    ),
                ));
            }
            return Ok(None);
        }
    };
    let origin = format!("{base}/index.yaml (cache {})", index_path.display());
    let entries = parse_registry_index(&bytes, &origin)?;
    let transparency_path = directory.join("transparency.yaml");
    let (transparency, transparency_head, transparency_records) = if transparency_path.is_file() {
        let tbytes = std::fs::read(&transparency_path).map_err(|error| {
            verification_diagnostic(
                None,
                format!(
                    "the cached transparency record at {} cannot be read: {error}",
                    transparency_path.display()
                ),
            )
        })?;
        let report = verify_transparency_bytes(
            &tbytes,
            &entries,
            &format!(
                "{base}/transparency.yaml (cache {})",
                transparency_path.display()
            ),
        )?;
        (
            TransparencyState::Verified,
            Some(report.head),
            report.records,
        )
    } else {
        (TransparencyState::NotChecked, None, 0)
    };
    let base_file = directory.join("base.txt");
    let cached_base = std::fs::read_to_string(&base_file)
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| base.to_string());
    Ok(Some(LoadedIndex {
        base: cached_base,
        entries,
        transparency,
        transparency_head,
        transparency_records,
        index_checksum: checksum_of(&bytes),
        from_cache: true,
    }))
}

/// Load the remote registry index of `config`, fetching it unless offline.
///
/// A network failure falls back to the cached index; when no cached index
/// exists the failure is `SG-IO-002` (for an explicit URL) or `None` for an
/// unpinned default.
pub(crate) fn load_registry_index(
    config: &RegistryConfig,
) -> Result<Option<LoadedIndex>, Diagnostic> {
    let Some(raw_base) = config.url.as_deref() else {
        return Ok(None);
    };
    let base = normalize_base(raw_base);
    if base.is_empty() {
        return Err(download_diagnostic(
            None,
            "the registry URL is empty".to_string(),
        ));
    }
    let index_url = join_url(&base, "index.yaml");
    if config.offline {
        return load_cached_index(&base, config, config.url_explicit).map(|loaded| {
            loaded.map(|mut index| {
                index.base = base.clone();
                index
            })
        });
    }
    match fetch_url(&index_url) {
        Fetch::Found(bytes) => {
            let entries = parse_registry_index(&bytes, &index_url)?;
            let transparency_url = join_url(&base, "transparency.yaml");
            let (transparency, transparency_head, transparency_records) =
                match fetch_url(&transparency_url) {
                    Fetch::Found(tbytes) => {
                        let report =
                            verify_transparency_bytes(&tbytes, &entries, &transparency_url)?;
                        if let Some(cache_dir) = config.cache_dir.as_ref() {
                            let directory = registry_cache_dir(cache_dir, &base);
                            write_cache_file(&directory.join("transparency.yaml"), &tbytes).ok();
                        }
                        (
                            TransparencyState::Verified,
                            Some(report.head),
                            report.records,
                        )
                    }
                    Fetch::NotFound => (TransparencyState::Absent, None, 0),
                    Fetch::Failed(_) => (TransparencyState::NotChecked, None, 0),
                };
            if let Some(cache_dir) = config.cache_dir.as_ref() {
                let directory = registry_cache_dir(cache_dir, &base);
                write_cache_file(&directory.join("index.yaml"), &bytes).ok();
                write_cache_file(&directory.join("base.txt"), base.as_bytes()).ok();
            }
            Ok(Some(LoadedIndex {
                base,
                entries,
                transparency,
                transparency_head,
                transparency_records,
                index_checksum: checksum_of(&bytes),
                from_cache: false,
            }))
        }
        Fetch::NotFound => Err(download_diagnostic(
            None,
            format!("the registry index was not found at `{index_url}`"),
        )),
        Fetch::Failed(detail) => {
            if let Some(loaded) = load_cached_index(&base, config, config.url_explicit)? {
                return Ok(Some(loaded));
            }
            if config.url_explicit {
                Err(download_diagnostic(
                    None,
                    format!(
                        "the registry index `{index_url}` cannot be fetched: {detail}; no cached index exists (offline fallback unavailable)"
                    ),
                ))
            } else {
                Ok(None)
            }
        }
    }
}

fn pick_entry<'a>(
    entries: &'a [IndexEntry],
    module: &str,
    constraint: Option<&str>,
    registry: &str,
) -> Result<&'a IndexEntry, Diagnostic> {
    let module_entries: Vec<&IndexEntry> = entries
        .iter()
        .filter(|entry| entry.module == module)
        .collect();
    if module_entries.is_empty() {
        return Err(registry_diagnostic(
            "SG-Model-001",
            module,
            constraint,
            format!(
                "the model `{module}` does not resolve in the registry `{registry}` for version constraint `{}`",
                constraint.unwrap_or("any")
            ),
        ));
    }
    let mut matching: Vec<&IndexEntry> = module_entries
        .iter()
        .copied()
        .filter(|entry| {
            constraint.is_none_or(|constraint| version_matches(constraint, &entry.version))
        })
        .collect();
    if matching.is_empty() {
        let mut available: Vec<String> = module_entries
            .iter()
            .map(|entry| entry.version.clone())
            .collect();
        available.sort();
        return Err(registry_diagnostic(
            "SG-Model-003",
            module,
            constraint,
            format!(
                "no version of the model `{module}` in the registry `{registry}` satisfies the constraint `{}` (available: {})",
                constraint.unwrap_or("any"),
                available.join(", ")
            ),
        ));
    }
    matching.sort_by(|left, right| {
        compare_versions(&left.version, &right.version)
            .then_with(|| left.version.cmp(&right.version))
    });
    Ok(matching.pop().expect("a matching version is present"))
}

/// A model resolved through the remote registry.
#[derive(Debug, Clone)]
pub(crate) struct RemoteResolved {
    pub model: ResolvedModel,
    pub transparency: TransparencyState,
    pub transparency_head: Option<String>,
    pub cached: bool,
    pub registry: String,
}

/// Resolve a named module against the remote registry of `config`.
///
/// Returns `Ok(None)` when no remote registry is configured (or an unpinned
/// default registry is unreachable).
pub(crate) fn resolve_remote(
    module: &str,
    constraint: Option<&str>,
    config: &RegistryConfig,
) -> Result<Option<RemoteResolved>, Diagnostic> {
    let Some(loaded) = load_registry_index(config)? else {
        return Ok(None);
    };
    let entry = pick_entry(&loaded.entries, module, constraint, &loaded.base)?;
    let url = model_url_for_entry(&loaded.base, entry);
    let (path, bytes, cached) = fetch_model_bytes(&url, module, &entry.checksum, config, true)?;
    Ok(Some(RemoteResolved {
        model: ResolvedModel {
            module: module.to_string(),
            version: entry.version.clone(),
            location: url,
            checksum: entry.checksum.clone(),
            path,
            bytes,
        },
        transparency: loaded.transparency,
        transparency_head: loaded.transparency_head,
        cached,
        registry: loaded.base,
    }))
}

/// The verification report of a registry index and an optional model entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryVerification {
    /// The registry directory or base URL verified.
    pub registry: String,
    /// The number of index entries.
    pub entries: usize,
    /// `verified`, `absent` or `not-checked`.
    pub transparency: String,
    /// The head hash of the transparency record where verified.
    pub transparency_head: Option<String>,
    /// The SHA3-256 of the index bytes.
    pub index_checksum: String,
    /// Whether the index came from the content-addressed cache.
    pub from_cache: bool,
    /// The verified module, where one was named.
    pub module: Option<String>,
    /// The verified module version, where one was named.
    pub version: Option<String>,
    /// The verified model checksum, where a module was named.
    pub checksum: Option<String>,
    /// Whether the verified model bytes came from the cache.
    pub cached: bool,
    /// The number of transparency records verified (`0` when absent or not
    /// checked).
    pub transparency_records: usize,
}

/// Verify the remote registry index, transparency record and optional model.
pub(crate) fn verify_remote(
    module: Option<&str>,
    constraint: Option<&str>,
    config: &RegistryConfig,
) -> Result<RegistryVerification, Diagnostic> {
    let loaded = load_registry_index(config)?.ok_or_else(|| {
        download_diagnostic(
            None,
            "no remote registry URL is configured (set SELAGRAPH_REGISTRY_URL or pass --registry-url)".to_string(),
        )
    })?;
    let mut report = RegistryVerification {
        registry: loaded.base.clone(),
        entries: loaded.entries.len(),
        transparency: loaded.transparency.as_str().to_string(),
        transparency_head: loaded.transparency_head.clone(),
        index_checksum: loaded.index_checksum.clone(),
        from_cache: loaded.from_cache,
        module: None,
        version: None,
        checksum: None,
        cached: false,
        transparency_records: loaded.transparency_records,
    };
    if let Some(module) = module {
        let entry = pick_entry(&loaded.entries, module, constraint, &loaded.base)?;
        let url = model_url_for_entry(&loaded.base, entry);
        // Verification fetches the model when online (and falls back to the
        // cache when the fetch fails or in offline mode).
        let (_path, _bytes, cached) =
            fetch_model_bytes(&url, module, &entry.checksum, config, false)?;
        report.module = Some(module.to_string());
        report.version = Some(entry.version.clone());
        report.checksum = Some(entry.checksum.clone());
        report.cached = cached;
    }
    Ok(report)
}

/// Verify a local registry directory: its index, transparency record and
/// every indexed model file.
pub(crate) fn verify_local(
    module: Option<&str>,
    constraint: Option<&str>,
    directory: &Path,
) -> Result<RegistryVerification, Diagnostic> {
    let index_path = directory.join("index.yaml");
    let bytes = std::fs::read(&index_path).map_err(|error| {
        index_diagnostic(
            &index_path.display().to_string(),
            format!(
                "the registry index {} cannot be read: {error}",
                index_path.display()
            ),
        )
    })?;
    let entries = parse_registry_index(&bytes, &index_path.display().to_string())?;
    let transparency_path = directory.join("transparency.yaml");
    let (transparency, head, transparency_records) = if transparency_path.is_file() {
        let tbytes = std::fs::read(&transparency_path).map_err(|error| {
            verification_diagnostic(
                None,
                format!(
                    "the transparency record {} cannot be read: {error}",
                    transparency_path.display()
                ),
            )
        })?;
        let report =
            verify_transparency_bytes(&tbytes, &entries, &transparency_path.display().to_string())?;
        let records = report.records;
        (TransparencyState::Verified, Some(report.head), records)
    } else {
        (TransparencyState::Absent, None, 0)
    };
    for entry in &entries {
        let path = local_entry_path(directory, entry);
        let model_bytes = std::fs::read(&path).map_err(|error| {
            download_diagnostic(
                Some(format!("{}@{}", entry.module, entry.version)),
                format!(
                    "the registry model {} cannot be read: {error}",
                    path.display()
                ),
            )
        })?;
        let actual = checksum_of(&model_bytes);
        if actual != entry.checksum {
            return Err(verification_diagnostic(
                Some(format!("{}@{}", entry.module, entry.version)),
                format!(
                    "the registry index checksum for model `{}` is `{}`, but {} has checksum `{actual}`",
                    entry.module,
                    entry.checksum,
                    path.display()
                ),
            ));
        }
    }
    let mut report = RegistryVerification {
        registry: directory.display().to_string(),
        entries: entries.len(),
        transparency: transparency.as_str().to_string(),
        transparency_head: head,
        index_checksum: checksum_of(&bytes),
        from_cache: false,
        module: None,
        version: None,
        checksum: None,
        cached: false,
        transparency_records,
    };
    if let Some(module) = module {
        let entry = pick_entry(
            &entries,
            module,
            constraint,
            &directory.display().to_string(),
        )?;
        report.module = Some(module.to_string());
        report.version = Some(entry.version.clone());
        report.checksum = Some(entry.checksum.clone());
    }
    Ok(report)
}

/// The path of an index entry's file under a local registry directory.
/// Index paths are relative to the repository root (`registry/<module>/...`);
/// the registry tree itself is the `registry/` directory.
pub(crate) fn local_entry_path(directory: &Path, entry: &IndexEntry) -> PathBuf {
    let relative = if let Some(rest) = entry.path.strip_prefix("registry/") {
        rest
    } else {
        entry.path.as_str()
    };
    if relative.is_empty() {
        directory
            .join(&entry.module)
            .join(&entry.version)
            .join("model.selm")
    } else {
        directory.join(relative)
    }
}

/// One cached model in the content-addressed cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedModel {
    /// The content address (`sha3-256:<hex>`).
    pub checksum: String,
    /// The cache file path.
    pub path: PathBuf,
    /// The size of the cached bytes.
    pub size: u64,
    /// Whether the file content hashes to its address.
    pub valid: bool,
}

/// One cached registry index in the content-addressed cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedRegistry {
    /// The base URL the index was fetched from.
    pub base: String,
    /// The cache directory holding the index.
    pub directory: PathBuf,
    /// Whether the cached index file is present.
    pub index_present: bool,
    /// Whether a cached transparency record is present.
    pub transparency_present: bool,
}

/// The report of the content-addressed registry cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryCacheReport {
    /// The cache directory, where configured.
    pub cache_dir: Option<PathBuf>,
    /// The cached models.
    pub entries: Vec<CachedModel>,
    /// The cached registry indexes.
    pub registries: Vec<CachedRegistry>,
    /// The total size of the cached models in bytes.
    pub total_bytes: u64,
    /// The checksums of corrupt cache files (content does not match the
    /// content address).
    pub corrupt: Vec<String>,
}

/// Inspect the content-addressed registry cache of `config`.
pub fn cache_report(config: &RegistryConfig) -> RegistryCacheReport {
    let mut report = RegistryCacheReport {
        cache_dir: config.cache_dir.clone(),
        entries: Vec::new(),
        registries: Vec::new(),
        total_bytes: 0,
        corrupt: Vec::new(),
    };
    let Some(cache_dir) = config.cache_dir.as_ref() else {
        return report;
    };
    if let Ok(read_dir) = std::fs::read_dir(cache_dir.join("sha3-256")) {
        let mut paths: Vec<PathBuf> = read_dir
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect();
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string();
            let checksum = format!("sha3-256:{name}");
            let bytes = std::fs::read(&path).unwrap_or_default();
            let size = bytes.len() as u64;
            let valid = is_valid_checksum(&checksum) && checksum_of(&bytes) == checksum;
            if !valid {
                report.corrupt.push(checksum.clone());
            }
            report.total_bytes += size;
            report.entries.push(CachedModel {
                checksum,
                path,
                size,
                valid,
            });
        }
    }
    if let Ok(read_dir) = std::fs::read_dir(cache_dir.join("registries")) {
        let mut directories: Vec<PathBuf> = read_dir
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        directories.sort();
        for directory in directories {
            let base = std::fs::read_to_string(directory.join("base.txt"))
                .ok()
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
                .unwrap_or_default();
            report.registries.push(CachedRegistry {
                base,
                index_present: directory.join("index.yaml").is_file(),
                transparency_present: directory.join("transparency.yaml").is_file(),
                directory,
            });
        }
    }
    report
}

/// A JSON summary of a cache report for the CLI, FFI and MCP.
pub fn cache_report_json(report: &RegistryCacheReport) -> Json {
    json!({
        "cache_dir": report.cache_dir.as_ref().map(|path| path.display().to_string()),
        "entries": report.entries.iter().map(|entry| json!({
            "checksum": entry.checksum,
            "path": entry.path.display().to_string(),
            "size": entry.size,
            "valid": entry.valid,
        })).collect::<Vec<Json>>(),
        "registries": report.registries.iter().map(|registry| json!({
            "base": registry.base,
            "directory": registry.directory.display().to_string(),
            "index": registry.index_present,
            "transparency": registry.transparency_present,
        })).collect::<Vec<Json>>(),
        "total_bytes": report.total_bytes,
        "corrupt": report.corrupt,
    })
}

/// A JSON summary of a verification report for the CLI, FFI and MCP.
pub fn verification_json(report: &RegistryVerification) -> Json {
    json!({
        "registry": report.registry,
        "entries": report.entries,
        "transparency": report.transparency,
        "transparency_head": report.transparency_head,
        "transparency_records": report.transparency_records,
        "index_checksum": report.index_checksum,
        "from_cache": report.from_cache,
        "module": report.module,
        "version": report.version,
        "checksum": report.checksum,
        "cached": report.cached,
    })
}

/// The parsed local registry index and transparency state.
pub(crate) struct LocalRegistryIndex {
    pub entries: Vec<IndexEntry>,
    pub transparency: TransparencyState,
    pub head: Option<String>,
}

/// Read and parse the local registry index and transparency record when the
/// directory carries an index; `Ok(None)` when it has none (directory-scan
/// fallback).
pub(crate) fn local_registry_index(
    directory: &Path,
) -> Result<Option<LocalRegistryIndex>, Diagnostic> {
    let index_path = directory.join("index.yaml");
    if !index_path.is_file() {
        return Ok(None);
    }
    let bytes = std::fs::read(&index_path).map_err(|error| {
        index_diagnostic(
            &index_path.display().to_string(),
            format!(
                "the registry index {} cannot be read: {error}",
                index_path.display()
            ),
        )
    })?;
    let entries = parse_registry_index(&bytes, &index_path.display().to_string())?;
    let transparency_path = directory.join("transparency.yaml");
    if !transparency_path.is_file() {
        return Ok(Some(LocalRegistryIndex {
            entries,
            transparency: TransparencyState::Absent,
            head: None,
        }));
    }
    let tbytes = std::fs::read(&transparency_path).map_err(|error| {
        verification_diagnostic(
            None,
            format!(
                "the transparency record {} cannot be read: {error}",
                transparency_path.display()
            ),
        )
    })?;
    let report =
        verify_transparency_bytes(&tbytes, &entries, &transparency_path.display().to_string())?;
    Ok(Some(LocalRegistryIndex {
        entries,
        transparency: TransparencyState::Verified,
        head: Some(report.head),
    }))
}

#[cfg(test)]
pub(crate) mod test_support {
    //! A tiny loopback HTTP server for the remote registry tests.

    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::Duration;

    /// A loopback HTTP server serving a fixed route table.
    pub struct TestServer {
        /// The base URL (`http://127.0.0.1:<port>`).
        pub base: String,
        requests: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        handle: Option<JoinHandle<()>>,
    }

    impl TestServer {
        /// Start a server with `routes` (path to body).
        pub fn start(routes: BTreeMap<String, Vec<u8>>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("the test server binds");
            let address = listener.local_addr().expect("the test server address");
            listener
                .set_nonblocking(true)
                .expect("the test server is non-blocking");
            let thread_routes = Arc::new(Mutex::new(routes));
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let thread_requests = Arc::clone(&requests);
            let thread_stop = Arc::clone(&stop);
            let handle = std::thread::spawn(move || loop {
                if thread_stop.load(Ordering::SeqCst) {
                    return;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buffer = [0u8; 4096];
                        let read = stream.read(&mut buffer).unwrap_or(0);
                        let request = String::from_utf8_lossy(&buffer[..read]);
                        let path = request
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("/")
                            .to_string();
                        thread_requests.lock().unwrap().push(path.clone());
                        let body = thread_routes.lock().unwrap().get(&path).cloned();
                        let response = match body {
                                Some(body) => {
                                    let mut out = format!(
                                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        body.len()
                                    )
                                    .into_bytes();
                                    out.extend_from_slice(&body);
                                    out
                                }
                                None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
                            };
                        let _ = stream.write_all(&response);
                        let _ = stream.flush();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => return,
                }
            });
            Self {
                base: format!("http://{address}"),
                requests,
                stop,
                handle: Some(handle),
            }
        }

        /// The request paths received so far.
        pub fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }

        /// Stop serving and wait for the server thread.
        pub fn stop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

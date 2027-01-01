//! The model registry and the lockfile (Extension 1, *The model registry and
//! the lockfile*).
//!
//! A `use <module>` declaration without `from` resolves through the model
//! registry. The lookup order is:
//!
//! 1. a built-in module resolves before any remote lookup (a local registry
//!    directory that carries the module shadows it, as before);
//! 2. a lockfile entry pins the resolution: its recorded version and checksum
//!    are verified and its bytes are found at the recorded local location, in
//!    the local registry, in the content-addressed cache, or (when online) at
//!    the recorded URL;
//! 3. the explicit local registry directory (`SELAGRAPH_REGISTRY` or
//!    `--registry`), then a project-local `registry/` directory beside the
//!    document;
//! 4. the remote registry named by `SELAGRAPH_REGISTRY_URL` or
//!    `--registry-url` (the compiled [`DEFAULT_REGISTRY_URL`] is unset until
//!    the owner pins the canonical base URL), fetching `<base>/index.yaml`,
//!    verifying the optional `<base>/transparency.yaml` hash chain against the
//!    index, resolving the version constraint, fetching
//!    `<base>/<module>/<version>/model.selm`, verifying its SHA3-256 against
//!    the index (and the lockfile where pinned) and caching it by content
//!    address (`sha3-256:<hex>`) under the user cache directory;
//! 5. offline fallback: a network failure uses the cached index and the
//!    content-addressed model cache; with no cached copy the failure is a
//!    clear `SG-IO-002` diagnostic. `SELAGRAPH_OFFLINE` or `--offline`
//!    disables network access outright.
//!
//! The local registry layout is `<module>/<version>/model.selm`: each version
//! of a model is a directory named for its version holding its `model.selm`
//! file. Where the registry carries `index.yaml` (the selagraph-models
//! registry layout) the index is authoritative and every loaded model is
//! verified against its indexed checksum; a registry whose `transparency.yaml`
//! is present is verified against its hash chain as well.
//!
//! A version constraint is matched by components. `@1` admits every version
//! whose first component is `1` (`1.0.0`, `1.2.0`), `@1.2` admits every version
//! whose first two components are `1.2`, and a constraint of three or more
//! components (`@1.2.0`) is exact. The registry resolves the latest admitted
//! version by numeric component order; a `use` with no version admits every
//! version. An unresolvable model is `SG-Model-001`, a constraint that no
//! version satisfies is `SG-Model-003`, and both name the model and the
//! constraint.
//!
//! A resolution records the model, its version, its location and its checksum
//! (`sha3-256:<lowercase hex>` of the model file bytes). For a `from` location
//! that is a file path the location is recorded as written, the checksum is
//! the SHA3-256 of the file content, and the version is the one the `use`
//! statement declares (`@<version>` or `version: "<version>"`), or the
//! version of an existing lock entry, or `0.0.0` where neither names one. For
//! a registry-resolved model the location is the resolved `model.selm` path.
//!
//! The lockfile `selagraph.lock` sits in the document's directory: a YAML
//! mapping from module name to its `version`, `location` and `checksum`. A
//! locked model whose bytes hash to another checksum is `SG-Model-002` and the
//! model is not loaded. A malformed lockfile is `SG-IO-003`. The lockfile is
//! written with entries sorted by module name and the fields in the order
//! `version`, `location`, `checksum`, so the same inputs always produce the
//! same bytes.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use sha3::{Digest, Sha3_256};

use crate::core::{Diagnostic, Document};
use crate::lml::{self, UseStatement};

mod remote;

pub use remote::{
    cache_report, cache_report_json, default_cache_dir, verification_json, CachedModel,
    CachedRegistry, RegistryCacheReport, RegistryConfig, RegistryVerification, TransparencyState,
    DEFAULT_REGISTRY_URL, OFFLINE_ENV, REGISTRY_CACHE_ENV, REGISTRY_URL_ENV,
};
pub(crate) use remote::{is_http_url as registry_is_http_url, verify_local, verify_remote};

/// The name of the lockfile written next to a document.
pub const LOCKFILE_NAME: &str = "selagraph.lock";

/// The version a resolution records when neither the `use` declaration nor an
/// existing lock entry names one.
pub const DEFAULT_VERSION: &str = "0.0.0";

/// The environment variable naming the local registry directory.
pub const REGISTRY_ENV: &str = "SELAGRAPH_REGISTRY";

/// Serializes tests that read or write the process-wide [`REGISTRY_ENV`]
/// variable, so a test parsing a bare `use` import does not observe a registry
/// another test set while it runs.
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
    /// The per-thread registry configuration installed by [`with_config`]
    /// (the C ABI options, the MCP tool options and tests).
    static THREAD_CONFIG: RefCell<Vec<RegistryConfig>> = const { RefCell::new(Vec::new()) };
}

/// The process-wide registry configuration installed by the command line or
/// the MCP server startup (`--registry`, `--registry-url`,
/// `SELAGRAPH_REGISTRY`, ...).
static PROCESS_CONFIG: OnceLock<RwLock<Option<RegistryConfig>>> = OnceLock::new();

fn process_config() -> &'static RwLock<Option<RegistryConfig>> {
    PROCESS_CONFIG.get_or_init(|| RwLock::new(None))
}

/// Install the process-wide registry configuration of the command line or the
/// MCP server; the environment is used when nothing is installed.
pub fn install_config(config: RegistryConfig) {
    let mut slot = process_config()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = Some(config);
}

/// Clear a process-wide configuration installed by [`install_config`].
pub fn clear_installed_config() {
    let mut slot = process_config()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = None;
}

/// The effective registry configuration: the thread-local override of
/// [`with_config`], else the installed process configuration, else the
/// environment.
pub fn effective_config() -> RegistryConfig {
    if let Some(config) = THREAD_CONFIG.with(|slot| slot.borrow().last().cloned()) {
        return config;
    }
    if let Some(config) = process_config()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
    {
        return config;
    }
    RegistryConfig::from_env()
}

/// Run `f` with `config` as the registry configuration of this thread,
/// restoring the previous configuration afterwards (even on panic).
pub fn with_config<T>(config: RegistryConfig, f: impl FnOnce() -> T) -> T {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            THREAD_CONFIG.with(|slot| {
                slot.borrow_mut().pop();
            });
        }
    }
    THREAD_CONFIG.with(|slot| slot.borrow_mut().push(config));
    let _guard = Guard;
    f()
}

/// A lockfile entry: the version, location and checksum a model resolved to
/// (Extension 1, *The lockfile*).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LockEntry {
    /// The resolved version of the model.
    pub version: String,
    /// Where the model resolved: the location as written in a `use`
    /// declaration, the path of a local registry model's `model.selm`, or the
    /// URL of a remote registry model. A URL location resolves offline from
    /// the content-addressed cache by the lockfile checksum.
    pub location: String,
    /// The canonical checksum of the model: `sha3-256:<lowercase hex>`.
    pub checksum: String,
    /// The canonical LML profile the package belongs to, where it declares one
    /// (`primmel`, `selm`).
    pub profile: Option<String>,
    /// The profile edition the lockfile pins, where the package declares one.
    pub edition: Option<String>,
}

/// The profile pin of a resolved model: its profile prefix and edition where
/// its canonical LML source declares one.
fn package_profile_pin(bytes: &[u8]) -> (Option<String>, Option<String>) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return (None, None);
    };
    if crate::primmel::source_declares_primmel(text) {
        return (
            Some(crate::profile::PRIMMEL_PROFILE_PREFIX.to_string()),
            Some(crate::profile::PRIMMEL_PROFILE_VERSION.to_string()),
        );
    }
    if text.contains(crate::profile::SELM_PROFILE_URI) || text.contains("require \"selm/") {
        return (
            Some(crate::profile::SELM_PROFILE_PREFIX.to_string()),
            Some(crate::profile::SELM_PROFILE_VERSION.to_string()),
        );
    }
    (None, None)
}

/// The canonical checksum of `bytes`: `sha3-256:<lowercase hex>`.
pub fn checksum_of(bytes: &[u8]) -> String {
    let mut hasher = Sha3_256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity("sha3-256:".len() + digest.len() * 2);
    out.push_str("sha3-256:");
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Read a lockfile: a YAML mapping from module name to a `version`,
/// `location` and `checksum` entry.
///
/// A missing, unreadable or malformed lockfile is a diagnostic (`SG-IO-003`).
pub fn read_lockfile(path: &Path) -> Result<BTreeMap<String, LockEntry>, Vec<Diagnostic>> {
    let text = match crate::vfs::read_to_string(path) {
        Some(text) => text,
        None => std::fs::read_to_string(path).map_err(|error| {
            vec![lock_diagnostic(
                path,
                format!("the lockfile {} cannot be read: {error}", path.display()),
            )]
        })?,
    };
    parse_lockfile(path, &text)
}

/// The lockfile text for `entries`: a YAML mapping from module name to its
/// `version`, `location` and `checksum`, entries sorted by module name and the
/// fields in the order `version`, `location`, `checksum`, ending with a
/// newline. The same entries always produce the same text; `path` is named in
/// a serialization diagnostic.
pub fn lockfile_text(
    path: &Path,
    entries: &BTreeMap<String, LockEntry>,
) -> Result<String, Vec<Diagnostic>> {
    let mut root = serde_yaml_ng::Mapping::new();
    for (module, entry) in entries {
        let mut fields = serde_yaml_ng::Mapping::new();
        fields.insert(
            serde_yaml_ng::Value::String("version".to_string()),
            serde_yaml_ng::Value::String(entry.version.clone()),
        );
        fields.insert(
            serde_yaml_ng::Value::String("location".to_string()),
            serde_yaml_ng::Value::String(entry.location.clone()),
        );
        fields.insert(
            serde_yaml_ng::Value::String("checksum".to_string()),
            serde_yaml_ng::Value::String(entry.checksum.clone()),
        );
        if let Some(profile) = &entry.profile {
            fields.insert(
                serde_yaml_ng::Value::String("profile".to_string()),
                serde_yaml_ng::Value::String(profile.clone()),
            );
        }
        if let Some(edition) = &entry.edition {
            fields.insert(
                serde_yaml_ng::Value::String("edition".to_string()),
                serde_yaml_ng::Value::String(edition.clone()),
            );
        }
        root.insert(
            serde_yaml_ng::Value::String(module.clone()),
            serde_yaml_ng::Value::Mapping(fields),
        );
    }
    let text = serde_yaml_ng::to_string(&serde_yaml_ng::Value::Mapping(root)).map_err(|error| {
        vec![lock_diagnostic(
            path,
            format!(
                "the lockfile {} cannot be serialized: {error}",
                path.display()
            ),
        )]
    })?;
    Ok(if text.ends_with('\n') {
        text
    } else {
        format!("{text}\n")
    })
}

/// Write a lockfile at `path` and return its text.
///
/// Entries are sorted by module name and each entry writes the fields in the
/// order `version`, `location`, `checksum`, so the same entries always produce
/// the same bytes.
pub fn write_lockfile(
    path: &Path,
    entries: &BTreeMap<String, LockEntry>,
) -> Result<String, Vec<Diagnostic>> {
    let text = lockfile_text(path, entries)?;
    std::fs::write(path, &text).map_err(|error| {
        vec![lock_diagnostic(
            path,
            format!("the lockfile {} cannot be written: {error}", path.display()),
        )]
    })?;
    Ok(text)
}

/// The path of the lockfile of the document in `base`.
pub fn lockfile_path(base: &Path) -> PathBuf {
    base.join(LOCKFILE_NAME)
}

/// The lockfile entries of the document in `base`, or an empty map when there
/// is no lockfile. A malformed lockfile is pushed to `diagnostics`.
pub fn read_lockfile_for(
    base: Option<&Path>,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeMap<String, LockEntry> {
    let Some(base) = base else {
        return BTreeMap::new();
    };
    let path = lockfile_path(base);
    let present = crate::vfs::is_file(&path).unwrap_or_else(|| path.is_file());
    if !present {
        return BTreeMap::new();
    }
    match read_lockfile(&path) {
        Ok(entries) => entries,
        Err(errors) => {
            diagnostics.extend(errors);
            BTreeMap::new()
        }
    }
}

/// Whether `constraint` admits `version`: a prefix match on components, exact
/// when the constraint has three or more components (`@1` admits `1.2.0`,
/// `@1.2` admits `1.2.0`, `@1.2.0` admits only `1.2.0`). A leading `^`, `~` or
/// `=` is accepted and ignored.
pub fn version_matches(constraint: &str, version: &str) -> bool {
    let constraint = constraint.trim().trim_start_matches(['^', '~', '=']);
    if constraint.is_empty() {
        return true;
    }
    let constraint_parts: Vec<&str> = constraint.split('.').collect();
    let version_parts: Vec<&str> = version.trim().split('.').collect();
    if constraint_parts.len() >= 3 {
        return version_parts.len() == constraint_parts.len()
            && constraint_parts
                .iter()
                .zip(&version_parts)
                .all(|(left, right)| left == right);
    }
    version_parts.len() >= constraint_parts.len()
        && constraint_parts
            .iter()
            .zip(&version_parts)
            .all(|(left, right)| left == right)
}

/// A model resolved to a file, with the bytes read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedModel {
    /// The module name the document imports.
    pub module: String,
    /// The resolved version.
    pub version: String,
    /// The recorded location: the `from` location as written, the path of a
    /// local registry model's `model.selm`, or the URL of a remote registry
    /// model.
    pub location: String,
    /// The checksum of the model bytes: `sha3-256:<lowercase hex>`.
    pub checksum: String,
    /// The file the model was read from.
    pub path: PathBuf,
    /// The model file bytes.
    pub bytes: Vec<u8>,
}

/// What resolving one `use` declaration produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportResolution {
    /// The declaration resolved to a model file, verified against the
    /// lockfile where one holds an entry for the module.
    Resolved(ResolvedModel),
    /// The declaration is not resolved here: a built-in module, a location
    /// that is not a model path, or an unknown module with no registry and no
    /// readable lock entry.
    Skipped,
}

/// Resolve a `use` declaration: a `from` location is a file path relative to
/// `base`; a named module resolves through the lockfile, the local registry
/// (`SELAGRAPH_REGISTRY`, `--registry` or a project-local `registry/` beside
/// the document), or the remote registry (`SELAGRAPH_REGISTRY_URL`,
/// `--registry-url`).
///
/// A locked model whose bytes do not match the lock entry's checksum is
/// `SG-Model-002` and the model is not loaded. A locked version that does not
/// satisfy the declared constraint is `SG-Model-003`.
pub fn resolve_import(
    statement: &UseStatement,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
) -> Result<ImportResolution, Diagnostic> {
    let config = effective_config();
    resolve_import_with_config(statement, base, lock, &config)
}

#[cfg(test)]
pub(crate) fn resolve_import_with_registry(
    statement: &UseStatement,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
    registry: Option<&Path>,
) -> Result<ImportResolution, Diagnostic> {
    let config = RegistryConfig {
        local: registry.map(Path::to_path_buf),
        url: None,
        cache_dir: None,
        offline: true,
        url_explicit: false,
    };
    resolve_import_with_config(statement, base, lock, &config)
}

pub(crate) fn resolve_import_with_config(
    statement: &UseStatement,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
    config: &RegistryConfig,
) -> Result<ImportResolution, Diagnostic> {
    match resolve_import_details(statement, base, lock, config)? {
        Some(details) => Ok(ImportResolution::Resolved(details.model)),
        None => Ok(ImportResolution::Skipped),
    }
}

/// A resolution with the provenance of the bytes (the source that supplied
/// the model, the transparency status and whether the content-addressed
/// cache served the bytes).
#[derive(Debug, Clone)]
pub struct ResolutionDetails {
    /// The resolved model.
    pub model: ResolvedModel,
    /// The registry source that served the model.
    pub source: RegistrySource,
    /// The transparency record status of the registry looked up.
    pub transparency: TransparencyState,
    /// The head hash of the transparency record where verified.
    pub transparency_head: Option<String>,
    /// Whether the content-addressed cache served the model bytes.
    pub cached: bool,
    /// The registry base URL or directory looked up, where applicable.
    pub registry: Option<String>,
}

/// The source a model resolution came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrySource {
    /// An explicit `from "<path>"` location.
    Path,
    /// A lockfile pin resolved from its recorded local location or the cache.
    Lockfile,
    /// The explicit local registry directory (`SELAGRAPH_REGISTRY` /
    /// `--registry`).
    LocalRegistry,
    /// The project-local `registry/` directory beside the document.
    ProjectRegistry,
    /// The content-addressed cache served the model bytes.
    Cache,
    /// The remote registry served the model bytes.
    Remote,
}

impl RegistrySource {
    /// The report name of the source.
    pub fn as_str(self) -> &'static str {
        match self {
            RegistrySource::Path => "path",
            RegistrySource::Lockfile => "lockfile",
            RegistrySource::LocalRegistry => "local-registry",
            RegistrySource::ProjectRegistry => "project-registry",
            RegistrySource::Cache => "cache",
            RegistrySource::Remote => "remote",
        }
    }
}

fn resolve_import_details(
    statement: &UseStatement,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
    config: &RegistryConfig,
) -> Result<Option<ResolutionDetails>, Diagnostic> {
    if let Some(from) = statement.from.as_deref() {
        if !lml::is_import_path(from) {
            return Ok(None);
        }
        let model = resolve_from_location(statement, from, base, lock)?;
        return Ok(Some(ResolutionDetails {
            model,
            source: RegistrySource::Path,
            transparency: TransparencyState::NotChecked,
            transparency_head: None,
            cached: false,
            registry: None,
        }));
    }
    let local_dirs = local_registry_dirs(base, config);
    if crate::modules::ModuleLibrary::builtin().has_module(&statement.module) {
        let registry_has_module = local_dirs
            .iter()
            .any(|(directory, _)| directory.join(&statement.module).is_dir());
        if !registry_has_module && !lock.contains_key(&statement.module) {
            return Ok(None);
        }
    }
    resolve_named_details(
        &statement.module,
        statement.version.as_deref(),
        base,
        lock,
        config,
    )
}

/// Resolve every model import the document declares into lockfile entries,
/// verifying them against `existing`, without reading or writing a lockfile.
///
/// The entries are keyed by module name, sorted by the map. A resolution
/// failure or a checksum mismatch is reported as the diagnostic of the import
/// (`SG-Model-*`, `SG-IO-*`, `SG-Unresolved-*`) and the result is `Err` with
/// every diagnostic of the document's imports; a declaration that resolves to
/// nothing (`ImportResolution::Skipped`) contributes no entry.
pub fn resolve_lock_entries(
    base: Option<&Path>,
    document: &Document,
    existing: &BTreeMap<String, LockEntry>,
) -> Result<BTreeMap<String, LockEntry>, Vec<Diagnostic>> {
    let mut entries = BTreeMap::new();
    let mut diagnostics = Vec::new();
    for statement in lml::collect_use_statements(&document.root) {
        match resolve_import(&statement, base, existing) {
            Ok(ImportResolution::Resolved(model)) => {
                let (profile, edition) = package_profile_pin(&model.bytes);
                entries.insert(
                    statement.module.clone(),
                    LockEntry {
                        version: model.version,
                        location: model.location,
                        checksum: model.checksum,
                        profile,
                        edition,
                    },
                );
            }
            Ok(ImportResolution::Skipped) => {}
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    if diagnostics.is_empty() {
        Ok(entries)
    } else {
        Err(diagnostics)
    }
}

/// Resolve every model import the document declares, verify the existing
/// lockfile entries, and write `selagraph.lock` in `base`.
///
/// A resolution failure or a checksum mismatch is pushed to `diagnostics` and
/// the lockfile is not written.
pub fn lock(base: &Path, document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    let lock_path = lockfile_path(base);
    let mut existing = BTreeMap::new();
    let present = crate::vfs::is_file(&lock_path).unwrap_or_else(|| lock_path.is_file());
    if present {
        match read_lockfile(&lock_path) {
            Ok(entries) => existing = entries,
            Err(errors) => {
                diagnostics.extend(errors);
                return;
            }
        }
    }
    let entries = match resolve_lock_entries(Some(base), document, &existing) {
        Ok(entries) => entries,
        Err(errors) => {
            diagnostics.extend(errors);
            return;
        }
    };
    if let Err(errors) = write_lockfile(&lock_path, &entries) {
        diagnostics.extend(errors);
    }
}

fn parse_lockfile(path: &Path, text: &str) -> Result<BTreeMap<String, LockEntry>, Vec<Diagnostic>> {
    let value: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).map_err(|error| {
        vec![lock_diagnostic(
            path,
            format!("the lockfile {} is not valid YAML: {error}", path.display()),
        )]
    })?;
    let mapping = match value {
        serde_yaml_ng::Value::Null => return Ok(BTreeMap::new()),
        serde_yaml_ng::Value::Mapping(mapping) => mapping,
        other => {
            return Err(vec![lock_diagnostic(
                path,
                format!(
                    "the lockfile {} must map model names to entries, got {}",
                    path.display(),
                    describe_yaml(&other)
                ),
            )])
        }
    };
    let mut entries = BTreeMap::new();
    for (key, value) in mapping {
        let Some(module) = key.as_str() else {
            return Err(vec![lock_diagnostic(
                path,
                format!(
                    "the lockfile {} has a non-string module name: {}",
                    path.display(),
                    describe_yaml(&key)
                ),
            )]);
        };
        let Some(fields) = value.as_mapping() else {
            return Err(vec![lock_diagnostic(
                path,
                format!(
                    "the lockfile {}: entry `{module}` must be a mapping, got {}",
                    path.display(),
                    describe_yaml(&value)
                ),
            )]);
        };
        for field in fields.keys() {
            let Some(name) = field.as_str() else {
                return Err(vec![lock_diagnostic(
                    path,
                    format!(
                        "the lockfile {}: entry `{module}` has a non-string field name",
                        path.display()
                    ),
                )]);
            };
            if !matches!(
                name,
                "version" | "location" | "checksum" | "profile" | "edition"
            ) {
                return Err(vec![lock_diagnostic(
                    path,
                    format!(
                        "the lockfile {}: entry `{module}` has an unknown field `{name}`",
                        path.display()
                    ),
                )]);
            }
        }
        let version = lock_field(path, module, fields, "version")?;
        let location = lock_field(path, module, fields, "location")?;
        let checksum = lock_field(path, module, fields, "checksum")?;
        let profile = lock_optional_field(path, module, fields, "profile")?;
        let edition = lock_optional_field(path, module, fields, "edition")?;
        entries.insert(
            module.to_string(),
            LockEntry {
                version,
                location,
                checksum,
                profile,
                edition,
            },
        );
    }
    Ok(entries)
}

fn lock_field(
    path: &Path,
    module: &str,
    fields: &serde_yaml_ng::Mapping,
    field: &str,
) -> Result<String, Vec<Diagnostic>> {
    match fields.get(field) {
        Some(serde_yaml_ng::Value::String(value)) => Ok(value.clone()),
        Some(other) => Err(vec![lock_diagnostic(
            path,
            format!(
                "the lockfile {}: `{module}.{field}` must be a string, got {}",
                path.display(),
                describe_yaml(other)
            ),
        )]),
        None => Err(vec![lock_diagnostic(
            path,
            format!(
                "the lockfile {}: entry `{module}` has no `{field}` field",
                path.display()
            ),
        )]),
    }
}

fn lock_optional_field(
    path: &Path,
    module: &str,
    fields: &serde_yaml_ng::Mapping,
    field: &str,
) -> Result<Option<String>, Vec<Diagnostic>> {
    match fields.get(field) {
        None => Ok(None),
        Some(serde_yaml_ng::Value::String(value)) => Ok(Some(value.clone())),
        Some(other) => Err(vec![lock_diagnostic(
            path,
            format!(
                "the lockfile {}: `{module}.{field}` must be a string, got {}",
                path.display(),
                describe_yaml(other)
            ),
        )]),
    }
}

fn describe_yaml(value: &serde_yaml_ng::Value) -> String {
    match value {
        serde_yaml_ng::Value::Null => "null".to_string(),
        serde_yaml_ng::Value::Bool(flag) => format!("a boolean `{flag}`"),
        serde_yaml_ng::Value::Number(number) => format!("a number `{number}`"),
        serde_yaml_ng::Value::String(text) => format!("a string `{text}`"),
        serde_yaml_ng::Value::Sequence(_) => "a sequence".to_string(),
        serde_yaml_ng::Value::Mapping(_) => "a mapping".to_string(),
        _ => "another value".to_string(),
    }
}

fn lock_diagnostic(path: &Path, message: String) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-IO-003".to_string(),
        path: path.display().to_string(),
        slot: None,
        value: None,
        message,
        span: None,
    }
}

fn resolve_from_location(
    statement: &UseStatement,
    from: &str,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
) -> Result<ResolvedModel, Diagnostic> {
    let path = resolve_path(&statement.module, from, base)?;
    let bytes = read_model_bytes(&path).map_err(|error| {
        lml::import_diagnostic(
            "SG-IO-002",
            from,
            format!(
                "`use {} from \"{from}\"`: {} cannot be read: {error}",
                statement.module,
                path.display()
            ),
        )
    })?;
    let checksum = checksum_of(&bytes);
    if let Some(entry) = lock.get(&statement.module) {
        verify_locked(
            &statement.module,
            from,
            statement.version.as_deref(),
            entry,
            &checksum,
        )?;
    }
    let version = statement
        .version
        .clone()
        .or_else(|| {
            lock.get(&statement.module)
                .map(|entry| entry.version.clone())
        })
        .unwrap_or_else(|| DEFAULT_VERSION.to_string());
    Ok(ResolvedModel {
        module: statement.module.clone(),
        version,
        location: from.to_string(),
        checksum,
        path,
        bytes,
    })
}

/// The local registry directories in precedence order: the explicit
/// `SELAGRAPH_REGISTRY` / `--registry` directory, then the project-local
/// `registry/` directory beside the document.
pub(crate) fn local_registry_dirs(
    base: Option<&Path>,
    config: &RegistryConfig,
) -> Vec<(PathBuf, RegistrySource)> {
    let mut directories = Vec::new();
    if let Some(local) = &config.local {
        directories.push((local.clone(), RegistrySource::LocalRegistry));
    }
    if let Some(base) = base {
        let project = base.join("registry");
        if project.is_dir() && config.local.as_ref() != Some(&project) {
            directories.push((project, RegistrySource::ProjectRegistry));
        }
    }
    directories
}

fn resolve_named_details(
    module: &str,
    constraint: Option<&str>,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
    config: &RegistryConfig,
) -> Result<Option<ResolutionDetails>, Diagnostic> {
    if let Some(entry) = lock.get(module) {
        return resolve_locked_details(module, constraint, entry, base, config).map(Some);
    }
    let mut first_error: Option<Diagnostic> = None;
    for (directory, source) in local_registry_dirs(base, config) {
        match resolve_local_registry(module, constraint, &directory) {
            Ok(local) => {
                return Ok(Some(ResolutionDetails {
                    model: local.model,
                    source,
                    transparency: local.transparency,
                    transparency_head: local.head,
                    cached: false,
                    registry: Some(directory.display().to_string()),
                }));
            }
            Err(error) if error.code == "SG-Model-001" => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
            Err(error) => return Err(error),
        }
    }
    if config.url.is_some() {
        if let Some(resolved) = remote::resolve_remote(module, constraint, config)? {
            return Ok(Some(ResolutionDetails {
                model: resolved.model,
                source: if resolved.cached {
                    RegistrySource::Cache
                } else {
                    RegistrySource::Remote
                },
                transparency: resolved.transparency,
                transparency_head: resolved.transparency_head,
                cached: resolved.cached,
                registry: Some(resolved.registry),
            }));
        }
    }
    match first_error {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

struct LocalResolution {
    model: ResolvedModel,
    transparency: TransparencyState,
    head: Option<String>,
}

fn resolve_local_registry(
    module: &str,
    constraint: Option<&str>,
    registry: &Path,
) -> Result<LocalResolution, Diagnostic> {
    if let Some(local_index) = remote::local_registry_index(registry)? {
        let entries = local_index.entries;
        let transparency = local_index.transparency;
        let head = local_index.head;
        let module_entries: Vec<&remote::IndexEntry> = entries
            .iter()
            .filter(|entry| entry.module == module)
            .collect();
        if module_entries.is_empty() {
            return Err(registry_diagnostic(
                "SG-Model-001",
                module,
                constraint,
                format!(
                    "the model `{module}` does not resolve in the registry `{}` for version constraint `{}`",
                    registry.display(),
                    constraint_label(constraint)
                ),
            ));
        }
        let mut matching: Vec<&remote::IndexEntry> = module_entries
            .into_iter()
            .filter(|entry| {
                constraint.is_none_or(|constraint| version_matches(constraint, &entry.version))
            })
            .collect();
        if matching.is_empty() {
            let mut available: Vec<String> = entries
                .iter()
                .filter(|entry| entry.module == module)
                .map(|entry| entry.version.clone())
                .collect();
            available.sort();
            return Err(registry_diagnostic(
                "SG-Model-003",
                module,
                constraint,
                format!(
                    "no version of the model `{module}` in the registry `{}` satisfies the constraint `{}` (available: {})",
                    registry.display(),
                    constraint_label(constraint),
                    available.join(", ")
                ),
            ));
        }
        matching.sort_by(|left, right| {
            compare_versions(&left.version, &right.version)
                .then_with(|| left.version.cmp(&right.version))
        });
        let entry = matching.pop().expect("a matching version is present");
        let path = remote::local_entry_path(registry, entry);
        if !path.is_file() {
            return Err(lml::import_diagnostic(
                "SG-IO-002",
                &path.display().to_string(),
                format!(
                    "`use {module}`: the registry model {} does not exist",
                    path.display()
                ),
            ));
        }
        let bytes = read_model_bytes(&path).map_err(|error| {
            lml::import_diagnostic(
                "SG-IO-002",
                &path.display().to_string(),
                format!(
                    "`use {module}`: the registry model {} cannot be read: {error}",
                    path.display()
                ),
            )
        })?;
        let checksum = checksum_of(&bytes);
        if checksum != entry.checksum {
            return Err(index_checksum_mismatch(
                module,
                &path.display().to_string(),
                &entry.checksum,
                &checksum,
            ));
        }
        let location = path.display().to_string();
        return Ok(LocalResolution {
            model: ResolvedModel {
                module: module.to_string(),
                version: entry.version.clone(),
                location,
                checksum,
                path,
                bytes,
            },
            transparency,
            head,
        });
    }
    let module_dir = registry.join(module);
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&module_dir) {
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        paths.sort();
        for path in paths {
            if !path.is_dir() {
                continue;
            }
            let Some(version) = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let model = path.join("model.selm");
            if model.is_file() {
                candidates.push((version, model));
            }
        }
    }
    if candidates.is_empty() {
        return Err(registry_diagnostic(
            "SG-Model-001",
            module,
            constraint,
            format!(
                "the model `{module}` does not resolve in the registry for version constraint `{}`",
                constraint_label(constraint)
            ),
        ));
    }
    let mut matching: Vec<(String, PathBuf)> = candidates
        .into_iter()
        .filter(|(version, _)| {
            constraint.is_none_or(|constraint| version_matches(constraint, version))
        })
        .collect();
    if matching.is_empty() {
        let mut available: Vec<String> = std::fs::read_dir(&module_dir)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                (path.is_dir() && path.join("model.selm").is_file())
                    .then(|| entry.file_name().to_string_lossy().into_owned())
            })
            .collect();
        available.sort();
        return Err(registry_diagnostic(
            "SG-Model-003",
            module,
            constraint,
            format!(
                "no version of the model `{module}` in the registry satisfies the constraint `{}` (available: {})",
                constraint_label(constraint),
                available.join(", ")
            ),
        ));
    }
    matching.sort_by(|left, right| {
        compare_versions(&left.0, &right.0).then_with(|| left.0.cmp(&right.0))
    });
    let (version, path) = matching.pop().expect("a matching version is present");
    let bytes = read_model_bytes(&path).map_err(|error| {
        lml::import_diagnostic(
            "SG-IO-002",
            &path.display().to_string(),
            format!(
                "`use {module}`: the registry model {} cannot be read: {error}",
                path.display()
            ),
        )
    })?;
    let checksum = checksum_of(&bytes);
    let location = path.display().to_string();
    Ok(LocalResolution {
        model: ResolvedModel {
            module: module.to_string(),
            version,
            location,
            checksum,
            path,
            bytes,
        },
        transparency: TransparencyState::NotChecked,
        head: None,
    })
}

fn resolve_locked_details(
    module: &str,
    constraint: Option<&str>,
    entry: &LockEntry,
    base: Option<&Path>,
    config: &RegistryConfig,
) -> Result<ResolutionDetails, Diagnostic> {
    if let Some(constraint) = constraint {
        if !version_matches(constraint, &entry.version) {
            return Err(version_unsatisfied(
                module,
                constraint,
                &format!("the locked version `{}` does not satisfy it", entry.version),
            ));
        }
    }
    // 1. The recorded location as a readable path, relative to the document.
    if let Some(path) = readable_location(&entry.location, base) {
        let bytes = read_model_bytes(&path).map_err(|error| {
            lml::import_diagnostic(
                "SG-IO-002",
                &entry.location,
                format!(
                    "`use {module}`: the locked model {} cannot be read: {error}",
                    path.display()
                ),
            )
        })?;
        let checksum = checksum_of(&bytes);
        verify_checksum(module, &entry.location, &entry.checksum, &checksum)?;
        return Ok(ResolutionDetails {
            model: ResolvedModel {
                module: module.to_string(),
                version: entry.version.clone(),
                location: entry.location.clone(),
                checksum,
                path,
                bytes,
            },
            source: RegistrySource::Lockfile,
            transparency: TransparencyState::NotChecked,
            transparency_head: None,
            cached: false,
            registry: None,
        });
    }
    // 2. A local registry that carries the locked version.
    for (directory, source) in local_registry_dirs(base, config) {
        match resolve_local_registry(module, Some(&entry.version), &directory) {
            Ok(local) => {
                verify_checksum(
                    module,
                    &entry.location,
                    &entry.checksum,
                    &local.model.checksum,
                )?;
                return Ok(ResolutionDetails {
                    model: ResolvedModel {
                        module: module.to_string(),
                        version: entry.version.clone(),
                        location: entry.location.clone(),
                        checksum: local.model.checksum,
                        path: local.model.path,
                        bytes: local.model.bytes,
                    },
                    source,
                    transparency: local.transparency,
                    transparency_head: local.head,
                    cached: false,
                    registry: Some(directory.display().to_string()),
                });
            }
            Err(error) if error.code == "SG-Model-002" => return Err(error),
            Err(_) => continue,
        }
    }
    // 3. The content-addressed cache, offline-capable by checksum.
    if let Some((path, bytes)) = remote::cache_read(config, &entry.checksum)? {
        return Ok(ResolutionDetails {
            model: ResolvedModel {
                module: module.to_string(),
                version: entry.version.clone(),
                location: entry.location.clone(),
                checksum: entry.checksum.clone(),
                path,
                bytes,
            },
            source: RegistrySource::Lockfile,
            transparency: TransparencyState::NotChecked,
            transparency_head: None,
            cached: true,
            registry: None,
        });
    }
    // 4. The remote registry, unless offline.
    let mut remote_errors: Vec<String> = Vec::new();
    if !config.offline {
        if remote::is_http_url(&entry.location) {
            match remote::fetch_model_bytes(&entry.location, module, &entry.checksum, config, false)
            {
                Ok((path, bytes, cached)) => {
                    return Ok(ResolutionDetails {
                        model: ResolvedModel {
                            module: module.to_string(),
                            version: entry.version.clone(),
                            location: entry.location.clone(),
                            checksum: entry.checksum.clone(),
                            path,
                            bytes,
                        },
                        source: if cached {
                            RegistrySource::Cache
                        } else {
                            RegistrySource::Remote
                        },
                        transparency: TransparencyState::NotChecked,
                        transparency_head: None,
                        cached,
                        registry: Some(entry.location.clone()),
                    });
                }
                Err(error) if error.code == "SG-Model-002" => return Err(error),
                Err(error) => remote_errors.push(error.message),
            }
        }
        if config.url.is_some() {
            match remote::load_registry_index(config) {
                Ok(Some(loaded)) => {
                    let index_entry = loaded.entries.iter().find(|candidate| {
                        candidate.module == module && candidate.version == entry.version
                    });
                    match index_entry {
                        Some(index_entry) => {
                            if index_entry.checksum != entry.checksum {
                                return Err(index_checksum_mismatch(
                                    module,
                                    &entry.location,
                                    &entry.checksum,
                                    &index_entry.checksum,
                                ));
                            }
                            let url = remote::model_url_for_entry(&loaded.base, index_entry);
                            match remote::fetch_model_bytes(
                                &url,
                                module,
                                &entry.checksum,
                                config,
                                false,
                            ) {
                                Ok((path, bytes, cached)) => {
                                    return Ok(ResolutionDetails {
                                        model: ResolvedModel {
                                            module: module.to_string(),
                                            version: entry.version.clone(),
                                            location: entry.location.clone(),
                                            checksum: entry.checksum.clone(),
                                            path,
                                            bytes,
                                        },
                                        source: if cached {
                                            RegistrySource::Cache
                                        } else {
                                            RegistrySource::Remote
                                        },
                                        transparency: loaded.transparency,
                                        transparency_head: loaded.transparency_head,
                                        cached,
                                        registry: Some(loaded.base),
                                    });
                                }
                                Err(error) if error.code == "SG-Model-002" => return Err(error),
                                Err(error) => remote_errors.push(error.message),
                            }
                        }
                        None => remote_errors.push(format!(
                            "the remote registry `{}` has no entry for `{module}@{}`",
                            loaded.base, entry.version
                        )),
                    }
                }
                Ok(None) => {}
                Err(error) if error.code == "SG-Model-002" => return Err(error),
                Err(error) => remote_errors.push(error.message),
            }
        }
    }
    // 5. A clear diagnostic of every source that was tried.
    let cache_path = config
        .cache_dir
        .as_ref()
        .and_then(|directory| remote::cache_path(directory, &entry.checksum));
    let cache_note = match cache_path {
        Some(path) => format!("no cached copy exists at {}", path.display()),
        None => "no content-addressed cache directory is configured".to_string(),
    };
    let offline_note = if config.offline {
        "offline mode is enabled; ".to_string()
    } else if remote_errors.is_empty() {
        String::new()
    } else {
        format!("remote fetch failed: {}; ", remote_errors.join("; "))
    };
    Err(lml::import_diagnostic(
        "SG-IO-002",
        &entry.location,
        format!(
            "the locked model `{module}` (version `{}`, location `{}`) cannot be resolved: the recorded location is not a readable file, no local registry provides the version, and {offline_note}{cache_note}",
            entry.version, entry.location
        ),
    ))
}

fn index_checksum_mismatch(
    module: &str,
    location: &str,
    expected: &str,
    actual: &str,
) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Model-002".to_string(),
        path: String::new(),
        slot: None,
        value: Some(module.to_string()),
        message: format!(
            "the registry checksum for model `{module}` is `{expected}`, but `{location}` has checksum `{actual}`"
        ),
        span: None,
    }
}

/// A registry resolution report for the CLI, FFI and MCP surfaces.
#[derive(Debug, Clone)]
pub struct RegistryResolution {
    /// The module name.
    pub module: String,
    /// The resolved version.
    pub version: String,
    /// The recorded location (a file path or URL).
    pub location: String,
    /// The verified SHA3-256 checksum.
    pub checksum: String,
    /// The file the verified bytes were read from (or the cache path).
    pub path: PathBuf,
    /// The verified model bytes.
    pub bytes: Vec<u8>,
    /// The registry source (`path`, `lockfile`, `local-registry`,
    /// `project-registry`, `cache` or `remote`).
    pub source: String,
    /// The transparency record status (`verified`, `absent` or
    /// `not-checked`).
    pub transparency: String,
    /// The head hash of the transparency record where verified.
    pub transparency_head: Option<String>,
    /// Whether the content-addressed cache served the bytes.
    pub cached: bool,
    /// Whether offline mode was in effect.
    pub offline: bool,
    /// The registry base URL or directory looked up, where applicable.
    pub registry: Option<String>,
}

/// Resolve a named model against the configured registry with an explicit
/// configuration, returning the full resolution report.
pub fn resolve_module_with_config(
    module: &str,
    constraint: Option<&str>,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
    config: &RegistryConfig,
) -> Result<RegistryResolution, Diagnostic> {
    let statement = UseStatement {
        module: module.to_string(),
        from: None,
        version: constraint.map(str::to_string),
    };
    match resolve_import_details(&statement, base, lock, config)? {
        Some(details) => Ok(RegistryResolution {
            module: details.model.module,
            version: details.model.version,
            location: details.model.location,
            checksum: details.model.checksum,
            path: details.model.path,
            bytes: details.model.bytes,
            source: details.source.as_str().to_string(),
            transparency: details.transparency.as_str().to_string(),
            transparency_head: details.transparency_head,
            cached: details.cached,
            offline: config.offline,
            registry: details.registry,
        }),
        None => Err(registry_diagnostic(
            "SG-Model-001",
            module,
            constraint,
            format!(
                "the model `{module}` does not resolve in any configured registry for version constraint `{}`",
                constraint_label(constraint)
            ),
        )),
    }
}

/// A JSON summary of a [`RegistryResolution`] for the CLI, FFI and MCP.
pub fn resolution_json(resolution: &RegistryResolution) -> serde_json::Value {
    serde_json::json!({
        "module": resolution.module,
        "version": resolution.version,
        "location": resolution.location,
        "checksum": resolution.checksum,
        "path": resolution.path.display().to_string(),
        "size": resolution.bytes.len(),
        "source": resolution.source,
        "transparency": resolution.transparency,
        "transparency_head": resolution.transparency_head,
        "cached": resolution.cached,
        "offline": resolution.offline,
        "registry": resolution.registry,
    })
}

/// Verify the configured registry (local registry first, then the
/// project-local `registry/` beside `base`, then the remote registry).
pub fn verify_registry(
    module: Option<&str>,
    constraint: Option<&str>,
    base: Option<&Path>,
    config: &RegistryConfig,
) -> Result<RegistryVerification, Diagnostic> {
    if let Some(local) = &config.local {
        return verify_local(module, constraint, local);
    }
    if let Some(base) = base {
        let project = base.join("registry");
        if project.is_dir() {
            return verify_local(module, constraint, &project);
        }
    }
    if config.url.is_some() {
        return verify_remote(module, constraint, config);
    }
    Err(lml::import_diagnostic(
        "SG-IO-002",
        "registry",
        "no registry is configured: set SELAGRAPH_REGISTRY or SELAGRAPH_REGISTRY_URL, or pass --registry or --registry-url".to_string(),
    ))
}

pub(crate) fn compare_versions(left: &str, right: &str) -> Ordering {
    let left_parts: Vec<&str> = left.split('.').collect();
    let right_parts: Vec<&str> = right.split('.').collect();
    let length = left_parts.len().max(right_parts.len());
    for index in 0..length {
        let a = left_parts.get(index).copied().unwrap_or("0");
        let b = right_parts.get(index).copied().unwrap_or("0");
        let ordering = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            _ => a.cmp(b),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.cmp(right)
}

fn verify_locked(
    module: &str,
    location: &str,
    constraint: Option<&str>,
    entry: &LockEntry,
    actual_checksum: &str,
) -> Result<(), Diagnostic> {
    verify_checksum(module, location, &entry.checksum, actual_checksum)?;
    if let Some(constraint) = constraint {
        if !version_matches(constraint, &entry.version) {
            return Err(version_unsatisfied(
                module,
                constraint,
                &format!("the locked version `{}` does not satisfy it", entry.version),
            ));
        }
    }
    Ok(())
}

fn verify_checksum(
    module: &str,
    location: &str,
    expected: &str,
    actual: &str,
) -> Result<(), Diagnostic> {
    if expected == actual {
        return Ok(());
    }
    Err(checksum_mismatch(module, location, expected, actual))
}

fn checksum_mismatch(module: &str, location: &str, expected: &str, actual: &str) -> Diagnostic {
    Diagnostic { constraint: None, suggestion: None,
        code: "SG-Model-002".to_string(),
        path: String::new(),
        slot: None,
        value: Some(module.to_string()),
        message: format!(
            "the lockfile checksum for model `{module}` is `{expected}`, but `{location}` has checksum `{actual}`"
        ),
        span: None,
    }
}

fn version_unsatisfied(module: &str, constraint: &str, detail: &str) -> Diagnostic {
    registry_diagnostic(
        "SG-Model-003",
        module,
        Some(constraint),
        format!(
            "the model `{module}` does not satisfy the version constraint `{constraint}`: {detail}"
        ),
    )
}

fn registry_diagnostic(
    code: &str,
    module: &str,
    constraint: Option<&str>,
    message: String,
) -> Diagnostic {
    let value = match constraint {
        Some(constraint) => format!("{module}@{constraint}"),
        None => module.to_string(),
    };
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: code.to_string(),
        path: String::new(),
        slot: None,
        value: Some(value),
        message,
        span: None,
    }
}

fn constraint_label(constraint: Option<&str>) -> &str {
    constraint.unwrap_or("any")
}

/// The file a `from` location names relative to `base`; `None` when the
/// location is relative and there is no base to resolve it against (the
/// declaration is `SG-Unresolved-003` whatever the filesystem holds).
pub(crate) fn from_path(from: &str, base: Option<&Path>) -> Option<PathBuf> {
    let path = Path::new(from);
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        base.map(|base| base.join(path))
    }
}

/// The file a recorded location names: an absolute path as written, a
/// relative one against `base`, or against the working directory when there
/// is no base.
pub(crate) fn model_path(location: &str, base: Option<&Path>) -> PathBuf {
    let path = Path::new(location);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        match base {
            Some(base) => base.join(path),
            None => path.to_path_buf(),
        }
    }
}

fn resolve_path(module: &str, from: &str, base: Option<&Path>) -> Result<PathBuf, Diagnostic> {
    let Some(resolved) = from_path(from, base) else {
        return Err(lml::import_diagnostic(
            "SG-Unresolved-003",
            from,
            format!(
                "`use {module} from \"{from}\"` cannot be resolved: \
                 the path is relative and no base directory is given"
            ),
        ));
    };
    if crate::vfs::is_file(&resolved).unwrap_or(false) {
        return Ok(resolved);
    }
    match std::fs::metadata(&resolved) {
        Ok(metadata) if metadata.is_file() => Ok(resolved),
        Ok(_) => Err(lml::import_diagnostic(
            "SG-IO-001",
            from,
            format!(
                "`use {module} from \"{from}\"`: {} is not a file",
                resolved.display()
            ),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(lml::import_diagnostic(
            "SG-IO-001",
            from,
            format!(
                "`use {module} from \"{from}\"`: the file {} does not exist",
                resolved.display()
            ),
        )),
        Err(error) => Err(lml::import_diagnostic(
            "SG-IO-002",
            from,
            format!(
                "`use {module} from \"{from}\"`: {} cannot be read: {error}",
                resolved.display()
            ),
        )),
    }
}

fn readable_location(location: &str, base: Option<&Path>) -> Option<PathBuf> {
    let resolved = model_path(location, base);
    if crate::vfs::is_file(&resolved).unwrap_or(false) || resolved.is_file() {
        Some(resolved)
    } else {
        None
    }
}

fn read_model_bytes(path: &Path) -> Result<Vec<u8>, std::io::Error> {
    if let Some(text) = crate::vfs::read_to_string(path) {
        return Ok(text.into_bytes());
    }
    std::fs::read(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let unique = NEXT.fetch_add(1, AtomicOrdering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-registry-{name}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("the temp directory is created");
        dir
    }

    const MODEL: &str = "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n";

    fn write_model(directory: &Path, name: &str, source: &str, marker: &str) -> PathBuf {
        let model_dir = directory.join(name);
        std::fs::create_dir_all(&model_dir).expect("the model directory is created");
        let path = model_dir.join("model.selm");
        std::fs::write(&path, format!("{source}// {marker}\n")).expect("the model is written");
        path
    }

    struct EnvGuard {
        key: &'static str,
        previous: Option<OsString>,
    }

    impl EnvGuard {
        fn set(key: &'static str, value: &Path) -> Self {
            let previous = std::env::var_os(key);
            std::env::set_var(key, value);
            EnvGuard { key, previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var(self.key, value),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[test]
    fn the_checksum_is_sha3_256_lowercase_hex() {
        assert_eq!(
            checksum_of(b""),
            "sha3-256:a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a"
        );
        assert_eq!(
            checksum_of(b"abc"),
            "sha3-256:3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
        );
        assert!(checksum_of(b"x").starts_with("sha3-256:"));
    }

    #[test]
    fn a_lockfile_round_trips_through_write_and_read() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("selagraph.lock");
        let mut entries = BTreeMap::new();
        entries.insert(
            "rice".to_string(),
            LockEntry {
                version: "1.2.0".to_string(),
                location: "https://models.selagraph.org/rice/1.2.0".to_string(),
                checksum: "sha3-256:9f2c".to_string(),
                profile: None,
                edition: None,
            },
        );
        entries.insert(
            "alpha".to_string(),
            LockEntry {
                version: "1.2".to_string(),
                location: "models/alpha.lml".to_string(),
                checksum: "sha3-256:abc".to_string(),
                profile: None,
                edition: None,
            },
        );
        let text = write_lockfile(&path, &entries).expect("the lockfile writes");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        let alpha = text.find("alpha:").expect("alpha is written");
        let rice = text.find("rice:").expect("rice is written");
        assert!(alpha < rice, "entries are sorted by module name: {text}");
        let rice_text = &text[rice..];
        let version = rice_text.find("version:").expect("version first");
        let location = rice_text.find("location:").expect("location second");
        let checksum = rice_text.find("checksum:").expect("checksum third");
        assert!(version < location && location < checksum, "{text}");
        let read = read_lockfile(&path).expect("the lockfile reads");
        assert_eq!(read, entries);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_malformed_lockfile_is_a_diagnostic() {
        let dir = temp_dir("malformed");
        let path = dir.join("selagraph.lock");
        std::fs::write(&path, "rice:\n  version: 1.2.0\n").unwrap();
        let errors = read_lockfile(&path).expect_err("a missing field is malformed");
        assert_eq!(errors[0].code, "SG-IO-003");
        std::fs::write(&path, "rice: [not, a, mapping]\n").unwrap();
        let errors = read_lockfile(&path).expect_err("a sequence is malformed");
        assert_eq!(errors[0].code, "SG-IO-003");
        std::fs::write(
            &path,
            "rice: {version: '1.0.0', location: x, checksum: y}\n",
        )
        .unwrap();
        let entries = read_lockfile(&path).expect("a complete entry reads");
        assert_eq!(entries["rice"].version, "1.0.0");
        std::fs::write(&path, "{{{\n").unwrap();
        let errors = read_lockfile(&path).expect_err("invalid YAML is malformed");
        assert_eq!(errors[0].code, "SG-IO-003");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn version_constraints_match_by_component_prefix() {
        assert!(version_matches("1", "1.2.0"));
        assert!(version_matches("1.2", "1.2.0"));
        assert!(version_matches("1.2.0", "1.2.0"));
        assert!(!version_matches("1.2.0", "1.2.1"));
        assert!(!version_matches("1.2.0", "1.2.0.1"));
        assert!(!version_matches("1.2", "1.3.0"));
        assert!(!version_matches("2", "1.9.9"));
        assert!(version_matches("^1.2", "1.2.3"));
    }

    #[test]
    fn resolve_lock_entries_resolves_without_writing_a_lockfile() {
        let dir = temp_dir("resolve-entries");
        let models = dir.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let model_path = models.join("m.lml");
        std::fs::write(&model_path, MODEL).unwrap();
        let source = "use m from \"models/m.lml\"\n";
        let document =
            crate::parser::parse_with_base(source, Some(&dir)).expect("the document parses");
        let entries = resolve_lock_entries(Some(&dir), &document, &BTreeMap::new())
            .expect("the entries resolve");
        assert_eq!(entries["m"].location, "models/m.lml");
        assert_eq!(
            entries["m"].checksum,
            checksum_of(&std::fs::read(&model_path).unwrap())
        );
        assert!(!dir.join("selagraph.lock").exists());
        let text = lockfile_text(&dir.join("selagraph.lock"), &entries)
            .expect("the lockfile text renders");
        assert!(text.contains("m:"), "{text}");
        assert!(text.contains("location: models/m.lml"), "{text}");
        assert!(!dir.join("selagraph.lock").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn locking_a_document_writes_a_deterministic_lockfile_with_the_model_checksum() {
        let dir = temp_dir("lock-writes");
        let models = dir.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let model_path = models.join("m.lml");
        std::fs::write(&model_path, MODEL).unwrap();
        let source = "use m from \"models/m.lml\"\n";
        let document =
            crate::parser::parse_with_base(source, Some(&dir)).expect("the document parses");
        let mut diagnostics = Vec::new();
        lock(&dir, &document, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let lock_path = dir.join("selagraph.lock");
        let first = std::fs::read(&lock_path).expect("the lockfile is written");
        let entries = read_lockfile(&lock_path).expect("the lockfile reads");
        let checksum = checksum_of(&std::fs::read(&model_path).unwrap());
        assert_eq!(entries["m"].version, "0.0.0");
        assert_eq!(entries["m"].location, "models/m.lml");
        assert_eq!(entries["m"].checksum, checksum);

        let document =
            crate::parser::parse_with_base(source, Some(&dir)).expect("the locked model loads");
        assert!(document.vocabulary.has_module("m"));
        let mut diagnostics = Vec::new();
        lock(&dir, &document, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let second = std::fs::read(&lock_path).unwrap();
        assert_eq!(first, second, "the same inputs produce the same bytes");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_use_version_is_parsed_and_recorded_in_the_lockfile() {
        let dir = temp_dir("use-version");
        let models = dir.join("models");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::write(models.join("m.lml"), MODEL).unwrap();
        let source = "use m@1.2.0 from \"models/m.lml\"\n";
        let document =
            crate::parser::parse_with_base(source, Some(&dir)).expect("the document parses");
        assert!(document.vocabulary.has_module("m"));
        let mut diagnostics = Vec::new();
        lock(&dir, &document, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let entries = read_lockfile(&dir.join("selagraph.lock")).unwrap();
        assert_eq!(entries["m"].version, "1.2.0");
        assert_eq!(entries["m"].location, "models/m.lml");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_tampered_model_is_sg_model_002_and_is_not_loaded() {
        let dir = temp_dir("tampered-model");
        let models = dir.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let model_path = models.join("m.lml");
        std::fs::write(&model_path, MODEL).unwrap();
        let source = "use m from \"models/m.lml\"\n";
        let document =
            crate::parser::parse_with_base(source, Some(&dir)).expect("the document parses");
        let mut diagnostics = Vec::new();
        lock(&dir, &document, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");

        std::fs::write(&model_path, format!("{MODEL}// tampered\n")).unwrap();
        let output = crate::parser::parse_recovering(
            source,
            &crate::parser::ParseOptions {
                base: Some(&dir),
                ..crate::parser::ParseOptions::default()
            },
        )
        .expect("the reader recovers");
        assert!(
            output
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Model-002"),
            "{:?}",
            output.diagnostics
        );
        assert!(!output.document.vocabulary.has_module("m"));
        let error = crate::parser::parse_with_base(source, Some(&dir))
            .expect_err("a tampered model does not load");
        assert!(error
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Model-002"));

        std::fs::write(&model_path, MODEL).unwrap();
        std::fs::write(
            dir.join("selagraph.lock"),
            "m:\n  version: 0.0.0\n  location: models/m.lml\n  checksum: sha3-256:0000\n",
        )
        .unwrap();
        let error = crate::parser::parse_with_base(source, Some(&dir))
            .expect_err("a tampered lockfile checksum is reported");
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Model-002"),
            "{error:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_registry_resolves_the_latest_compatible_version() {
        let root = temp_dir("registry-latest");
        let registry = root.join("registry");
        let doc_dir = root.join("doc");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let one_zero = write_model(&registry.join("m"), "1.0.0", MODEL, "1.0.0");
        let one_one = write_model(&registry.join("m"), "1.1.0", MODEL, "1.1.0");
        write_model(&registry.join("m"), "2.0.0", MODEL, "2.0.0");

        let lock = BTreeMap::new();
        let statement = lml::parse_use_statement("m@1").unwrap();
        let resolved =
            resolve_import_with_registry(&statement, Some(&doc_dir), &lock, Some(&registry))
                .expect("the registry resolves");
        let ImportResolution::Resolved(resolved) = resolved else {
            panic!("the registry resolves the import");
        };
        assert_eq!(resolved.version, "1.1.0");
        assert_eq!(resolved.path, one_one);
        assert_eq!(resolved.location, one_one.display().to_string());
        assert_eq!(
            resolved.checksum,
            checksum_of(&std::fs::read(&one_one).unwrap())
        );

        let statement = lml::parse_use_statement("m").unwrap();
        let ImportResolution::Resolved(latest) =
            resolve_import_with_registry(&statement, Some(&doc_dir), &lock, Some(&registry))
                .expect("an unconstrained import resolves")
        else {
            panic!("the registry resolves the unconstrained import");
        };
        assert_eq!(latest.version, "2.0.0");

        let statement = lml::parse_use_statement("m@1.0").unwrap();
        let ImportResolution::Resolved(exact) =
            resolve_import_with_registry(&statement, Some(&doc_dir), &lock, Some(&registry))
                .expect("a two-component constraint resolves")
        else {
            panic!("the registry resolves the two-component constraint");
        };
        assert_eq!(exact.path, one_zero);

        let statement = lml::parse_use_statement("m@1.2.0").unwrap();
        let error =
            resolve_import_with_registry(&statement, Some(&doc_dir), &lock, Some(&registry))
                .expect_err("an unsatisfied constraint is a diagnostic");
        assert_eq!(error.code, "SG-Model-003");
        assert!(error.message.contains("`m`"), "{}", error.message);
        assert!(error.message.contains("`1.2.0`"), "{}", error.message);

        let statement = lml::parse_use_statement("nosuch@1").unwrap();
        let error =
            resolve_import_with_registry(&statement, Some(&doc_dir), &lock, Some(&registry))
                .expect_err("an unknown model is a diagnostic");
        assert_eq!(error.code, "SG-Model-001");
        assert!(error.message.contains("`nosuch`"), "{}", error.message);
        assert!(error.message.contains("`1`"), "{}", error.message);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_registry_environment_variable_names_the_registry() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("registry-env");
        let registry = root.join("registry");
        let doc_dir = root.join("doc");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let model = write_model(&registry.join("m"), "1.0.0", MODEL, "1.0.0");
        write_model(&registry.join("m"), "1.1.0", MODEL, "1.1.0");
        let statement = lml::parse_use_statement("m@1").unwrap();
        let lock = BTreeMap::new();
        let resolved = {
            let _env = EnvGuard::set(REGISTRY_ENV, &registry);
            resolve_import(&statement, Some(&doc_dir), &lock)
        };
        let ImportResolution::Resolved(resolved) = resolved.expect("the env registry resolves")
        else {
            panic!("the env registry resolves the import");
        };
        assert_eq!(resolved.version, "1.1.0");
        assert_eq!(resolved.path, registry.join("m/1.1.0/model.selm"));
        assert_eq!(
            resolved.checksum,
            checksum_of(&std::fs::read(registry.join("m/1.1.0/model.selm")).unwrap())
        );
        assert_ne!(resolved.path, model);

        let statement = lml::parse_use_statement("m@9").unwrap();
        let error = {
            let _env = EnvGuard::set(REGISTRY_ENV, &registry);
            resolve_import(&statement, Some(&doc_dir), &lock)
        }
        .expect_err("an unsatisfied constraint is a diagnostic");
        assert_eq!(error.code, "SG-Model-003");
        assert!(error.message.contains("`m`"), "{}", error.message);
        assert!(error.message.contains("`9`"), "{}", error.message);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn locking_a_registry_model_records_its_resolution_and_loads_from_the_lock() {
        let _guard = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = temp_dir("registry-lock");
        let registry = root.join("registry");
        let doc_dir = root.join("doc");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let model = write_model(&registry.join("m"), "1.1.0", MODEL, "1.1.0");
        let source = "use m@1\n";
        let document =
            crate::parser::parse_with_base(source, Some(&doc_dir)).expect("the document parses");
        let mut diagnostics = Vec::new();
        {
            let _env = EnvGuard::set(REGISTRY_ENV, &registry);
            lock(&doc_dir, &document, &mut diagnostics);
        }
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let lock_path = doc_dir.join("selagraph.lock");
        let entries = read_lockfile(&lock_path).unwrap();
        assert_eq!(entries["m"].version, "1.1.0");
        assert_eq!(entries["m"].location, model.display().to_string());
        assert_eq!(
            entries["m"].checksum,
            checksum_of(&std::fs::read(&model).unwrap())
        );

        let document = crate::parser::parse_with_base(source, Some(&doc_dir))
            .expect("without the registry the lock location loads the model");
        assert!(document.vocabulary.has_module("m"));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_registry_model_shadows_a_builtin_module() {
        let root = temp_dir("registry-builtin");
        let registry = root.join("registry");
        let doc_dir = root.join("doc");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let model = write_model(&registry.join("iso-standard"), "1.0.0", MODEL, "1.0.0");
        let lock = BTreeMap::new();
        let statement = lml::parse_use_statement("iso-standard@1").unwrap();
        let resolved =
            resolve_import_with_registry(&statement, Some(&doc_dir), &lock, Some(&registry))
                .expect("the registry resolves a builtin module name");
        let ImportResolution::Resolved(resolved) = resolved else {
            panic!("the registry resolves the import");
        };
        assert_eq!(resolved.version, "1.0.0");
        assert_eq!(resolved.path, model);
        assert_eq!(
            resolved.checksum,
            checksum_of(&std::fs::read(&model).unwrap())
        );

        let statement = lml::parse_use_statement("iso-standard").unwrap();
        assert_eq!(
            resolve_import_with_registry(&statement, Some(&doc_dir), &lock, None)
                .expect("a builtin without a registry is left to the builtin library"),
            ImportResolution::Skipped
        );
        let empty = root.join("empty-registry");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(
            resolve_import_with_registry(&statement, Some(&doc_dir), &lock, Some(&empty))
                .expect("a registry without the module leaves the builtin library"),
            ImportResolution::Skipped
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_registry_import_without_the_registry_is_left_to_the_model_layer() {
        let root = temp_dir("registry-unset");
        let doc_dir = root.join("doc");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let source = "use math\n";
        let document = crate::parser::parse_with_base(source, Some(&doc_dir))
            .expect("an unknown module without a registry is not an error");
        assert!(!document.vocabulary.has_module("math"));
        std::fs::remove_dir_all(&root).ok();
    }
    // --- remote/default registry lookup (selagraph/selagraph-rs#186) --------

    use crate::registry::remote::test_support::TestServer;

    fn model_bytes(marker: &str) -> Vec<u8> {
        format!("{MODEL}// {marker}\n").into_bytes()
    }

    fn index_yaml(entries: &[(&str, &str, &str)]) -> String {
        let mut text = String::from("registry: test\nmodels:\n");
        for (module, version, checksum) in entries {
            text.push_str(&format!(
                "- module: {module}\n  version: \"{version}\"\n  checksum: {checksum}\n  path: registry/{module}/{version}/model.selm\n"
            ));
        }
        text
    }

    fn transparency_yaml(entries: &[(&str, &str, &str)], head_override: Option<&str>) -> String {
        let genesis = format!("sha3-256:{}", "0".repeat(64));
        let mut previous = genesis.clone();
        let mut records = String::new();
        for (position, (module, version, checksum)) in entries.iter().enumerate() {
            let seq = (position + 1) as u64;
            let path = format!("registry/{module}/{version}/model.selm");
            let record_hash =
                remote::transparency_record_hash(seq, module, version, checksum, &path, &previous);
            records.push_str(&format!(
                "- seq: {seq}\n  module: {module}\n  version: \"{version}\"\n  checksum: {checksum}\n  path: {path}\n  prev: {previous}\n  record_hash: {record_hash}\n"
            ));
            previous = record_hash;
        }
        let head = head_override.unwrap_or(&previous);
        format!(
            "transparency: test\nschema: 1\nhash: sha3-256\ngenesis: {genesis}\nentries:\n{records}head: {head}\n"
        )
    }

    fn remote_routes(
        entries: &[(&str, &str, Vec<u8>)],
        transparency_head: Option<&str>,
    ) -> (BTreeMap<String, Vec<u8>>, BTreeMap<String, Vec<u8>>) {
        let mut checksums = Vec::new();
        let mut route_list = Vec::new();
        for (module, version, bytes) in entries {
            let checksum = checksum_of(bytes);
            checksums.push((*module, *version, checksum));
            route_list.push((module.to_string(), version.to_string(), bytes.clone()));
        }
        let index = index_yaml(
            &checksums
                .iter()
                .map(|(module, version, checksum)| (*module, *version, checksum.as_str()))
                .collect::<Vec<_>>(),
        );
        let transparency = transparency_yaml(
            &checksums
                .iter()
                .map(|(module, version, checksum)| (*module, *version, checksum.as_str()))
                .collect::<Vec<_>>(),
            transparency_head,
        );
        let mut routes = BTreeMap::new();
        for (module, version, bytes) in route_list {
            routes.insert(format!("/{module}/{version}/model.selm"), bytes);
        }
        let model_routes = routes.clone();
        routes.insert("/index.yaml".to_string(), index.into_bytes());
        routes.insert("/transparency.yaml".to_string(), transparency.into_bytes());
        (routes, model_routes)
    }

    fn remote_config(url: &str, cache: &Path, offline: bool) -> RegistryConfig {
        RegistryConfig {
            local: None,
            url: Some(url.to_string()),
            cache_dir: Some(cache.to_path_buf()),
            offline,
            url_explicit: true,
        }
    }

    fn write_local_registry(directory: &Path, entries: &[(&str, &str, Vec<u8>)], with_index: bool) {
        for (module, version, bytes) in entries {
            let path = directory.join(module).join(version).join("model.selm");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
        }
        if with_index {
            let checksums: Vec<(&str, &str, String)> = entries
                .iter()
                .map(|(module, version, bytes)| (*module, *version, checksum_of(bytes)))
                .collect();
            std::fs::write(
                directory.join("index.yaml"),
                index_yaml(
                    &checksums
                        .iter()
                        .map(|(module, version, checksum)| (*module, *version, checksum.as_str()))
                        .collect::<Vec<_>>(),
                ),
            )
            .unwrap();
            std::fs::write(
                directory.join("transparency.yaml"),
                transparency_yaml(
                    &checksums
                        .iter()
                        .map(|(module, version, checksum)| (*module, *version, checksum.as_str()))
                        .collect::<Vec<_>>(),
                    None,
                ),
            )
            .unwrap();
        }
    }

    #[test]
    fn remote_registry_resolves_verifies_caches_and_falls_back_offline() {
        let root = temp_dir("remote-resolve");
        let doc_dir = root.join("doc");
        let cache = root.join("cache");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let bytes = model_bytes("1.0.0");
        let (routes, _) = remote_routes(&[("m", "1.0.0", bytes.clone())], None);
        let mut server = TestServer::start(routes);
        let config = remote_config(&server.base, &cache, false);
        let lock = BTreeMap::new();

        let resolution = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect("the remote registry resolves the model");
        assert_eq!(resolution.version, "1.0.0");
        assert_eq!(
            resolution.location,
            format!("{}/m/1.0.0/model.selm", server.base)
        );
        assert_eq!(resolution.checksum, checksum_of(&bytes));
        assert_eq!(resolution.source, "remote");
        assert_eq!(resolution.transparency, "verified");
        assert!(!resolution.cached);
        let cache_path = remote::cache_path(&cache, &resolution.checksum)
            .expect("the checksum names a cache path");
        assert_eq!(std::fs::read(&cache_path).unwrap(), bytes);
        assert!(server.requests().iter().any(|path| path == "/index.yaml"));
        assert!(server
            .requests()
            .iter()
            .any(|path| path == "/transparency.yaml"));
        assert!(server
            .requests()
            .iter()
            .any(|path| path == "/m/1.0.0/model.selm"));

        let report =
            verify_remote(Some("m"), Some("1"), &config).expect("the remote registry verifies");
        assert_eq!(report.entries, 1);
        assert_eq!(report.transparency, "verified");
        assert_eq!(report.module.as_deref(), Some("m"));
        assert_eq!(report.version.as_deref(), Some("1.0.0"));
        assert_eq!(report.checksum, Some(resolution.checksum.clone()));

        // A cached model is served without any request after the server stops.
        server.stop();
        let offline = remote_config(&server.base, &cache, true);
        let cached = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &offline)
            .expect("the cache resolves the model offline");
        assert_eq!(cached.source, "cache");
        assert!(cached.cached);
        assert_eq!(cached.checksum, resolution.checksum);
        assert_eq!(cached.transparency, "verified");

        // Online with the server down: the cached index and model are the
        // offline fallback.
        let fallback = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect("the cache is the offline fallback");
        assert_eq!(fallback.source, "cache");
        assert!(fallback.cached);

        // With the cached model removed and the server down, the diagnostic
        // names the offline fallback and the cache path.
        std::fs::remove_file(&cache_path).unwrap();
        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &offline)
            .expect_err("no cached copy is a clear offline diagnostic");
        assert_eq!(error.code, "SG-IO-002");
        assert!(error.message.contains("offline"), "{}", error.message);
        assert!(error.message.contains("cache"), "{}", error.message);

        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect_err("the server is down and the cache is empty");
        assert_eq!(error.code, "SG-IO-002");
        assert!(
            error.message.contains("offline fallback"),
            "{}",
            error.message
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remote_registry_rejects_a_tampered_index_model_or_transparency() {
        let root = temp_dir("remote-tampered");
        let doc_dir = root.join("doc");
        let cache = root.join("cache");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let bytes = model_bytes("1.0.0");
        let checksum = checksum_of(&bytes);
        let lock = BTreeMap::new();

        // The index checksum does not match the served model.
        let mut routes = BTreeMap::new();
        routes.insert(
            "/index.yaml".to_string(),
            index_yaml(&[(
                "m",
                "1.0.0",
                "sha3-256:0000000000000000000000000000000000000000000000000000000000000000",
            )])
            .into_bytes(),
        );
        routes.insert("/m/1.0.0/model.selm".to_string(), bytes.clone());
        let server = TestServer::start(routes);
        let config = remote_config(&server.base, &cache, false);
        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect_err("an index checksum mismatch fails closed");
        assert_eq!(error.code, "SG-Model-002");
        assert!(
            !cache
                .join("sha3-256")
                .join(checksum.trim_start_matches("sha3-256:"))
                .exists(),
            "a model failing verification is not cached"
        );

        // A valid index and model, but the served model differs from the
        // index checksum.
        let (mut routes, _) = remote_routes(&[("m", "1.0.0", bytes.clone())], None);
        routes.insert("/m/1.0.0/model.selm".to_string(), model_bytes("tampered"));
        let server = TestServer::start(routes);
        let config = remote_config(&server.base, &cache, false);
        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect_err("a tampered model fails closed");
        assert_eq!(error.code, "SG-Model-002");
        assert!(
            !cache
                .join("sha3-256")
                .join(checksum.trim_start_matches("sha3-256:"))
                .exists(),
            "a tampered model is not cached"
        );

        // A tampered transparency head fails verification of the index.
        let (routes, _) = remote_routes(
            &[("m", "1.0.0", bytes.clone())],
            Some("sha3-256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
        );
        let server = TestServer::start(routes);
        let config = remote_config(&server.base, &cache, false);
        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect_err("a tampered transparency record fails closed");
        assert_eq!(error.code, "SG-Model-002");
        assert!(error.message.contains("transparency"), "{}", error.message);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn remote_registry_reports_constraints_and_unknown_modules() {
        let root = temp_dir("remote-constraints");
        let doc_dir = root.join("doc");
        let cache = root.join("cache");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let (routes, _) = remote_routes(
            &[
                ("m", "1.0.0", model_bytes("1.0.0")),
                ("m", "1.2.0", model_bytes("1.2.0")),
                ("m", "2.0.0", model_bytes("2.0.0")),
            ],
            None,
        );
        let server = TestServer::start(routes);
        let config = remote_config(&server.base, &cache, false);
        let lock = BTreeMap::new();

        let latest = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect("the latest 1.x version resolves");
        assert_eq!(latest.version, "1.2.0");
        let exact = resolve_module_with_config("m", Some("1.0.0"), Some(&doc_dir), &lock, &config)
            .expect("the exact version resolves");
        assert_eq!(exact.version, "1.0.0");
        let error = resolve_module_with_config("m", Some("3"), Some(&doc_dir), &lock, &config)
            .expect_err("an unsatisfied constraint is SG-Model-003");
        assert_eq!(error.code, "SG-Model-003");
        assert!(
            error.message.contains("available: 1.0.0, 1.2.0, 2.0.0"),
            "{}",
            error.message
        );
        let error = resolve_module_with_config("nosuch", Some("1"), Some(&doc_dir), &lock, &config)
            .expect_err("an unknown module is SG-Model-001");
        assert_eq!(error.code, "SG-Model-001");
        assert!(error.message.contains(&server.base), "{}", error.message);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn local_and_project_registries_take_precedence_over_the_remote_registry() {
        let root = temp_dir("registry-precedence");
        let doc_dir = root.join("doc");
        let cache = root.join("cache");
        let local = root.join("local-registry");
        let project = doc_dir.join("registry");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let remote_bytes = model_bytes("remote-1.0.0");
        let (routes, _) = remote_routes(&[("m", "1.0.0", remote_bytes.clone())], None);
        let server = TestServer::start(routes);
        let lock = BTreeMap::new();

        // The explicit local registry (SELAGRAPH_REGISTRY / --registry) wins
        // over the remote registry without a request.
        write_local_registry(&local, &[("m", "1.1.0", model_bytes("local-1.1.0"))], false);
        let mut config = remote_config(&server.base, &cache, false);
        config.local = Some(local.clone());
        let resolution = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect("the local registry resolves the model");
        assert_eq!(resolution.version, "1.1.0");
        assert_eq!(resolution.source, "local-registry");
        assert!(server.requests().is_empty(), "{:?}", server.requests());

        // The project-local registry/ beside the document wins over the
        // remote registry when no explicit local registry is configured.
        write_local_registry(
            &project,
            &[("m", "1.0.0", model_bytes("project-1.0.0"))],
            false,
        );
        let config = remote_config(&server.base, &cache, false);
        let resolution = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect("the project-local registry resolves the model");
        assert_eq!(resolution.source, "project-registry");
        assert_eq!(
            resolution.checksum,
            checksum_of(&model_bytes("project-1.0.0"))
        );
        assert!(server.requests().is_empty(), "{:?}", server.requests());
        std::fs::remove_dir_all(&project).ok();

        // A lockfile pin wins over the registry version resolution: the
        // locked 1.0.0 remote model is fetched, not the local/project 1.1.0
        // and 1.0.0 models.
        write_local_registry(&local, &[("m", "1.1.0", model_bytes("local-1.1.0"))], false);
        let mut pinned = BTreeMap::new();
        pinned.insert(
            "m".to_string(),
            LockEntry {
                version: "1.0.0".to_string(),
                location: format!("{}/m/1.0.0/model.selm", server.base),
                checksum: checksum_of(&remote_bytes),
                profile: None,
                edition: None,
            },
        );
        let mut config = remote_config(&server.base, &cache, false);
        config.local = Some(local.clone());
        let resolution =
            resolve_module_with_config("m", Some("1"), Some(&doc_dir), &pinned, &config)
                .expect("the lockfile pin resolves");
        assert_eq!(resolution.version, "1.0.0");
        assert_eq!(resolution.checksum, checksum_of(&remote_bytes));
        assert_eq!(resolution.source, "remote");
        assert_eq!(
            resolution.path,
            remote::cache_path(&cache, &resolution.checksum).unwrap()
        );

        // A local registry model that differs from the lockfile checksum is
        // SG-Model-002 and is not loaded.
        write_local_registry(&local, &[("m", "1.0.0", model_bytes("local-1.0.0"))], false);
        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &pinned, &config)
            .expect_err("a local model differing from the pin fails closed");
        assert_eq!(error.code, "SG-Model-002");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn local_registry_index_and_transparency_are_verified() {
        let root = temp_dir("local-index");
        let doc_dir = root.join("doc");
        let registry = root.join("registry");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let bytes = model_bytes("1.0.0");
        write_local_registry(&registry, &[("m", "1.0.0", bytes.clone())], true);
        let lock = BTreeMap::new();
        let config = RegistryConfig {
            local: Some(registry.clone()),
            ..RegistryConfig::default()
        };
        let resolution = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect("the indexed local registry resolves");
        assert_eq!(resolution.checksum, checksum_of(&bytes));
        assert_eq!(resolution.transparency, "verified");

        let report = verify_registry(Some("m"), Some("1"), Some(&doc_dir), &config)
            .expect("the local registry verifies");
        assert_eq!(report.entries, 1);
        assert_eq!(report.transparency, "verified");
        assert_eq!(report.version.as_deref(), Some("1.0.0"));

        // A model differing from the index checksum fails closed even
        // without a lockfile.
        std::fs::write(registry.join("m/1.0.0/model.selm"), model_bytes("tampered")).unwrap();
        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect_err("a tampered local model is SG-Model-002");
        assert_eq!(error.code, "SG-Model-002");
        let error = verify_registry(Some("m"), Some("1"), Some(&doc_dir), &config)
            .expect_err("verification reports the tampered model");
        assert_eq!(error.code, "SG-Model-002");

        // A tampered transparency record fails closed too.
        std::fs::write(registry.join("m/1.0.0/model.selm"), &bytes).unwrap();
        let checksum = checksum_of(&bytes);
        std::fs::write(
            registry.join("transparency.yaml"),
            transparency_yaml(
                &[("m", "1.0.0", checksum.as_str())],
                Some("sha3-256:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"),
            ),
        )
        .unwrap();
        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect_err("a tampered local transparency record fails closed");
        assert_eq!(error.code, "SG-Model-002");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_lockfile_pin_resolves_offline_from_the_content_addressed_cache() {
        let root = temp_dir("lock-offline-cache");
        let doc_dir = root.join("doc");
        let cache = root.join("cache");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let bytes = model_bytes("1.0.0");
        let (routes, _) = remote_routes(&[("m", "1.0.0", bytes.clone())], None);
        let mut server = TestServer::start(routes);
        let config = remote_config(&server.base, &cache, false);
        let lock = BTreeMap::new();
        let resolution = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect("the remote registry resolves the model");
        server.stop();

        let mut pinned = BTreeMap::new();
        pinned.insert(
            "m".to_string(),
            LockEntry {
                version: resolution.version.clone(),
                location: resolution.location.clone(),
                checksum: resolution.checksum.clone(),
                profile: None,
                edition: None,
            },
        );
        // No registry URL and no local registry: the lockfile pin alone finds
        // the content-addressed cache and stays offline.
        let offline = RegistryConfig {
            local: None,
            url: None,
            cache_dir: Some(cache.clone()),
            offline: true,
            url_explicit: false,
        };
        let from_lock = resolve_module_with_config("m", None, Some(&doc_dir), &pinned, &offline)
            .expect("the lockfile resolves from the cache offline");
        assert_eq!(from_lock.source, "lockfile");
        assert!(from_lock.cached);
        assert_eq!(from_lock.checksum, resolution.checksum);
        assert_eq!(from_lock.version, "1.0.0");

        // A cache file whose content does not match the lock checksum fails
        // closed.
        let cache_path = remote::cache_path(&cache, &resolution.checksum).unwrap();
        std::fs::write(&cache_path, model_bytes("corrupt")).unwrap();
        let error = resolve_module_with_config("m", None, Some(&doc_dir), &pinned, &offline)
            .expect_err("a corrupt cache entry is SG-Model-002");
        assert_eq!(error.code, "SG-Model-002");

        // With no cached copy and offline, the diagnostic is clear.
        std::fs::remove_file(&cache_path).unwrap();
        let error = resolve_module_with_config("m", None, Some(&doc_dir), &pinned, &offline)
            .expect_err("a missing cache copy offline is a clear diagnostic");
        assert_eq!(error.code, "SG-IO-002");
        assert!(error.message.contains("offline mode"), "{}", error.message);
        assert!(
            error.message.contains("no cached copy exists"),
            "{}",
            error.message
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_registry_cache_report_lists_entries_and_detects_corruption() {
        let root = temp_dir("cache-report");
        let doc_dir = root.join("doc");
        let cache = root.join("cache");
        std::fs::create_dir_all(&doc_dir).unwrap();
        let bytes = model_bytes("1.0.0");
        let (routes, _) = remote_routes(&[("m", "1.0.0", bytes.clone())], None);
        let server = TestServer::start(routes);
        let config = remote_config(&server.base, &cache, false);
        let lock = BTreeMap::new();
        resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect("the remote registry resolves the model");

        let report = cache_report(&config);
        assert_eq!(report.cache_dir, Some(cache.clone()));
        assert_eq!(report.entries.len(), 1);
        assert!(report.entries[0].valid);
        assert_eq!(report.entries[0].checksum, checksum_of(&bytes));
        assert!(report.corrupt.is_empty());
        assert_eq!(report.registries.len(), 1);
        assert_eq!(report.registries[0].base, server.base);
        assert!(report.registries[0].index_present);
        assert!(report.registries[0].transparency_present);

        let cache_path = remote::cache_path(&cache, &checksum_of(&bytes)).unwrap();
        std::fs::write(&cache_path, b"corrupt").unwrap();
        let report = cache_report(&config);
        assert_eq!(report.corrupt, vec![checksum_of(&bytes)]);
        assert!(!report.entries[0].valid);
        let error = resolve_module_with_config("m", Some("1"), Some(&doc_dir), &lock, &config)
            .expect_err("a corrupt cache entry is SG-Model-002 even when online");
        assert_eq!(error.code, "SG-Model-002");
        std::fs::remove_dir_all(&root).ok();
    }
}

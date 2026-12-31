//! The model registry and the lockfile (Extension 1, *The model registry and
//! the lockfile*).
//!
//! A `use <module>` declaration without `from` resolves through the model
//! registry: the local registry directory named by the `SELAGRAPH_REGISTRY`
//! environment variable. The registry layout is
//! `<module>/<version>/model.selm`: each version of a model is a directory named
//! for its version holding its `model.selm` file.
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

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sha3::{Digest, Sha3_256};

use crate::core::{Diagnostic, Document};
use crate::lml::{self, UseStatement};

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

/// A lockfile entry: the version, location and checksum a model resolved to
/// (Extension 1, *The lockfile*).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LockEntry {
    /// The resolved version of the model.
    pub version: String,
    /// Where the model resolved: the location as written in a `use`
    /// declaration, or the path of a registry model's `model.selm`.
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
    /// The recorded location: the `from` location as written, or the path of
    /// a registry model's `model.selm`.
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
/// `base`; a named module resolves through `SELAGRAPH_REGISTRY`, or through a
/// lock entry whose location is a readable path.
///
/// A locked model whose bytes do not match the lock entry's checksum is
/// `SG-Model-002` and the model is not loaded. A locked version that does not
/// satisfy the declared constraint is `SG-Model-003`.
pub fn resolve_import(
    statement: &UseStatement,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
) -> Result<ImportResolution, Diagnostic> {
    resolve_import_with_registry(statement, base, lock, registry_dir().as_deref())
}

pub(crate) fn resolve_import_with_registry(
    statement: &UseStatement,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
    registry: Option<&Path>,
) -> Result<ImportResolution, Diagnostic> {
    if let Some(from) = statement.from.as_deref() {
        if !lml::is_import_path(from) {
            return Ok(ImportResolution::Skipped);
        }
        return resolve_from_location(statement, from, base, lock).map(ImportResolution::Resolved);
    }
    if crate::modules::ModuleLibrary::builtin().has_module(&statement.module) {
        let registry_has_module = registry
            .map(|directory| directory.join(&statement.module).is_dir())
            .unwrap_or(false);
        if !registry_has_module && !lock.contains_key(&statement.module) {
            return Ok(ImportResolution::Skipped);
        }
    }
    match resolve_named(statement, base, lock, registry)? {
        Some(model) => Ok(ImportResolution::Resolved(model)),
        None => Ok(ImportResolution::Skipped),
    }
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

/// The model registry directory the [`REGISTRY_ENV`] variable names, where it
/// is set.
pub(crate) fn registry_dir() -> Option<PathBuf> {
    let value = std::env::var_os(REGISTRY_ENV)?;
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(value))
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

fn resolve_named(
    statement: &UseStatement,
    base: Option<&Path>,
    lock: &BTreeMap<String, LockEntry>,
    registry: Option<&Path>,
) -> Result<Option<ResolvedModel>, Diagnostic> {
    let module = &statement.module;
    let constraint = statement.version.as_deref();
    if let Some(entry) = lock.get(module) {
        if let Some(constraint) = constraint {
            if !version_matches(constraint, &entry.version) {
                return Err(version_unsatisfied(
                    module,
                    constraint,
                    &format!("the locked version `{}` does not satisfy it", entry.version),
                ));
            }
        }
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
            return Ok(Some(ResolvedModel {
                module: module.clone(),
                version: entry.version.clone(),
                location: entry.location.clone(),
                checksum,
                path,
                bytes,
            }));
        }
        if let Some(registry) = registry {
            let exact = registry
                .join(module)
                .join(&entry.version)
                .join("model.selm");
            if exact.is_file() {
                let bytes = read_model_bytes(&exact).map_err(|error| {
                    lml::import_diagnostic(
                        "SG-IO-002",
                        &entry.location,
                        format!(
                            "`use {module}`: the locked model {} cannot be read: {error}",
                            exact.display()
                        ),
                    )
                })?;
                let checksum = checksum_of(&bytes);
                verify_checksum(module, &entry.location, &entry.checksum, &checksum)?;
                return Ok(Some(ResolvedModel {
                    module: module.clone(),
                    version: entry.version.clone(),
                    location: entry.location.clone(),
                    checksum,
                    path: exact,
                    bytes,
                }));
            }
            let resolved = resolve_registry(statement, registry)?;
            if resolved.checksum != entry.checksum {
                return Err(checksum_mismatch(
                    module,
                    &resolved.location,
                    &entry.checksum,
                    &resolved.checksum,
                ));
            }
            return Ok(Some(ResolvedModel {
                module: module.clone(),
                version: entry.version.clone(),
                location: entry.location.clone(),
                checksum: resolved.checksum,
                path: resolved.path,
                bytes: resolved.bytes,
            }));
        }
        // No readable location and no registry: leave the current behaviour.
        return Ok(None);
    }
    if let Some(registry) = registry {
        return resolve_registry(statement, registry).map(Some);
    }
    Ok(None)
}

fn resolve_registry(
    statement: &UseStatement,
    registry: &Path,
) -> Result<ResolvedModel, Diagnostic> {
    let module = &statement.module;
    let constraint = statement.version.as_deref();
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
    Ok(ResolvedModel {
        module: module.clone(),
        version,
        location,
        checksum,
        path,
        bytes,
    })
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
}

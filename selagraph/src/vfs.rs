//! A read-only in-memory file map for running the conformance suite on
//! targets without a filesystem (`wasm32-unknown-unknown`).
//!
//! [`install`] puts a map of path → text in place. The engine file reads
//! (`read_to_string`, `is_file`, `is_dir`, `yaml_files_under`) consult
//! the virtual map first and return `None` for a path the map does not hold,
//! so the caller falls back to `std::fs`: on a host the engine reads the real
//! filesystem, and a suite in memory is a separate tree (a synthetic root, not
//! a real path) that never shadows the host's files.
//!
//! The map is process-wide because the engine reads models and schemas through
//! the plain [`std::path::Path`] values of the parse options; the wasm build
//! has no filesystem for those reads to reach.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

static FILES: OnceLock<RwLock<BTreeMap<PathBuf, String>>> = OnceLock::new();

/// Bumped on every [`install`], so a cache keyed by document content and base
/// can tell one in-memory suite tree from another at the same paths.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Serializes in-memory suite runs and tests that read the generation, so an
/// install cannot move the generation under a cache lookup in another test.
pub(crate) static INSTALL_LOCK: Mutex<()> = Mutex::new(());

fn store() -> &'static RwLock<BTreeMap<PathBuf, String>> {
    FILES.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// Install the virtual files (path → text), replacing any previous map.
pub fn install(files: BTreeMap<PathBuf, String>) {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    *store().write().expect("the virtual file map lock") = files;
}

/// The generation of the installed virtual files: it changes on every
/// [`install`].
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

/// The text of `path` in the virtual map, where the map holds it.
pub(crate) fn read_to_string(path: &Path) -> Option<String> {
    store()
        .read()
        .expect("the virtual file map lock")
        .get(path)
        .cloned()
}

/// Whether `path` is a file of the virtual map: `Some(true)` when the map
/// holds it, `None` when the path is not the map's.
pub(crate) fn is_file(path: &Path) -> Option<bool> {
    store()
        .read()
        .expect("the virtual file map lock")
        .contains_key(path)
        .then_some(true)
}

/// Whether `path` is a directory of the virtual map: `Some(true)` when the map
/// holds a file under it, `None` when the map holds no file under it.
pub(crate) fn is_dir(path: &Path) -> Option<bool> {
    let map = store().read().expect("the virtual file map lock");
    if map.keys().any(|key| key.starts_with(path)) {
        Some(true)
    } else {
        None
    }
}

/// Every `.yaml` file under `directory` in the virtual map, sorted by path;
/// `None` when the map holds no file under the directory.
pub(crate) fn yaml_files_under(directory: &Path) -> Option<Vec<PathBuf>> {
    let map = store().read().expect("the virtual file map lock");
    let files: Vec<PathBuf> = map
        .keys()
        .filter(|key| {
            key.starts_with(directory)
                && key.extension().is_some_and(|extension| extension == "yaml")
        })
        .cloned()
        .collect();
    if files.is_empty() {
        None
    } else {
        Some(files)
    }
}

/// The text of `path`: the virtual map first, then the host filesystem.
pub(crate) fn read_text(path: &Path) -> Option<String> {
    read_to_string(path).or_else(|| std::fs::read_to_string(path).ok())
}

/// Whether `path` names an existing file or directory: the virtual map first,
/// then the host filesystem.
pub(crate) fn path_exists(path: &Path) -> bool {
    if is_file(path) == Some(true) {
        return true;
    }
    std::fs::metadata(path).is_ok()
}

/// Resolve a document-relative path: an absolute path stays as written and a
/// relative path is joined to `base` where one is given.
pub(crate) fn resolve_path(base: Option<&Path>, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        return path.to_path_buf();
    }
    match base {
        Some(base) => base.join(path),
        None => path.to_path_buf(),
    }
}

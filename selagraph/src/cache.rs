//! The vocabulary cache.
//!
//! Loading the model schemas a document imports is the expensive part of
//! parsing it: the `use` declarations resolve through the filesystem, the
//! lockfile and the model registry, and the LML runtime compiles each model
//! schema. A document edit that leaves its imports unchanged must not repeat
//! that work.
//!
//! A [`VocabularyCache`] stores the vocabulary loaded for a document's base
//! directory and ordered `use` set, together with the content of the lockfile
//! it resolved against. Each entry records the model files the load consulted
//! and each file's fingerprint (its modification time and length, or that it
//! was missing); a lookup validates every fingerprint by metadata, so a model
//! file that changed, appeared or disappeared invalidates the entry and the
//! imports are loaded again. A document whose named imports may resolve
//! through the model registry (`SELAGRAPH_REGISTRY`) is not cached: the
//! registry is a mutable directory whose listing is not fingerprinted.
//!
//! [`load_imports`] serves the parser through the process-wide cache
//! ([`stats`] reports its counters); [`VocabularyCache::load_imports`] is an
//! isolated cache for callers and tests that need their own counters.

use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::SystemTime;

use crate::core::{Diagnostic, Node};
use crate::lml::{UseStatement, Vocabulary};

/// The number of vocabularies the process-wide cache keeps before evicting
/// the least recently used.
const DEFAULT_CAPACITY: usize = 64;

/// The counters of a [`VocabularyCache`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    /// Lookups served from a cached entry.
    pub hits: u64,
    /// Lookups that loaded the imports.
    pub misses: u64,
    /// Model files resolved, read and loaded, on misses.
    pub model_loads: u64,
    /// Entries discarded because a model file changed, appeared or
    /// disappeared.
    pub invalidations: u64,
    /// Entries evicted to stay within the capacity.
    pub evictions: u64,
}

/// The fingerprint of one model file.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FileState {
    /// The file is absent or is not a regular file.
    Missing,
    /// The file is a regular file: its modification time and length.
    Present {
        modified: Option<SystemTime>,
        length: u64,
    },
    /// The file's metadata cannot be read.
    Unreadable,
}

fn file_state(path: &Path) -> FileState {
    if let Some(text) = crate::vfs::read_to_string(path) {
        return FileState::Present {
            modified: None,
            length: text.len() as u64,
        };
    }
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => FileState::Present {
            modified: metadata.modified().ok(),
            length: metadata.len(),
        },
        Ok(_) => FileState::Missing,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => FileState::Missing,
        Err(_) => FileState::Unreadable,
    }
}

/// The fingerprint of the lockfile a document resolves against.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LockfileState {
    /// The base directory has no lockfile.
    Absent,
    /// The lockfile's content checksum.
    Checksum(String),
    /// The lockfile exists but cannot be read; the load is not cached.
    Unreadable,
}

fn lockfile_state(base: Option<&Path>) -> LockfileState {
    let Some(base) = base else {
        return LockfileState::Absent;
    };
    let path = crate::registry::lockfile_path(base);
    if let Some(text) = crate::vfs::read_to_string(&path) {
        return LockfileState::Checksum(crate::registry::checksum_of(text.as_bytes()));
    }
    match std::fs::read(&path) {
        Ok(bytes) => LockfileState::Checksum(crate::registry::checksum_of(&bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => LockfileState::Absent,
        Err(_) => LockfileState::Unreadable,
    }
}

/// The key of a cached vocabulary: the base directory, the ordered `use`
/// declarations, the lockfile content, the registry selection and the
/// generation of the in-memory suite filesystem, where one is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    base: Option<PathBuf>,
    uses: Vec<UseStatement>,
    lockfile: LockfileState,
    registry: crate::registry::RegistryConfig,
    vfs: u64,
}

fn cache_key(statements: &[UseStatement], base: Option<&Path>) -> CacheKey {
    CacheKey {
        base: base.map(Path::to_path_buf),
        uses: statements.to_vec(),
        lockfile: lockfile_state(base),
        registry: crate::registry::effective_config(),
        vfs: crate::vfs::generation(),
    }
}

/// One cached vocabulary, with the model files it was loaded from.
#[derive(Debug)]
struct Entry {
    key: CacheKey,
    vocabulary: Vocabulary,
    diagnostics: Vec<Diagnostic>,
    files: Vec<(PathBuf, FileState)>,
}

impl Entry {
    /// Whether every model file the entry was loaded from still has the
    /// fingerprint it was loaded with.
    fn valid(&self) -> bool {
        self.files
            .iter()
            .all(|(path, state)| file_state(path) == *state)
    }
}

/// A cache of the LML vocabularies loaded for documents, keyed by the
/// document's base directory and `use` set, with a least-recently-used cap.
#[derive(Debug)]
pub struct VocabularyCache {
    capacity: usize,
    /// The entries, least recently used first.
    entries: Vec<Entry>,
    stats: CacheStats,
}

impl VocabularyCache {
    /// A cache keeping at most `capacity` vocabularies (at least one).
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: Vec::new(),
            stats: CacheStats::default(),
        }
    }

    /// The counters of this cache.
    pub fn stats(&self) -> CacheStats {
        self.stats
    }

    /// The number of vocabularies held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the cache holds no vocabulary.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Load the model schemas the document's `use` declarations name, from
    /// the cache where its `use` set, lockfile and model files are unchanged.
    ///
    /// The diagnostics of resolving and loading the imports are pushed to
    /// `diagnostics`, whether the vocabulary came from the cache or not.
    pub fn load_imports(
        &mut self,
        root: &Node,
        base: Option<&Path>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vocabulary {
        let statements = crate::lml::collect_use_statements(root);
        self.load_statements(&statements, base, diagnostics)
    }

    fn load_statements(
        &mut self,
        statements: &[UseStatement],
        base: Option<&Path>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Vocabulary {
        let key = cache_key(statements, base);
        let key_cacheable = !matches!(key.lockfile, LockfileState::Unreadable);
        if key_cacheable {
            if let Some(index) = self.entries.iter().position(|entry| entry.key == key) {
                if self.entries[index].valid() {
                    self.stats.hits += 1;
                    let entry = self.entries.remove(index);
                    diagnostics.extend(entry.diagnostics.iter().cloned());
                    let vocabulary = entry.vocabulary.clone();
                    self.entries.push(entry);
                    return vocabulary;
                }
                self.entries.remove(index);
                self.stats.invalidations += 1;
            }
        }
        let load = crate::lml::load_imports_uncached(statements, base);
        self.stats.misses += 1;
        self.stats.model_loads += load.model_loads;
        diagnostics.extend(load.diagnostics.iter().cloned());
        if key_cacheable && load.cacheable {
            let files = load
                .files
                .iter()
                .map(|path| (path.clone(), file_state(path)))
                .collect();
            let entry = Entry {
                key,
                vocabulary: load.vocabulary.clone(),
                diagnostics: load.diagnostics,
                files,
            };
            self.insert(entry);
        }
        load.vocabulary
    }

    fn insert(&mut self, entry: Entry) {
        if self.entries.len() >= self.capacity {
            self.entries.remove(0);
            self.stats.evictions += 1;
        }
        self.entries.push(entry);
    }
}

static GLOBAL: OnceLock<RwLock<VocabularyCache>> = OnceLock::new();

fn global() -> &'static RwLock<VocabularyCache> {
    GLOBAL.get_or_init(|| RwLock::new(VocabularyCache::new(DEFAULT_CAPACITY)))
}

/// Load the model schemas a document imports through the process-wide
/// vocabulary cache; the diagnostics of resolving and loading the imports are
/// pushed to `diagnostics`.
pub fn load_imports(
    root: &Node,
    base: Option<&Path>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vocabulary {
    let mut cache = global()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.load_imports(root, base, diagnostics)
}

/// The counters of the process-wide vocabulary cache.
pub fn stats() -> CacheStats {
    global()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .stats()
}

/// Empty the process-wide vocabulary cache and reset its counters.
pub fn reset() {
    let mut cache = global()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *cache = VocabularyCache::new(DEFAULT_CAPACITY);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let unique = NEXT.fetch_add(1, AtomicOrdering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-cache-{name}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(dir.join("models")).expect("the temp directory is created");
        dir
    }

    const MODEL: &str = "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n";

    /// The root node of a document parsed over `base` (which may load models
    /// through the process-wide cache; the tests below count only the
    /// isolated cache under test).
    fn root_of(source: &str, base: &Path) -> Node {
        let options = crate::parser::ParseOptions {
            base: Some(base),
            ..crate::parser::ParseOptions::default()
        };
        match crate::parser::parse_recovering(source, &options) {
            Ok(output) => output.document.root,
            Err(diagnostics) => panic!("{diagnostics:?}"),
        }
    }

    #[test]
    fn an_edit_that_keeps_the_use_set_reuses_the_vocabulary() {
        let _vfs = crate::vfs::INSTALL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = temp_dir("reuse");
        std::fs::write(dir.join("models/m.lml"), MODEL).expect("the model writes");
        let mut cache = VocabularyCache::new(8);

        let first_source = "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\n";
        let root = root_of(first_source, &dir);
        let mut diagnostics = Vec::new();
        let first = cache.load_imports(&root, Some(&dir), &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(first.has_module("m"));
        assert_eq!(
            cache.stats(),
            CacheStats {
                hits: 0,
                misses: 1,
                model_loads: 1,
                invalidations: 0,
                evictions: 0,
            }
        );

        // The document text changes; its `use` set does not.
        let edited_source =
            "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\n\nA new paragraph.\n";
        let edited = root_of(edited_source, &dir);
        let mut diagnostics = Vec::new();
        let second = cache.load_imports(&edited, Some(&dir), &mut diagnostics);
        assert_eq!(second, first, "the same vocabulary is returned");
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let stats = cache.stats();
        assert_eq!(stats.hits, 1, "{stats:?}");
        assert_eq!(stats.misses, 1, "{stats:?}");
        assert_eq!(
            stats.model_loads, 1,
            "the model file is not read again: {stats:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_changed_model_file_reloads_the_vocabulary() {
        let _vfs = crate::vfs::INSTALL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = temp_dir("changed-model");
        let model_path = dir.join("models/m.lml");
        std::fs::write(&model_path, MODEL).expect("the model writes");
        let source = "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\n";
        let root = root_of(source, &dir);
        let mut cache = VocabularyCache::new(8);
        let mut diagnostics = Vec::new();
        let first = cache.load_imports(&root, Some(&dir), &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(first.class("m.sample").is_some());
        assert_eq!(cache.stats().model_loads, 1);

        // A model of a different length: the fingerprint changes on every
        // filesystem, whatever the modification time resolution.
        let changed =
            "lml \"1.0\"\n\nmodels M {\n  class Other {\n    attribute title, String\n  }\n}\n";
        std::fs::write(&model_path, changed).expect("the model is rewritten");
        let mut diagnostics = Vec::new();
        let second = cache.load_imports(&root, Some(&dir), &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(second.class("m.other").is_some());
        assert!(second.class("m.sample").is_none());
        let stats = cache.stats();
        assert_eq!(stats.invalidations, 1, "{stats:?}");
        assert_eq!(stats.misses, 2, "{stats:?}");
        assert_eq!(stats.model_loads, 2, "{stats:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_changed_use_set_is_a_miss() {
        let _vfs = crate::vfs::INSTALL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = temp_dir("use-set");
        std::fs::write(dir.join("models/m.lml"), MODEL).expect("the model writes");
        let other =
            "lml \"1.0\"\n\nmodels N {\n  class Note {\n    attribute body, String\n  }\n}\n";
        std::fs::write(dir.join("models/n.lml"), other).expect("the model writes");
        let m_root = root_of("use m from \"models/m.lml\"\n", &dir);
        let n_root = root_of("use n from \"models/n.lml\"\n", &dir);
        let mut cache = VocabularyCache::new(8);
        let mut diagnostics = Vec::new();
        cache.load_imports(&m_root, Some(&dir), &mut diagnostics);
        cache.load_imports(&m_root, Some(&dir), &mut diagnostics);
        assert_eq!(cache.stats().misses, 1);
        assert_eq!(cache.stats().hits, 1);

        let mut diagnostics = Vec::new();
        let vocabulary = cache.load_imports(&n_root, Some(&dir), &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(vocabulary.has_module("n"));
        assert!(!vocabulary.has_module("m"));
        let stats = cache.stats();
        assert_eq!(stats.misses, 2, "{stats:?}");
        assert_eq!(stats.hits, 1, "{stats:?}");
        assert_eq!(stats.model_loads, 2, "{stats:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_model_file_that_appears_or_disappears_invalidates_the_entry() {
        let _vfs = crate::vfs::INSTALL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = temp_dir("appears");
        let model_path = dir.join("models/m.lml");
        let source = "use m from \"models/m.lml\"\n";
        let root = root_of(source, &dir);
        let mut cache = VocabularyCache::new(8);

        // The model file is missing: the vocabulary is empty and the
        // declaration is `SG-IO-001`; the missing file is watched.
        let mut diagnostics = Vec::new();
        let missing = cache.load_imports(&root, Some(&dir), &mut diagnostics);
        assert!(missing.is_empty());
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-IO-001"),
            "{diagnostics:?}"
        );

        // The file appears: the cached diagnostics do not outlive it.
        std::fs::write(&model_path, MODEL).expect("the model writes");
        let mut diagnostics = Vec::new();
        let loaded = cache.load_imports(&root, Some(&dir), &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(loaded.has_module("m"));
        let stats = cache.stats();
        assert_eq!(stats.invalidations, 1, "{stats:?}");
        assert_eq!(stats.model_loads, 1, "{stats:?}");

        // The file disappears: the vocabulary is not served stale.
        std::fs::remove_file(&model_path).expect("the model is removed");
        let mut diagnostics = Vec::new();
        let missing = cache.load_imports(&root, Some(&dir), &mut diagnostics);
        assert!(missing.is_empty());
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-IO-001"),
            "{diagnostics:?}"
        );
        assert_eq!(cache.stats().invalidations, 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_changed_lockfile_is_a_miss() {
        let _vfs = crate::vfs::INSTALL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = temp_dir("lockfile");
        std::fs::write(dir.join("models/m.lml"), MODEL).expect("the model writes");
        let source = "use m from \"models/m.lml\"\n";
        let root = root_of(source, &dir);
        let mut cache = VocabularyCache::new(8);
        let mut diagnostics = Vec::new();
        let first = cache.load_imports(&root, Some(&dir), &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        assert!(first.has_module("m"));

        // A lockfile with a checksum that does not match the model file.
        std::fs::write(
            dir.join("selagraph.lock"),
            "m:\n  version: 0.0.0\n  location: models/m.lml\n  checksum: sha3-256:0000\n",
        )
        .expect("the lockfile writes");
        let mut diagnostics = Vec::new();
        let second = cache.load_imports(&root, Some(&dir), &mut diagnostics);
        assert!(!second.has_module("m"));
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Model-002"),
            "{diagnostics:?}"
        );
        let stats = cache.stats();
        assert_eq!(stats.hits, 0, "{stats:?}");
        assert_eq!(stats.misses, 2, "{stats:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_cache_evicts_the_least_recently_used_vocabulary() {
        let _vfs = crate::vfs::INSTALL_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = temp_dir("evict");
        for name in ["a", "b", "c"] {
            std::fs::write(dir.join(format!("models/{name}.lml")), MODEL)
                .expect("the model writes");
        }
        let a_root = root_of("use a from \"models/a.lml\"\n", &dir);
        let b_root = root_of("use b from \"models/b.lml\"\n", &dir);
        let c_root = root_of("use c from \"models/c.lml\"\n", &dir);
        let mut cache = VocabularyCache::new(2);
        let mut diagnostics = Vec::new();
        cache.load_imports(&a_root, Some(&dir), &mut diagnostics);
        cache.load_imports(&b_root, Some(&dir), &mut diagnostics);
        // Touch `a` so `b` becomes the least recently used.
        cache.load_imports(&a_root, Some(&dir), &mut diagnostics);
        assert_eq!(cache.stats().hits, 1);
        cache.load_imports(&c_root, Some(&dir), &mut diagnostics);
        assert_eq!(cache.stats().evictions, 1);
        assert_eq!(cache.len(), 2);
        cache.load_imports(&a_root, Some(&dir), &mut diagnostics);
        assert_eq!(cache.stats().hits, 2, "`a` was touched before `c` arrived");
        cache.load_imports(&b_root, Some(&dir), &mut diagnostics);
        assert_eq!(cache.stats().misses, 4, "`b` was evicted");
        std::fs::remove_dir_all(&dir).ok();
    }
}

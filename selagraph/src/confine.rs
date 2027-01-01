//! Path confinement for untrusted documents (selagraph/selagraph-rs#152).
//!
//! Selagraph reads files named by a document: model imports (`use … from
//! "…"`), data blocks (`data … from "…"`) and included documents
//! (`include "…"`). An untrusted document can name any path on the host, so
//! the command line, the MCP server and the language server all accept a
//! *confinement*: a set of allowed root directories to which every path the
//! tool itself reads, and every path a document declares, must resolve.
//!
//! Confinement is opt-in and unrestricted by default: an empty root set allows
//! every path. The default is deliberate — the engine is a local tool and the
//! existing behaviour of the command line is unchanged — and the tools
//! document it (`selagraph mcp --root`, `selagraph lsp --root`, and the global
//! `--root` option of the command line). When at least one root is given:
//!
//! * every path is resolved (symlinks canonicalized where the path exists,
//!   lexically normalized otherwise) and must be inside one of the roots;
//! * the declared import, data and include paths of a document are scanned
//!   recursively (a referenced file is read and scanned in turn, up to a fixed
//!   depth) so that an included document cannot escape the roots either;
//! * a refusal is the diagnostic `SG-Confine-001` naming the file and role.
//!
//! This module is the single implementation shared by the CLI, MCP and LSP;
//! it also exposes [`PathConfinement::check_path`] and
//! [`PathConfinement::check_source_references`] so every runtime binding can
//! enforce the same rule.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use crate::core::Diagnostic;

/// The diagnostic code of a path outside the allowed roots.
pub const CONFINEMENT_CODE: &str = "SG-Confine-001";

/// The maximum depth the recursive include/import scan follows: a document
/// including itself (directly or through a cycle) is scanned once per file
/// and stops at this depth.
const MAX_SCAN_DEPTH: usize = 16;

/// A set of allowed root directories. An empty set is unrestricted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathConfinement {
    roots: Vec<PathBuf>,
}

impl PathConfinement {
    /// Unrestricted confinement: every path is allowed (the default).
    pub fn unrestricted() -> Self {
        PathConfinement { roots: Vec::new() }
    }

    /// Confine access to `roots`: each root must exist and be a directory; it
    /// is canonicalized. Duplicates are removed. Passing no roots is
    /// unrestricted, the same as [`PathConfinement::unrestricted`].
    pub fn from_roots(roots: &[PathBuf]) -> Result<Self, String> {
        let mut canonical: Vec<PathBuf> = Vec::new();
        for root in roots {
            let resolved = std::fs::canonicalize(root)
                .map_err(|error| format!("cannot resolve root `{}`: {error}", root.display()))?;
            if !resolved.is_dir() {
                return Err(format!("root `{}` is not a directory", root.display()));
            }
            if !canonical.contains(&resolved) {
                canonical.push(resolved);
            }
        }
        Ok(PathConfinement { roots: canonical })
    }

    /// Whether no root is configured and every path is allowed.
    pub fn is_unrestricted(&self) -> bool {
        self.roots.is_empty()
    }

    /// The canonical root directories, in declaration order.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Refuse a path outside every allowed root.
    ///
    /// Paths are resolved before the check: an existing path is canonicalized
    /// (so a symlink cannot point out of a root), and a path that does not
    /// exist yet is normalized lexically after being made absolute.
    pub fn check_path(&self, path: &Path, role: &str) -> Result<(), String> {
        if self.is_unrestricted() {
            return Ok(());
        }
        let resolved = resolve_for_check(path);
        if self.roots.iter().any(|root| resolved.starts_with(root)) {
            return Ok(());
        }
        Err(self.refusal(path, role))
    }

    /// Refuse a path outside every allowed root as a diagnostic
    /// (`SG-Confine-001`).
    pub fn diagnostic(&self, path: &Path, role: &str) -> Diagnostic {
        Diagnostic {
            constraint: Some(format!(
                "root: {}",
                self.roots
                    .iter()
                    .map(|root| root.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            suggestion: None,
            code: CONFINEMENT_CODE.to_string(),
            path: path.display().to_string(),
            slot: Some(role.to_string()),
            value: Some(path.display().to_string()),
            message: self.refusal(path, role),
            span: None,
        }
    }

    /// Check that every declared import, data and include path of `text`
    /// resolves inside the roots, recursing into the referenced files.
    pub fn check_source_references(&self, text: &str, base: Option<&Path>) -> Result<(), String> {
        if self.is_unrestricted() {
            return Ok(());
        }
        let mut seen = BTreeSet::new();
        self.scan_references(text, base, 0, &mut seen)
    }

    /// Check a document file and its declared references: the file path
    /// itself, its base directory (the directory of the file, where one is
    /// computed) and every path the document declares.
    pub fn check_document(
        &self,
        path: &Path,
        text: &str,
        base: Option<&Path>,
    ) -> Result<(), String> {
        if self.is_unrestricted() {
            return Ok(());
        }
        self.check_path(path, "file")?;
        if let Some(base) = base {
            self.check_path(base, "base")?;
        }
        self.check_source_references(text, base)
    }

    fn refusal(&self, path: &Path, role: &str) -> String {
        let roots: Vec<String> = self
            .roots
            .iter()
            .map(|root| root.display().to_string())
            .collect();
        format!(
            "{role} `{}` is outside the allowed roots ({})",
            path.display(),
            roots.join(", ")
        )
    }

    fn scan_references(
        &self,
        text: &str,
        base: Option<&Path>,
        depth: usize,
        seen: &mut BTreeSet<PathBuf>,
    ) -> Result<(), String> {
        if depth > MAX_SCAN_DEPTH {
            return Ok(());
        }
        for reference in declared_paths(text) {
            let path = Path::new(&reference);
            let resolved = match base {
                Some(base) if !path.is_absolute() => base.join(path),
                _ => path.to_path_buf(),
            };
            self.check_path(&resolved, "import path")?;
            let key = resolve_for_check(&resolved);
            if !seen.insert(key.clone()) {
                continue;
            }
            if let Some(contents) = crate::vfs::read_text(&key) {
                let parent = key.parent().map(Path::to_path_buf);
                self.scan_references(&contents, parent.as_deref(), depth + 1, seen)?;
            }
        }
        Ok(())
    }
}

/// The absolute form of a path for the containment check: the canonical path
/// where the path exists, else a lexically normalized absolute path.
pub fn resolve_for_check(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    if let Ok(canonical) = std::fs::canonicalize(&absolute) {
        return canonical;
    }
    // A path that does not exist yet (a cache directory, an output file)
    // resolves through its nearest existing ancestor so a symlinked root
    // (macOS `/var` -> `/private/var`) still admits the child.
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut cursor = absolute.as_path();
    while let Some(name) = cursor.file_name() {
        suffix.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        if parent.exists() {
            if let Ok(canonical_parent) = std::fs::canonicalize(parent) {
                let mut resolved = canonical_parent;
                for component in suffix.iter().rev() {
                    resolved.push(component);
                }
                return normalize_lexically(&resolved);
            }
            break;
        }
        cursor = parent;
    }
    normalize_lexically(&absolute)
}

/// Resolve `.` and `..` components without touching the filesystem.
pub fn normalize_lexically(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The file paths named by `use … from "…"`, `data … from "…"` and
/// `include "…"` statement lines of a document (outside fenced code blocks).
///
/// The scanner is deliberately lexical: it reads the declarations the engine
/// resolves, before the document is parsed, so a path outside the allowed
/// roots is refused before the engine reads it.
pub fn declared_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(path) = trimmed.strip_prefix("use ").and_then(path_after_from) {
            paths.push(path);
        } else if let Some(path) = trimmed.strip_prefix("data ").and_then(path_after_from) {
            paths.push(path);
        } else if let Some(path) = trimmed.strip_prefix("include ").and_then(first_path_token) {
            paths.push(path);
        }
    }
    paths
}

fn path_after_from(rest: &str) -> Option<String> {
    let mut search = 0usize;
    while let Some(offset) = rest[search..].find("from") {
        let at = search + offset;
        let before_ok = rest[..at].chars().last().is_some_and(char::is_whitespace);
        let after = &rest[at + 4..];
        let after_ok = after.chars().next().is_some_and(char::is_whitespace);
        if before_ok && after_ok {
            return first_path_token(after.trim_start());
        }
        search = at + 4;
    }
    None
}

fn first_path_token(text: &str) -> Option<String> {
    let text = text.trim_start();
    let mut characters = text.chars();
    let first = characters.next()?;
    if first == '"' || first == '\'' {
        let mut path = String::new();
        let mut escaped = false;
        for character in characters {
            if escaped {
                path.push(character);
                escaped = false;
                continue;
            }
            if character == '\\' {
                escaped = true;
                continue;
            }
            if character == first {
                break;
            }
            path.push(character);
        }
        return (!path.is_empty()).then_some(path);
    }
    let token: String = text
        .chars()
        .take_while(|character| !character.is_whitespace())
        .collect();
    (!token.is_empty()).then_some(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("selagraph-confine-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the temp dir creates");
        dir
    }

    #[test]
    fn unrestricted_allows_every_path() {
        let confinement = PathConfinement::unrestricted();
        assert!(confinement.is_unrestricted());
        assert!(confinement
            .check_path(Path::new("/etc/passwd"), "file")
            .is_ok());
        assert!(confinement
            .check_source_references("use m from \"/etc/model.lml\"\n", None)
            .is_ok());
        assert!(confinement.roots().is_empty());
    }

    #[test]
    fn a_path_inside_a_root_is_allowed_and_outside_is_refused() {
        let root = temp_dir("inside");
        let inside = root.join("doc.sel");
        std::fs::write(&inside, "~~ Scope\n").unwrap();
        let outside = temp_dir("outside");
        let confinement =
            PathConfinement::from_roots(std::slice::from_ref(&root)).expect("the root resolves");
        assert!(!confinement.is_unrestricted());
        assert!(confinement.check_path(&inside, "file").is_ok());
        let error = confinement
            .check_path(&outside.join("other.sel"), "file")
            .expect_err("a path outside the root is refused");
        assert!(error.contains("outside the allowed roots"), "{error}");
        assert!(error.contains("file"), "{error}");
        let diagnostic = confinement.diagnostic(&outside.join("other.sel"), "file");
        assert_eq!(diagnostic.code, CONFINEMENT_CODE);
        assert_eq!(diagnostic.slot.as_deref(), Some("file"));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn lexical_parent_traversal_cannot_escape_a_root() {
        let root = temp_dir("traverse");
        let confinement =
            PathConfinement::from_roots(std::slice::from_ref(&root)).expect("the root resolves");
        let escape = root.join("../elsewhere/file.sel");
        let error = confinement
            .check_path(&escape, "file")
            .expect_err("`..` cannot climb out of the root");
        assert!(error.contains("outside the allowed roots"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_symlink_pointing_out_of_a_root_is_refused() {
        #[cfg(unix)]
        {
            let root = temp_dir("symlink-root");
            let outside = temp_dir("symlink-outside");
            let target = outside.join("secret.sel");
            std::fs::write(&target, "~~ Secret\n").unwrap();
            let link = root.join("link.sel");
            std::os::unix::fs::symlink(&target, &link).expect("the symlink creates");
            let confinement = PathConfinement::from_roots(std::slice::from_ref(&root))
                .expect("the root resolves");
            assert!(confinement.check_path(&link, "file").is_err());
            let _ = std::fs::remove_dir_all(&root);
            let _ = std::fs::remove_dir_all(&outside);
        }
    }

    #[test]
    fn declared_imports_and_includes_are_checked_recursively() {
        let root = temp_dir("refs");
        let models = root.join("models");
        std::fs::create_dir_all(&models).unwrap();
        let inner = models.join("inner.sel");
        std::fs::write(&inner, "include \"../../outside.sel\"\n").unwrap();
        let escaped = root.parent().unwrap().join("outside.sel");
        std::fs::write(&escaped, "~~ Outside\n").unwrap();
        let confinement =
            PathConfinement::from_roots(std::slice::from_ref(&root)).expect("the root resolves");
        let text = format!("include \"{}\"\n", inner.display());
        let error = confinement
            .check_source_references(&text, Some(&root))
            .expect_err("the nested include escapes the root");
        assert!(error.contains("outside the allowed roots"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&escaped);
    }

    #[test]
    fn declarations_inside_fenced_code_are_ignored() {
        let text = "```\ninclude \"/etc/passwd\"\n```\n\nuse m from \"model.lml\"\n\ndata x from \"data.json\"\n\ninclude \"part.sel\"\n";
        let paths = declared_paths(text);
        assert_eq!(paths, vec!["model.lml", "data.json", "part.sel"]);
    }

    #[test]
    fn a_root_that_does_not_exist_is_an_error() {
        let error = PathConfinement::from_roots(&[PathBuf::from("/nonexistent/selagraph-root")])
            .expect_err("a missing root is refused");
        assert!(error.contains("cannot resolve root"), "{error}");
    }
}

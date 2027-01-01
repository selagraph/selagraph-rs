//! Command-line path confinement and the JSON-lines audit log
//! (selagraph/selagraph-rs#152).
//!
//! The command line accepts a global `--root <dir>` option (repeatable)
//! before the verb: every document path, base directory and declared import,
//! data or include path must resolve inside the named roots. The MCP server
//! and the language server accept the same `--root` option, enforced through
//! the same [`selagraph::confine::PathConfinement`] implementation. With no
//! root the tools are unrestricted (the documented default).
//!
//! The MCP and LSP servers accept `--audit-log <file>`: every tool call,
//! request and path-policy decision is appended to the file as one JSON
//! object per line (RFC 3339 timestamp, server, event, decision and detail).

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::{json, Value as Json};

use selagraph::confine::PathConfinement;
use selagraph::core::Diagnostic;

static CONFINEMENT: OnceLock<PathConfinement> = OnceLock::new();

/// Extract the global `--root <dir>` / `--root=<dir>` options from `args` and
/// return the confinement with the remaining arguments. A verb that handles
/// `--root` itself (`mcp`, `evaluator`) is not passed through this function.
pub fn extract_roots(args: &[String]) -> Result<(PathConfinement, Vec<String>), String> {
    let mut roots = Vec::new();
    let mut rest = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--root" {
            let Some(value) = args.get(index + 1) else {
                return Err("--root needs a directory".to_string());
            };
            roots.push(PathBuf::from(value));
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--root=") {
            roots.push(PathBuf::from(value));
            index += 1;
        } else {
            rest.push(args[index].clone());
            index += 1;
        }
    }
    let confinement = PathConfinement::from_roots(&roots)?;
    Ok((confinement, rest))
}

/// Install the process-wide confinement of the command line.
pub fn install(confinement: PathConfinement) {
    let _ = CONFINEMENT.set(confinement);
}

/// The process-wide confinement: unrestricted until installed.
pub fn confinement() -> &'static PathConfinement {
    CONFINEMENT.get_or_init(PathConfinement::unrestricted)
}

/// Check a path the command line is about to read (`file`, `base`, `output`)
/// against the process-wide confinement.
pub fn check_path(path: &Path, role: &str) -> Result<(), Diagnostic> {
    confinement()
        .check_path(path, role)
        .map_err(|message| confinement_diagnostic(confinement(), path, role, &message))
}

/// Check a document's declared imports and includes against the confinement.
pub fn check_references(text: &str, base: Option<&Path>) -> Result<(), Diagnostic> {
    confinement()
        .check_source_references(text, base)
        .map_err(|message| {
            confinement_diagnostic(
                confinement(),
                base.unwrap_or_else(|| Path::new("<document>")),
                "import path",
                &message,
            )
        })
}

fn confinement_diagnostic(
    confinement: &PathConfinement,
    path: &Path,
    role: &str,
    message: &str,
) -> Diagnostic {
    let mut diagnostic = confinement.diagnostic(path, role);
    diagnostic.message = message.to_string();
    diagnostic
}

/// Parse the server options of `selagraph mcp` and `selagraph lsp`:
/// `--root <dir>` (repeatable) and `--audit-log <file>` (or `=`-joined).
pub fn parse_server_options(
    args: &[String],
    usage: &str,
) -> Result<(PathConfinement, AuditLog), String> {
    let mut roots = Vec::new();
    let mut audit_path = None;
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--root" {
            let Some(value) = args.get(index + 1) else {
                return Err(format!("usage: {usage}"));
            };
            roots.push(PathBuf::from(value));
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--root=") {
            roots.push(PathBuf::from(value));
            index += 1;
        } else if argument == "--audit-log" {
            let Some(value) = args.get(index + 1) else {
                return Err(format!("usage: {usage}"));
            };
            audit_path = Some(PathBuf::from(value));
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--audit-log=") {
            audit_path = Some(PathBuf::from(value));
            index += 1;
        } else {
            return Err(format!("unknown argument `{argument}` (usage: {usage})"));
        }
    }
    let confinement = PathConfinement::from_roots(&roots)?;
    Ok((confinement, AuditLog::new(audit_path)))
}

/// The JSON-lines audit log of an MCP or LSP server: `None` when no
/// `--audit-log` file was given.
#[derive(Clone, Debug, Default)]
pub struct AuditLog {
    path: Option<PathBuf>,
}

impl AuditLog {
    /// An audit log at `path`, or a disabled log for `None`.
    pub fn new(path: Option<PathBuf>) -> Self {
        AuditLog { path }
    }

    /// Append one record: every record carries the RFC 3339 timestamp, the
    /// server name (`mcp` or `lsp`) and the event (`request`, `tool_call`,
    /// `policy`).
    pub fn record(&self, server: &str, event: &str, mut fields: Json) {
        let Some(path) = &self.path else {
            return;
        };
        let mut object = serde_json::Map::new();
        object.insert(
            "timestamp".to_string(),
            json!(selagraph::provenance::timestamp_now()),
        );
        object.insert("server".to_string(), json!(server));
        object.insert("event".to_string(), json!(event));
        if let Some(extra) = fields.as_object_mut() {
            for (key, value) in extra.iter() {
                object.insert(key.clone(), value.clone());
            }
        }
        let line = serde_json::to_string(&Json::Object(object)).unwrap_or_default();
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{line}");
        }
    }

    /// Record a request with its method and, where known, the document URI or
    /// path and the path-policy decision.
    pub fn request(&self, server: &str, method: &str, target: Option<&str>, decision: &str) {
        let mut fields = serde_json::Map::new();
        fields.insert("method".to_string(), json!(method));
        if let Some(target) = target {
            fields.insert("target".to_string(), json!(target));
        }
        fields.insert("policy".to_string(), json!({"decision": decision}));
        self.record(server, "request", Json::Object(fields));
    }

    /// Record a path-policy decision: allowed or denied, with the role, path
    /// and reason.
    pub fn policy(&self, server: &str, decision: &str, path: &Path, role: &str, reason: &str) {
        self.record(
            server,
            "policy",
            json!({
                "decision": decision,
                "path": path.display().to_string(),
                "role": role,
                "reason": reason,
            }),
        );
    }
}

/// Whether the LSP document URI's path lies inside the confinement (a URI
/// with no filesystem path, such as `untitled:`, is allowed).
pub fn confine_lsp_uri(
    confinement: &PathConfinement,
    uri: &str,
) -> Result<Option<PathBuf>, String> {
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    if uri.starts_with("untitled:") || path.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(path);
    confinement.check_path(&path, "document")?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_roots_pulls_the_root_options_out_of_the_arguments() {
        let root = std::env::temp_dir();
        let root = root.to_string_lossy().to_string();
        let args: Vec<String> = vec![
            "check".to_string(),
            "--root".to_string(),
            root.clone(),
            "a.sel".to_string(),
            format!("--root={root}"),
        ];
        let (confinement, rest) = extract_roots(&args).expect("the roots resolve");
        assert_eq!(
            confinement.roots().len(),
            1,
            "duplicate roots are canonicalized once"
        );
        assert_eq!(rest, vec!["check", "a.sel"]);
    }

    #[test]
    fn parse_server_options_reads_root_and_audit_log() {
        let root = std::env::temp_dir();
        let audit_path = root.join("audit.jsonl");
        let args: Vec<String> = vec![
            "--root".to_string(),
            root.to_string_lossy().to_string(),
            "--audit-log".to_string(),
            audit_path.to_string_lossy().to_string(),
        ];
        let (confinement, audit) = parse_server_options(&args, "usage").expect("the options parse");
        assert!(!confinement.is_unrestricted());
        assert!(audit.path.is_some());
        let unknown = parse_server_options(&["--nope".to_string()], "usage");
        assert!(unknown.is_err());
    }

    #[test]
    fn the_audit_log_appends_json_lines() {
        let dir = std::env::temp_dir().join(format!("selagraph-audit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("audit.jsonl");
        let audit = AuditLog::new(Some(path.clone()));
        audit.request(
            "lsp",
            "textDocument/didOpen",
            Some("file:///a.sel"),
            "allowed",
        );
        audit.policy(
            "lsp",
            "denied",
            Path::new("/etc/passwd"),
            "document",
            "outside",
        );
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<Json> = text
            .lines()
            .map(|line| serde_json::from_str(line).expect("each line is JSON"))
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["server"], "lsp");
        assert_eq!(lines[0]["event"], "request");
        assert_eq!(lines[0]["policy"]["decision"], "allowed");
        assert_eq!(lines[1]["event"], "policy");
        assert_eq!(lines[1]["decision"], "denied");
        assert!(lines[0]["timestamp"]
            .as_str()
            .is_some_and(|ts| ts.ends_with('Z')));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

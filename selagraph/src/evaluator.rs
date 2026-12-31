//! The capability and evaluator boundary (selagraph/selagraph-rs#164).
//!
//! Selagraph preserves and embeds Primmel models ([`crate::primmel`]) but does
//! not reimplement Primmel's executable semantics (check, coverage, OCL/limit
//! evaluation, conformance tests and verdicts, processes, evidence,
//! passports). Those semantics belong to the Primmel kernel. This module is the
//! boundary that delegates to an external evaluator process:
//!
//! * the profile manifest's `evaluator` field names the semantics provider
//!   (`primmel`; `external:primmel` is accepted as the legacy spelling); the
//!   provider is configured by the environment
//!   variable [`PRIMMEL_EVALUATOR_ENV`] (or [`EVALUATOR_ENV`]) naming the
//!   evaluator executable, or a `primmel` executable on `PATH`;
//! * [`EvaluatorAdapter::invoke`] runs the external evaluator on canonical LML
//!   text with a versioned JSON protocol on stdin/stdout and returns a
//!   structured [`EvaluatorOutcome`] with the evaluator's results, the
//!   structured diagnostics it returned, and provenance (program, exit code,
//!   source hash);
//! * where the evaluator is absent or fails, the outcome is explicitly
//!   **degraded**: the data stays preserved, a clear diagnostic is returned
//!   (`SG-Evaluator-001`, `SG-Evaluator-002`, `SG-Evaluator-003`) and no
//!   verdict is fabricated;
//! * paths supplied to the evaluator are confined to the configured roots
//!   (`SG-Evaluator-003`), consistent with the MCP/LSP rules.
//!
//! Selagraph executes natively everything in the Selagraph profile (document
//! graph, prose, localization, templates/views, evaluation/assertions,
//! projections) and delegates every construct in the Primmel profile's
//! executable set.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Map as JsonMap, Value as Json};

use crate::core::Diagnostic;
use crate::profile::{PRIMMEL_EVALUATOR, SELM_EVALUATOR};

/// The environment variable naming the external evaluator executable.
pub const EVALUATOR_ENV: &str = "SELAGRAPH_EVALUATOR";
/// The environment variable naming the external Primmel evaluator executable
/// (takes precedence over [`EVALUATOR_ENV`] for the Primmel profile).
pub const PRIMMEL_EVALUATOR_ENV: &str = "SELAGRAPH_PRIMMEL_EVALUATOR";
/// The name of the Primmel kernel executable looked up on `PATH`.
pub const PRIMMEL_PROGRAM: &str = "primmel";
/// The evaluator protocol version on stdin/stdout.
pub const EVALUATOR_PROTOCOL: &str = "selagraph-evaluator/1";
/// The default timeout of one evaluator invocation, in seconds.
pub const EVALUATOR_TIMEOUT_SECS: u64 = 30;

/// The queries the adapter can ask of an external evaluator.
pub const QUERIES: &[&str] = &["check", "coverage", "verdict", "evaluate"];

/// A query to the external evaluator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvaluatorQuery {
    /// Check the package / document.
    Check,
    /// Report conformance coverage.
    Coverage,
    /// Query verdicts.
    Verdict,
    /// Evaluate an expression or instance.
    Evaluate,
}

impl EvaluatorQuery {
    /// Parse a query name; `None` where it is not one of [`QUERIES`].
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "check" => Some(Self::Check),
            "coverage" => Some(Self::Coverage),
            "verdict" | "verdicts" => Some(Self::Verdict),
            "evaluate" | "eval" => Some(Self::Evaluate),
            _ => None,
        }
    }

    /// The protocol name of the query.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Coverage => "coverage",
            Self::Verdict => "verdict",
            Self::Evaluate => "evaluate",
        }
    }
}

/// A request to the external evaluator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvaluatorRequest {
    /// The semantics provider (`primmel`).
    pub provider: String,
    /// The query name (`check`, `coverage`, `verdict`, `evaluate`).
    pub query: String,
    /// The canonical LML text of the package/document.
    pub source: String,
    /// An optional subject or instance id the query names.
    pub subject: Option<String>,
    /// An optional package/document file path, confined to [`Self::roots`].
    pub path: Option<PathBuf>,
    /// The allowed roots for [`Self::path`]; empty means the path is refused
    /// unless no path is given.
    pub roots: Vec<PathBuf>,
}

/// Provenance of one evaluator invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvaluatorProvenance {
    /// The configured or discovered evaluator program, where any.
    pub program: Option<String>,
    /// The process exit code, where the evaluator ran.
    pub exit_code: Option<i32>,
    /// The SHA3-256 checksum of the submitted source text.
    pub source_hash: Option<String>,
    /// The provider named in the request.
    pub provider: String,
}

/// The structured outcome of an evaluator call.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatorOutcome {
    /// Whether the external evaluator produced a result.
    pub ok: bool,
    /// `ok`, `degraded` (evaluator unavailable) or `error` (evaluator failed).
    pub status: String,
    /// The provider the request named.
    pub provider: String,
    /// The query that was asked.
    pub query: String,
    /// The structured results the evaluator returned (never fabricated).
    pub results: Json,
    /// Structured diagnostics: engine diagnostics, or the evaluator's own.
    pub diagnostics: Vec<Diagnostic>,
    /// Provenance of the call.
    pub provenance: EvaluatorProvenance,
}

impl EvaluatorOutcome {
    /// The JSON report of the outcome (the CLI, C ABI, wasm and MCP shape).
    pub fn to_json(&self) -> Json {
        let mut provenance = JsonMap::new();
        provenance.insert("provider".to_string(), json!(self.provenance.provider));
        provenance.insert("protocol".to_string(), json!(EVALUATOR_PROTOCOL));
        if let Some(program) = &self.provenance.program {
            provenance.insert("program".to_string(), json!(program));
        }
        if let Some(exit_code) = self.provenance.exit_code {
            provenance.insert("exit_code".to_string(), json!(exit_code));
        }
        if let Some(hash) = &self.provenance.source_hash {
            provenance.insert("source_hash".to_string(), json!(hash));
        }
        json!({
            "ok": self.ok,
            "status": self.status,
            "provider": self.provider,
            "query": self.query,
            "results": self.results,
            "diagnostics": self
                .diagnostics
                .iter()
                .map(crate::canonical_lml::diagnostic_json)
                .collect::<Vec<_>>(),
            "provenance": Json::Object(provenance),
        })
    }
}

/// The external evaluator adapter.
#[derive(Debug, Clone, Default)]
pub struct EvaluatorAdapter {
    /// The provider to delegate to (`primmel` by default).
    pub provider: String,
    /// The evaluator executable, where explicitly configured.
    pub program: Option<PathBuf>,
    /// The roots paths are confined to.
    pub roots: Vec<PathBuf>,
    /// The timeout of one invocation.
    pub timeout: Duration,
}

impl EvaluatorAdapter {
    /// The adapter configured from the environment for the Primmel provider.
    pub fn from_env() -> Self {
        EvaluatorAdapter {
            provider: PRIMMEL_EVALUATOR.to_string(),
            program: configured_program(PRIMMEL_EVALUATOR),
            roots: Vec::new(),
            timeout: Duration::from_secs(EVALUATOR_TIMEOUT_SECS),
        }
    }

    /// A Primmel adapter confined to `roots`.
    pub fn primmel(roots: Vec<PathBuf>) -> Self {
        EvaluatorAdapter {
            provider: PRIMMEL_EVALUATOR.to_string(),
            program: configured_program(PRIMMEL_EVALUATOR),
            roots,
            timeout: Duration::from_secs(EVALUATOR_TIMEOUT_SECS),
        }
    }

    /// Whether the configured provider is available.
    pub fn available(&self) -> bool {
        evaluator_available(&self.provider)
    }

    /// Negotiate capabilities with the evaluator: what can be delegated, where
    /// the evaluator is and what happens when it is absent.
    pub fn capabilities(&self) -> Json {
        let program = self
            .program
            .as_ref()
            .map(|path| path.display().to_string())
            .or_else(|| configured_program(&self.provider).map(|path| path.display().to_string()));
        let available = evaluator_available(&self.provider);
        json!({
            "provider": self.provider,
            "available": available,
            "program": program,
            "protocol": EVALUATOR_PROTOCOL,
            "queries": QUERIES,
            "delegated": self.provider != SELM_EVALUATOR,
            "native": self.provider == SELM_EVALUATOR,
            "degraded_diagnostic": if available { Json::Null } else { json!("SG-Evaluator-001") },
        })
    }

    /// Ask the evaluator `query` about canonical LML `source`.
    pub fn check(&self, query: EvaluatorQuery, source: &str) -> EvaluatorOutcome {
        self.invoke(&EvaluatorRequest {
            provider: self.provider.clone(),
            query: query.as_str().to_string(),
            source: source.to_string(),
            subject: None,
            path: None,
            roots: self.roots.clone(),
        })
    }

    /// Ask the evaluator `query` about the document file `path`, confined to
    /// the adapter's roots.
    pub fn check_file(&self, query: EvaluatorQuery, path: &Path) -> EvaluatorOutcome {
        let source = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                return EvaluatorOutcome {
                    ok: false,
                    status: "error".to_string(),
                    provider: self.provider.clone(),
                    query: query.as_str().to_string(),
                    results: Json::Null,
                    diagnostics: vec![Diagnostic {
                        constraint: None,
                        suggestion: None,
                        code: "SG-IO-001".to_string(),
                        path: path.display().to_string(),
                        slot: None,
                        value: None,
                        message: format!(
                            "the package `{}` cannot be read: {error}",
                            path.display()
                        ),
                        span: None,
                    }],
                    provenance: EvaluatorProvenance {
                        provider: self.provider.clone(),
                        ..Default::default()
                    },
                };
            }
        };
        self.invoke(&EvaluatorRequest {
            provider: self.provider.clone(),
            query: query.as_str().to_string(),
            source,
            subject: None,
            path: Some(path.to_path_buf()),
            roots: self.roots.clone(),
        })
    }

    /// Invoke the external evaluator for `request`.
    pub fn invoke(&self, request: &EvaluatorRequest) -> EvaluatorOutcome {
        let source_hash = crate::registry::checksum_of(request.source.as_bytes());
        let provenance = EvaluatorProvenance {
            program: None,
            exit_code: None,
            source_hash: Some(source_hash),
            provider: request.provider.clone(),
        };
        if request.provider == SELM_EVALUATOR {
            return EvaluatorOutcome {
                ok: false,
                status: "error".to_string(),
                provider: request.provider.clone(),
                query: request.query.clone(),
                results: Json::Null,
                diagnostics: vec![evaluator_diagnostic(
                    "SG-Evaluator-002",
                    "the Selagraph evaluator is native and has no external adapter; nothing to invoke",
                    None,
                )],
                provenance,
            };
        }
        if let Some(path) = &request.path {
            if let Some(diagnostic) = confinement_violation(path, &request.roots) {
                return EvaluatorOutcome {
                    ok: false,
                    status: "error".to_string(),
                    provider: request.provider.clone(),
                    query: request.query.clone(),
                    results: Json::Null,
                    diagnostics: vec![diagnostic],
                    provenance,
                };
            }
        }
        let program = self
            .program
            .clone()
            .or_else(|| configured_program(&request.provider));
        let Some(program) = program else {
            return EvaluatorOutcome {
                ok: false,
                status: "degraded".to_string(),
                provider: request.provider.clone(),
                query: request.query.clone(),
                results: Json::Null,
                diagnostics: vec![unavailable_diagnostic(&request.provider)],
                provenance,
            };
        };
        let mut provenance = provenance;
        provenance.program = Some(program.display().to_string());
        let payload = json!({
            "protocol": EVALUATOR_PROTOCOL,
            "profile": crate::profile::PRIMMEL_PROFILE_PREFIX,
            "provider": request.provider,
            "query": request.query,
            "subject": request.subject,
            "source": request.source,
        });
        let payload = match serde_json::to_string(&payload) {
            Ok(text) => text,
            Err(error) => {
                return EvaluatorOutcome {
                    ok: false,
                    status: "error".to_string(),
                    provider: request.provider.clone(),
                    query: request.query.clone(),
                    results: Json::Null,
                    diagnostics: vec![evaluator_diagnostic(
                        "SG-Evaluator-002",
                        &format!("the evaluator request cannot be encoded: {error}"),
                        None,
                    )],
                    provenance,
                };
            }
        };
        let output = run_program(&program, &payload, self.timeout);
        match output {
            Err(error) => EvaluatorOutcome {
                ok: false,
                status: "error".to_string(),
                provider: request.provider.clone(),
                query: request.query.clone(),
                results: Json::Null,
                diagnostics: vec![evaluator_diagnostic(
                    "SG-Evaluator-002",
                    &format!("the evaluator `{}` cannot run: {error}", program.display()),
                    Some(&program.display().to_string()),
                )],
                provenance,
            },
            Ok(ProcessOutput {
                exit_code,
                stdout,
                stderr,
            }) => {
                provenance.exit_code = Some(exit_code);
                if exit_code != 0 {
                    return EvaluatorOutcome {
                        ok: false,
                        status: "error".to_string(),
                        provider: request.provider.clone(),
                        query: request.query.clone(),
                        results: Json::Null,
                        diagnostics: vec![evaluator_diagnostic(
                            "SG-Evaluator-002",
                            &format!(
                                "the evaluator `{}` exited with status {exit_code}: {}",
                                program.display(),
                                stderr.trim()
                            ),
                            Some(&program.display().to_string()),
                        )],
                        provenance,
                    };
                }
                match parse_evaluator_response(&stdout) {
                    Ok(response) => EvaluatorOutcome {
                        ok: response.ok,
                        status: if response.ok {
                            "ok".to_string()
                        } else {
                            "error".to_string()
                        },
                        provider: decision_provider(&response, &request.provider),
                        query: request.query.clone(),
                        results: response.results,
                        diagnostics: response.diagnostics,
                        provenance,
                    },
                    Err(diagnostic) => EvaluatorOutcome {
                        ok: false,
                        status: "error".to_string(),
                        provider: request.provider.clone(),
                        query: request.query.clone(),
                        results: Json::Null,
                        diagnostics: vec![diagnostic],
                        provenance,
                    },
                }
            }
        }
    }
}

fn decision_provider(response: &ParsedResponse, fallback: &str) -> String {
    response
        .provider
        .clone()
        .unwrap_or_else(|| fallback.to_string())
}

/// The raw output of one evaluator process.
struct ProcessOutput {
    exit_code: i32,
    stdout: String,
    stderr: String,
}

/// A parsed evaluator response.
struct ParsedResponse {
    ok: bool,
    provider: Option<String>,
    results: Json,
    diagnostics: Vec<Diagnostic>,
}

fn parse_evaluator_response(stdout: &str) -> Result<ParsedResponse, Diagnostic> {
    let text = stdout.trim();
    if text.is_empty() {
        return Err(evaluator_diagnostic(
            "SG-Evaluator-002",
            "the evaluator produced no JSON response",
            None,
        ));
    }
    let value: Json = serde_json::from_str(text).map_err(|error| {
        evaluator_diagnostic(
            "SG-Evaluator-002",
            &format!("the evaluator response is not JSON: {error}"),
            None,
        )
    })?;
    let object = value.as_object().ok_or_else(|| {
        evaluator_diagnostic(
            "SG-Evaluator-002",
            "the evaluator response is not a JSON object",
            None,
        )
    })?;
    let ok = object.get("ok").and_then(Json::as_bool).unwrap_or(true);
    let provider = object
        .get("provider")
        .and_then(Json::as_str)
        .map(str::to_string);
    let mut diagnostics = Vec::new();
    if let Some(items) = object.get("diagnostics").and_then(Json::as_array) {
        for item in items {
            let code = item
                .get("code")
                .and_then(Json::as_str)
                .unwrap_or("SG-Evaluator-004")
                .to_string();
            let message = item
                .get("message")
                .and_then(Json::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| item.to_string());
            diagnostics.push(Diagnostic {
                constraint: item
                    .get("constraint")
                    .and_then(Json::as_str)
                    .map(str::to_string),
                suggestion: item
                    .get("suggestion")
                    .and_then(Json::as_str)
                    .map(str::to_string),
                code,
                path: item
                    .get("path")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string(),
                slot: item.get("slot").and_then(Json::as_str).map(str::to_string),
                value: item.get("value").and_then(Json::as_str).map(str::to_string),
                message,
                span: None,
            });
        }
    }
    let results = object.get("results").cloned().unwrap_or_else(|| {
        let mut rest = object.clone();
        rest.remove("ok");
        rest.remove("provider");
        rest.remove("diagnostics");
        if rest.is_empty() {
            Json::Null
        } else {
            Json::Object(rest)
        }
    });
    Ok(ParsedResponse {
        ok,
        provider,
        results,
        diagnostics,
    })
}

/// Run `program` with `payload` on stdin, returning its output. `program` may
/// be a path to an executable or an executable name found on `PATH`; it is
/// invoked directly (never through a shell).
fn run_program(program: &Path, payload: &str, timeout: Duration) -> Result<ProcessOutput, String> {
    let mut child = Command::new(program)
        .arg("evaluate")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buffer = String::new();
        if let Some(pipe) = stdout_pipe.as_mut() {
            let _ = pipe.read_to_string(&mut buffer);
        }
        buffer
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buffer = String::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_string(&mut buffer);
        }
        buffer
    });
    let start = Instant::now();
    let exit_status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error.to_string()),
        }
    };
    let Some(status) = exit_status else {
        return Err(format!("timed out after {} seconds", timeout.as_secs()));
    };
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    Ok(ProcessOutput {
        exit_code: status.code().unwrap_or(-1),
        stdout,
        stderr,
    })
}

/// Whether a provider names the Primmel kernel: the reserved evaluator
/// `primmel` or its legacy spelling `external:primmel`.
pub fn is_primmel_provider(provider: &str) -> bool {
    provider == PRIMMEL_EVALUATOR || provider == crate::profile::PRIMMEL_EVALUATOR_ALIAS
}

/// Whether the evaluator of `provider` is available in this environment.
pub fn evaluator_available(provider: &str) -> bool {
    if provider == SELM_EVALUATOR {
        return true;
    }
    configured_program(provider).is_some()
}

/// The configured evaluator program for `provider`: the environment variable,
/// then `primmel` on `PATH` for the Primmel provider.
pub fn configured_program(provider: &str) -> Option<PathBuf> {
    if provider == SELM_EVALUATOR {
        return None;
    }
    let candidates: &[&str] = if is_primmel_provider(provider) {
        &[PRIMMEL_EVALUATOR_ENV, EVALUATOR_ENV]
    } else {
        &[EVALUATOR_ENV]
    };
    for name in candidates {
        if let Some(value) = std::env::var_os(name) {
            if !value.is_empty() {
                return Some(PathBuf::from(value));
            }
        }
    }
    if is_primmel_provider(provider) {
        return find_on_path(PRIMMEL_PROGRAM);
    }
    None
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Check that `path` lies inside one of `roots` (lexically normalized and, for
/// existing paths, canonicalized). An empty `roots` refuses every path.
pub fn confinement_violation(path: &Path, roots: &[PathBuf]) -> Option<Diagnostic> {
    if roots.is_empty() {
        return Some(evaluator_diagnostic(
            "SG-Evaluator-003",
            &format!(
                "the package path `{}` is not allowed: no root directory is configured",
                path.display()
            ),
            Some(&path.display().to_string()),
        ));
    }
    let resolved_path = resolve_path(path);
    for root in roots {
        let resolved_root = resolve_path(root);
        if resolved_path == resolved_root || resolved_path.starts_with(&resolved_root) {
            return None;
        }
    }
    Some(evaluator_diagnostic(
        "SG-Evaluator-003",
        &format!(
            "the package path `{}` is outside the configured roots",
            path.display()
        ),
        Some(&path.display().to_string()),
    ))
}

fn resolve_path(path: &Path) -> PathBuf {
    if let Ok(resolved) = path.canonicalize() {
        return simplify_verbatim(resolved);
    }
    // A missing path: canonicalize the nearest existing ancestor (resolving
    // Windows short names and symlinks) and re-append the remaining
    // components.
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut current = path;
    while let Some(parent) = current.parent() {
        if let Some(name) = current.file_name() {
            suffix.push(name.to_os_string());
        }
        if let Ok(resolved) = parent.canonicalize() {
            let mut out = simplify_verbatim(resolved);
            for part in suffix.iter().rev() {
                out.push(part);
            }
            return simplify_verbatim(out);
        }
        current = parent;
    }
    simplify_verbatim(normalize_lexically(path))
}

/// Strip the Windows verbatim path prefix (`\\?\`) so canonicalized
/// existing paths and lexically normalized missing paths compare under the
/// same prefix.
fn simplify_verbatim(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

fn normalize_lexically(path: &Path) -> PathBuf {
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
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

fn unavailable_diagnostic(provider: &str) -> Diagnostic {
    Diagnostic {
        constraint: Some(format!("profile evaluator: {provider}")),
        suggestion: Some(format!(
            "Set {PRIMMEL_EVALUATOR_ENV} to the Primmel evaluator executable to delegate execution."
        )),
        code: "SG-Evaluator-001".to_string(),
        path: "evaluator".to_string(),
        slot: Some("evaluator".to_string()),
        value: Some(provider.to_string()),
        message: format!(
            "the semantics provider `{provider}` is unavailable: the data is preserved, no verdict is fabricated and execution is degraded"
        ),
        span: None,
    }
}

fn evaluator_diagnostic(code: &str, message: &str, value: Option<&str>) -> Diagnostic {
    Diagnostic {
        constraint: Some(format!("evaluator protocol {EVALUATOR_PROTOCOL}")),
        suggestion: None,
        code: code.to_string(),
        path: "evaluator".to_string(),
        slot: Some("evaluator".to_string()),
        value: value.map(str::to_string),
        message: message.to_string(),
        span: None,
    }
}

/// Convenience: invoke an adapter on `source` for `query` with optional
/// explicit roots, returning the JSON report.
pub fn check_json(provider: &str, query: &str, source: &str, roots: Vec<PathBuf>) -> Json {
    let Some(query) = EvaluatorQuery::parse(query) else {
        return EvaluatorOutcome {
            ok: false,
            status: "error".to_string(),
            provider: provider.to_string(),
            query: query.to_string(),
            results: Json::Null,
            diagnostics: vec![evaluator_diagnostic(
                "SG-Evaluator-002",
                &format!(
                    "unknown evaluator query `{query}` (expected one of {})",
                    QUERIES.join(", ")
                ),
                None,
            )],
            provenance: EvaluatorProvenance {
                provider: provider.to_string(),
                ..Default::default()
            },
        }
        .to_json();
    };
    let adapter = EvaluatorAdapter {
        provider: provider.to_string(),
        program: configured_program(provider),
        roots,
        timeout: Duration::from_secs(EVALUATOR_TIMEOUT_SECS),
    };
    adapter.check(query, source).to_json()
}

//! The Model Context Protocol server: `selagraph mcp`.
//!
//! The server speaks JSON-RPC 2.0 over standard input and output — one JSON
//! message per line, the MCP stdio transport — on the same engine as the
//! command line. It negotiates the protocol version from the advertised list
//! ([`catalog::PROTOCOL_VERSIONS`], newest first) instead of echoing an
//! arbitrary client version, declares the `tools`, `resources` and `prompts`
//! capabilities, and returns server instructions in `initialize`.
//!
//! * `initialize` — the negotiated protocol version, the server capabilities
//!   (`tools`, `resources`, `prompts`), the server info and instructions;
//! * `notifications/initialized` — acknowledged by silence;
//! * `ping` — an empty result;
//! * `tools/list` — the tool definitions with their JSON Schema `inputSchema`,
//!   `outputSchema` and annotations (`title`, `readOnlyHint`,
//!   `destructiveHint`, `idempotentHint`, `openWorldHint`);
//! * `tools/call` — a tool call, its structured JSON result in
//!   `structuredContent` and the same JSON in a text content block (`isError`
//!   where the call itself failed);
//! * `resources/list`, `resources/templates/list` and `resources/read` — the
//!   specification index (`selagraph://docs/<id>`), the built-in models and
//!   type values (`selagraph://models`, `selagraph://types/<type>`) and the
//!   diagnostic catalogue (`selagraph://diagnostics`, `selagraph://diagnostics/<code>`);
//! * `prompts/list` and `prompts/get` — the `validate`, `fix`, `project`,
//!   `convert`, `protect` and `review` workflows;
//! * `shutdown` and `exit` — a clean shutdown.
//!
//! The tools expose every engine verb applicable to a tool call (Selagraph G5,
//! *The toolchain*): `selagraph_parse`, `selagraph_check`, `selagraph_fmt`,
//! `selagraph_diff`, `selagraph_merge`, `selagraph_review`,
//! `selagraph_evaluate`, `selagraph_materialize`, `selagraph_project`,
//! `selagraph_render`, `selagraph_convert`, `selagraph_matrix`,
//! `selagraph_round_trip`, `selagraph_lock`, `selagraph_registry`, `selagraph_test`,
//! `selagraph_protect`, `selagraph_verify_chain`, `selagraph_describe` and
//! `selagraph_types`.
//!
//! A document is given as `file` (a path) or `text` (the document text), with
//! an optional `base` directory for model imports. `selagraph mcp --root <dir>`
//! (repeatable) confines `file`, `base`, `dir`, and every declared model
//! import and include path (scanned recursively) to the named directories; a
//! path outside them is refused before the engine reads it. `selagraph mcp
//! --audit-log <file>` appends a JSON-lines audit record for every call and
//! path-policy decision (timestamp, server, event, tool, policy decision).
//! The server is stateless and never writes files except the audit log when
//! one is named.

#[path = "mcp/catalog.rs"]
mod catalog;

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use selagraph::confine::PathConfinement as Confinement;

use crate::confinement::AuditLog;

use serde_json::{json, Map, Value as Json};

use selagraph::change::{self, MergePolicy};
use selagraph::core::{Diagnostic, Document};
use selagraph::interop::Surface;
use selagraph::parser::ParseOptions;
use selagraph::projections::{HtmlOptions, ProjectOptions, Theme};

use crate::output::{diagnostic_json, span_json, value_json};

/// The JSON-RPC error code of a resource that does not exist.
const RESOURCE_NOT_FOUND: i64 = -32002;

/// Serve MCP over standard input and output until `exit` or end of input.
pub fn run(args: &[String]) -> ExitCode {
    let (confinement, audit) = match crate::confinement::parse_server_options(
        args,
        "selagraph mcp [--root <dir>]... [--audit-log <file>]",
    ) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("selagraph mcp: {message}");
            return ExitCode::from(2);
        }
    };
    let server = Server { confinement, audit };
    let stdin = std::io::stdin();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => return ExitCode::from(0),
            Ok(_) => {}
            Err(error) => {
                eprintln!("selagraph mcp: {error}");
                return ExitCode::from(1);
            }
        }
        if server.handle_line(&line, &mut writer) == Flow::Exit {
            return ExitCode::from(0);
        }
    }
}

// --- the JSON-RPC server ---------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Continue,
    Exit,
}

#[derive(Default)]
struct Server {
    confinement: Confinement,
    audit: AuditLog,
}

struct RpcFailure {
    code: i64,
    message: String,
}

impl RpcFailure {
    fn params(message: impl Into<String>) -> Self {
        RpcFailure {
            code: -32602,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        RpcFailure {
            code: RESOURCE_NOT_FOUND,
            message: message.into(),
        }
    }
}

impl Server {
    fn handle_line(&self, line: &str, writer: &mut impl Write) -> Flow {
        let text = line.trim();
        if text.is_empty() {
            return Flow::Continue;
        }
        let request: Json = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(error) => {
                write_json(
                    writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Json::Null,
                        "error": {"code": -32700, "message": format!("parse error: {error}")}
                    }),
                );
                return Flow::Continue;
            }
        };
        self.handle(&request, writer)
    }

    fn handle(&self, request: &Json, writer: &mut impl Write) -> Flow {
        let id = request.get("id").cloned();
        let Some(method) = request.get("method").and_then(Json::as_str) else {
            if let Some(id) = id {
                respond_error(writer, id, -32600, "invalid request: no method");
            }
            return Flow::Continue;
        };
        if request
            .get("jsonrpc")
            .and_then(Json::as_str)
            .is_some_and(|version| version != "2.0")
        {
            if let Some(id) = id {
                respond_error(
                    writer,
                    id,
                    -32600,
                    "invalid request: jsonrpc must be \"2.0\"",
                );
            }
            return Flow::Continue;
        }
        if method == "exit" {
            return Flow::Exit;
        }
        let Some(id) = id else {
            return Flow::Continue;
        };
        if method != "tools/call" {
            self.audit.request("mcp", method, None, "allowed");
        }
        match method {
            "initialize" => match initialize(request) {
                Ok(result) => respond(writer, id, result),
                Err(failure) => respond_error(writer, id, failure.code, &failure.message),
            },
            "ping" => respond(writer, id, json!({})),
            "tools/list" => respond(writer, id, json!({"tools": catalog::tool_definitions()})),
            "tools/call" => match self.tool_call(request) {
                Ok(result) => respond(writer, id, result),
                Err(failure) => respond_error(writer, id, failure.code, &failure.message),
            },
            "resources/list" => respond(
                writer,
                id,
                json!({"resources": catalog::resource_definitions()}),
            ),
            "resources/templates/list" => respond(
                writer,
                id,
                json!({"resourceTemplates": catalog::resource_templates()}),
            ),
            "resources/read" => match resource_read(request) {
                Ok(result) => respond(writer, id, result),
                Err(failure) => respond_error(writer, id, failure.code, &failure.message),
            },
            "prompts/list" => respond(
                writer,
                id,
                json!({"prompts": catalog::prompt_definitions()}),
            ),
            "prompts/get" => match prompt_get(request) {
                Ok(result) => respond(writer, id, result),
                Err(failure) => respond_error(writer, id, failure.code, &failure.message),
            },
            "shutdown" => respond(writer, id, Json::Null),
            other => respond_error(writer, id, -32601, &format!("method not found: {other}")),
        }
        Flow::Continue
    }

    fn tool_call(&self, request: &Json) -> Result<Json, RpcFailure> {
        let name = request
            .pointer("/params/name")
            .and_then(Json::as_str)
            .ok_or_else(|| RpcFailure::params("tools/call needs a tool name"))?;
        let empty = Map::new();
        let arguments = match request.pointer("/params/arguments") {
            None | Some(Json::Null) => &empty,
            Some(Json::Object(map)) => map,
            Some(_) => {
                return Err(RpcFailure::params("the tool `arguments` are a JSON object"));
            }
        };
        let mut policy_decision = "allowed";
        let mut policy_reason: Option<String> = None;
        let outcome = match self.dispatch(name, arguments) {
            Ok(outcome) => outcome,
            Err(ToolError::Params(message)) => return Err(RpcFailure::params(message)),
            Err(ToolError::Denied(message)) => {
                policy_decision = "denied";
                policy_reason = Some(message.clone());
                ToolOutcome {
                    result: json!({
                        "ok": false,
                        "error": message,
                        "diagnostics": []
                    }),
                    is_error: true,
                }
            }
            Err(ToolError::Io { file, diagnostic }) => ToolOutcome {
                result: json!({
                    "ok": false,
                    "diagnostics": [diagnostic_json(&file, &diagnostic)]
                }),
                is_error: true,
            },
        };
        self.audit.record(
            "mcp",
            "tool_call",
            json!({
                "tool": name,
                "ok": !outcome.is_error,
                "policy": {"decision": policy_decision, "reason": policy_reason},
            }),
        );
        let text = serde_json::to_string_pretty(&outcome.result)
            .unwrap_or_else(|_| outcome.result.to_string());
        let mut result = json!({
            "content": [{"type": "text", "text": text}],
            "structuredContent": outcome.result
        });
        if outcome.is_error {
            result["isError"] = json!(true);
        }
        Ok(result)
    }

    fn dispatch(
        &self,
        name: &str,
        arguments: &Map<String, Json>,
    ) -> Result<ToolOutcome, ToolError> {
        match name {
            "selagraph_parse" => self.tool_parse(arguments),
            "selagraph_check" => self.tool_check(arguments),
            "selagraph_fmt" => self.tool_fmt(arguments),
            "selagraph_diff" => self.tool_diff(arguments),
            "selagraph_merge" => self.tool_merge(arguments),
            "selagraph_review" => self.tool_review(arguments),
            "selagraph_evaluate" => self.tool_evaluate(arguments),
            "selagraph_materialize" => self.tool_materialize(arguments),
            "selagraph_project" => self.tool_project(arguments),
            "selagraph_render" => self.tool_render(arguments),
            "selagraph_convert" => self.tool_convert(arguments),
            "selagraph_matrix" => self.tool_matrix(arguments),
            "selagraph_round_trip" => self.tool_round_trip(arguments),
            "selagraph_lock" => self.tool_lock(arguments),
            "selagraph_registry" => self.tool_registry(arguments),
            "selagraph_test" => self.tool_test(arguments),
            "selagraph_protect" => self.tool_protect(arguments),
            "selagraph_verify_chain" => self.tool_verify_chain(arguments),
            "selagraph_describe" => self.tool_describe(arguments),
            "selagraph_types" => self.tool_types(arguments),
            "selagraph_import_lml" => self.tool_import_lml(arguments),
            "selagraph_export_lml" => self.tool_export_lml(arguments),
            "selagraph_profile_info" => self.tool_profile_info(arguments),
            "selagraph_profile_validate" => self.tool_profile_validate(arguments),
            "selagraph_evaluator_check" => self.tool_evaluator_check(arguments),
            other => Err(ToolError::Params(format!("unknown tool `{other}`"))),
        }
    }

    // --- tools ------------------------------------------------------------------

    fn tool_parse(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let options = options_for(&source);
        Ok(
            match selagraph::parser::parse_recovering(&source.text, &options) {
                Ok(output) => ToolOutcome {
                    result: json!({
                        "ok": output.diagnostics.is_empty(),
                        "graph": graph_json(&output.document),
                        "diagnostics": diagnostics_json(&source.file, &output.diagnostics)
                    }),
                    is_error: false,
                },
                Err(diagnostics) => failed(&source.file, &diagnostics, false),
            },
        )
    }

    fn tool_check(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let options = options_for(&source);
        let diagnostics = match selagraph::parser::parse_recovering(&source.text, &options) {
            Err(diagnostics) => diagnostics,
            Ok(output) => {
                let mut diagnostics = output.diagnostics;
                diagnostics.extend(selagraph::check::check(&output.document));
                if diagnostics.is_empty() {
                    if let Err(errors) = selagraph::eval::evaluate(&output.document) {
                        diagnostics.extend(errors);
                    }
                }
                diagnostics
            }
        };
        Ok(ToolOutcome {
            result: json!({
                "ok": diagnostics.is_empty(),
                "diagnostics": diagnostics_json(&source.file, &diagnostics)
            }),
            is_error: false,
        })
    }

    fn tool_fmt(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let check = bool_argument(arguments, "check")?.unwrap_or(false);
        let diff = bool_argument(arguments, "diff")?.unwrap_or(false);
        match selagraph::fmt::format_with_base(&source.text, source.base.as_deref()) {
            Err(diagnostics) => Ok(failed(&source.file, &diagnostics, false)),
            Ok(formatted) => {
                let changed = formatted != source.text;
                let diff_text = if diff {
                    Some(crate::diff::unified_diff(
                        &source.text,
                        &formatted,
                        &source.file,
                        &format!("{} (canonical)", source.file),
                        crate::diff::CONTEXT,
                    ))
                } else {
                    None
                };
                let ok = if check { !changed } else { true };
                Ok(ToolOutcome {
                    result: json!({
                        "ok": ok,
                        "changed": changed,
                        "formatted": formatted,
                        "diff": diff_text,
                        "diagnostics": []
                    }),
                    is_error: false,
                })
            }
        }
    }

    fn tool_diff(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let left = self.nested_source(arguments, "left")?;
        let right = self.nested_source(arguments, "right")?;
        let left_document =
            match selagraph::parser::parse_with_base(&left.text, left.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&left.file, &diagnostics, false)),
            };
        let right_document =
            match selagraph::parser::parse_with_base(&right.text, right.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&right.file, &diagnostics, false)),
            };
        match change::diff(&left_document, &right_document) {
            Ok(changes) => Ok(ToolOutcome {
                result: json!({
                    "ok": true,
                    "equal": changes.is_empty(),
                    "diff": changes_json(&changes),
                    "diagnostics": []
                }),
                is_error: false,
            }),
            Err(diagnostics) => Ok(ToolOutcome {
                result: json!({
                    "ok": false,
                    "diagnostics": comparison_diagnostics(
                        &left,
                        &left_document,
                        &right,
                        &right_document,
                        &diagnostics
                    )
                }),
                is_error: false,
            }),
        }
    }

    fn tool_merge(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let base = self.nested_source(arguments, "base")?;
        let ours = self.nested_source(arguments, "ours")?;
        let theirs = self.nested_source(arguments, "theirs")?;
        let policy = match string_argument(arguments, "policy")? {
            None => None,
            Some(name) => match name.trim() {
                "ours" => Some(MergePolicy::Ours),
                "theirs" => Some(MergePolicy::Theirs),
                "both" => Some(MergePolicy::Both),
                other => {
                    return Err(ToolError::Params(format!(
                        "unknown merge policy `{other}` (expected ours, theirs or both)"
                    )));
                }
            },
        };
        let base_document =
            match selagraph::parser::parse_with_base(&base.text, base.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&base.file, &diagnostics, false)),
            };
        let ours_document =
            match selagraph::parser::parse_with_base(&ours.text, ours.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&ours.file, &diagnostics, false)),
            };
        let theirs_document =
            match selagraph::parser::parse_with_base(&theirs.text, theirs.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&theirs.file, &diagnostics, false)),
            };
        for (side, side_document) in [(&ours, &ours_document), (&theirs, &theirs_document)] {
            if let Err(diagnostics) = change::diff(&base_document, side_document) {
                return Ok(ToolOutcome {
                    result: json!({
                        "ok": false,
                        "diagnostics": comparison_diagnostics(
                            &base,
                            &base_document,
                            side,
                            side_document,
                            &diagnostics
                        )
                    }),
                    is_error: false,
                });
            }
        }
        let result = change::merge(&base_document, &ours_document, &theirs_document, policy);
        let conflicts: Vec<Json> = result.conflicts.iter().map(conflict_json).collect();
        let unresolved: Vec<&change::Conflict> = result
            .conflicts
            .iter()
            .filter(|conflict| conflict.resolution.is_none())
            .collect();
        if !unresolved.is_empty() {
            let diagnostics: Vec<Diagnostic> = unresolved
                .iter()
                .map(|conflict| Diagnostic {
                    constraint: None,
                    suggestion: None,
                    code: "SG-Diff-002".to_string(),
                    path: conflict.target.clone(),
                    slot: conflict.slot.clone(),
                    value: Some(conflict.id.clone()),
                    message: format!(
                        "the merge conflict `{}` at `{}` is unresolved: ours {}, theirs {}",
                        conflict.id,
                        conflict.target,
                        change::value_json(&conflict.ours),
                        change::value_json(&conflict.theirs)
                    ),
                    span: None,
                })
                .collect();
            let unresolved_json: Vec<Json> = unresolved
                .iter()
                .map(|conflict| conflict_json(conflict))
                .collect();
            return Ok(ToolOutcome {
                result: json!({
                    "ok": false,
                    "conflicts": unresolved_json,
                    "diagnostics": diagnostics_json(&base.file, &diagnostics)
                }),
                is_error: false,
            });
        }
        let canonical = selagraph::canonical::canonical(&result.document);
        let document: Json = serde_json::from_str(&canonical).unwrap_or(Json::Null);
        Ok(ToolOutcome {
            result: json!({
                "ok": true,
                "conflicts": conflicts,
                "text": selagraph::projections::to_text(&result.document),
                "document": document,
                "diagnostics": []
            }),
            is_error: false,
        })
    }

    fn tool_review(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        let annotations = change::review_annotations(&document);
        let mut result = Map::new();
        result.insert("reviews".to_string(), reviews_json(&annotations));
        if let Some(baseline) = arguments.get("baseline").filter(|value| !value.is_null()) {
            let Json::Object(baseline_arguments) = baseline else {
                return Err(ToolError::Params(
                    "`baseline` is an object with `file` or `text`".to_string(),
                ));
            };
            let baseline_source = self.load_source(baseline_arguments)?;
            let baseline_document = match selagraph::parser::parse_with_base(
                &baseline_source.text,
                baseline_source.base.as_deref(),
            ) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&baseline_source.file, &diagnostics, false)),
            };
            match change::diff(&baseline_document, &document) {
                Ok(changes) => {
                    result.insert("equal".to_string(), json!(changes.is_empty()));
                    result.insert("diff".to_string(), changes_json(&changes));
                }
                Err(diagnostics) => {
                    return Ok(ToolOutcome {
                        result: json!({
                            "ok": false,
                            "diagnostics": comparison_diagnostics(
                                &baseline_source,
                                &baseline_document,
                                &source,
                                &document,
                                &diagnostics
                            )
                        }),
                        is_error: false,
                    });
                }
            }
        }
        let diagnostics = change::validate_review_annotations(&document);
        result.insert("ok".to_string(), json!(diagnostics.is_empty()));
        result.insert(
            "diagnostics".to_string(),
            Json::Array(diagnostics_json(&source.file, &diagnostics)),
        );
        Ok(ToolOutcome {
            result: Json::Object(result),
            is_error: false,
        })
    }

    fn tool_evaluate(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        Ok(match selagraph::eval::evaluate(&document) {
            Ok(evaluated) => ToolOutcome {
                result: json!({
                    "ok": true,
                    "graph": graph_json(&evaluated),
                    "diagnostics": []
                }),
                is_error: false,
            },
            Err(diagnostics) => failed(&source.file, &diagnostics, false),
        })
    }

    fn tool_materialize(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let format = string_argument(arguments, "format")?.unwrap_or_else(|| "json".to_string());
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        let evaluated = match selagraph::eval::evaluate(&document) {
            Ok(evaluated) => evaluated,
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        Ok(
            match selagraph::materialize::materialize(&evaluated, &format) {
                Ok(instances) => ToolOutcome {
                    result: json!({
                        "ok": true,
                        "format": format,
                        "instances": instances
                            .iter()
                            .map(|instance| json!({
                                "path": instance.path,
                                "type": instance.type_value,
                                "text": instance.text
                            }))
                            .collect::<Vec<Json>>(),
                        "diagnostics": []
                    }),
                    is_error: false,
                },
                Err(diagnostics) => failed(&source.file, &diagnostics, false),
            },
        )
    }

    fn tool_project(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let target = string_argument(arguments, "target")?.unwrap_or_else(|| "json".to_string());
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        let evaluated = match selagraph::eval::evaluate(&document) {
            Ok(evaluated) => evaluated,
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        Ok(match selagraph::projections::project(&evaluated, &target) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(output) => ToolOutcome {
                    result: json!({
                        "ok": true,
                        "target": target,
                        "encoding": "utf-8",
                        "output": output,
                        "diagnostics": []
                    }),
                    is_error: false,
                },
                Err(error) => {
                    let bytes = error.into_bytes();
                    ToolOutcome {
                        result: json!({
                            "ok": true,
                            "target": target,
                            "encoding": "hex",
                            "output": hex_encode(&bytes),
                            "bytes": bytes.len(),
                            "diagnostics": []
                        }),
                        is_error: false,
                    }
                }
            },
            Err(diagnostics) => failed(&source.file, &diagnostics, false),
        })
    }

    fn tool_render(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let target = string_argument(arguments, "target")?.unwrap_or_else(|| "json".to_string());
        let theme = match string_argument(arguments, "theme")? {
            Some(name) => Theme::from_name(&name).ok_or_else(|| {
                ToolError::Params(format!(
                    "unknown theme `{name}` (expected default, light, dark or print)"
                ))
            })?,
            None => Theme::Default,
        };
        let highlight = bool_argument(arguments, "highlight")?.unwrap_or(false);
        let source_map = bool_argument(arguments, "source_map")?.unwrap_or(false);
        let stream = bool_argument(arguments, "stream")?.unwrap_or(false);
        let locale = string_argument(arguments, "locale")?;
        let security = parse_security_arguments(arguments, true)?;
        if stream && source_map {
            return Err(ToolError::Params(
                "`stream` cannot be combined with `source_map`".to_string(),
            ));
        }
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => {
                    return Ok(failed_localized(
                        &source.file,
                        &diagnostics,
                        locale.as_deref(),
                    ))
                }
            };
        let evaluated = match selagraph::eval::evaluate(&document) {
            Ok(evaluated) => evaluated,
            Err(diagnostics) => {
                return Ok(failed_localized(
                    &source.file,
                    &diagnostics,
                    locale.as_deref(),
                ))
            }
        };
        let viewed = if security.explicit {
            let view = security
                .view
                .unwrap_or(selagraph::security::View::Protected);
            match selagraph::security::materialize_view(&evaluated, view, &security.options) {
                Ok(viewed) => viewed,
                Err(diagnostics) => {
                    return Ok(failed_localized(
                        &source.file,
                        &diagnostics,
                        locale.as_deref(),
                    ))
                }
            }
        } else {
            evaluated
        };
        let losses = match selagraph::projections::loss_report(&viewed, &target) {
            Ok(losses) => losses,
            Err(diagnostics) => {
                return Ok(failed_localized(
                    &source.file,
                    &diagnostics,
                    locale.as_deref(),
                ))
            }
        };
        let options = ProjectOptions {
            html: HtmlOptions { theme, highlight },
        };
        let mut result = Map::new();
        result.insert("ok".to_string(), json!(true));
        result.insert("target".to_string(), json!(target));
        result.insert("losses".to_string(), losses_json(&losses));
        if stream {
            let events = match selagraph::projections::project_stream_with_options(
                &viewed, &target, &options,
            ) {
                Ok(events) => events,
                Err(diagnostics) => {
                    return Ok(failed_localized(
                        &source.file,
                        &diagnostics,
                        locale.as_deref(),
                    ))
                }
            };
            let mut output = String::new();
            let mut chunks = Vec::new();
            for event in events {
                let (kind, span) = match &event {
                    selagraph::projections::StreamEvent::Start(_) => ("start", None),
                    selagraph::projections::StreamEvent::Node(chunk) => {
                        ("node", chunk.span.as_ref())
                    }
                    selagraph::projections::StreamEvent::End(_) => ("end", None),
                };
                output.push_str(event.chunk());
                chunks.push(json!({
                    "event": kind,
                    "path": event.path(),
                    "span": span.map(span_json),
                    "chunk": event.chunk()
                }));
            }
            insert_output(&mut result, output.as_bytes());
            result.insert("chunks".to_string(), Json::Array(chunks));
        } else if source_map {
            let (bytes, map) = match selagraph::projections::project_with_options_and_map(
                &viewed, &target, &options,
            ) {
                Ok(projected) => projected,
                Err(diagnostics) => {
                    return Ok(failed_localized(
                        &source.file,
                        &diagnostics,
                        locale.as_deref(),
                    ))
                }
            };
            let map_value: Json = serde_json::from_str(&map.to_json()).unwrap_or(Json::Null);
            insert_output(&mut result, &bytes);
            result.insert("source_map".to_string(), map_value);
        } else {
            let bytes =
                match selagraph::projections::project_with_options(&viewed, &target, &options) {
                    Ok(bytes) => bytes,
                    Err(diagnostics) => {
                        return Ok(failed_localized(
                            &source.file,
                            &diagnostics,
                            locale.as_deref(),
                        ))
                    }
                };
            insert_output(&mut result, &bytes);
        }
        result.insert("diagnostics".to_string(), json!([]));
        Ok(ToolOutcome {
            result: Json::Object(result),
            is_error: false,
        })
    }

    fn tool_convert(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let from = match string_argument(arguments, "from")? {
            Some(name) => Surface::parse_name(&name).ok_or_else(|| {
                ToolError::Params(format!(
                    "unknown surface `{name}` (expected {})",
                    Surface::names()
                ))
            })?,
            None => Surface::detect(Path::new(&source.file), &source.text).ok_or_else(|| {
                ToolError::Params(format!(
                    "the surface of `{}` is not named by its extension; pass `from`",
                    source.file
                ))
            })?,
        };
        let to = match string_argument(arguments, "to")? {
            Some(name) if !name.trim().is_empty() => {
                Surface::parse_name(&name).ok_or_else(|| {
                    ToolError::Params(format!(
                        "unknown surface `{name}` (expected {})",
                        Surface::names()
                    ))
                })?
            }
            _ => Surface::Sel,
        };
        let round_trip = bool_argument(arguments, "round_trip")?.unwrap_or(false);
        if round_trip {
            if from != Surface::Sel || !to.has_projection() {
                return Err(ToolError::Params(
                    "`round_trip` needs `from: sel` and an export target surface".to_string(),
                ));
            }
            let (document, diagnostics) =
                match selagraph::interop::read_sel(&source.text, source.base.as_deref()) {
                    Ok(read) => read,
                    Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
                };
            return Ok(match selagraph::interop::round_trip(&document, to) {
                Ok(report) => ToolOutcome {
                    result: json!({
                        "ok": true,
                        "text": report.text,
                        "surface": report.surface.name(),
                        "class": report.class.name(),
                        "differences": report.differences,
                        "losses": losses_json(&report.losses),
                        "diagnostics": diagnostics_json(&source.file, &diagnostics)
                    }),
                    is_error: false,
                },
                Err(diagnostics) => failed(&source.file, &diagnostics, false),
            });
        }
        Ok(
            match selagraph::interop::convert_with_base(
                &source.text,
                from,
                to,
                source.base.as_deref(),
            ) {
                Ok(output) => ToolOutcome {
                    result: json!({
                        "ok": true,
                        "text": output.text,
                        "losses": losses_json(&output.losses),
                        "diagnostics": diagnostics_json(&source.file, &output.diagnostics)
                    }),
                    is_error: false,
                },
                Err(diagnostics) => failed(&source.file, &diagnostics, false),
            },
        )
    }

    fn tool_matrix(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let options = options_for(&source);
        let document = match selagraph::parser::parse_recovering(&source.text, &options) {
            Ok(output) if output.diagnostics.is_empty() => output.document,
            Ok(output) => return Ok(failed(&source.file, &output.diagnostics, false)),
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        let rows: Vec<Json> = selagraph::projections::matrix(&document)
            .into_iter()
            .map(|row| {
                let mut entry = json!({
                    "type": row.type_value,
                    "model": row.model,
                    "projection": row.projection,
                    "target": row.target
                });
                if let Some(description) = row.description {
                    entry["description"] = Json::String(description);
                }
                entry
            })
            .collect();
        Ok(ToolOutcome {
            result: json!({"ok": true, "matrix": rows, "diagnostics": []}),
            is_error: false,
        })
    }

    fn tool_round_trip(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        Ok(
            match selagraph::fmt::round_trip(&source.text, source.base.as_deref()) {
                Ok(differences) => ToolOutcome {
                    result: json!({
                        "ok": differences.is_empty(),
                        "lossless": differences.is_empty(),
                        "differences": differences,
                        "diagnostics": []
                    }),
                    is_error: false,
                },
                Err(diagnostics) => failed(&source.file, &diagnostics, false),
            },
        )
    }

    fn registry_config(
        &self,
        arguments: &Map<String, Json>,
    ) -> Result<selagraph::registry::RegistryConfig, ToolError> {
        let local = string_argument(arguments, "registry")?
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let url = string_argument(arguments, "registry_url")?.filter(|value| !value.is_empty());
        let cache_dir = string_argument(arguments, "cache_dir")?
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        let offline = bool_argument(arguments, "offline")?;
        if let Some(path) = &local {
            self.confinement
                .check_path(path, "registry")
                .map_err(ToolError::Denied)?;
        }
        if let Some(path) = &cache_dir {
            self.confinement
                .check_path(path, "registry cache")
                .map_err(ToolError::Denied)?;
        }
        Ok(selagraph::registry::effective_config().with_overrides(local, url, cache_dir, offline))
    }

    fn tool_lock(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let config = self.registry_config(arguments)?;
        selagraph::registry::with_config(config, || self.tool_lock_run(arguments))
    }

    fn tool_lock_run(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        let base = source
            .base
            .clone()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from("."));
        self.confinement
            .check_path(&base, "base")
            .map_err(ToolError::Denied)?;
        let mut diagnostics = Vec::new();
        let existing = selagraph::registry::read_lockfile_for(Some(&base), &mut diagnostics);
        if !diagnostics.is_empty() {
            return Ok(failed(&source.file, &diagnostics, false));
        }
        let entries =
            match selagraph::registry::resolve_lock_entries(Some(&base), &document, &existing) {
                Ok(entries) => entries,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        let lock_path = selagraph::registry::lockfile_path(&base);
        let lock = match selagraph::registry::lockfile_text(&lock_path, &entries) {
            Ok(text) => text,
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        let entry_json: Map<String, Json> = entries
            .iter()
            .map(|(module, entry)| {
                (
                    module.clone(),
                    json!({
                        "version": entry.version,
                        "location": entry.location,
                        "checksum": entry.checksum
                    }),
                )
            })
            .collect();
        Ok(ToolOutcome {
            result: json!({
                "ok": true,
                "lock": lock,
                "lockfile": lock_path.display().to_string(),
                "entries": Json::Object(entry_json),
                "diagnostics": []
            }),
            is_error: false,
        })
    }

    fn tool_registry(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let action = string_argument(arguments, "action")?
            .ok_or_else(|| ToolError::Params("`action` is required".to_string()))?;
        let config = self.registry_config(arguments)?;
        let base_argument = string_argument(arguments, "base")?.filter(|value| !value.is_empty());
        let base = match base_argument {
            Some(base) => {
                let path = PathBuf::from(base);
                self.confinement
                    .check_path(&path, "base")
                    .map_err(ToolError::Denied)?;
                Some(path)
            }
            None => Some(PathBuf::from(".")),
        };
        match action.as_str() {
            "resolve" => {
                let module = string_argument(arguments, "module")?.ok_or_else(|| {
                    ToolError::Params("`module` is required for `resolve`".to_string())
                })?;
                let constraint = string_argument(arguments, "constraint")?;
                let mut diagnostics = Vec::new();
                let lock =
                    selagraph::registry::read_lockfile_for(base.as_deref(), &mut diagnostics);
                if !diagnostics.is_empty() {
                    return Ok(failed(&module, &diagnostics, false));
                }
                match selagraph::registry::resolve_module_with_config(
                    &module,
                    constraint.as_deref(),
                    base.as_deref(),
                    &lock,
                    &config,
                ) {
                    Ok(resolution) => {
                        let mut result = selagraph::registry::resolution_json(&resolution);
                        if let Some(object) = result.as_object_mut() {
                            object.insert("ok".to_string(), json!(true));
                            object.insert("diagnostics".to_string(), json!([]));
                        }
                        Ok(ToolOutcome {
                            result,
                            is_error: false,
                        })
                    }
                    Err(diagnostic) => Ok(failed(&module, &[diagnostic], false)),
                }
            }
            "verify" => {
                let module = string_argument(arguments, "module")?;
                let constraint = string_argument(arguments, "constraint")?;
                let file = module.clone().unwrap_or_else(|| "registry".to_string());
                match selagraph::registry::verify_registry(
                    module.as_deref(),
                    constraint.as_deref(),
                    base.as_deref(),
                    &config,
                ) {
                    Ok(report) => Ok(ToolOutcome {
                        result: json!({
                            "ok": true,
                            "verification": selagraph::registry::verification_json(&report),
                            "diagnostics": []
                        }),
                        is_error: false,
                    }),
                    Err(diagnostic) => Ok(failed(&file, &[diagnostic], false)),
                }
            }
            "cache" => {
                let report = selagraph::registry::cache_report(&config);
                let ok = report.corrupt.is_empty();
                Ok(ToolOutcome {
                    result: json!({
                        "ok": ok,
                        "cache": selagraph::registry::cache_report_json(&report),
                        "diagnostics": []
                    }),
                    is_error: !ok,
                })
            }
            "info" => Ok(ToolOutcome {
                result: json!({
                    "ok": true,
                    "config": config.to_json(),
                    "diagnostics": []
                }),
                is_error: false,
            }),
            other => Err(ToolError::Params(format!(
                "unknown registry action `{other}` (expected resolve, verify, cache or info)"
            ))),
        }
    }

    fn tool_test(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let class = match string_argument(arguments, "class")? {
            Some(name) => selagraph::conformance::ConformanceClass::parse(&name).ok_or_else(
                || {
                    ToolError::Params(format!(
                        "unknown conformance class `{name}` (expected reader, evaluator, validator, projector or engine)"
                    ))
                },
            )?,
            None => selagraph::conformance::ConformanceClass::Engine,
        };
        let report = if let Some(files) = arguments.get("files").filter(|value| !value.is_null()) {
            let Json::Object(map) = files else {
                return Err(ToolError::Params(
                    "`files` is an object of path to text".to_string(),
                ));
            };
            let mut entries = BTreeMap::new();
            for (path, text) in map {
                let Json::String(text) = text else {
                    return Err(ToolError::Params(format!(
                        "the suite file `{path}` is a string"
                    )));
                };
                entries.insert(path.clone(), text.clone());
            }
            selagraph::conformance::run_suite_from_files_for_class(&entries, class)
        } else if let Some(directory) = string_argument(arguments, "dir")? {
            self.confinement
                .check_path(Path::new(&directory), "suite directory")
                .map_err(ToolError::Denied)?;
            selagraph::conformance::run_suite_for_class(Path::new(&directory), class)
        } else {
            return Err(ToolError::Params(
                "selagraph_test takes a `dir` or a `files` argument".to_string(),
            ));
        };
        Ok(match report {
            Ok(report) => ToolOutcome {
                result: json!({
                    "ok": report.failed == 0,
                    "passed": report.passed,
                    "failed": report.failed,
                    "failures": report.failures.iter().map(|failure| json!({
                        "id": failure.id,
                        "clause": failure.clause,
                        "message": failure.message
                    })).collect::<Vec<Json>>(),
                    "diagnostics": []
                }),
                is_error: false,
            },
            Err(message) => ToolOutcome {
                result: json!({"ok": false, "error": message, "diagnostics": []}),
                is_error: true,
            },
        })
    }

    fn tool_protect(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let target = string_argument(arguments, "target")?.unwrap_or_else(|| "json".to_string());
        let security = parse_security_arguments(arguments, true)?;
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        let evaluated = match selagraph::eval::evaluate(&document) {
            Ok(evaluated) => evaluated,
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        let protected = match selagraph::security::protect(&evaluated, &security.options) {
            Ok(protected) => protected,
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        let bytes = match selagraph::projections::project(&protected.document, &target) {
            Ok(bytes) => bytes,
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        let classifications: Map<String, Json> = protected
            .classifications
            .iter()
            .map(|(path, level)| (path.clone(), json!(level.as_str())))
            .collect();
        let anchors: Vec<Json> = protected
            .anchors
            .iter()
            .map(|anchor| {
                json!({
                    "id": anchor.id,
                    "path": anchor.path,
                    "ok": anchor.ok,
                    "reason": anchor.reason
                })
            })
            .collect();
        let muted: Map<String, Json> = protected
            .muted
            .iter()
            .map(|(path, address)| (path.clone(), json!(address)))
            .collect();
        let mut result = Map::new();
        result.insert("ok".to_string(), json!(true));
        result.insert("target".to_string(), json!(target));
        insert_output(&mut result, &bytes);
        result.insert("classifications".to_string(), Json::Object(classifications));
        result.insert("anchors".to_string(), Json::Array(anchors));
        result.insert("muted".to_string(), Json::Object(muted));
        result.insert(
            "protected".to_string(),
            Json::Array(
                protected
                    .protected
                    .iter()
                    .cloned()
                    .map(Json::String)
                    .collect(),
            ),
        );
        result.insert("diagnostics".to_string(), json!([]));
        Ok(ToolOutcome {
            result: Json::Object(result),
            is_error: false,
        })
    }

    fn tool_verify_chain(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let security = parse_security_arguments(arguments, false)?;
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        let evaluated = match selagraph::eval::evaluate(&document) {
            Ok(evaluated) => evaluated,
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        Ok(
            match selagraph::security::verify_chain(&evaluated, &security.options) {
                Ok(statuses) => {
                    let verified = statuses.iter().all(|status| status.ok);
                    let anchors: Vec<Json> = statuses
                        .iter()
                        .map(|status| {
                            json!({
                                "id": status.id,
                                "path": status.path,
                                "ok": status.ok,
                                "reason": status.reason
                            })
                        })
                        .collect();
                    ToolOutcome {
                        result: json!({
                            "ok": true,
                            "verified": verified,
                            "anchors": anchors,
                            "diagnostics": []
                        }),
                        is_error: false,
                    }
                }
                Err(diagnostics) => failed(&source.file, &diagnostics, false),
            },
        )
    }

    fn tool_describe(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let Some(type_value) = string_argument(arguments, "type")? else {
            return Err(ToolError::Params(
                "selagraph_describe needs a `type` argument".to_string(),
            ));
        };
        let has_source = arguments
            .get("file")
            .or_else(|| arguments.get("text"))
            .is_some_and(|value| !value.is_null());
        let (describe, schema) = if has_source {
            let source = self.load_source(arguments)?;
            let document =
                match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                    Ok(document) => document,
                    Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
                };
            let expression = format!("model.describe(\"{}\")", escape_text(&type_value));
            let describe = match selagraph::eval::evaluate_expression(&document, &expression) {
                Ok(value) => value_json(&value),
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
            let schema = selagraph::schema::json_schema(&document.vocabulary, &type_value)
                .unwrap_or(Json::Null);
            (describe, schema)
        } else {
            let vocabulary = selagraph::lml::Vocabulary::builtin();
            let describe = selagraph::schema::describe(&vocabulary, &type_value);
            let schema =
                selagraph::schema::json_schema(&vocabulary, &type_value).unwrap_or(Json::Null);
            (describe, schema)
        };
        Ok(ToolOutcome {
            result: json!({
                "ok": true,
                "type": type_value,
                "describe": describe,
                "schema": schema,
                "diagnostics": []
            }),
            is_error: false,
        })
    }

    fn tool_types(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let has_source = arguments
            .get("file")
            .or_else(|| arguments.get("text"))
            .is_some_and(|value| !value.is_null());
        let (types, modules) = if has_source {
            let source = self.load_source(arguments)?;
            let options = options_for(&source);
            let output = match selagraph::parser::parse_recovering(&source.text, &options) {
                Ok(output) => output,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
            if !output.diagnostics.is_empty() {
                return Ok(failed(&source.file, &output.diagnostics, false));
            }
            let types = selagraph::eval::available_types(&output.document);
            let modules: Vec<String> = output.document.vocabulary.modules.keys().cloned().collect();
            (types, modules)
        } else {
            let vocabulary = selagraph::lml::Vocabulary::builtin();
            let types = vocabulary.type_values();
            let modules: Vec<String> = vocabulary.modules.keys().cloned().collect();
            (types, modules)
        };
        Ok(ToolOutcome {
            result: json!({
                "ok": true,
                "types": types,
                "modules": modules,
                "diagnostics": []
            }),
            is_error: false,
        })
    }

    fn tool_import_lml(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        Ok(
            match selagraph::canonical_lml::CanonicalLml::parse(&source.text) {
                Ok(parsed) => ToolOutcome {
                    result: parsed.report(),
                    is_error: false,
                },
                Err(diagnostics) => failed(&source.file, &diagnostics, false),
            },
        )
    }

    fn tool_export_lml(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let document =
            match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
                Ok(document) => document,
                Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
            };
        let evaluated = match selagraph::eval::evaluate(&document) {
            Ok(evaluated) => evaluated,
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        };
        let output = selagraph::canonical_lml::to_canonical_lml(&evaluated);
        let fixed_point = selagraph::canonical_lml::fixed_point_of(&output);
        Ok(ToolOutcome {
            result: json!({
                "ok": true,
                "output": output,
                "fixed_point": fixed_point,
                "diagnostics": []
            }),
            is_error: false,
        })
    }

    fn tool_profile_info(&self, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
        let Some(name) = string_argument(arguments, "name")? else {
            return Err(ToolError::Params(
                "selagraph_profile_info needs a `name` argument".to_string(),
            ));
        };
        match selagraph::profile::profile_info(&name) {
            Some(info) => {
                let mut object = match info {
                    Json::Object(object) => object,
                    _ => Map::new(),
                };
                object.insert("ok".to_string(), json!(true));
                object.insert("diagnostics".to_string(), json!([]));
                Ok(ToolOutcome {
                    result: Json::Object(object),
                    is_error: false,
                })
            }
            None => Ok(failed(
                "<profile>",
                &[Diagnostic {
                    constraint: Some("canonical LML profile contract".to_string()),
                    suggestion: None,
                    code: "SG-Profile-003".to_string(),
                    path: "profile".to_string(),
                    slot: Some("name".to_string()),
                    value: Some(name.clone()),
                    message: format!("unknown profile `{name}` (expected selm or primmel)"),
                    span: None,
                }],
                false,
            )),
        }
    }

    fn tool_profile_validate(
        &self,
        arguments: &Map<String, Json>,
    ) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        Ok(match selagraph::profile::validate_text(&source.text) {
            Ok(report) => ToolOutcome {
                result: report,
                is_error: false,
            },
            Err(diagnostics) => failed(&source.file, &diagnostics, false),
        })
    }

    fn tool_evaluator_check(
        &self,
        arguments: &Map<String, Json>,
    ) -> Result<ToolOutcome, ToolError> {
        let source = self.load_source(arguments)?;
        let query = string_argument(arguments, "query")?.unwrap_or_else(|| "check".to_string());
        let Some(query) = selagraph::evaluator::EvaluatorQuery::parse(&query) else {
            return Err(ToolError::Params(format!(
                "unknown evaluator query `{query}` (expected check, coverage, verdict or evaluate)"
            )));
        };
        let provider = string_argument(arguments, "provider")?
            .unwrap_or_else(|| selagraph::profile::PRIMMEL_EVALUATOR.to_string());
        let subject = string_argument(arguments, "subject")?;
        let roots: Vec<PathBuf> = arguments
            .get("roots")
            .and_then(Json::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Json::as_str)
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        let canonical = match selagraph::canonical_lml::CanonicalLml::parse(&source.text) {
            Ok(parsed) => parsed.canonical,
            Err(_) => {
                let document = match selagraph::parser::parse_with_base(
                    &source.text,
                    source.base.as_deref(),
                ) {
                    Ok(document) => document,
                    Err(diagnostics) => {
                        return Ok(failed(&source.file, &diagnostics, false));
                    }
                };
                let evaluated = match selagraph::eval::evaluate(&document) {
                    Ok(evaluated) => evaluated,
                    Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
                };
                selagraph::canonical_lml::to_canonical_lml(&evaluated)
            }
        };
        let adapter = selagraph::evaluator::EvaluatorAdapter {
            provider: provider.clone(),
            program: None,
            roots: roots.clone(),
            timeout: std::time::Duration::from_secs(selagraph::evaluator::EVALUATOR_TIMEOUT_SECS),
        };
        let outcome = adapter.invoke(&selagraph::evaluator::EvaluatorRequest {
            provider,
            query: query.as_str().to_string(),
            source: canonical,
            subject,
            path: None,
            roots,
        });
        Ok(ToolOutcome {
            result: outcome.to_json(),
            is_error: false,
        })
    }

    // --- sources ----------------------------------------------------------------

    fn load_source(&self, arguments: &Map<String, Json>) -> Result<Source, ToolError> {
        let file = string_argument(arguments, "file")?;
        let text = string_argument(arguments, "text")?;
        let base = string_argument(arguments, "base")?;
        match (file, text) {
            (Some(_), Some(_)) => Err(ToolError::Params(
                "give either `file` or `text`, not both".to_string(),
            )),
            (None, None) => Err(ToolError::Params(
                "the tool needs a `file` or `text` argument".to_string(),
            )),
            (Some(file), None) => {
                let path = PathBuf::from(&file);
                self.confinement
                    .check_path(&path, "file")
                    .map_err(ToolError::Denied)?;
                match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        let explicit_base = base
                            .map(PathBuf::from)
                            .filter(|path| !path.as_os_str().is_empty());
                        if let Some(base) = &explicit_base {
                            self.confinement
                                .check_path(base, "base")
                                .map_err(ToolError::Denied)?;
                        }
                        let base = explicit_base.or_else(|| {
                            path.parent()
                                .filter(|parent| !parent.as_os_str().is_empty())
                                .map(Path::to_path_buf)
                        });
                        if let Some(base) = &base {
                            self.confinement
                                .check_path(base, "base")
                                .map_err(ToolError::Denied)?;
                        }
                        self.confinement
                            .check_source_references(&text, base.as_deref())
                            .map_err(ToolError::Denied)?;
                        Ok(Source { text, base, file })
                    }
                    Err(error) => Err(ToolError::Io {
                        file: file.clone(),
                        diagnostic: Box::new(Diagnostic {
                            constraint: None,
                            suggestion: None,
                            code: "SG-IO-001".to_string(),
                            path: file,
                            slot: None,
                            value: None,
                            message: error.to_string(),
                            span: None,
                        }),
                    }),
                }
            }
            (None, Some(text)) => {
                let base = base
                    .map(PathBuf::from)
                    .filter(|path| !path.as_os_str().is_empty());
                if let Some(base) = &base {
                    self.confinement
                        .check_path(base, "base")
                        .map_err(ToolError::Denied)?;
                }
                self.confinement
                    .check_source_references(&text, base.as_deref())
                    .map_err(ToolError::Denied)?;
                Ok(Source {
                    text,
                    base,
                    file: "<text>".to_string(),
                })
            }
        }
    }

    fn nested_source(
        &self,
        arguments: &Map<String, Json>,
        name: &str,
    ) -> Result<Source, ToolError> {
        let Some(Json::Object(map)) = arguments.get(name) else {
            return Err(ToolError::Params(format!(
                "`{name}` is an object with `file` or `text`"
            )));
        };
        self.load_source(map)
    }
}

fn initialize(request: &Json) -> Result<Json, RpcFailure> {
    if let Some(params) = request.get("params") {
        if !params.is_object() && !params.is_null() {
            return Err(RpcFailure::params("initialize params are an object"));
        }
    }
    let requested = request
        .pointer("/params/protocolVersion")
        .and_then(Json::as_str);
    let negotiated = match requested {
        Some(version) if catalog::PROTOCOL_VERSIONS.contains(&version) => version,
        _ => catalog::LATEST_PROTOCOL_VERSION,
    };
    Ok(json!({
        "protocolVersion": negotiated,
        "capabilities": {
            "tools": {"listChanged": false},
            "resources": {"subscribe": false, "listChanged": false},
            "prompts": {"listChanged": false}
        },
        "serverInfo": {
            "name": "selagraph",
            "title": "Selagraph",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": catalog::INSTRUCTIONS
    }))
}

fn resource_read(request: &Json) -> Result<Json, RpcFailure> {
    let uri = request
        .pointer("/params/uri")
        .and_then(Json::as_str)
        .ok_or_else(|| RpcFailure::params("resources/read needs a `uri` argument"))?;
    catalog::read_resource(uri).map_err(RpcFailure::not_found)
}

fn prompt_get(request: &Json) -> Result<Json, RpcFailure> {
    let name = request
        .pointer("/params/name")
        .and_then(Json::as_str)
        .ok_or_else(|| RpcFailure::params("prompts/get needs a `name` argument"))?;
    let empty = Map::new();
    let arguments = match request.pointer("/params/arguments") {
        None | Some(Json::Null) => &empty,
        Some(Json::Object(map)) => map,
        Some(_) => {
            return Err(RpcFailure::params(
                "the prompt `arguments` are a JSON object",
            ));
        }
    };
    catalog::prompt_get(name, arguments).map_err(RpcFailure::params)
}

fn write_json(writer: &mut impl Write, value: &Json) {
    let _ = writeln!(writer, "{value}");
    let _ = writer.flush();
}

fn respond(writer: &mut impl Write, id: Json, result: Json) {
    write_json(
        writer,
        &json!({"jsonrpc": "2.0", "id": id, "result": result}),
    );
}

fn respond_error(writer: &mut impl Write, id: Json, code: i64, message: &str) {
    write_json(
        writer,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": code, "message": message}
        }),
    );
}

// --- tool helpers ----------------------------------------------------------------

/// A tool call outcome: the structured JSON result and whether the call
/// itself failed (as opposed to returning diagnostics).
struct ToolOutcome {
    result: Json,
    is_error: bool,
}

enum ToolError {
    Params(String),
    Denied(String),
    Io {
        file: String,
        diagnostic: Box<Diagnostic>,
    },
}

struct Source {
    text: String,
    base: Option<PathBuf>,
    file: String,
}

fn string_argument(arguments: &Map<String, Json>, name: &str) -> Result<Option<String>, ToolError> {
    match arguments.get(name) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(ToolError::Params(format!("`{name}` is a string"))),
    }
}

fn bool_argument(arguments: &Map<String, Json>, name: &str) -> Result<Option<bool>, ToolError> {
    match arguments.get(name) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(ToolError::Params(format!("`{name}` is a boolean"))),
    }
}

fn diagnostics_json(file: &str, diagnostics: &[Diagnostic]) -> Vec<Json> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic_json(file, diagnostic))
        .collect()
}

fn comparison_diagnostics(
    left: &Source,
    left_document: &Document,
    right: &Source,
    right_document: &Document,
    diagnostics: &[Diagnostic],
) -> Vec<Json> {
    let left_span = left_document.root.type_span_or_span();
    let right_span = right_document.root.type_span_or_span();
    diagnostics
        .iter()
        .map(|diagnostic| {
            let file = if left_span.is_some() && diagnostic.span == left_span {
                left.file.as_str()
            } else if right_span.is_some() && diagnostic.span == right_span {
                right.file.as_str()
            } else {
                left.file.as_str()
            };
            diagnostic_json(file, diagnostic)
        })
        .collect()
}

fn options_for(source: &Source) -> ParseOptions<'_> {
    ParseOptions {
        base: source.base.as_deref(),
        ..ParseOptions::default()
    }
}

fn graph_json(document: &Document) -> Json {
    serde_json::from_str(&selagraph::projections::to_json(document)).unwrap_or(Json::Null)
}

fn failed(file: &str, diagnostics: &[Diagnostic], is_error: bool) -> ToolOutcome {
    ToolOutcome {
        result: json!({
            "ok": false,
            "diagnostics": diagnostics_json(file, diagnostics)
        }),
        is_error,
    }
}

fn failed_localized(file: &str, diagnostics: &[Diagnostic], locale: Option<&str>) -> ToolOutcome {
    let localized = match locale {
        Some(locale) if !locale.trim().is_empty() => {
            selagraph::locales::localize_all(locale, diagnostics)
        }
        _ => diagnostics.to_vec(),
    };
    failed(file, &localized, false)
}

fn changes_json(changes: &[change::Change]) -> Json {
    let canonical: Json =
        serde_json::from_str(&change::canonical_diff(changes, None, None)).unwrap_or(Json::Null);
    canonical
        .get("diff")
        .cloned()
        .unwrap_or_else(|| Json::Array(Vec::new()))
}

fn conflict_json(conflict: &change::Conflict) -> Json {
    json!({
        "id": conflict.id,
        "target": conflict.target,
        "slot": conflict.slot,
        "ours": value_json(&conflict.ours),
        "theirs": value_json(&conflict.theirs),
        "resolution": conflict.resolution.map(MergePolicy::as_str)
    })
}

fn reviews_json(annotations: &[change::ReviewAnnotation]) -> Json {
    Json::Array(
        annotations
            .iter()
            .map(|annotation| {
                json!({
                    "path": annotation.path,
                    "reviewer": annotation.reviewer,
                    "date": annotation.date,
                    "target": annotation.target,
                    "state": annotation.state,
                    "text": annotation.text
                })
            })
            .collect(),
    )
}

fn losses_json(losses: &[selagraph::projections::Loss]) -> Json {
    Json::Array(
        losses
            .iter()
            .map(|loss| json!({"path": loss.path, "reason": loss.reason}))
            .collect(),
    )
}

fn insert_output(result: &mut Map<String, Json>, bytes: &[u8]) {
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            result.insert("encoding".to_string(), json!("utf-8"));
            result.insert("output".to_string(), json!(text));
        }
        Err(_) => {
            result.insert("encoding".to_string(), json!("hex"));
            result.insert("output_hex".to_string(), json!(hex_encode(bytes)));
        }
    }
    result.insert("bytes".to_string(), json!(bytes.len()));
}

#[derive(Default)]
struct SecurityArgs {
    options: selagraph::security::SecurityOptions,
    view: Option<selagraph::security::View>,
    explicit: bool,
}

fn parse_security_arguments(
    arguments: &Map<String, Json>,
    allow_view: bool,
) -> Result<SecurityArgs, ToolError> {
    let mut parsed = SecurityArgs::default();
    if let Some(value) = arguments.get("holder").filter(|value| !value.is_null()) {
        let Some(holder) = value.as_str() else {
            return Err(ToolError::Params("`holder` is a string".to_string()));
        };
        parsed.options.holder = Some(holder.to_string());
        parsed.explicit = true;
    }
    if let Some(value) = arguments
        .get("capabilities")
        .filter(|value| !value.is_null())
    {
        apply_capabilities(&mut parsed.options.capabilities, value)?;
        parsed.explicit = true;
    }
    if let Some(value) = arguments.get("keys").filter(|value| !value.is_null()) {
        apply_keys(&mut parsed.options.keys, value)?;
        parsed.explicit = true;
    }
    if let Some(value) = arguments.get("now").filter(|value| !value.is_null()) {
        let Some(now) = value.as_str() else {
            return Err(ToolError::Params("`now` is a string".to_string()));
        };
        parsed.options.now = Some(now.to_string());
        parsed.explicit = true;
    }
    if let Some(value) = arguments
        .get("view")
        .filter(|value| allow_view && !value.is_null())
    {
        let Some(name) = value.as_str() else {
            return Err(ToolError::Params("`view` is a string".to_string()));
        };
        let view = selagraph::security::View::parse(name).ok_or_else(|| {
            ToolError::Params(format!(
                "unknown view `{name}` (expected full, protected or sanitized)"
            ))
        })?;
        parsed.view = Some(view);
        parsed.explicit = true;
    }
    Ok(parsed)
}

fn apply_capabilities(
    capabilities: &mut BTreeMap<String, Vec<String>>,
    value: &Json,
) -> Result<(), ToolError> {
    match value {
        Json::Object(map) => {
            for (role, holders) in map {
                let entry = capabilities.entry(role.clone()).or_default();
                match holders {
                    Json::String(holder) => entry.push(holder.clone()),
                    Json::Array(items) => {
                        for item in items {
                            let Some(holder) = item.as_str() else {
                                return Err(ToolError::Params(format!(
                                    "`capabilities.{role}` is a string or an array of strings"
                                )));
                            };
                            entry.push(holder.to_string());
                        }
                    }
                    _ => {
                        return Err(ToolError::Params(format!(
                            "`capabilities.{role}` is a string or an array of strings"
                        )))
                    }
                }
            }
            Ok(())
        }
        Json::Array(items) => {
            for item in items {
                let Some(spec) = item.as_str() else {
                    return Err(ToolError::Params(
                        "`capabilities` is an object or an array of `role=holder` strings"
                            .to_string(),
                    ));
                };
                let Some((role, holder)) = spec.split_once('=') else {
                    return Err(ToolError::Params(format!(
                        "the capability `{spec}` needs <role>=<holder>"
                    )));
                };
                capabilities
                    .entry(role.to_string())
                    .or_default()
                    .push(holder.to_string());
            }
            Ok(())
        }
        _ => Err(ToolError::Params(
            "`capabilities` is an object of role to holder or holders, or an array of `role=holder` strings"
                .to_string(),
        )),
    }
}

fn apply_keys(keys: &mut BTreeMap<String, String>, value: &Json) -> Result<(), ToolError> {
    let Json::Object(map) = value else {
        return Err(ToolError::Params(
            "`keys` is an object of key name to key material".to_string(),
        ));
    };
    for (name, material) in map {
        let Some(material) = material.as_str() else {
            return Err(ToolError::Params(format!("`keys.{name}` is a string")));
        };
        keys.insert(name.clone(), material.to_string());
    }
    Ok(())
}

fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_requests(requests: &[Json]) -> Vec<Json> {
        let server = Server::default();
        let mut output = Vec::new();
        for request in requests {
            let _ = server.handle(request, &mut output);
        }
        String::from_utf8(output)
            .expect("the responses are UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("the response line is JSON"))
            .collect()
    }

    fn request(id: u64, method: &str, params: Json) -> Json {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        })
    }

    fn initialize_with(version: Option<&str>) -> Json {
        let params = match version {
            Some(version) => json!({"protocolVersion": version}),
            None => json!({}),
        };
        let responses = run_requests(&[request(1, "initialize", params)]);
        responses[0]["result"].clone()
    }

    fn call_tool(server: &Server, name: &str, arguments: Json) -> Json {
        let request = request(
            1,
            "tools/call",
            json!({"name": name, "arguments": arguments}),
        );
        let mut output = Vec::new();
        let _ = server.handle(&request, &mut output);
        let text = String::from_utf8(output).expect("UTF-8");
        let response: Json = serde_json::from_str(text.trim()).expect("JSON response");
        response
    }

    fn tool_structured(server: &Server, name: &str, arguments: Json) -> Json {
        let response = call_tool(server, name, arguments);
        let structured = response["result"]["structuredContent"].clone();
        let text = response["result"]["content"][0]["text"]
            .as_str()
            .expect("a text content block");
        let parsed: Json = serde_json::from_str(text).expect("the text block is JSON");
        assert_eq!(parsed, structured, "text and structuredContent agree");
        structured
    }

    fn server_with_root(root: &Path) -> Server {
        Server {
            confinement: Confinement::from_roots(&[root.to_path_buf()]).expect("the root resolves"),
            audit: AuditLog::default(),
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "selagraph-mcp-test-{}-{name}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("the temporary directory creates");
        path
    }

    #[test]
    fn initialize_negotiates_a_supported_version_and_never_echoes_an_arbitrary_one() {
        for version in catalog::PROTOCOL_VERSIONS {
            let result = initialize_with(Some(version));
            assert_eq!(result["protocolVersion"], *version);
        }
        let latest = initialize_with(Some("1999-01-01"));
        assert_eq!(latest["protocolVersion"], catalog::LATEST_PROTOCOL_VERSION);
        assert_ne!(latest["protocolVersion"], "1999-01-01");
        let defaulted = initialize_with(None);
        assert_eq!(
            defaulted["protocolVersion"],
            catalog::LATEST_PROTOCOL_VERSION
        );
        assert_eq!(latest["serverInfo"]["name"], "selagraph");
        assert_eq!(latest["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        assert!(latest["instructions"]
            .as_str()
            .is_some_and(|text| text.contains("selagraph_check")));
        assert!(latest["capabilities"]["tools"].is_object());
        assert!(latest["capabilities"]["resources"].is_object());
        assert!(latest["capabilities"]["prompts"].is_object());
        assert_eq!(latest["capabilities"]["resources"]["subscribe"], false);
        assert_eq!(latest["capabilities"]["tools"]["listChanged"], false);
    }

    #[test]
    fn json_rpc_errors_follow_the_protocol() {
        let server = Server::default();
        let mut output = Vec::new();
        let _ = server.handle_line("not json", &mut output);
        let parse_error: Json =
            serde_json::from_str(String::from_utf8(output).unwrap().trim()).unwrap();
        assert_eq!(parse_error["error"]["code"], -32700);
        assert!(parse_error["id"].is_null());

        let mut output = Vec::new();
        let _ = server.handle(&json!({"jsonrpc": "2.0", "id": 1}), &mut output);
        let invalid: Json =
            serde_json::from_str(String::from_utf8(output).unwrap().trim()).unwrap();
        assert_eq!(invalid["error"]["code"], -32600);

        let responses = run_requests(&[
            request(1, "nope", json!({})),
            request(2, "ping", json!({})),
            request(
                3,
                "tools/call",
                json!({"name": "selagraph_nope", "arguments": {}}),
            ),
            request(4, "resources/read", json!({"uri": "selagraph://nope"})),
            request(5, "prompts/get", json!({"name": "nope"})),
            request(
                6,
                "prompts/get",
                json!({"name": "validate", "arguments": {}}),
            ),
        ]);
        assert_eq!(responses[0]["error"]["code"], -32601);
        assert_eq!(responses[1]["result"], json!({}));
        assert_eq!(responses[2]["error"]["code"], -32602);
        assert_eq!(responses[3]["error"]["code"], -32002);
        assert_eq!(responses[4]["error"]["code"], -32602);
        assert_eq!(responses[5]["error"]["code"], -32602);

        let notification = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        let mut output = Vec::new();
        assert_eq!(server.handle(&notification, &mut output), Flow::Continue);
        assert!(output.is_empty(), "a notification gets no response");
    }

    #[test]
    fn tools_list_has_schemas_annotations_and_every_engine_verb() {
        let responses = run_requests(&[request(1, "tools/list", json!({}))]);
        let tools = responses[0]["result"]["tools"]
            .as_array()
            .expect("the tools are an array");
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        for name in [
            "selagraph_parse",
            "selagraph_check",
            "selagraph_fmt",
            "selagraph_diff",
            "selagraph_merge",
            "selagraph_review",
            "selagraph_evaluate",
            "selagraph_materialize",
            "selagraph_project",
            "selagraph_render",
            "selagraph_convert",
            "selagraph_matrix",
            "selagraph_round_trip",
            "selagraph_lock",
            "selagraph_registry",
            "selagraph_test",
            "selagraph_protect",
            "selagraph_verify_chain",
            "selagraph_describe",
            "selagraph_types",
        ] {
            assert!(names.contains(&name), "{name} missing from {names:?}");
        }
        assert_eq!(names.len(), catalog::TOOL_NAMES.len());
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            assert!(tool["inputSchema"]["type"] == "object", "{name}");
            assert!(tool["outputSchema"]["type"] == "object", "{name}");
            assert!(tool["title"].as_str().is_some(), "{name}");
            assert!(tool["description"].as_str().is_some(), "{name}");
            assert_eq!(tool["annotations"]["destructiveHint"], false, "{name}");
            assert_eq!(tool["annotations"]["readOnlyHint"], true, "{name}");
            assert!(tool["annotations"]["title"].as_str().is_some(), "{name}");
        }
    }

    #[test]
    fn tool_calls_return_structured_content_and_text_compatibility() {
        let server = Server::default();
        let simple = || json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n"});

        let parsed = tool_structured(&server, "selagraph_parse", simple());
        assert_eq!(parsed["ok"], true, "{parsed}");
        assert!(parsed["graph"].is_object(), "{parsed}");
        assert_eq!(parsed["diagnostics"], json!([]));

        let checked = tool_structured(
            &server,
            "selagraph_check",
            json!({"text": "{\ntype: note\n"}),
        );
        assert_eq!(checked["ok"], false, "{checked}");
        assert_eq!(checked["diagnostics"][0]["code"], "SG-Lex-002");

        let formatted = tool_structured(
            &server,
            "selagraph_fmt",
            json!({"text": "~~   Scope\ntype:iso-standard.section.scope\n", "check": false, "diff": true}),
        );
        assert_eq!(formatted["ok"], true, "{formatted}");
        assert_eq!(formatted["changed"], true, "{formatted}");
        assert!(formatted["formatted"]
            .as_str()
            .is_some_and(|text| text.contains("type: iso-standard.section.scope")));
        assert!(formatted["diff"]
            .as_str()
            .is_some_and(|text| text.contains("---")));

        let diff = tool_structured(
            &server,
            "selagraph_diff",
            json!({
                "left": {"text": "~~ Scope\ntype: iso-standard.section.scope\nid: a\n"},
                "right": {"text": "~~ Scope\ntype: iso-standard.section.scope\nid: b\n"}
            }),
        );
        assert_eq!(diff["equal"], false, "{diff}");
        assert!(diff["diff"]
            .as_array()
            .is_some_and(|changes| !changes.is_empty()));

        let merged = tool_structured(
            &server,
            "selagraph_merge",
            json!({
                "base": {"text": "~~ Scope\ntype: iso-standard.section.scope\n"},
                "ours": {"text": "~~ Scope\ntype: iso-standard.section.scope\n"},
                "theirs": {"text": "~~ Scope\ntype: iso-standard.section.scope\n"}
            }),
        );
        assert_eq!(merged["ok"], true, "{merged}");
        assert!(merged["conflicts"].as_array().is_some_and(Vec::is_empty));

        let reviewed = tool_structured(
            &server,
            "selagraph_review",
            json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n"}),
        );
        assert_eq!(reviewed["ok"], true, "{reviewed}");
        assert!(reviewed["reviews"].is_array());

        let evaluated = tool_structured(&server, "selagraph_evaluate", simple());
        assert_eq!(evaluated["ok"], true, "{evaluated}");
        assert_eq!(evaluated["graph"]["type"], "document");

        let materialized = tool_structured(&server, "selagraph_materialize", simple());
        assert_eq!(materialized["ok"], true, "{materialized}");
        assert_eq!(materialized["format"], "json");
        assert!(materialized["instances"].is_array());

        let projected = tool_structured(
            &server,
            "selagraph_project",
            json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n", "target": "json"}),
        );
        assert_eq!(projected["ok"], true, "{projected}");
        assert_eq!(projected["encoding"], "utf-8");
        assert!(projected["output"]
            .as_str()
            .is_some_and(|text| text.contains("iso-standard.section.scope")));

        let rendered = tool_structured(
            &server,
            "selagraph_render",
            json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n", "target": "html", "highlight": true}),
        );
        assert_eq!(rendered["ok"], true, "{rendered}");
        assert!(rendered["output"]
            .as_str()
            .is_some_and(|text| text.contains("<html")));
        assert!(rendered["losses"].is_array());

        let rendered_map = tool_structured(
            &server,
            "selagraph_render",
            json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n", "target": "html", "source_map": true}),
        );
        assert_eq!(rendered_map["ok"], true, "{rendered_map}");
        assert!(rendered_map["source_map"].is_object());

        let rendered_stream = tool_structured(
            &server,
            "selagraph_render",
            json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n", "target": "html", "stream": true}),
        );
        assert_eq!(rendered_stream["ok"], true, "{rendered_stream}");
        assert!(rendered_stream["chunks"].is_array());

        let converted = tool_structured(
            &server,
            "selagraph_convert",
            json!({"text": "# Title\n\nBody.\n", "from": "markdown", "to": "sel"}),
        );
        assert_eq!(converted["ok"], true, "{converted}");
        assert!(!converted["text"].as_str().unwrap_or_default().is_empty());

        let converted_round_trip = tool_structured(
            &server,
            "selagraph_convert",
            json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n", "from": "sel", "to": "markdown", "round_trip": true}),
        );
        assert_eq!(converted_round_trip["ok"], true, "{converted_round_trip}");
        assert!(converted_round_trip["class"].is_string());

        let matrix = tool_structured(&server, "selagraph_matrix", simple());
        assert_eq!(matrix["ok"], true, "{matrix}");
        assert!(matrix["matrix"].is_array());

        let round_trip = tool_structured(&server, "selagraph_round_trip", simple());
        assert_eq!(round_trip["ok"], true, "{round_trip}");
        assert_eq!(round_trip["lossless"], true, "{round_trip}");

        let locked = tool_structured(&server, "selagraph_lock", simple());
        assert_eq!(locked["ok"], true, "{locked}");
        assert!(locked["lock"].is_string());
        assert!(locked["entries"].is_object());

        let protected = tool_structured(&server, "selagraph_protect", simple());
        assert_eq!(protected["ok"], true, "{protected}");
        assert_eq!(protected["target"], "json");
        assert!(protected["classifications"].is_object());

        let verified = tool_structured(&server, "selagraph_verify_chain", simple());
        assert_eq!(verified["ok"], true, "{verified}");
        assert_eq!(verified["verified"], true, "{verified}");
        assert!(verified["anchors"].is_array());

        let described = tool_structured(
            &server,
            "selagraph_describe",
            json!({"type": "rice.sample"}),
        );
        assert_eq!(described["ok"], true, "{described}");
        assert_eq!(described["type"], "rice.sample");
        assert_eq!(described["describe"]["type"], "rice.sample", "{described}");
        assert_eq!(described["schema"]["title"], "rice.sample", "{described}");

        let types = tool_structured(&server, "selagraph_types", json!({}));
        assert_eq!(types["ok"], true, "{types}");
        assert!(types["types"]
            .as_array()
            .is_some_and(|types| types.iter().any(|value| value == "rice.sample")));
        assert!(types["modules"]
            .as_array()
            .is_some_and(|modules| modules.iter().any(|name| name == "rice")));

        let report = tool_structured(
            &server,
            "selagraph_test",
            json!({"files": {"cases/x.yaml": "cases: []\n"}}),
        );
        assert_eq!(report["ok"], true, "{report}");
    }

    #[test]
    fn lml_profile_and_evaluator_tools_round_trip() {
        let server = Server::default();
        let lml = "lml \"1.0\"\n\nclass Sample {\n  attribute name, String\n}\n";
        let imported = tool_structured(&server, "selagraph_import_lml", json!({"text": lml}));
        assert_eq!(imported["ok"], true, "{imported}");
        assert_eq!(imported["fixed_point"], true, "{imported}");
        assert_eq!(imported["coverage"]["classes"], 1, "{imported}");

        let exported = tool_structured(
            &server,
            "selagraph_export_lml",
            json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n"}),
        );
        assert_eq!(exported["ok"], true, "{exported}");
        assert_eq!(exported["fixed_point"], true, "{exported}");
        assert!(exported["output"]
            .as_str()
            .unwrap()
            .contains("iso-standard.section.scope"));

        let info = tool_structured(
            &server,
            "selagraph_profile_info",
            json!({"name": "primmel"}),
        );
        assert_eq!(info["ok"], true, "{info}");
        assert_eq!(info["profile"]["namespace"], "primmel", "{info}");
        assert_eq!(info["capabilities"]["delegated"], true, "{info}");

        let manifest = "lml \"1.0\"\n\nselm::Profile {\n  name = \"selm\"\n  version = \"1.0\"\n  namespace = \"selm\"\n  uri = \"https://www.selagraph.org/ns/selm#\"\n  evaluator = \"selagraph\"\n  constructs = [\"region\"]\n}\n";
        let validated = tool_structured(
            &server,
            "selagraph_profile_validate",
            json!({"text": manifest}),
        );
        assert_eq!(validated["ok"], true, "{validated}");
        assert_eq!(validated["manifest"]["namespace"], "selm", "{validated}");

        let outcome = tool_structured(
            &server,
            "selagraph_evaluator_check",
            json!({"text": lml, "query": "check", "provider": "external:unconfigured"}),
        );
        assert_eq!(outcome["results"], json!(null), "{outcome}");
        assert!(
            outcome["status"] == "degraded" || outcome["status"] == "error",
            "{outcome}"
        );
        assert!(
            outcome["diagnostics"][0]["code"] == "SG-Evaluator-001"
                || outcome["diagnostics"][0]["code"] == "SG-Evaluator-002",
            "{outcome}"
        );
    }

    #[test]
    fn resources_list_and_read_docs_models_types_and_diagnostics() {
        let responses = run_requests(&[
            request(1, "resources/list", json!({})),
            request(
                2,
                "resources/read",
                json!({"uri": "selagraph://docs/index"}),
            ),
            request(3, "resources/read", json!({"uri": "selagraph://docs/r7"})),
            request(
                4,
                "resources/read",
                json!({"uri": "selagraph://models/rice"}),
            ),
            request(
                5,
                "resources/read",
                json!({"uri": "selagraph://types/rice.sample"}),
            ),
            request(
                6,
                "resources/read",
                json!({"uri": "selagraph://diagnostics/SG-Lex-001"}),
            ),
            request(7, "resources/templates/list", json!({})),
            request(8, "resources/read", json!({"uri": "selagraph://missing"})),
        ]);
        let resources = responses[0]["result"]["resources"]
            .as_array()
            .expect("resources");
        assert!(resources
            .iter()
            .any(|resource| resource["uri"] == "selagraph://docs/index"));
        assert!(resources
            .iter()
            .any(|resource| resource["uri"] == "selagraph://models/rice"));
        assert!(resources
            .iter()
            .any(|resource| resource["uri"] == "selagraph://diagnostics"));

        let index = responses[1]["result"]["contents"][0]["text"]
            .as_str()
            .expect("index text");
        assert!(index.contains("Core 0 — The model graph"), "{index}");
        assert!(responses[2]["result"]["contents"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("Grammar reference")));
        let model: Json = serde_json::from_str(
            responses[3]["result"]["contents"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(model["name"], "rice");
        let described: Json = serde_json::from_str(
            responses[4]["result"]["contents"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(described["schema"]["title"], "rice.sample");
        let diagnostic: Json = serde_json::from_str(
            responses[5]["result"]["contents"][0]["text"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        assert!(diagnostic["messages"]["en"].is_string());
        let templates = responses[6]["result"]["resourceTemplates"]
            .as_array()
            .expect("resource templates");
        assert!(templates
            .iter()
            .any(|template| template["uriTemplate"] == "selagraph://types/{type}"));
        assert_eq!(responses[7]["error"]["code"], -32002);
    }

    #[test]
    fn prompts_list_and_get_the_workflows() {
        let responses = run_requests(&[
            request(1, "prompts/list", json!({})),
            request(
                2,
                "prompts/get",
                json!({"name": "validate", "arguments": {"file": "doc.sel"}}),
            ),
            request(
                3,
                "prompts/get",
                json!({"name": "project", "arguments": {"file": "doc.sel", "target": "html"}}),
            ),
            request(
                4,
                "prompts/get",
                json!({"name": "convert", "arguments": {"file": "doc.sel"}}),
            ),
            request(
                5,
                "prompts/get",
                json!({"name": "fix", "arguments": {"file": "doc.sel"}}),
            ),
            request(
                6,
                "prompts/get",
                json!({"name": "protect", "arguments": {"file": "doc.sel"}}),
            ),
            request(
                7,
                "prompts/get",
                json!({"name": "review", "arguments": {"file": "doc.sel"}}),
            ),
        ]);
        let prompts = responses[0]["result"]["prompts"]
            .as_array()
            .expect("prompts");
        let names: Vec<&str> = prompts
            .iter()
            .filter_map(|prompt| prompt["name"].as_str())
            .collect();
        for name in ["validate", "fix", "project", "convert", "protect", "review"] {
            assert!(names.contains(&name), "{name} missing from {names:?}");
        }
        for response in &responses[1..] {
            let message = &response["result"]["messages"][0];
            assert_eq!(message["role"], "user", "{response}");
            assert_eq!(message["content"]["type"], "text", "{response}");
            assert!(message["content"]["text"]
                .as_str()
                .is_some_and(|text| text.contains("doc.sel") && !text.is_empty()));
        }
        assert!(responses[2]["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("html"));
    }

    #[test]
    fn file_and_import_paths_are_confined_to_the_roots() {
        let root = temp_dir("root");
        let outside = temp_dir("outside");
        let inside_file = root.join("doc.sel");
        std::fs::write(&inside_file, "~~ Scope\ntype: iso-standard.section.scope\n").unwrap();
        let outside_file = outside.join("doc.sel");
        std::fs::write(
            &outside_file,
            "~~ Scope\ntype: iso-standard.section.scope\n",
        )
        .unwrap();
        let included = outside.join("part.sel");
        std::fs::write(&included, "~~ Part\ntype: iso-standard.section.scope\n").unwrap();
        let escaping = root.join("escape.sel");
        std::fs::write(&escaping, format!("include \"{}\"\n", included.display())).unwrap();

        let server = server_with_root(&root);
        let inside = tool_structured(
            &server,
            "selagraph_parse",
            json!({"file": inside_file.to_str().unwrap()}),
        );
        assert_eq!(inside["ok"], true, "{inside}");

        let denied = call_tool(
            &server,
            "selagraph_parse",
            json!({"file": outside_file.to_str().unwrap()}),
        );
        assert_eq!(denied["result"]["isError"], true, "{denied}");
        let structured = &denied["result"]["structuredContent"];
        assert_eq!(structured["ok"], false, "{structured}");
        assert!(structured["error"]
            .as_str()
            .is_some_and(|message| message.contains("outside the allowed roots")));

        let denied_base = call_tool(
            &server,
            "selagraph_parse",
            json!({"text": "~~ Scope\ntype: iso-standard.section.scope\n", "base": outside.to_str().unwrap()}),
        );
        assert_eq!(denied_base["result"]["isError"], true, "{denied_base}");

        let denied_import = call_tool(
            &server,
            "selagraph_parse",
            json!({"file": escaping.to_str().unwrap()}),
        );
        assert_eq!(denied_import["result"]["isError"], true, "{denied_import}");
        let structured = &denied_import["result"]["structuredContent"];
        assert!(structured["error"]
            .as_str()
            .is_some_and(|message| message.contains("import path")));

        let denied_text_import = call_tool(
            &server,
            "selagraph_parse",
            json!({"text": format!("use rice from \"{}\"\n", included.display()), "base": root.to_str().unwrap()}),
        );
        assert_eq!(
            denied_text_import["result"]["isError"], true,
            "{denied_text_import}"
        );

        let denied_dir = call_tool(
            &server,
            "selagraph_test",
            json!({"dir": outside.to_str().unwrap()}),
        );
        assert_eq!(denied_dir["result"]["isError"], true, "{denied_dir}");

        let unrestricted = Server::default();
        let outside_ok = tool_structured(
            &unrestricted,
            "selagraph_parse",
            json!({"file": outside_file.to_str().unwrap()}),
        );
        assert_eq!(outside_ok["ok"], true, "{outside_ok}");

        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(outside);
    }

    #[test]
    fn the_server_manifest_matches_the_package() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../server.json");
        let text =
            std::fs::read_to_string(&path).expect("server.json exists at the workspace root");
        let manifest: Json = serde_json::from_str(&text).expect("server.json is JSON");
        assert!(manifest["$schema"].as_str().is_some());
        assert_eq!(manifest["name"], "io.github.selagraph/selagraph");
        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
        let packages = manifest["packages"].as_array().expect("packages");
        assert!(packages.iter().any(|package| {
            package["registryType"] == "cargo"
                && package["identifier"] == "selagraph-cli"
                && package["transport"]["type"] == "stdio"
        }));
    }

    #[test]
    fn hex_encoding_is_lowercase_pairs() {
        assert_eq!(hex_encode(&[0, 15, 255]), "000fff");
    }
    #[test]
    fn registry_tool_resolves_verifies_and_inspects_the_cache() {
        let root = temp_dir("registry-tool");
        let local = root.join("local");
        std::fs::create_dir_all(local.join("m/1.0.0")).unwrap();
        let model = "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n// local\n";
        std::fs::write(local.join("m/1.0.0/model.selm"), model).unwrap();
        let checksum = selagraph::registry::checksum_of(model.as_bytes());
        let index = format!(
            "registry: test\nmodels:\n- module: m\n  version: \"1.0.0\"\n  checksum: {checksum}\n  path: registry/m/1.0.0/model.selm\n"
        );
        std::fs::write(local.join("index.yaml"), index).unwrap();
        let server = server_with_root(&root);
        let local_text = local.display().to_string();
        let root_text = root.display().to_string();

        let resolved = tool_structured(
            &server,
            "selagraph_registry",
            json!({
                "action": "resolve",
                "module": "m",
                "constraint": "1",
                "base": root_text.as_str(),
                "registry": local_text.as_str()
            }),
        );
        assert_eq!(resolved["ok"], true, "{resolved}");
        assert_eq!(resolved["source"], "local-registry", "{resolved}");
        assert_eq!(resolved["version"], "1.0.0", "{resolved}");
        assert_eq!(resolved["checksum"], checksum.as_str(), "{resolved}");

        let verified = tool_structured(
            &server,
            "selagraph_registry",
            json!({
                "action": "verify",
                "module": "m",
                "base": root_text.as_str(),
                "registry": local_text.as_str()
            }),
        );
        assert_eq!(verified["ok"], true, "{verified}");
        assert_eq!(verified["verification"]["entries"], 1, "{verified}");
        assert_eq!(
            verified["verification"]["transparency"], "absent",
            "{verified}"
        );
        assert_eq!(
            verified["verification"]["checksum"],
            checksum.as_str(),
            "{verified}"
        );

        let cache_dir = root.join("cache");
        let cache = tool_structured(
            &server,
            "selagraph_registry",
            json!({
                "action": "cache",
                "cache_dir": cache_dir.display().to_string()
            }),
        );
        assert_eq!(cache["ok"], true, "{cache}");
        assert!(
            cache["cache"]["entries"].as_array().unwrap().is_empty(),
            "{cache}"
        );

        let info = tool_structured(
            &server,
            "selagraph_registry",
            json!({
                "action": "info",
                "registry": local_text.as_str(),
                "registry_url": "http://127.0.0.1:1",
                "offline": true,
                "cache_dir": cache_dir.display().to_string()
            }),
        );
        assert_eq!(info["ok"], true, "{info}");
        assert_eq!(info["config"]["local"], local_text.as_str(), "{info}");
        assert_eq!(info["config"]["url"], "http://127.0.0.1:1", "{info}");
        assert_eq!(info["config"]["offline"], true, "{info}");

        // The remote registry is reachable through the MCP tool and fails
        // closed with a clear diagnostic when offline and not cached.
        let offline = tool_structured(
            &server,
            "selagraph_registry",
            json!({
                "action": "resolve",
                "module": "m",
                "base": root_text.as_str(),
                "registry_url": "http://127.0.0.1:1",
                "cache_dir": cache_dir.display().to_string(),
                "offline": true
            }),
        );
        assert_eq!(offline["ok"], false, "{offline}");
        assert_eq!(offline["diagnostics"][0]["code"], "SG-IO-002", "{offline}");
        assert!(
            offline["diagnostics"][0]["message"]
                .as_str()
                .unwrap_or_default()
                .contains("offline"),
            "{offline}"
        );

        // `selagraph_lock` accepts the registry options for the call.
        let locked = tool_structured(
            &server,
            "selagraph_lock",
            json!({
                "text": "use m@1\n\n~~ Scope\ntype: m.sample\nmass: 2.5 µg\n",
                "base": root_text.as_str(),
                "registry": local_text.as_str()
            }),
        );
        assert_eq!(locked["ok"], true, "{locked}");
        assert_eq!(locked["entries"]["m"]["version"], "1.0.0", "{locked}");
        assert_eq!(
            locked["entries"]["m"]["checksum"],
            checksum.as_str(),
            "{locked}"
        );
        assert!(
            locked["entries"]["m"]["location"]
                .as_str()
                .unwrap_or_default()
                .ends_with("m/1.0.0/model.selm"),
            "{locked}"
        );

        let locked_offline = tool_structured(
            &server,
            "selagraph_lock",
            json!({
                "text": "use m@1\n\n~~ Scope\ntype: m.sample\nmass: 2.5 µg\n",
                "base": root_text.as_str(),
                "registry_url": "http://127.0.0.1:1",
                "cache_dir": cache_dir.display().to_string(),
                "offline": true
            }),
        );
        assert_eq!(locked_offline["ok"], false, "{locked_offline}");
        assert_eq!(
            locked_offline["diagnostics"][0]["code"], "SG-IO-002",
            "{locked_offline}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}

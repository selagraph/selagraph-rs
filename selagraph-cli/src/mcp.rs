//! The Model Context Protocol server: `selagraph mcp`.
//!
//! The server speaks JSON-RPC 2.0 over standard input and output — one JSON
//! message per line, the MCP stdio transport — on the same engine as the
//! command line. An agent client initialises the server, lists its tools and
//! calls them:
//!
//! * `initialize` — the protocol version, the server capabilities (`tools`)
//!   and the server info;
//! * `notifications/initialized` — acknowledged by silence;
//! * `ping` — an empty result;
//! * `tools/list` — the tool definitions with their JSON Schemas;
//! * `tools/call` — a tool call, its structured JSON result in a text content
//!   block (`isError` where the call itself failed);
//! * `shutdown` and `exit` — a clean shutdown.
//!
//! The tools expose the engine verbs (Selagraph G5, *The toolchain*):
//!
//! | Tool | Result |
//! |---|---|
//! | `selagraph_parse` | the model graph as JSON and the parse diagnostics |
//! | `selagraph_check` | the diagnostics of parsing, static checking and evaluation |
//! | `selagraph_evaluate` | the evaluated graph as JSON |
//! | `selagraph_project` | the projected output of a target (or its hex bytes when binary) |
//! | `selagraph_describe` | `model.describe(<type>)` and the class's JSON Schema |
//! | `selagraph_matrix` | the projection matrix rows of the loaded models |
//! | `selagraph_round_trip` | the loss report of the canonical round trip |
//! | `selagraph_test` | the conformance suite report (a directory or an in-memory file map) |
//!
//! A document is given as `file` (a path) or `text` (the document text), with
//! an optional `base` directory for model imports. Diagnostics are the
//! `{file, code, path, slot, value, message, span}` objects of the CLI.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{json, Map, Value as Json};

use selagraph::core::Diagnostic;
use selagraph::parser::ParseOptions;

use crate::output::{diagnostic_json, value_json};

/// The protocol version the server answers when the client names none.
const PROTOCOL_VERSION: &str = "2024-11-05";

/// Serve MCP over standard input and output until `exit` or end of input.
pub fn run() -> ExitCode {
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
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        let request: Json = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(error) => {
                write_json(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Json::Null,
                        "error": {"code": -32700, "message": format!("parse error: {error}")}
                    }),
                );
                continue;
            }
        };
        if let Flow::Exit = handle(&request, &mut writer) {
            return ExitCode::from(0);
        }
    }
}

enum Flow {
    Continue,
    Exit,
}

fn handle(request: &Json, writer: &mut impl Write) -> Flow {
    let id = request.get("id").cloned();
    let Some(method) = request.get("method").and_then(Json::as_str) else {
        if let Some(id) = id {
            respond_error(writer, id, -32600, "invalid request: no method");
        }
        return Flow::Continue;
    };
    if method == "exit" {
        return Flow::Exit;
    }
    let Some(id) = id else {
        return Flow::Continue;
    };
    match method {
        "initialize" => {
            let requested = request
                .pointer("/params/protocolVersion")
                .and_then(Json::as_str)
                .unwrap_or(PROTOCOL_VERSION);
            respond(
                writer,
                id,
                json!({
                    "protocolVersion": requested,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "selagraph", "version": env!("CARGO_PKG_VERSION")}
                }),
            );
        }
        "ping" => respond(writer, id, json!({})),
        "tools/list" => respond(writer, id, json!({"tools": tool_definitions()})),
        "tools/call" => match tool_call(request) {
            Ok(result) => respond(writer, id, result),
            Err(message) => respond_error(writer, id, -32602, &message),
        },
        "shutdown" => respond(writer, id, Json::Null),
        other => respond_error(writer, id, -32601, &format!("method not found: {other}")),
    }
    Flow::Continue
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

// --- tools ------------------------------------------------------------------

/// A tool call outcome: the structured JSON result and whether the call
/// itself failed (as opposed to returning diagnostics).
struct ToolOutcome {
    result: Json,
    is_error: bool,
}

enum ToolError {
    Params(String),
    Io {
        file: String,
        diagnostic: Box<Diagnostic>,
    },
}

fn tool_call(request: &Json) -> Result<Json, String> {
    let name = request
        .pointer("/params/name")
        .and_then(Json::as_str)
        .ok_or_else(|| "tools/call needs a tool name".to_string())?;
    let empty = Map::new();
    let arguments = match request.pointer("/params/arguments") {
        None | Some(Json::Null) => &empty,
        Some(Json::Object(map)) => map,
        Some(_) => return Err("the tool `arguments` are a JSON object".to_string()),
    };
    let outcome = match dispatch(name, arguments) {
        Ok(outcome) => outcome,
        Err(ToolError::Params(message)) => return Err(message),
        Err(ToolError::Io { file, diagnostic }) => ToolOutcome {
            result: json!({
                "ok": false,
                "diagnostics": [diagnostic_json(&file, &diagnostic)]
            }),
            is_error: true,
        },
    };
    let text = serde_json::to_string_pretty(&outcome.result)
        .unwrap_or_else(|_| outcome.result.to_string());
    let mut result = json!({"content": [{"type": "text", "text": text}]});
    if outcome.is_error {
        result["isError"] = json!(true);
    }
    Ok(result)
}

fn dispatch(name: &str, arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
    match name {
        "selagraph_parse" => tool_parse(arguments),
        "selagraph_check" => tool_check(arguments),
        "selagraph_evaluate" => tool_evaluate(arguments),
        "selagraph_project" => tool_project(arguments),
        "selagraph_describe" => tool_describe(arguments),
        "selagraph_matrix" => tool_matrix(arguments),
        "selagraph_round_trip" => tool_round_trip(arguments),
        "selagraph_test" => tool_test(arguments),
        other => Err(ToolError::Params(format!("unknown tool `{other}`"))),
    }
}

fn tool_definitions() -> Vec<Json> {
    let source_properties = json!({
        "file": {"type": "string", "description": "Path of the Selagraph document."},
        "text": {"type": "string", "description": "The Selagraph document text."},
        "base": {"type": "string", "description": "Directory model imports resolve relative to; the file's directory by default."}
    });
    let source_schema = json!({
        "type": "object",
        "properties": source_properties,
        "anyOf": [{"required": ["file"]}, {"required": ["text"]}]
    });
    vec![
        json!({
            "name": "selagraph_parse",
            "description": "Parse a Selagraph document and return its model graph as JSON with the parse diagnostics.",
            "inputSchema": source_schema
        }),
        json!({
            "name": "selagraph_check",
            "description": "Parse, statically check and evaluate a Selagraph document and return every diagnostic.",
            "inputSchema": source_schema
        }),
        json!({
            "name": "selagraph_evaluate",
            "description": "Evaluate a Selagraph document and return its evaluated model graph as JSON.",
            "inputSchema": source_schema
        }),
        json!({
            "name": "selagraph_project",
            "description": "Evaluate a Selagraph document and project it to a target (json, yaml, xml, csv, text, jsonld, html, pdf, svg, toml, lml, urn, rdf, mathml, latex, omml, openmath, cml, skos, rxl).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "file": {"type": "string", "description": "Path of the Selagraph document."},
                    "text": {"type": "string", "description": "The Selagraph document text."},
                    "base": {"type": "string", "description": "Directory model imports resolve relative to."},
                    "target": {"type": "string", "description": "The projection target; `json` by default."}
                },
                "anyOf": [{"required": ["file"]}, {"required": ["text"]}]
            }
        }),
        json!({
            "name": "selagraph_describe",
            "description": "Describe a type value: the model.describe value and the JSON Schema of its class. Without a document the built-in iso-standard and rice modules are loaded.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "type": {"type": "string", "description": "The type value to describe, such as rice.sample."},
                    "file": {"type": "string", "description": "Path of a document whose loaded models supply the vocabulary."},
                    "text": {"type": "string", "description": "Document text whose loaded models supply the vocabulary."},
                    "base": {"type": "string", "description": "Directory model imports resolve relative to."}
                },
                "required": ["type"]
            }
        }),
        json!({
            "name": "selagraph_matrix",
            "description": "Return the projection matrix rows declared by the models a document loads.",
            "inputSchema": source_schema
        }),
        json!({
            "name": "selagraph_round_trip",
            "description": "Format a Selagraph document, parse its canonical form and report the differences of the two graphs.",
            "inputSchema": source_schema
        }),
        json!({
            "name": "selagraph_test",
            "description": "Run the Selagraph conformance suite from a directory (`dir`) or from an in-memory map of path to file text (`files`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dir": {"type": "string", "description": "Directory of the conformance suite."},
                    "files": {"type": "object", "description": "Suite files by suite-relative path.", "additionalProperties": {"type": "string"}}
                }
            }
        }),
    ]
}

// --- the document a tool reads ----------------------------------------------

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

fn load_source(arguments: &Map<String, Json>) -> Result<Source, ToolError> {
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
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    let base = base
                        .map(PathBuf::from)
                        .filter(|path| !path.as_os_str().is_empty())
                        .or_else(|| {
                            path.parent()
                                .filter(|parent| !parent.as_os_str().is_empty())
                                .map(Path::to_path_buf)
                        });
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
            Ok(Source {
                text,
                base,
                file: "<text>".to_string(),
            })
        }
    }
}

fn diagnostics_json(file: &str, diagnostics: &[Diagnostic]) -> Vec<Json> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic_json(file, diagnostic))
        .collect()
}

fn options_for(source: &Source) -> ParseOptions<'_> {
    ParseOptions {
        base: source.base.as_deref(),
        ..ParseOptions::default()
    }
}

fn graph_json(document: &selagraph::core::Document) -> Json {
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

// --- tools ------------------------------------------------------------------

fn tool_parse(arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
    let source = load_source(arguments)?;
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

fn tool_check(arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
    let source = load_source(arguments)?;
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

fn tool_evaluate(arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
    let source = load_source(arguments)?;
    let document = match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
        Ok(document) => document,
        Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
    };
    Ok(match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => ToolOutcome {
            result: json!({"ok": true, "graph": graph_json(&evaluated)}),
            is_error: false,
        },
        Err(diagnostics) => failed(&source.file, &diagnostics, false),
    })
}

fn tool_project(arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
    let source = load_source(arguments)?;
    let target = string_argument(arguments, "target")?.unwrap_or_else(|| "json".to_string());
    let document = match selagraph::parser::parse_with_base(&source.text, source.base.as_deref()) {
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
                    "output": output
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
                        "bytes": bytes.len()
                    }),
                    is_error: false,
                }
            }
        },
        Err(diagnostics) => failed(&source.file, &diagnostics, false),
    })
}

fn tool_describe(arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
    let Some(type_value) = string_argument(arguments, "type")? else {
        return Err(ToolError::Params(
            "selagraph_describe needs a `type` argument".to_string(),
        ));
    };
    let has_source = arguments
        .get("file")
        .or_else(|| arguments.get("text"))
        .is_some_and(|value| !value.is_null());
    let (document, file) = if has_source {
        let source = load_source(arguments)?;
        let options = options_for(&source);
        match selagraph::parser::parse_recovering(&source.text, &options) {
            Ok(output) if output.diagnostics.is_empty() => (output.document, source.file),
            Ok(output) => return Ok(failed(&source.file, &output.diagnostics, false)),
            Err(diagnostics) => return Ok(failed(&source.file, &diagnostics, false)),
        }
    } else {
        let modules = vec!["iso-standard".to_string(), "rice".to_string()];
        let options = ParseOptions {
            modules: &modules,
            ..ParseOptions::default()
        };
        match selagraph::parser::parse_recovering("", &options) {
            Ok(output) => (output.document, "<built-in>".to_string()),
            Err(diagnostics) => return Ok(failed("<built-in>", &diagnostics, false)),
        }
    };
    let expression = format!("model.describe(\"{}\")", escape_text(&type_value));
    let describe = match selagraph::eval::evaluate_expression(&document, &expression) {
        Ok(value) => value_json(&value),
        Err(diagnostics) => return Ok(failed(&file, &diagnostics, false)),
    };
    let schema =
        selagraph::schema::json_schema(&document.vocabulary, &type_value).unwrap_or(Json::Null);
    Ok(ToolOutcome {
        result: json!({
            "ok": true,
            "type": type_value,
            "describe": describe,
            "schema": schema
        }),
        is_error: false,
    })
}

fn tool_matrix(arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
    let source = load_source(arguments)?;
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
        result: json!({"ok": true, "matrix": rows}),
        is_error: false,
    })
}

fn tool_round_trip(arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
    let source = load_source(arguments)?;
    Ok(
        match selagraph::fmt::round_trip(&source.text, source.base.as_deref()) {
            Ok(differences) => ToolOutcome {
                result: json!({
                    "ok": differences.is_empty(),
                    "lossless": differences.is_empty(),
                    "differences": differences
                }),
                is_error: false,
            },
            Err(diagnostics) => failed(&source.file, &diagnostics, false),
        },
    )
}

fn tool_test(arguments: &Map<String, Json>) -> Result<ToolOutcome, ToolError> {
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
        selagraph::conformance::run_suite_from_files(&entries)
    } else if let Some(directory) = string_argument(arguments, "dir")? {
        selagraph::conformance::run_suite(Path::new(&directory))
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
                })).collect::<Vec<Json>>()
            }),
            is_error: false,
        },
        Err(message) => ToolOutcome {
            result: json!({"ok": false, "error": message}),
            is_error: true,
        },
    })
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

    #[test]
    fn the_tool_definitions_name_every_tool() {
        let names: Vec<String> = tool_definitions()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
            .collect();
        for name in [
            "selagraph_parse",
            "selagraph_check",
            "selagraph_evaluate",
            "selagraph_project",
            "selagraph_describe",
            "selagraph_matrix",
            "selagraph_round_trip",
            "selagraph_test",
        ] {
            assert!(
                names.contains(&name.to_string()),
                "{name} missing: {names:?}"
            );
        }
    }

    #[test]
    fn a_tool_call_wraps_the_json_result_in_a_text_block() {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "selagraph_parse", "arguments": {"text": "~~ Scope\ntype: iso-standard.section.scope\n"}}
        });
        let result = tool_call(&request).expect("the tool call answers");
        let text = result["content"][0]["text"]
            .as_str()
            .expect("the result is a text block");
        let parsed: Json = serde_json::from_str(text).expect("the text block is JSON");
        assert_eq!(parsed["ok"], true);
        assert!(parsed["graph"].is_object(), "{parsed}");
    }

    #[test]
    fn an_unknown_tool_is_an_invalid_params_error() {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {"name": "nope", "arguments": {}}
        });
        assert!(tool_call(&request).is_err());
    }

    #[test]
    fn hex_encoding_is_lowercase_pairs() {
        assert_eq!(hex_encode(&[0, 15, 255]), "000fff");
    }
}

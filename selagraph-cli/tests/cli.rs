//! Integration tests of the `selagraph` command line verbs (Selagraph G5).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempDocument {
    directory: PathBuf,
    path: PathBuf,
}

impl TempDocument {
    fn new(name: &str, source: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        let directory = std::env::temp_dir().join(format!(
            "selagraph-cli-test-{}-{name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&directory).expect("the temporary directory creates");
        let path = directory.join(format!("{name}.sel"));
        fs::write(&path, source).expect("the document writes");
        TempDocument { directory, path }
    }
}

impl Drop for TempDocument {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .args(args)
        .output()
        .expect("the selagraph binary runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn version_and_help_answer() {
    let version = run(&["--version"]);
    assert_eq!(version.status.code(), Some(0));
    assert!(stdout(&version).starts_with("selagraph "));

    let help = run(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    let text = stdout(&help);
    for verb in ["check", "fmt", "evaluate", "materialize", "lock", "test"] {
        assert!(text.contains(verb), "help misses {verb}: {text}");
    }
}

#[test]
fn check_accepts_a_clean_document() {
    let document = TempDocument::new("clean", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
}

#[test]
fn check_reports_diagnostics_and_exits_one() {
    let document = TempDocument::new("broken", "{\ntype: note\n");
    let output = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout(&output).contains("SG-Lex-002"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn fmt_prints_the_canonical_form() {
    let document = TempDocument::new("messy", "~~   Scope\ntype:iso-standard.section.scope\n");
    let output = run(&["fmt", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        "~~ Scope\ntype: iso-standard.section.scope\n"
    );
}

#[test]
fn fmt_check_reports_an_unformatted_document() {
    let messy = TempDocument::new("messy", "~~   Scope\ntype:iso-standard.section.scope\n");
    let output = run(&["fmt", "--check", messy.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout(&output).contains("not formatted"),
        "{}",
        stdout(&output)
    );

    let formatted = TempDocument::new("formatted", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&["fmt", formatted.path.to_str().unwrap(), "--check"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
}

#[test]
fn fmt_check_walks_a_directory() {
    let document = TempDocument::new("messy", "~~   Scope\ntype:iso-standard.section.scope\n");
    let output = run(&["fmt", "--check", document.directory.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stdout(&output).contains("not formatted"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn evaluate_prints_the_evaluated_graph() {
    let document = TempDocument::new(
        "evaluate",
        "~~ Scope\ntype: iso-standard.section.scope\n\nThere are { count(sections) } sections.\n",
    );
    let output = run(&["evaluate", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.starts_with("{\"type\":\"document\""), "{text}");
    assert!(text.contains("There are 1 sections."), "{text}");
}

#[test]
fn materialize_projects_the_graph() {
    let document = TempDocument::new(
        "materialize",
        "~~ Scope\ntype: iso-standard.section.scope\n",
    );
    let with_flag = run(&[
        "materialize",
        document.path.to_str().unwrap(),
        "--to",
        "json",
    ]);
    assert_eq!(with_flag.status.code(), Some(0), "{}", stderr(&with_flag));
    assert!(
        stdout(&with_flag).contains("iso-standard.section.scope"),
        "{}",
        stdout(&with_flag)
    );

    let positional = run(&["materialize", document.path.to_str().unwrap(), "json"]);
    assert_eq!(positional.status.code(), Some(0), "{}", stderr(&positional));
    assert_eq!(stdout(&with_flag), stdout(&positional));

    let unknown = run(&[
        "materialize",
        document.path.to_str().unwrap(),
        "--to",
        "nope",
    ]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(
        stderr(&unknown).contains("SG-Unresolved-006"),
        "{}",
        stderr(&unknown)
    );
}

#[test]
fn render_writes_the_target_into_the_out_directory() {
    let document = TempDocument::new("render", "~~ Scope\ntype: iso-standard.section.scope\n");
    let out = document.directory.join("out");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "json",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let rendered =
        fs::read_to_string(out.join("render.json")).expect("the rendered file is written");
    assert!(
        rendered.contains("iso-standard.section.scope"),
        "{rendered}"
    );
}

#[test]
fn render_prints_the_target_to_stdout() {
    let document = TempDocument::new("render", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "text",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("iso-standard.section.scope"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn render_reports_an_unknown_target() {
    let document = TempDocument::new("render", "~~ Scope\ntype: iso-standard.section.scope\n");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "nope",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("SG-Unresolved-006"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn render_writes_the_html_target_into_the_out_directory() {
    let document = TempDocument::new(
        "render",
        "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain.\n\n{\ntype: raw\ntarget: html\n\n<span>ready</span>\n}\n",
    );
    let out = document.directory.join("out");
    let output = run(&[
        "render",
        document.path.to_str().unwrap(),
        "--target",
        "html",
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stderr(&output).is_empty(),
        "html carries the whole graph: {}",
        stderr(&output)
    );
    let rendered =
        fs::read_to_string(out.join("render.html")).expect("the rendered file is written");
    assert!(rendered.starts_with("<!DOCTYPE html>\n"), "{rendered}");
    assert!(rendered.contains("<h1>Scope</h1>"), "{rendered}");
    assert!(rendered.contains("<p>Rice is a grain.</p>"), "{rendered}");
    assert!(rendered.contains("<span>ready</span>"), "{rendered}");
}

#[test]
fn render_reports_the_loss_of_a_lossy_target() {
    let document = TempDocument::new(
        "render",
        "~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain.\n",
    );
    let output = run(&["render", document.path.to_str().unwrap(), "--target", "csv"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let errors = stderr(&output);
    assert!(
        errors.contains("loss: document: content has no csv column"),
        "{errors}"
    );
    assert!(
        errors.contains("loss: document.#scope: content has no csv column"),
        "{errors}"
    );
}

fn lsp_frame(value: &serde_json::Value) -> String {
    let text = value.to_string();
    format!("Content-Length: {}\r\n\r\n{}", text.len(), text)
}

fn lsp_read(reader: &mut std::io::BufReader<std::process::ChildStdout>) -> serde_json::Value {
    use std::io::{BufRead, Read};
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .expect("the server header reads");
        if line.trim().is_empty() {
            break;
        }
        if let Some(rest) = line.trim().strip_prefix("Content-Length:") {
            length = rest.trim().parse().expect("a content length");
        }
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).expect("the server body reads");
    serde_json::from_slice(&body).expect("the server body is JSON")
}

fn lsp_send(stdin: &mut std::process::ChildStdin, value: &serde_json::Value) {
    use std::io::Write;
    stdin
        .write_all(lsp_frame(value).as_bytes())
        .expect("the message writes");
    stdin.flush().expect("the message flushes");
}

#[test]
fn lsp_answers_initialize_diagnostics_formatting_and_shutdown() {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let response = lsp_read(&mut reader);
    assert_eq!(response["id"], 1);
    assert!(
        response["result"]["capabilities"]["documentFormattingProvider"].is_boolean(),
        "{response}"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": "file:///tmp/selagraph-lsp-test.sel", "languageId": "selagraph", "version": 1, "text": "{\ntype: note\n"}}
        }),
    );
    let diagnostics = lsp_read(&mut reader);
    assert_eq!(diagnostics["method"], "textDocument/publishDiagnostics");
    assert_eq!(
        diagnostics["params"]["diagnostics"][0]["code"],
        "SG-Lex-002"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {"textDocument": {"uri": "file:///tmp/selagraph-lsp-test.sel", "version": 2}, "contentChanges": [{"text": "~~ Scope\ntype:   iso-standard.section.scope\n"}]}
        }),
    );
    let clean = lsp_read(&mut reader);
    assert_eq!(clean["method"], "textDocument/publishDiagnostics");
    assert!(
        clean["params"]["diagnostics"]
            .as_array()
            .is_some_and(|items| items.is_empty()),
        "{clean}"
    );

    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/formatting",
            "params": {"textDocument": {"uri": "file:///tmp/selagraph-lsp-test.sel"}}
        }),
    );
    let formatted = lsp_read(&mut reader);
    assert_eq!(formatted["id"], 2);
    assert!(formatted["result"].is_array(), "{formatted}");

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 3, "method": "shutdown", "params": null}),
    );
    let shutdown = lsp_read(&mut reader);
    assert_eq!(shutdown["id"], 3);

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn test_runs_the_conformance_suite() {
    let suite = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite");
    if !suite.is_dir() {
        return;
    }
    let output = run(&["test", "--conformance", suite.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("0 failed"), "{}", stdout(&output));
}

#[test]
fn lsp_serves_hover_definition_completion_symbols_rename_and_code_actions() {
    use std::process::Stdio;
    let document = TempDocument::new(
        "lsp-features",
        "use m from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nid: scope\n\nmass: 2.5 µg\n\nThe mass is #scope.\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    fs::write(
        document.directory.join("models/m.lml"),
        "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n    attribute moisture, String\n  }\n}\n",
    )
    .expect("the model writes");
    let uri = format!("file://{}", document.path.display());
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);

    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let capabilities = lsp_read(&mut reader);
    for capability in [
        "hoverProvider",
        "definitionProvider",
        "documentSymbolProvider",
        "renameProvider",
        "codeActionProvider",
        "documentRangeFormattingProvider",
    ] {
        assert_eq!(
            capabilities["result"]["capabilities"][capability],
            serde_json::json!(true),
            "{capabilities}"
        );
    }
    assert!(
        capabilities["result"]["capabilities"]["completionProvider"]["triggerCharacters"]
            .is_array(),
        "{capabilities}"
    );

    let source = fs::read_to_string(&document.path).expect("the document reads");
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "languageId": "selagraph", "version": 1, "text": source}}
        }),
    );
    let opened = lsp_read(&mut reader);
    assert_eq!(opened["method"], "textDocument/publishDiagnostics");
    assert!(
        opened["params"]["diagnostics"]
            .as_array()
            .is_some_and(|items| items.is_empty()),
        "{opened}"
    );

    let request = |id: u64, method: &str, params: serde_json::Value| serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});

    // Hover: the type declaration names the class, the model and its slots.
    lsp_send(
        &mut stdin,
        &request(
            2,
            "textDocument/hover",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 8}}),
        ),
    );
    let hovered_type = lsp_read(&mut reader);
    let text = hovered_type["result"]["contents"]["value"]
        .as_str()
        .unwrap_or("");
    assert!(text.contains("m.sample"), "{hovered_type}");
    assert!(text.contains("Sample"), "{hovered_type}");
    assert!(text.contains("mass"), "{hovered_type}");
    assert!(text.contains("String"), "{hovered_type}");

    // Hover: a slot line names the slot, its class and its type.
    lsp_send(
        &mut stdin,
        &request(
            3,
            "textDocument/hover",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 6, "character": 1}}),
        ),
    );
    let hovered_slot = lsp_read(&mut reader);
    let text = hovered_slot["result"]["contents"]["value"]
        .as_str()
        .unwrap_or("");
    assert!(text.contains("mass"), "{hovered_slot}");
    assert!(text.contains("m.sample"), "{hovered_slot}");
    assert!(text.contains("String"), "{hovered_slot}");
    assert!(text.contains("required"), "{hovered_slot}");

    // Definition: a type value follows to the class in the model file.
    lsp_send(
        &mut stdin,
        &request(
            4,
            "textDocument/definition",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 8}}),
        ),
    );
    let defined_type = lsp_read(&mut reader);
    assert!(
        defined_type["result"]["uri"]
            .as_str()
            .unwrap_or("")
            .ends_with("models/m.lml"),
        "{defined_type}"
    );
    assert_eq!(
        defined_type["result"]["range"]["start"]["line"], 3,
        "{defined_type}"
    );

    // Definition: a `#id` reference follows to its `id:` declaration.
    lsp_send(
        &mut stdin,
        &request(
            5,
            "textDocument/definition",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 8, "character": 15}}),
        ),
    );
    let defined_id = lsp_read(&mut reader);
    assert_eq!(
        defined_id["result"]["uri"],
        serde_json::json!(uri),
        "{defined_id}"
    );
    assert_eq!(
        defined_id["result"]["range"]["start"]["line"], 4,
        "{defined_id}"
    );

    // Completion after `type:` offers the type values of the loaded model.
    lsp_send(
        &mut stdin,
        &request(
            6,
            "textDocument/completion",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 8}}),
        ),
    );
    let types = lsp_read(&mut reader);
    let labels: Vec<&str> = types["result"]
        .as_array()
        .expect("completion is an array")
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert_eq!(labels, vec!["m.sample"], "{types}");

    // Completion in a declaration position offers the slots of the type and
    // the structural keys.
    lsp_send(
        &mut stdin,
        &request(
            7,
            "textDocument/completion",
            serde_json::json!({"textDocument": {"uri": uri}, "position": {"line": 6, "character": 0}}),
        ),
    );
    let slots = lsp_read(&mut reader);
    let labels: Vec<&str> = slots["result"]
        .as_array()
        .expect("completion is an array")
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    for label in ["mass", "moisture", "type", "id"] {
        assert!(labels.contains(&label), "{label} missing from {slots}");
    }

    // Document symbols: the sections of the document, with their type.
    lsp_send(
        &mut stdin,
        &request(
            8,
            "textDocument/documentSymbol",
            serde_json::json!({"textDocument": {"uri": uri}}),
        ),
    );
    let symbols = lsp_read(&mut reader);
    let symbols = symbols["result"].as_array().expect("symbols are an array");
    assert_eq!(symbols.len(), 1, "{symbols:?}");
    assert_eq!(symbols[0]["name"], "Scope");
    assert_eq!(symbols[0]["detail"], "m.sample");
    assert_eq!(symbols[0]["range"]["start"]["line"], 2);
    assert_eq!(symbols[0]["selectionRange"]["start"]["line"], 2);

    // Range formatting answers with the canonical form of the engine.
    lsp_send(
        &mut stdin,
        &request(
            9,
            "textDocument/rangeFormatting",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 8, "character": 19}}
            }),
        ),
    );
    let range_formatting = lsp_read(&mut reader);
    assert!(
        range_formatting["result"]
            .as_array()
            .is_some_and(|edits| !edits.is_empty()),
        "{range_formatting}"
    );

    // Rename: the identifier and every reference to it.
    lsp_send(
        &mut stdin,
        &request(
            10,
            "textDocument/rename",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "position": {"line": 4, "character": 5},
                "newName": "clause-1"
            }),
        ),
    );
    let renamed = lsp_read(&mut reader);
    let edits = renamed["result"]["changes"][&uri]
        .as_array()
        .unwrap_or_else(|| panic!("the edits of the document: {renamed}"));
    assert_eq!(edits.len(), 2, "{renamed}");
    assert_eq!(
        edits[0]["range"]["start"],
        serde_json::json!({"line": 4, "character": 4})
    );
    assert_eq!(
        edits[0]["range"]["end"],
        serde_json::json!({"line": 4, "character": 9})
    );
    assert_eq!(
        edits[1]["range"]["start"],
        serde_json::json!({"line": 8, "character": 13})
    );
    assert_eq!(
        edits[1]["range"]["end"],
        serde_json::json!({"line": 8, "character": 18})
    );
    assert!(
        edits.iter().all(|edit| edit["newText"] == "clause-1"),
        "{renamed}"
    );

    // Code actions: the canonical form is offered as a source action.
    lsp_send(
        &mut stdin,
        &request(
            11,
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                "context": {"diagnostics": []}
            }),
        ),
    );
    let source_actions = lsp_read(&mut reader);
    assert!(
        source_actions["result"]
            .as_array()
            .is_some_and(|actions| actions
                .iter()
                .any(|action| action["kind"] == "source.fixAll")),
        "{source_actions}"
    );

    // Code actions: the heading depth diagnostic gets a quick fix.
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": {"uri": uri, "version": 2},
                "contentChanges": [{"text": "~~~~~~~ Bad\n\nBody.\n"}]
            }
        }),
    );
    let published = lsp_read(&mut reader);
    let diagnostics = published["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics are an array");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "SG-Lex-008"),
        "{published}"
    );
    lsp_send(
        &mut stdin,
        &request(
            12,
            "textDocument/codeAction",
            serde_json::json!({
                "textDocument": {"uri": uri},
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 7}},
                "context": {"diagnostics": diagnostics}
            }),
        ),
    );
    let actions = lsp_read(&mut reader);
    let actions = actions["result"].as_array().expect("actions are an array");
    let quick_fix = actions
        .iter()
        .find(|action| action["kind"] == "quickfix")
        .unwrap_or_else(|| panic!("a quick fix: {actions:?}"));
    assert_eq!(quick_fix["edit"]["changes"][&uri][0]["newText"], "~~~~~~");
    assert_eq!(
        quick_fix["edit"]["changes"][&uri][0]["range"]["start"],
        serde_json::json!({"line": 0, "character": 0})
    );
    assert_eq!(
        quick_fix["edit"]["changes"][&uri][0]["range"]["end"],
        serde_json::json!({"line": 0, "character": 7})
    );
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 13, "method": "shutdown", "params": null}),
    );
    let shutdown = lsp_read(&mut reader);
    assert_eq!(shutdown["id"], 13);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn matrix_prints_the_projection_matrix_of_the_loaded_models() {
    let document = TempDocument::new(
        "matrix",
        "use m from \"models/m.lml\"\n\n~~ Scope\n\ntype: m.sample\nmass: 2.5 µg\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    fs::write(
        document.directory.join("models/m.lml"),
        "lml \"1.0\"\n\nprofile m {\n  projection card { target: \"html\" }\n  projection data { target: \"json\" }\n}\n\nmodels M {\n  class Sample {\n    attribute mass, String\n  }\n}\n",
    )
    .expect("the model writes");
    let output = run(&["matrix", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("the matrix is JSON");
    assert_eq!(
        value,
        serde_json::json!([
            {"type": "m.sample", "model": "m", "projection": "card", "target": "html"},
            {"type": "m.sample", "model": "m", "projection": "data", "target": "json"}
        ])
    );
}

#[test]
fn matrix_of_a_document_without_model_declarations_is_empty() {
    let document = TempDocument::new("matrix-empty", "~~ Scope\n\nBody.\n");
    let output = run(&["matrix", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "[]");
}

#[test]
fn round_trip_reports_a_lossless_document() {
    let document = TempDocument::new(
        "round-trip",
        "~~ Scope\ntype:   iso-standard.section.scope\n\nBody.\n",
    );
    let output = run(&["round-trip", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "lossless");
}

#[test]
fn round_trip_reports_the_diagnostics_of_a_broken_document() {
    let document = TempDocument::new("round-trip-broken", "{\ntype: note\n");
    let output = run(&["round-trip", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("SG-Lex-002"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn check_reports_a_static_type_error_without_evaluating() {
    let document = TempDocument::new(
        "static",
        "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = \"a\" + 1\n",
    );
    let output = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let text = stdout(&output);
    assert!(text.contains("SG-Type-001"), "{text}");
    assert!(
        !text.contains("SG-Eval-005"),
        "the static check reports without evaluating: {text}"
    );
}

#[test]
fn lsp_publishes_static_check_diagnostics() {
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_selagraph"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the language server starts");
    let mut stdin = child.stdin.take().expect("the server stdin");
    let stdout = child.stdout.take().expect("the server stdout");
    let mut reader = std::io::BufReader::new(stdout);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": "file:///tmp/selagraph-lsp-static.sel",
                    "languageId": "selagraph",
                    "version": 1,
                    "text": "~~ Scope\ntype: iso-standard.section.scope\n\nValue: = \"a\" + 1\n"
                }
            }
        }),
    );
    let published = lsp_read(&mut reader);
    assert_eq!(published["method"], "textDocument/publishDiagnostics");
    let diagnostics = published["params"]["diagnostics"]
        .as_array()
        .expect("diagnostics are an array");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic["code"] == "SG-Type-001"
                && diagnostic["source"] == "selagraph"),
        "{published}"
    );
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "shutdown", "params": null}),
    );
    let _ = lsp_read(&mut reader);
    lsp_send(
        &mut stdin,
        &serde_json::json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    drop(stdin);
    let status = child.wait().expect("the server exits");
    assert_eq!(status.code(), Some(0));
}

#[test]
fn lock_writes_a_deterministic_lockfile_and_verifies_the_model() {
    let document = TempDocument::new(
        "lock",
        "use m@1.2.0 from \"models/m.lml\"\n\n~~ Scope\ntype: m.sample\nmass: 2.5 µg\n",
    );
    fs::create_dir_all(document.directory.join("models")).expect("the models directory creates");
    let model_path = document.directory.join("models/m.lml");
    let model = "lml \"1.0\"\n\nmodels M {\n  class Sample {\n    attribute mass, String { cardinality 1 }\n  }\n}\n";
    fs::write(&model_path, model).expect("the model writes");

    let output = run(&["lock", document.path.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let lock_path = document.directory.join("selagraph.lock");
    assert_eq!(stdout(&output).trim(), lock_path.display().to_string());
    let lock_text = fs::read_to_string(&lock_path).expect("the lockfile is written");
    assert!(lock_text.contains("version: 1.2.0"), "{lock_text}");
    assert!(lock_text.contains("location: models/m.lml"), "{lock_text}");
    let checksum = selagraph::registry::checksum_of(model.as_bytes());
    assert!(
        lock_text.contains(&format!("checksum: {checksum}")),
        "{lock_text}"
    );

    let first = fs::read(&lock_path).expect("the lockfile reads");
    let again = run(&["lock", document.path.to_str().unwrap()]);
    assert_eq!(again.status.code(), Some(0), "{}", stderr(&again));
    assert_eq!(
        fs::read(&lock_path).unwrap(),
        first,
        "the same inputs produce the same lockfile bytes"
    );

    let checked = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));

    fs::write(&model_path, format!("{model}// tampered\n")).expect("the model is tampered");
    let broken = run(&["check", document.path.to_str().unwrap()]);
    assert_eq!(broken.status.code(), Some(1));
    assert!(
        stdout(&broken).contains("SG-Model-002"),
        "{}",
        stdout(&broken)
    );
    let broken_lock = run(&["lock", document.path.to_str().unwrap()]);
    assert_eq!(broken_lock.status.code(), Some(1));
    assert!(
        stderr(&broken_lock).contains("SG-Model-002"),
        "{}",
        stderr(&broken_lock)
    );
    assert_eq!(
        fs::read(&lock_path).unwrap(),
        first,
        "a failed lock leaves the lockfile unchanged"
    );
}

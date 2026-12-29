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
    for verb in ["check", "fmt", "evaluate", "materialize", "test"] {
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

//! The `selagraph` command line.
//!
//! The verbs are the toolchain of Selagraph G5, *The toolchain*: `check`,
//! `fmt`, `evaluate`, `materialize`, `render`, `test` and `lsp`. Each reads the
//! same sealed grammar artifact and the same model registry as every other
//! runtime of the engine — the engine is written once in Rust and the command
//! line is one more consumer of it. `test` runs the conformance suite of
//! Selagraph R8; `check`, `fmt`, `evaluate`, `materialize` and `render` are
//! the document verbs; `lsp` is the language server over stdin and stdout.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use selagraph::core::{Diagnostic, Document};

/// The verbs of the toolchain.
const VERBS: &[&str] = &[
    "check",
    "fmt",
    "evaluate",
    "materialize",
    "render",
    "test",
    "lsp",
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("selagraph {}", env!("CARGO_PKG_VERSION"));
            ExitCode::from(0)
        }
        Some("--help") | Some("-h") | None => {
            print_help();
            ExitCode::from(0)
        }
        Some("test") => run_test(&args[1..]),
        Some("check") => run_check(&args[1..]),
        Some("fmt") => run_fmt(&args[1..]),
        Some("evaluate") => run_evaluate(&args[1..]),
        Some("materialize") => run_materialize(&args[1..]),
        Some("render") => run_render(&args[1..]),
        Some("lsp") => run_lsp(),
        Some(verb) if VERBS.contains(&verb) => {
            not_implemented(verb, "tracked in selagraph/selagraph#15")
        }
        _ => {
            print_help();
            ExitCode::from(0)
        }
    }
}

/// Read and parse a document, resolving its model imports relative to its
/// directory.
fn load(path: &Path) -> Result<(String, Document), Vec<Diagnostic>> {
    match fs::read_to_string(path) {
        Err(error) => Err(vec![Diagnostic {
            code: "SG-IO-001".to_string(),
            path: path.display().to_string(),
            slot: None,
            value: None,
            message: error.to_string(),
        }]),
        Ok(source) => match selagraph::parser::parse_with_base(&source, path.parent()) {
            Ok(document) => Ok((source, document)),
            Err(diagnostics) => Err(diagnostics),
        },
    }
}

fn format_diagnostic(file: &Path, diagnostic: &Diagnostic) -> String {
    format!(
        "{}: {}: {}",
        file.display(),
        diagnostic.code,
        diagnostic.message
    )
}

fn print_errors(file: &Path, diagnostics: &[Diagnostic]) {
    for diagnostic in diagnostics {
        eprintln!("{}", format_diagnostic(file, diagnostic));
    }
}

/// Check documents against their loaded models and assertions:
/// `selagraph check <file...>`.
///
/// Every diagnostic is printed with its stable code; the exit status is 0 when
/// every document is clean and 1 when any diagnostic is reported.
fn run_check(args: &[String]) -> ExitCode {
    if args.is_empty() {
        return usage("selagraph check <file...>");
    }
    let mut failed = false;
    for argument in args {
        let path = Path::new(argument);
        match load(path) {
            Err(diagnostics) => {
                for diagnostic in &diagnostics {
                    println!("{}", format_diagnostic(path, diagnostic));
                }
                failed = true;
            }
            Ok((_, document)) => {
                if let Err(diagnostics) = selagraph::eval::evaluate(&document) {
                    for diagnostic in &diagnostics {
                        println!("{}", format_diagnostic(path, diagnostic));
                    }
                    failed = true;
                }
            }
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::from(0)
    }
}

/// Format documents in their canonical form: `selagraph fmt <file>` prints
/// the canonical text; `selagraph fmt --check <file...>` verifies it and exits
/// 1 when the formatted text differs.
fn run_fmt(args: &[String]) -> ExitCode {
    let mut check = false;
    let mut paths: Vec<PathBuf> = Vec::new();
    for argument in args {
        if argument == "--check" {
            check = true;
        } else if argument.starts_with("--") {
            return usage("selagraph fmt [--check] <file...>");
        } else {
            paths.push(PathBuf::from(argument));
        }
    }
    if paths.is_empty() {
        return usage("selagraph fmt [--check] <file...>");
    }
    if !check && paths.len() != 1 {
        return usage("selagraph fmt <file> (use --check to verify several)");
    }
    let mut failed = false;
    let files = if check {
        collect_documents(&paths, &mut failed)
    } else {
        paths
    };
    let mut stdout = std::io::stdout();
    for path in files {
        let source = match fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                failed = true;
                continue;
            }
        };
        match selagraph::fmt::format_with_base(&source, path.parent()) {
            Err(diagnostics) => {
                print_errors(&path, &diagnostics);
                failed = true;
            }
            Ok(formatted) => {
                if check {
                    if formatted != source {
                        println!("{}: not formatted", path.display());
                        failed = true;
                    }
                } else if let Err(error) = stdout.write_all(formatted.as_bytes()) {
                    eprintln!("selagraph fmt: {error}");
                    return ExitCode::from(1);
                }
            }
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::from(0)
    }
}

/// Collect the `.sel` documents of the paths, descending into directories.
fn collect_documents(paths: &[PathBuf], failed: &mut bool) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            collect_documents_in(path, &mut files, failed);
        } else {
            files.push(path.clone());
        }
    }
    files.sort();
    files
}

fn collect_documents_in(directory: &Path, out: &mut Vec<PathBuf>, failed: &mut bool) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("{}: {error}", directory.display());
            *failed = true;
            return;
        }
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_documents_in(&path, out, failed);
        } else if path.extension().is_some_and(|extension| extension == "sel") {
            out.push(path);
        }
    }
}

/// Evaluate a document and print its evaluated graph JSON:
/// `selagraph evaluate <file>`.
fn run_evaluate(args: &[String]) -> ExitCode {
    if args.len() != 1 {
        return usage("selagraph evaluate <file>");
    }
    let path = Path::new(&args[0]);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => {
            println!("{}", selagraph::projections::to_json(&evaluated));
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            ExitCode::from(1)
        }
    }
}

/// Materialize a document through a projection target:
/// `selagraph materialize <file> --to <target>` (or `<file> <target>`).
fn run_materialize(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph materialize <file> --to <target>";
    let mut file: Option<String> = None;
    let mut target: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--to" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            target = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--to=") {
            target = Some(value.to_string());
            index += 1;
        } else if argument.starts_with("--") {
            return usage(USAGE);
        } else if file.is_none() {
            file = Some(argument.to_string());
            index += 1;
        } else if target.is_none() {
            target = Some(argument.to_string());
            index += 1;
        } else {
            return usage(USAGE);
        }
    }
    let (Some(file), Some(target)) = (file, target) else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    match selagraph::projections::project(&evaluated, &target) {
        Ok(bytes) => {
            let mut stdout = std::io::stdout();
            if let Err(error) = stdout.write_all(&bytes) {
                eprintln!("selagraph materialize: {error}");
                return ExitCode::from(1);
            }
            if !bytes.ends_with(b"\n") {
                let _ = stdout.write_all(b"\n");
            }
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            ExitCode::from(1)
        }
    }
}

/// Render a document to a target: `selagraph render <file> --target <target>
/// [--out <dir>]`.
///
/// The target names a projection of the engine (Extension 3). The rendered
/// bytes go to stdout, or into `<dir>/<file stem>.<target extension>` where
/// `--out` names a directory. Where the target is lossy, every loss is
/// reported on standard error as `loss: <path>: <reason>`.
fn run_render(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph render <file> --target <target> [--out <dir>]";
    let mut file: Option<String> = None;
    let mut target: Option<String> = None;
    let mut out: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--target" || argument == "-t" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            target = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--target=") {
            target = Some(value.to_string());
            index += 1;
        } else if argument == "--out" || argument == "-o" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            out = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--out=") {
            out = Some(value.to_string());
            index += 1;
        } else if argument.starts_with("--") {
            return usage(USAGE);
        } else if file.is_none() {
            file = Some(argument.to_string());
            index += 1;
        } else {
            return usage(USAGE);
        }
    }
    let (Some(file), Some(target)) = (file, target) else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    let bytes = match selagraph::projections::project(&evaluated, &target) {
        Ok(bytes) => bytes,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    if let Ok(losses) = selagraph::projections::loss_report(&evaluated, &target) {
        for loss in &losses {
            eprintln!("loss: {}: {}", loss.path, loss.reason);
        }
    }
    let Some(directory) = out else {
        let mut stdout = std::io::stdout();
        if let Err(error) = stdout.write_all(&bytes) {
            eprintln!("selagraph render: {error}");
            return ExitCode::from(1);
        }
        if !bytes.ends_with(b"\n") {
            let _ = stdout.write_all(b"\n");
        }
        return ExitCode::from(0);
    };
    let directory = Path::new(&directory);
    if let Err(error) = fs::create_dir_all(directory) {
        eprintln!("{}: {error}", directory.display());
        return ExitCode::from(1);
    }
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("document");
    let output = directory.join(format!("{stem}.{}", target_extension(&target)));
    match fs::write(&output, &bytes) {
        Ok(()) => {
            println!("{}", output.display());
            ExitCode::from(0)
        }
        Err(error) => {
            eprintln!("{}: {error}", output.display());
            ExitCode::from(1)
        }
    }
}

/// The file extension of a rendered target.
fn target_extension(target: &str) -> &str {
    match target {
        "yaml" => "yml",
        "text" => "txt",
        other => other,
    }
}

/// Run the language server over stdin and stdout (Selagraph G5, *The language
/// server*).
///
/// The server speaks the Language Server Protocol over the standard streams:
/// `initialize` (the capabilities the engine serves: full document sync,
/// diagnostics and formatting), `textDocument/didOpen` and `didChange`
/// (publish the diagnostics of the engine), `textDocument/didClose`,
/// `textDocument/formatting` (the canonical form of the engine), `shutdown`
/// and `exit`.
fn run_lsp() -> ExitCode {
    let mut documents: BTreeMap<String, String> = BTreeMap::new();
    let stdin = std::io::stdin();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();
    while let Some(message) = read_lsp_message(&mut reader) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&message) else {
            continue;
        };
        let method = value
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let id = value.get("id").cloned();
        match method {
            "initialize" => {
                lsp_respond(
                    &mut writer,
                    id,
                    serde_json::json!({
                        "capabilities": {
                            "textDocumentSync": 1,
                            "documentFormattingProvider": true
                        }
                    }),
                );
            }
            "initialized" => {}
            "textDocument/didOpen" => {
                if let (Some(uri), Some(text)) = (
                    value
                        .pointer("/params/textDocument/uri")
                        .and_then(serde_json::Value::as_str),
                    value
                        .pointer("/params/textDocument/text")
                        .and_then(serde_json::Value::as_str),
                ) {
                    documents.insert(uri.to_string(), text.to_string());
                    lsp_publish(&mut writer, uri, text);
                }
            }
            "textDocument/didChange" => {
                if let Some(uri) = value
                    .pointer("/params/textDocument/uri")
                    .and_then(serde_json::Value::as_str)
                {
                    if let Some(text) = value
                        .pointer("/params/contentChanges/0/text")
                        .and_then(serde_json::Value::as_str)
                    {
                        documents.insert(uri.to_string(), text.to_string());
                        lsp_publish(&mut writer, uri, text);
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = value
                    .pointer("/params/textDocument/uri")
                    .and_then(serde_json::Value::as_str)
                {
                    documents.remove(uri);
                    lsp_publish(&mut writer, uri, "");
                }
            }
            "textDocument/formatting" => {
                let text = value
                    .pointer("/params/textDocument/uri")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|uri| documents.get(uri))
                    .cloned();
                let edit = text.and_then(|text| lsp_format_edit(&text));
                lsp_respond(
                    &mut writer,
                    id,
                    match edit {
                        Some(edit) => serde_json::json!([edit]),
                        None => serde_json::Value::Null,
                    },
                );
            }
            "shutdown" => {
                lsp_respond(&mut writer, id, serde_json::Value::Null);
            }
            "exit" => return ExitCode::from(0),
            _ => {
                if let Some(id) = id {
                    let message = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32601, "message": "method not found"}
                    });
                    write_lsp_message(&mut writer, &message);
                }
            }
        }
    }
    ExitCode::from(0)
}

/// Read one LSP message: the `Content-Length` header, the blank line and the
/// body.
fn read_lsp_message(reader: &mut impl BufRead) -> Option<String> {
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            return None;
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            length = value.trim().parse().ok();
        }
    }
    let length = length?;
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

fn write_lsp_message(writer: &mut impl Write, value: &serde_json::Value) {
    let text = value.to_string();
    let _ = write!(writer, "Content-Length: {}\r\n\r\n{text}", text.len());
    let _ = writer.flush();
}

fn lsp_respond(writer: &mut impl Write, id: Option<serde_json::Value>, result: serde_json::Value) {
    let Some(id) = id else {
        return;
    };
    let message = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result});
    write_lsp_message(writer, &message);
}

/// Publish the engine's diagnostics of a document under `uri`.
fn lsp_publish(writer: &mut impl Write, uri: &str, text: &str) {
    let message = serde_json::json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {"uri": uri, "diagnostics": lsp_diagnostics(uri, text)}
    });
    write_lsp_message(writer, &message);
}

fn lsp_diagnostics(uri: &str, text: &str) -> Vec<serde_json::Value> {
    let base = lsp_path(uri);
    let base = base.as_deref().and_then(Path::parent);
    let options = selagraph::parser::ParseOptions {
        base,
        ..selagraph::parser::ParseOptions::default()
    };
    let diagnostics = match selagraph::parser::parse_recovering(text, &options) {
        Ok(output) => output.diagnostics,
        Err(diagnostics) => diagnostics,
    };
    let range = lsp_document_range(text);
    diagnostics
        .iter()
        .map(|diagnostic| {
            serde_json::json!({
                "range": range,
                "severity": 1,
                "code": diagnostic.code,
                "source": "selagraph",
                "message": diagnostic.message
            })
        })
        .collect()
}

/// The formatting edit of a document: the canonical form of the engine
/// replaces the whole document.
fn lsp_format_edit(text: &str) -> Option<serde_json::Value> {
    let formatted = selagraph::fmt::format(text).ok()?;
    Some(serde_json::json!({
        "range": lsp_document_range(text),
        "newText": formatted
    }))
}

/// The range of the whole document in LSP coordinates.
fn lsp_document_range(text: &str) -> serde_json::Value {
    let lines = text.lines().count();
    let last_line = lines.saturating_sub(1);
    let last_character = text
        .lines()
        .last()
        .map(|line| line.chars().count())
        .unwrap_or(0);
    serde_json::json!({
        "start": {"line": 0, "character": 0},
        "end": {"line": last_line, "character": last_character}
    })
}

/// The filesystem path of a `file://` document URI, where it names one.
fn lsp_path(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    (!path.is_empty() && !path.starts_with("untitled:")).then(|| PathBuf::from(path))
}

/// Run the conformance suite: `selagraph test --conformance <dir>`.
///
/// Every failing case is reported with its identifier and clause, followed by
/// the summary `N failed, M passed` (Selagraph R8). The exit status is 0 when
/// every case passes, 1 when one fails, and 2 when the directory is missing.
fn run_test(args: &[String]) -> ExitCode {
    let mut directory: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--conformance" {
            let Some(value) = args.get(index + 1) else {
                return usage("selagraph test --conformance <dir>");
            };
            directory = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--conformance=") {
            directory = Some(value.to_string());
            index += 1;
        } else {
            return usage("selagraph test --conformance <dir>");
        }
    }
    let Some(directory) = directory else {
        return usage("selagraph test --conformance <dir>");
    };
    let path = Path::new(&directory);
    if !path.is_dir() {
        eprintln!("selagraph test: no conformance directory at `{directory}`");
        return usage("selagraph test --conformance <dir>");
    }
    match selagraph::conformance::run_suite(path) {
        Ok(report) => {
            for failure in &report.failures {
                println!("FAIL {} ({})", failure.id, failure.clause);
                println!("     {}", failure.message);
            }
            println!("{} failed, {} passed", report.failed, report.passed);
            if report.failed == 0 {
                ExitCode::from(0)
            } else {
                ExitCode::from(1)
            }
        }
        Err(message) => {
            eprintln!("selagraph test: {message}");
            ExitCode::from(1)
        }
    }
}

fn usage(message: &str) -> ExitCode {
    eprintln!("usage: {message}");
    ExitCode::from(2)
}

fn not_implemented(verb: &str, reason: &str) -> ExitCode {
    eprintln!("selagraph {verb}: not implemented yet — {reason}");
    ExitCode::from(2)
}

fn print_help() {
    println!(
        "selagraph {} — the Selagraph engine",
        env!("CARGO_PKG_VERSION")
    );
    println!();
    println!("Usage: selagraph <verb> [args]");
    println!();
    println!("Verbs:");
    println!("  check <file...>              validate documents against their loaded models");
    println!(
        "  fmt [--check] <file...>      write a document in its canonical form (--check to verify)"
    );
    println!("  evaluate <file>              evaluate a document and print its graph");
    println!("  materialize <file> --to <target>  project a document through a model's mappings");
    println!("  render <file> --target <t> [--out <dir>]  render a document to a target");
    println!("  test --conformance <dir>     run the conformance suite");
    println!("  lsp                          run the language server over stdin and stdout");
    println!();
    println!("Specification: https://www.selagraph.org/docs/");
}

#[cfg(test)]
mod tests {
    use super::VERBS;

    #[test]
    fn every_verb_is_named_once() {
        let mut sorted = VERBS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), VERBS.len());
    }
}

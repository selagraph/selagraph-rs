//! The `selagraph` command line.
//!
//! The verbs are the toolchain of Selagraph G5, *The toolchain*: `parse`,
//! `check`, `fmt`, `evaluate`, `materialize`, `project`, `render`, `convert`,
//! `matrix`, `round-trip`, `lock`, `test` and `lsp`, the conformance and
//! trust verbs `a11y`, `l10n` and `provenance`, and the authoring and
//! integration verbs `new`, `repl`, `explain`, `mcp`, `completions` and
//! `help`. Each reads the same sealed grammar artifact and the same model
//! registry as every other runtime of the engine — the engine is written once
//! in Rust and the command line is one more consumer of it. A global `--root
//! <dir>` option confines the paths the document verbs read (and the paths a
//! document declares) to the named roots. `test` runs the conformance suite of
//! Selagraph R8; `check`, `fmt`, `evaluate`, `materialize`, `render` and `convert` are
//! the document verbs; `lock` resolves model imports and writes the lockfile;
//! `lsp` is the language server over stdin and stdout; `mcp` is the Model
//! Context Protocol server; `repl` evaluates expressions interactively;
//! `explain` prints the steps of an evaluation; `new` scaffolds a project;
//! `completions` prints a shell completion script; `help` prints a verb's
//! usage. `diff` and `merge` compute the semantic diff and the three-way
//! merge of documents, and `review` lists their review annotations (Extension
//! 10).
//!
//! `check` also speaks `--format json` (one diagnostic JSON object per line)
//! and `--format sarif` (a SARIF 2.1.0 document), watches with `--watch`, and
//! `fmt` prints a unified diff with `--diff`. The document verbs accept
//! `--locale <tag>` to localize diagnostic messages in a shipped message
//! catalogue (`en`, `ja`, `fr`); without it a document's own `locale` selects
//! the catalogue, and `code`, `path`, `slot`, `value` and `span` stay
//! locale-neutral (Extension 3, *Localization*).

#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

mod change;
mod completions;
mod confinement;
mod diff;
mod explain;
mod lsp;
mod mcp;
mod output;
mod registry_cli;
mod repl;

use selagraph::core::{Diagnostic, Document, Span};

/// The verbs of the toolchain.
pub(crate) const VERBS: &[&str] = &[
    "parse",
    "check",
    "fmt",
    "diff",
    "merge",
    "review",
    "protect",
    "verify-chain",
    "evaluate",
    "materialize",
    "project",
    "render",
    "convert",
    "matrix",
    "round-trip",
    "lock",
    "test",
    "lsp",
    "mcp",
    "repl",
    "explain",
    "new",
    "completions",
    "import",
    "export",
    "profile",
    "evaluator",
    "a11y",
    "l10n",
    "provenance",
    "registry",
    "help",
];

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    // The global registry options (`--registry`, `--registry-url`,
    // `--registry-cache`, `--offline`) apply to every verb and override the
    // environment for the whole process.
    let raw_args = match registry_cli::extract(&raw_args) {
        Ok((options, rest)) => {
            registry_cli::install(&options);
            rest
        }
        Err(error) => {
            eprintln!("selagraph: {error}");
            return ExitCode::from(2);
        }
    };
    // The global `--root <dir>` confinement option applies to every verb
    // except `mcp`, `lsp` and `evaluator`, which parse their own `--root`.
    let manages_roots = raw_args
        .first()
        .is_some_and(|verb| matches!(verb.as_str(), "mcp" | "lsp" | "evaluator"));
    let args: Vec<String> = if manages_roots {
        raw_args
    } else {
        match confinement::extract_roots(&raw_args) {
            Ok((roots, rest)) => {
                confinement::install(roots);
                rest
            }
            Err(error) => {
                eprintln!("selagraph: {error}");
                return ExitCode::from(2);
            }
        }
    };
    if let Some(verb) = args.first().map(String::as_str) {
        if VERBS.contains(&verb)
            && args
                .get(1)
                .is_some_and(|arg| arg == "--help" || arg == "-h")
        {
            return print_verb_help(verb);
        }
    }
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("selagraph {}", env!("CARGO_PKG_VERSION"));
            ExitCode::from(0)
        }
        Some("--abi-version") => {
            println!("{}", selagraph::ABI_VERSION);
            ExitCode::from(0)
        }
        Some("--help") | Some("-h") | None => {
            print_help();
            ExitCode::from(0)
        }
        Some("help") => run_help(&args[1..]),
        Some("test") => run_test(&args[1..]),
        Some("parse") => run_parse(&args[1..]),
        Some("check") => run_check(&args[1..]),
        Some("fmt") => run_fmt(&args[1..]),
        Some("diff") => change::run_diff(&args[1..]),
        Some("merge") => change::run_merge(&args[1..]),
        Some("review") => change::run_review(&args[1..]),
        Some("protect") => run_protect(&args[1..]),
        Some("verify-chain") => run_verify_chain(&args[1..]),
        Some("evaluate") => run_evaluate(&args[1..]),
        Some("materialize") => run_materialize(&args[1..]),
        Some("project") => run_project(&args[1..]),
        Some("render") => run_render(&args[1..]),
        Some("convert") => run_convert(&args[1..]),
        Some("matrix") => run_matrix(&args[1..]),
        Some("round-trip") => run_round_trip(&args[1..]),
        Some("lock") => run_lock(&args[1..]),
        Some("lsp") => lsp::run(&args[1..]),
        Some("mcp") => mcp::run(&args[1..]),
        Some("repl") => repl::run(&args[1..]),
        Some("explain") => explain::run(&args[1..]),
        Some("new") => run_new(&args[1..]),
        Some("completions") => completions::run(&args[1..]),
        Some("import") => run_import(&args[1..]),
        Some("export") => run_export(&args[1..]),
        Some("profile") => run_profile(&args[1..]),
        Some("evaluator") => run_evaluator(&args[1..]),
        Some("a11y") => run_a11y(&args[1..]),
        Some("l10n") => run_l10n(&args[1..]),
        Some("provenance") => run_provenance(&args[1..]),
        Some("registry") => registry_cli::run(&args[1..]),
        _ => {
            print_help();
            ExitCode::from(0)
        }
    }
}

/// Read a document through the surface its file extension names (Extension 2,
/// *Document surfaces*): a file with the extension of a document surface
/// (AsciiDoc, Markdown, reStructuredText or CHAM) is converted to the native
/// syntax before it is parsed.
fn read_through_surface(path: &Path, source: &str) -> Result<String, Vec<Diagnostic>> {
    let surface = match selagraph::interop::Surface::from_path(path) {
        Some(surface)
            if surface != selagraph::interop::Surface::Sel
                && surface != selagraph::interop::Surface::PandocJson =>
        {
            surface
        }
        _ => return Ok(source.to_string()),
    };
    selagraph::interop::convert_with_base(
        source,
        surface,
        selagraph::interop::Surface::Sel,
        path.parent(),
    )
    .map(|converted| converted.text)
}

/// Read and parse a document, resolving its model imports relative to its
/// directory.
fn load(path: &Path) -> Result<(String, Document), Vec<Diagnostic>> {
    if let Err(diagnostic) = confinement::check_path(path, "file") {
        return Err(vec![diagnostic]);
    }
    let base = path.parent().filter(|base| !base.as_os_str().is_empty());
    if let Some(base) = base {
        if let Err(diagnostic) = confinement::check_path(base, "base") {
            return Err(vec![diagnostic]);
        }
    }
    match fs::read_to_string(path) {
        Err(error) => Err(vec![io_diagnostic(path, &error)]),
        Ok(source) => {
            if let Err(diagnostic) = confinement::check_references(&source, base) {
                return Err(vec![diagnostic]);
            }
            let source = read_through_surface(path, &source)?;
            if let Err(diagnostic) = confinement::check_references(&source, base) {
                return Err(vec![diagnostic]);
            }
            match selagraph::parser::parse_with_base(&source, path.parent()) {
                Ok(document) => Ok((source, document)),
                Err(diagnostics) => Err(diagnostics),
            }
        }
    }
}

/// The `SG-IO-001` diagnostic of a file that cannot be read.
fn io_diagnostic(path: &Path, error: &std::io::Error) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-IO-001".to_string(),
        path: path.display().to_string(),
        slot: None,
        value: None,
        message: error.to_string(),
        span: None,
    }
}

/// The locale diagnostics are reported in: the explicit `--locale` option,
/// else the locale of the document, else `en` (Extension 3, *Localization*).
fn diagnostic_locale(explicit: Option<&str>, document: Option<&Document>) -> String {
    if let Some(locale) = explicit {
        return locale.to_string();
    }
    match document {
        Some(document) => selagraph::parser::document_locale(&document.root),
        None => "en".to_string(),
    }
}

/// A `--locale <tag>` or `--locale=<tag>` option at `args[index]`: the tag and
/// the number of arguments it consumes, or `Err(())` where `--locale` has no
/// value.
fn locale_option(args: &[String], index: usize) -> Result<Option<(String, usize)>, ()> {
    let Some(argument) = args.get(index) else {
        return Ok(None);
    };
    if argument == "--locale" {
        return match args.get(index + 1) {
            Some(tag) => Ok(Some((tag.clone(), 2))),
            None => Err(()),
        };
    }
    Ok(argument
        .strip_prefix("--locale=")
        .map(|tag| (tag.to_string(), 1)))
}

/// The security options of a document verb: the materialization view, the
/// holder, its capabilities and keys, and the evaluation instant (Extension 7).
#[derive(Clone, Default)]
struct SecurityCli {
    view: Option<selagraph::security::View>,
    options: selagraph::security::SecurityOptions,
    explicit: bool,
}

/// A long flag name and the constructor of the security option it sets.
type SecurityFlagSpec = (&'static str, fn(String) -> SecurityFlag);

enum SecurityFlag {
    View(String),
    Holder(String),
    Capability(String),
    Key(String),
    Now(String),
}

/// A security option at `args[index]`: `--view`, `--holder`, `--capability
/// <role=holder>`, `--key <name=material>` or `--now <instant>`, with either a
/// separate value or `=value`. `None` when the argument is not one of them.
fn parse_security_flag(args: &[String], index: usize) -> Option<Result<(SecurityFlag, usize), ()>> {
    let argument = args.get(index)?.as_str();
    let options: [SecurityFlagSpec; 5] = [
        ("--view", SecurityFlag::View),
        ("--holder", SecurityFlag::Holder),
        ("--capability", SecurityFlag::Capability),
        ("--key", SecurityFlag::Key),
        ("--now", SecurityFlag::Now),
    ];
    for (flag, make) in options {
        if argument == flag {
            return Some(match args.get(index + 1) {
                Some(value) => Ok((make(value.clone()), 2)),
                None => Err(()),
            });
        }
        if let Some(value) = argument.strip_prefix(&format!("{flag}=")) {
            return Some(Ok((make(value.to_string()), 1)));
        }
    }
    None
}

fn apply_security_flag(cli: &mut SecurityCli, flag: SecurityFlag) -> Result<(), String> {
    cli.explicit = true;
    match flag {
        SecurityFlag::View(name) => match selagraph::security::View::parse(&name) {
            Some(view) => {
                cli.view = Some(view);
                Ok(())
            }
            None => Err(format!(
                "unknown view `{name}` (expected full, protected or sanitized)"
            )),
        },
        SecurityFlag::Holder(name) => {
            cli.options.holder = Some(name);
            Ok(())
        }
        SecurityFlag::Capability(spec) => {
            let (role, holder) = spec
                .split_once('=')
                .ok_or_else(|| format!("`--capability {spec}` needs <role>=<holder>"))?;
            cli.options
                .capabilities
                .entry(role.to_string())
                .or_default()
                .push(holder.to_string());
            Ok(())
        }
        SecurityFlag::Key(spec) => {
            let (name, material) = spec
                .split_once('=')
                .ok_or_else(|| format!("`--key {spec}` needs <name>=<material>"))?;
            cli.options
                .keys
                .insert(name.to_string(), material.to_string());
            Ok(())
        }
        SecurityFlag::Now(instant) => {
            cli.options.now = Some(instant);
            Ok(())
        }
    }
}

/// Apply the security view the command line names, when it names one.
fn apply_security_view(
    document: &Document,
    cli: &SecurityCli,
) -> Result<Document, Vec<Diagnostic>> {
    if !cli.explicit {
        return Ok(document.clone());
    }
    let view = cli.view.unwrap_or(selagraph::security::View::Protected);
    selagraph::security::materialize_view(document, view, &cli.options)
}

/// Format one diagnostic: the location header, the source line and a caret
/// underline over the span of the offending text. A diagnostic without a
/// span, or a source that cannot be read, renders the bare header.
fn format_diagnostic(file: &Path, source: Option<&str>, diagnostic: &Diagnostic) -> String {
    let (Some(source), Some(span)) = (source, diagnostic.span) else {
        return format!(
            "{}: {}: {}",
            file.display(),
            diagnostic.code,
            diagnostic.message
        );
    };
    let header = format!(
        "{}:{}:{}: {}: {}",
        file.display(),
        span.line,
        span.column,
        diagnostic.code,
        diagnostic.message
    );
    let Some((line_start, line_end)) = line_bounds(source, span.line) else {
        return header;
    };
    let line_text = &source[line_start..line_end];
    let (start_char, length) = underline_range(source, line_start, line_end, span);
    let prefix: String = line_text
        .chars()
        .take(start_char)
        .map(|character| if character == '\t' { '\t' } else { ' ' })
        .collect();
    let carets = "^".repeat(length.max(1));
    let number = span.line.to_string();
    let gutter = " ".repeat(number.len());
    format!("{header}\n{gutter} |\n{number} | {line_text}\n{gutter} | {prefix}{carets}")
}

/// The byte range of the zero-based line `line - 1` of `source`, without its
/// line ending.
fn line_bounds(source: &str, line: usize) -> Option<(usize, usize)> {
    let mut start = 0usize;
    for (index, chunk) in source.split_inclusive('\n').enumerate() {
        let end = start + chunk.trim_end_matches(['\n', '\r']).len();
        if index + 1 == line {
            return Some((start, end));
        }
        start += chunk.len();
    }
    if line == source.lines().count() + 1 && start == source.len() {
        return Some((start, start));
    }
    None
}

/// The character column of the span start and the character width of the
/// span on its line, clamped to the line.
fn underline_range(source: &str, line_start: usize, line_end: usize, span: Span) -> (usize, usize) {
    if span.start >= line_start && span.end <= line_end + 1 {
        let start = span.start.min(line_end).max(line_start);
        let end = span.end.min(line_end).max(start);
        let start_char = source[line_start..start].chars().count();
        let end_char = source[line_start..end].chars().count();
        return (start_char, end_char.saturating_sub(start_char).max(1));
    }
    (span.column.saturating_sub(1), 1)
}

/// Print diagnostics on standard error in English (the catalogues' English
/// templates, with the engine's detail where a template carries it).
fn print_errors(file: &Path, diagnostics: &[Diagnostic]) {
    print_errors_in(file, diagnostics, "en");
}

/// Print diagnostics on standard error, their messages localized in `locale`.
fn print_errors_in(file: &Path, diagnostics: &[Diagnostic], locale: &str) {
    let source = fs::read_to_string(file).ok();
    for diagnostic in selagraph::locales::localize_all(locale, diagnostics) {
        eprintln!(
            "{}",
            format_diagnostic(file, source.as_deref(), &diagnostic)
        );
    }
}

/// The format of the diagnostics `selagraph check` prints.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckFormat {
    /// `file: code: message`, one per line.
    Text,
    /// One `{file, code, path, slot, value, message, span}` JSON object per
    /// line.
    Json,
    /// A SARIF 2.1.0 document.
    Sarif,
}

impl CheckFormat {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "text" => Some(CheckFormat::Text),
            "json" => Some(CheckFormat::Json),
            "sarif" => Some(CheckFormat::Sarif),
            _ => None,
        }
    }
}

/// Check documents against their loaded models and assertions:
/// `selagraph check [--format text|json|sarif] [--locale <tag>] [--watch] <file...>`.
///
/// Every diagnostic is printed with its stable code; the exit status is 0 when
/// every document is clean and 1 when any diagnostic is reported. `--format
/// json` prints one `{file, code, path, slot, value, message, span}` JSON
/// object per diagnostic line; `--format sarif` prints a SARIF 2.1.0 document.
/// `--locale <tag>` selects the message catalogue the `message` is localized
/// in (the document's own `locale` otherwise; `en` where it declares none),
/// keeping `code`, `path`, `slot`, `value` and `span` locale-neutral.
/// `--watch` re-checks the files (and the `.sel` documents of a directory)
/// whenever one changes, polling their modification times, until interrupted.
fn run_check(args: &[String]) -> ExitCode {
    const USAGE: &str =
        "selagraph check [--format text|json|sarif] [--locale <tag>] [--watch] <file...>";
    let mut format = CheckFormat::Text;
    let mut watch = false;
    let mut locale: Option<String> = None;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
        let argument = args[index].as_str();
        if argument == "--format" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            match CheckFormat::parse(value) {
                Some(parsed) => format = parsed,
                None => return usage(USAGE),
            }
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--format=") {
            match CheckFormat::parse(value) {
                Some(parsed) => format = parsed,
                None => return usage(USAGE),
            }
            index += 1;
        } else if argument == "--watch" {
            watch = true;
            index += 1;
        } else if argument.starts_with("--") {
            return usage(USAGE);
        } else {
            paths.push(PathBuf::from(argument));
            index += 1;
        }
    }
    if paths.is_empty() {
        return usage(USAGE);
    }
    if watch {
        return watch_files(&paths, || {
            check_once(&paths, format, locale.as_deref());
        });
    }
    if check_once(&paths, format, locale.as_deref()) {
        ExitCode::from(1)
    } else {
        ExitCode::from(0)
    }
}

/// Check every document of `paths` and print its diagnostics in `format`,
/// localized in `locale` or the document's locale; returns whether any
/// diagnostic was reported.
fn check_once(paths: &[PathBuf], format: CheckFormat, locale: Option<&str>) -> bool {
    let mut failed = false;
    let documents = collect_documents(paths, &mut failed);
    let mut sarif_results: Vec<serde_json::Value> = Vec::new();
    for path in &documents {
        let diagnostics = diagnostics_for(path, locale);
        if diagnostics.is_empty() {
            continue;
        }
        failed = true;
        let source = fs::read_to_string(path).ok();
        match format {
            CheckFormat::Text => {
                for diagnostic in &diagnostics {
                    println!("{}", format_diagnostic(path, source.as_deref(), diagnostic));
                }
            }
            CheckFormat::Json => {
                let file = path.display().to_string();
                for diagnostic in &diagnostics {
                    let object = output::diagnostic_json(&file, diagnostic);
                    if let Ok(text) = serde_json::to_string(&object) {
                        println!("{text}");
                    }
                }
            }
            CheckFormat::Sarif => {
                for diagnostic in &diagnostics {
                    sarif_results.push(sarif_result(path, source.as_deref(), diagnostic));
                }
            }
        }
    }
    if format == CheckFormat::Sarif {
        println!("{}", sarif_document(&sarif_results));
    }
    let _ = std::io::stdout().flush();
    failed
}

/// The diagnostics of one document: the diagnostics that stop it from loading,
/// else its static check diagnostics, else the diagnostics of evaluating it,
/// localized in `locale` (defaulting to the document's own locale).
fn diagnostics_for(path: &Path, locale: Option<&str>) -> Vec<Diagnostic> {
    if let Err(diagnostic) = confinement::check_path(path, "file") {
        return vec![diagnostic];
    }
    let base = path.parent().filter(|base| !base.as_os_str().is_empty());
    if let Some(base) = base {
        if let Err(diagnostic) = confinement::check_path(base, "base") {
            return vec![diagnostic];
        }
    }
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            let diagnostic = io_diagnostic(path, &error);
            return selagraph::locales::localize_all(locale.unwrap_or("en"), &[diagnostic]);
        }
    };
    if let Err(diagnostic) = confinement::check_references(&source, base) {
        return vec![diagnostic];
    }
    let source = match read_through_surface(path, &source) {
        Ok(source) => source,
        Err(diagnostics) => {
            return selagraph::locales::localize_all(locale.unwrap_or("en"), &diagnostics);
        }
    };
    if let Err(diagnostic) = confinement::check_references(&source, base) {
        return vec![diagnostic];
    }
    let options = selagraph::ParseOptions {
        base: path.parent(),
        ..selagraph::ParseOptions::default()
    };
    match selagraph::parser::parse_recovering(&source, &options) {
        Err(diagnostics) => selagraph::locales::localize_all(locale.unwrap_or("en"), &diagnostics),
        Ok(output) => {
            let effective = diagnostic_locale(locale, Some(&output.document));
            let mut diagnostics = output.diagnostics;
            if diagnostics.is_empty() {
                diagnostics = selagraph::check::check(&output.document);
            }
            if diagnostics.is_empty() {
                if let Err(evaluated) = selagraph::eval::evaluate(&output.document) {
                    diagnostics = evaluated;
                }
            }
            selagraph::locales::localize_all(&effective, &diagnostics)
        }
    }
}

/// One diagnostic as a SARIF 2.1.0 result: the code is the rule, the message
/// the text, the file the artifact and the line and column of the message its
/// region.
fn sarif_result(path: &Path, source: Option<&str>, diagnostic: &Diagnostic) -> serde_json::Value {
    let mut physical = serde_json::Map::new();
    physical.insert(
        "artifactLocation".to_string(),
        serde_json::json!({"uri": path.display().to_string()}),
    );
    let mut region = serde_json::Map::new();
    if let Some(span) = diagnostic.span {
        region.insert("startLine".to_string(), serde_json::json!(span.line));
        region.insert("startColumn".to_string(), serde_json::json!(span.column));
        if let Some(source) = source {
            let (end_line, end_column) = offset_line_column(source, span.end);
            region.insert("endLine".to_string(), serde_json::json!(end_line));
            region.insert("endColumn".to_string(), serde_json::json!(end_column));
        }
    } else if let Some(span) = output::diagnostic_span(&diagnostic.message) {
        if let Some(line) = span.get("line") {
            region.insert("startLine".to_string(), line.clone());
        }
        if let Some(column) = span.get("column") {
            region.insert("startColumn".to_string(), column.clone());
        }
    }
    if !region.is_empty() {
        physical.insert("region".to_string(), serde_json::Value::Object(region));
    }
    serde_json::json!({
        "ruleId": diagnostic.code,
        "level": "error",
        "message": {"text": diagnostic.message},
        "locations": [{"physicalLocation": serde_json::Value::Object(physical)}]
    })
}

/// The one-based line and character column of a byte offset of `source`.
fn offset_line_column(source: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(source.len());
    while offset > 0 && !source.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &source[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, column)
}

fn sarif_document(results: &[serde_json::Value]) -> String {
    let document = serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "selagraph",
                    "version": env!("CARGO_PKG_VERSION")
                }
            },
            "results": results
        }]
    });
    serde_json::to_string(&document).unwrap_or_else(|_| "{}".to_string())
}

/// The polling interval of `--watch`: 200 milliseconds, or the value of
/// `SELAGRAPH_WATCH_INTERVAL_MS` where set.
fn watch_interval() -> Duration {
    let millis = std::env::var("SELAGRAPH_WATCH_INTERVAL_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(200);
    Duration::from_millis(millis)
}

/// Run `cycle` now and again whenever the files under `paths` change,
/// polling their modification times until the process is interrupted.
fn watch_files<F: FnMut()>(paths: &[PathBuf], mut cycle: F) -> ExitCode {
    let mut previous = snapshot(paths);
    cycle();
    loop {
        std::thread::sleep(watch_interval());
        let current = snapshot(paths);
        if current != previous {
            previous = current;
            cycle();
        }
    }
}

/// The modification time of every file under `paths`, with the files of a
/// directory expanded recursively; a missing path maps to `None`.
fn snapshot(paths: &[PathBuf]) -> BTreeMap<PathBuf, Option<SystemTime>> {
    let mut snapshot = BTreeMap::new();
    for path in paths {
        snapshot_path(path, &mut snapshot);
    }
    snapshot
}

fn snapshot_path(path: &Path, out: &mut BTreeMap<PathBuf, Option<SystemTime>>) {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(_) => {
            out.insert(path.to_path_buf(), None);
            return;
        }
    };
    if metadata.is_dir() {
        if let Ok(entries) = fs::read_dir(path) {
            let mut children: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .collect();
            children.sort();
            for child in children {
                snapshot_path(&child, out);
            }
        }
    } else {
        out.insert(path.to_path_buf(), metadata.modified().ok());
    }
}

/// Format documents in their canonical form: `selagraph fmt <file>` prints
/// the canonical text; `selagraph fmt --check <file...>` verifies it and exits
/// 1 when the formatted text differs; `selagraph fmt --diff <file...>` prints
/// a unified diff between the source and the canonical form instead of the
/// whole text, and with `--check` exits 1 when it differs.
fn run_fmt(args: &[String]) -> ExitCode {
    let mut check = false;
    let mut print_diff = false;
    let mut paths: Vec<PathBuf> = Vec::new();
    for argument in args {
        if argument == "--check" {
            check = true;
        } else if argument == "--diff" {
            print_diff = true;
        } else if argument.starts_with("--") {
            return usage("selagraph fmt [--check] [--diff] <file...>");
        } else {
            paths.push(PathBuf::from(argument));
        }
    }
    if paths.is_empty() {
        return usage("selagraph fmt [--check] [--diff] <file...>");
    }
    if !check && !print_diff && paths.len() != 1 {
        return usage("selagraph fmt <file> (use --check to verify several)");
    }
    let mut failed = false;
    let files = if check || print_diff {
        collect_documents(&paths, &mut failed)
    } else {
        paths
    };
    let mut stdout = std::io::stdout();
    for path in files {
        if let Err(diagnostic) = confinement::check_path(&path, "file") {
            print_errors(&path, &[diagnostic]);
            failed = true;
            continue;
        }
        let source = match fs::read_to_string(&path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                failed = true;
                continue;
            }
        };
        let base = path.parent().filter(|base| !base.as_os_str().is_empty());
        if let Some(base) = base {
            if let Err(diagnostic) = confinement::check_path(base, "base") {
                print_errors(&path, &[diagnostic]);
                failed = true;
                continue;
            }
        }
        if let Err(diagnostic) = confinement::check_references(&source, base) {
            print_errors(&path, &[diagnostic]);
            failed = true;
            continue;
        }
        match selagraph::fmt::format_with_base(&source, path.parent()) {
            Err(diagnostics) => {
                print_errors(&path, &diagnostics);
                failed = true;
            }
            Ok(formatted) => {
                if print_diff {
                    let label = path.display().to_string();
                    let difference = diff::unified_diff(
                        &source,
                        &formatted,
                        &label,
                        &format!("{label} (canonical)"),
                        diff::CONTEXT,
                    );
                    if !difference.is_empty() {
                        if let Err(error) = stdout.write_all(difference.as_bytes()) {
                            eprintln!("selagraph fmt: {error}");
                            return ExitCode::from(1);
                        }
                        if check {
                            failed = true;
                        }
                    }
                } else if check {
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
    let _ = stdout.flush();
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
        if let Err(diagnostic) = confinement::check_path(path, "file") {
            print_errors(path, &[diagnostic]);
            *failed = true;
            continue;
        }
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
        if let Err(diagnostic) = confinement::check_path(&path, "file") {
            print_errors(&path, &[diagnostic]);
            *failed = true;
            continue;
        }
        if path.is_dir() {
            collect_documents_in(&path, out, failed);
        } else if path.extension().is_some_and(|extension| extension == "sel") {
            out.push(path);
        }
    }
}

/// Parse a document and print its model graph as JSON:
/// `selagraph parse [--locale <tag>] <file>`.
///
/// The graph is the model graph of Selagraph Core 0 as JSON (the shape the
/// C ABI's `selagraph_parse_json` and the projection target `json` write); a
/// document that does not parse prints its diagnostics — localized in
/// `--locale` or the document's locale — on standard error and exits 1.
fn run_parse(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph parse [--locale <tag>] <file>";
    let mut locale: Option<String> = None;
    let mut file: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
        let argument = args[index].as_str();
        if argument.starts_with("--") || file.is_some() {
            return usage(USAGE);
        }
        file = Some(argument.to_string());
        index += 1;
    }
    let Some(file) = file else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, locale.as_deref().unwrap_or("en"));
            return ExitCode::from(1);
        }
    };
    println!("{}", selagraph::projections::to_json(&document));
    ExitCode::from(0)
}

/// Evaluate a document and print its evaluated graph JSON:
/// `selagraph evaluate [--locale <tag>] <file>`.
fn run_evaluate(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph evaluate [--locale <tag>] <file>";
    let mut locale: Option<String> = None;
    let mut file: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
        let argument = args[index].as_str();
        if argument.starts_with("--") || file.is_some() {
            return usage(USAGE);
        }
        file = Some(argument.to_string());
        index += 1;
    }
    let Some(file) = file else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, locale.as_deref().unwrap_or("en"));
            return ExitCode::from(1);
        }
    };
    let effective = diagnostic_locale(locale.as_deref(), Some(&document));
    match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => {
            println!("{}", selagraph::projections::to_json(&evaluated));
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            ExitCode::from(1)
        }
    }
}

/// Materialize a document through a projection target:
/// `selagraph materialize [--locale <tag>] <file> --to <target>` (or
/// `<file> <target>`).
fn run_materialize(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph materialize [--locale <tag>] <file> --to <target>";
    let mut file: Option<String> = None;
    let mut target: Option<String> = None;
    let mut locale: Option<String> = None;
    let mut security = SecurityCli::default();
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
        if let Some(parsed) = parse_security_flag(args, index) {
            match parsed {
                Ok((flag, consumed)) => {
                    if let Err(error) = apply_security_flag(&mut security, flag) {
                        eprintln!("selagraph materialize: {error}");
                        return ExitCode::from(1);
                    }
                    index += consumed;
                    continue;
                }
                Err(()) => return usage(USAGE),
            }
        }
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
            print_errors_in(path, &diagnostics, locale.as_deref().unwrap_or("en"));
            return ExitCode::from(1);
        }
    };
    let effective = diagnostic_locale(locale.as_deref(), Some(&document));
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    let evaluated = match apply_security_view(&evaluated, &security) {
        Ok(viewed) => viewed,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    match selagraph::projections::project(&evaluated, &target) {
        Ok(bytes) => {
            if write_output_stdout(&bytes, "materialize").is_err() {
                return ExitCode::from(1);
            }
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            ExitCode::from(1)
        }
    }
}

/// Project a document to a target and print the output:
/// `selagraph project [--locale <tag>] <file> --target <target>` (or
/// `<file> <target>`).
///
/// The target names a projection of the engine (Extension 3), the same
/// targets `render` serves; the projected bytes go to standard output.
/// Write projected bytes to standard output: a text projection ends with a
/// newline; a binary projection (a target whose bytes are not UTF-8, such as
/// `epub`) is written exactly as the engine produced it — no newline is
/// appended, so the archive stays valid.
fn write_output_stdout(bytes: &[u8], verb: &str) -> Result<(), ()> {
    let mut stdout = std::io::stdout();
    if let Err(error) = stdout.write_all(bytes) {
        eprintln!("selagraph {verb}: {error}");
        return Err(());
    }
    if std::str::from_utf8(bytes).is_ok() && !bytes.ends_with(b"\n") {
        let _ = stdout.write_all(b"\n");
    }
    let _ = stdout.flush();
    Ok(())
}

fn run_project(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph project [--locale <tag>] [--root <dir>]... <file> --target <target> [--provenance <file>] [--sign-key <file>]";
    let mut file: Option<String> = None;
    let mut target: Option<String> = None;
    let mut locale: Option<String> = None;
    let mut provenance_out: Option<String> = None;
    let mut sign_key: Option<String> = None;
    let mut security = SecurityCli::default();
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
        if let Some(parsed) = parse_security_flag(args, index) {
            match parsed {
                Ok((flag, consumed)) => {
                    if let Err(error) = apply_security_flag(&mut security, flag) {
                        eprintln!("selagraph project: {error}");
                        return ExitCode::from(1);
                    }
                    index += consumed;
                    continue;
                }
                Err(()) => return usage(USAGE),
            }
        }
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
        } else if argument == "--provenance" || argument == "--manifest" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            provenance_out = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument
            .strip_prefix("--provenance=")
            .or_else(|| argument.strip_prefix("--manifest="))
        {
            provenance_out = Some(value.to_string());
            index += 1;
        } else if argument == "--sign-key" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            sign_key = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--sign-key=") {
            sign_key = Some(value.to_string());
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
            print_errors_in(path, &diagnostics, locale.as_deref().unwrap_or("en"));
            return ExitCode::from(1);
        }
    };
    let effective = diagnostic_locale(locale.as_deref(), Some(&document));
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    let evaluated = match apply_security_view(&evaluated, &security) {
        Ok(viewed) => viewed,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    match selagraph::projections::project(&evaluated, &target) {
        Ok(bytes) => {
            if let Some(provenance_out) = provenance_out {
                let mut options = selagraph::provenance::ProvenanceOptions::default()
                    .with_source_path(file.clone());
                if let Some(key_file) = &sign_key {
                    let key_path = Path::new(key_file);
                    if let Err(diagnostic) = confinement::check_path(key_path, "sign key") {
                        print_errors_in(path, &[diagnostic], &effective);
                        return ExitCode::from(1);
                    }
                    match fs::read_to_string(key_path) {
                        Ok(material) => options.signing_key = Some(material),
                        Err(error) => {
                            eprintln!("selagraph project: {key_file}: {error}");
                            return ExitCode::from(1);
                        }
                    }
                }
                let manifest = match selagraph::provenance::create_manifest(
                    &evaluated, &target, &bytes, &options,
                ) {
                    Ok(manifest) => manifest,
                    Err(error) => {
                        eprintln!("selagraph project: {error}");
                        return ExitCode::from(1);
                    }
                };
                let manifest_path = Path::new(&provenance_out);
                if let Err(diagnostic) = confinement::check_path(manifest_path, "manifest") {
                    print_errors_in(manifest_path, &[diagnostic], &effective);
                    return ExitCode::from(1);
                }
                if let Err(error) = fs::write(
                    manifest_path,
                    format!(
                        "{}\n",
                        serde_json::to_string_pretty(&manifest).unwrap_or_default()
                    ),
                ) {
                    eprintln!("selagraph project: {provenance_out}: {error}");
                    return ExitCode::from(1);
                }
            }
            if write_output_stdout(&bytes, "project").is_err() {
                return ExitCode::from(1);
            }
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            ExitCode::from(1)
        }
    }
}

/// Render a document to a target: `selagraph render [--locale <tag>] <file>
/// --target <target> [--out <dir>] [--watch] [--theme <theme>]
/// [--highlight] [--source-map] [--stream]`.
///
/// The target names a projection of the engine (Extension 3). The rendered
/// bytes go to stdout, or into `<dir>/<file stem>.<target extension>` where
/// `--out` names a directory. With `--source-map` (with `--out`), the source
/// map of the projection is written beside the output as
/// `<dir>/<file stem>.<target extension>.map.json`: the entries map the
/// rendered output positions back to the source nodes, paths and spans
/// (selagraph/selagraph#67). Where the target is lossy, every loss is
/// reported on standard error as `loss: <path>: <reason>`. With `--watch`, the
/// document is rendered again whenever it changes, polling its modification
/// time, until interrupted. With `--stream`, the projection is streamed: the
/// nodes of the graph are rendered and written in graph order as they are
/// produced (Core II, *Incremental and streaming evaluation*), rather than
/// after the whole projection is built; the bytes written are the bytes of the
/// batch projection.
///
/// For the `html` target, `--theme` selects the embedded stylesheet
/// (`default`, `light`, `dark`, `print`; `default` embeds none) and
/// `--highlight` turns on syntax highlighting of code blocks; both override
/// the document's `output { html { … } }` directive. `--locale <tag>`
/// selects the diagnostic message catalogue (the document's locale
/// otherwise).
fn run_render(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph render [--locale <tag>] <file> --target <target> [--out <dir>] [--watch] [--theme <default|light|dark|print>] [--highlight] [--source-map] [--stream]";
    let mut file: Option<String> = None;
    let mut target: Option<String> = None;
    let mut out: Option<String> = None;
    let mut watch = false;
    let mut theme: Option<String> = None;
    let mut highlight = false;
    let mut source_map = false;
    let mut stream = false;
    let mut locale: Option<String> = None;
    let mut security = SecurityCli::default();
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
        if let Some(parsed) = parse_security_flag(args, index) {
            match parsed {
                Ok((flag, consumed)) => {
                    if let Err(error) = apply_security_flag(&mut security, flag) {
                        eprintln!("selagraph render: {error}");
                        return ExitCode::from(1);
                    }
                    index += consumed;
                    continue;
                }
                Err(()) => return usage(USAGE),
            }
        }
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
        } else if argument == "--watch" {
            watch = true;
            index += 1;
        } else if argument == "--theme" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            theme = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--theme=") {
            theme = Some(value.to_string());
            index += 1;
        } else if argument == "--highlight" {
            highlight = true;
            index += 1;
        } else if argument == "--source-map" {
            source_map = true;
            index += 1;
        } else if argument == "--stream" {
            stream = true;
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
    let html_theme = match &theme {
        Some(name) => match selagraph::projections::Theme::from_name(name) {
            Some(theme) => theme,
            None => {
                eprintln!(
                    "selagraph render: unknown theme `{name}` (expected default, light, dark or print)"
                );
                return ExitCode::from(1);
            }
        },
        None => selagraph::projections::Theme::Default,
    };
    let options = selagraph::projections::ProjectOptions {
        html: selagraph::projections::HtmlOptions {
            theme: html_theme,
            highlight,
        },
    };
    let path = PathBuf::from(&file);
    let directory = out.as_deref().map(Path::new);
    if source_map && directory.is_none() {
        eprintln!("selagraph render: --source-map requires --out <dir>");
        return ExitCode::from(1);
    }
    if source_map && stream {
        eprintln!("selagraph render: --stream cannot be combined with --source-map");
        return ExitCode::from(1);
    }
    if watch {
        return watch_files(std::slice::from_ref(&path), || {
            let _ = render_one(
                &path,
                &target,
                directory,
                &options,
                locale.as_deref(),
                source_map,
                stream,
                &security,
            );
        });
    }
    render_one(
        &path,
        &target,
        directory,
        &options,
        locale.as_deref(),
        source_map,
        stream,
        &security,
    )
}

/// Render one document to `target` in stream mode: the nodes of the graph are
/// written to standard output, or to `<dir>/<file stem>.<target extension>`,
/// in graph order as the projection produces them. The bytes written are the
/// bytes of the batch projection (Core II, *Incremental and streaming
/// evaluation*).
fn render_stream(
    evaluated: &selagraph::core::Document,
    target: &str,
    out: Option<&Path>,
    options: &selagraph::projections::ProjectOptions,
    path: &Path,
    effective_locale: &str,
) -> ExitCode {
    let mut file: Option<(PathBuf, fs::File)> = None;
    if let Some(directory) = out {
        if let Err(error) = fs::create_dir_all(directory) {
            eprintln!("{}: {error}", directory.display());
            return ExitCode::from(1);
        }
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("document");
        let output = directory.join(format!("{stem}.{}", target_extension(target)));
        match fs::File::create(&output) {
            Ok(created) => file = Some((output, created)),
            Err(error) => {
                eprintln!("{}: {error}", output.display());
                return ExitCode::from(1);
            }
        }
    }
    let mut error: Option<std::io::Error> = None;
    let mut wrote = false;
    let mut ended_with_newline = false;
    let result = selagraph::projections::stream_projection(evaluated, target, options, |event| {
        if error.is_some() {
            return;
        }
        let chunk = event.chunk();
        if chunk.is_empty() {
            return;
        }
        wrote = true;
        ended_with_newline = chunk.ends_with('\n');
        let outcome = match &mut file {
            Some((_, file)) => file.write_all(chunk.as_bytes()).and_then(|()| file.flush()),
            None => {
                let mut stdout = std::io::stdout();
                stdout
                    .write_all(chunk.as_bytes())
                    .and_then(|()| stdout.flush())
            }
        };
        if let Err(write_error) = outcome {
            error = Some(write_error);
        }
    });
    if let Err(diagnostics) = result {
        print_errors_in(path, &diagnostics, effective_locale);
        return ExitCode::from(1);
    }
    if let Some(error) = error {
        eprintln!("selagraph render: {error}");
        return ExitCode::from(1);
    }
    if let Some((output, _)) = &file {
        println!("{}", output.display());
        let _ = std::io::stdout().flush();
    } else if wrote && !ended_with_newline {
        let mut stdout = std::io::stdout();
        let _ = stdout.write_all(b"\n");
        let _ = stdout.flush();
    }
    ExitCode::from(0)
}

/// Render one document to `target`, to stdout or into `out`; diagnostics are
/// localized in `locale` or the document's own locale. With `source_map`, the
/// projection's source map is written beside the output file as
/// `<stem>.<extension>.map.json`.
#[allow(clippy::too_many_arguments)]
fn render_one(
    path: &Path,
    target: &str,
    out: Option<&Path>,
    options: &selagraph::projections::ProjectOptions,
    locale: Option<&str>,
    source_map: bool,
    stream: bool,
    security: &SecurityCli,
) -> ExitCode {
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, locale.unwrap_or("en"));
            return ExitCode::from(1);
        }
    };
    let effective = diagnostic_locale(locale, Some(&document));
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    let evaluated = match apply_security_view(&evaluated, security) {
        Ok(viewed) => viewed,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    if stream {
        if let Ok(losses) = selagraph::projections::loss_report(&evaluated, target) {
            for loss in &losses {
                eprintln!("loss: {}: {}", loss.path, loss.reason);
            }
        }
        return render_stream(&evaluated, target, out, options, path, &effective);
    }
    let (bytes, map) = if source_map {
        match selagraph::projections::project_with_options_and_map(&evaluated, target, options) {
            Ok((bytes, map)) => (bytes, Some(map)),
            Err(diagnostics) => {
                print_errors_in(path, &diagnostics, &effective);
                return ExitCode::from(1);
            }
        }
    } else {
        match selagraph::projections::project_with_options(&evaluated, target, options) {
            Ok(bytes) => (bytes, None),
            Err(diagnostics) => {
                print_errors_in(path, &diagnostics, &effective);
                return ExitCode::from(1);
            }
        }
    };
    if let Ok(losses) = selagraph::projections::loss_report(&evaluated, target) {
        for loss in &losses {
            eprintln!("loss: {}: {}", loss.path, loss.reason);
        }
    }
    let Some(directory) = out else {
        if write_output_stdout(&bytes, "render").is_err() {
            return ExitCode::from(1);
        }
        return ExitCode::from(0);
    };
    if let Err(error) = fs::create_dir_all(directory) {
        eprintln!("{}: {error}", directory.display());
        return ExitCode::from(1);
    }
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("document");
    let output = directory.join(format!("{stem}.{}", target_extension(target)));
    match fs::write(&output, &bytes) {
        Ok(()) => {
            println!("{}", output.display());
            if let Some(map) = &map {
                let map_path =
                    directory.join(format!("{stem}.{}.map.json", target_extension(target)));
                let text = format!("{}\n", map.to_json_pretty());
                if let Err(error) = fs::write(&map_path, text) {
                    eprintln!("{}: {error}", map_path.display());
                    return ExitCode::from(1);
                }
                println!("{}", map_path.display());
            }
            let _ = std::io::stdout().flush();
            ExitCode::from(0)
        }
        Err(error) => {
            eprintln!("{}: {error}", output.display());
            ExitCode::from(1)
        }
    }
}

/// Convert a document between surfaces (Selagraph Extension 2, *Document
/// surfaces*):
/// `selagraph convert <file> [--from <surface>] [--to <surface>] [--out <file>] [--round-trip]`.
///
/// `--from asciidoc|markdown|rst|cham|pandoc-json` imports the surface into a
/// Selagraph document (the default `--to sel`): its sections and blocks are
/// typed with the ISO document model where the mappings fit. Without `--from`
/// the surface is the one the file extension names. `--from sel
/// --to asciidoc|markdown|rst|cham` projects the model graph back to the
/// surface. The converted text goes to standard output, or to `--out`; the
/// loss report of the conversion prints on standard error as
/// `loss: <path>: <reason>`.
/// With `--round-trip` (with `--from sel`), the projected text is read back
/// and the graphs compared: every difference prints as `difference: <path>`.
fn run_convert(args: &[String]) -> ExitCode {
    const USAGE: &str =
        "selagraph convert <file> [--from <surface>] [--to <surface>] [--out <file>] [--round-trip]";
    let mut file: Option<String> = None;
    let mut from: Option<String> = None;
    let mut to: Option<String> = None;
    let mut out: Option<String> = None;
    let mut check_round_trip = false;
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--from" || argument == "-f" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            from = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--from=") {
            from = Some(value.to_string());
            index += 1;
        } else if argument == "--to" || argument == "-t" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            to = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--to=") {
            to = Some(value.to_string());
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
        } else if argument == "--round-trip" {
            check_round_trip = true;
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
    let Some(file) = file else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    if let Err(diagnostic) = confinement::check_path(path, "file") {
        print_errors(path, &[diagnostic]);
        return ExitCode::from(1);
    }
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            // An `.iirds` package is a binary ZIP container; read it as the
            // iiRDS container when the surface is iiRDS.
            let container_surface = from
                .as_deref()
                .and_then(selagraph::interop::Surface::parse_name)
                .unwrap_or(selagraph::interop::Surface::Iirds);
            let is_iirds_path = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("iirds"));
            if container_surface == selagraph::interop::Surface::Iirds && is_iirds_path {
                let bytes = match fs::read(path) {
                    Ok(bytes) => bytes,
                    Err(read_error) => {
                        eprintln!("{}: {read_error}", path.display());
                        return ExitCode::from(1);
                    }
                };
                let to_surface = match to
                    .as_deref()
                    .and_then(selagraph::interop::Surface::parse_name)
                {
                    Some(surface) => surface,
                    None => selagraph::interop::Surface::Sel,
                };
                let doc = match selagraph::interop::iirds::parse_container(&bytes) {
                    Ok(doc) => doc,
                    Err(message) => {
                        eprintln!("selagraph convert: {message}");
                        return ExitCode::from(1);
                    }
                };
                let (text, mut losses) = selagraph::interop::ast::render_sel(&doc);
                if to_surface == selagraph::interop::Surface::Sel {
                    for loss in &losses {
                        eprintln!("loss: {}: {}", loss.path, loss.reason);
                    }
                    return write_converted(&text, out.as_deref());
                }
                let base = path.parent();
                match selagraph::interop::convert_with_base(
                    &text,
                    selagraph::interop::Surface::Sel,
                    to_surface,
                    base,
                ) {
                    Ok(output) => {
                        losses.extend(output.losses);
                        for loss in &losses {
                            eprintln!("loss: {}: {}", loss.path, loss.reason);
                        }
                        return write_converted(&output.text, out.as_deref());
                    }
                    Err(diagnostics) => {
                        print_errors(path, &diagnostics);
                        return ExitCode::from(1);
                    }
                }
            }
            eprintln!("{}: {error}", path.display());
            return ExitCode::from(1);
        }
    };
    let from_surface = match from {
        Some(from_name) => match selagraph::interop::Surface::parse_name(&from_name) {
            Some(surface) => surface,
            None => {
                eprintln!(
                    "selagraph convert: unknown surface `{from_name}` (expected {})",
                    selagraph::interop::Surface::names()
                );
                return ExitCode::from(1);
            }
        },
        None => match selagraph::interop::Surface::detect(path, &source) {
            Some(surface) => surface,
            None => {
                eprintln!(
                    "selagraph convert: the surface of `{file}` is not named by its extension; pass --from"
                );
                return ExitCode::from(1);
            }
        },
    };
    let to_surface = match &to {
        Some(name) => match selagraph::interop::Surface::parse_name(name) {
            Some(surface) => surface,
            None => {
                eprintln!(
                    "selagraph convert: unknown surface `{name}` (expected {})",
                    selagraph::interop::Surface::names()
                );
                return ExitCode::from(1);
            }
        },
        None => selagraph::interop::Surface::Sel,
    };
    let base = path.parent();
    if let Err(diagnostic) = confinement::check_references(&source, base) {
        print_errors(path, &[diagnostic]);
        return ExitCode::from(1);
    }
    if check_round_trip {
        if from_surface != selagraph::interop::Surface::Sel || !to_surface.has_projection() {
            return usage(USAGE);
        }
        let (document, diagnostics) = match selagraph::interop::read_sel(&source, base) {
            Ok(read) => read,
            Err(diagnostics) => {
                print_errors(path, &diagnostics);
                return ExitCode::from(1);
            }
        };
        for diagnostic in &diagnostics {
            eprintln!("{}", format_diagnostic(path, Some(&source), diagnostic));
        }
        match selagraph::interop::round_trip(&document, to_surface) {
            Ok(report) => {
                for loss in &report.losses {
                    eprintln!("loss: {}: {}", loss.path, loss.reason);
                }
                for difference in &report.differences {
                    eprintln!("difference: {difference}");
                }
                eprintln!("class: {}", report.class.name());
                return write_converted(&report.text, out.as_deref());
            }
            Err(diagnostics) => {
                print_errors(path, &diagnostics);
                return ExitCode::from(1);
            }
        }
    }
    // Exporting to an `.iirds` output path writes the package container
    // (mimetype, META-INF/metadata.rdf and text rendition entries) rather
    // than the Turtle metadata graph.
    if to_surface == selagraph::interop::Surface::Iirds
        && out.as_deref().is_some_and(|out_path| {
            Path::new(out_path)
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("iirds"))
        })
    {
        let (document, diagnostics) = match selagraph::interop::read_sel(&source, base) {
            Ok(read) => read,
            Err(diagnostics) => {
                print_errors(path, &diagnostics);
                return ExitCode::from(1);
            }
        };
        for diagnostic in &diagnostics {
            eprintln!("{}", format_diagnostic(path, Some(&source), diagnostic));
        }
        let (bytes, losses) = selagraph::interop::iirds::write_container(&document);
        for loss in &losses {
            eprintln!("loss: {}: {}", loss.path, loss.reason);
        }
        let out_path = out.as_deref().unwrap_or_default();
        return match fs::write(out_path, bytes) {
            Ok(()) => {
                println!("{out_path}");
                ExitCode::from(0)
            }
            Err(error) => {
                eprintln!("{out_path}: {error}");
                ExitCode::from(1)
            }
        };
    }
    match selagraph::interop::convert_with_base(&source, from_surface, to_surface, base) {
        Ok(output) => {
            for diagnostic in &output.diagnostics {
                eprintln!("{}", format_diagnostic(path, Some(&source), diagnostic));
            }
            for loss in &output.losses {
                eprintln!("loss: {}: {}", loss.path, loss.reason);
            }
            write_converted(&output.text, out.as_deref())
        }
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            ExitCode::from(1)
        }
    }
}

/// Write converted text to `out`, or to standard output.
fn write_converted(text: &str, out: Option<&str>) -> ExitCode {
    match out {
        Some(out) => match fs::write(out, text) {
            Ok(()) => {
                println!("{out}");
                ExitCode::from(0)
            }
            Err(error) => {
                eprintln!("{out}: {error}");
                ExitCode::from(1)
            }
        },
        None => {
            let mut stdout = std::io::stdout();
            if let Err(error) = stdout.write_all(text.as_bytes()) {
                eprintln!("selagraph convert: {error}");
                return ExitCode::from(1);
            }
            if !text.ends_with('\n') {
                let _ = stdout.write_all(b"\n");
            }
            let _ = stdout.flush();
            ExitCode::from(0)
        }
    }
}

/// Print the projection matrix of a document (Selagraph R4, *The projection
/// matrix*): `selagraph matrix <file>`.
///
/// The matrix is generated from the projection declarations of the loaded
/// models — one row per type of a model that declares projections in a
/// profile, per projection its profile declares — as a JSON array of
/// `{"type", "model", "projection", "target"}` objects. A document whose
/// models declare no projection prints an empty array.
fn run_matrix(args: &[String]) -> ExitCode {
    if args.len() != 1 || args[0].starts_with("--") {
        return usage("selagraph matrix <file>");
    }
    let path = Path::new(&args[0]);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    let rows: Vec<serde_json::Value> = selagraph::projections::matrix(&document)
        .into_iter()
        .map(|row| {
            let mut entry = serde_json::json!({
                "type": row.type_value,
                "model": row.model,
                "projection": row.projection,
                "target": row.target,
                "served": row.served
            });
            if let Some(description) = row.description {
                entry["description"] = serde_json::Value::String(description);
            }
            if let Some(diagnostic) = row.diagnostic {
                entry["diagnostic"] = serde_json::Value::String(diagnostic.to_string());
            }
            if let Some(reason) = row.reason {
                entry["reason"] = serde_json::Value::String(reason.to_string());
            }
            entry
        })
        .collect();
    match serde_json::to_string_pretty(&serde_json::Value::Array(rows)) {
        Ok(text) => {
            println!("{text}");
            ExitCode::from(0)
        }
        Err(error) => {
            eprintln!("selagraph matrix: {error}");
            ExitCode::from(1)
        }
    }
}

/// Round-trip a document through its canonical form (Core II, *Round trip*):
/// `selagraph round-trip <file>`.
///
/// The document is formatted, the canonical text parsed again and the two
/// graphs compared by graph equality. A lossless round trip prints `lossless`
/// and exits 0; a lossy round trip prints the path of every difference and
/// exits 1; a document that does not parse prints its diagnostics and exits 1.
fn run_round_trip(args: &[String]) -> ExitCode {
    if args.len() != 1 || args[0].starts_with("--") {
        return usage("selagraph round-trip <file>");
    }
    let path = Path::new(&args[0]);
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            return ExitCode::from(1);
        }
    };
    match selagraph::fmt::round_trip(&source, path.parent()) {
        Ok(differences) if differences.is_empty() => {
            println!("lossless");
            ExitCode::from(0)
        }
        Ok(differences) => {
            for difference in &differences {
                println!("{difference}");
            }
            ExitCode::from(1)
        }
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            ExitCode::from(1)
        }
    }
}

/// Resolve the model imports of a document and write its lockfile:
/// `selagraph lock <file>`.
///
/// Every model the document declares is resolved (a `from` location relative
/// to the document's directory, a named module through the registry or an
/// existing lock entry), verified against the existing lockfile entries and
/// recorded in `selagraph.lock` beside the document. The path of the written
/// lockfile is printed; a resolution or verification diagnostic prints on
/// standard error and exits 1.
fn run_lock(args: &[String]) -> ExitCode {
    if args.len() != 1 || args[0].starts_with("--") {
        return usage("selagraph lock <file>");
    }
    let path = Path::new(&args[0]);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    let base = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut diagnostics = Vec::new();
    selagraph::registry::lock(base, &document, &mut diagnostics);
    if !diagnostics.is_empty() {
        print_errors(path, &diagnostics);
        return ExitCode::from(1);
    }
    println!("{}", selagraph::registry::lockfile_path(base).display());
    ExitCode::from(0)
}

/// The file extension of a rendered target.
fn target_extension(target: &str) -> &str {
    match target {
        "yaml" => "yml",
        "text" => "txt",
        "niso-sts" => "sts.xml",
        "jats" => "jats.xml",
        "dita" => "dita.xml",
        "s1000d" => "s1000d.xml",
        "iirds" => "iirds.ttl",
        "aas-json" => "aas.json",
        "linkml" => "linkml.yaml",
        "shacl" => "shacl.ttl",
        "owl" => "owl.ttl",
        "xliff" => "xliff",
        other => other,
    }
}

/// Run the conformance suite: `selagraph test --conformance <dir> [--class <class>]`.
///
/// The class is one of `reader`, `evaluator`, `validator`, `projector` or
/// `engine`, the default and every case of the suite (Selagraph R8,
/// *Conformance classes*). Every failing case is reported with its identifier
/// and clause, followed by the class and the summary `N failed, M passed`.
/// The exit status is 0 when every case of the class passes, 1 when one
/// fails, and 2 when the directory is missing or the class is unknown.
fn run_test(args: &[String]) -> ExitCode {
    const USAGE: &str =
        "selagraph test --conformance <dir> [--class reader|evaluator|validator|projector|engine]";
    let mut directory: Option<String> = None;
    let mut class_name: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--conformance" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            directory = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--conformance=") {
            directory = Some(value.to_string());
            index += 1;
        } else if argument == "--class" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            class_name = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--class=") {
            class_name = Some(value.to_string());
            index += 1;
        } else {
            return usage(USAGE);
        }
    }
    let Some(directory) = directory else {
        return usage(USAGE);
    };
    let class = match class_name {
        None => selagraph::conformance::ConformanceClass::Engine,
        Some(name) => match selagraph::conformance::ConformanceClass::parse(&name) {
            Some(class) => class,
            None => {
                eprintln!("selagraph test: unknown conformance class `{name}`");
                return usage(USAGE);
            }
        },
    };
    let path = Path::new(&directory);
    if !path.is_dir() {
        eprintln!("selagraph test: no conformance directory at `{directory}`");
        return usage(USAGE);
    }
    match selagraph::conformance::run_suite_for_class(path, class) {
        Ok(report) => {
            println!("class: {}", class.name());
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

/// Scaffold a project: `selagraph new <dir> [--model]`.
///
/// Creates `<dir>/document.sel` — a syntax-v2 starter — and writes the
/// lockfile `<dir>/selagraph.lock`; with `--model`, also creates a small LML
/// model at `<dir>/models/sample.lml` and makes the starter import it. An
/// existing file is never overwritten: the verb refuses and exits 1 before
/// writing anything.
fn run_new(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph new <dir> [--model]";
    let mut directory: Option<String> = None;
    let mut with_model = false;
    for argument in args {
        match argument.as_str() {
            "--model" => with_model = true,
            other if other.starts_with("--") => return usage(USAGE),
            other if directory.is_none() => directory = Some(other.to_string()),
            _ => return usage(USAGE),
        }
    }
    let Some(directory) = directory else {
        return usage(USAGE);
    };
    let root = Path::new(&directory);
    if root.exists() && !root.is_dir() {
        eprintln!("{}: exists and is not a directory", root.display());
        return ExitCode::from(1);
    }
    let document_path = root.join("document.sel");
    let lock_path = selagraph::registry::lockfile_path(root);
    let model_path = root.join("models").join("sample.lml");
    let mut targets = vec![document_path.clone(), lock_path.clone()];
    if with_model {
        targets.push(model_path.clone());
    }
    for target in &targets {
        if target.exists() {
            eprintln!(
                "{}: already exists; refusing to overwrite",
                target.display()
            );
            return ExitCode::from(1);
        }
    }
    if let Err(error) = fs::create_dir_all(root) {
        eprintln!("{}: {error}", root.display());
        return ExitCode::from(1);
    }
    if with_model {
        if let Err(error) = fs::create_dir_all(root.join("models")) {
            eprintln!("{}: {error}", root.join("models").display());
            return ExitCode::from(1);
        }
        if let Err(error) = fs::write(&model_path, SAMPLE_MODEL) {
            eprintln!("{}: {error}", model_path.display());
            return ExitCode::from(1);
        }
    }
    let document_source = if with_model {
        SAMPLE_MODEL_DOCUMENT
    } else {
        SAMPLE_DOCUMENT
    };
    if let Err(error) = fs::write(&document_path, document_source) {
        eprintln!("{}: {error}", document_path.display());
        return ExitCode::from(1);
    }
    let (_, document) = match load(&document_path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors(&document_path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    let mut diagnostics = Vec::new();
    selagraph::registry::lock(root, &document, &mut diagnostics);
    if !diagnostics.is_empty() {
        print_errors(&document_path, &diagnostics);
        return ExitCode::from(1);
    }
    println!("{}", document_path.display());
    ExitCode::from(0)
}

/// The starter document of `selagraph new`.
const SAMPLE_DOCUMENT: &str = "\
use iso-standard

~~ Scope
type: iso-standard.section.scope

This is a Selagraph document.
";

/// The starter document of `selagraph new --model`: it imports the sample
/// model.
const SAMPLE_MODEL_DOCUMENT: &str = "\
use sample from \"models/sample.lml\"

~~ Scope
type: sample.section

This is a Selagraph document.
";

/// The small LML model `selagraph new --model` scaffolds.
const SAMPLE_MODEL: &str = "\
lml \"1.0\"

models Sample {
  class Section {
    attribute title, String
  }
}
";

/// Protect a document: classify, encrypt protected content, mute muted
/// content into the declared store and sign its chain anchors (Extension 7).
/// `selagraph protect [--locale <tag>] <file> [--target <target>] [--out
/// <file>] [--holder <name>] [--capability <role=holder>]... [--key
/// <name=material>]... [--now <instant>]`.
fn run_protect(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph protect [--locale <tag>] <file> [--target <target>] [--out <file>] [--holder <name>] [--capability <role=holder>] [--key <name=material>] [--now <instant>]";
    let mut file: Option<String> = None;
    let mut target: Option<String> = None;
    let mut out: Option<String> = None;
    let mut locale: Option<String> = None;
    let mut security = SecurityCli::default();
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
        if let Some(parsed) = parse_security_flag(args, index) {
            match parsed {
                Ok((flag, consumed)) => {
                    if let Err(error) = apply_security_flag(&mut security, flag) {
                        eprintln!("selagraph protect: {error}");
                        return ExitCode::from(1);
                    }
                    index += consumed;
                    continue;
                }
                Err(()) => return usage(USAGE),
            }
        }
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
    let Some(file) = file else {
        return usage(USAGE);
    };
    let target = target.unwrap_or_else(|| "json".to_string());
    let path = Path::new(&file);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, locale.as_deref().unwrap_or("en"));
            return ExitCode::from(1);
        }
    };
    let effective = diagnostic_locale(locale.as_deref(), Some(&document));
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    let protected = match selagraph::security::protect(&evaluated, &security.options) {
        Ok(protected) => protected,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    let bytes = match selagraph::projections::project(&protected.document, &target) {
        Ok(bytes) => bytes,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    if let Some(out) = out {
        if let Err(error) = fs::write(&out, &bytes) {
            eprintln!("selagraph protect: {out}: {error}");
            return ExitCode::from(1);
        }
        return ExitCode::from(0);
    }
    if write_output_stdout(&bytes, "protect").is_err() {
        return ExitCode::from(1);
    }
    ExitCode::from(0)
}

/// Verify the chain anchors of a document:
/// `selagraph verify-chain [--locale <tag>] <file> [--key <name=material>]...`.
fn run_verify_chain(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph verify-chain [--locale <tag>] <file> [--key <name=material>] [--holder <name>] [--capability <role=holder>] [--now <instant>]";
    let mut file: Option<String> = None;
    let mut locale: Option<String> = None;
    let mut security = SecurityCli::default();
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
        if let Some(parsed) = parse_security_flag(args, index) {
            match parsed {
                Ok((flag, consumed)) => {
                    if let Err(error) = apply_security_flag(&mut security, flag) {
                        eprintln!("selagraph verify-chain: {error}");
                        return ExitCode::from(1);
                    }
                    index += consumed;
                    continue;
                }
                Err(()) => return usage(USAGE),
            }
        }
        let argument = args[index].as_str();
        if argument.starts_with("--") || file.is_some() {
            return usage(USAGE);
        }
        file = Some(argument.to_string());
        index += 1;
    }
    let Some(file) = file else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, locale.as_deref().unwrap_or("en"));
            return ExitCode::from(1);
        }
    };
    let effective = diagnostic_locale(locale.as_deref(), Some(&document));
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    match selagraph::security::verify_chain(&evaluated, &security.options) {
        Ok(statuses) => {
            for status in statuses {
                println!(
                    "{} {} ({}): {}",
                    if status.ok { "ok" } else { "fail" },
                    status.id,
                    status.path,
                    status.reason.unwrap_or_else(|| "verified".to_string())
                );
            }
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            ExitCode::from(1)
        }
    }
}

/// Canonical LML import: `selagraph import <file> [--canonical] [--json]`.
fn run_import(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph import <file> [--json]";
    let mut file: Option<String> = None;
    let mut json_out = false;
    for argument in args {
        match argument.as_str() {
            "--json" | "--canonical" => json_out |= argument == "--json",
            other if other.starts_with("--") => return usage(USAGE),
            other if file.is_none() => file = Some(other.to_string()),
            _ => return usage(USAGE),
        }
    }
    let Some(file) = file else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    if let Err(diagnostic) = confinement::check_path(path, "file") {
        print_errors(path, &[diagnostic]);
        return ExitCode::from(1);
    }
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            return ExitCode::from(1);
        }
    };
    let canonical = if path.extension().and_then(|e| e.to_str()) == Some("selm") {
        selagraph::selm_profile::selm_to_canonical(&source)
    } else {
        selagraph::canonical_lml::canonicalize(&source)
    };
    match canonical {
        Ok(text) => {
            if json_out {
                match selagraph::canonical_lml::CanonicalLml::parse(&text) {
                    Ok(parsed) => println!("{}", parsed.report()),
                    Err(diagnostics) => {
                        print_errors(path, &diagnostics);
                        return ExitCode::from(1);
                    }
                }
            } else {
                print!("{text}");
            }
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            ExitCode::from(1)
        }
    }
}

/// Canonical LML export: `selagraph export <file> [--json]`.
fn run_export(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph export <file> [--json]";
    let mut file: Option<String> = None;
    let mut json_out = false;
    for argument in args {
        match argument.as_str() {
            "--json" => json_out = true,
            other if other.starts_with("--") => return usage(USAGE),
            other if file.is_none() => file = Some(other.to_string()),
            _ => return usage(USAGE),
        }
    }
    let Some(file) = file else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    if let Err(diagnostic) = confinement::check_path(path, "file") {
        print_errors(path, &[diagnostic]);
        return ExitCode::from(1);
    }
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            return ExitCode::from(1);
        }
    };
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let canonical = match extension {
        "selm" => selagraph::selm_profile::selm_to_canonical(&source),
        "lml" => selagraph::canonical_lml::canonicalize(&source),
        _ => match load(path) {
            Ok((_, document)) => {
                let evaluated = match selagraph::eval::evaluate(&document) {
                    Ok(evaluated) => evaluated,
                    Err(diagnostics) => {
                        print_errors(path, &diagnostics);
                        return ExitCode::from(1);
                    }
                };
                Ok(selagraph::canonical_lml::to_canonical_lml(&evaluated))
            }
            Err(diagnostics) => {
                print_errors(path, &diagnostics);
                return ExitCode::from(1);
            }
        },
    };
    match canonical {
        Ok(text) => {
            if json_out {
                let fixed_point = selagraph::canonical_lml::fixed_point_of(&text);
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": fixed_point,
                        "canonical": text,
                        "fixed_point": fixed_point,
                    })
                );
            } else {
                print!("{text}");
            }
            ExitCode::from(0)
        }
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            ExitCode::from(1)
        }
    }
}

/// Profile inspection: `selagraph profile <list|info|validate|model|manifest>`.
fn run_profile(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph profile <list|info <name>|validate <file>|model <name>|manifest <name>> [--json]";
    let mut positional: Vec<&str> = Vec::new();
    let mut json_out = false;
    for argument in args {
        match argument.as_str() {
            "--json" => json_out = true,
            other if other.starts_with("--") => return usage(USAGE),
            other => positional.push(other),
        }
    }
    let Some(command) = positional.first().copied() else {
        return usage(USAGE);
    };
    let _ = json_out;
    match command {
        "list" => {
            println!("{}", selagraph::profile::list_json());
            ExitCode::from(0)
        }
        "info" => {
            let Some(name) = positional.get(1) else {
                return usage(USAGE);
            };
            match selagraph::profile::profile_info(name) {
                Some(info) => {
                    println!("{info}");
                    ExitCode::from(0)
                }
                None => {
                    eprintln!("selagraph profile: unknown profile `{name}`");
                    ExitCode::from(1)
                }
            }
        }
        "model" => {
            let Some(name) = positional.get(1) else {
                return usage(USAGE);
            };
            match selagraph::profile::model_for(name) {
                Some(model) => {
                    print!("{model}");
                    ExitCode::from(0)
                }
                None => {
                    eprintln!("selagraph profile: unknown profile `{name}`");
                    ExitCode::from(1)
                }
            }
        }
        "manifest" => {
            let Some(name) = positional.get(1) else {
                return usage(USAGE);
            };
            match selagraph::profile::registry().manifest(name) {
                Some(manifest) => {
                    print!("{}", manifest.to_lml());
                    ExitCode::from(0)
                }
                None => {
                    eprintln!("selagraph profile: unknown profile `{name}`");
                    ExitCode::from(1)
                }
            }
        }
        "validate" => {
            let Some(file) = positional.get(1) else {
                return usage(USAGE);
            };
            let path = Path::new(file);
            let source = match fs::read_to_string(path) {
                Ok(source) => source,
                Err(error) => {
                    eprintln!("{}: {error}", path.display());
                    return ExitCode::from(1);
                }
            };
            match selagraph::profile::validate_text(&source) {
                Ok(report) => {
                    let ok = report
                        .get("ok")
                        .and_then(|value| value.as_bool())
                        .unwrap_or(false);
                    println!("{report}");
                    ExitCode::from(if ok { 0 } else { 1 })
                }
                Err(diagnostics) => {
                    print_errors(path, &diagnostics);
                    ExitCode::from(1)
                }
            }
        }
        _ => usage(USAGE),
    }
}

/// External evaluator delegation: `selagraph evaluator <query> [--root <dir>]... <file>`.
fn run_evaluator(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph evaluator <check|coverage|verdict|evaluate> [--provider <provider>] [--root <dir>]... <file>";
    let mut query: Option<String> = None;
    let mut file: Option<String> = None;
    let mut provider: Option<String> = None;
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        let argument = args[index].as_str();
        if argument == "--root" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            roots.push(PathBuf::from(value));
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--root=") {
            roots.push(PathBuf::from(value));
            index += 1;
        } else if argument == "--provider" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            provider = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--provider=") {
            provider = Some(value.to_string());
            index += 1;
        } else if argument.starts_with("--") {
            return usage(USAGE);
        } else if query.is_none() {
            query = Some(argument.to_string());
            index += 1;
        } else if file.is_none() {
            file = Some(argument.to_string());
            index += 1;
        } else {
            return usage(USAGE);
        }
    }
    let (Some(query), Some(file)) = (query, file) else {
        return usage(USAGE);
    };
    let Some(evaluator_query) = selagraph::evaluator::EvaluatorQuery::parse(&query) else {
        return usage(USAGE);
    };
    let path = Path::new(&file);
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            return ExitCode::from(1);
        }
    };
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("");
    let canonical = match extension {
        "selm" => selagraph::selm_profile::selm_to_canonical(&source),
        "lml" => selagraph::canonical_lml::canonicalize(&source),
        _ => match load(path) {
            Ok((_, document)) => match selagraph::eval::evaluate(&document) {
                Ok(evaluated) => Ok(selagraph::canonical_lml::to_canonical_lml(&evaluated)),
                Err(diagnostics) => Err(diagnostics),
            },
            Err(diagnostics) => Err(diagnostics),
        },
    };
    let source = match canonical {
        Ok(text) => text,
        Err(diagnostics) => {
            print_errors(path, &diagnostics);
            return ExitCode::from(1);
        }
    };
    let roots = if roots.is_empty() {
        vec![path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))]
    } else {
        roots
    };
    let adapter = selagraph::evaluator::EvaluatorAdapter {
        provider: provider.unwrap_or_else(|| selagraph::profile::PRIMMEL_EVALUATOR.to_string()),
        program: None,
        roots,
        timeout: std::time::Duration::from_secs(selagraph::evaluator::EVALUATOR_TIMEOUT_SECS),
    };
    let outcome = adapter.invoke(&selagraph::evaluator::EvaluatorRequest {
        provider: adapter.provider.clone(),
        query: evaluator_query.as_str().to_string(),
        source,
        subject: None,
        path: Some(path.to_path_buf()),
        roots: adapter.roots.clone(),
    });
    println!("{}", outcome.to_json());
    ExitCode::from(if outcome.ok { 0 } else { 1 })
}

/// Print the help of a verb: `selagraph help <verb>`.
/// The document title for the Accessibility Conformance Report: the root
/// `title` slot, in text or the first localized entry.
fn document_title_text(document: &Document) -> Option<String> {
    match document.root.slots.get("title") {
        Some(selagraph::core::Value::Text(title)) if !title.trim().is_empty() => {
            Some(title.trim().to_string())
        }
        Some(selagraph::core::Value::Localized(map)) => map
            .values()
            .find(|value| !value.trim().is_empty())
            .map(|value| value.trim().to_string()),
        _ => None,
    }
}

/// Accessibility conformance: `selagraph a11y <file> [--target <t>]
/// [--format text|json|acr]`.
fn run_a11y(args: &[String]) -> ExitCode {
    const USAGE: &str =
        "selagraph a11y [--locale <tag>] <file> [--target <html|svg|pdf|epub|all>] [--format text|json|acr]";
    let mut file: Option<String> = None;
    let mut target: Option<String> = None;
    let mut format = "text".to_string();
    let mut locale: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        match locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return usage(USAGE),
            Ok(None) => {}
        }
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
        } else if argument == "--format" || argument == "-f" {
            let Some(value) = args.get(index + 1) else {
                return usage(USAGE);
            };
            format = value.clone();
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--format=") {
            format = value.to_string();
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
    let Some(file) = file else {
        return usage(USAGE);
    };
    let target = target.unwrap_or_else(|| "all".to_string());
    let targets: Vec<&str> = match target.as_str() {
        "all" => vec!["html", "svg", "pdf", "epub"],
        "html" | "svg" | "pdf" | "epub" => vec![target.as_str()],
        other => {
            eprintln!("selagraph a11y: unknown target `{other}`");
            return usage(USAGE);
        }
    };
    let path = Path::new(&file);
    let (_, document) = match load(path) {
        Ok(loaded) => loaded,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, locale.as_deref().unwrap_or("en"));
            return ExitCode::from(1);
        }
    };
    let effective = diagnostic_locale(locale.as_deref(), Some(&document));
    let evaluated = match selagraph::eval::evaluate(&document) {
        Ok(evaluated) => evaluated,
        Err(diagnostics) => {
            print_errors_in(path, &diagnostics, &effective);
            return ExitCode::from(1);
        }
    };
    let mut reports = Vec::new();
    for target in targets {
        match selagraph::a11y::check_document(&evaluated, target) {
            Ok(report) => reports.push(report),
            Err(diagnostics) => {
                print_errors_in(path, &diagnostics, &effective);
                return ExitCode::from(1);
            }
        }
    }
    let passed = reports.iter().all(|report| report.passed());
    match format.as_str() {
        "json" => {
            let value = serde_json::json!({
                "ok": passed,
                "reports": reports.iter().map(|report| report.to_json()).collect::<Vec<_>>(),
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&value).unwrap_or_default()
            );
        }
        "acr" => {
            print!(
                "{}",
                selagraph::a11y::acr(&reports, document_title_text(&document).as_deref())
            );
        }
        "text" => {
            for report in &reports {
                println!(
                    "{} {}: {}",
                    report.target,
                    report.standard,
                    if report.passed() { "pass" } else { "fail" }
                );
                for check in &report.checks {
                    println!(
                        "  {} {} {}: {}",
                        if check.passed { "ok" } else { "fail" },
                        check.criterion,
                        check.name,
                        check.detail
                    );
                }
                for gap in &report.measured_gaps {
                    println!("  gap: {gap}");
                }
            }
        }
        other => {
            eprintln!("selagraph a11y: unknown format `{other}`");
            return usage(USAGE);
        }
    }
    if passed {
        ExitCode::from(0)
    } else {
        ExitCode::from(1)
    }
}

/// Localization interchange: `selagraph l10n <xliff|import|mf2|guide>`.
fn run_l10n(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph l10n <xliff <file> | import <file> <xliff> [--out <file>] | mf2 <file> --locale <tag> [--diagnostics] | guide>";
    let Some(subcommand) = args.first().map(String::as_str) else {
        return usage(USAGE);
    };
    let rest = &args[1..];
    match subcommand {
        "xliff" => {
            let mut file: Option<String> = None;
            let mut src: Option<String> = None;
            let mut original = "document.sel".to_string();
            let mut index = 0usize;
            while index < rest.len() {
                let argument = rest[index].as_str();
                if argument == "--src" || argument == "--src-lang" {
                    let Some(value) = rest.get(index + 1) else {
                        return usage(USAGE);
                    };
                    src = Some(value.clone());
                    index += 2;
                } else if let Some(value) = argument.strip_prefix("--src=") {
                    src = Some(value.to_string());
                    index += 1;
                } else if argument == "--original" {
                    let Some(value) = rest.get(index + 1) else {
                        return usage(USAGE);
                    };
                    original = value.clone();
                    index += 2;
                } else if let Some(value) = argument.strip_prefix("--original=") {
                    original = value.to_string();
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
            let Some(file) = file else {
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
            let src = src.unwrap_or_else(|| selagraph::parser::document_locale(&document.root));
            print!(
                "{}",
                selagraph::localization::export_xliff_with_options(&document, &src, &original)
            );
            ExitCode::from(0)
        }
        "import" => {
            let mut positional: Vec<String> = Vec::new();
            let mut out: Option<String> = None;
            let mut index = 0usize;
            while index < rest.len() {
                let argument = rest[index].as_str();
                if argument == "--out" || argument == "-o" {
                    let Some(value) = rest.get(index + 1) else {
                        return usage(USAGE);
                    };
                    out = Some(value.clone());
                    index += 2;
                } else if let Some(value) = argument.strip_prefix("--out=") {
                    out = Some(value.to_string());
                    index += 1;
                } else if argument.starts_with("--") {
                    return usage(USAGE);
                } else {
                    positional.push(argument.to_string());
                    index += 1;
                }
            }
            if positional.len() != 2 {
                return usage(USAGE);
            }
            let path = Path::new(&positional[0]);
            let (_, document) = match load(path) {
                Ok(loaded) => loaded,
                Err(diagnostics) => {
                    print_errors(path, &diagnostics);
                    return ExitCode::from(1);
                }
            };
            let xliff_path = Path::new(&positional[1]);
            if let Err(diagnostic) = confinement::check_path(xliff_path, "xliff") {
                print_errors(path, &[diagnostic]);
                return ExitCode::from(1);
            }
            let xliff = match fs::read_to_string(xliff_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("selagraph l10n: {}: {error}", xliff_path.display());
                    return ExitCode::from(1);
                }
            };
            match selagraph::localization::import_xliff(&document, &xliff) {
                Ok(outcome) => {
                    if let Some(out) = out {
                        let out_path = Path::new(&out);
                        if let Err(diagnostic) = confinement::check_path(out_path, "output") {
                            print_errors(out_path, &[diagnostic]);
                            return ExitCode::from(1);
                        }
                        match selagraph::projections::project(&outcome.document, "json") {
                            Ok(bytes) => {
                                if let Err(error) = fs::write(out_path, &bytes) {
                                    eprintln!("selagraph l10n: {out}: {error}");
                                    return ExitCode::from(1);
                                }
                            }
                            Err(diagnostics) => {
                                print_errors(path, &diagnostics);
                                return ExitCode::from(1);
                            }
                        }
                    }
                    let report = serde_json::json!({
                        "ok": outcome.unresolved.is_empty(),
                        "applied": outcome.applied,
                        "unresolved": outcome.unresolved,
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&report).unwrap_or_default()
                    );
                    if outcome.unresolved.is_empty() {
                        ExitCode::from(0)
                    } else {
                        ExitCode::from(1)
                    }
                }
                Err(error) => {
                    eprintln!("selagraph l10n: {error}");
                    ExitCode::from(1)
                }
            }
        }
        "mf2" => {
            let mut file: Option<String> = None;
            let mut locale: Option<String> = None;
            let mut diagnostics = false;
            let mut out: Option<String> = None;
            let mut index = 0usize;
            while index < rest.len() {
                match locale_option(rest, index) {
                    Ok(Some((tag, consumed))) => {
                        locale = Some(tag);
                        index += consumed;
                        continue;
                    }
                    Err(()) => return usage(USAGE),
                    Ok(None) => {}
                }
                let argument = rest[index].as_str();
                if argument == "--locale" {
                    let Some(value) = rest.get(index + 1) else {
                        return usage(USAGE);
                    };
                    locale = Some(value.clone());
                    index += 2;
                } else if let Some(value) = argument.strip_prefix("--locale=") {
                    locale = Some(value.to_string());
                    index += 1;
                } else if argument == "--diagnostics" {
                    diagnostics = true;
                    index += 1;
                } else if argument == "--out" || argument == "-o" {
                    let Some(value) = rest.get(index + 1) else {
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
            let locale = locale.unwrap_or_else(|| "en".to_string());
            let bundle = if diagnostics {
                selagraph::localization::mf2_diagnostic_bundle(&locale)
            } else {
                let Some(file) = file else {
                    return usage(USAGE);
                };
                let path = Path::new(&file);
                let (_, document) = match load(path) {
                    Ok(loaded) => loaded,
                    Err(errors) => {
                        print_errors(path, &errors);
                        return ExitCode::from(1);
                    }
                };
                selagraph::localization::mf2_for_locale(&document, &locale)
            };
            if let Some(out) = out {
                let out_path = Path::new(&out);
                if let Err(diagnostic) = confinement::check_path(out_path, "output") {
                    print_errors(out_path, &[diagnostic]);
                    return ExitCode::from(1);
                }
                if let Err(error) = fs::write(out_path, bundle.as_bytes()) {
                    eprintln!("selagraph l10n: {out}: {error}");
                    return ExitCode::from(1);
                }
            } else {
                print!("{bundle}");
            }
            ExitCode::from(0)
        }
        "guide" => {
            print!("{}", selagraph::localization::localization_guide());
            ExitCode::from(0)
        }
        _ => usage(USAGE),
    }
}

/// Content provenance: `selagraph provenance <create|verify>`.
fn run_provenance(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph provenance <create <file> --target <t> [--out <file>] [--manifest <file>] [--sign-key <file>] [--ai-used] [--ai-model <name>]... [--ai-purpose <text>] [--human-reviewed] | verify <manifest.json> [--projection <file>] [--document <file>] [--public-key <file>]>";
    let Some(subcommand) = args.first().map(String::as_str) else {
        return usage(USAGE);
    };
    let rest = &args[1..];
    match subcommand {
        "create" => {
            let mut file: Option<String> = None;
            let mut target: Option<String> = None;
            let mut out: Option<String> = None;
            let mut manifest_out: Option<String> = None;
            let mut sign_key: Option<String> = None;
            let mut key_algorithm: Option<String> = None;
            let mut timestamp: Option<String> = None;
            let mut ai_used = false;
            let mut ai_models: Vec<String> = Vec::new();
            let mut ai_purpose: Option<String> = None;
            let mut human_reviewed: Option<bool> = None;
            let mut locale: Option<String> = None;
            let mut index = 0usize;
            while index < rest.len() {
                match locale_option(rest, index) {
                    Ok(Some((tag, consumed))) => {
                        locale = Some(tag);
                        index += consumed;
                        continue;
                    }
                    Err(()) => return usage(USAGE),
                    Ok(None) => {}
                }
                let argument = rest[index].as_str();
                let take_value = |index: &mut usize| -> Option<String> {
                    let value = rest.get(*index + 1).cloned();
                    if value.is_some() {
                        *index += 2;
                    }
                    value
                };
                match argument {
                    "--target" | "-t" => {
                        let Some(value) = take_value(&mut index) else {
                            return usage(USAGE);
                        };
                        target = Some(value);
                    }
                    "--out" | "-o" => {
                        let Some(value) = take_value(&mut index) else {
                            return usage(USAGE);
                        };
                        out = Some(value);
                    }
                    "--manifest" => {
                        let Some(value) = take_value(&mut index) else {
                            return usage(USAGE);
                        };
                        manifest_out = Some(value);
                    }
                    "--sign-key" => {
                        let Some(value) = take_value(&mut index) else {
                            return usage(USAGE);
                        };
                        sign_key = Some(value);
                    }
                    "--key-algorithm" => {
                        let Some(value) = take_value(&mut index) else {
                            return usage(USAGE);
                        };
                        key_algorithm = Some(value);
                    }
                    "--timestamp" | "--now" => {
                        let Some(value) = take_value(&mut index) else {
                            return usage(USAGE);
                        };
                        timestamp = Some(value);
                    }
                    "--ai-used" => {
                        ai_used = true;
                        index += 1;
                    }
                    "--ai-model" => {
                        let Some(value) = take_value(&mut index) else {
                            return usage(USAGE);
                        };
                        ai_models.push(value);
                    }
                    "--ai-purpose" => {
                        let Some(value) = take_value(&mut index) else {
                            return usage(USAGE);
                        };
                        ai_purpose = Some(value);
                    }
                    "--human-reviewed" => {
                        human_reviewed = Some(true);
                        index += 1;
                    }
                    "--no-human-reviewed" => {
                        human_reviewed = Some(false);
                        index += 1;
                    }
                    other if other.starts_with("--target=") => {
                        target = Some(other["--target=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--out=") => {
                        out = Some(other["--out=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--manifest=") => {
                        manifest_out = Some(other["--manifest=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--sign-key=") => {
                        sign_key = Some(other["--sign-key=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--ai-model=") => {
                        ai_models.push(other["--ai-model=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--ai-purpose=") => {
                        ai_purpose = Some(other["--ai-purpose=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--timestamp=") => {
                        timestamp = Some(other["--timestamp=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--") => return usage(USAGE),
                    other if file.is_none() => {
                        file = Some(other.to_string());
                        index += 1;
                    }
                    _ => return usage(USAGE),
                }
            }
            let (Some(file), Some(target)) = (file, target) else {
                return usage(USAGE);
            };
            let path = Path::new(&file);
            let (_, document) = match load(path) {
                Ok(loaded) => loaded,
                Err(diagnostics) => {
                    print_errors_in(path, &diagnostics, locale.as_deref().unwrap_or("en"));
                    return ExitCode::from(1);
                }
            };
            let effective = diagnostic_locale(locale.as_deref(), Some(&document));
            let evaluated = match selagraph::eval::evaluate(&document) {
                Ok(evaluated) => evaluated,
                Err(diagnostics) => {
                    print_errors_in(path, &diagnostics, &effective);
                    return ExitCode::from(1);
                }
            };
            let bytes = match selagraph::projections::project(&evaluated, &target) {
                Ok(bytes) => bytes,
                Err(diagnostics) => {
                    print_errors_in(path, &diagnostics, &effective);
                    return ExitCode::from(1);
                }
            };
            let mut options =
                selagraph::provenance::ProvenanceOptions::default().with_source_path(file.clone());
            if let Some(timestamp) = timestamp {
                options.timestamp = Some(timestamp);
            }
            if let Some(algorithm) = key_algorithm {
                options.signature_algorithm = Some(algorithm);
            }
            if let Some(key_file) = &sign_key {
                let key_path = Path::new(key_file);
                if let Err(diagnostic) = confinement::check_path(key_path, "sign key") {
                    print_errors(path, &[diagnostic]);
                    return ExitCode::from(1);
                }
                match fs::read_to_string(key_path) {
                    Ok(material) => options.signing_key = Some(material),
                    Err(error) => {
                        eprintln!("selagraph provenance: {key_file}: {error}");
                        return ExitCode::from(1);
                    }
                }
            }
            if ai_used || !ai_models.is_empty() || ai_purpose.is_some() || human_reviewed.is_some()
            {
                let models: Vec<&str> = ai_models.iter().map(String::as_str).collect();
                let mut disclosure = selagraph::provenance::AiDisclosure::used(&models);
                disclosure.used = ai_used || !ai_models.is_empty();
                disclosure.purpose = ai_purpose;
                disclosure.human_reviewed = human_reviewed;
                options.ai_disclosure = Some(disclosure);
            }
            let manifest =
                match selagraph::provenance::create_manifest(&evaluated, &target, &bytes, &options)
                {
                    Ok(manifest) => manifest,
                    Err(error) => {
                        eprintln!("selagraph provenance: {error}");
                        return ExitCode::from(1);
                    }
                };
            if let Some(out) = out {
                let out_path = Path::new(&out);
                if let Err(diagnostic) = confinement::check_path(out_path, "output") {
                    print_errors(out_path, &[diagnostic]);
                    return ExitCode::from(1);
                }
                if let Err(error) = fs::write(out_path, &bytes) {
                    eprintln!("selagraph provenance: {out}: {error}");
                    return ExitCode::from(1);
                }
            }
            let text = serde_json::to_string_pretty(&manifest).unwrap_or_default();
            if let Some(manifest_out) = manifest_out {
                let manifest_path = Path::new(&manifest_out);
                if let Err(diagnostic) = confinement::check_path(manifest_path, "manifest") {
                    print_errors(manifest_path, &[diagnostic]);
                    return ExitCode::from(1);
                }
                if let Err(error) = fs::write(manifest_path, format!("{text}\n")) {
                    eprintln!("selagraph provenance: {manifest_out}: {error}");
                    return ExitCode::from(1);
                }
            } else {
                println!("{text}");
            }
            ExitCode::from(0)
        }
        "verify" => {
            let mut manifest_file: Option<String> = None;
            let mut projection: Option<String> = None;
            let mut document: Option<String> = None;
            let mut public_key: Option<String> = None;
            let mut locale: Option<String> = None;
            let mut index = 0usize;
            while index < rest.len() {
                match locale_option(rest, index) {
                    Ok(Some((tag, consumed))) => {
                        locale = Some(tag);
                        index += consumed;
                        continue;
                    }
                    Err(()) => return usage(USAGE),
                    Ok(None) => {}
                }
                let argument = rest[index].as_str();
                match argument {
                    "--projection" => {
                        let Some(value) = rest.get(index + 1) else {
                            return usage(USAGE);
                        };
                        projection = Some(value.clone());
                        index += 2;
                    }
                    "--document" => {
                        let Some(value) = rest.get(index + 1) else {
                            return usage(USAGE);
                        };
                        document = Some(value.clone());
                        index += 2;
                    }
                    "--public-key" => {
                        let Some(value) = rest.get(index + 1) else {
                            return usage(USAGE);
                        };
                        public_key = Some(value.clone());
                        index += 2;
                    }
                    other if other.starts_with("--projection=") => {
                        projection = Some(other["--projection=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--document=") => {
                        document = Some(other["--document=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--public-key=") => {
                        public_key = Some(other["--public-key=".len()..].to_string());
                        index += 1;
                    }
                    other if other.starts_with("--") => return usage(USAGE),
                    other if manifest_file.is_none() => {
                        manifest_file = Some(other.to_string());
                        index += 1;
                    }
                    _ => return usage(USAGE),
                }
            }
            let Some(manifest_file) = manifest_file else {
                return usage(USAGE);
            };
            let manifest_path = Path::new(&manifest_file);
            if let Err(diagnostic) = confinement::check_path(manifest_path, "manifest") {
                print_errors(manifest_path, &[diagnostic]);
                return ExitCode::from(1);
            }
            let text = match fs::read_to_string(manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("selagraph provenance: {manifest_file}: {error}");
                    return ExitCode::from(1);
                }
            };
            let manifest: serde_json::Value = match serde_json::from_str(&text) {
                Ok(value) => value,
                Err(error) => {
                    eprintln!("selagraph provenance: the manifest is not JSON: {error}");
                    return ExitCode::from(1);
                }
            };
            let mut options = selagraph::provenance::VerifyOptions::default();
            if let Some(projection) = projection {
                let projection_path = Path::new(&projection);
                if let Err(diagnostic) = confinement::check_path(projection_path, "projection") {
                    print_errors(projection_path, &[diagnostic]);
                    return ExitCode::from(1);
                }
                match fs::read(projection_path) {
                    Ok(bytes) => options.projection = Some(bytes),
                    Err(error) => {
                        eprintln!("selagraph provenance: {projection}: {error}");
                        return ExitCode::from(1);
                    }
                }
            }
            if let Some(document) = document {
                let document_path = Path::new(&document);
                let (_, document) = match load(document_path) {
                    Ok(loaded) => loaded,
                    Err(diagnostics) => {
                        print_errors_in(
                            document_path,
                            &diagnostics,
                            locale.as_deref().unwrap_or("en"),
                        );
                        return ExitCode::from(1);
                    }
                };
                let evaluated = match selagraph::eval::evaluate(&document) {
                    Ok(evaluated) => evaluated,
                    Err(diagnostics) => {
                        print_errors_in(
                            document_path,
                            &diagnostics,
                            locale.as_deref().unwrap_or("en"),
                        );
                        return ExitCode::from(1);
                    }
                };
                options.source_canonical = Some(selagraph::canonical::canonical(&evaluated));
            }
            if let Some(public_key) = public_key {
                let key_path = Path::new(&public_key);
                if let Err(diagnostic) = confinement::check_path(key_path, "public key") {
                    print_errors(key_path, &[diagnostic]);
                    return ExitCode::from(1);
                }
                match fs::read_to_string(key_path) {
                    Ok(material) => options.public_key = Some(material),
                    Err(error) => {
                        eprintln!("selagraph provenance: {public_key}: {error}");
                        return ExitCode::from(1);
                    }
                }
            }
            let report = selagraph::provenance::verify_manifest(&manifest, &options);
            println!(
                "{}",
                serde_json::to_string_pretty(&report.to_json()).unwrap_or_default()
            );
            if report.valid {
                ExitCode::from(0)
            } else {
                ExitCode::from(1)
            }
        }
        _ => usage(USAGE),
    }
}

fn run_help(args: &[String]) -> ExitCode {
    match args {
        [] => {
            print_help();
            ExitCode::from(0)
        }
        [verb] if verb == "--help" || verb == "-h" => {
            print_help();
            ExitCode::from(0)
        }
        [verb] => print_verb_help(verb),
        _ => usage("selagraph help [verb]"),
    }
}

fn print_verb_help(verb: &str) -> ExitCode {
    match verb_help(verb) {
        Some(page) => {
            print!("{page}");
            ExitCode::from(0)
        }
        None => {
            eprintln!("selagraph: unknown verb `{verb}`");
            ExitCode::from(2)
        }
    }
}

/// The usage page of a verb.
fn verb_help(verb: &str) -> Option<&'static str> {
    Some(match verb {
        "import" => {
            "\
selagraph import <file> [--json]

Parse a canonical LML model or instance document through lutaml-rs and print
its deterministic canonical form. With --json print the structured interchange
report (coverage, requirements, namespaces, diagnostics, fixed point).
"
        }
        "export" => {
            "\
selagraph export <file> [--json]

Export a Selagraph document (.sel), a Selagraph model file (.selm) or a canonical
LML file (.lml) to canonical LML text. With --json include the fixed-point report.
"
        }
        "profile" => {
            "\
selagraph profile <list|info <name>|validate <file>|model <name>|manifest <name>> [--json]

Inspect and validate canonical LML profiles. The engine ships the Selagraph
profile (`selm`, https://www.selagraph.org/ns/selm#) and the embedded Primmel
profile (`primmel`, urn:primmel:vocab:).
"
        }
        "evaluator" => {
            "\
selagraph evaluator <check|coverage|verdict|evaluate> [--provider <provider>] [--root <dir>]... <file>

Delegate check/coverage/verdict/evaluation of a canonical LML package to the
external Primmel evaluator. The evaluator is configured with
SELAGRAPH_PRIMMEL_EVALUATOR or SELAGRAPH_EVALUATOR (or a `primmel` executable on
PATH). When it is unavailable the result is degraded with SG-Evaluator-001 and
no verdict is fabricated. --root confines the package path to the named roots.
"
        }
        "parse" => {
            "\
selagraph parse [--locale <tag>] <file>

Parse a document and print its model graph as JSON.
"
        }
        "check" => {
            "\
selagraph check [--format text|json|sarif] [--locale <tag>] [--watch] <file...>

Validate documents against their loaded models: parse, statically check and
evaluate. Every diagnostic is printed with its stable code; the exit status
is 1 when any diagnostic is reported.

  --format text    file: code: message (the default)
  --format json    one {file, code, path, slot, value, message, span} JSON
                   object per diagnostic line
  --format sarif   a SARIF 2.1.0 document
  --locale <tag>   localize diagnostic messages in <tag> (en, ja, fr); the
                   document's own locale is used otherwise
  --watch          re-check when the files change, polling modification times
"
        }
        "fmt" => {
            "\
selagraph fmt [--check] [--diff] <file...>

Write a document in its canonical form. Without --check or --diff exactly one
file is printed in its canonical form.

  --check          verify the canonical form; exit 1 when the text differs
  --diff           print a unified diff with context lines between the source
                   and the canonical form instead of the whole text
"
        }
        "diff" => {
            "\
selagraph diff <left> <right> [--format text|json] [--canonical] [--locale <tag>]

Compute the semantic diff of two documents (Extension 10): nodes are matched
by identity and slots by name, and every change is one operation in the
canonical order. The exit status is 0 when the graphs are equal and 1 when
they differ.

  --format text    one line per change operation (the default)
  --format json    the canonical diff form of Extension 10: a JSON object
                   {diff: [...]} of the change operations, deterministic
  --canonical      print the canonical diff form (the same as --format json)
  --locale <tag>   localize diagnostic messages in <tag>
"
        }
        "merge" => {
            "\
selagraph merge <base> <ours> <theirs> [--out <file>] [--format text|json] [--policy ours|theirs|both] [--locale <tag>]

Combine two documents, ours and theirs, against a common base (Extension 10).
A change made on one side only is applied. A change made on both sides to the
same node or slot is a conflict: the conflict is reported with both sides,
nothing is written and the exit status is 1. With a policy each conflict is
resolved and its resolution is recorded on its conflict node.

A clean merge prints the merged document on standard output, or writes it to
--out and prints its path, and exits 0: in the canonical graph serialization
with --format json, else in the graph's text projection.

  --out, -o <file>       write the merged document to <file>
  --format text|json     the form of the merged document (default text)
  --policy ours|theirs|both  resolve conflicts with our side, their side or
                         both values
  --locale <tag>         localize diagnostic messages in <tag>
"
        }
        "review" => {
            "\
selagraph review <file> [--format text|json] [--locale <tag>]

Print the review annotations of a document (Extension 10): each annotation's
path, reviewer, date, target, state and text. A state outside open, accepted,
rejected and resolved is reported as the diagnostic SG-Diff-003 on standard
error and exits 1.

  --format text    one line per annotation (the default)
  --format json    {reviews: [...]} as a JSON object
  --locale <tag>   localize diagnostic messages in <tag>
"
        }
        "protect" => {
            "\
selagraph protect [--locale <tag>] <file> [--target <target>] [--out <file>]

Evaluate a document and run the Extension 7 protection pipeline: classify the
nodes, encrypt protected content, mute muted content into the content store and
sign the chain anchors. Key material, capabilities and the evaluation instant
are options.

  --target, -t <target>  the projection target of the protected document (json)
  --out, -o <file>       write the output to <file>
  --holder <name>        the active holder
  --capability <role>=<holder>  grant a capability to a holder (repeatable)
  --key <name>=<material>       key material by name (repeatable)
  --now <instant>        the evaluation instant (ISO date or RFC 3339)
"
        }
        "verify-chain" => {
            "\
selagraph verify-chain [--locale <tag>] <file> [--key <name=material>]

Verify the chain anchors of a document (Extension 7): parents, signer, payload
hash, signature and monotonic timestamps. Every anchor is reported with its
status; a failure is the diagnostic SG-Security-007.
"
        }
        "evaluate" => {
            "\
selagraph evaluate [--locale <tag>] <file>

Evaluate a document and print the evaluated model graph as JSON.
"
        }
        "materialize" => {
            "\
selagraph materialize [--locale <tag>] <file> --to <target>

Evaluate a document and project it through a model's mappings to the target.
"
        }
        "project" => {
            "\
selagraph project [--locale <tag>] <file> --target <target>

Evaluate a document and print its projection to the target on standard output.
The target names a projection of the engine (json, yaml, xml, csv, text,
jsonld, html, pdf, svg, epub, toml, lml, urn, rdf, mathml, latex, omml,
openmath, cml, skos, rxl, niso-sts, jats, dita, s1000d, iirds, aas-json, linkml,
shacl, owl, xliff, mermaid, plantuml, gml, ps, png). The R4 targets cgm, emf,
wmf, apng, mng and jng are recognised and diagnosed as unsupported.
--provenance <file> writes a provenance manifest of the projection beside it
(signed with --sign-key <file> where given).
"
        }
        "render" => {
            "\
selagraph render [--locale <tag>] <file> --target <target> [--out <dir>] [--watch] [--theme <theme>] [--highlight] [--source-map] [--stream]

Evaluate a document and render it to a projection target. The output goes to
stdout, or to <dir>/<stem>.<extension> where --out names a directory. Losses
of a lossy target are reported on standard error.

  --target, -t <target>  the projection target (json, yaml, xml, csv, text,
                         jsonld, html, pdf, svg, epub, toml, lml, urn, rdf,
                         mathml, latex, omml, openmath, cml, skos, rxl,
                         niso-sts, jats, dita, s1000d, iirds, aas-json, linkml,
                         shacl, owl, xliff, mermaid, plantuml, gml, ps, png)
  --out, -o <dir>        write the output into a directory
  --watch                render again when the document changes
  --stream               write the projected nodes in graph order as they are produced
  --theme <theme>        the html stylesheet: default, light, dark or print
  --highlight            syntax highlight code blocks in the html target
  --source-map           write <stem>.<extension>.map.json beside the output
                         (requires --out): the source map of the projection,
                         mapping output positions back to source spans
  --locale <tag>         localize diagnostic messages in <tag>
"
        }
        "matrix" => {
            "\
selagraph matrix <file>

Print the projection matrix declared by the models the document loads, as a
JSON array of {type, model, projection, target} objects.
"
        }
        "convert" => {
            "\
selagraph convert <file> [--from <surface>] [--to <surface>] [--out <file>] [--round-trip]

Convert a document between surfaces (Extension 2). Importing
(--from asciidoc|markdown|rst|cham|pandoc-json, --to sel by default) produces
a Selagraph document typed with the ISO document model where the mappings
fit; projecting (--from sel --to asciidoc|markdown|rst|cham) projects the
model graph back to the surface. Without --from the surface is the one the
file extension names. The converted text goes to standard output, or to
--out; the loss report of the conversion prints on standard error as
`loss: <path>: <reason>`.

  --from, -f <surface>  sel, asciidoc (adoc), markdown (md), rst, cham,
                        pandoc-json, niso-sts, jats, dita, s1000d, iirds,
                        aas-json, linkml, shacl, owl or xliff; inferred from
                        the file extension or the content of .xml/.ttl/.yaml
                        when omitted
  --to, -t <surface>    the target surface; defaults to sel
  --out, -o <file>      write the converted text to <file>
  --round-trip          with --from sel: read the projected text back and
                        print every graph difference as `difference: <path>`
"
        }
        "round-trip" => {
            "\
selagraph round-trip <file>

Format the document, parse its canonical form and compare the two graphs.
Prints `lossless` and exits 0 when the graphs are equal; prints each
difference and exits 1 otherwise.
"
        }
        "lock" => {
            "\
selagraph lock <file>

Resolve the model imports of the document, verify them against an existing
lockfile and write selagraph.lock beside the document.

Global registry options: --registry <dir>, --registry-url <url>,
--registry-cache <dir>, --offline (override SELAGRAPH_REGISTRY,
SELAGRAPH_REGISTRY_URL, SELAGRAPH_REGISTRY_CACHE and SELAGRAPH_OFFLINE).
"
        }
        "registry" => {
            "\
selagraph registry <resolve|verify|cache|info> [args]

Resolve models through the lockfile, the local registry and the remote
registry, and inspect the content-addressed cache and transparency record.

  resolve <module[@constraint]> [--base <dir>]
        Resolve one model through the configured registry (lockfile pin first,
        then SELAGRAPH_REGISTRY / --registry, the project-local registry/
        directory beside the document, and SELAGRAPH_REGISTRY_URL /
        --registry-url); print the JSON resolution report.
  verify [module[@constraint]] [--base <dir>]
        Verify the registry index, its transparency record and (where a module
        is named) the model checksum; print the JSON verification report.
  cache
        List the content-addressed cache entries and report corrupt entries.
  info
        Print the effective registry configuration.

Global registry options:
  --registry <dir>       the local registry directory (SELAGRAPH_REGISTRY)
  --registry-url <url>   the remote registry base URL (SELAGRAPH_REGISTRY_URL)
  --registry-cache <dir> the content-addressed cache directory
                         (SELAGRAPH_REGISTRY_CACHE)
  --offline              disable network access (SELAGRAPH_OFFLINE=1)
"
        }
        "test" => {
            "\
selagraph test --conformance <dir> [--class <class>]

Run the conformance suite (Selagraph R8) in <dir> and print the failures and
the summary `N failed, M passed`. With --class, run the cases of one
conformance class: reader, evaluator, validator, projector or engine (the
default: every case of the suite).
"
        }
        "lsp" => {
            "\
selagraph lsp

Run the Selagraph language server over stdin and stdout (the Language Server
Protocol, Content-Length framed).
"
        }
        "mcp" => {
            "\
selagraph mcp [--root <dir>]...

Run the Model Context Protocol server over stdin and stdout (JSON-RPC 2.0,
one JSON message per line, the MCP stdio transport). It negotiates the
protocol version (2025-11-25, 2025-06-18, 2025-03-26, 2024-11-05), declares
the tools, resources and prompts capabilities, and returns server
instructions from initialize. It implements `initialize`, `ping`,
`tools/list`, `tools/call`, `resources/list`, `resources/templates/list`,
`resources/read`, `prompts/list`, `prompts/get`, `shutdown` and `exit`. The
tools expose every engine verb (parse, check, fmt, diff, merge, review,
evaluate, materialize, project, render, convert, matrix, round-trip, lock,
test, protect, verify-chain, describe and types) with inputSchema,
outputSchema, structuredContent and annotations.

  --root <dir>  confine `file`, `base`, `dir`, model imports and includes to
                <dir>; repeatable. Without it file access is unrestricted.
"
        }
        "repl" => {
            "\
selagraph repl [file]

Evaluate expressions interactively against a document (loaded from [file]
where given). Expressions are read from stdin one per line; a line whose
brackets are open, or that ends with a backslash, a binary operator or a
comma, continues on the next line. Results print on stdout, diagnostics on
stderr, and a failing expression keeps the loop alive.

  .type <name>   describe a type value (model.describe)
  .load <file>   load a document
  .doc           print the evaluated document
  .help          print the command list
  .quit          exit the repl (end of input also exits with status 0)
"
        }
        "explain" => {
            "\
selagraph explain <file> [--expr <expression> | --slot <path>]

Evaluate an expression, a slot of the document, or the whole document with the
evaluator's trace and print every step — let bindings, rule and template
applications and expression evaluations — with the value after it, then the
final value or the failing step.

  --expr <expression>  evaluate the expression and trace it
  --slot <path>        trace the node or slot at a diagnostic path, such as
                       document.#scope.title
"
        }
        "new" => {
            "\
selagraph new <dir> [--model]

Scaffold a Selagraph project in <dir>: a syntax-v2 `document.sel` starter and
a `selagraph.lock`. With --model, also a small LML model under
`models/sample.lml` that the starter imports. Existing files are never
overwritten.
"
        }
        "completions" => {
            "\
selagraph completions <bash|zsh|fish>

Print a shell completion script for the verbs and their flags.
"
        }
        "a11y" => {
            "\
selagraph a11y [--locale <tag>] <file> [--target <html|svg|pdf|epub|all>] [--format text|json|acr]

Run the automated accessibility conformance checks of a document's projections:
WCAG 2.2 Level AA checks for the HTML and SVG outputs, the structural PDF/UA-2
checks (with measured gaps) for the PDF output, and the EPUB 3 accessibility
checks for the EPUB output. With --format json the reports are a JSON object
{ok, reports}; with --format acr the Accessibility Conformance Report Markdown
artifact is printed. Exit status 1 when any check fails.
"
        }
        "l10n" => {
            "\
selagraph l10n <xliff <file> | import <file> <xliff> [--out <file>] | mf2 <file> --locale <tag> [--diagnostics] [--out <file>] | guide>

Localization interchange. xliff exports the localizable values of a document
as an XLIFF 2.2 document with stable unit and segment identifiers; import
applies the segments' <target> texts back into the document and reports the
applied and unresolved units; mf2 prints the MessageFormat 2 bundle of a
locale (or, with --diagnostics, the diagnostic catalogue bundle); guide prints
the generated localization guide artifact.
"
        }
        "provenance" => {
            "\
selagraph provenance create <file> --target <t> [--out <projection>] [--manifest <file>] [--sign-key <file>] [--ai-used] [--ai-model <name>]... [--ai-purpose <text>] [--human-reviewed]
selagraph provenance verify <manifest.json> [--projection <file>] [--document <file>] [--public-key <file>]

Create and verify signed content provenance manifests: source PID and SHA3-256
hash, component and clause identifiers, generation timestamp, engine version,
projection hash, optional AI-use disclosure, the signature (ML-DSA through the
Extension 7 crypto boundary) and the NISO TRACE / C2PA compatibility mapping.
verify re-checks the manifest shape, the projection and source hashes and the
signature; it prints {valid, signature_verified, checks} and exits 1 when a
check fails.
"
        }
        "help" => {
            "\
selagraph help [verb]

Print the general help, or the usage page of a verb.
"
        }
        _ => return None,
    })
}

fn usage(message: &str) -> ExitCode {
    eprintln!("usage: {message}");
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
    println!("Document verbs:");
    println!("  parse [--locale <tag>] <file>  print the parsed model graph as JSON");
    println!("  check [--format text|json|sarif] [--locale <tag>] [--watch] <file...>");
    println!("                               validate documents against their loaded models");
    println!("  fmt [--check] [--diff] <file...>");
    println!("                               write a document in its canonical form");
    println!("  diff <left> <right> [--format text|json] [--canonical]  semantic diff of two documents (Extension 10)");
    println!("  merge <base> <ours> <theirs> [--out <file>] [--format text|json] [--policy ours|theirs|both]");
    println!("                               three-way merge of two documents against a base");
    println!("  review <file> [--format text|json]  list the review annotations of a document");
    println!("  protect [--locale <tag>] <file> [--target <t>] [--out <file>]  classify, protect, mute and sign a document (Extension 7)");
    println!("  verify-chain [--locale <tag>] <file> [--key <name=material>]  verify the chain anchors of a document");
    println!("  evaluate [--locale <tag>] <file>  evaluate a document and print its graph");
    println!("  materialize [--locale <tag>] <file> --to <target>  project a document through a model's mappings");
    println!("  project [--locale <tag>] <file> --target <t>  project a document to a target on standard output");
    println!(
        "  render [--locale <tag>] <file> --target <t> [--out <dir>] [--watch] [--theme <t>] [--highlight] [--source-map] [--stream]  render a document to a target"
    );
    println!("  convert <file> [--from <surface>] [--to <surface>]  convert between surfaces (sel, asciidoc, markdown, rst, cham, pandoc-json, niso-sts, jats, dita, s1000d, iirds, aas-json, linkml, shacl, owl, xliff)");
    println!("  matrix <file>                print the projection matrix from the loaded models");
    println!(
        "  round-trip <file>            format, reparse and report every difference of the graphs"
    );
    println!("  lock <file>                  resolve model imports and write selagraph.lock");
    println!("  registry <resolve|verify|cache|info> [args]  resolve models, verify the registry and inspect the cache");
    println!("  import <file> [--json]        parse canonical LML (or a .selm profile) and print its canonical form");
    println!(
        "  export <file> [--json]        export a document, model or profile to canonical LML"
    );
    println!("  profile <list|info|validate|model|manifest> [name|file]  inspect and validate canonical LML profiles");
    println!("  evaluator <check|coverage|verdict|evaluate> [--root <dir>]... <file>  delegate to an external evaluator");
    println!("  a11y [--target <html|svg|pdf|epub|all>] [--format text|json|acr] <file>  accessibility conformance checks and ACR report");
    println!("  l10n <xliff|import|mf2|guide> ...  XLIFF 2.2 export/import, MF2 bundles and the localization guide");
    println!("  provenance <create|verify> ...  signed content provenance manifests (NISO TRACE / C2PA compatibility)");
    println!();
    println!("Global options:");
    println!("  --version                    print the engine release version");
    println!(
        "  --abi-version                print the C ABI major version (SELAGRAPH_ABI_VERSION)"
    );
    println!("  --root <dir>                 confine file, base, import and include paths to <dir> (repeatable; default unrestricted)");
    println!("  --registry <dir>             local model registry directory (SELAGRAPH_REGISTRY)");
    println!(
        "  --registry-url <url>         remote model registry base URL (SELAGRAPH_REGISTRY_URL)"
    );
    println!("  --registry-cache <dir>       content-addressed registry cache directory (SELAGRAPH_REGISTRY_CACHE)");
    println!("  --offline                    disable network access (SELAGRAPH_OFFLINE=1)");
    println!();
    println!("Authoring:");
    println!("  new <dir> [--model]          scaffold a new Selagraph project");
    println!("  repl [file]                  evaluate expressions interactively");
    println!("  explain <file> [--expr <expr> | --slot <path>]");
    println!("                               print the evaluation steps and the final value");
    println!();
    println!("Suite and interop:");
    println!("  test --conformance <dir> [--class <c>]  run the conformance suite");
    println!("  lsp [--root <dir>]... [--audit-log <file>]  run the language server over stdin and stdout");
    println!("  mcp [--root <dir>]... [--audit-log <file>]  run the Model Context Protocol server over stdio");
    println!("  completions <bash|zsh|fish>  print a shell completion script");
    println!("  help [verb]                  print the help of a verb");
    println!();
    println!("Specification: https://www.selagraph.org/docs/");
}

#[cfg(test)]
mod tests {
    use super::{verb_help, VERBS};

    #[test]
    fn every_verb_is_named_once() {
        let mut sorted = VERBS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), VERBS.len());
    }

    #[test]
    fn every_verb_has_a_help_page() {
        for verb in VERBS {
            let page = verb_help(verb).unwrap_or_else(|| panic!("the help page of {verb}"));
            assert!(page.contains(verb), "{verb}: {page}");
        }
        assert!(verb_help("nope").is_none());
    }
}

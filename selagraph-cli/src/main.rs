//! The `selagraph` command line.
//!
//! The verbs are the toolchain of Selagraph G5, *The toolchain*: `check`,
//! `fmt`, `evaluate`, `materialize`, `render`, `matrix`, `round-trip`, `lock`,
//! `test` and `lsp`. Each reads the
//! same sealed grammar artifact and the same model registry as every other
//! runtime of the engine — the engine is written once in Rust and the command
//! line is one more consumer of it. `test` runs the conformance suite of
//! Selagraph R8; `check`, `fmt`, `evaluate`, `materialize` and `render` are
//! the document verbs; `lock` resolves model imports and writes the lockfile;
//! `lsp` is the language server over stdin and stdout.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod lsp;

use selagraph::core::{Diagnostic, Document};

/// The verbs of the toolchain.
const VERBS: &[&str] = &[
    "check",
    "fmt",
    "evaluate",
    "materialize",
    "render",
    "matrix",
    "round-trip",
    "lock",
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
        Some("matrix") => run_matrix(&args[1..]),
        Some("round-trip") => run_round_trip(&args[1..]),
        Some("lock") => run_lock(&args[1..]),
        Some("lsp") => lsp::run(),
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
                let static_diagnostics = selagraph::check::check(&document);
                if !static_diagnostics.is_empty() {
                    for diagnostic in &static_diagnostics {
                        println!("{}", format_diagnostic(path, diagnostic));
                    }
                    failed = true;
                    continue;
                }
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
            serde_json::json!({
                "type": row.type_value,
                "model": row.model,
                "projection": row.projection,
                "target": row.target
            })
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
        other => other,
    }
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
    println!("  matrix <file>                print the projection matrix from the loaded models");
    println!(
        "  round-trip <file>            format, reparse and report every difference of the graphs"
    );
    println!("  lock <file>                  resolve model imports and write selagraph.lock");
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

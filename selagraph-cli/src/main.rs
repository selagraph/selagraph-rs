//! The `selagraph` command line.
//!
//! The verbs are the toolchain of Selagraph G5, *The toolchain*: `check`,
//! `fmt`, `evaluate`, `materialize`, `render`, `test` and `lsp`. Each reads the
//! same sealed grammar artifact and the same model registry as every other
//! runtime of the engine — the engine is written once in Rust and the command
//! line is one more consumer of it. `test` runs the conformance suite of
//! Selagraph R8; the other verbs are tracked in selagraph/selagraph#15, and
//! until a verb lands, the verb says so and exits with status 2.

use std::path::Path;
use std::process::ExitCode;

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
        Some("test") => run_test(&args[1..]),
        Some(verb) if VERBS.contains(&verb) => {
            eprintln!("selagraph {verb}: not implemented yet — tracked in selagraph/selagraph#15");
            ExitCode::from(2)
        }
        _ => {
            print_help();
            ExitCode::from(0)
        }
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
                return usage_error();
            };
            directory = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--conformance=") {
            directory = Some(value.to_string());
            index += 1;
        } else {
            return usage_error();
        }
    }
    let Some(directory) = directory else {
        return usage_error();
    };
    let path = Path::new(&directory);
    if !path.is_dir() {
        eprintln!("selagraph test: no conformance directory at `{directory}`");
        return usage_error();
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

fn usage_error() -> ExitCode {
    eprintln!("usage: selagraph test --conformance <dir>");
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
    println!("  check        validate documents against their loaded models");
    println!("  fmt          write a document in its canonical form (--check to verify)");
    println!("  evaluate     evaluate a document and print its graph");
    println!("  materialize  project a document through a model's mappings (--to json|yaml|xml)");
    println!("  render       render a document to a target (--target html|pdf)");
    println!("  test         run the conformance suite (--conformance <dir>)");
    println!("  lsp          run the language server over stdin and stdout");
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

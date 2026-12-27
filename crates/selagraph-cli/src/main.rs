//! The `selagraph` command line.
//!
//! The verbs are the toolchain of Selagraph G5, *The toolchain*: `check`,
//! `fmt`, `evaluate`, `materialize`, `render`, `test` and `lsp`. Each reads the
//! same sealed grammar artifact and the same model registry as every other
//! runtime of the engine. The engine is tracked in selagraph/selagraph#15;
//! until a verb's crate lands, the verb says so and exits with status 2.

use std::process::ExitCode;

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

fn print_help() {
    println!("selagraph — the Selagraph engine");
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
}

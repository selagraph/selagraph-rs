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
fn render_says_it_is_not_implemented() {
    let output = run(&["render", "document.sel"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output).contains("not implemented yet"),
        "{}",
        stderr(&output)
    );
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

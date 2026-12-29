//! The interactive REPL: `selagraph repl [file]`.
//!
//! The REPL evaluates expressions against a loaded document through
//! [`selagraph::eval::evaluate_expression`] — the same evaluator as every
//! other verb. It reads standard input line by line, prints the value of each
//! expression on standard output and the diagnostics of a failing expression
//! on standard error, and keeps the loop alive after an error.
//!
//! An expression may span several lines: a line that leaves a bracket, brace
//! or parenthesis open, ends with a backslash, or ends with a binary operator
//! is continued on the next line (the prompt becomes `...> ` when standard
//! input is a terminal). End of input exits with status 0.
//!
//! The dot commands:
//!
//! * `.type <name>` — describe a type value (`model.describe(<name>)`);
//! * `.load <file>` — load a document (or replace the current one);
//! * `.doc` — print the evaluated graph of the loaded document;
//! * `.help` — print the command list;
//! * `.quit` (or `.exit`) — leave the loop.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;

use selagraph::core::{Diagnostic, Document, Node};
use selagraph::lml::Vocabulary;

/// Run the REPL over standard input and output.
///
/// With a file argument the document is loaded first; a document that does
/// not load prints its diagnostics and exits 1. Without one the REPL starts
/// over an empty document.
pub fn run(args: &[String]) -> ExitCode {
    let mut document = match args {
        [] => empty_document(),
        [file] if !file.starts_with("--") => {
            let path = Path::new(file);
            match crate::load(path) {
                Ok((_, document)) => document,
                Err(diagnostics) => {
                    crate::print_errors(path, &diagnostics);
                    return ExitCode::from(1);
                }
            }
        }
        _ => return crate::usage("selagraph repl [file]"),
    };
    let stdin = std::io::stdin();
    let interactive = stdin.is_terminal();
    let mut input = stdin.lock();
    let stdout = std::io::stdout();
    let mut output = stdout.lock();
    let mut buffer = String::new();
    loop {
        if interactive {
            let prompt = if buffer.is_empty() {
                "selagraph> "
            } else {
                "...> "
            };
            let _ = write!(output, "{prompt}");
            let _ = output.flush();
        }
        let mut line = String::new();
        match input.read_line(&mut line) {
            Ok(0) => {
                if !buffer.trim().is_empty() {
                    evaluate(&document, &buffer, &mut output);
                }
                return ExitCode::from(0);
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("selagraph repl: {error}");
                return ExitCode::from(1);
            }
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if buffer.is_empty() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with('.') {
                match command(trimmed, &mut document, &mut output) {
                    Action::Quit => return ExitCode::from(0),
                    Action::Continue => continue,
                }
            }
        }
        let continued = line.ends_with('\\');
        let content = if continued {
            &line[..line.len() - 1]
        } else {
            line
        };
        if !buffer.is_empty() {
            buffer.push('\n');
        }
        buffer.push_str(content);
        if continued || needs_continuation(&buffer) {
            continue;
        }
        let expression = std::mem::take(&mut buffer);
        evaluate(&document, expression.trim(), &mut output);
    }
}

fn empty_document() -> Document {
    Document {
        root: Node::new("document"),
        vocabulary: Vocabulary::default(),
    }
}

enum Action {
    Continue,
    Quit,
}

fn command(line: &str, document: &mut Document, output: &mut impl Write) -> Action {
    let (name, rest) = match line.split_once(char::is_whitespace) {
        Some((name, rest)) => (name, rest.trim()),
        None => (line, ""),
    };
    match name {
        ".quit" | ".exit" => Action::Quit,
        ".help" => {
            let _ = writeln!(
                output,
                "commands:\n  .type <name>   describe a type value\n  .load <file>   load a document\n  .doc           print the evaluated document\n  .quit          exit the repl\n  .help          print this help\nexpressions are evaluated against the loaded document."
            );
            Action::Continue
        }
        ".doc" => {
            match selagraph::eval::evaluate(document) {
                Ok(evaluated) => {
                    let _ = writeln!(output, "{}", selagraph::projections::to_json(&evaluated));
                }
                Err(diagnostics) => report(&diagnostics),
            }
            Action::Continue
        }
        ".type" => {
            let name = unquote(rest);
            if name.is_empty() {
                eprintln!("usage: .type <name>");
                return Action::Continue;
            }
            let expression = format!("model.describe(\"{}\")", escape_text(&name));
            match selagraph::eval::evaluate_expression(document, &expression) {
                Ok(value) => {
                    let _ = writeln!(
                        output,
                        "{}",
                        serde_json::to_string_pretty(&crate::output::value_json(&value))
                            .unwrap_or_else(|_| selagraph::eval::render_value(&value))
                    );
                }
                Err(diagnostics) => report(&diagnostics),
            }
            Action::Continue
        }
        ".load" => {
            let file = unquote(rest);
            if file.is_empty() {
                eprintln!("usage: .load <file>");
                return Action::Continue;
            }
            let path = Path::new(&file);
            match crate::load(path) {
                Ok((_, loaded)) => {
                    *document = loaded;
                    let _ = writeln!(output, "loaded {file}");
                }
                Err(diagnostics) => crate::print_errors(path, &diagnostics),
            }
            Action::Continue
        }
        other => {
            eprintln!("unknown command: {other} (try .help)");
            Action::Continue
        }
    }
}

fn unquote(text: &str) -> String {
    text.trim().trim_matches('"').trim_matches('\'').to_string()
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

fn evaluate(document: &Document, expression: &str, output: &mut impl Write) {
    if expression.is_empty() {
        return;
    }
    match selagraph::eval::evaluate_expression(document, expression) {
        Ok(value) => {
            let _ = writeln!(output, "{}", crate::output::render_result(&value));
            let _ = output.flush();
        }
        Err(diagnostics) => report(&diagnostics),
    }
}

fn report(diagnostics: &[Diagnostic]) {
    for diagnostic in diagnostics {
        eprintln!("error: {}: {}", diagnostic.code, diagnostic.message);
    }
}

/// Whether the buffered text needs another line: a bracket, brace or
/// parenthesis is still open, or the text ends with a binary operator or a
/// comma.
fn needs_continuation(text: &str) -> bool {
    if unbalanced(text) {
        return true;
    }
    let trimmed = text.trim_end();
    if trimmed.ends_with("|>") || trimmed.ends_with(" and") || trimmed.ends_with(" or") {
        return true;
    }
    matches!(
        trimmed.chars().last(),
        Some('+' | '-' | '*' | '/' | ',' | '=' | '<' | '>' | '|')
    )
}

/// Whether a `(`, `[` or `{` of the text is not closed, ignoring the contents
/// of string literals and backslash escapes.
fn unbalanced(text: &str) -> bool {
    let mut depth = 0isize;
    let mut in_string = false;
    let mut escaped = false;
    for character in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    in_string || depth > 0
}

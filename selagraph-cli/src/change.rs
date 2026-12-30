//! Change, diff and merge of documents: `selagraph diff`, `selagraph merge`
//! and `selagraph review` (Selagraph Extension 10, *Change, diff and
//! review*).
//!
//! The unit of review is the change of a typed graph, not the line of text.
//! Each verb reads whole documents and runs the engine's [`selagraph::change`]
//! over their graphs:
//!
//! * `selagraph diff <left> <right>` — the semantic diff of two documents:
//!   nodes matched by identity, slots by name, one operation per change, in
//!   the canonical order. The exit status is 0 when the graphs are equal and 1
//!   when they differ;
//! * `selagraph merge <base> <ours> <theirs>` — the three-way merge against a
//!   common base. A clean merge prints or writes the merged graph; a conflict
//!   is reported with both sides, nothing is written and the exit status is 1;
//! * `selagraph review <file>` — the review annotations of a document and the
//!   diagnostics of a state outside the four states.
//!
//! Values are written in the locale-neutral JSON form of the graph, so the
//! text of a report is as deterministic as its JSON.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use selagraph::change::{self, Change, Conflict, MergePolicy, ReviewAnnotation};
use selagraph::core::{Diagnostic, Document, Value};

use crate::output::value_json;

/// The output format of the change verbs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    /// One line per change, conflict or annotation.
    Text,
    /// The canonical form: the diff form of Extension 10, the canonical graph
    /// serialization of a merged document, a report object.
    Json,
}

impl Format {
    /// Read a `--format` value: `text` or `json`.
    fn parse(value: &str) -> Option<Self> {
        match value {
            "text" => Some(Format::Text),
            "json" => Some(Format::Json),
            _ => None,
        }
    }
}

/// Read a merge policy: `ours`, `theirs` or `both`.
fn parse_policy(value: &str) -> Option<MergePolicy> {
    match value {
        "ours" => Some(MergePolicy::Ours),
        "theirs" => Some(MergePolicy::Theirs),
        "both" => Some(MergePolicy::Both),
        _ => None,
    }
}

/// The semantic diff of two documents:
/// `selagraph diff <left> <right> [--format text|json] [--canonical] [--locale <tag>]`.
///
/// Nodes are matched by identity and slots by name; every change is one
/// operation, printed in the canonical order (graph order of the result, then
/// the kind, then the slot). The exit status is 0 when the graphs are equal
/// and 1 when they differ; a document that does not parse prints its
/// diagnostics and exits 1.
pub fn run_diff(args: &[String]) -> ExitCode {
    const USAGE: &str =
        "selagraph diff <left> <right> [--format text|json] [--canonical] [--locale <tag>]";
    let mut format = Format::Text;
    let mut locale: Option<String> = None;
    let mut files: Vec<String> = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        match crate::locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return crate::usage(USAGE),
            Ok(None) => {}
        }
        let argument = args[index].as_str();
        if argument == "--format" {
            let Some(value) = args.get(index + 1) else {
                return crate::usage(USAGE);
            };
            match Format::parse(value) {
                Some(parsed) => format = parsed,
                None => return crate::usage(USAGE),
            }
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--format=") {
            match Format::parse(value) {
                Some(parsed) => format = parsed,
                None => return crate::usage(USAGE),
            }
            index += 1;
        } else if argument == "--canonical" {
            format = Format::Json;
            index += 1;
        } else if argument.starts_with("--") {
            return crate::usage(USAGE);
        } else if files.len() < 2 {
            files.push(argument.to_string());
            index += 1;
        } else {
            return crate::usage(USAGE);
        }
    }
    if files.len() != 2 {
        return crate::usage(USAGE);
    }
    let left_file = files[0].clone();
    let right_file = files[1].clone();
    let left_path = Path::new(&left_file);
    let right_path = Path::new(&right_file);
    let left = match load(left_path, locale.as_deref()) {
        Ok(document) => document,
        Err(code) => return code,
    };
    let right = match load(right_path, locale.as_deref()) {
        Ok(document) => document,
        Err(code) => return code,
    };
    let changes = match change::diff(&left, &right) {
        Ok(changes) => changes,
        Err(diagnostics) => {
            print_comparison_diagnostics(
                &left_file,
                &right_file,
                &left,
                &right,
                &diagnostics,
                locale.as_deref(),
            );
            return ExitCode::from(1);
        }
    };
    if format == Format::Json {
        println!("{}", change::canonical_diff(&changes, None, None));
    } else {
        for change in &changes {
            println!("{}", describe_change(change));
        }
    }
    let _ = std::io::stdout().flush();
    if changes.is_empty() {
        ExitCode::from(0)
    } else {
        ExitCode::from(1)
    }
}

/// The three-way merge of two documents against a base:
/// `selagraph merge <base> <ours> <theirs> [--out <file>] [--format text|json] [--policy ours|theirs|both] [--locale <tag>]`.
///
/// A change made on one side only is applied. A change made on both sides to
/// the same node or slot is a conflict: without a policy it is reported with
/// both sides and nothing is written (exit 1); `--policy ours|theirs|both`
/// resolves it and records the resolution on its conflict node. A clean merge
/// prints the merged document on standard output, or writes it to `--out`,
/// and exits 0: in the canonical graph serialization with `--format json`,
/// else in the graph's text projection.
pub fn run_merge(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph merge <base> <ours> <theirs> [--out <file>] [--format text|json] [--policy ours|theirs|both] [--locale <tag>]";
    let mut format = Format::Text;
    let mut locale: Option<String> = None;
    let mut out: Option<String> = None;
    let mut policy: Option<MergePolicy> = None;
    let mut files: Vec<String> = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        match crate::locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return crate::usage(USAGE),
            Ok(None) => {}
        }
        let argument = args[index].as_str();
        if argument == "--format" {
            let Some(value) = args.get(index + 1) else {
                return crate::usage(USAGE);
            };
            match Format::parse(value) {
                Some(parsed) => format = parsed,
                None => return crate::usage(USAGE),
            }
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--format=") {
            match Format::parse(value) {
                Some(parsed) => format = parsed,
                None => return crate::usage(USAGE),
            }
            index += 1;
        } else if argument == "--out" || argument == "-o" {
            let Some(value) = args.get(index + 1) else {
                return crate::usage(USAGE);
            };
            out = Some(value.clone());
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--out=") {
            out = Some(value.to_string());
            index += 1;
        } else if argument == "--policy" {
            let Some(value) = args.get(index + 1) else {
                return crate::usage(USAGE);
            };
            match parse_policy(value) {
                Some(parsed) => policy = Some(parsed),
                None => return crate::usage(USAGE),
            }
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--policy=") {
            match parse_policy(value) {
                Some(parsed) => policy = Some(parsed),
                None => return crate::usage(USAGE),
            }
            index += 1;
        } else if argument.starts_with("--") {
            return crate::usage(USAGE);
        } else if files.len() < 3 {
            files.push(argument.to_string());
            index += 1;
        } else {
            return crate::usage(USAGE);
        }
    }
    if files.len() != 3 {
        return crate::usage(USAGE);
    }
    let base_file = files[0].clone();
    let ours_file = files[1].clone();
    let theirs_file = files[2].clone();
    let base = match load(Path::new(&base_file), locale.as_deref()) {
        Ok(document) => document,
        Err(code) => return code,
    };
    let ours = match load(Path::new(&ours_file), locale.as_deref()) {
        Ok(document) => document,
        Err(code) => return code,
    };
    let theirs = match load(Path::new(&theirs_file), locale.as_deref()) {
        Ok(document) => document,
        Err(code) => return code,
    };
    // The engine's merge compares each side against the base with the diff; a
    // side whose root type differs cannot be compared and the merge would
    // return the base graph with no conflict. Compare first so a side is never
    // dropped silently.
    for (side_file, side) in [(&ours_file, &ours), (&theirs_file, &theirs)] {
        if let Err(diagnostics) = change::diff(&base, side) {
            print_comparison_diagnostics(
                &base_file,
                side_file,
                &base,
                side,
                &diagnostics,
                locale.as_deref(),
            );
            return ExitCode::from(1);
        }
    }
    let result = change::merge(&base, &ours, &theirs, policy);
    let unresolved: Vec<&Conflict> = result
        .conflicts
        .iter()
        .filter(|conflict| conflict.resolution.is_none())
        .collect();
    if !unresolved.is_empty() {
        match format {
            Format::Text => {
                for conflict in &unresolved {
                    println!("{}", describe_conflict(conflict));
                }
            }
            Format::Json => println!("{}", conflicts_json(&unresolved)),
        }
        let _ = std::io::stdout().flush();
        return ExitCode::from(1);
    }
    for conflict in result
        .conflicts
        .iter()
        .filter(|conflict| conflict.resolution.is_some())
    {
        let policy_name = conflict
            .resolution
            .map(MergePolicy::as_str)
            .unwrap_or_default();
        eprintln!(
            "resolved {} policy: {policy_name}",
            describe_conflict(conflict)
        );
    }
    let text = match format {
        Format::Text => selagraph::projections::to_text(&result.document),
        Format::Json => merged_json(&result.document),
    };
    emit("merge", &text, out.as_deref())
}

/// The review annotations of a document:
/// `selagraph review <file> [--format text|json] [--locale <tag>]`.
///
/// Every annotation is printed with its reviewer, date, target, state and
/// text; a state outside `open`, `accepted`, `rejected` and `resolved` (or a
/// missing state) is reported as the diagnostic `SG-Diff-003` on standard
/// error and exits 1.
pub fn run_review(args: &[String]) -> ExitCode {
    const USAGE: &str = "selagraph review <file> [--format text|json] [--locale <tag>]";
    let mut format = Format::Text;
    let mut locale: Option<String> = None;
    let mut file: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        match crate::locale_option(args, index) {
            Ok(Some((tag, consumed))) => {
                locale = Some(tag);
                index += consumed;
                continue;
            }
            Err(()) => return crate::usage(USAGE),
            Ok(None) => {}
        }
        let argument = args[index].as_str();
        if argument == "--format" {
            let Some(value) = args.get(index + 1) else {
                return crate::usage(USAGE);
            };
            match Format::parse(value) {
                Some(parsed) => format = parsed,
                None => return crate::usage(USAGE),
            }
            index += 2;
        } else if let Some(value) = argument.strip_prefix("--format=") {
            match Format::parse(value) {
                Some(parsed) => format = parsed,
                None => return crate::usage(USAGE),
            }
            index += 1;
        } else if argument.starts_with("--") {
            return crate::usage(USAGE);
        } else if file.is_none() {
            file = Some(argument.to_string());
            index += 1;
        } else {
            return crate::usage(USAGE);
        }
    }
    let Some(file) = file else {
        return crate::usage(USAGE);
    };
    let path = Path::new(&file);
    let document = match load(path, locale.as_deref()) {
        Ok(document) => document,
        Err(code) => return code,
    };
    let annotations = change::review_annotations(&document);
    match format {
        Format::Text => {
            for annotation in &annotations {
                println!("{}", describe_review(annotation));
            }
        }
        Format::Json => println!("{}", reviews_json(&annotations)),
    }
    let _ = std::io::stdout().flush();
    let diagnostics = change::validate_review_annotations(&document);
    if diagnostics.is_empty() {
        return ExitCode::from(0);
    }
    let effective = crate::diagnostic_locale(locale.as_deref(), Some(&document));
    crate::print_errors_in(path, &diagnostics, &effective);
    ExitCode::from(1)
}

/// Read and parse a document, printing its diagnostics on standard error in
/// `locale` (English where the verb names none) when it does not load.
fn load(path: &Path, locale: Option<&str>) -> Result<Document, ExitCode> {
    match crate::load(path) {
        Ok((_, document)) => Ok(document),
        Err(diagnostics) => {
            crate::print_errors_in(path, &diagnostics, locale.unwrap_or("en"));
            Err(ExitCode::from(1))
        }
    }
}

/// Print the diagnostics of a comparison of two documents, each under the
/// file whose root the diagnostic's span belongs to (`SG-Diff-004` carries
/// the span of the left root, else of the right one).
fn print_comparison_diagnostics(
    left_file: &str,
    right_file: &str,
    left: &Document,
    right: &Document,
    diagnostics: &[Diagnostic],
    locale: Option<&str>,
) {
    let left_span = left.root.type_span_or_span();
    let right_span = right.root.type_span_or_span();
    let mut left_diagnostics = Vec::new();
    let mut right_diagnostics = Vec::new();
    for diagnostic in diagnostics {
        if left_span.is_some() && diagnostic.span == left_span {
            left_diagnostics.push(diagnostic.clone());
        } else if right_span.is_some() && diagnostic.span == right_span {
            right_diagnostics.push(diagnostic.clone());
        } else {
            left_diagnostics.push(diagnostic.clone());
        }
    }
    let locale = locale.unwrap_or("en");
    if !left_diagnostics.is_empty() {
        crate::print_errors_in(Path::new(left_file), &left_diagnostics, locale);
    }
    if !right_diagnostics.is_empty() {
        crate::print_errors_in(Path::new(right_file), &right_diagnostics, locale);
    }
}

/// One change operation as one line: the kind, the target and the values.
fn describe_change(change: &Change) -> String {
    match change {
        Change::NodeAdded { target, type_value } => {
            format!("node-added target: {target} type: {type_value}")
        }
        Change::NodeRemoved { target } => format!("node-removed target: {target}"),
        Change::SlotChanged {
            target,
            slot,
            from,
            to,
        } => format!(
            "slot-changed target: {target} slot: {slot} from: {} to: {}",
            display_value(from),
            display_value(to)
        ),
        Change::ContentChanged { target } => format!("content-changed target: {target}"),
    }
}

/// A conflict as one line naming the node, the slot and both sides.
fn describe_conflict(conflict: &Conflict) -> String {
    let mut line = format!("conflict {} target: {}", conflict.id, conflict.target);
    if let Some(slot) = &conflict.slot {
        line.push_str(&format!(" slot: {slot}"));
    }
    line.push_str(&format!(
        " ours: {} theirs: {}",
        display_value(&conflict.ours),
        display_value(&conflict.theirs)
    ));
    line
}

/// The conflicts of a merge as a JSON report: `{"conflicts":[…]}`, each
/// conflict its identifier, target, slot, both sides and its resolution.
fn conflicts_json(conflicts: &[&Conflict]) -> String {
    let entries: Vec<serde_json::Value> = conflicts
        .iter()
        .map(|conflict| conflict_json(conflict))
        .collect();
    serde_json::to_string(&serde_json::json!({ "conflicts": entries }))
        .unwrap_or_else(|_| "{\"conflicts\":[]}".to_string())
}

/// A conflict as a JSON object.
fn conflict_json(conflict: &Conflict) -> serde_json::Value {
    serde_json::json!({
        "id": conflict.id,
        "target": conflict.target,
        "slot": conflict.slot,
        "ours": value_json(&conflict.ours),
        "theirs": value_json(&conflict.theirs),
        "resolution": conflict.resolution.map(MergePolicy::as_str),
    })
}

/// The review annotations of a document as a JSON object: `{"reviews":[…]}`
/// with the path, reviewer, date, target, state and text of each annotation.
fn reviews_json(annotations: &[ReviewAnnotation]) -> String {
    let entries: Vec<serde_json::Value> = annotations
        .iter()
        .map(|annotation| {
            serde_json::json!({
                "path": annotation.path,
                "reviewer": annotation.reviewer,
                "date": annotation.date,
                "target": annotation.target,
                "state": annotation.state,
                "text": annotation.text,
            })
        })
        .collect();
    serde_json::to_string(&serde_json::json!({ "reviews": entries }))
        .unwrap_or_else(|_| "{\"reviews\":[]}".to_string())
}

/// One review annotation as one line: its path, then the fields it carries.
fn describe_review(annotation: &ReviewAnnotation) -> String {
    let mut line = format!("review {}", annotation.path);
    for (name, value) in [
        ("reviewer", &annotation.reviewer),
        ("date", &annotation.date),
        ("target", &annotation.target),
        ("state", &annotation.state),
        ("text", &annotation.text),
    ] {
        if let Some(value) = value {
            line.push_str(&format!(" {name}: {}", display_text(value)));
        }
    }
    line
}

/// The canonical graph serialization of a merged document.
fn merged_json(document: &Document) -> String {
    selagraph::canonical::canonical(document)
}

/// A graph value in its locale-neutral JSON form.
fn display_value(value: &Value) -> String {
    serde_json::to_string(&value_json(value)).unwrap_or_default()
}

/// A text field of a report as a JSON string.
fn display_text(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| format!("\"{text}\""))
}

/// Write `text` to `out`, or to standard output; writing to `out` prints the
/// path of the file.
fn emit(verb: &str, text: &str, out: Option<&str>) -> ExitCode {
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
                eprintln!("selagraph {verb}: {error}");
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

#[cfg(test)]
mod tests {
    use super::*;
    use selagraph::core::Node;

    #[test]
    fn a_change_is_one_line_with_its_kind_target_and_values() {
        assert_eq!(
            describe_change(&Change::NodeAdded {
                target: "document.#clause-7".to_string(),
                type_value: "probe.clause".to_string(),
            }),
            "node-added target: document.#clause-7 type: probe.clause"
        );
        assert_eq!(
            describe_change(&Change::NodeRemoved {
                target: "document.#clause-8".to_string(),
            }),
            "node-removed target: document.#clause-8"
        );
        assert_eq!(
            describe_change(&Change::SlotChanged {
                target: "document.#clause-7".to_string(),
                slot: "obligation".to_string(),
                from: Value::Text("recommended".to_string()),
                to: Value::Text("normative".to_string()),
            }),
            "slot-changed target: document.#clause-7 slot: obligation from: \"recommended\" to: \"normative\""
        );
        assert_eq!(
            describe_change(&Change::ContentChanged {
                target: "document.note".to_string(),
            }),
            "content-changed target: document.note"
        );
    }

    #[test]
    fn a_conflict_names_both_sides() {
        let conflict = Conflict {
            id: "conflict-1".to_string(),
            target: "document.#clause-7".to_string(),
            slot: Some("obligation".to_string()),
            ours: Value::Text("normative".to_string()),
            theirs: Value::Text("may".to_string()),
            resolution: None,
        };
        assert_eq!(
            describe_conflict(&conflict),
            "conflict conflict-1 target: document.#clause-7 slot: obligation ours: \"normative\" theirs: \"may\""
        );
        assert_eq!(
            conflict_json(&conflict),
            serde_json::json!({
                "id": "conflict-1",
                "target": "document.#clause-7",
                "slot": "obligation",
                "ours": "normative",
                "theirs": "may",
                "resolution": null,
            })
        );
    }

    #[test]
    fn a_merge_policy_parses_its_three_names() {
        assert_eq!(parse_policy("ours"), Some(MergePolicy::Ours));
        assert_eq!(parse_policy("theirs"), Some(MergePolicy::Theirs));
        assert_eq!(parse_policy("both"), Some(MergePolicy::Both));
        assert_eq!(parse_policy("mine"), None);
    }

    #[test]
    fn a_review_annotation_is_one_line_with_its_fields() {
        let annotation = ReviewAnnotation {
            path: "document.#review-1".to_string(),
            reviewer: Some("ISO".to_string()),
            date: Some("20170101".to_string()),
            target: Some("#change-1".to_string()),
            state: Some("open".to_string()),
            text: Some("A note.".to_string()),
            span: None,
            state_span: None,
        };
        assert_eq!(
            describe_review(&annotation),
            "review document.#review-1 reviewer: \"ISO\" date: \"20170101\" target: \"#change-1\" state: \"open\" text: \"A note.\""
        );
    }

    #[test]
    fn a_merged_document_serializes_to_its_canonical_graph() {
        let mut document = Document {
            root: Node::new("document"),
            vocabulary: selagraph::lml::Vocabulary::default(),
        };
        document
            .root
            .slots
            .insert("title".to_string(), Value::Text("Merged".to_string()));
        assert_eq!(
            merged_json(&document),
            "{\"type\":\"document\",\"slots\":{\"title\":\"Merged\"},\"content\":[]}"
        );
    }
}

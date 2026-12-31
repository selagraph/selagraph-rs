//! The CHAM document surface (Selagraph Extension 2, *CHAM*; Extension 8,
//! *CHAM*).
//!
//! CHAM, Classical Han with Annotations Markup, is written in the native
//! syntax with the annotation markup of Extension 8: the hierarchy nodes
//! (`cham.book`, `cham.piece`, `cham.part`), the frontmatter, the text blocks
//! with markers (`{1}學{/1}`), the annotation entries (`{1|pron|學而|xué ér}`)
//! and the typed annotation nodes. [`import`] reads a CHAM text through the
//! surface — it checks the annotation markup for malformed surface text
//! (`SG-Surface-001`, R3) and ensures the CHAM profile is imported with
//! `use cham` — and [`write()`] projects a model graph back to CHAM text.

use std::fmt::Write as _;

use crate::core::{child_path, Diagnostic, Document, Node, Span, Value};
use crate::interop::ConvertOutput;
use crate::projections::Loss;

/// Read a CHAM document through its surface into the native Selagraph text.
///
/// The CHAM text is the native syntax with the annotation markup of
/// Extension 8. A malformed marker or entry, or an unclosed brace span, is
/// reported as `SG-Surface-001` (R3); the text is not converted.
pub fn import(source: &str) -> Result<ConvertOutput, Vec<Diagnostic>> {
    let diagnostics = validate_cham_text(source);
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    let text = if declares_cham(source) {
        source.to_string()
    } else {
        format!("use cham\n\n{source}")
    };
    Ok(ConvertOutput {
        text,
        losses: Vec::new(),
        diagnostics: Vec::new(),
    })
}

/// Whether the source already carries a `use cham` declaration.
fn declares_cham(source: &str) -> bool {
    for line in source.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("use ") else {
            continue;
        };
        if let Some(statement) = crate::lml::parse_use_statement(rest.trim()) {
            if statement.module == "cham" {
                return true;
            }
        }
    }
    false
}

/// Check the annotation markup of a CHAM text: every brace span is closed,
/// every marker identifier opens and closes in its block, and every span that
/// looks like a marker or an entry is one.
fn validate_cham_text(source: &str) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let chars: Vec<char> = source.chars().collect();
    let mut index = 0usize;
    let mut open_generic = 0usize;
    let mut in_quotes = false;
    while index < chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == '"' {
            in_quotes = !in_quotes;
            index += 1;
            continue;
        }
        if in_quotes {
            index += 1;
            continue;
        }
        if chars[index] == '}' {
            if open_generic > 0 {
                open_generic -= 1;
                index += 1;
                continue;
            }
            diagnostics.push(surface_error(
                source,
                index,
                1,
                "the CHAM text has a `}` with no opening `{`".to_string(),
            ));
            index += 1;
            continue;
        }
        if chars[index] != '{' {
            index += 1;
            continue;
        }
        let Some(close) = crate::interop::inline::matching_brace(&chars, index) else {
            diagnostics.push(surface_error(
                source,
                index,
                1,
                "the CHAM text has an unclosed `{`".to_string(),
            ));
            break;
        };
        let inner: String = chars[index + 1..close].iter().collect();
        let trimmed = inner.trim();
        let span_len = close + 1 - index;
        if crate::annotation::parse_marker_token(&inner).is_some()
            || crate::annotation::is_entry(&inner)
        {
            index = close + 1;
            continue;
        }
        let looks_like_marker = trimmed
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit() || c == '/')
            || (trimmed.contains('|')
                && !trimmed.starts_with("type:")
                && !trimmed.starts_with("type ")
                && !trimmed.contains("type:"));
        if looks_like_marker {
            diagnostics.push(surface_error(
                source,
                index,
                span_len,
                format!("the CHAM marker or entry `{{{trimmed}}}` is malformed"),
            ));
            index = close + 1;
            continue;
        }
        // A native Selagraph brace construct (a block, a map or an
        // expression): scan its body for the markers and entries it holds.
        open_generic += 1;
        index += 1;
    }
    if !diagnostics.is_empty() {
        return diagnostics;
    }
    if let Err(errors) = crate::annotation::read_text_blocks(source) {
        for error in errors {
            let id = error.value.clone().unwrap_or_default();
            let at = error.span.map(|span| span.start).unwrap_or(0);
            diagnostics.push(surface_error(
                source,
                char_index_of(source, at),
                1,
                format!("the CHAM marker `{id}` is not closed"),
            ));
        }
    }
    diagnostics
}

fn char_index_of(source: &str, byte: usize) -> usize {
    source[..byte.min(source.len())].chars().count()
}

fn surface_error(source: &str, char_index: usize, length: usize, message: String) -> Diagnostic {
    let byte_start = source
        .char_indices()
        .nth(char_index)
        .map(|(index, _)| index)
        .unwrap_or(source.len());
    let byte_end = source
        .char_indices()
        .nth(char_index + length.max(1))
        .map(|(index, _)| index)
        .unwrap_or(source.len());
    let span = Span::from_offsets(source, byte_start, byte_end);
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Surface-001".to_string(),
        path: "document".to_string(),
        slot: None,
        value: None,
        message: format!("line {}: {message}", span.line),
        span: Some(span),
    }
}

// --- projection -------------------------------------------------------------

/// The state of one CHAM projection: the text written so far and the loss
/// report.
#[derive(Default)]
struct Export {
    out: String,
    losses: Vec<Loss>,
}

impl Export {
    fn loss(&mut self, path: impl Into<String>, reason: impl Into<String>) {
        self.losses.push(Loss {
            path: path.into(),
            reason: reason.into(),
        });
    }
}

/// Project a model graph to CHAM text, reporting the constructs the surface
/// cannot carry.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    let mut export = Export::default();
    write_root(document, &mut export);
    (export.out, export.losses)
}

fn write_root(document: &Document, export: &mut Export) {
    let root = &document.root;
    if root.type_value == "document" {
        let mut wrote_use = false;
        for value in &root.content {
            if let Value::Node(child) = value {
                if child.type_value == "use" {
                    let text = content_text(child);
                    if !text.trim().is_empty() {
                        export.out.push_str(&format!("use {}\n", text.trim()));
                        wrote_use = true;
                    }
                }
            }
        }
        if wrote_use {
            export.out.push('\n');
        } else {
            export.out.push_str("use cham\n\n");
        }
        let mut wrote_slot = false;
        for (slot, value) in &root.slots {
            if let Some(line) = render_slot(slot, value, export, "document") {
                export.out.push_str(&line);
                export.out.push('\n');
                wrote_slot = true;
            }
        }
        if wrote_slot {
            export.out.push('\n');
        }
        for value in &root.content {
            if let Value::Node(child) = value {
                if child.type_value == "use" {
                    continue;
                }
                let path = child_path("document", child);
                write_node_at(child, &path, 0, export);
                export.out.push('\n');
            } else if let Value::Text(text) = value {
                let mut line = String::new();
                write_text(text, &mut line);
                if !line.trim().is_empty() {
                    export.out.push_str(line.trim_end());
                    export.out.push_str("\n\n");
                }
            }
        }
        return;
    }
    write_node_at(root, "document", 0, export);
    export.out.push('\n');
}

fn write_node_at(node: &Node, path: &str, level: usize, export: &mut Export) {
    let pad = "  ".repeat(level);
    if let Some(depth) = node.slots.get("depth").and_then(|value| match value {
        Value::Number(number) => Some(*number as usize),
        _ => None,
    }) {
        let tildes = "~".repeat(depth.clamp(2, 6));
        let title = match node.slots.get("title") {
            Some(Value::Text(title)) => title.trim().to_string(),
            Some(Value::Localized(map)) => map
                .values()
                .next()
                .map(|title| title.trim().to_string())
                .unwrap_or_default(),
            _ => String::new(),
        };
        if title.is_empty() {
            export.out.push_str(&format!("{pad}{tildes}\n"));
        } else {
            export.out.push_str(&format!("{pad}{tildes} {title}\n"));
        }
        export
            .out
            .push_str(&format!("{pad}type: {}\n", node.type_value));
        if let Some(id) = &node.id {
            export.out.push_str(&format!("{pad}id: {id}\n"));
        }
        for (slot, value) in &node.slots {
            if matches!(slot.as_str(), "depth" | "title") {
                continue;
            }
            if let Some(line) = render_slot(slot, value, export, path) {
                export.out.push_str(&format!("{pad}{line}\n"));
            }
        }
        if !node.content.is_empty() {
            export.out.push('\n');
        }
        write_content(node, path, level, export);
        return;
    }
    export.out.push_str(&format!("{pad}{{\n"));
    let inner = "  ".repeat(level + 1);
    export
        .out
        .push_str(&format!("{inner}type: {}\n", node.type_value));
    if let Some(id) = &node.id {
        export.out.push_str(&format!("{inner}id: {id}\n"));
    }
    for (slot, value) in &node.slots {
        if let Some(line) = render_slot(slot, value, export, path) {
            export.out.push_str(&format!("{inner}{line}\n"));
        }
    }
    if !node.content.is_empty() {
        export.out.push('\n');
    }
    write_content(node, path, level + 1, export);
    export.out.push_str(&format!("{pad}}}\n"));
}

/// Write the content values of a node: text runs and markers form paragraphs,
/// bracket entries stand on their own lines, and typed nodes are written as
/// nested blocks.
fn write_content(node: &Node, path: &str, level: usize, export: &mut Export) {
    let pad = "  ".repeat(level);
    let mut current = String::new();
    let mut wrote_any = false;
    let mut previous_was_text = false;
    for value in &node.content {
        match value {
            Value::Text(text) => {
                if previous_was_text && !current.is_empty() {
                    flush_text(&mut current, &pad, export, &mut wrote_any);
                }
                write_text(text, &mut current);
                previous_was_text = true;
            }
            Value::Node(child) if is_marker(child) => {
                current.push_str(&render_marker(child));
                previous_was_text = false;
            }
            Value::Node(child) if is_bracket_entry(child) => {
                flush_text(&mut current, &pad, export, &mut wrote_any);
                if wrote_any {
                    export.out.push('\n');
                }
                export.out.push_str(&pad);
                export.out.push_str(&render_entry(child));
                export.out.push('\n');
                wrote_any = true;
                previous_was_text = false;
            }
            Value::Node(child) => {
                flush_text(&mut current, &pad, export, &mut wrote_any);
                if wrote_any {
                    export.out.push('\n');
                }
                let child_path = child_path(path, child);
                write_node_at(child, &child_path, level, export);
                wrote_any = true;
                previous_was_text = false;
            }
            other => {
                export.loss(
                    path.to_string(),
                    format!("the value `{other:?}` has no CHAM text form"),
                );
            }
        }
    }
    flush_text(&mut current, &pad, export, &mut wrote_any);
}

/// Write an inline text buffer as a paragraph chunk indented to the level of
/// its node.
fn flush_text(current: &mut String, pad: &str, export: &mut Export, wrote_any: &mut bool) {
    let text = std::mem::take(current);
    let text = text.trim_end();
    if text.is_empty() {
        return;
    }
    if *wrote_any {
        export.out.push('\n');
    }
    for line in text.split('\n') {
        if line.is_empty() {
            export.out.push('\n');
        } else {
            export.out.push_str(pad);
            export.out.push_str(line);
            export.out.push('\n');
        }
    }
    *wrote_any = true;
}

fn is_marker(node: &Node) -> bool {
    node.type_value.rsplit('.').next() == Some("marker")
        && matches!(node.slots.get("target"), Some(Value::Text(_)))
        && matches!(node.slots.get("text"), Some(Value::Text(_)))
}

fn render_marker(node: &Node) -> String {
    let target = match node.slots.get("target") {
        Some(Value::Text(target)) => target.clone(),
        _ => String::new(),
    };
    let text = match node.slots.get("text") {
        Some(Value::Text(text)) => text.clone(),
        _ => String::new(),
    };
    format!("{{{target}}}{text}{{/{target}}}")
}

fn is_bracket_entry(node: &Node) -> bool {
    node.type_value.rsplit('.').next() == Some("annotation")
        && node.slots.contains_key("parameters")
        && matches!(node.slots.get("target"), Some(Value::Text(_)))
        && matches!(node.slots.get("kind"), Some(Value::Text(_)))
}

fn render_entry(node: &Node) -> String {
    let target = match node.slots.get("target") {
        Some(Value::Text(target)) => target.clone(),
        _ => String::new(),
    };
    let kind = match node.slots.get("kind") {
        Some(Value::Text(kind)) => kind.clone(),
        _ => String::new(),
    };
    let mut segments = vec![target, kind];
    if let Some(Value::List(parameters)) = node.slots.get("parameters") {
        for parameter in parameters {
            if let Value::Text(text) = parameter {
                segments.push(text.clone());
            }
        }
    }
    format!("{{{}}}", segments.join("|"))
}

fn write_text(text: &str, out: &mut String) {
    out.push_str(&crate::interop::inline::unescape_sel(text));
}

fn content_text(node: &Node) -> String {
    node.content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn render_slot(slot: &str, value: &Value, export: &mut Export, path: &str) -> Option<String> {
    match value {
        Value::Node(child) => {
            export.loss(
                format!("{path}.{slot}"),
                "a node value of a slot has no CHAM text form",
            );
            let _ = child;
            None
        }
        other => Some(format!("{slot}: {}", render_value(other))),
    }
}

fn render_value(value: &Value) -> String {
    match value {
        Value::Text(text) => crate::interop::inline::quote_sel_value(text),
        Value::Number(number) => render_number(*number),
        Value::Boolean(boolean) => boolean.to_string(),
        Value::Nil => "nil".to_string(),
        Value::Reference(reference) => {
            if reference.starts_with('#') {
                reference.clone()
            } else {
                format!("#{reference}")
            }
        }
        Value::Expression(expression) => format!("= {expression}"),
        Value::List(items) => format!(
            "[{}]",
            items
                .iter()
                .map(render_value)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Map(map) => format!(
            "{{ {} }}",
            map.iter()
                .map(|(key, value)| format!("{key}: {}", render_value(value)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Localized(map) => format!(
            "{{ {} }}",
            map.iter()
                .map(|(locale, text)| {
                    format!(
                        "{locale}: {}",
                        crate::interop::inline::quote_sel_string(text)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Quantity(quantity) => quantity.render(),
        Value::Temporal(temporal) => temporal.render(),
        Value::Interval(interval) => interval.render(),
        Value::Version(version) => version.render(),
        Value::Formula(formula) => formula.render(),
        Value::Node(child) => render_node_inline(child),
    }
}

fn render_node_inline(node: &Node) -> String {
    let mut out = String::new();
    let _ = write!(out, "{{ type: {} }}", node.type_value);
    out
}

fn render_number(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

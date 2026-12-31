//! The reStructuredText projection of a model graph (Selagraph Extension 2,
//! *Document surfaces*; R2, *Rosetta*).
//!
//! [`write()`] projects a model graph to reStructuredText and returns the loss
//! report: every slot, type or inline construct the surface cannot carry is
//! named by path.

use std::collections::BTreeSet;

use crate::core::{child_path, Document, Node, Value};
use crate::interop::inline::{self, Construct, Span};
use crate::projections::Loss;

/// The state of one reStructuredText projection: the text written so far, the
/// loss report, the footnote definitions to append and the footnote labels
/// written.
#[derive(Default)]
struct Export {
    out: String,
    losses: Vec<Loss>,
    footnotes: Vec<(String, String)>,
    labels: BTreeSet<String>,
}

impl Export {
    fn loss(&mut self, path: impl Into<String>, reason: impl Into<String>) {
        self.losses.push(Loss {
            path: path.into(),
            reason: reason.into(),
        });
    }
}

/// Project a model graph to reStructuredText, reporting the constructs the
/// surface cannot carry.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    let mut export = Export::default();
    write_root(document, &mut export);
    let footnotes = std::mem::take(&mut export.footnotes);
    if !footnotes.is_empty() {
        export.out.push('\n');
        for (label, converted) in footnotes {
            export.out.push_str(&format!(".. [{label}] {converted}\n"));
        }
    }
    (export.out, export.losses)
}

fn write_root(document: &Document, export: &mut Export) {
    let root = &document.root;
    for (slot, value) in &root.slots {
        match slot.as_str() {
            "title" => {
                if let Some(text) = value_text(value) {
                    let converted = sel_inline_to_rst(&text, export, "document.title");
                    let plain = inline::unescape_sel(&converted);
                    let underline = "=".repeat(plain.chars().count().max(3));
                    export
                        .out
                        .push_str(&format!("{converted}\n{underline}\n\n"));
                }
            }
            _ => export.loss(
                format!("document.{slot}"),
                "reStructuredText has no document metadata slot for this value",
            ),
        }
    }
    write_values(&root.content, "document", export);
}

fn write_values(values: &[Value], path: &str, export: &mut Export) {
    for value in values {
        match value {
            Value::Text(text) => {
                let converted = sel_inline_to_rst(text, export, path);
                for line in converted.split('\n') {
                    export.out.push_str(&protect_rst_line(line));
                    export.out.push('\n');
                }
                export.out.push('\n');
            }
            Value::Node(node) => {
                let child = child_path(path, node);
                write_block(node, &child, export);
            }
            Value::List(items) => write_values(items, path, export),
            Value::Map(map) => {
                for item in map.values() {
                    write_values(std::slice::from_ref(item), path, export);
                }
            }
            Value::Reference(reference) => {
                export.out.push_str(&format!(".. _{reference}:\n\n"));
            }
            Value::Expression(expression) => export.loss(
                path.to_string(),
                format!("the expression `= {expression}` has no reStructuredText equivalent"),
            ),
            other => {
                if let Some(text) = value_text(other) {
                    export.out.push_str(&format!("{text}\n\n"));
                }
            }
        }
    }
}

fn write_block(node: &Node, path: &str, export: &mut Export) {
    let leaf = node
        .type_value
        .rsplit('.')
        .next()
        .unwrap_or(&node.type_value);
    if leaf == "use" {
        if content_text(node).trim() != "iso-standard" {
            export.loss(
                path.to_string(),
                "the model import `use` has no reStructuredText equivalent",
            );
        }
        return;
    }
    if leaf == "include" {
        match crate::interop::include_spec(node) {
            Some(spec) => {
                if let Some(alias) = spec.alias {
                    export.loss(
                        path.to_string(),
                        format!("a reStructuredText include carries no anchor alias `{alias}`"),
                    );
                }
                export
                    .out
                    .push_str(&format!(".. include:: {}\n\n", spec.path));
            }
            None => export.loss(path.to_string(), "the include names no path"),
        }
        return;
    }
    if node.slots.contains_key("depth") {
        write_section(node, path, export);
        return;
    }
    match leaf {
        "table" => write_table(node, path, export),
        "code" | "verbatim" | "pseudocode" | "diagram" | "output" => {
            write_code(node, leaf, path, export)
        }
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" | "example" => {
            write_admonition(node, leaf, path, export)
        }
        "figure" | "image" => write_figure(node, leaf, path, export),
        "quote" => write_quote(node, path, export),
        "raw" => write_raw(node, path, export),
        _ if node.type_value == "relaton.bibliographic-item" => {
            write_bibliography_entry(node, path, export)
        }
        _ => {
            if let Some(Value::Text(format)) = node.slots.get("format") {
                if format == "table" {
                    write_table(node, path, export);
                    return;
                }
            }
            if leaf == "list" {
                write_list(node, path, export);
                return;
            }
            write_fallback(node, path, export, &node.type_value);
        }
    }
}

fn write_fallback(node: &Node, path: &str, export: &mut Export, kind: &str) {
    export.loss(
        path.to_string(),
        format!(
            "the typed block `{kind}` has no reStructuredText equivalent; its content is written as paragraphs"
        ),
    );
    write_values(&node.content, path, export);
}

/// The overline character of a section depth (2 to 6).
fn section_char(depth: usize) -> char {
    match depth {
        2 => '-',
        3 => '~',
        4 => '^',
        5 => '"',
        _ => '\'',
    }
}

fn write_section(node: &Node, path: &str, export: &mut Export) {
    let depth = match node.slots.get("depth") {
        Some(Value::Number(number)) => *number as usize,
        _ => 2,
    };
    let clamped = depth.clamp(2, 6);
    let mut title = slot_text(node, "title").unwrap_or_default();
    if depth > 6 {
        export.loss(
            path.to_string(),
            format!("the heading exceeds depth six by {}", depth - 6),
        );
    }
    if title.trim().is_empty() {
        title = node
            .type_value
            .rsplit('.')
            .next()
            .unwrap_or(&node.type_value)
            .to_string();
        export.loss(
            path.to_string(),
            "an untitled heading cannot be written in reStructuredText; its type is written as the heading",
        );
    }
    let converted = sel_inline_to_rst(&title, export, &format!("{path}.title"));
    let plain = inline::unescape_sel(&converted);
    let (derived, region) = crate::interop::ast::Block::heading_type(&plain, clamped);
    if derived != node.type_value {
        export.loss(
            path.to_string(),
            format!(
                "the section type `{}` is not carried by a reStructuredText heading (read back as `{derived}`)",
                node.type_value
            ),
        );
    }
    for (slot, value) in &node.slots {
        match slot.as_str() {
            "depth" | "title" => {}
            "title-from" => {
                if region.is_none() || value_text(value).as_deref() != region {
                    export.loss(
                        format!("{path}.{slot}"),
                        "the slot is not carried by a reStructuredText heading",
                    );
                }
            }
            _ => export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a reStructuredText heading",
            ),
        }
    }
    if node.locale.is_some() {
        export.loss(
            format!("{path}.locale"),
            "the section locale is not carried by a reStructuredText heading",
        );
    }
    if let Some(id) = &node.id {
        export.out.push_str(&format!(".. _{id}:\n\n"));
    }
    let character = section_char(clamped);
    let line = character.to_string().repeat(plain.chars().count().max(3));
    export
        .out
        .push_str(&format!("{line}\n{converted}\n{line}\n\n"));
    write_values(&node.content, path, export);
}

fn write_table(node: &Node, path: &str, export: &mut Export) {
    if let Some(slot) = node.slots.get("header-rows") {
        if let Some(number) = value_number(slot) {
            if number != 1.0 {
                export.loss(
                    format!("{path}.header-rows"),
                    format!(
                        "a reStructuredText list-table carries one header row; the {number} header rows are lost"
                    ),
                );
            }
        }
    }
    for slot in node.slots.keys() {
        match slot.as_str() {
            "header-rows" | "title" | "format" => {}
            "id" => {}
            _ => export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a reStructuredText list-table",
            ),
        }
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for value in &node.content {
        match value {
            Value::Text(row) => {
                let cells = split_row_cells(row);
                rows.push(
                    cells
                        .iter()
                        .map(|cell| sel_inline_to_rst(cell.trim(), export, path))
                        .collect(),
                );
            }
            Value::Node(child) => export.loss(
                child_path(path, child),
                "a node inside a table has no reStructuredText table cell",
            ),
            other => {
                if let Some(text) = value_text(other) {
                    rows.push(vec![text]);
                }
            }
        }
    }
    if rows.is_empty() {
        export.loss(path.to_string(), "the table has no rows to write");
        return;
    }
    if let Some(id) = &node.id {
        export.out.push_str(&format!(".. _{id}:\n\n"));
    }
    let title = slot_text(node, "title");
    if let Some(title) = &title {
        let converted = sel_inline_to_rst(title, export, &format!("{path}.title"));
        export
            .out
            .push_str(&format!(".. list-table:: {converted}\n"));
    } else {
        export.out.push_str(".. list-table::\n");
    }
    export.out.push_str("   :header-rows: 1\n\n");
    for row in &rows {
        for (index, cell) in row.iter().enumerate() {
            if index == 0 {
                export.out.push_str(&format!("   * - {cell}\n"));
            } else {
                export.out.push_str(&format!("     - {cell}\n"));
            }
        }
    }
    export.out.push('\n');
}

fn split_row_cells(row: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for character in row.chars() {
        if escaped {
            current.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => {
                current.push(character);
                escaped = true;
            }
            '"' => {
                in_quotes = !in_quotes;
                current.push(character);
            }
            '{' if !in_quotes => {
                depth += 1;
                current.push(character);
            }
            '}' if !in_quotes => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            '|' if !in_quotes && depth == 0 => cells.push(std::mem::take(&mut current)),
            other => current.push(other),
        }
    }
    cells.push(current);
    if cells.last().is_some_and(|cell| cell.trim().is_empty()) {
        cells.pop();
    }
    if cells.is_empty() {
        cells.push(String::new());
    }
    cells
}

fn write_code(node: &Node, leaf: &str, path: &str, export: &mut Export) {
    if leaf != "code" {
        export.loss(
            path.to_string(),
            format!(
                "the block type `{}` is read back as `code`",
                node.type_value
            ),
        );
    }
    let surface = slot_text(node, "surface");
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "title" | "surface") {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a reStructuredText code-block",
            );
        }
    }
    if let Some(id) = &node.id {
        export.out.push_str(&format!(".. _{id}:\n\n"));
    }
    let directive = match &surface {
        Some(language) => format!(".. code-block:: {language}"),
        None => ".. code-block::".to_string(),
    };
    export.out.push_str(&directive);
    export.out.push('\n');
    if let Some(title) = slot_text(node, "title") {
        let converted = sel_inline_to_rst(&title, export, &format!("{path}.title"));
        export.out.push_str(&format!("   :caption: {converted}\n"));
    }
    export.out.push('\n');
    let text = content_text(node);
    let text = inline::unescape_sel(&text);
    if !text.is_empty() {
        for line in text.split('\n') {
            export.out.push_str(&format!("   {line}\n"));
        }
    }
    export.out.push('\n');
}

fn write_admonition(node: &Node, leaf: &str, path: &str, export: &mut Export) {
    let kind = if leaf == "admonition" {
        slot_text(node, "kind").unwrap_or_else(|| "note".to_string())
    } else {
        if node.slots.contains_key("kind") {
            export.loss(
                format!("{path}.kind"),
                "the slot is not carried by a reStructuredText directive",
            );
        }
        export.loss(
            path.to_string(),
            format!(
                "the admonition type `{}` is read back as `admonition` with a kind",
                node.type_value
            ),
        );
        leaf.to_string()
    };
    let directive = match kind.as_str() {
        "note" | "warning" | "tip" | "important" | "caution" | "example" => kind.clone(),
        other => {
            export.loss(
                format!("{path}.kind"),
                format!("the admonition kind `{other}` has no reStructuredText directive; note is written"),
            );
            "note".to_string()
        }
    };
    if let Some(id) = &node.id {
        export.out.push_str(&format!(".. _{id}:\n\n"));
    }
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "kind" | "title") {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a reStructuredText directive",
            );
        }
    }
    if node.slots.contains_key("title") {
        export.loss(
            format!("{path}.title"),
            "a reStructuredText note directive carries no title",
        );
    }
    export.out.push_str(&format!(".. {directive}::\n\n"));
    let mut inner = Export::default();
    write_values(&node.content, path, &mut inner);
    for (label, converted) in inner.footnotes {
        export.footnotes.push((label, converted));
    }
    for loss in inner.losses {
        export.losses.push(loss);
    }
    for line in inner.out.trim_end().split('\n') {
        if line.is_empty() {
            export.out.push('\n');
        } else {
            export.out.push_str(&format!("   {line}\n"));
        }
    }
    export.out.push('\n');
}

fn write_figure(node: &Node, leaf: &str, path: &str, export: &mut Export) {
    let mut image_path = slot_text(node, "path");
    let mut alt = slot_text(node, "alt");
    if let Some(Value::Node(child)) = node.content.iter().find(|value| {
        matches!(value, Value::Node(child) if child.type_value.rsplit('.').next() == Some("image"))
    }) {
        if let Some(found) = slot_text(child, "path") {
            if image_path.is_none() {
                image_path = Some(found);
            }
            if alt.is_none() {
                alt = slot_text(child, "alt");
            }
            export.loss(
                child_path(path, child),
                "the nested image node is flattened into the figure's image",
            );
        }
    }
    let Some(image_path) = image_path else {
        export.loss(path.to_string(), "the figure declares no image path");
        return;
    };
    let title = slot_text(node, "title");
    let alt = alt
        .filter(|text| !text.trim().is_empty())
        .or_else(|| title.clone())
        .unwrap_or_else(|| "image".to_string());
    if leaf == "image" {
        export.loss(path.to_string(), "an image block is read back as a figure");
    }
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "title" | "path" | "alt") {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a reStructuredText figure",
            );
        }
    }
    if let Some(id) = &node.id {
        export.out.push_str(&format!(".. _{id}:\n\n"));
    }
    let alt_rst = sel_inline_to_rst(&alt, export, path);
    export.out.push_str(&format!(".. figure:: {image_path}\n"));
    export.out.push_str(&format!("   :alt: {alt_rst}\n"));
    export.out.push('\n');
    if let Some(title) = &title {
        let title_rst = sel_inline_to_rst(title, export, &format!("{path}.title"));
        export.out.push_str(&format!("   {title_rst}\n\n"));
    }
}

fn write_quote(node: &Node, path: &str, export: &mut Export) {
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "author" | "source" | "locality") {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a reStructuredText epigraph",
            );
        }
    }
    for slot in ["source", "locality"] {
        if node.slots.contains_key(slot) {
            export.loss(
                format!("{path}.{slot}"),
                "the quote attribution slot is not carried by a reStructuredText epigraph",
            );
        }
    }
    if let Some(id) = &node.id {
        export.out.push_str(&format!(".. _{id}:\n\n"));
    }
    let mut inner = Export::default();
    write_values(&node.content, path, &mut inner);
    export.out.push_str(".. epigraph::\n\n");
    for line in inner.out.trim_end().split('\n') {
        if line.is_empty() {
            export.out.push('\n');
        } else {
            export.out.push_str(&format!("   {line}\n"));
        }
    }
    if let Some(author) = slot_text(node, "author") {
        export.out.push_str(&format!("\n   -- {author}\n"));
    }
    export.out.push('\n');
    for (label, converted) in inner.footnotes {
        export.footnotes.push((label, converted));
    }
    for loss in inner.losses {
        export.losses.push(loss);
    }
}

fn write_raw(node: &Node, path: &str, export: &mut Export) {
    let target = slot_text(node, "target").unwrap_or_else(|| "html".to_string());
    let text = content_text(node);
    let text = inline::unescape_sel(&text);
    if target == "html" {
        export.out.push_str(".. raw:: html\n\n");
        for line in text.split('\n') {
            export.out.push_str(&format!("   {line}\n"));
        }
        export.out.push('\n');
        return;
    }
    export.loss(
        format!("{path}.target"),
        format!("the raw block target `{target}` is not carried by reStructuredText"),
    );
    export.out.push_str(&text);
    if !text.is_empty() && !text.ends_with('\n') {
        export.out.push('\n');
    }
    export.out.push('\n');
}

fn write_bibliography_entry(node: &Node, path: &str, export: &mut Export) {
    export.loss(
        path.to_string(),
        "a reStructuredText document has no bibliographic item; the entry is written as a paragraph",
    );
    let title = slot_text(node, "title").unwrap_or_default();
    let text = content_text(node);
    for slot in node.slots.keys() {
        if slot != "title" {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a reStructuredText paragraph",
            );
        }
    }
    let mut paragraph = String::new();
    if !title.trim().is_empty() {
        let title_rst = sel_inline_to_rst(&title, export, &format!("{path}.title"));
        paragraph.push_str(&format!("**{title_rst}**"));
        if !text.trim().is_empty() {
            paragraph.push(' ');
        }
    }
    paragraph.push_str(&sel_inline_to_rst(&text, export, path));
    if !paragraph.trim().is_empty() {
        export.out.push_str(&paragraph);
        export.out.push_str("\n\n");
    }
}

fn write_list(node: &Node, path: &str, export: &mut Export) {
    let ordered = matches!(node.slots.get("ordered"), Some(Value::Boolean(true)));
    for slot in node.slots.keys() {
        if slot != "ordered" {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a reStructuredText list",
            );
        }
    }
    for value in &node.content {
        match value {
            Value::Text(text) => {
                let marker = if ordered { "#." } else { "*" };
                let converted = sel_inline_to_rst(text, export, path);
                export.out.push_str(&format!("{marker} {converted}\n"));
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                export.loss(
                    child_path.clone(),
                    "a nested node in a list is written as a paragraph",
                );
                write_block(child, &child_path, export);
            }
            _ => {}
        }
    }
    export.out.push('\n');
}

fn slot_text(node: &Node, slot: &str) -> Option<String> {
    match node.slots.get(slot) {
        Some(Value::Text(text)) => Some(text.clone()),
        Some(Value::Localized(map)) => map.values().next().cloned(),
        Some(other) => value_text(other),
        None => None,
    }
}

fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Boolean(boolean) => Some(boolean.to_string()),
        Value::Quantity(quantity) => Some(quantity.render()),
        Value::Temporal(temporal) => Some(temporal.render()),
        Value::Interval(interval) => Some(interval.render()),
        Value::Version(version) => Some(version.render()),
        Value::Formula(formula) => Some(formula.render()),
        Value::Localized(map) => map.values().next().cloned(),
        _ => None,
    }
}

fn value_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => Some(*number),
        Value::Text(text) => text.parse().ok(),
        _ => None,
    }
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

/// Protect a paragraph line whose start would be read as an RST construct.
fn protect_rst_line(line: &str) -> String {
    if line.is_empty() || line.starts_with('\\') {
        return line.to_string();
    }
    let trimmed = line.trim_start();
    let risky = trimmed.starts_with(".. ")
        || trimmed.starts_with("..")
        || trimmed.starts_with('|')
        || trimmed.starts_with("::")
        || trimmed.starts_with(">>>")
        || trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || trimmed.starts_with("#. ")
        || is_ordered_marker(trimmed)
        || is_field_line(trimmed)
        || underline_char(trimmed).is_some();
    if risky {
        format!("\\{line}")
    } else {
        line.to_string()
    }
}

fn is_ordered_marker(trimmed: &str) -> bool {
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return false;
    }
    let rest = &trimmed[digits.len()..];
    rest.starts_with(". ") || rest.starts_with(") ")
}

fn is_field_line(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix(':') else {
        return false;
    };
    let Some((key, after)) = rest.split_once(':') else {
        return false;
    };
    !key.is_empty()
        && !key.contains(char::is_whitespace)
        && (after.is_empty() || after.starts_with(' ') || after.starts_with('\t'))
}

fn underline_char(trimmed: &str) -> Option<char> {
    if trimmed.chars().count() < 3 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if first.is_ascii_punctuation() && trimmed.chars().all(|c| c == first) {
        Some(first)
    } else {
        None
    }
}

/// Convert native Selagraph inline content to reStructuredText inline syntax.
fn sel_inline_to_rst(text: &str, export: &mut Export, path: &str) -> String {
    let spans = inline::parse_spans(text);
    let mut out = String::new();
    for span in &spans {
        match span {
            Span::Text(literal) => out.push_str(&text_to_rst(literal, export, path)),
            Span::Xref(xref) => {
                if xref.slot.is_some() || xref.locality.is_some() || xref.style.is_some() {
                    export.loss(
                        path.to_string(),
                        "a reStructuredText reference carries no slot, locality or style argument",
                    );
                }
                let target = &xref.target;
                out.push_str(&format!(":ref:`{target}`"));
            }
            Span::Interpolation(inner) => {
                export.loss(
                    path.to_string(),
                    format!(
                        "the interpolation `{{{}}}` has no reStructuredText equivalent",
                        inner.trim()
                    ),
                );
                out.push_str(&format!("{{{inner}}}"));
            }
            Span::Construct(construct) => {
                out.push_str(&construct_to_rst(construct, export, path));
            }
        }
    }
    out
}

fn construct_to_rst(construct: &Construct, export: &mut Export, path: &str) -> String {
    match construct.type_value.as_str() {
        "footnote" => {
            let content = construct.content.as_deref().unwrap_or("");
            if let Some(name) = construct.slot("reuse") {
                return format!("[#{name}]_");
            }
            let label = match construct.slot("id") {
                Some(name) => format!("id-{name}"),
                None => format!("fn-{:016x}", fnv_hash(content)),
            };
            if export.labels.insert(label.clone()) {
                let mut scratch = Export::default();
                let converted = sel_inline_to_rst(content, &mut scratch, path);
                export.losses.extend(scratch.losses);
                export.footnotes.push((label.clone(), converted));
            }
            format!("[{label}]_")
        }
        "math.formula" => {
            let surface = construct.slot("surface").unwrap_or("asciimath");
            if surface != "asciimath" {
                export.loss(
                    path.to_string(),
                    format!(
                        "the formula surface `{surface}` is not carried by reStructuredText `:math:`"
                    ),
                );
            }
            let content = construct.content.as_deref().unwrap_or("");
            format!(":math:`{}`", inline::unescape_sel(content))
        }
        "link" => {
            let target = construct.slot("target").unwrap_or("");
            let label = construct.content.as_deref().unwrap_or(target);
            let converted = sel_inline_to_rst(label, export, path);
            if construct.slot("title").is_some() {
                export.loss(
                    path.to_string(),
                    "a reStructuredText link carries no title argument",
                );
            }
            format!("`{converted} <{}>`_", target.trim_matches('"'))
        }
        "citation" => {
            let target = construct.slot("target").unwrap_or("");
            export.loss(
                path.to_string(),
                "the inline construct `citation` has no reStructuredText equivalent; it is written as a reference",
            );
            format!(":ref:`{}`", target.trim_start_matches('#'))
        }
        other => {
            export.loss(
                path.to_string(),
                format!(
                    "the inline construct `{other}` has no reStructuredText equivalent; it is kept as text"
                ),
            );
            inline::render_construct(construct)
                .replace('{', "\\{")
                .replace('}', "\\}")
        }
    }
}

/// Convert native shared shorthand in a literal run to reStructuredText
/// inline syntax.
fn text_to_rst(text: &str, export: &mut Export, path: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '`' {
            let run = chars[index..].iter().take_while(|c| **c == '`').count();
            if let Some(end) = find_closing_run(&chars, index + run, '`', run) {
                let content: String = chars[index + run..end].iter().collect();
                out.push_str("``");
                out.push_str(&content);
                out.push_str("``");
                index = end + run;
                continue;
            }
        }
        if chars[index] == '*' && chars.get(index + 1) == Some(&'*') {
            if let Some(end) = find_closing_run(&chars, index + 2, '*', 2) {
                let content: String = chars[index + 2..end].iter().collect();
                out.push_str("**");
                out.push_str(&text_to_rst(&content, export, path));
                out.push_str("**");
                index = end + 2;
                continue;
            }
        }
        if chars[index] == '_' {
            if let Some(end) = find_closing_run(&chars, index + 1, '_', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') && !content.ends_with(' ') {
                    out.push('*');
                    out.push_str(&text_to_rst(&content, export, path));
                    out.push('*');
                    index = end + 1;
                    continue;
                }
            }
        }
        if chars[index] == '^' {
            if let Some(end) = find_closing_run(&chars, index + 1, '^', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.contains(' ') {
                    out.push_str(&format!(":sup:`{}`", text_to_rst(&content, export, path)));
                    index = end + 1;
                    continue;
                }
            }
        }
        if chars[index] == '~' && chars.get(index + 1) == Some(&'~') {
            if let Some(end) = find_closing_run(&chars, index + 2, '~', 2) {
                let content: String = chars[index + 2..end].iter().collect();
                export.loss(
                    path.to_string(),
                    format!("the strikethrough `{content}` has no reStructuredText equivalent"),
                );
                out.push_str(&text_to_rst(&content, export, path));
                index = end + 2;
                continue;
            }
        }
        if chars[index] == '~' {
            if let Some(end) = find_closing_run(&chars, index + 1, '~', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.contains(' ') {
                    out.push_str(&format!(":sub:`{}`", text_to_rst(&content, export, path)));
                    index = end + 1;
                    continue;
                }
            }
        }
        if chars[index] == '=' && chars.get(index + 1) == Some(&'=') {
            if let Some(end) = find_closing_run(&chars, index + 2, '=', 2) {
                let content: String = chars[index + 2..end].iter().collect();
                export.loss(
                    path.to_string(),
                    format!("the highlight `{content}` has no reStructuredText equivalent"),
                );
                out.push_str(&text_to_rst(&content, export, path));
                index = end + 2;
                continue;
            }
        }
        match chars[index] {
            '\\' | '*' | '`' | '_' | '|' => {
                out.push('\\');
                out.push(chars[index]);
            }
            other => out.push(other),
        }
        index += 1;
    }
    out
}

fn find_closing_run(chars: &[char], start: usize, needle: char, width: usize) -> Option<usize> {
    let mut index = start;
    while index + width <= chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index] == needle
            && (0..width).all(|offset| chars.get(index + offset) == Some(&needle))
            && chars.get(index + width) != Some(&needle)
            && chars.get(index.wrapping_sub(1)) != Some(&' ')
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// A deterministic 64-bit FNV-1a hash, used to label an anonymous footnote by
/// its content.
fn fnv_hash(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

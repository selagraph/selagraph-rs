//! The Markdown projection of a model graph (Selagraph Extension 2,
//! *Document surfaces*).
//!
//! [`write()`] projects a model graph to Markdown and returns the loss report:
//! every slot, type or inline construct the surface cannot carry is named by
//! path.

use std::collections::BTreeSet;

use crate::core::{child_path, Document, Node, Value};
use crate::interop::inline::{self, Construct, Span};
use crate::projections::Loss;

/// The state of one Markdown projection: the text written so far, the loss
/// report, the footnote definitions to append and the anonymous footnote
/// counter.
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

/// Project a model graph to Markdown, reporting the constructs the surface
/// cannot carry.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    let mut export = Export::default();
    write_root(document, &mut export);
    let footnotes = std::mem::take(&mut export.footnotes);
    for (label, converted) in footnotes {
        export.out.push_str(&format!("[^{label}]: {converted}\n"));
    }
    (export.out, export.losses)
}

fn write_root(document: &Document, export: &mut Export) {
    let root = &document.root;
    for (slot, value) in &root.slots {
        match slot.as_str() {
            "title" => {
                if let Some(text) = value_text(value) {
                    let converted = sel_inline_to_markdown(&text, export, "document.title");
                    export.out.push_str(&format!("# {converted}\n\n"));
                }
            }
            _ => export.loss(
                format!("document.{slot}"),
                "Markdown has no document metadata slot for this value",
            ),
        }
    }
    write_values(&root.content, "document", export);
}

fn write_values(values: &[Value], path: &str, export: &mut Export) {
    for value in values {
        match value {
            Value::Text(text) => {
                let converted = sel_inline_to_markdown(text, export, path);
                for line in converted.split('\n') {
                    export.out.push_str(&protect_markdown_line(line));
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
                export
                    .out
                    .push_str(&format!("[#{reference}](#{reference})\n\n"));
            }
            Value::Expression(expression) => export.loss(
                path.to_string(),
                format!("the expression `= {expression}` has no Markdown equivalent"),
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
                "the model import `use` has no Markdown equivalent",
            );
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
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" => {
            write_admonition(node, leaf, path, export)
        }
        "example" => write_fallback(node, path, export, "example"),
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
            "the typed block `{kind}` has no Markdown equivalent; its content is written as paragraphs"
        ),
    );
    write_values(&node.content, path, export);
}

fn write_section(node: &Node, path: &str, export: &mut Export) {
    let depth = match node.slots.get("depth") {
        Some(Value::Number(number)) => *number as usize,
        _ => 2,
    };
    let hashes = depth.clamp(2, 6);
    let title = slot_text(node, "title").unwrap_or_default();
    let converted = sel_inline_to_markdown(&title, export, &format!("{path}.title"));
    let (derived, region) = crate::interop::ast::Block::heading_type(&title, hashes);
    if derived != node.type_value {
        export.loss(
            path.to_string(),
            format!(
                "the section type `{}` is not carried by a Markdown heading (read back as `{derived}`)",
                node.type_value
            ),
        );
    }
    if depth > 6 {
        export.loss(
            path.to_string(),
            format!("the heading exceeds depth six by {}", depth - 6),
        );
    }
    export
        .out
        .push_str(&format!("{} {}", "#".repeat(hashes), converted));
    if let Some(id) = &node.id {
        export.out.push_str(&format!(" {{#{id}}}"));
    }
    export.out.push_str("\n\n");
    for (slot, value) in &node.slots {
        match slot.as_str() {
            "depth" | "title" => {}
            "title-from" => {
                if region.is_none() || value_text(value).as_deref() != region {
                    export.loss(
                        format!("{path}.{slot}"),
                        "the slot is not carried by a Markdown heading",
                    );
                }
            }
            _ => export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a Markdown heading",
            ),
        }
    }
    if node.locale.is_some() {
        export.loss(
            format!("{path}.locale"),
            "the section locale is not carried by a Markdown heading",
        );
    }
    write_values(&node.content, path, export);
}

fn write_table(node: &Node, path: &str, export: &mut Export) {
    if let Some(id) = &node.id {
        export.loss(
            format!("{path}.id"),
            format!("a Markdown table carries no identifier (`{id}`)"),
        );
    }
    for (slot, value) in &node.slots {
        match slot.as_str() {
            "header-rows" => {
                if let Some(number) = value_number(value) {
                    if number != 1.0 {
                        export.loss(
                            format!("{path}.{slot}"),
                            format!(
                                "a Markdown table carries one header row; the {number} header rows are lost"
                            ),
                        );
                    }
                }
            }
            "title" => export.loss(
                format!("{path}.{slot}"),
                "a Markdown table carries no title",
            ),
            "format" => {}
            _ => export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a Markdown table",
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
                        .map(|cell| sel_inline_to_markdown(cell.trim(), export, path))
                        .collect(),
                );
            }
            Value::Node(child) => export.loss(
                child_path(path, child),
                "a node inside a table has no Markdown table cell",
            ),
            other => {
                if let Some(text) = value_text(other) {
                    rows.push(vec![text]);
                }
            }
        }
    }
    let Some(header) = rows.first().cloned() else {
        export.loss(path.to_string(), "the table has no rows to write");
        return;
    };
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    export
        .out
        .push_str(&format!("| {} |\n", pad_row(&header, columns).join(" | ")));
    export.out.push_str(&format!(
        "| {} |\n",
        (0..columns).map(|_| "---").collect::<Vec<_>>().join(" | ")
    ));
    for row in rows.iter().skip(1) {
        export
            .out
            .push_str(&format!("| {} |\n", pad_row(row, columns).join(" | ")));
    }
    export.out.push('\n');
}

fn pad_row(row: &[String], columns: usize) -> Vec<String> {
    let mut out = row.to_vec();
    while out.len() < columns {
        out.push(String::new());
    }
    out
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
    let mut info = surface.clone().unwrap_or_default();
    if let Some(id) = &node.id {
        info.push_str(&format!(" id={id}"));
    }
    if let Some(title) = slot_text(node, "title") {
        let converted = sel_inline_to_markdown(&title, export, &format!("{path}.title"));
        info.push_str(&format!(" title=\"{converted}\""));
    }
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "title" | "surface") {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a Markdown code fence",
            );
        }
    }
    let text = content_text(node);
    let text = inline::unescape_sel(&text);
    let longest = text
        .split('\n')
        .map(|line| line.trim().chars().take_while(|c| *c == '`').count())
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    export
        .out
        .push_str(&format!("{fence}{}\n", info.trim_end()));
    if !text.is_empty() {
        export.out.push_str(&text);
        export.out.push('\n');
    }
    export.out.push_str(&format!("{fence}\n\n"));
}

fn write_admonition(node: &Node, leaf: &str, path: &str, export: &mut Export) {
    let kind = if leaf == "admonition" {
        slot_text(node, "kind").unwrap_or_else(|| "note".to_string())
    } else {
        if node.slots.contains_key("kind") {
            export.loss(
                format!("{path}.kind"),
                "the slot is not carried by a Markdown alert",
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
    let upper = match kind.as_str() {
        "note" => "NOTE".to_string(),
        "tip" => "TIP".to_string(),
        "important" => "IMPORTANT".to_string(),
        "warning" => "WARNING".to_string(),
        "caution" => "CAUTION".to_string(),
        other => {
            export.loss(
                format!("{path}.kind"),
                format!("the admonition kind `{other}` has no Markdown alert; NOTE is written"),
            );
            "NOTE".to_string()
        }
    };
    if let Some(id) = &node.id {
        export.loss(
            format!("{path}.id"),
            format!("a Markdown alert carries no identifier (`{id}`)"),
        );
    }
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "kind" | "title") {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a Markdown alert",
            );
        }
    }
    if node.slots.contains_key("title") {
        export.loss(format!("{path}.title"), "a Markdown alert carries no title");
    }
    let mut inner = Export::default();
    write_values(&node.content, path, &mut inner);
    export.losses.extend(inner.losses);
    export.footnotes.extend(inner.footnotes);
    export.out.push_str(&format!("> [!{upper}]\n"));
    for line in inner.out.trim_end().split('\n') {
        if line.is_empty() {
            export.out.push_str(">\n");
        } else {
            export.out.push_str(&format!("> {line}\n"));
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
    if let Some(id) = &node.id {
        export.loss(
            format!("{path}.id"),
            format!("a Markdown image carries no identifier (`{id}`)"),
        );
    }
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "title" | "path" | "alt") {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a Markdown image",
            );
        }
    }
    let alt_md = sel_inline_to_markdown(&alt, export, path);
    match &title {
        Some(title) => {
            let title_md = sel_inline_to_markdown(title, export, &format!("{path}.title"));
            export
                .out
                .push_str(&format!("![{alt_md}]({image_path} \"{title_md}\")\n\n"));
        }
        None => export
            .out
            .push_str(&format!("![{alt_md}]({image_path})\n\n")),
    }
}

fn write_quote(node: &Node, path: &str, export: &mut Export) {
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "author" | "source" | "locality") {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a Markdown block quote",
            );
        }
    }
    for slot in ["author", "source", "locality"] {
        if node.slots.contains_key(slot) {
            export.loss(
                format!("{path}.{slot}"),
                "the quote attribution is not carried by a Markdown block quote",
            );
        }
    }
    if let Some(id) = &node.id {
        export.loss(
            format!("{path}.id"),
            format!("a Markdown block quote carries no identifier (`{id}`)"),
        );
    }
    let mut inner = Export::default();
    write_values(&node.content, path, &mut inner);
    export.losses.extend(inner.losses);
    export.footnotes.extend(inner.footnotes);
    for line in inner.out.trim_end().split('\n') {
        if line.is_empty() {
            export.out.push_str(">\n");
        } else {
            export.out.push_str(&format!("> {line}\n"));
        }
    }
    export.out.push('\n');
}

fn write_raw(node: &Node, path: &str, export: &mut Export) {
    let target = slot_text(node, "target").unwrap_or_else(|| "html".to_string());
    if target != "html" && target != "markdown" {
        export.loss(
            format!("{path}.target"),
            format!("the raw block target `{target}` is not carried by Markdown"),
        );
    }
    let text = content_text(node);
    let text = inline::unescape_sel(&text);
    export.out.push_str(&text);
    if !text.is_empty() && !text.ends_with('\n') {
        export.out.push('\n');
    }
    export.out.push('\n');
}

fn write_bibliography_entry(node: &Node, path: &str, export: &mut Export) {
    export.loss(
        path.to_string(),
        "a Markdown document has no bibliographic item; the entry is written as a paragraph",
    );
    let title = slot_text(node, "title").unwrap_or_default();
    let text = content_text(node);
    for slot in node.slots.keys() {
        if slot != "title" {
            export.loss(
                format!("{path}.{slot}"),
                "the slot is not carried by a Markdown paragraph",
            );
        }
    }
    let mut paragraph = String::new();
    if !title.trim().is_empty() {
        let title_md = sel_inline_to_markdown(&title, export, &format!("{path}.title"));
        paragraph.push_str(&format!("**{title_md}**"));
        if !text.trim().is_empty() {
            paragraph.push(' ');
        }
    }
    paragraph.push_str(&sel_inline_to_markdown(&text, export, path));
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
                "the slot is not carried by a Markdown list",
            );
        }
    }
    for value in &node.content {
        match value {
            Value::Text(text) => {
                let marker = if ordered { "1." } else { "-" };
                let converted = sel_inline_to_markdown(text, export, path);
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

fn protect_markdown_line(line: &str) -> String {
    if line.is_empty() || line.starts_with('\\') {
        return line.to_string();
    }
    let risky = line.starts_with("# ")
        || line.starts_with("- ")
        || line.starts_with("* ")
        || line.starts_with("+ ")
        || line.starts_with("> ")
        || line.starts_with("```")
        || line.starts_with('|')
        || line.starts_with("[^")
        || is_ordered_marker(line)
        || is_thematic_break(line.trim());
    if risky {
        format!("\\{line}")
    } else {
        line.to_string()
    }
}

fn is_ordered_marker(line: &str) -> bool {
    let digits: String = line.chars().take_while(|c| c.is_ascii_digit()).collect();
    !digits.is_empty() && line[digits.len()..].starts_with(". ")
}

fn is_thematic_break(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let first = trimmed.chars().next().unwrap_or(' ');
    matches!(first, '-' | '*' | '_')
        && trimmed.chars().all(|c| c == first || c == ' ')
        && trimmed.chars().filter(|c| *c == first).count() >= 3
}

/// Convert native Selagraph inline content to Markdown inline syntax.
fn sel_inline_to_markdown(text: &str, export: &mut Export, path: &str) -> String {
    let spans = inline::parse_spans(text);
    let mut out = String::new();
    for span in &spans {
        match span {
            Span::Text(literal) => out.push_str(&text_to_markdown(literal)),
            Span::Xref(xref) => {
                let mut title = Vec::new();
                if let Some(slot) = &xref.slot {
                    title.push(format!("slot: {slot}"));
                }
                if let Some(locality) = &xref.locality {
                    title.push(format!("locality: {locality}"));
                }
                if let Some(style) = &xref.style {
                    title.push(format!("style: {style}"));
                }
                let label = format!("#{}", xref.target);
                if title.is_empty() {
                    out.push_str(&format!("[{label}](#{})", xref.target));
                } else {
                    out.push_str(&format!(
                        "[{label}](#{} \"{}\")",
                        xref.target,
                        title.join("; ")
                    ));
                }
            }
            Span::Interpolation(inner) => {
                export.loss(
                    path.to_string(),
                    format!(
                        "the interpolation `{{{}}}` has no Markdown equivalent",
                        inner.trim()
                    ),
                );
                out.push_str(&format!("{{{inner}}}"));
            }
            Span::Construct(construct) => {
                out.push_str(&construct_to_markdown(construct, export, path));
            }
        }
    }
    out
}

fn construct_to_markdown(construct: &Construct, export: &mut Export, path: &str) -> String {
    match construct.type_value.as_str() {
        "footnote" => {
            let content = construct.content.as_deref().unwrap_or("");
            if let Some(name) = construct.slot("reuse") {
                return format!("[^id-{name}]");
            }
            let label = match construct.slot("id") {
                Some(name) => format!("id-{name}"),
                None => format!("fn-{:016x}", fnv_hash(content)),
            };
            if export.labels.insert(label.clone()) {
                let mut scratch = Export::default();
                let converted = sel_inline_to_markdown(content, &mut scratch, path);
                export.losses.extend(scratch.losses);
                export.footnotes.push((label.clone(), converted));
            }
            format!("[^{label}]")
        }
        "math.formula" => {
            let surface = construct.slot("surface").unwrap_or("asciimath");
            if surface != "asciimath" {
                export.loss(
                    path.to_string(),
                    format!("the formula surface `{surface}` is not carried by Markdown `$…$`"),
                );
            }
            let content = construct.content.as_deref().unwrap_or("");
            format!("${}$", inline::unescape_sel(content))
        }
        "link" => {
            let target = construct.slot("target").unwrap_or("");
            let label = construct.content.as_deref().unwrap_or(target);
            let converted = sel_inline_to_markdown(label, export, path);
            let target = target.trim_matches('"');
            match construct.slot("title") {
                Some(title) => format!("[{converted}]({target} \"{title}\")"),
                None => format!("[{converted}]({target})"),
            }
        }
        "citation" => {
            let target = construct.slot("target").unwrap_or("");
            let target_id = target.trim_start_matches('#');
            let label = construct.content.as_deref().unwrap_or(target);
            let converted = sel_inline_to_markdown(label, export, path);
            format!("[{converted}](#{target_id})")
        }
        "image" => {
            let image_path = construct.slot("path").unwrap_or("");
            let alt = construct.slot("alt").unwrap_or("");
            format!("![{alt}]({image_path})")
        }
        other => {
            export.loss(
                path.to_string(),
                format!(
                    "the inline construct `{other}` has no Markdown equivalent; it is kept as text"
                ),
            );
            inline::render_construct(construct)
                .replace('{', "\\{")
                .replace('}', "\\}")
        }
    }
}

/// Convert native shared shorthand in a literal run to Markdown inline syntax.
fn text_to_markdown(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '`' {
            let run = chars[index..].iter().take_while(|c| **c == '`').count();
            if let Some(end) = find_closing_run(&chars, index + run, '`', run) {
                let content: String = chars[index + run..end].iter().collect();
                out.push_str(&"`".repeat(run));
                out.push_str(&content);
                out.push_str(&"`".repeat(run));
                index = end + run;
                continue;
            }
        }
        if chars[index] == '*' && chars.get(index + 1) == Some(&'*') {
            if let Some(end) = find_closing_run(&chars, index + 2, '*', 2) {
                let content: String = chars[index + 2..end].iter().collect();
                out.push_str("**");
                out.push_str(&text_to_markdown(&content));
                out.push_str("**");
                index = end + 2;
                continue;
            }
        }
        if chars[index] == '_' {
            if let Some(end) = find_closing_run(&chars, index + 1, '_', 1) {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') && !content.ends_with(' ') {
                    out.push('_');
                    out.push_str(&text_to_markdown(&content));
                    out.push('_');
                    index = end + 1;
                    continue;
                }
            }
        }
        if chars[index] == '~' && chars.get(index + 1) == Some(&'~') {
            if let Some(end) = find_closing_run(&chars, index + 2, '~', 2) {
                let content: String = chars[index + 2..end].iter().collect();
                out.push_str("~~");
                out.push_str(&text_to_markdown(&content));
                out.push_str("~~");
                index = end + 2;
                continue;
            }
        }
        if chars[index] == '=' && chars.get(index + 1) == Some(&'=') {
            if let Some(end) = find_closing_run(&chars, index + 2, '=', 2) {
                let content: String = chars[index + 2..end].iter().collect();
                out.push_str("==");
                out.push_str(&text_to_markdown(&content));
                out.push_str("==");
                index = end + 2;
                continue;
            }
        }
        match chars[index] {
            '\\' => out.push_str("\\\\"),
            '*' | '_' | '[' | ']' | '<' | '>' => {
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

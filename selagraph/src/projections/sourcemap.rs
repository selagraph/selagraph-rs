//! Source maps: output positions back to the source graph
//! (selagraph/selagraph#67).
//!
//! A projection is machine-consumable not only as text but as a map from
//! output positions back to the source graph: an editor, preview or review
//! tool can highlight from a source node to its rendered output and back.
//! [`crate::projections::project_with_map`] returns the projected bytes
//! together with a [`SourceMap`]: one [`SourceMapEntry`] per rendered node
//! (heading, paragraph, table cell, code block, list item, figure, …) naming
//! the output range — `line`, `column` and `length` in characters, plus
//! `page` and `offset` for `pdf` — and the source it came from: the node path
//! (the path language of diagnostics and `this.path`, e.g.
//! `document.#scope`) and the node's source [`Span`].

use serde_json::{Map as JsonMap, Value as Json};

use super::type_segment;
use crate::core::{Node, Span, Value};

/// The position of a rendered run in the projected output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputPosition {
    /// The one-based line of the start of the run in the output text; for
    /// `pdf`, the one-based line of the run on its page.
    pub line: usize,
    /// The one-based character column of the start of the run in the output
    /// text; for `pdf`, always `1`.
    pub column: usize,
    /// The number of characters the run spans in the output.
    pub length: usize,
    /// The one-based page of a `pdf` output position.
    pub page: Option<usize>,
    /// The byte offset of the run in the content stream of its `pdf` page.
    pub offset: Option<usize>,
    /// The exclusive end of the run, for containment lookup.
    pub(crate) end: OutputEnd,
}

/// The exclusive end of an output run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputEnd {
    /// The exclusive end line and column in output text (one-based).
    Text { line: usize, column: usize },
    /// The exclusive end page and byte offset in a PDF content stream.
    Pdf { page: usize, offset: usize },
}

impl OutputPosition {
    /// Whether the one-based `(line, column)` of the output text lies within
    /// the run.
    pub fn contains(&self, line: usize, column: usize) -> bool {
        if (line, column) < (self.line, self.column) {
            return false;
        }
        match self.end {
            OutputEnd::Text {
                line: end_line,
                column: end_column,
            } => (line, column) < (end_line, end_column),
            OutputEnd::Pdf { .. } => false,
        }
    }

    /// Whether the byte `offset` of the `page` content stream lies within a
    /// `pdf` run.
    pub fn contains_page_offset(&self, page: usize, offset: usize) -> bool {
        let (Some(start_page), Some(start_offset)) = (self.page, self.offset) else {
            return false;
        };
        match self.end {
            OutputEnd::Pdf {
                page: end_page,
                offset: end_offset,
            } => {
                (start_page, start_offset) <= (page, offset)
                    && (page, offset) < (end_page, end_offset)
            }
            OutputEnd::Text { .. } => false,
        }
    }
}

/// The source a rendered run came from: the path of the node and its source
/// span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRef {
    /// The path of the node, in the path language of diagnostics
    /// (`document`, `document.#scope`, `document.iso-standard.section.scope`).
    pub path: String,
    /// The source span of the node, content value or table cell.
    pub span: Span,
}

impl SourceRef {
    /// A source reference to `path` and `span`.
    pub fn new(path: impl Into<String>, span: Span) -> Self {
        SourceRef {
            path: path.into(),
            span,
        }
    }
}

/// One entry of a source map: a rendered run of the output and the source
/// node it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMapEntry {
    /// The output position of the run.
    pub output: OutputPosition,
    /// The source node the run came from.
    pub source: SourceRef,
    /// The kind of the rendered node: `heading`, `paragraph`, `table-cell`,
    /// `table-row`, `table`, `code`, `list-item`, `list`, `figure`,
    /// `formula`, `reference`, `raw`, `document` or `node`. Serialized as
    /// `type`.
    pub kind: String,
}

/// A source map: the entries of one projection, in the order the renderer
/// wrote them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMap {
    /// The projection target the map describes.
    pub target: String,
    /// The entries of the map.
    pub entries: Vec<SourceMapEntry>,
}

impl SourceMap {
    /// A source map of `target` with `entries`.
    pub fn new(target: impl Into<String>, entries: Vec<SourceMapEntry>) -> Self {
        SourceMap {
            target: target.into(),
            entries,
        }
    }

    /// Whether the map has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries of a rendered node kind (`heading`, `cell`, `code`, …).
    pub fn entries_of_kind<'a>(
        &'a self,
        kind: &'a str,
    ) -> impl Iterator<Item = &'a SourceMapEntry> + 'a {
        self.entries.iter().filter(move |entry| entry.kind == kind)
    }

    /// The innermost entry whose output text range contains the one-based
    /// `line` and `column`.
    pub fn lookup(&self, line: usize, column: usize) -> Option<&SourceMapEntry> {
        let mut best: Option<&SourceMapEntry> = None;
        for entry in &self.entries {
            if !entry.output.contains(line, column) {
                continue;
            }
            if best.is_none_or(|current| more_specific(entry, current)) {
                best = Some(entry);
            }
        }
        best
    }

    /// The innermost entry of a `pdf` projection whose page and content-stream
    /// byte range contains `offset` on the one-based `page`.
    pub fn lookup_page_offset(&self, page: usize, offset: usize) -> Option<&SourceMapEntry> {
        let mut best: Option<&SourceMapEntry> = None;
        for entry in &self.entries {
            if !entry.output.contains_page_offset(page, offset) {
                continue;
            }
            if best.is_none_or(|current| more_specific(entry, current)) {
                best = Some(entry);
            }
        }
        best
    }

    /// The entry whose source span contains the byte `offset` of the source:
    /// the innermost span, the later entry first.
    pub fn lookup_source(&self, offset: usize) -> Option<&SourceMapEntry> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.source.span.start <= offset && offset < entry.source.span.end
            })
            .min_by_key(|(index, entry)| {
                (
                    entry
                        .source
                        .span
                        .end
                        .saturating_sub(entry.source.span.start),
                    std::cmp::Reverse(*index),
                )
            })
            .map(|(_, entry)| entry)
    }

    /// The source map as compact JSON: `{"target":…,"entries":[{"output":
    /// {"line":…,"column":…,"length":…},"source":{"path":…,"span":{"start":…,
    /// "end":…,"line":…,"column":…}},"type":…}]}`. A `pdf` output position
    /// carries `page` and `offset` as well. The serialization is
    /// deterministic.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.to_json_value()).unwrap_or_else(|_| "{}".to_string())
    }

    /// The source map as indented JSON, deterministic in the same way as
    /// [`SourceMap::to_json`].
    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(&self.to_json_value()).unwrap_or_else(|_| "{}".to_string())
    }

    fn to_json_value(&self) -> Json {
        let entries: Vec<Json> = self
            .entries
            .iter()
            .map(|entry| {
                let mut output = JsonMap::new();
                output.insert("line".to_string(), Json::from(entry.output.line));
                output.insert("column".to_string(), Json::from(entry.output.column));
                output.insert("length".to_string(), Json::from(entry.output.length));
                if let Some(page) = entry.output.page {
                    output.insert("page".to_string(), Json::from(page));
                }
                if let Some(offset) = entry.output.offset {
                    output.insert("offset".to_string(), Json::from(offset));
                }
                let mut span = JsonMap::new();
                span.insert("start".to_string(), Json::from(entry.source.span.start));
                span.insert("end".to_string(), Json::from(entry.source.span.end));
                span.insert("line".to_string(), Json::from(entry.source.span.line));
                span.insert("column".to_string(), Json::from(entry.source.span.column));
                let mut source = JsonMap::new();
                source.insert("path".to_string(), Json::String(entry.source.path.clone()));
                source.insert("span".to_string(), Json::Object(span));
                let mut object = JsonMap::new();
                object.insert("output".to_string(), Json::Object(output));
                object.insert("source".to_string(), Json::Object(source));
                object.insert("type".to_string(), Json::String(entry.kind.clone()));
                Json::Object(object)
            })
            .collect();
        let mut object = JsonMap::new();
        object.insert("target".to_string(), Json::String(self.target.clone()));
        object.insert("entries".to_string(), Json::Array(entries));
        Json::Object(object)
    }
}

/// Whether `candidate` is a more specific (deeper) entry than `current`: the
/// later start position wins, then the shorter run, then the later entry.
fn more_specific(candidate: &SourceMapEntry, current: &SourceMapEntry) -> bool {
    let candidate_start = (candidate.output.line, candidate.output.column);
    let current_start = (current.output.line, current.output.column);
    if candidate_start != current_start {
        return candidate_start > current_start;
    }
    candidate.output.length <= current.output.length
}

/// The kind of a rendered node, from its type value and structure.
pub(crate) fn classify_node(node: &Node) -> &'static str {
    let kind = type_segment(&node.type_value);
    if kind == "raw" {
        return "raw";
    }
    if kind == "xref" {
        return "reference";
    }
    if node.slots.contains_key("depth") {
        return "heading";
    }
    if kind == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
    {
        return "table";
    }
    if kind == "list" {
        return "list";
    }
    if super::is_code_kind(kind) {
        return "code";
    }
    if super::is_admonition_kind(kind) {
        return "admonition";
    }
    if kind == "figure" {
        return "figure";
    }
    if kind == "formula" {
        return "formula";
    }
    if kind == "document" {
        return "document";
    }
    "node"
}

/// The kind of a content value of a node of `parent_kind`.
pub(crate) fn content_kind(parent_kind: &str) -> &'static str {
    match parent_kind {
        "list" => "list-item",
        "table" => "table-row",
        "formula" => "formula",
        "figure" => "figure",
        "code" => "code",
        _ => "paragraph",
    }
}

/// A cell of a table row: the cell text as the projections render it, its
/// character offset and length within the row text and its source span
/// within the row's span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableCell {
    pub(crate) text: String,
    pub(crate) char_offset: usize,
    pub(crate) char_len: usize,
    pub(crate) span: Option<Span>,
}

/// The cells of a table row text: `|`-separated, trimmed, with the trailing
/// empty cells dropped (`Sample | Moisture |` → `["Sample", "Moisture"]`),
/// each with its character offset and length in the row text and its span
/// within the row's source span.
pub(crate) fn table_cells_with_spans(text: &str, row_span: Option<Span>) -> Vec<TableCell> {
    let mut cells: Vec<TableCell> = Vec::new();
    let mut offset = 0usize;
    for part in text.split('|') {
        let part_chars = part.chars().count();
        let trimmed = part.trim();
        let leading = part
            .chars()
            .take_while(|character| character.is_whitespace())
            .count();
        let char_len = trimmed.chars().count();
        let char_offset = offset + leading;
        let span = row_span.and_then(|span| span.subspan(text, char_offset, char_len));
        cells.push(TableCell {
            text: trimmed.to_string(),
            char_offset,
            char_len,
            span,
        });
        offset += part_chars + 1;
    }
    while cells.last().is_some_and(|cell| cell.text.is_empty()) {
        cells.pop();
    }
    cells
}

/// The byte offset of the character at `char_offset` in `text`.
pub(crate) fn char_to_byte(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

/// The pending entries of a projection while it is being rendered; byte ranges
/// become line and column positions once the output text is complete.
#[derive(Debug, Default)]
pub(crate) struct MapBuilder {
    pending: Vec<Pending>,
}

#[derive(Debug)]
struct Pending {
    kind: &'static str,
    path: String,
    span: Span,
    output: PendingOutput,
}

#[derive(Debug)]
enum PendingOutput {
    Text {
        start: usize,
        end: usize,
    },
    Pdf {
        page: usize,
        offset: usize,
        end_page: usize,
        end_offset: usize,
        line: usize,
        length: usize,
    },
}

impl MapBuilder {
    /// Record a text run of `kind` over the byte range `start..end` of the
    /// output text. A node without a source span is not recorded.
    pub(crate) fn push_text(
        &mut self,
        kind: &'static str,
        path: &str,
        span: Option<Span>,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        let span = span?;
        let index = self.pending.len();
        self.pending.push(Pending {
            kind,
            path: path.to_string(),
            span,
            output: PendingOutput::Text { start, end },
        });
        Some(index)
    }

    /// Open a text entry at byte `start`; record its end with
    /// [`MapBuilder::close_text`] so that nested entries keep document order
    /// in the map.
    pub(crate) fn open_text(
        &mut self,
        kind: &'static str,
        path: &str,
        span: Option<Span>,
        start: usize,
    ) -> Option<usize> {
        self.push_text(kind, path, span, start, start)
    }

    /// Close the entry opened at `slot` at byte `end`.
    pub(crate) fn close_text(&mut self, slot: Option<usize>, end: usize) {
        let Some(index) = slot else {
            return;
        };
        if let Some(Pending {
            output: PendingOutput::Text { end: entry_end, .. },
            ..
        }) = self.pending.get_mut(index)
        {
            *entry_end = end;
        }
    }

    /// Record a `pdf` run: the content-stream byte range `offset..end_offset`
    /// of `page`, at `line` on the page, drawing `length` characters.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push_pdf(
        &mut self,
        kind: &'static str,
        path: &str,
        span: Option<Span>,
        page: usize,
        offset: usize,
        end_page: usize,
        end_offset: usize,
        line: usize,
        length: usize,
    ) {
        let Some(span) = span else {
            return;
        };
        self.pending.push(Pending {
            kind,
            path: path.to_string(),
            span,
            output: PendingOutput::Pdf {
                page,
                offset,
                end_page,
                end_offset,
                line,
                length,
            },
        });
    }

    /// Append the entries of another builder whose output text starts at
    /// offset `shift` from where the other builder started; entries falling
    /// outside `0..=max_end` are dropped or clamped.
    pub(crate) fn append_shifted(&mut self, other: MapBuilder, shift: isize, max_end: usize) {
        for mut pending in other.pending {
            if let PendingOutput::Text { start, end } = &mut pending.output {
                let new_start = *start as isize + shift;
                let new_end = (*end as isize + shift).min(max_end as isize);
                if new_start < 0 || new_end <= new_start {
                    continue;
                }
                *start = new_start as usize;
                *end = new_end as usize;
            }
            self.pending.push(pending);
        }
    }

    /// Finish a text projection: convert the recorded byte ranges to one-based
    /// line and character column positions in `output`.
    pub(crate) fn finish_text(self, target: &str, output: &str) -> SourceMap {
        let mut line_starts = vec![0usize];
        for (index, byte) in output.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push(index + 1);
            }
        }
        let position = |offset: usize| -> (usize, usize) {
            let offset = offset.min(output.len());
            let line_index = match line_starts.binary_search(&offset) {
                Ok(index) => index,
                Err(index) => index.saturating_sub(1),
            };
            let line_start = line_starts[line_index];
            let column = output[line_start..offset].chars().count() + 1;
            (line_index + 1, column)
        };
        let mut entries = Vec::new();
        for pending in self.pending {
            let PendingOutput::Text { start, end } = pending.output else {
                continue;
            };
            if end <= start || start >= output.len() {
                continue;
            }
            let end = end.min(output.len());
            let (line, column) = position(start);
            let (end_line, end_column) = position(end);
            entries.push(SourceMapEntry {
                output: OutputPosition {
                    line,
                    column,
                    length: output[start..end].chars().count(),
                    page: None,
                    offset: None,
                    end: OutputEnd::Text {
                        line: end_line,
                        column: end_column,
                    },
                },
                source: SourceRef {
                    path: pending.path,
                    span: pending.span,
                },
                kind: pending.kind.to_string(),
            });
        }
        SourceMap::new(target, entries)
    }

    /// Finish a `pdf` projection: every recorded run keeps its page and
    /// content-stream offset.
    pub(crate) fn finish_pdf(self, target: &str) -> SourceMap {
        let mut entries = Vec::new();
        for pending in self.pending {
            let PendingOutput::Pdf {
                page,
                offset,
                end_page,
                end_offset,
                line,
                length,
            } = pending.output
            else {
                continue;
            };
            if (end_page, end_offset) <= (page, offset) {
                continue;
            }
            entries.push(SourceMapEntry {
                output: OutputPosition {
                    line,
                    column: 1,
                    length,
                    page: Some(page),
                    offset: Some(offset),
                    end: OutputEnd::Pdf {
                        page: end_page,
                        offset: end_offset,
                    },
                },
                source: SourceRef {
                    path: pending.path,
                    span: pending.span,
                },
                kind: pending.kind.to_string(),
            });
        }
        SourceMap::new(target, entries)
    }
}

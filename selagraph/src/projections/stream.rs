//! Streaming projections (Core II, *Incremental and streaming evaluation*;
//! Extension 3, *Projections and output*).
//!
//! A projection may consume the graph as it is rendered: a streaming
//! projection emits the rendered output in graph order, one chunk at a time,
//! tagged with the node of the graph it came from. Concatenating the chunks of
//! a streaming projection gives exactly the bytes of the batch projection of
//! the same document and target.
//!
//! The streaming targets are:
//!
//! - `text`: the indented text report is written node by node, each node's
//!   lines emitted as chunks of the node before the chunks of its children;
//! - `html`: the HTML document is written node by node in the same order: the
//!   document preamble (doctype, head, table of contents, the opening
//!   `<main>`) is the [`StreamEvent::Start`] chunk, each node contributes its
//!   opening bytes before its children and its closing bytes after them, and
//!   the closing `</main></body></html>` is the [`StreamEvent::End`] chunk.
//!
//! The other targets do not stream: they are projected as a whole and emitted
//! as one [`StreamEvent::Node`] chunk carrying the document's output.
//!
//! The stream contract a projection consumes is [`StreamEvent`]: the start
//! bytes, a sequence of [`StreamEvent::Node`] chunks in graph order, and the
//! end bytes. The same stream is served as an iterator ([`project_stream`],
//! [`project_stream_with_options`]) and by push ([`stream_projection`]),
//! which hands each event to a consumer as it is produced and which the
//! command line's `--stream` path writes to the output as it renders.

use std::vec::IntoIter;

use crate::core::{Diagnostic, Document, Span};

use super::{
    apply_views, html_frame, numbering, serialize_target, unknown_target, HtmlOptions, HtmlRender,
    ProjectOptions, TextRender, BINARY_TARGETS, TARGETS,
};

/// The targets that stream a whole projection node by node: `text` and
/// `html`. The other targets of [`TARGETS`] are buffered.
pub const STREAM_TARGETS: &[&str] = &["text", "html"];

/// One rendered chunk of a streaming projection: a fragment of the target
/// output and the node of the graph it was rendered from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamChunk {
    /// The path of the node the chunk came from, in the diagnostic path
    /// language (`document.#id`, `document.iso-standard.section.scope`, …).
    pub path: String,
    /// The source span of the node, where it came from source.
    pub span: Option<Span>,
    /// The rendered text of the chunk: bytes of the target output.
    pub chunk: String,
}

/// One event of a streaming projection, in output order.
///
/// Concatenating the bytes of every event's chunk — the start bytes, the
/// node chunks in order, the end bytes — gives exactly the output of the
/// batch projection of the same document and target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    /// The bytes that precede the first node of the graph: for `html` the
    /// doctype, head, table of contents and the opening `<main>` element;
    /// for `text` the table of contents where the document declares one.
    /// Empty chunks are not emitted.
    Start(String),
    /// A chunk rendered from one node of the graph, in graph order. A node
    /// whose bytes surround its children (an HTML element) contributes a
    /// chunk when its bytes are written before its first child and a chunk
    /// when its bytes are written after its last child, both under its own
    /// path; a node with no children and a text report node contribute one
    /// chunk.
    Node(StreamChunk),
    /// The bytes that follow the last node of the graph: for `html` the
    /// closing `</main></body></html>`. Empty chunks are not emitted.
    End(String),
}

impl StreamEvent {
    /// The bytes of the event.
    pub fn chunk(&self) -> &str {
        match self {
            StreamEvent::Start(chunk) | StreamEvent::End(chunk) => chunk,
            StreamEvent::Node(node) => &node.chunk,
        }
    }

    /// The path of the node the event came from: the path of a node chunk,
    /// and `document` for the start and end bytes.
    pub fn path(&self) -> &str {
        match self {
            StreamEvent::Node(node) => &node.path,
            StreamEvent::Start(_) | StreamEvent::End(_) => "document",
        }
    }
}

/// The events of a streaming projection: an iterator over the
/// [`StreamEvent`]s of the projection in output order.
///
/// [`ProjectionStream::bytes`] and [`ProjectionStream::text`] concatenate the
/// events: the result is byte for byte the output of the batch projection.
#[derive(Debug, Clone)]
pub struct ProjectionStream {
    events: IntoIter<StreamEvent>,
}

impl ProjectionStream {
    fn new(events: Vec<StreamEvent>) -> Self {
        ProjectionStream {
            events: events.into_iter(),
        }
    }

    /// The number of events the stream still holds.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Whether the projection produced no event.
    pub fn is_empty(&self) -> bool {
        self.events.len() == 0
    }

    /// The node chunks among the events the stream still holds.
    pub fn node_chunks(&self) -> impl Iterator<Item = &StreamChunk> {
        self.events
            .as_slice()
            .iter()
            .filter_map(|event| match event {
                StreamEvent::Node(chunk) => Some(chunk),
                StreamEvent::Start(_) | StreamEvent::End(_) => None,
            })
    }

    /// The projected bytes: the concatenation of every event's chunk, equal
    /// to the bytes of the batch projection of the same document and target.
    pub fn bytes(self) -> Vec<u8> {
        let mut out = Vec::new();
        for event in self {
            out.extend_from_slice(event.chunk().as_bytes());
        }
        out
    }

    /// The projected text: the concatenation of every event's chunk.
    pub fn text(self) -> String {
        let mut out = String::new();
        for event in self {
            out.push_str(event.chunk());
        }
        out
    }
}

impl Iterator for ProjectionStream {
    type Item = StreamEvent;

    fn next(&mut self) -> Option<StreamEvent> {
        self.events.next()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.events.size_hint()
    }
}

impl ExactSizeIterator for ProjectionStream {}

/// Project a document to a target as a stream of [`StreamEvent`]s in graph
/// order.
///
/// The events concatenate to exactly the bytes [`super::project`] returns for
/// the same document and target. The `text` and `html` targets stream node by
/// node ([`STREAM_TARGETS`]); the other targets are projected as a whole and
/// emitted as one node chunk carrying the document's output.
///
/// An unknown target returns `SG-Unresolved-006` naming the target, as
/// [`super::project`] does; the views of the document are resolved and
/// applied before the stream is produced, as [`super::project`] does.
///
/// The stream is rendered when this function is called and returned as an
/// iterator over its events; [`stream_projection`] hands each event to a
/// consumer as it is rendered.
pub fn project_stream(
    document: &Document,
    target: &str,
) -> Result<ProjectionStream, Vec<Diagnostic>> {
    project_stream_with_options(document, target, &ProjectOptions::default())
}

/// Project a document to a target as a stream of [`StreamEvent`]s with
/// explicit projection options ([`ProjectOptions`]).
///
/// As [`project_stream`], with the options of each target: the HTML theme and
/// syntax highlighting ([`HtmlOptions`]).
pub fn project_stream_with_options(
    document: &Document,
    target: &str,
    options: &ProjectOptions,
) -> Result<ProjectionStream, Vec<Diagnostic>> {
    let mut events = Vec::new();
    stream_projection(document, target, options, |event| events.push(event))?;
    Ok(ProjectionStream::new(events))
}

/// Project a document to a target, handing each [`StreamEvent`] to `consume`
/// as it is rendered, in graph order.
///
/// The consumer is the projection: it receives the start bytes, then the node
/// chunks as the target is rendered, then the end bytes. The concatenation of
/// the chunks given to `consume` is exactly the bytes of [`super::project`].
/// The `text` and `html` targets produce events as the graph is walked; the
/// other targets are buffered and handed over as one node chunk.
///
/// An unknown target returns `SG-Unresolved-006` before any event is
/// produced.
pub fn stream_projection<F>(
    document: &Document,
    target: &str,
    options: &ProjectOptions,
    mut consume: F,
) -> Result<(), Vec<Diagnostic>>
where
    F: FnMut(StreamEvent),
{
    if !TARGETS.contains(&target) {
        return Err(unknown_target(document, target));
    }
    if BINARY_TARGETS.contains(&target) {
        return Err(vec![Diagnostic {
            constraint: Some("streaming target: text-only".to_string()),
            suggestion: None,
            code: "SG-Unresolved-006".to_string(),
            path: "document".to_string(),
            slot: None,
            value: Some(target.to_string()),
            message: format!(
                "the `{target}` target produces a binary archive and cannot be streamed as text"
            ),
            span: document.root.span.or(document.root.type_span),
        }]);
    }
    let projected = apply_views(document, target)?;
    match target {
        "text" => {
            stream_text(&projected, &mut consume);
            Ok(())
        }
        "html" => {
            stream_html(&projected, options.html, &mut consume);
            Ok(())
        }
        _ => {
            let bytes = serialize_target(&projected, target, options);
            let chunk = String::from_utf8_lossy(&bytes).into_owned();
            let path = "document".to_string();
            let span = projected.root.span.or(projected.root.type_span);
            consume(StreamEvent::Node(StreamChunk { path, span, chunk }));
            Ok(())
        }
    }
}

/// Stream the `text` target: the table of contents where the document
/// declares one, then every node of the graph in document order.
fn stream_text(document: &Document, consume: &mut dyn FnMut(StreamEvent)) {
    let presentation = numbering::presentation(document, "text");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let mut out = StreamOut::streamed(consume);
    if presentation.toc && !numbering.toc().is_empty() {
        out.push_str("table of contents:\n");
        for entry in numbering.toc() {
            out.push_str(&format!(
                "{}{}\n",
                "  ".repeat(entry.level + 1),
                entry.label
            ));
        }
    }
    let mut render = TextRender {
        numbering: &numbering,
        map: None,
    };
    render.write_node(&mut out, &document.root, 0, "document");
    out.finish();
}

/// Stream the `html` target: the preamble, then every node of the graph in
/// document order, then the closing wrapper.
fn stream_html(document: &Document, options: HtmlOptions, consume: &mut dyn FnMut(StreamEvent)) {
    let frame = html_frame(document, options);
    let mut out = StreamOut::streamed(consume);
    // The preamble is flushed as the Start event when the root node begins.
    out.push_str(&frame.preamble);
    let mut render = HtmlRender {
        numbering: &frame.numbering,
        highlight: frame.highlight,
        map: None,
    };
    render.write_html_node(
        &mut out,
        &document.root,
        1,
        "document",
        &frame.document_locale,
    );
    out.push_str(&frame.closing);
    out.finish();
}

/// The bytes written so far, with the node each run of bytes belongs to.
///
/// In batch mode the bytes accumulate in one string and are the projection's
/// output. In streaming mode the bytes of a node are flushed to the consumer
/// as a [`StreamChunk`] when the node ends — or earlier, when a child node
/// begins — and the bytes outside every node become the `Start` and `End`
/// events. Because both modes push exactly the same bytes, the concatenation
/// of the events is the batch output byte for byte.
pub(super) struct StreamOut<'a> {
    text: String,
    stream: Option<&'a mut dyn FnMut(StreamEvent)>,
    current: Option<ChunkSite>,
    enclosing: Vec<Option<ChunkSite>>,
    started: bool,
}

struct ChunkSite {
    path: String,
    span: Option<Span>,
}

impl<'a> StreamOut<'a> {
    /// A batch output: the bytes accumulate in one string.
    pub(super) fn buffered() -> Self {
        StreamOut {
            text: String::new(),
            stream: None,
            current: None,
            enclosing: Vec::new(),
            started: false,
        }
    }

    /// A batch output starting with `text`.
    pub(super) fn buffered_with(text: String) -> Self {
        StreamOut {
            text,
            stream: None,
            current: None,
            enclosing: Vec::new(),
            started: false,
        }
    }

    /// A streaming output: the bytes are flushed as events to `consume`.
    pub(super) fn streamed(consume: &'a mut dyn FnMut(StreamEvent)) -> Self {
        StreamOut {
            text: String::new(),
            stream: Some(consume),
            current: None,
            enclosing: Vec::new(),
            started: false,
        }
    }

    /// Whether the output streams its bytes.
    pub(super) fn is_streaming(&self) -> bool {
        self.stream.is_some()
    }

    pub(super) fn push_str(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub(super) fn push(&mut self, character: char) {
        self.text.push(character);
    }

    pub(super) fn len(&self) -> usize {
        self.text.len()
    }

    pub(super) fn as_str(&self) -> &str {
        &self.text
    }

    /// Begin the bytes of one node: the bytes written so far are flushed.
    pub(super) fn begin_node(&mut self, path: &str, span: Option<Span>) {
        self.flush();
        self.enclosing.push(self.current.take());
        self.current = Some(ChunkSite {
            path: path.to_string(),
            span,
        });
    }

    /// End the bytes of the current node.
    pub(super) fn end_node(&mut self) {
        self.flush();
        self.current = self.enclosing.pop().flatten();
    }

    /// Flush the bytes written so far and hand the events to the consumer,
    /// outside any node.
    pub(super) fn emit_events(&mut self, events: impl IntoIterator<Item = StreamEvent>) {
        self.flush();
        for event in events {
            if let Some(stream) = self.stream.as_mut() {
                stream(event);
            }
        }
    }

    /// Flush the bytes written after the last node as the end event.
    pub(super) fn finish(&mut self) {
        self.flush();
    }

    /// The accumulated batch output.
    pub(super) fn into_text(self) -> String {
        self.text
    }

    fn flush(&mut self) {
        if self.stream.is_none() || self.text.is_empty() {
            return;
        }
        let chunk = std::mem::take(&mut self.text);
        let event = match &self.current {
            Some(site) => StreamEvent::Node(StreamChunk {
                path: site.path.clone(),
                span: site.span,
                chunk,
            }),
            None if !self.started => StreamEvent::Start(chunk),
            None => StreamEvent::End(chunk),
        };
        self.started = true;
        if let Some(stream) = self.stream.as_mut() {
            stream(event);
        }
    }
}

/// Trim the start and the end of the concatenation of `events` the way the
/// batch HTML renderer trims an inline node's buffer: the events are the
/// bytes of the nested node, and the whitespace the batch renderer trims is
/// removed from the first and last chunks that carry it.
pub(super) fn trim_events(events: Vec<StreamEvent>) -> Vec<StreamEvent> {
    let total: usize = events.iter().map(|event| event.chunk().len()).sum();
    let joined: String = events.iter().map(StreamEvent::chunk).collect();
    let keep_start = joined.len() - joined.trim_start().len();
    let keep_end = joined.trim_end().len();
    if keep_start == 0 && keep_end == total {
        return events;
    }
    let mut out = Vec::new();
    let mut offset = 0usize;
    for event in events {
        let chunk = event.chunk().to_string();
        let start = offset;
        let end = offset + chunk.len();
        offset = end;
        let from = keep_start.max(start);
        let to = keep_end.min(end);
        if from >= to {
            continue;
        }
        let trimmed = match chunk.get(from - start..to - start) {
            Some(trimmed) => trimmed.to_string(),
            None => continue,
        };
        out.push(match event {
            StreamEvent::Start(_) => StreamEvent::Start(trimmed),
            StreamEvent::End(_) => StreamEvent::End(trimmed),
            StreamEvent::Node(mut node) => {
                node.chunk = trimmed;
                StreamEvent::Node(node)
            }
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Document, Node, Value};
    use crate::projections::project_with_options;

    fn document_from(source: &str) -> Document {
        crate::parser::parse(source).expect("the document parses")
    }

    /// The paths of the nodes a document declares, in graph order — the
    /// order a streaming projection emits them in.
    fn graph_order(document: &Document) -> Vec<String> {
        let mut paths = Vec::new();
        fn visit(node: &Node, path: &str, paths: &mut Vec<String>) {
            paths.push(path.to_string());
            for (key, value) in &node.slots {
                visit_value(value, &format!("{path}.{key}"), paths);
            }
            for value in &node.content {
                visit_value(value, path, paths);
            }
        }
        fn visit_value(value: &Value, base: &str, paths: &mut Vec<String>) {
            match value {
                Value::Node(node) => visit(node, &crate::core::child_path(base, node), paths),
                Value::List(items) => {
                    for item in items {
                        visit_value(item, base, paths);
                    }
                }
                Value::Map(map) => {
                    for item in map.values() {
                        visit_value(item, base, paths);
                    }
                }
                _ => {}
            }
        }
        visit(&document.root, "document", &mut paths);
        paths
    }

    /// The paths of the node chunks in first-occurrence order.
    fn emitted_order(stream: ProjectionStream) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for event in stream {
            if let StreamEvent::Node(chunk) = event {
                if out.last().map(String::as_str) != Some(chunk.path.as_str())
                    && !out.contains(&chunk.path)
                {
                    out.push(chunk.path);
                }
            }
        }
        out
    }

    const SAMPLE: &str = "~~ Scope\ntype: iso-standard.section.scope\n\nRice is a grain.\n\n* First item\n* Second item\n\n~~ Terms\ntype: iso-standard.section.terms\n\nA term.\n";

    #[test]
    fn a_text_stream_concatenates_to_the_batch_projection() {
        let document = document_from(SAMPLE);
        let batch = crate::projections::project(&document, "text").expect("the text target");
        let stream = project_stream(&document, "text").expect("the stream");
        let events: Vec<StreamEvent> = stream.clone().collect();
        assert_eq!(stream.text().into_bytes(), batch);
        assert!(events
            .iter()
            .any(|event| matches!(event, StreamEvent::Node(_))));
    }

    #[test]
    fn an_html_stream_concatenates_to_the_batch_projection() {
        let document = document_from(SAMPLE);
        let batch = crate::projections::project(&document, "html").expect("the html target");
        let stream = project_stream(&document, "html").expect("the stream");
        assert_eq!(stream.text().into_bytes(), batch);
    }

    #[test]
    fn html_streams_with_the_document_options() {
        let document = document_from(SAMPLE);
        let options = ProjectOptions {
            html: HtmlOptions {
                theme: crate::projections::Theme::Light,
                highlight: true,
            },
        };
        let batch = project_with_options(&document, "html", &options).expect("the batch");
        let stream = project_stream_with_options(&document, "html", &options).expect("the stream");
        assert_eq!(stream.bytes(), batch);
    }

    #[test]
    fn a_text_stream_emits_nodes_in_graph_order() {
        let document = document_from(SAMPLE);
        let expected = graph_order(&document);
        let emitted = emitted_order(project_stream(&document, "text").expect("the stream"));
        assert_eq!(emitted, expected);
    }

    #[test]
    fn an_html_stream_emits_nodes_in_graph_order() {
        let document = document_from(SAMPLE);
        let expected = graph_order(&document);
        let emitted = emitted_order(project_stream(&document, "html").expect("the stream"));
        assert_eq!(emitted, expected);
    }

    #[test]
    fn a_buffered_target_streams_as_one_chunk() {
        let document = document_from(SAMPLE);
        for target in TARGETS
            .iter()
            .copied()
            .filter(|target| !STREAM_TARGETS.contains(target) && !BINARY_TARGETS.contains(target))
        {
            let batch = crate::projections::project(&document, target).expect("the batch");
            let stream = project_stream(&document, target).expect("the stream");
            let events: Vec<StreamEvent> = stream.collect();
            assert_eq!(events.len(), 1, "{target}");
            assert!(matches!(events[0], StreamEvent::Node(_)), "{target}");
            let bytes: Vec<u8> = events
                .iter()
                .flat_map(|event| event.chunk().as_bytes().to_vec())
                .collect();
            assert_eq!(bytes, batch, "{target}");
        }
    }

    #[test]
    fn a_binary_target_is_refused_by_the_text_stream() {
        let document = document_from(SAMPLE);
        let error = project_stream(&document, "epub").expect_err("the binary target is refused");
        assert_eq!(error[0].code, "SG-Unresolved-006");
        assert!(error[0].message.contains("binary"), "{:?}", error[0]);
    }

    #[test]
    fn a_stream_emits_each_event_as_it_renders() {
        let document = document_from(SAMPLE);
        let mut events = Vec::new();
        stream_projection(&document, "html", &ProjectOptions::default(), |event| {
            events.push(event)
        })
        .expect("the stream");
        let stream: Vec<StreamEvent> = project_stream(&document, "html")
            .expect("the stream")
            .collect();
        assert_eq!(events, stream);
        assert!(matches!(events.first(), Some(StreamEvent::Start(_))));
        assert!(matches!(events.last(), Some(StreamEvent::End(_))));
    }

    #[test]
    fn an_unknown_target_is_sg_unresolved_006() {
        let document = document_from(SAMPLE);
        let error = project_stream(&document, "nope").expect_err("an unknown target");
        assert_eq!(error[0].code, "SG-Unresolved-006");
    }

    #[test]
    fn a_view_applies_before_the_stream() {
        let source = "template card(c: rice.grain) -> rice.grain {\n  title: \"Card\"\n}\n\nview rice.grain {\n  show: card\n}\n\n~~ Scope\ntype: rice.grain\n\nA grain.\n";
        let document = document_from(source);
        let batch = crate::projections::project(&document, "html").expect("the batch");
        let stream = project_stream(&document, "html").expect("the stream");
        assert_eq!(stream.text().into_bytes(), batch);
        assert!(
            String::from_utf8(batch).unwrap().contains("Card"),
            "the view's template reaches the projection"
        );
    }
}

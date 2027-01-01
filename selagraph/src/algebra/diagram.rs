//! Diagrams: the etassia diagram model and the Mermaid and PlantUML surfaces
//! (Extension 2, *Mermaid and PlantUML*; Extension 9, *Diagrams*).
//!
//! A diagram is a graph of [`DiagramNode`]s and [`DiagramEdge`]s, independent
//! of the surface it was read from: the same diagram read from Mermaid and
//! from PlantUML is equal when its nodes and edges are equal. [`Diagram::parse`]
//! reads the two surfaces, [`Diagram::render`] writes them back, and
//! [`Diagram::to_svg`] renders the diagram model to SVG. A surface text that
//! does not parse is a [`DiagramError`], which the parser reports as
//! `SG-Surface-001`.

use std::fmt;

use crate::core::{child_path, Diagnostic, Document, Node, Value};

/// The surfaces the diagram model reads and writes.
pub const DIAGRAM_SURFACES: &[&str] = &["mermaid", "plantuml"];

/// A node of a diagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramNode {
    /// The identifier the diagram gives the node (`A`, `Concept`, `Order`).
    pub id: String,
    /// The display label (`Author`, `Concept`).
    pub label: String,
    /// The kind of node (`participant`, `actor`, `class`, `interface`,
    /// `enum`, `state`, `node`).
    pub kind: String,
    /// Members of a class or enumeration, in declaration order.
    pub members: Vec<String>,
}

/// A relation between two diagram nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagramEdge {
    /// The identifier of the source node.
    pub from: String,
    /// The identifier of the target node.
    pub to: String,
    /// The label of the edge, where it carries one.
    pub label: Option<String>,
    /// The semantic relation (`message`, `association`, `inheritance`,
    /// `composition`, `aggregation`, `dependency`, `transition`, `flow`).
    pub relation: String,
    /// Whether the edge is drawn dashed.
    pub dashed: bool,
    /// The arrow head (`arrow`, `none`, `cross`, `open`, `triangle`,
    /// `diamond`, `diamond-filled`).
    pub arrow: String,
    /// The multiplicity at the source end, where declared.
    pub from_multiplicity: Option<String>,
    /// The multiplicity at the target end, where declared.
    pub to_multiplicity: Option<String>,
}

/// A diagram: its kind (`sequence`, `class`, `state`, `flow`) and its nodes
/// and edges. Two diagrams are equal when their kind, nodes and edges are
/// equal, regardless of the surface they were read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagram {
    /// The kind of diagram (`sequence`, `class`, `state`, `flow`).
    pub kind: String,
    /// The nodes in declaration order.
    pub nodes: Vec<DiagramNode>,
    /// The edges in declaration order.
    pub edges: Vec<DiagramEdge>,
}

/// A diagram surface text that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagramError {
    /// The surface name is not one the diagram model declares.
    UnsupportedSurface(String),
    /// The text does not parse.
    Parse {
        /// The surface that failed to parse the text.
        surface: String,
        /// The line of the failure, counting from 1.
        line: usize,
        /// What the surface could not read.
        message: String,
    },
}

impl fmt::Display for DiagramError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiagramError::UnsupportedSurface(surface) => write!(
                formatter,
                "the diagram surface `{surface}` is not supported (supported: {})",
                DIAGRAM_SURFACES.join(", ")
            ),
            DiagramError::Parse {
                surface,
                line,
                message,
            } => write!(formatter, "{surface} line {line}: {message}"),
        }
    }
}

impl std::error::Error for DiagramError {}

fn parse_error(surface: &str, line: usize, message: impl Into<String>) -> DiagramError {
    DiagramError::Parse {
        surface: surface.to_string(),
        line,
        message: message.into(),
    }
}

impl Diagram {
    /// Read a diagram from `surface` (`mermaid` or `plantuml`) and `text`.
    pub fn parse(surface: &str, text: &str) -> Result<Diagram, DiagramError> {
        match surface.trim().to_ascii_lowercase().as_str() {
            "mermaid" => parse_mermaid(text),
            "plantuml" => parse_plantuml(text),
            other => Err(DiagramError::UnsupportedSurface(other.to_string())),
        }
    }

    /// Render the diagram back to `target` (`mermaid` or `plantuml`).
    pub fn render(&self, target: &str) -> Result<String, DiagramError> {
        match target.trim().to_ascii_lowercase().as_str() {
            "mermaid" => Ok(self.render_mermaid()),
            "plantuml" => Ok(self.render_plantuml()),
            other => Err(DiagramError::UnsupportedSurface(other.to_string())),
        }
    }

    /// Render the diagram model to SVG.
    pub fn to_svg(&self) -> String {
        render_diagram_svg(self)
    }

    /// The node with `id`, where present.
    pub fn node(&self, id: &str) -> Option<&DiagramNode> {
        self.nodes.iter().find(|node| node.id == id)
    }
}

fn simple_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
        })
}

fn mermaid_id(id: &str) -> String {
    if simple_id(id) {
        id.to_string()
    } else {
        format!("\"{}\"", id.replace('"', "'"))
    }
}

fn unquote(text: &str) -> String {
    let trimmed = text.trim();
    let quoted = trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')));
    if quoted {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        trimmed.to_string()
    }
}

// ---------------------------------------------------------------------------
// Diagram builder
// ---------------------------------------------------------------------------

struct DiagramBuilder {
    kind: String,
    nodes: Vec<DiagramNode>,
    edges: Vec<DiagramEdge>,
}

impl DiagramBuilder {
    fn new(kind: &str) -> Self {
        DiagramBuilder {
            kind: kind.to_string(),
            nodes: Vec::new(),
            edges: Vec::new(),
        }
    }

    fn node(&mut self, id: &str, kind: &str, label: Option<&str>) -> &mut DiagramNode {
        let id = id.trim().to_string();
        if let Some(index) = self.nodes.iter().position(|node| node.id == id) {
            let node = &mut self.nodes[index];
            if let Some(label) = label {
                let label = label.trim();
                if !label.is_empty() {
                    node.label = label.to_string();
                }
            }
            if !kind.is_empty() && node.kind.is_empty() {
                node.kind = kind.to_string();
            }
            return &mut self.nodes[index];
        }
        let label = label
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(&id)
            .to_string();
        self.nodes.push(DiagramNode {
            id: id.clone(),
            label,
            kind: kind.to_string(),
            members: Vec::new(),
        });
        self.nodes.last_mut().expect("a node was pushed")
    }

    fn edge(&mut self, edge: DiagramEdge) {
        if edge.from.trim().is_empty() || edge.to.trim().is_empty() {
            return;
        }
        self.edges.push(edge);
    }

    fn finish(self) -> Diagram {
        Diagram {
            kind: self.kind,
            nodes: self.nodes,
            edges: self.edges,
        }
    }
}

// ---------------------------------------------------------------------------
// Relations shared by the class, state and flow surfaces
// ---------------------------------------------------------------------------

const RELATION_TOKENS: &[&str] = &[
    "..|>", "<|..", "--|>", "<|--", "*--", "--*", "o--", "--o", "-->", "<--", "..>", "<..", "..",
    "--",
];

fn find_relation(text: &str) -> Option<(usize, &'static str)> {
    let mut best: Option<(usize, &'static str)> = None;
    for &token in RELATION_TOKENS {
        if let Some(index) = text.find(token) {
            let replace = match best {
                None => true,
                Some((best_index, best_token)) => {
                    index < best_index || (index == best_index && token.len() > best_token.len())
                }
            };
            if replace {
                best = Some((index, token));
            }
        }
    }
    best
}

fn split_label(text: &str) -> (&str, Option<String>) {
    let mut quote: Option<char> = None;
    for (index, character) in text.char_indices() {
        if let Some(current) = quote {
            if character == current {
                quote = None;
            }
            continue;
        }
        if character == '"' || character == '\'' {
            quote = Some(character);
        } else if character == ':' {
            let label = text[index + 1..].trim();
            let label = if label.is_empty() {
                None
            } else {
                Some(unquote(label))
            };
            return (text[..index].trim(), label);
        }
    }
    (text.trim(), None)
}

fn split_multiplicity_left(text: &str) -> (String, Option<String>) {
    let trimmed = text.trim();
    if let Some(stripped) = trimmed.strip_suffix('"') {
        if let Some(open) = stripped.rfind('"') {
            let name = stripped[..open].trim();
            let multiplicity = stripped[open + 1..].to_string();
            if !name.is_empty() {
                return (unquote(name), Some(multiplicity));
            }
        }
    }
    (unquote(trimmed), None)
}

fn split_multiplicity_right(text: &str) -> (String, Option<String>) {
    let trimmed = text.trim();
    if let Some(stripped) = trimmed.strip_prefix('"') {
        if let Some(close) = stripped.find('"') {
            let multiplicity = stripped[..close].to_string();
            let name = stripped[close + 1..].trim();
            if !name.is_empty() {
                return (unquote(name), Some(multiplicity));
            }
        }
    }
    (unquote(trimmed), None)
}

struct RelationLine {
    from: String,
    to: String,
    relation: String,
    dashed: bool,
    arrow: String,
    from_multiplicity: Option<String>,
    to_multiplicity: Option<String>,
    label: Option<String>,
}

fn classify_relation(token: &str) -> (&'static str, bool, &'static str, bool) {
    match token {
        "<|--" => ("inheritance", false, "triangle", false),
        "--|>" => ("inheritance", false, "triangle", true),
        "<|.." => ("inheritance", true, "triangle", false),
        "..|>" => ("inheritance", true, "triangle", true),
        "*--" => ("composition", false, "diamond-filled", false),
        "--*" => ("composition", false, "diamond-filled", true),
        "o--" => ("aggregation", false, "diamond", false),
        "--o" => ("aggregation", false, "diamond", true),
        "-->" => ("association", false, "arrow", false),
        "<--" => ("association", false, "arrow", true),
        "..>" => ("dependency", true, "arrow", false),
        "<.." => ("dependency", true, "arrow", true),
        ".." => ("dependency", true, "none", false),
        _ => ("association", false, "none", false),
    }
}

fn parse_relation_line(line: &str, kind: &str) -> Option<RelationLine> {
    let (body, label) = split_label(line);
    let (index, token) = find_relation(body)?;
    let left = body[..index].trim();
    let right = body[index + token.len()..].trim();
    let (left_name, from_multiplicity) = split_multiplicity_left(left);
    let (right_name, to_multiplicity) = split_multiplicity_right(right);
    if left_name.is_empty() || right_name.is_empty() {
        return None;
    }
    let (relation, dashed, arrow, reversed) = classify_relation(token);
    let (from, to) = if reversed {
        (right_name, left_name)
    } else {
        (left_name, right_name)
    };
    let (from_multiplicity, to_multiplicity) = if reversed {
        (to_multiplicity, from_multiplicity)
    } else {
        (from_multiplicity, to_multiplicity)
    };
    Some(RelationLine {
        from,
        to,
        relation: if kind == "state" && relation == "association" {
            "transition".to_string()
        } else if kind == "flow" && relation == "association" {
            "flow".to_string()
        } else {
            relation.to_string()
        },
        dashed,
        arrow: arrow.to_string(),
        from_multiplicity,
        to_multiplicity,
        label,
    })
}

fn push_relation(builder: &mut DiagramBuilder, relation: RelationLine, node_kind: &str) {
    builder.node(&relation.from, node_kind, None);
    builder.node(&relation.to, node_kind, None);
    builder.edge(DiagramEdge {
        from: relation.from,
        to: relation.to,
        label: relation.label,
        relation: relation.relation,
        dashed: relation.dashed,
        arrow: relation.arrow,
        from_multiplicity: relation.from_multiplicity,
        to_multiplicity: relation.to_multiplicity,
    });
}

// ---------------------------------------------------------------------------
// Sequence messages
// ---------------------------------------------------------------------------

const SEQUENCE_TOKENS: &[&str] = &[
    "<<-->>", "<<->>", "-->>", "->>", "-->", "->", "--x", "-x", "--)", "-)", "->o", "--o", "-\\",
    "--\\", "-/", "--/",
];

struct MessageLine {
    from: String,
    to: String,
    label: Option<String>,
    dashed: bool,
    arrow: String,
}

fn parse_message_line(line: &str) -> Option<MessageLine> {
    let (body, label) = split_label(line);
    let mut best: Option<(usize, &'static str)> = None;
    for &token in SEQUENCE_TOKENS {
        if let Some(index) = body.find(token) {
            let replace = match best {
                None => true,
                Some((best_index, best_token)) => {
                    index < best_index || (index == best_index && token.len() > best_token.len())
                }
            };
            if replace {
                best = Some((index, token));
            }
        }
    }
    let (index, token) = best?;
    let left = body[..index].trim();
    let mut right = body[index + token.len()..].trim();
    if let Some(stripped) = right.strip_prefix(['+', '-']) {
        if !stripped.is_empty() && !stripped.starts_with('-') {
            right = stripped.trim();
        }
    }
    let from = unquote(left);
    let to = unquote(right);
    if from.is_empty() || to.is_empty() {
        return None;
    }
    let dashed = token.contains("--");
    let reversed = token.starts_with('<');
    let arrow = if token.contains('x') {
        "cross"
    } else if token.contains(')') {
        "open"
    } else {
        "arrow"
    };
    let (from, to) = if reversed { (to, from) } else { (from, to) };
    Some(MessageLine {
        from,
        to,
        label,
        dashed,
        arrow: arrow.to_string(),
    })
}

fn push_message(builder: &mut DiagramBuilder, message: MessageLine, node_kind: &str) {
    builder.node(&message.from, node_kind, None);
    builder.node(&message.to, node_kind, None);
    builder.edge(DiagramEdge {
        from: message.from,
        to: message.to,
        label: message.label,
        relation: "message".to_string(),
        dashed: message.dashed,
        arrow: message.arrow,
        from_multiplicity: None,
        to_multiplicity: None,
    });
}

// ---------------------------------------------------------------------------
// Mermaid
// ---------------------------------------------------------------------------

fn parse_mermaid(text: &str) -> Result<Diagram, DiagramError> {
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let raw_lines: Vec<&str> = text.lines().collect();
    let mut index = 0usize;
    let mut in_front_matter = false;
    if raw_lines.first().is_some_and(|line| line.trim() == "---") {
        in_front_matter = true;
        index = 1;
    }
    while index < raw_lines.len() {
        let line = raw_lines[index];
        let trimmed = line.trim();
        if in_front_matter {
            if trimmed == "---" {
                in_front_matter = false;
            }
            index += 1;
            continue;
        }
        if trimmed.starts_with("%%") || trimmed.is_empty() {
            index += 1;
            continue;
        }
        lines.push((index + 1, line));
        index += 1;
    }
    let Some((header_line, first)) = lines.first().map(|(line, text)| (*line, text.trim())) else {
        return Err(parse_error("mermaid", 1, "the diagram declares no content"));
    };
    let header_word = first.split_whitespace().next().unwrap_or("");
    let (kind, rest_lines) = match header_word {
        "sequenceDiagram" => ("sequence", &lines[1..]),
        "classDiagram" | "classDiagram-v2" => ("class", &lines[1..]),
        "stateDiagram" | "stateDiagram-v2" => ("state", &lines[1..]),
        "flowchart" | "graph" => ("flow", &lines[1..]),
        other => {
            return Err(parse_error(
                "mermaid",
                header_line,
                format!("expected a Mermaid diagram header, got `{other}`"),
            ))
        }
    };
    match kind {
        "sequence" => parse_mermaid_sequence(rest_lines),
        "class" => parse_mermaid_class(rest_lines),
        "state" => parse_mermaid_state(rest_lines),
        "flow" => parse_mermaid_flow(rest_lines),
        _ => unreachable!("the header maps every kind"),
    }
}

fn mermaid_block_keyword(line: &str) -> Option<&'static str> {
    let first = line
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match first.as_str() {
        "loop" | "alt" | "else" | "opt" | "par" | "and" | "critical" | "option" | "break"
        | "rect" | "box" => Some("open"),
        "end" => Some("close"),
        _ => None,
    }
}

fn parse_mermaid_sequence(lines: &[(usize, &str)]) -> Result<Diagram, DiagramError> {
    let mut builder = DiagramBuilder::new("sequence");
    let mut blocks: Vec<usize> = Vec::new();
    let mut note_block: Option<usize> = None;
    for (line_number, raw) in lines {
        let line = raw.trim();
        let lower = line.to_ascii_lowercase();
        if note_block.is_some() {
            if lower.starts_with("end note") {
                note_block = None;
            }
            continue;
        }
        if lower.starts_with("note ") || lower == "note" {
            if !lower.contains(':') {
                note_block = Some(*line_number);
            }
            continue;
        }
        if let Some(keyword) = mermaid_block_keyword(line) {
            if keyword == "open" {
                blocks.push(*line_number);
            } else if blocks.pop().is_none() {
                return Err(parse_error(
                    "mermaid",
                    *line_number,
                    "`end` closes no open block",
                ));
            }
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or("");
        let lower_first = first.to_ascii_lowercase();
        match lower_first.as_str() {
            "participant" | "actor" | "boundary" | "control" | "entity" | "database"
            | "collections" | "queue" => {
                let rest = line[first.len()..].trim();
                let (id, label) = match rest.split_once(" as ") {
                    Some((left, right)) => (unquote(left), Some(unquote(right))),
                    None => (unquote(rest), None),
                };
                if id.is_empty() {
                    return Err(parse_error(
                        "mermaid",
                        *line_number,
                        "the participant declares no name",
                    ));
                }
                builder.node(&id, &lower_first, label.as_deref());
                continue;
            }
            "activate" | "deactivate" | "autonumber" => {
                if lower_first == "activate" {
                    let id = line[first.len()..].trim();
                    if !id.is_empty() {
                        builder.node(id, "participant", None);
                    }
                }
                continue;
            }
            "links" | "link" | "properties" | "details" => continue,
            _ => {}
        }
        if let Some(message) = parse_message_line(line) {
            push_message(&mut builder, message, "participant");
            continue;
        }
        return Err(parse_error(
            "mermaid",
            *line_number,
            format!("cannot read the sequence diagram line `{line}`"),
        ));
    }
    if let Some(line) = blocks.pop() {
        return Err(parse_error(
            "mermaid",
            line,
            "a block is opened and not closed with `end`",
        ));
    }
    if let Some(line) = note_block {
        return Err(parse_error(
            "mermaid",
            line,
            "a note block is opened and not closed with `end note`",
        ));
    }
    if builder.nodes.is_empty() && builder.edges.is_empty() {
        return Err(parse_error(
            "mermaid",
            lines.first().map(|(line, _)| *line).unwrap_or(1),
            "the sequence diagram declares no participant or message",
        ));
    }
    Ok(builder.finish())
}

fn strip_mermaid_class_suffix(name: &str) -> String {
    let name = name.trim();
    let name = name.split('~').next().unwrap_or(name);
    unquote(name.trim())
}

fn parse_mermaid_class(lines: &[(usize, &str)]) -> Result<Diagram, DiagramError> {
    let mut builder = DiagramBuilder::new("class");
    let mut open_class: Option<String> = None;
    let mut skip_depth = 0usize;
    for (line_number, raw) in lines {
        let line = raw.trim();
        if skip_depth > 0 {
            skip_depth += line.matches('{').count();
            skip_depth = skip_depth.saturating_sub(line.matches('}').count());
            continue;
        }
        if open_class.is_some() {
            if line == "}" {
                open_class = None;
                continue;
            }
            let id = open_class.clone().unwrap_or_default();
            if line.starts_with("<<") && line.ends_with(">>") {
                let stereotype = line
                    .trim_matches(|c| c == '<' || c == '>')
                    .to_ascii_lowercase();
                if let Some(node) = builder.nodes.iter_mut().find(|node| node.id == id) {
                    node.kind = match stereotype.as_str() {
                        "interface" => "interface".to_string(),
                        "abstract" => "abstract".to_string(),
                        "enumeration" | "enum" => "enum".to_string(),
                        _ => node.kind.clone(),
                    };
                }
                continue;
            }
            if line.is_empty() {
                continue;
            }
            if let Some(node) = builder.nodes.iter_mut().find(|node| node.id == id) {
                node.members.push(line.to_string());
            }
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("namespace ") {
            if line.contains('{') && !line.contains('}') {
                skip_depth = 1;
            }
            continue;
        }
        if lower == "}"
            || lower.starts_with("direction ")
            || lower.starts_with("classdef ")
            || lower.starts_with("cssclass ")
            || lower.starts_with("style ")
            || lower.starts_with("linkstyle ")
            || lower.starts_with("click ")
            || lower.starts_with("callback ")
            || lower.starts_with("accTitle")
            || lower.starts_with("accDescr")
            || lower.starts_with("note ")
            || lower.starts_with("title ")
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("class ") {
            let rest = rest.trim();
            let (body, inline_members) = if let Some(open) = rest.find('{') {
                let inner = rest[open + 1..].trim();
                let inline = inner
                    .strip_suffix('}')
                    .map(|inner| inner.trim().to_string());
                (&rest[..open], inline)
            } else {
                (rest, None)
            };
            let body = body.trim();
            let (name_part, stereotype) = match body.find("<<") {
                Some(index) => (
                    body[..index].trim(),
                    Some(body[index + 2..].trim_end_matches(">>").trim().to_string()),
                ),
                None => (body, None),
            };
            let name = strip_mermaid_class_suffix(name_part);
            let (id, label) = match name_part.split_once(" as ") {
                Some((left, right)) => (
                    strip_mermaid_class_suffix(left),
                    Some(strip_mermaid_class_suffix(right)),
                ),
                None => (name.clone(), None),
            };
            let kind = match stereotype.as_deref() {
                Some("interface") => "interface",
                Some("abstract") => "abstract",
                Some("enumeration") => "enum",
                _ => "class",
            };
            builder.node(&id, kind, label.as_deref().or(Some(name.as_str())));
            if let Some(inner) = inline_members {
                let id = id.clone();
                if !inner.is_empty() {
                    if inner.starts_with("<<") && inner.ends_with(">>") {
                        let stereotype = inner
                            .trim_matches(|c| c == '<' || c == '>')
                            .to_ascii_lowercase();
                        if let Some(node) = builder.nodes.iter_mut().find(|node| node.id == id) {
                            node.kind = match stereotype.as_str() {
                                "interface" => "interface".to_string(),
                                "abstract" => "abstract".to_string(),
                                "enumeration" => "enum".to_string(),
                                _ => node.kind.clone(),
                            };
                        }
                    } else if let Some(node) = builder.nodes.iter_mut().find(|node| node.id == id) {
                        for member in inner.split(';') {
                            let member = member.trim();
                            if !member.is_empty() {
                                node.members.push(member.to_string());
                            }
                        }
                    }
                }
            } else if rest.contains('{') && !rest.contains('}') {
                open_class = Some(id);
            }
            continue;
        }
        if line.starts_with("<<") {
            if let Some(index) = line.rfind(">>") {
                let stereotype = line[2..index].trim().to_ascii_lowercase();
                let name = strip_mermaid_class_suffix(line[index + 2..].trim());
                if !name.is_empty() {
                    let kind = match stereotype.as_str() {
                        "interface" => "interface",
                        "abstract" => "abstract",
                        "enumeration" | "enum" => "enum",
                        _ => "class",
                    };
                    builder.node(&name, kind, None);
                }
            }
            continue;
        }
        // A member declaration `Class : member`.
        if let Some((class_name, member)) = line.split_once(':') {
            if find_relation(class_name).is_none() && !class_name.is_empty() {
                let class_name = strip_mermaid_class_suffix(class_name);
                let node = builder.node(&class_name, "class", None);
                let member = member.trim();
                if !member.is_empty() {
                    node.members.push(member.to_string());
                }
                continue;
            }
        }
        if let Some(relation) = parse_relation_line(line, "class") {
            push_relation(&mut builder, relation, "class");
            continue;
        }
        return Err(parse_error(
            "mermaid",
            *line_number,
            format!("cannot read the class diagram line `{line}`"),
        ));
    }
    if open_class.is_some() {
        return Err(parse_error(
            "mermaid",
            lines.last().map(|(line, _)| *line).unwrap_or(1),
            "a class block is opened and not closed with `}`",
        ));
    }
    if builder.nodes.is_empty() {
        return Err(parse_error(
            "mermaid",
            lines.first().map(|(line, _)| *line).unwrap_or(1),
            "the class diagram declares no class",
        ));
    }
    Ok(builder.finish())
}

fn parse_mermaid_state(lines: &[(usize, &str)]) -> Result<Diagram, DiagramError> {
    let mut builder = DiagramBuilder::new("state");
    let mut open_state: Option<String> = None;
    for (line_number, raw) in lines {
        let line = raw.trim();
        if let Some(id) = open_state.clone() {
            if line == "}" {
                open_state = None;
                continue;
            }
            if line.is_empty() {
                continue;
            }
            if let Some(relation) = parse_relation_line(line, "state") {
                push_relation(&mut builder, relation, "state");
                continue;
            }
            if let Some(node) = builder.nodes.iter_mut().find(|node| node.id == id) {
                node.members.push(line.to_string());
                continue;
            }
        }
        let lower = line.to_ascii_lowercase();
        if line == "}"
            || lower.starts_with("direction ")
            || lower.starts_with("classdef ")
            || lower.starts_with("cssclass ")
            || lower.starts_with("style ")
            || lower.starts_with("note ")
            || lower.starts_with("title ")
            || lower.starts_with("accTitle")
            || lower.starts_with("accDescr")
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("state ") {
            let rest = rest.trim();
            let (body, has_block) = if let Some(open) = rest.find('{') {
                (&rest[..open], true)
            } else {
                (rest, false)
            };
            let (name_part, _) = match body.find("<<") {
                Some(index) => (body[..index].trim(), Some(())),
                None => (body.trim(), None),
            };
            let (id, label) = match name_part.split_once(" as ") {
                Some((left, right)) => (unquote(left), Some(unquote(right))),
                None => (unquote(name_part), None),
            };
            if id.is_empty() {
                return Err(parse_error(
                    "mermaid",
                    *line_number,
                    "the state declares no name",
                ));
            }
            let id_for_block = id.clone();
            builder.node(&id, "state", label.as_deref());
            if has_block && !rest.contains('}') {
                open_state = Some(id_for_block);
            }
            continue;
        }
        if let Some(relation) = parse_relation_line(line, "state") {
            push_relation(&mut builder, relation, "state");
            continue;
        }
        return Err(parse_error(
            "mermaid",
            *line_number,
            format!("cannot read the state diagram line `{line}`"),
        ));
    }
    if builder.nodes.is_empty() && builder.edges.is_empty() {
        return Err(parse_error(
            "mermaid",
            lines.first().map(|(line, _)| *line).unwrap_or(1),
            "the state diagram declares no state or transition",
        ));
    }
    Ok(builder.finish())
}

fn parse_flow_node(text: &str) -> Option<(DiagramNode, usize)> {
    let mut id_end = 0usize;
    for (index, character) in text.char_indices() {
        if character.is_whitespace() || matches!(character, '[' | '(' | '{' | '>' | '-' | '=' | '|')
        {
            break;
        }
        id_end = index + character.len_utf8();
    }
    if id_end == 0 {
        return None;
    }
    let id = unquote(&text[..id_end]);
    let rest = &text[id_end..];
    let (label, consumed) = if let Some(first) = rest.chars().next() {
        let close = match first {
            '[' => Some(']'),
            '(' => Some(')'),
            '{' => Some('}'),
            '>' => Some(']'),
            _ => None,
        };
        if let Some(close) = close {
            let mut depth = 0usize;
            let mut end = None;
            for (offset, character) in rest.char_indices() {
                if character == first {
                    depth += 1;
                } else if character == close {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(offset + character.len_utf8());
                        break;
                    }
                }
            }
            let end = end?;
            let inner = &rest[first.len_utf8()..end - close.len_utf8()];
            let inner = inner.trim();
            let inner = if first == '(' && inner.starts_with('(') && inner.ends_with(')') {
                inner[1..inner.len() - 1].trim()
            } else {
                inner
            };
            let label = unquote(inner);
            (label, id_end + end)
        } else {
            (id.clone(), id_end)
        }
    } else {
        (id.clone(), id_end)
    };
    let node = DiagramNode {
        id,
        label,
        kind: "node".to_string(),
        members: Vec::new(),
    };
    Some((node, consumed))
}

fn parse_mermaid_flow(lines: &[(usize, &str)]) -> Result<Diagram, DiagramError> {
    let mut builder = DiagramBuilder::new("flow");
    let mut blocks: Vec<usize> = Vec::new();
    for (line_number, raw) in lines {
        let line = raw.trim();
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("subgraph") {
            blocks.push(*line_number);
            continue;
        }
        if lower == "end" {
            if blocks.pop().is_none() {
                return Err(parse_error(
                    "mermaid",
                    *line_number,
                    "`end` closes no open subgraph",
                ));
            }
            continue;
        }
        if lower.starts_with("direction ")
            || lower.starts_with("style ")
            || lower.starts_with("classdef ")
            || lower.starts_with("class ")
            || lower.starts_with("click ")
            || lower.starts_with("linkstyle ")
        {
            continue;
        }
        let mut cursor = line;
        let Some((first_node, consumed)) = parse_flow_node(cursor) else {
            return Err(parse_error(
                "mermaid",
                *line_number,
                format!("cannot read the flow diagram line `{line}`"),
            ));
        };
        let mut previous = first_node.id.clone();
        let first_label = (first_node.label != first_node.id).then_some(first_node.label.as_str());
        builder.node(&first_node.id, "node", first_label);
        cursor = cursor[consumed..].trim_start();
        if cursor.is_empty() {
            continue;
        }
        loop {
            let arrow = ["-.->", "-->", "==>", "---"]
                .iter()
                .copied()
                .find(|token| cursor.starts_with(*token));
            let Some(arrow) = arrow else {
                return Err(parse_error(
                    "mermaid",
                    *line_number,
                    format!("expected an edge in the flow diagram line `{line}`"),
                ));
            };
            cursor = cursor[arrow.len()..].trim_start();
            let mut label = None;
            if let Some(rest) = cursor.strip_prefix('|') {
                if let Some(close) = rest.find('|') {
                    label = Some(unquote(&rest[..close]));
                    cursor = rest[close + 1..].trim_start();
                }
            }
            let Some((next_node, consumed)) = parse_flow_node(cursor) else {
                return Err(parse_error(
                    "mermaid",
                    *line_number,
                    format!("expected a target node in the flow diagram line `{line}`"),
                ));
            };
            let next_label = (next_node.label != next_node.id).then_some(next_node.label.as_str());
            builder.node(&next_node.id, "node", next_label);
            let dashed = arrow == "-.->";
            builder.edge(DiagramEdge {
                from: previous,
                to: next_node.id.clone(),
                label,
                relation: "flow".to_string(),
                dashed,
                arrow: if arrow == "---" {
                    "none".to_string()
                } else {
                    "arrow".to_string()
                },
                from_multiplicity: None,
                to_multiplicity: None,
            });
            previous = next_node.id;
            cursor = cursor[consumed..].trim_start();
            if cursor.is_empty() {
                break;
            }
        }
    }
    if let Some(line) = blocks.pop() {
        return Err(parse_error(
            "mermaid",
            line,
            "a subgraph is opened and not closed with `end`",
        ));
    }
    if builder.nodes.is_empty() {
        return Err(parse_error(
            "mermaid",
            lines.first().map(|(line, _)| *line).unwrap_or(1),
            "the flow diagram declares no node",
        ));
    }
    Ok(builder.finish())
}

// ---------------------------------------------------------------------------
// PlantUML
// ---------------------------------------------------------------------------

fn plantuml_lines(text: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut in_block_comment = false;
    for (index, raw) in text.lines().enumerate() {
        let trimmed = raw.trim();
        if in_block_comment {
            if trimmed.ends_with('/') {
                in_block_comment = false;
            }
            continue;
        }
        if trimmed == "/" {
            in_block_comment = true;
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('\'') {
            continue;
        }
        lines.push((index + 1, raw));
    }
    lines
}

fn plantuml_skip_directive(lower: &str) -> bool {
    lower.starts_with('!')
        || lower.starts_with("skinparam")
        || lower.starts_with("hide ")
        || lower.starts_with("show ")
        || lower.starts_with("title")
        || lower.starts_with("header")
        || lower.starts_with("footer")
        || lower.starts_with("legend")
        || lower.starts_with("endlegend")
        || lower.starts_with("caption")
        || lower.starts_with("scale ")
        || lower.starts_with("set ")
        || lower.starts_with("allowmixing")
        || lower.starts_with("left to right direction")
        || lower.starts_with("top to bottom direction")
        || lower.starts_with("together")
        || lower.starts_with("newpage")
        || lower.starts_with("center ")
        || lower.starts_with("right ")
        || lower.starts_with("sprite ")
        || lower.starts_with("?")
}

fn parse_plantuml(text: &str) -> Result<Diagram, DiagramError> {
    let all = plantuml_lines(text);
    let Some((start_line, start)) = all.first() else {
        return Err(parse_error(
            "plantuml",
            1,
            "the diagram declares no content",
        ));
    };
    if !start.trim().to_ascii_lowercase().starts_with("@startuml") {
        return Err(parse_error(
            "plantuml",
            *start_line,
            "the diagram does not begin with `@startuml`",
        ));
    }
    let mut body: Vec<(usize, &str)> = Vec::new();
    let mut closed = false;
    for (line_number, raw) in all.iter().skip(1) {
        let trimmed = raw.trim();
        if trimmed.to_ascii_lowercase().starts_with("@enduml") {
            closed = true;
            continue;
        }
        if closed {
            continue;
        }
        if trimmed.starts_with("@startuml") {
            return Err(parse_error(
                "plantuml",
                *line_number,
                "a nested `@startuml` is not supported",
            ));
        }
        body.push((*line_number, *raw));
    }
    if !closed {
        return Err(parse_error(
            "plantuml",
            all.last().map(|(line, _)| *line).unwrap_or(1),
            "the diagram is not closed with `@enduml`",
        ));
    }
    let kind = detect_plantuml_kind(&body, all.first().map(|(line, _)| *line).unwrap_or(1))?;
    match kind.as_str() {
        "sequence" => parse_plantuml_sequence(&body),
        "class" => parse_plantuml_class(&body, "class"),
        "state" => parse_plantuml_class(&body, "state"),
        "flow" => parse_plantuml_class(&body, "flow"),
        _ => unreachable!("the detector returns a known kind"),
    }
}

fn detect_plantuml_kind(
    lines: &[(usize, &str)],
    fallback_line: usize,
) -> Result<String, DiagramError> {
    let mut sequence = false;
    let mut class = false;
    let mut state = false;
    let mut flow = false;
    for (_, raw) in lines {
        let line = raw.trim().to_ascii_lowercase();
        let first = line.split_whitespace().next().unwrap_or("");
        if matches!(
            first,
            "participant" | "actor" | "boundary" | "control" | "collections" | "queue" | "database"
        ) {
            sequence = true;
        } else if matches!(
            first,
            "class"
                | "interface"
                | "enum"
                | "entity"
                | "object"
                | "abstract"
                | "struct"
                | "datatype"
                | "annotation"
        ) {
            class = true;
        } else if first == "state" || line.contains("[*]") {
            state = true;
        } else if matches!(
            first,
            "rectangle" | "component" | "node" | "cloud" | "folder" | "frame"
        ) {
            flow = true;
        }
    }
    if sequence {
        return Ok("sequence".to_string());
    }
    if class {
        return Ok("class".to_string());
    }
    if state {
        return Ok("state".to_string());
    }
    if flow {
        return Ok("flow".to_string());
    }
    // Infer from arrow shapes when there are no declarations.
    let mut single_arrow = false;
    let mut double_arrow = false;
    for (_, raw) in lines {
        let line = raw.trim();
        if line.contains("->") && !line.contains("-->") && !line.contains("..") {
            single_arrow = true;
        }
        if line.contains("--") || line.contains("..") {
            double_arrow = true;
        }
    }
    if double_arrow {
        Ok("class".to_string())
    } else if single_arrow {
        Ok("sequence".to_string())
    } else {
        Err(parse_error(
            "plantuml",
            fallback_line,
            "the diagram declares no sequence, class, state or flow construct",
        ))
    }
}

fn plantuml_participant(rest: &str) -> (String, Option<String>) {
    let trimmed = rest.trim();
    if let Some((left, right)) = trimmed.split_once(" as ") {
        let left = left.trim();
        if left.starts_with('"') || left.starts_with('\'') {
            (unquote(right), Some(unquote(left)))
        } else {
            (unquote(left), Some(unquote(right)))
        }
    } else {
        (unquote(trimmed), None)
    }
}

fn parse_plantuml_sequence(lines: &[(usize, &str)]) -> Result<Diagram, DiagramError> {
    let mut builder = DiagramBuilder::new("sequence");
    let mut blocks: Vec<usize> = Vec::new();
    let mut note_block: Option<usize> = None;
    for (line_number, raw) in lines {
        let line = raw.trim();
        let lower = line.to_ascii_lowercase();
        if note_block.is_some() {
            if lower == "end note" {
                note_block = None;
            }
            continue;
        }
        if lower.starts_with("note ") || lower == "note" {
            if !lower.contains(':') {
                note_block = Some(*line_number);
            }
            continue;
        }
        if lower == "box" || lower.starts_with("box ") {
            blocks.push(*line_number);
            continue;
        }
        if lower == "end box" {
            blocks.pop();
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or("");
        let lower_first = first.to_ascii_lowercase();
        if matches!(
            lower_first.as_str(),
            "participant"
                | "actor"
                | "boundary"
                | "control"
                | "entity"
                | "database"
                | "collections"
                | "queue"
        ) {
            let rest = line[first.len()..].trim();
            let (id, label) = plantuml_participant(rest);
            if id.is_empty() {
                return Err(parse_error(
                    "plantuml",
                    *line_number,
                    "the participant declares no name",
                ));
            }
            builder.node(&id, &lower_first, label.as_deref());
            continue;
        }
        if matches!(
            lower_first.as_str(),
            "activate" | "deactivate" | "autonumber" | "return" | "delay"
        ) {
            continue;
        }
        if line.starts_with("...") || line.starts_with("||") {
            continue;
        }
        match lower_first.as_str() {
            "alt" | "else" | "opt" | "loop" | "par" | "group" | "critical" | "break" | "fork"
            | "split" | "repeat" => {
                blocks.push(*line_number);
                continue;
            }
            "end" => {
                if blocks.pop().is_none() {
                    return Err(parse_error(
                        "plantuml",
                        *line_number,
                        "`end` closes no open block",
                    ));
                }
                continue;
            }
            _ => {}
        }
        if plantuml_skip_directive(&lower) {
            continue;
        }
        if let Some(message) = parse_message_line(line) {
            push_message(&mut builder, message, "participant");
            continue;
        }
        return Err(parse_error(
            "plantuml",
            *line_number,
            format!("cannot read the sequence diagram line `{line}`"),
        ));
    }
    if let Some(line) = blocks.pop() {
        return Err(parse_error(
            "plantuml",
            line,
            "a block is opened and not closed with `end`",
        ));
    }
    if let Some(line) = note_block {
        return Err(parse_error(
            "plantuml",
            line,
            "a note block is opened and not closed with `end note`",
        ));
    }
    if builder.nodes.is_empty() && builder.edges.is_empty() {
        return Err(parse_error(
            "plantuml",
            lines.first().map(|(line, _)| *line).unwrap_or(1),
            "the sequence diagram declares no participant or message",
        ));
    }
    Ok(builder.finish())
}

fn plantuml_class_name(rest: &str) -> (String, String, Option<String>, bool) {
    let trimmed = rest.trim();
    let has_block = trimmed.contains('{');
    let head = match trimmed.find('{') {
        Some(index) => trimmed[..index].trim(),
        None => trimmed,
    };
    let head = head.trim_end_matches(';').trim();
    let mut stereotype = None;
    let mut name_part = head;
    if let Some(start) = head.find("<<") {
        if let Some(end) = head[start + 2..].find(">>") {
            stereotype = Some(head[start + 2..start + 2 + end].trim().to_ascii_lowercase());
            name_part = head[..start].trim();
        }
    }
    let name_part = name_part
        .split_once(" extends ")
        .map(|(left, _)| left.trim())
        .unwrap_or(name_part);
    let name_part = name_part
        .split_once(" implements ")
        .map(|(left, _)| left.trim())
        .unwrap_or(name_part);
    let (id, label) = if let Some((left, right)) = name_part.split_once(" as ") {
        let left = left.trim();
        if left.starts_with('"') || left.starts_with('\'') {
            (unquote(right), unquote(left))
        } else {
            (unquote(left), unquote(right))
        }
    } else {
        let name = unquote(name_part);
        (name.clone(), name)
    };
    (id, label, stereotype, has_block)
}

fn parse_plantuml_class(lines: &[(usize, &str)], kind: &str) -> Result<Diagram, DiagramError> {
    let mut builder = DiagramBuilder::new(kind);
    let mut open_class: Option<String> = None;
    let mut skip_braces = 0usize;
    let mut note_block = false;
    for (line_number, raw) in lines {
        let line = raw.trim();
        let lower = line.to_ascii_lowercase();
        if note_block {
            if lower == "end note" {
                note_block = false;
            }
            continue;
        }
        if skip_braces > 0 {
            skip_braces += line.matches('{').count();
            skip_braces = skip_braces.saturating_sub(line.matches('}').count());
            continue;
        }
        if let Some(id) = open_class.clone() {
            if line == "}" {
                open_class = None;
                continue;
            }
            if lower.starts_with("note ") {
                if !lower.contains(':') {
                    note_block = true;
                }
                continue;
            }
            if lower.starts_with("<<") && lower.ends_with(">>") {
                let stereotype = line
                    .trim_matches(|c| c == '<' || c == '>')
                    .to_ascii_lowercase();
                if let Some(node) = builder.nodes.iter_mut().find(|node| node.id == id) {
                    node.kind = match stereotype.as_str() {
                        "interface" => "interface".to_string(),
                        "abstract" => "abstract".to_string(),
                        "enumeration" => "enum".to_string(),
                        _ => node.kind.clone(),
                    };
                }
                continue;
            }
            if let Some(node) = builder.nodes.iter_mut().find(|node| node.id == id) {
                if !line.is_empty() {
                    node.members.push(line.to_string());
                }
            }
            continue;
        }
        if line == "}" {
            continue;
        }
        if lower.starts_with("note ") || lower == "note" {
            if !lower.contains(':') {
                note_block = true;
            }
            continue;
        }
        if lower.starts_with("package ")
            || lower.starts_with("namespace ")
            || lower.starts_with("frame ")
            || lower.starts_with("folder ")
            || lower.starts_with("together ")
        {
            if line.contains('{') && !line.contains('}') {
                skip_braces = 1;
            }
            continue;
        }
        if plantuml_skip_directive(&lower) {
            continue;
        }
        // Class-like declaration: `class`, `interface`, `enum`, `entity`,
        // `object`, `abstract class`.
        let mut declaration = line;
        let mut modifier: Option<&str> = None;
        if lower.starts_with("abstract ") {
            modifier = Some("abstract");
            declaration = line["abstract ".len()..].trim();
        } else if lower.starts_with("static ")
            || lower.starts_with("leaf ")
            || lower.starts_with("final ")
        {
            declaration = line[line.find(char::is_whitespace).unwrap_or(0)..].trim();
        }
        let declaration_lower = declaration.to_ascii_lowercase();
        let keyword = [
            "class",
            "interface",
            "enum",
            "entity",
            "object",
            "abstract",
            "struct",
            "datatype",
            "annotation",
        ]
        .iter()
        .find(|keyword| {
            declaration_lower == **keyword || declaration_lower.starts_with(&format!("{keyword} "))
        })
        .copied();
        if let Some(keyword) = keyword {
            let rest = declaration[keyword.len()..].trim();
            let (id, label, stereotype, has_block) = plantuml_class_name(rest);
            if id.is_empty() {
                return Err(parse_error(
                    "plantuml",
                    *line_number,
                    "the class declaration names no class",
                ));
            }
            let node_kind = match modifier {
                Some("abstract") => "abstract",
                _ => match keyword {
                    "interface" => "interface",
                    "enum" => "enum",
                    "entity" => "entity",
                    "abstract" => "abstract",
                    _ => match stereotype.as_deref() {
                        Some("interface") => "interface",
                        Some("abstract") => "abstract",
                        Some("enumeration") | Some("enum") => "enum",
                        _ => {
                            if kind == "state" {
                                "state"
                            } else if kind == "flow" {
                                "node"
                            } else {
                                "class"
                            }
                        }
                    },
                },
            };
            builder.node(
                &id,
                node_kind,
                Some(label.as_str()).filter(|label| *label != id),
            );
            if has_block {
                let after_open = line
                    .find('{')
                    .map(|index| line[index + 1..].trim())
                    .unwrap_or("");
                let inline = after_open.strip_suffix('}').map(str::trim);
                if let Some(inline) = inline {
                    if !inline.is_empty() {
                        if let Some(node) = builder.nodes.iter_mut().find(|node| node.id == id) {
                            for member in inline.split(';') {
                                let member = member.trim();
                                if !member.is_empty() {
                                    node.members.push(member.to_string());
                                }
                            }
                        }
                    }
                } else {
                    open_class = Some(id);
                }
            }
            continue;
        }
        if lower == "rectangle" || lower.starts_with("rectangle ") {
            let rest = line["rectangle".len()..].trim();
            let (id, label, _, has_block) = plantuml_class_name(rest);
            if !id.is_empty() {
                builder.node(
                    &id,
                    "node",
                    Some(label.as_str()).filter(|label| *label != id),
                );
                if has_block {
                    let after_open = line
                        .find('{')
                        .map(|index| line[index + 1..].trim())
                        .unwrap_or("");
                    if !after_open.contains('}') {
                        open_class = Some(id);
                    }
                }
            }
            continue;
        }
        if lower == "state" || lower.starts_with("state ") {
            let rest = line["state".len()..].trim();
            let (id, label, _, has_block) = plantuml_class_name(rest);
            if !id.is_empty() {
                builder.node(
                    &id,
                    "state",
                    Some(label.as_str()).filter(|label| *label != id),
                );
                if has_block {
                    let after_open = line
                        .find('{')
                        .map(|index| line[index + 1..].trim())
                        .unwrap_or("");
                    if !after_open.contains('}') {
                        open_class = Some(id);
                    }
                }
            }
            continue;
        }
        // `Class : member`.
        if let Some((class_name, member)) = line.split_once(':') {
            if find_relation(class_name).is_none() && !class_name.trim().is_empty() {
                let name = unquote(class_name.trim());
                // In a state diagram `State : description` is a description,
                // not a member; both are preserved as a member.
                let node = builder.node(
                    &name,
                    if kind == "state" {
                        "state"
                    } else if kind == "flow" {
                        "node"
                    } else {
                        "class"
                    },
                    None,
                );
                let member = member.trim();
                if !member.is_empty() {
                    node.members.push(member.to_string());
                }
                continue;
            }
        }
        if let Some(relation) = parse_relation_line(line, kind) {
            push_relation(
                &mut builder,
                relation,
                if kind == "state" {
                    "state"
                } else if kind == "flow" {
                    "node"
                } else {
                    "class"
                },
            );
            continue;
        }
        return Err(parse_error(
            "plantuml",
            *line_number,
            format!("cannot read the diagram line `{line}`"),
        ));
    }
    if let Some(line) = open_class {
        return Err(parse_error(
            "plantuml",
            lines.last().map(|(line, _)| *line).unwrap_or(1),
            format!("the block for `{line}` is opened and not closed with `}}`"),
        ));
    }
    if builder.nodes.is_empty() && builder.edges.is_empty() {
        return Err(parse_error(
            "plantuml",
            lines.first().map(|(line, _)| *line).unwrap_or(1),
            "the diagram declares no node",
        ));
    }
    Ok(builder.finish())
}

// ---------------------------------------------------------------------------
// Rendering back to the surfaces
// ---------------------------------------------------------------------------

fn relation_token(edge: &DiagramEdge) -> &'static str {
    match edge.relation.as_str() {
        "inheritance" => {
            if edge.dashed {
                "<|.."
            } else {
                "<|--"
            }
        }
        "composition" => "*--",
        "aggregation" => "o--",
        "dependency" => "..>",
        "association" => {
            if edge.dashed {
                if edge.arrow == "none" {
                    ".."
                } else {
                    "..>"
                }
            } else if edge.arrow == "none" {
                "--"
            } else {
                "-->"
            }
        }
        "transition" | "flow" | "message" => {
            if edge.dashed {
                "..>"
            } else {
                "-->"
            }
        }
        _ => "--",
    }
}

fn render_class_edge(edge: &DiagramEdge) -> String {
    let token = relation_token(edge);
    let mut out = String::new();
    out.push_str(&mermaid_id(&edge.from));
    if let Some(multiplicity) = &edge.from_multiplicity {
        out.push_str(&format!(" \"{multiplicity}\""));
    }
    out.push(' ');
    out.push_str(token);
    out.push(' ');
    if let Some(multiplicity) = &edge.to_multiplicity {
        out.push_str(&format!("\"{multiplicity}\" "));
    }
    out.push_str(&mermaid_id(&edge.to));
    if let Some(label) = &edge.label {
        if !label.is_empty() {
            out.push_str(&format!(" : {label}"));
        }
    }
    out
}

fn render_message_edge(edge: &DiagramEdge, plantuml: bool) -> String {
    let arrow = if plantuml {
        match (edge.dashed, edge.arrow.as_str()) {
            (false, "cross") => "-x",
            (true, "cross") => "--x",
            (false, _) => "->",
            (true, _) => "-->",
        }
    } else {
        match (edge.dashed, edge.arrow.as_str()) {
            (false, "cross") => "-x",
            (true, "cross") => "--x",
            (false, "open") => "-)",
            (true, "open") => "--)",
            (false, _) => "->>",
            (true, _) => "-->>",
        }
    };
    let mut out = if plantuml {
        format!(
            "{} {} {}",
            mermaid_id(&edge.from),
            arrow,
            mermaid_id(&edge.to)
        )
    } else {
        format!(
            "{}{}{}",
            mermaid_id(&edge.from),
            arrow,
            mermaid_id(&edge.to)
        )
    };
    if let Some(label) = &edge.label {
        if !label.is_empty() {
            out.push_str(&format!(": {label}"));
        }
    }
    out
}

impl Diagram {
    /// Render the diagram as Mermaid source.
    pub fn render_mermaid(&self) -> String {
        let mut out = String::new();
        match self.kind.as_str() {
            "sequence" => {
                out.push_str("sequenceDiagram\n");
                for node in &self.nodes {
                    let keyword = if node.kind == "actor" {
                        "actor"
                    } else {
                        "participant"
                    };
                    if node.label != node.id && !node.label.is_empty() {
                        out.push_str(&format!(
                            "  {keyword} {} as {}\n",
                            mermaid_id(&node.id),
                            node.label
                        ));
                    } else {
                        out.push_str(&format!("  {keyword} {}\n", mermaid_id(&node.id)));
                    }
                }
                for edge in &self.edges {
                    if edge.relation == "message" {
                        out.push_str(&format!("  {}\n", render_message_edge(edge, false)));
                    } else {
                        out.push_str(&format!("  {}\n", render_class_edge(edge)));
                    }
                }
            }
            "class" => {
                out.push_str("classDiagram\n");
                for node in &self.nodes {
                    let keyword = "class";
                    if node.members.is_empty()
                        && !matches!(node.kind.as_str(), "interface" | "abstract")
                        && node.label == node.id
                    {
                        out.push_str(&format!("  {keyword} {}\n", mermaid_id(&node.id)));
                    } else {
                        out.push_str(&format!("  {keyword} {} {{\n", mermaid_id(&node.id)));
                        match node.kind.as_str() {
                            "interface" => out.push_str("    <<interface>>\n"),
                            "abstract" => out.push_str("    <<abstract>>\n"),
                            "enum" => out.push_str("    <<enumeration>>\n"),
                            _ => {}
                        }
                        for member in &node.members {
                            out.push_str(&format!("    {member}\n"));
                        }
                        out.push_str("  }\n");
                    }
                }
                for edge in &self.edges {
                    out.push_str(&format!("  {}\n", render_class_edge(edge)));
                }
            }
            "state" => {
                out.push_str("stateDiagram-v2\n");
                for node in &self.nodes {
                    if node.id == "[*]" {
                        continue;
                    }
                    if node.label != node.id && !node.label.is_empty() {
                        out.push_str(&format!(
                            "  state {} as {}\n",
                            mermaid_id(&node.id),
                            node.label
                        ));
                    } else {
                        out.push_str(&format!("  state {}\n", mermaid_id(&node.id)));
                    }
                }
                for edge in &self.edges {
                    let mut line =
                        format!("  {} --> {}", mermaid_id(&edge.from), mermaid_id(&edge.to));
                    if let Some(label) = &edge.label {
                        if !label.is_empty() {
                            line.push_str(&format!(" : {label}"));
                        }
                    }
                    out.push_str(&line);
                    out.push('\n');
                }
            }
            _ => {
                out.push_str("flowchart LR\n");
                for node in &self.nodes {
                    if node.label != node.id && !node.label.is_empty() {
                        out.push_str(&format!("  {}[{}]\n", mermaid_id(&node.id), node.label));
                    } else {
                        out.push_str(&format!("  {}\n", mermaid_id(&node.id)));
                    }
                }
                for edge in &self.edges {
                    let arrow = if edge.dashed { "-.->" } else { "-->" };
                    let mut line = format!(
                        "  {}{}{}",
                        mermaid_id(&edge.from),
                        arrow,
                        mermaid_id(&edge.to)
                    );
                    if let Some(label) = &edge.label {
                        if !label.is_empty() {
                            line = format!(
                                "  {} {}|{}| {}",
                                mermaid_id(&edge.from),
                                arrow,
                                label,
                                mermaid_id(&edge.to)
                            );
                        }
                    }
                    out.push_str(&line);
                    out.push('\n');
                }
            }
        }
        out
    }

    /// Render the diagram as PlantUML source.
    pub fn render_plantuml(&self) -> String {
        let mut out = String::from("@startuml\n");
        match self.kind.as_str() {
            "sequence" => {
                for node in &self.nodes {
                    let keyword = if node.kind == "actor" {
                        "actor"
                    } else {
                        "participant"
                    };
                    if node.label != node.id && !node.label.is_empty() {
                        out.push_str(&format!(
                            "{keyword} \"{}\" as {}\n",
                            node.label.replace('"', "'"),
                            mermaid_id(&node.id)
                        ));
                    } else {
                        out.push_str(&format!("{keyword} {}\n", mermaid_id(&node.id)));
                    }
                }
                for edge in &self.edges {
                    if edge.relation == "message" {
                        out.push_str(&format!("{}\n", render_message_edge(edge, true)));
                    } else {
                        out.push_str(&format!("{}\n", render_class_edge(edge)));
                    }
                }
            }
            "class" => {
                for node in &self.nodes {
                    let keyword = match node.kind.as_str() {
                        "interface" => "interface",
                        "enum" => "enum",
                        "abstract" => "abstract class",
                        "entity" => "entity",
                        _ => "class",
                    };
                    if node.members.is_empty() {
                        out.push_str(&format!("{keyword} {}\n", mermaid_id(&node.id)));
                    } else {
                        out.push_str(&format!("{keyword} {} {{\n", mermaid_id(&node.id)));
                        for member in &node.members {
                            out.push_str(&format!("  {member}\n"));
                        }
                        out.push_str("}\n");
                    }
                }
                for edge in &self.edges {
                    out.push_str(&format!("{}\n", render_class_edge(edge)));
                }
            }
            "state" => {
                for node in &self.nodes {
                    if node.id == "[*]" {
                        continue;
                    }
                    out.push_str(&format!("state {}\n", mermaid_id(&node.id)));
                }
                for edge in &self.edges {
                    let mut line =
                        format!("{} --> {}", mermaid_id(&edge.from), mermaid_id(&edge.to));
                    if let Some(label) = &edge.label {
                        if !label.is_empty() {
                            line.push_str(&format!(" : {label}"));
                        }
                    }
                    out.push_str(&line);
                    out.push('\n');
                }
            }
            _ => {
                for node in &self.nodes {
                    if node.id == "[*]" {
                        continue;
                    }
                    out.push_str(&format!("rectangle {}\n", mermaid_id(&node.id)));
                }
                for edge in &self.edges {
                    out.push_str(&format!("{}\n", render_class_edge(edge)));
                }
            }
        }
        out.push_str("@enduml\n");
        out
    }

    /// Render the diagram to the `target` (`mermaid` or `plantuml`).
    pub fn render_to(&self, target: &str) -> Result<String, DiagramError> {
        self.render(target)
    }
}

// ---------------------------------------------------------------------------
// SVG rendering
// ---------------------------------------------------------------------------

fn svg_escape(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

fn box_height(node: &DiagramNode) -> usize {
    36 + if node.members.is_empty() {
        0
    } else {
        16 * node.members.len() + 8
    }
}

fn render_diagram_svg(diagram: &Diagram) -> String {
    const WIDTH: usize = 800;
    const MARGIN: usize = 24;
    let box_width = 140usize;
    let mut out = String::new();
    if diagram.kind == "sequence" {
        let count = diagram.nodes.len().max(1);
        let spacing = ((WIDTH - 2 * MARGIN) / count).max(box_width + 16);
        let height = MARGIN * 2 + 60 + diagram.edges.len().max(1) * 36;
        out.push_str(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\">\n"
        ));
        out.push_str(&format!(
            "<rect width=\"{WIDTH}\" height=\"{height}\" fill=\"#ffffff\"/>\n"
        ));
        let mut positions = Vec::new();
        for (index, node) in diagram.nodes.iter().enumerate() {
            let x = MARGIN + index * spacing;
            let y = MARGIN;
            let center = x + box_width / 2;
            positions.push((node.id.clone(), center, y + 30));
            out.push_str(&format!(
                "<rect x=\"{x}\" y=\"{y}\" width=\"{box_width}\" height=\"32\" fill=\"#f4f4f4\" stroke=\"#333333\"/>\n"
            ));
            out.push_str(&format!(
                "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"13\" fill=\"#000000\">{}</text>\n",
                center,
                y + 21,
                svg_escape(&node.label)
            ));
            out.push_str(&format!(
                "<line x1=\"{center}\" y1=\"{}\" x2=\"{center}\" y2=\"{}\" stroke=\"#999999\" stroke-dasharray=\"4 4\"/>\n",
                y + 32,
                height - MARGIN
            ));
        }
        for (index, edge) in diagram.edges.iter().enumerate() {
            let y = MARGIN + 56 + index * 36;
            let from = positions
                .iter()
                .find(|(id, _, _)| id == &edge.from)
                .map(|(_, x, _)| *x)
                .unwrap_or(MARGIN + box_width / 2);
            let to = positions
                .iter()
                .find(|(id, _, _)| id == &edge.to)
                .map(|(_, x, _)| *x)
                .unwrap_or(MARGIN + box_width / 2);
            let dash = if edge.dashed {
                " stroke-dasharray=\"5 4\""
            } else {
                ""
            };
            out.push_str(&format!(
                "<line x1=\"{from}\" y1=\"{y}\" x2=\"{to}\" y2=\"{y}\" stroke=\"#333333\"{dash}/>\n"
            ));
            if let Some(label) = &edge.label {
                if !label.is_empty() {
                    let mid = (from + to) / 2;
                    out.push_str(&format!(
                        "<text x=\"{mid}\" y=\"{}\" text-anchor=\"middle\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"12\" fill=\"#000000\">{}</text>\n",
                        y - 5,
                        svg_escape(label)
                    ));
                }
            }
        }
        out.push_str("</svg>\n");
        return out;
    }
    // Box layout: a grid of up to three columns.
    let columns = diagram.nodes.len().clamp(1, 3);
    let rows = diagram.nodes.len().div_ceil(columns).max(1);
    let cell_width = (WIDTH - 2 * MARGIN) / columns;
    let max_height = diagram.nodes.iter().map(box_height).max().unwrap_or(36) + 32;
    let height = MARGIN * 2 + rows * max_height;
    out.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\">\n"
    ));
    out.push_str(&format!(
        "<rect width=\"{WIDTH}\" height=\"{height}\" fill=\"#ffffff\"/>\n"
    ));
    let mut boxes: Vec<(&str, usize, usize, usize, usize)> = Vec::new();
    for (index, node) in diagram.nodes.iter().enumerate() {
        let column = index % columns;
        let row = index / columns;
        let x = MARGIN + column * cell_width + 8;
        let y = MARGIN + row * max_height + 8;
        let width = cell_width - 16;
        let box_h = box_height(node);
        boxes.push((node.id.as_str(), x, y, width, box_h));
        out.push_str(&format!(
            "<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{box_h}\" fill=\"#f4f4f4\" stroke=\"#333333\"/>\n"
        ));
        out.push_str(&format!(
            "<text x=\"{}\" y=\"{}\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"13\" font-weight=\"bold\" fill=\"#000000\">{}</text>\n",
            x + 8,
            y + 20,
            svg_escape(&node.label)
        ));
        for (member_index, member) in node.members.iter().enumerate() {
            out.push_str(&format!(
                "<text x=\"{}\" y=\"{}\" font-family=\"Courier, monospace\" font-size=\"11\" fill=\"#000000\">{}</text>\n",
                x + 8,
                y + 38 + member_index * 16,
                svg_escape(member)
            ));
        }
    }
    for edge in &diagram.edges {
        let Some((_, fx, fy, fw, fh)) = boxes
            .iter()
            .find(|(id, ..)| *id == edge.from.as_str())
            .copied()
        else {
            continue;
        };
        let Some((_, tx, ty, tw, th)) = boxes
            .iter()
            .find(|(id, ..)| *id == edge.to.as_str())
            .copied()
        else {
            continue;
        };
        let x1 = fx + fw / 2;
        let y1 = fy + fh / 2;
        let x2 = tx + tw / 2;
        let y2 = ty + th / 2;
        let dash = if edge.dashed {
            " stroke-dasharray=\"5 4\""
        } else {
            ""
        };
        out.push_str(&format!(
            "<line x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" stroke=\"#333333\"{dash}/>\n"
        ));
        if let Some(label) = &edge.label {
            if !label.is_empty() {
                out.push_str(&format!(
                    "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"12\" fill=\"#000000\">{}</text>\n",
                    (x1 + x2) / 2,
                    (y1 + y2) / 2 - 5,
                    svg_escape(label)
                ));
            }
        }
    }
    out.push_str("</svg>\n");
    out
}

// ---------------------------------------------------------------------------
// Document integration
// ---------------------------------------------------------------------------

/// Whether a node is a diagram node: its type value is `diagram`, a
/// `diagram.*` type, or any type value whose last segment is `diagram`.
pub fn is_diagram_node(node: &Node) -> bool {
    node.type_value == "diagram"
        || node.type_value.starts_with("diagram.")
        || node.type_value.ends_with(".diagram")
}

/// The source text of a diagram node: its text content joined with newlines.
pub fn diagram_source(node: &Node) -> String {
    node.content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The surface a diagram node declares, where it declares one.
pub fn diagram_surface(node: &Node) -> Option<String> {
    match node.slots.get("surface") {
        Some(Value::Text(surface)) => {
            let surface = surface.trim().to_ascii_lowercase();
            (!surface.is_empty()).then_some(surface)
        }
        _ => None,
    }
}

/// Parse the diagram a node carries through the surface its `surface` slot
/// declares: `None` when the node declares no surface.
pub fn diagram_from_node(node: &Node) -> Option<Result<Diagram, DiagramError>> {
    let surface = diagram_surface(node)?;
    Some(Diagram::parse(&surface, &diagram_source(node)))
}

/// Check every diagram node that declares a surface: a surface that cannot
/// parse its text is `SG-Surface-001` (R3, *Surface diagnostics*).
pub fn validate_diagrams(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    validate_diagrams_in(&document.root, "document", diagnostics);
}

fn validate_diagrams_in(node: &Node, path: &str, diagnostics: &mut Vec<Diagnostic>) {
    if is_diagram_node(node) {
        if let Some(Value::Text(surface)) = node.slots.get("surface") {
            let surface = surface.trim();
            let result = if DIAGRAM_SURFACES
                .iter()
                .any(|known| known.eq_ignore_ascii_case(surface))
            {
                Diagram::parse(surface, &diagram_source(node))
            } else {
                Err(DiagramError::UnsupportedSurface(surface.to_string()))
            };
            if let Err(error) = result {
                diagnostics.push(Diagnostic {
                    constraint: Some(format!(
                        "{}.surface: enum({})",
                        node.type_value,
                        DIAGRAM_SURFACES.join(", ")
                    )),
                    suggestion: Some(format!(
                        "Write the diagram in the {} surface.",
                        DIAGRAM_SURFACES.join(" or ")
                    )),
                    code: "SG-Surface-001".to_string(),
                    path: path.to_string(),
                    slot: Some("surface".to_string()),
                    value: Some(surface.to_string()),
                    message: format!("the diagram surface cannot parse its text: {error}"),
                    span: node.slot_span("surface").or(node.span),
                });
            }
        }
    }
    for value in node.content.iter() {
        if let Value::Node(child) = value {
            validate_diagrams_in(child, &child_path(path, child), diagnostics);
        }
    }
    for value in node.slots.values() {
        validate_diagrams_in_value(value, path, diagnostics);
    }
}

fn validate_diagrams_in_value(value: &Value, path: &str, diagnostics: &mut Vec<Diagnostic>) {
    match value {
        Value::Node(child) => validate_diagrams_in(child, &child_path(path, child), diagnostics),
        Value::List(items) => {
            for item in items {
                validate_diagrams_in_value(item, path, diagnostics);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                validate_diagrams_in_value(item, path, diagnostics);
            }
        }
        _ => {}
    }
}

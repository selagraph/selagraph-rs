//! Rich PDF layout of the `pdf` projection (selagraph/selagraph#71).
//!
//! A document's `output { pdf { … } }` directive and the page-flow slots on
//! its nodes drive the layout (Extension 3, *Page flow*, *Fonts*):
//!
//! ```text
//! document {
//!   title: "Rice — Specification"
//!   output {
//!     pdf {
//!       page-size: a4
//!       break-before { clause: page }
//!       orientation { table: landscape }
//!       keep { table: together }
//!       font {
//!         family: "Times"
//!         role: body
//!         size: 12pt
//!       }
//!     }
//!   }
//! }
//! ```
//!
//! * **Page flow.** A node may declare `break: page` (or `break-before` /
//!   `break-after`), `orientation: landscape` / `portrait` and `keep:
//!   with-next` / `together`; the document's `output { pdf { … } }` directive
//!   may declare the same by type pattern (`break-before { clause: page }`,
//!   `orientation { table: landscape }`, `keep { table: together }`) and the
//!   page size (`a4`, the default, or `letter`). A node whose orientation
//!   differs from the open page starts a page of that orientation and the
//!   next block of the other orientation starts a page back. Headings are
//!   kept with the block that follows them and tables are kept together on
//!   one page when they fit on one page.
//! * **Running heads and page numbers.** Every page carries the document
//!   title on the header (the root's `title` slot, a bibliographic item's
//!   title, or the delegated title of the first section) and `page N of M` on
//!   the footer. `header: <text>`, `footer: <text>` and `page-numbers:
//!   false` override them; `$title`, `$page` and `$pages` expand in the
//!   header and footer templates.
//! * **Fonts.** A `font` rule chooses the `family` (resolved through the
//!   font model: the standard 14 PDF base families `Helvetica`, `Times` and
//!   `Courier` with their bold/italic/oblique variants — emitted as embedded
//!   Type 3 subsets with `/ToUnicode` maps, one per face, selected through
//!   the face's family name — and a family whose name names a sans-serif,
//!   serif or monospace class resolves to the base family of that class),
//!   `style`, `weight`, `size`
//!   and `role` (`body`, `headings`, `code`). A rule may carry a script or
//!   locale selector (`script.<ISO 15924>: true`, `locale.<ISO 639>: true`
//!   or `lang.<ISO 639>: true`); the most specific matching rule selects the
//!   face and size of the blocks in that locale, and a locale selector beats
//!   a script selector. A family the font model does not resolve is reported
//!   as `SG-IO-004` (R3) and the rule falls back to the default face; a
//!   script or language code outside its ISO 15924 or ISO 639 register is
//!   reported as `SG-Unresolved-009`.
//! * **Structure and determinism.** Section headings are written as PDF
//!   outline (bookmark) objects nested by level and pointing at the heading's
//!   page and vertical position; figure captions carry the figure's
//!   alternative text; the content streams are in reading order. The file
//!   carries a fixed creation date (`D:19700101000000Z`) and no generated
//!   identifiers, so two runs produce byte-identical bytes.

use std::collections::{BTreeMap, BTreeSet};

use crate::core::{Diagnostic, Document, Node, Span, Value};

use super::numbering;
use super::sourcemap::MapBuilder;
use super::{
    flow_blocks, is_admonition_kind, is_code_kind, localized_text, number_text, toc_flow_blocks,
    type_segment, wrap_flow_text, FlowBlock, FlowCell, FlowContext, FlowKind, FlowOrientation,
    FlowProps, FlowRole, FlowSource, SourceMap,
};

// --- page geometry -----------------------------------------------------------

const PDF_MARGIN: f64 = 50.0;
const PDF_LINE_FACTOR: f64 = 1.35;
const PDF_BODY_TOP: f64 = 60.0;
const PDF_BODY_BOTTOM: f64 = 60.0;
const PDF_HEADER_BASELINE_FROM_TOP: f64 = 36.0;
const PDF_FOOTER_BASELINE: f64 = 30.0;
const PDF_RUNNING_SIZE: f64 = 9.0;
const PDF_CREATION_DATE: &str = "19700101000000Z";

const A4_WIDTH: f64 = 595.0;
const A4_HEIGHT: f64 = 842.0;
const LETTER_WIDTH: f64 = 612.0;
const LETTER_HEIGHT: f64 = 792.0;

const DEFAULT_BODY_SIZE: f64 = 11.0;
const DEFAULT_HEADING_SIZE: f64 = 20.0;
const DEFAULT_CODE_SIZE: f64 = 9.0;

// --- directive reading -------------------------------------------------------

/// A value of the document's `output` directive, read from the graph or from
/// the one-line spelling of a directive group. Groups keep their entries in
/// order so repeated groups (`font { … } font { … }`) are not lost.
#[derive(Debug, Clone, PartialEq)]
enum PdfDir {
    Bool(bool),
    Text(String),
    Group(Vec<(String, PdfDir)>),
    List(Vec<PdfDir>),
}

impl PdfDir {
    fn text(&self) -> Option<&str> {
        match self {
            PdfDir::Text(text) => Some(text.as_str()),
            _ => None,
        }
    }

    fn bool(&self) -> Option<bool> {
        match self {
            PdfDir::Bool(flag) => Some(*flag),
            _ => None,
        }
    }
}

fn last_entry<'a>(entries: &'a [(String, PdfDir)], name: &str) -> Option<&'a PdfDir> {
    entries
        .iter()
        .rev()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
}

/// The `output` directive of the document, where it declares one.
fn output_value(root: &Node) -> Option<&Value> {
    if let Some(value) = root.slots.get("output") {
        if matches!(value, Value::Node(_) | Value::Map(_)) {
            return Some(value);
        }
    }
    root.content
        .iter()
        .find(|value| matches!(value, Value::Node(child) if child.type_value == "output"))
}

/// The entries of the document's `output` directive in declaration order.
fn output_entries(root: &Node) -> Vec<(String, PdfDir)> {
    output_value(root).map(pdf_entries).unwrap_or_default()
}

fn pdf_entries(value: &Value) -> Vec<(String, PdfDir)> {
    match value {
        Value::Node(node) => node_entries(node),
        Value::Map(map) => map_entries(map),
        Value::Text(text) => parse_groups(text)
            .into_iter()
            .filter(|(_, fields)| !fields.is_empty())
            .map(|(name, fields)| (name, PdfDir::Group(fields)))
            .collect(),
        Value::List(items) => items.iter().flat_map(pdf_entries).collect(),
        _ => Vec::new(),
    }
}

fn from_value(value: &Value) -> PdfDir {
    match value {
        Value::Boolean(flag) => PdfDir::Bool(*flag),
        Value::Text(text) => {
            let groups: Vec<_> = parse_groups(text)
                .into_iter()
                .filter(|(_, fields)| !fields.is_empty())
                .collect();
            if let [(_, fields)] = groups.as_slice() {
                PdfDir::Group(fields.clone())
            } else {
                PdfDir::Text(text.clone())
            }
        }
        Value::Number(number) => PdfDir::Text(number_text(*number)),
        Value::Quantity(quantity) => PdfDir::Text(quantity.render()),
        Value::Localized(map) => PdfDir::Text(map.values().next().cloned().unwrap_or_default()),
        Value::List(items) => PdfDir::List(items.iter().map(from_value).collect()),
        Value::Map(map) => PdfDir::Group(map_entries(map)),
        Value::Node(node) => PdfDir::Group(node_entries(node)),
        Value::Reference(reference) => PdfDir::Text(format!("#{reference}")),
        Value::Expression(text) => PdfDir::Text(text.clone()),
        Value::Temporal(temporal) => PdfDir::Text(temporal.render()),
        Value::Interval(interval) => PdfDir::Text(interval.render()),
        Value::Version(version) => PdfDir::Text(version.render()),
        Value::Formula(formula) => PdfDir::Text(formula.render()),
        Value::Nil => PdfDir::Text(String::new()),
    }
}

fn map_entries(map: &std::collections::BTreeMap<String, Value>) -> Vec<(String, PdfDir)> {
    let mut entries = Vec::new();
    for (key, slot) in map {
        push_slot_entries(&mut entries, key, slot);
    }
    entries
}

/// Push one slot of a directive node as entries: repeated group slots (a
/// `font { … }` slot holding a list of nodes) stay one entry each, in order.
fn push_slot_entries(entries: &mut Vec<(String, PdfDir)>, key: &str, slot: &Value) {
    if let Some((name, fields)) = parse_flattened_slot(key, slot) {
        entries.push((name, PdfDir::Group(fields)));
        return;
    }
    match slot {
        Value::Node(node) => {
            entries.push((key.to_string(), group_from_node(key, node)));
            return;
        }
        Value::List(items)
            if !items.is_empty() && items.iter().all(|item| matches!(item, Value::Node(_))) =>
        {
            for item in items {
                if let Value::Node(node) = item {
                    entries.push((key.to_string(), group_from_node(key, node)));
                }
            }
            return;
        }
        _ => {}
    }
    entries.push((key.to_string(), from_value(slot)));
}

/// A group node read as a directive group. A group whose `type:` declaration
/// gave the node another type value (`break-before { type: clause }`) carries
/// that type value as its `match` pattern.
fn group_from_node(key: &str, node: &Node) -> PdfDir {
    let mut entries = node_entries(node);
    if node.type_value != key && !node.type_value.is_empty() {
        entries.push(("match".to_string(), PdfDir::Text(node.type_value.clone())));
    }
    PdfDir::Group(entries)
}

fn node_entries(node: &Node) -> Vec<(String, PdfDir)> {
    let mut entries = Vec::new();
    for (key, slot) in &node.slots {
        if key == "head" {
            continue;
        }
        push_slot_entries(&mut entries, key, slot);
    }
    for content in &node.content {
        match content {
            Value::Node(child) => {
                let name = match child.slots.get("head") {
                    Some(Value::Text(head)) => head
                        .split_whitespace()
                        .next()
                        .unwrap_or(head.as_str())
                        .to_string(),
                    _ => child.type_value.clone(),
                };
                entries.push((name, PdfDir::Group(node_entries(child))));
            }
            Value::Text(text) => {
                for (name, fields) in parse_groups(text) {
                    if !fields.is_empty() {
                        entries.push((name, PdfDir::Group(fields)));
                    }
                }
            }
            _ => {}
        }
    }
    entries
}

/// Reassemble a flattened one-line group slot (`"html { theme"` →
/// `"dark, … }"`) and parse it.
fn parse_flattened_slot(key: &str, value: &Value) -> Option<(String, Vec<(String, PdfDir)>)> {
    if !key.contains('{') {
        return None;
    }
    let value_text = match value {
        Value::Text(text) => text.clone(),
        Value::Boolean(flag) => flag.to_string(),
        _ => return None,
    };
    let text = format!("{key}: {value_text}");
    parse_groups(&text)
        .into_iter()
        .find(|(_, fields)| !fields.is_empty())
}

/// Parse every `name { … }` group in `text`, in order.
fn parse_groups(text: &str) -> Vec<(String, Vec<(String, PdfDir)>)> {
    let chars: Vec<char> = text.chars().collect();
    let mut groups = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if !(chars[index].is_alphanumeric() || matches!(chars[index], '_' | '-')) {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len()
            && (chars[index].is_alphanumeric() || matches!(chars[index], '_' | '-' | '.'))
        {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();
        let mut cursor = index;
        while cursor < chars.len() && chars[cursor].is_whitespace() {
            cursor += 1;
        }
        if cursor >= chars.len() || chars[cursor] != '{' {
            continue;
        }
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        let mut close = None;
        let mut position = cursor;
        while position < chars.len() {
            let character = chars[position];
            if let Some(active) = quote {
                if character == active {
                    quote = None;
                }
            } else {
                match character {
                    '"' | '\'' => quote = Some(character),
                    '{' => depth += 1,
                    '}' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            close = Some(position);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            position += 1;
        }
        let Some(close) = close else {
            break;
        };
        let body: String = chars[cursor + 1..close].iter().collect();
        groups.push((name, parse_group_body(&body)));
        index = close + 1;
    }
    groups
}

fn parse_group_body(body: &str) -> Vec<(String, PdfDir)> {
    let mut entries = Vec::new();
    for piece in split_top_level(body) {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        let groups: Vec<_> = parse_groups(piece)
            .into_iter()
            .filter(|(_, fields)| !fields.is_empty())
            .collect();
        if !groups.is_empty() {
            for (name, fields) in groups {
                entries.push((name, PdfDir::Group(fields)));
            }
            continue;
        }
        if let Some((key, value)) = split_key_value(piece) {
            entries.push((key.to_string(), parse_scalar(value)));
        }
    }
    entries
}

/// Split a one-line directive body into fields at top-level commas and line
/// breaks, respecting nested braces and quotes.
fn split_top_level(text: &str) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for character in text.chars() {
        if let Some(active) = quote {
            current.push(character);
            if character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                quote = Some(character);
                current.push(character);
            }
            '{' => {
                depth += 1;
                current.push(character);
            }
            '}' => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            ',' | '\n' if depth == 0 => pieces.push(std::mem::take(&mut current)),
            _ => current.push(character),
        }
    }
    pieces.push(current);
    pieces
}

fn split_key_value(piece: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    for (index, character) in piece.char_indices() {
        if let Some(active) = quote {
            if character == active {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => {
                let key = piece[..index].trim();
                if key.is_empty()
                    || !key.chars().all(|character| {
                        character.is_alphanumeric() || matches!(character, '_' | '-' | '.')
                    })
                {
                    return None;
                }
                return Some((key, piece[index + 1..].trim()));
            }
            _ => {}
        }
    }
    None
}

fn parse_scalar(value: &str) -> PdfDir {
    let value = value.trim();
    match value {
        "true" => PdfDir::Bool(true),
        "false" => PdfDir::Bool(false),
        quoted
            if quoted.len() >= 2
                && ((quoted.starts_with('"') && quoted.ends_with('"'))
                    || (quoted.starts_with('\'') && quoted.ends_with('\''))) =>
        {
            PdfDir::Text(quoted[1..quoted.len() - 1].to_string())
        }
        other => PdfDir::Text(other.to_string()),
    }
}

// --- fonts -------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Helvetica,
    Times,
    Courier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FontFace {
    family: Family,
    bold: bool,
    italic: bool,
}

impl FontFace {
    fn base_font(self) -> &'static str {
        match (self.family, self.bold, self.italic) {
            (Family::Helvetica, false, false) => "Helvetica",
            (Family::Helvetica, true, false) => "Helvetica-Bold",
            (Family::Helvetica, false, true) => "Helvetica-Oblique",
            (Family::Helvetica, true, true) => "Helvetica-BoldOblique",
            (Family::Times, false, false) => "Times-Roman",
            (Family::Times, true, false) => "Times-Bold",
            (Family::Times, false, true) => "Times-Italic",
            (Family::Times, true, true) => "Times-BoldItalic",
            (Family::Courier, false, false) => "Courier",
            (Family::Courier, true, false) => "Courier-Bold",
            (Family::Courier, false, true) => "Courier-Oblique",
            (Family::Courier, true, true) => "Courier-BoldOblique",
        }
    }

    fn char_width(self) -> f64 {
        match self.family {
            Family::Courier => 0.6,
            Family::Helvetica | Family::Times => 0.5,
        }
    }

    /// The advance width of every glyph of the face in PDF glyph space
    /// (1/1000 of a text unit).
    fn glyph_width(self) -> u32 {
        (self.char_width() * 1000.0) as u32
    }
}

// --- embedded Type 3 standard fonts ------------------------------------------

/// The mapping of a character to the byte code `pdf_text` writes: printable
/// ASCII as itself, Latin-1 as its byte, a control as a space and anything
/// else as `?`.
fn pdf_char_code(character: char) -> u8 {
    match character {
        '\t' | '\n' | '\r' => b' ',
        ' '..='~' => character as u8,
        '\u{80}'..='\u{FF}' => character as u32 as u8,
        _ => b'?',
    }
}

/// The 5x7 pixel rows of an ASCII glyph (`#` is a filled pixel).
fn ascii_glyph(character: char) -> [&'static str; 7] {
    match character {
        ' ' => [
            ".....", ".....", ".....", ".....", ".....", ".....", ".....",
        ],
        '!' => [
            "..#..", "..#..", "..#..", "..#..", "..#..", ".....", "..#..",
        ],
        '"' => [
            ".#.#.", ".#.#.", ".....", ".....", ".....", ".....", ".....",
        ],
        '#' => [
            ".#.#.", ".#.#.", "#####", ".#.#.", "#####", ".#.#.", ".#.#.",
        ],
        '$' => [
            "..#..", ".####", "#.#..", ".###.", "..#.#", "####.", "..#..",
        ],
        '%' => [
            "##..#", "##..#", "...#.", "..#..", ".#...", "#..##", "#..##",
        ],
        '&' => [
            ".##..", "#..#.", "#.#..", ".#...", "#.#.#", "#..#.", ".##.#",
        ],
        '\'' => [
            "..#..", "..#..", ".....", ".....", ".....", ".....", ".....",
        ],
        '(' => [
            "...#.", "..#..", ".#...", ".#...", ".#...", "..#..", "...#.",
        ],
        ')' => [
            ".#...", "..#..", "...#.", "...#.", "...#.", "..#..", ".#...",
        ],
        '*' => [
            ".....", "#.#.#", ".###.", "#####", ".###.", "#.#.#", ".....",
        ],
        '+' => [
            ".....", "..#..", "..#..", "#####", "..#..", "..#..", ".....",
        ],
        ',' => [
            ".....", ".....", ".....", ".....", "..#..", "..#..", ".#...",
        ],
        '-' => [
            ".....", ".....", ".....", "#####", ".....", ".....", ".....",
        ],
        '.' => [
            ".....", ".....", ".....", ".....", ".....", "..#..", "..#..",
        ],
        '/' => [
            "....#", "...#.", "...#.", "..#..", ".#...", ".#...", "#....",
        ],
        '0' => [
            ".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###.",
        ],
        '1' => [
            "..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
        '2' => [
            ".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####",
        ],
        '3' => [
            "#####", "...#.", "..#..", "...#.", "....#", "#...#", ".###.",
        ],
        '4' => [
            "...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#.",
        ],
        '5' => [
            "#####", "#....", "####.", "....#", "....#", "#...#", ".###.",
        ],
        '6' => [
            "..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###.",
        ],
        '7' => [
            "#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#...",
        ],
        '8' => [
            ".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###.",
        ],
        '9' => [
            ".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##..",
        ],
        ':' => [
            ".....", "..#..", "..#..", ".....", "..#..", "..#..", ".....",
        ],
        ';' => [
            ".....", "..#..", "..#..", ".....", "..#..", "..#..", ".#...",
        ],
        '<' => [
            "...#.", "..#..", ".#...", "#....", ".#...", "..#..", "...#.",
        ],
        '=' => [
            ".....", ".....", "#####", ".....", "#####", ".....", ".....",
        ],
        '>' => [
            ".#...", "..#..", "...#.", "....#", "...#.", "..#..", ".#...",
        ],
        '?' => [
            ".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#..",
        ],
        '@' => [
            ".###.", "#...#", "#.###", "#.#.#", "#.###", "#....", ".###.",
        ],
        'A' => [
            ".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
        'B' => [
            "####.", "#...#", "#...#", "####.", "#...#", "#...#", "####.",
        ],
        'C' => [
            ".###.", "#...#", "#....", "#....", "#....", "#...#", ".###.",
        ],
        'D' => [
            "####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####.",
        ],
        'E' => [
            "#####", "#....", "#....", "####.", "#....", "#....", "#####",
        ],
        'F' => [
            "#####", "#....", "#....", "####.", "#....", "#....", "#....",
        ],
        'G' => [
            ".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###.",
        ],
        'H' => [
            "#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
        'I' => [
            ".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
        'J' => [
            "..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##..",
        ],
        'K' => [
            "#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#",
        ],
        'L' => [
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ],
        'M' => [
            "#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#",
        ],
        'N' => [
            "#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#",
        ],
        'O' => [
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
        'P' => [
            "####.", "#...#", "#...#", "####.", "#....", "#....", "#....",
        ],
        'Q' => [
            ".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#",
        ],
        'R' => [
            "####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#",
        ],
        'S' => [
            ".####", "#....", "#....", ".###.", "....#", "....#", "####.",
        ],
        'T' => [
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ],
        'U' => [
            "#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
        'V' => [
            "#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ],
        'W' => [
            "#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#",
        ],
        'X' => [
            "#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#",
        ],
        'Y' => [
            "#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#..",
        ],
        'Z' => [
            "#####", "....#", "...#.", "..#..", ".#...", "#....", "#####",
        ],
        '[' => [
            ".###.", ".#...", ".#...", ".#...", ".#...", ".#...", ".###.",
        ],
        '\\' => [
            "#....", ".#...", ".#...", "..#..", "...#.", "...#.", "....#",
        ],
        ']' => [
            ".###.", "...#.", "...#.", "...#.", "...#.", "...#.", ".###.",
        ],
        '^' => [
            "..#..", ".#.#.", "#...#", ".....", ".....", ".....", ".....",
        ],
        '_' => [
            ".....", ".....", ".....", ".....", ".....", ".....", "#####",
        ],
        '`' => [
            ".#...", "..#..", ".....", ".....", ".....", ".....", ".....",
        ],
        'a' => [
            ".....", ".....", ".###.", "....#", ".####", "#...#", ".####",
        ],
        'b' => [
            "#....", "#....", "####.", "#...#", "#...#", "#...#", "####.",
        ],
        'c' => [
            ".....", ".....", ".###.", "#....", "#....", "#...#", ".###.",
        ],
        'd' => [
            "....#", "....#", ".####", "#...#", "#...#", "#...#", ".####",
        ],
        'e' => [
            ".....", ".....", ".###.", "#...#", "#####", "#....", ".###.",
        ],
        'f' => [
            "..##.", ".#..#", ".#...", "####.", ".#...", ".#...", ".#...",
        ],
        'g' => [
            ".....", ".....", ".####", "#...#", "#...#", ".####", "....#",
        ],
        'h' => [
            "#....", "#....", "####.", "#...#", "#...#", "#...#", "#...#",
        ],
        'i' => [
            "..#..", ".....", ".##..", "..#..", "..#..", "..#..", ".###.",
        ],
        'j' => [
            "...#.", ".....", "..##.", "...#.", "...#.", "...#.", ".#.#.",
        ],
        'k' => [
            "#....", "#....", "#..#.", "#.#..", "##...", "#.#..", "#..#.",
        ],
        'l' => [
            ".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
        'm' => [
            ".....", ".....", "##.#.", "#.#.#", "#.#.#", "#.#.#", "#.#.#",
        ],
        'n' => [
            ".....", ".....", "####.", "#...#", "#...#", "#...#", "#...#",
        ],
        'o' => [
            ".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###.",
        ],
        'p' => [
            ".....", ".....", "####.", "#...#", "#...#", "####.", "#....",
        ],
        'q' => [
            ".....", ".....", ".####", "#...#", "#...#", ".####", "....#",
        ],
        'r' => [
            ".....", ".....", "#.##.", "##..#", "#....", "#....", "#....",
        ],
        's' => [
            ".....", ".....", ".####", "#....", ".###.", "....#", "####.",
        ],
        't' => [
            ".#...", ".#...", "####.", ".#...", ".#...", ".#..#", "..##.",
        ],
        'u' => [
            ".....", ".....", "#...#", "#...#", "#...#", "#...#", ".####",
        ],
        'v' => [
            ".....", ".....", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ],
        'w' => [
            ".....", ".....", "#...#", "#...#", "#.#.#", "#.#.#", ".#.#.",
        ],
        'x' => [
            ".....", ".....", "#...#", ".#.#.", "..#..", ".#.#.", "#...#",
        ],
        'y' => [
            ".....", ".....", "#...#", "#...#", "#...#", ".####", "....#",
        ],
        'z' => [
            ".....", ".....", "#####", "...#.", "..#..", ".#...", "#####",
        ],
        '{' => [
            "...#.", "..#..", "..#..", ".#...", "..#..", "..#..", "...#.",
        ],
        '|' => [
            "..#..", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ],
        '}' => [
            ".#...", "..#..", "..#..", "...#.", "..#..", "..#..", ".#...",
        ],
        '~' => [
            ".....", ".....", ".#...", "#.#.#", "...#.", ".....", ".....",
        ],
        _ => [
            ".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#..",
        ],
    }
}

/// The accent row and base letter of a Latin-1 letter.
fn latin1_letter(code: u8) -> (char, Option<&'static str>) {
    match code {
        0xC0 => ('A', Some(".##..")),
        0xC1 => ('A', Some("..##.")),
        0xC2 => ('A', Some("..#..")),
        0xC3 => ('A', Some(".###.")),
        0xC4 => ('A', Some(".#.#.")),
        0xC5 => ('A', Some("..#..")),
        0xC7 => ('C', None),
        0xC8 => ('E', Some(".##..")),
        0xC9 => ('E', Some("..##.")),
        0xCA => ('E', Some("..#..")),
        0xCB => ('E', Some(".#.#.")),
        0xCC => ('I', Some(".##..")),
        0xCD => ('I', Some("..##.")),
        0xCE => ('I', Some("..#..")),
        0xCF => ('I', Some(".#.#.")),
        0xD1 => ('N', Some(".###.")),
        0xD2 => ('O', Some(".##..")),
        0xD3 => ('O', Some("..##.")),
        0xD4 => ('O', Some("..#..")),
        0xD5 => ('O', Some(".###.")),
        0xD6 => ('O', Some(".#.#.")),
        0xD8 => ('O', None),
        0xD9 => ('U', Some(".##..")),
        0xDA => ('U', Some("..##.")),
        0xDB => ('U', Some("..#..")),
        0xDC => ('U', Some(".#.#.")),
        0xDD => ('Y', Some("..##.")),
        0xDF => ('s', None),
        0xE0 => ('a', Some(".##..")),
        0xE1 => ('a', Some("..##.")),
        0xE2 => ('a', Some("..#..")),
        0xE3 => ('a', Some(".###.")),
        0xE4 => ('a', Some(".#.#.")),
        0xE5 => ('a', Some("..#..")),
        0xE7 => ('c', None),
        0xE8 => ('e', Some(".##..")),
        0xE9 => ('e', Some("..##.")),
        0xEA => ('e', Some("..#..")),
        0xEB => ('e', Some(".#.#.")),
        0xEC => ('i', Some(".##..")),
        0xED => ('i', Some("..##.")),
        0xEE => ('i', Some("..#..")),
        0xEF => ('i', Some(".#.#.")),
        0xF1 => ('n', Some(".###.")),
        0xF2 => ('o', Some(".##..")),
        0xF3 => ('o', Some("..##.")),
        0xF4 => ('o', Some("..#..")),
        0xF5 => ('o', Some(".###.")),
        0xF6 => ('o', Some(".#.#.")),
        0xF8 => ('o', None),
        0xF9 => ('u', Some(".##..")),
        0xFA => ('u', Some("..##.")),
        0xFB => ('u', Some("..#..")),
        0xFC => ('u', Some(".#.#.")),
        0xFD => ('y', Some("..##.")),
        0xFF => ('y', Some(".#.#.")),
        _ => ('?', None),
    }
}

/// The eight pixel rows of a glyph: the accent row (for an accented Latin-1
/// letter) followed by the seven rows of its ASCII base or symbol.
fn glyph_rows(code: u8) -> [&'static str; 8] {
    let (base, accent) = match code {
        0x20..=0x7E => (code as char, None),
        0xA1 => ('!', None),
        0xA2 => ('c', None),
        0xA3 => ('L', None),
        0xA4 => ('o', None),
        0xA5 => ('Y', None),
        0xA6 => ('|', None),
        0xA7 => ('S', None),
        0xA9 => ('c', None),
        0xAA => ('a', None),
        0xAB => ('<', None),
        0xAC | 0xAD => ('-', None),
        0xAE => ('R', None),
        0xB0 => ('o', None),
        0xB1 => ('+', None),
        0xB2 => ('2', None),
        0xB3 => ('3', None),
        0xB5 => ('u', None),
        0xB6 => ('P', None),
        0xB7 => ('.', None),
        0xB9 => ('1', None),
        0xBA => ('o', None),
        0xBB => ('>', None),
        0xBC => ('1', None),
        0xBD => ('1', None),
        0xBE => ('3', None),
        0xBF => ('?', None),
        0xC0..=0xFF => latin1_letter(code),
        _ => (' ', None),
    };
    let rows = ascii_glyph(base);
    let mut out = [
        ".....", rows[0], rows[1], rows[2], rows[3], rows[4], rows[5], rows[6],
    ];
    if let Some(accent) = accent {
        out[0] = accent;
    }
    out
}

/// The filled rectangles of a glyph in PDF glyph space: one 100-unit square
/// per pixel (wider and taller for a bold face, scaled to the face's advance
/// width).
fn glyph_rects(face: FontFace, code: u8) -> Vec<(i64, i64, i64, i64)> {
    let width = face.glyph_width() as f64;
    let cell = width / 5.0;
    let mut rects = Vec::new();
    for (row_index, row) in glyph_rows(code).iter().enumerate() {
        for (column, pixel) in row.chars().enumerate() {
            if pixel != '#' {
                continue;
            }
            let x = (column as f64 * cell) as i64;
            let y = (7 - row_index) as i64 * 100;
            let (w, h) = if face.bold {
                (cell as i64 + 20, 120)
            } else {
                (cell as i64, 100)
            };
            rects.push((x, y, w, h));
        }
    }
    rects
}

/// The content stream of one Type 3 glyph: the advance width, the bounding
/// box (`d1`) and a filled rectangle per lit pixel.
fn glyph_stream(face: FontFace, code: u8) -> String {
    let width = face.glyph_width();
    let mut stream = format!("{width} 0 0 0 {width} 800 d1\n0 0 1 rg\n");
    for (x, y, w, h) in glyph_rects(face, code) {
        stream.push_str(&format!("{x} {y} {w} {h} re f\n"));
    }
    stream.push_str("endchar\n");
    stream
}

/// The `/ToUnicode` CMap of a font subset mapping every emitted byte code to
/// its Unicode code point (Latin-1 for the byte, `?` for a substituted
/// character).
fn to_unicode_cmap(codes: &[u8]) -> String {
    let mut out = String::new();
    out.push_str("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n");
    out.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    out.push_str("/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    out.push_str("1 begincodespacerange\n<00> <FF>\nendcodespacerange\n");
    for chunk in codes.chunks(100) {
        out.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for &code in chunk {
            let unicode = if code == b'?' { 0x3F } else { u32::from(code) };
            out.push_str(&format!("<{code:02X}> <{unicode:04X}>\n"));
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}

/// The embedded font objects of the projection: one Type 3 font per face,
/// with a subset of the glyph procedures the laid-out text uses, an encoding
/// dictionary naming them and a `/ToUnicode` CMap. Every font is embedded (its
/// glyph procedures live in the PDF) instead of relying on a non-embedded
/// standard 14 Type 1 font, which PDF/UA forbids.
///
/// The objects are returned in object-id order starting at id 3, together
/// with the object id of each face's font dictionary.
fn build_font_objects(
    faces: &[FontFace],
    used: &BTreeMap<&'static str, BTreeSet<u8>>,
) -> (Vec<Vec<u8>>, Vec<usize>) {
    let mut objects: Vec<Vec<u8>> = Vec::new();
    let mut font_ids: Vec<usize> = Vec::with_capacity(faces.len());
    let mut next_id = 3usize;
    for face in faces {
        let codes: Vec<u8> = used
            .get(face.base_font())
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let codes = if codes.is_empty() { vec![b' '] } else { codes };
        let font_id = next_id;
        font_ids.push(font_id);
        next_id += 1; // the font dictionary
        let glyph_first = next_id;
        next_id += codes.len();
        let tounicode_id = next_id;
        next_id += 1;
        let mut charprocs = String::new();
        for (index, code) in codes.iter().enumerate() {
            charprocs.push_str(&format!("/g{code} {} 0 R ", glyph_first + index));
        }
        let mut differences = String::new();
        let mut previous: Option<u8> = None;
        for &code in &codes {
            if previous.is_none_or(|last| code != last + 1) {
                differences.push_str(&format!(" {code}"));
            }
            differences.push_str(&format!(" /g{code}"));
            previous = Some(code);
        }
        let first = *codes.first().unwrap_or(&32);
        let last = *codes.last().unwrap_or(&32);
        let width = face.glyph_width();
        let widths = std::iter::repeat_n(width.to_string(), usize::from(last - first) + 1)
            .collect::<Vec<_>>()
            .join(" ");
        let shear = if face.italic { "0.00025" } else { "0" };
        let dictionary = format!(
            "<< /Type /Font /Subtype /Type3 /Name /{} /FontBBox [0 0 {} 800] /FontMatrix [0.001 0 {shear} 0.001 0 0] /CharProcs << {charprocs}>> /Encoding << /Type /Encoding /Differences [{differences}] >> /FirstChar {first} /LastChar {last} /Widths [{widths}] /ToUnicode {tounicode_id} 0 R /Resources << /ProcSet [/PDF /Text] >> >>",
            face.base_font(),
            face.glyph_width(),
        );
        objects.push(dictionary.into_bytes());
        for code in &codes {
            let stream = glyph_stream(*face, *code);
            objects.push(
                format!(
                    "<< /Length {} >>\nstream\n{}\nendstream",
                    stream.len(),
                    stream
                )
                .into_bytes(),
            );
        }
        let cmap = to_unicode_cmap(&codes);
        objects.push(
            format!("<< /Length {} >>\nstream\n{}\nendstream", cmap.len(), cmap).into_bytes(),
        );
    }
    debug_assert_eq!(next_id, 3 + objects.len());
    (objects, font_ids)
}

/// Resolve a font family name against the font model: the standard 14 PDF
/// base families `Helvetica`, `Times` and `Courier`, their standard-14
/// variant names, and the families of the three generic classes a PDF base
/// font can stand for — a family whose name names a sans-serif class
/// (`Source Sans`, `Arial`, …) resolves to Helvetica, a serif class
/// (`Source Serif`, `Noto Serif CJK JP`, …) to Times and a monospace class
/// (`Courier New`, `Noto Sans Mono`, …) to Courier. Returns the family and,
/// for a variant name, the style it implies. A family of no class does not
/// resolve.
///
/// Extension 9 names Fontist and Fontisan as the font model; the engine ships
/// no font-model declarations of its own, so this table is the resolver's
/// model of the families a pure projection can name.
fn resolve_family(name: &str) -> Option<(Family, Option<(bool, bool)>)> {
    let lower = name.trim().to_ascii_lowercase();
    let resolved = match lower.as_str() {
        "helvetica" | "sans" | "sans-serif" => (Family::Helvetica, None),
        "helvetica-bold" => (Family::Helvetica, Some((true, false))),
        "helvetica-oblique" | "helvetica-italic" => (Family::Helvetica, Some((false, true))),
        "helvetica-boldoblique"
        | "helvetica-bolditalic"
        | "helvetica-bold-oblique"
        | "helvetica-bold-italic" => (Family::Helvetica, Some((true, true))),
        "times" | "serif" => (Family::Times, None),
        "times-roman" | "times-new-roman" => (Family::Times, Some((false, false))),
        "times-bold" => (Family::Times, Some((true, false))),
        "times-italic" | "times-oblique" => (Family::Times, Some((false, true))),
        "times-bolditalic" | "times-bold-italic" => (Family::Times, Some((true, true))),
        "courier" | "mono" | "monospace" => (Family::Courier, None),
        "courier-bold" => (Family::Courier, Some((true, false))),
        "courier-oblique" | "courier-italic" => (Family::Courier, Some((false, true))),
        "courier-boldoblique"
        | "courier-bolditalic"
        | "courier-bold-oblique"
        | "courier-bold-italic" => (Family::Courier, Some((true, true))),
        _ => generic_family(&lower)?,
    };
    Some(resolved)
}

/// The generic class family of a font name the font model does not list by
/// name: monospace names resolve to Courier, serif names to Times and
/// sans-serif names to Helvetica. A name of no generic class does not
/// resolve.
fn generic_family(lower: &str) -> Option<(Family, Option<(bool, bool)>)> {
    if lower.contains("courier") || lower.contains("mono") {
        return Some((Family::Courier, None));
    }
    if lower.contains("times") || lower.contains("serif") {
        return Some((Family::Times, None));
    }
    if lower.contains("helvetica") || lower.contains("arial") || lower.contains("sans") {
        return Some((Family::Helvetica, None));
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum FontRole {
    #[default]
    Body,
    Heading,
    Code,
}

#[derive(Debug, Clone, Default)]
struct FontRule {
    family: Option<String>,
    role: FontRole,
    style: Option<(bool, bool)>,
    weight_bold: Option<bool>,
    size: Option<f64>,
    /// The locales (ISO 639 language codes) the rule applies to:
    /// `locale.<code>: true` / `lang.<code>: true`.
    locales: Vec<String>,
    /// The scripts (ISO 15924 codes) the rule applies to:
    /// `script.<code>: true`.
    scripts: Vec<String>,
}

impl FontRule {
    fn has_selectors(&self) -> bool {
        !self.locales.is_empty() || !self.scripts.is_empty()
    }

    /// How specifically the rule matches `locale`: `Some(2)` for a locale
    /// selector, `Some(1)` for a script selector and `None` when a scoped
    /// rule does not apply.
    fn selector_score(&self, locale: &str) -> Option<u8> {
        if !self.has_selectors() {
            return Some(0);
        }
        if self
            .locales
            .iter()
            .any(|selector| locale_selector_matches(selector, locale))
        {
            return Some(2);
        }
        let scripts = scripts_for_locale(locale);
        if self
            .scripts
            .iter()
            .any(|selector| scripts.iter().any(|script| script == selector))
        {
            return Some(1);
        }
        None
    }
}

fn normalize_selector(code: &str) -> String {
    code.trim().to_ascii_lowercase().replace('_', "-")
}

fn locale_selector_matches(selector: &str, locale: &str) -> bool {
    let selector = normalize_selector(selector);
    let locale = normalize_selector(locale);
    if selector.is_empty() || locale.is_empty() {
        return false;
    }
    if selector == locale {
        return true;
    }
    let selector_language = selector.split('-').next().unwrap_or(&selector);
    let locale_language = locale.split('-').next().unwrap_or(&locale);
    selector_language == locale_language
}

/// The scripts a locale can be written in: the ISO 15924 codes of its
/// language, plus any script subtag the locale tag carries (`ja-Jpan`).
fn scripts_for_locale(locale: &str) -> Vec<String> {
    let locale = normalize_selector(locale);
    let language = locale.split('-').next().unwrap_or(&locale);
    let scripts: &[&str] = match language {
        "ja" => &["jpan"],
        "zh" => &["hans", "hant", "hani"],
        "ko" => &["kore", "hang"],
        "ar" | "fa" | "ur" | "ps" | "sd" => &["arab"],
        "he" | "yi" => &["hebr"],
        "ru" | "uk" | "bg" | "sr" | "mk" | "kk" | "mn" => &["cyrl"],
        "hi" | "mr" | "ne" | "sa" | "bn" => &["deva"],
        "th" => &["thai"],
        "el" => &["grek"],
        "en" | "fr" | "de" | "es" | "pt" | "it" | "nl" | "sv" | "da" | "no" | "fi" | "pl"
        | "cs" | "sk" | "tr" | "vi" | "id" | "ms" | "ro" | "hu" | "hr" | "sl" | "et" | "lv"
        | "lt" | "ca" | "eu" | "gl" | "af" | "sw" => &["latn"],
        _ => &[],
    };
    let mut out: Vec<String> = scripts.iter().map(|script| script.to_string()).collect();
    for subtag in locale.split('-').skip(1) {
        if subtag.chars().count() == 4 && subtag.chars().all(|ch| ch.is_ascii_alphabetic()) {
            out.push(subtag.to_string());
        }
    }
    out
}

fn pdfdir_true(value: &PdfDir) -> bool {
    match value {
        PdfDir::Bool(true) => true,
        PdfDir::Text(text) => text.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Normalize a font-rule script selector: lowercased, with the `jpne`
/// spelling of the specification's font example (Extension 3, *Fonts*)
/// resolved to its ISO 15924 code `jpan`.
fn normalize_script_selector(code: &str) -> String {
    let code = normalize_selector(code);
    if code == "jpne" {
        "jpan".to_string()
    } else {
        code
    }
}

fn collect_font_selectors(value: &PdfDir, out: &mut Vec<String>, normalize: fn(&str) -> String) {
    match value {
        PdfDir::Bool(false) => {}
        PdfDir::Bool(true) => {}
        PdfDir::Text(text) => {
            let code = normalize(text);
            if !code.is_empty() && code != "true" {
                out.push(code);
            }
        }
        PdfDir::Group(fields) => {
            for (code, flag) in fields {
                if pdfdir_true(flag) {
                    let code = normalize(code);
                    if !code.is_empty() {
                        out.push(code);
                    }
                }
            }
        }
        PdfDir::List(items) => {
            for item in items {
                collect_font_selectors(item, out, normalize);
            }
        }
    }
}

fn parse_font_rule(entries: &[(String, PdfDir)]) -> FontRule {
    let mut rule = FontRule::default();
    for (key, value) in entries {
        match key.as_str() {
            "family" => rule.family = value.text().map(|text| text.trim().to_string()),
            "role" => {
                if let Some(role) = value.text() {
                    rule.role = match role.trim().to_ascii_lowercase().as_str() {
                        "headings" | "heading" | "title" | "head" => FontRole::Heading,
                        "code" | "mono" | "monospace" => FontRole::Code,
                        _ => FontRole::Body,
                    };
                }
            }
            "style" => {
                if let Some(style) = value.text() {
                    rule.style = match style.trim().to_ascii_lowercase().as_str() {
                        "normal" | "regular" => Some((false, false)),
                        "bold" => Some((true, false)),
                        "italic" | "oblique" => Some((false, true)),
                        "bold-italic" | "bolditalic" | "bold-oblique" | "boldoblique" => {
                            Some((true, true))
                        }
                        _ => None,
                    };
                }
            }
            "weight" => {
                if let Some(text) = value.text() {
                    let lower = text.trim().to_ascii_lowercase();
                    rule.weight_bold = match lower.as_str() {
                        "bold" | "semibold" | "bolder" => Some(true),
                        "normal" | "regular" | "light" => Some(false),
                        other => other.parse::<f64>().ok().map(|weight| weight >= 600.0),
                    };
                }
            }
            "size" => {
                if let Some(text) = value.text() {
                    rule.size = parse_font_size(text);
                }
            }
            "script" => collect_font_selectors(value, &mut rule.scripts, normalize_script_selector),
            "locale" | "lang" => {
                collect_font_selectors(value, &mut rule.locales, normalize_selector)
            }
            other if other.starts_with("script.") => {
                let Some(raw) = other.strip_prefix("script.") else {
                    continue;
                };
                if pdfdir_true(value) {
                    let code = normalize_script_selector(raw);
                    if !code.is_empty() {
                        rule.scripts.push(code);
                    }
                }
            }
            other
                if pdfdir_true(value)
                    && (other.starts_with("locale.") || other.starts_with("lang.")) =>
            {
                let code = other
                    .split_once('.')
                    .map(|(_, code)| normalize_selector(code))
                    .unwrap_or_default();
                if !code.is_empty() {
                    rule.locales.push(code);
                }
            }
            _ => {}
        }
    }
    rule
}

fn parse_font_size(text: &str) -> Option<f64> {
    let trimmed = text.trim().to_ascii_lowercase();
    let number = trimmed
        .strip_suffix("pt")
        .or_else(|| trimmed.strip_suffix("px"))
        .unwrap_or(&trimmed)
        .trim();
    let size: f64 = number.parse().ok()?;
    if size.is_finite() && size > 0.0 {
        Some(size)
    } else {
        None
    }
}

fn unresolved_font_diagnostic(family: &str, path: &str, span: Option<Span>) -> Diagnostic {
    Diagnostic {
        code: "SG-IO-004".to_string(),
        path: path.to_string(),
        slot: Some("family".to_string()),
        value: Some(family.to_string()),
        constraint: None,
        message: format!(
            "the font family `{family}` does not resolve; the font model resolves Helvetica, Times and Courier"
        ),
        suggestion: None,
        span,
    }
}

/// The register of a font selector's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelectorKind {
    Script,
    Language,
}

/// Report every unresolved font family and every unregistered selector code
/// of the document's output directives: a family as `SG-IO-004` and a script
/// or language code as `SG-Unresolved-009` (Extension 3, *Fonts*; R3).
pub(crate) fn validate_fonts(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    let entries = output_entries(&document.root);
    let span = document.root.slot_span("output");
    validate_font_entries(&entries, "document.output", span, diagnostics);
}

fn validate_font_entries(
    entries: &[(String, PdfDir)],
    path: &str,
    span: Option<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (name, value) in entries {
        let PdfDir::Group(fields) = value else {
            continue;
        };
        if name == "font" {
            let rule = parse_font_rule(fields);
            if let Some(family) = &rule.family {
                if resolve_family(family).is_none() {
                    diagnostics.push(unresolved_font_diagnostic(family, path, span));
                }
            }
            validate_font_selectors(fields, path, span, diagnostics);
        } else {
            let child_path = if path == "document.output" {
                format!("{path}.{name}")
            } else {
                path.to_string()
            };
            validate_font_entries(fields, &child_path, span, diagnostics);
        }
    }
}

/// The selector codes of a `font` rule, as written: `script.<code>`,
/// `locale.<code>`, `lang.<code>`, the grouped `script: { <code>: true }` and
/// the text and list spellings.
fn font_selector_codes(fields: &[(String, PdfDir)]) -> Vec<(SelectorKind, String)> {
    let mut selectors = Vec::new();
    let mut push = |kind: SelectorKind, code: &str| {
        let code = code.trim();
        if !code.is_empty() && !selectors.contains(&(kind, code.to_string())) {
            selectors.push((kind, code.to_string()));
        }
    };
    for (key, value) in fields {
        if let Some(raw) = key.strip_prefix("script.") {
            if pdfdir_true(value) {
                push(SelectorKind::Script, raw);
            }
        } else if key.starts_with("locale.") || key.starts_with("lang.") {
            if pdfdir_true(value) {
                if let Some((_, raw)) = key.split_once('.') {
                    push(SelectorKind::Language, raw);
                }
            }
        } else if key == "script" {
            let mut codes = Vec::new();
            raw_selector_codes(value, &mut codes);
            for code in codes {
                push(SelectorKind::Script, &code);
            }
        } else if key == "locale" || key == "lang" {
            let mut codes = Vec::new();
            raw_selector_codes(value, &mut codes);
            for code in codes {
                push(SelectorKind::Language, &code);
            }
        }
    }
    selectors
}

/// The raw codes of a grouped, listed or text selector value.
fn raw_selector_codes(value: &PdfDir, out: &mut Vec<String>) {
    match value {
        PdfDir::Bool(_) => {}
        PdfDir::Text(text) => {
            let code = text.trim();
            if !code.is_empty() && !code.eq_ignore_ascii_case("true") {
                out.push(code.to_string());
            }
        }
        PdfDir::Group(fields) => {
            for (code, flag) in fields {
                if pdfdir_true(flag) {
                    out.push(code.clone());
                }
            }
        }
        PdfDir::List(items) => {
            for item in items {
                raw_selector_codes(item, out);
            }
        }
    }
}

fn validate_font_selectors(
    fields: &[(String, PdfDir)],
    path: &str,
    span: Option<Span>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for (kind, code) in font_selector_codes(fields) {
        let checked = match kind {
            SelectorKind::Script => crate::registers::check_script_code(
                &normalize_script_selector(&code),
            )
            .map_err(|_| crate::registers::UnregisteredCode {
                field: "script",
                code: code.clone(),
            }),
            SelectorKind::Language => crate::registers::check_locale_tag(&code),
        };
        if let Err(error) = checked {
            let slot = match kind {
                SelectorKind::Script => "script",
                SelectorKind::Language => "locale",
            };
            diagnostics.push(crate::registers::unregistered_code_diagnostic(
                &error, slot, path, span,
            ));
        }
    }
}

// --- page-flow rules ---------------------------------------------------------

/// The page-flow rules an `output { pdf { … } }` directive declares: the type
/// patterns that break pages, set an orientation or keep nodes together.
#[derive(Debug, Clone, Default)]
pub(crate) struct FlowRules {
    break_before: Vec<String>,
    break_after: Vec<String>,
    landscape: Vec<String>,
    portrait: Vec<String>,
    keep_with_next: Vec<String>,
    keep_together: Vec<String>,
}

impl FlowRules {
    /// Whether a node's type matches any pattern of `patterns`.
    fn matches_any(&self, patterns: &[String], node: &Node) -> bool {
        patterns
            .iter()
            .any(|pattern| pattern_matches(pattern, node))
    }

    pub(crate) fn break_before_matches(&self, node: &Node) -> bool {
        self.matches_any(&self.break_before, node)
    }

    pub(crate) fn break_after_matches(&self, node: &Node) -> bool {
        self.matches_any(&self.break_after, node)
    }

    pub(crate) fn landscape_matches(&self, node: &Node) -> bool {
        self.matches_any(&self.landscape, node)
    }

    pub(crate) fn portrait_matches(&self, node: &Node) -> bool {
        self.matches_any(&self.portrait, node)
    }

    pub(crate) fn keep_with_next_matches(&self, node: &Node) -> bool {
        self.matches_any(&self.keep_with_next, node)
    }

    pub(crate) fn keep_together_matches(&self, node: &Node) -> bool {
        self.matches_any(&self.keep_together, node)
    }
}

/// Whether a type pattern names a node: its full type value, its last
/// segment, or a node category (`section`, `heading`, `table`, `figure`,
/// `code`, `formula`, `list`, `admonition`, `raw`); `*` matches every node.
pub(crate) fn pattern_matches(pattern: &str, node: &Node) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if pattern == "*" {
        return true;
    }
    let type_value = node.type_value.as_str();
    if pattern == type_value {
        return true;
    }
    let kind = type_segment(type_value);
    if pattern == kind {
        return true;
    }
    match pattern.to_ascii_lowercase().as_str() {
        "section" | "heading" | "headings" => {
            node.slots.contains_key("depth") || type_value.contains("section")
        }
        "table" => {
            kind == "table"
                || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
        }
        "figure" => kind == "figure",
        "code" => is_code_kind(kind),
        "formula" | "math" => kind == "formula" || kind == "math",
        "list" => kind == "list",
        "admonition" => is_admonition_kind(kind),
        "raw" => kind == "raw",
        _ => false,
    }
}

fn pattern_list(value: &PdfDir) -> Vec<String> {
    match value {
        PdfDir::Bool(true) => vec!["*".to_string()],
        PdfDir::Bool(false) => Vec::new(),
        PdfDir::Text(text) => {
            let text = text.trim();
            if text.is_empty() {
                Vec::new()
            } else {
                vec![text.to_string()]
            }
        }
        PdfDir::List(items) => items.iter().flat_map(pattern_list).collect(),
        PdfDir::Group(entries) => {
            let mut patterns = Vec::new();
            for (key, value) in entries {
                match key.as_str() {
                    "value" | "head" => {}
                    "match" | "for" | "type" | "class" | "node" | "kind" => {
                        let mut selected = pattern_list(value);
                        patterns.append(&mut selected);
                    }
                    _ => {
                        if matches!(value, PdfDir::Bool(false)) {
                            continue;
                        }
                        patterns.push(key.clone());
                    }
                }
            }
            patterns
        }
    }
}

fn orientation_pair(value: &PdfDir, pairs: &mut Vec<(String, FlowOrientation)>) {
    match value {
        PdfDir::Text(text) => {
            if let Some(orientation) = parse_orientation(text) {
                pairs.push(("*".to_string(), orientation));
            }
        }
        PdfDir::List(items) => {
            for item in items {
                orientation_pair(item, pairs);
            }
        }
        PdfDir::Group(entries) => {
            let mut match_patterns: Option<Vec<String>> = None;
            let mut explicit_orientation: Option<FlowOrientation> = None;
            if let Some(value) = last_entry(entries, "value").and_then(PdfDir::text) {
                explicit_orientation = parse_orientation(value);
            }
            for key in ["match", "for", "type", "class", "node", "kind"] {
                if let Some(value) = last_entry(entries, key) {
                    match_patterns = Some(pattern_list(value));
                }
            }
            for (key, value) in entries {
                if matches!(
                    key.as_str(),
                    "value" | "head" | "match" | "for" | "type" | "class" | "node" | "kind"
                ) {
                    continue;
                }
                let orientation = value
                    .text()
                    .and_then(parse_orientation)
                    .or(explicit_orientation);
                if let Some(orientation) = orientation {
                    pairs.push((key.clone(), orientation));
                }
            }
            if let (Some(patterns), Some(orientation)) = (match_patterns, explicit_orientation) {
                if !entries.iter().any(|(key, value)| {
                    !matches!(
                        key.as_str(),
                        "value" | "head" | "match" | "for" | "type" | "class" | "node" | "kind"
                    ) && value.text().and_then(parse_orientation).is_some()
                }) {
                    for pattern in patterns {
                        pairs.push((pattern, orientation));
                    }
                }
            }
        }
        PdfDir::Bool(_) => {}
    }
}

fn parse_orientation(text: &str) -> Option<FlowOrientation> {
    match text.trim().to_ascii_lowercase().as_str() {
        "landscape" => Some(FlowOrientation::Landscape),
        "portrait" => Some(FlowOrientation::Portrait),
        _ => None,
    }
}

fn keep_pairs(value: &PdfDir, rules: &mut FlowRules) {
    match value {
        PdfDir::Text(text) => match text.trim().to_ascii_lowercase().as_str() {
            "together" | "keep-together" => {
                rules.keep_together.push("table".to_string());
                rules.keep_together.push("figure".to_string());
            }
            "with-next" | "keep-with-next" => {
                rules.keep_with_next.push("heading".to_string());
            }
            _ => {}
        },
        PdfDir::List(items) => {
            for item in items {
                keep_pairs(item, rules);
            }
        }
        PdfDir::Group(entries) => {
            let mut match_patterns: Option<Vec<String>> = None;
            let mut explicit_keep: Option<String> = None;
            if let Some(value) = last_entry(entries, "value").and_then(PdfDir::text) {
                explicit_keep = Some(value.trim().to_ascii_lowercase());
            }
            for key in ["match", "for", "type", "class", "node", "kind"] {
                if let Some(value) = last_entry(entries, key) {
                    match_patterns = Some(pattern_list(value));
                }
            }
            for (key, value) in entries {
                if matches!(
                    key.as_str(),
                    "value" | "head" | "match" | "for" | "type" | "class" | "node" | "kind"
                ) {
                    continue;
                }
                if let Some(keep) = value.text() {
                    apply_keep(key, keep, rules);
                }
            }
            if let (Some(patterns), Some(keep)) = (match_patterns, explicit_keep) {
                let has_explicit = entries.iter().any(|(key, value)| {
                    !matches!(
                        key.as_str(),
                        "value" | "head" | "match" | "for" | "type" | "class" | "node" | "kind"
                    ) && value.text().is_some()
                });
                if !has_explicit {
                    for pattern in patterns {
                        apply_keep(&pattern, &keep, rules);
                    }
                }
            }
        }
        PdfDir::Bool(_) => {}
    }
}

fn apply_keep(pattern: &str, keep: &str, rules: &mut FlowRules) {
    match keep.trim().to_ascii_lowercase().as_str() {
        "together" | "keep-together" | "avoid" => rules.keep_together.push(pattern.to_string()),
        "with-next" | "keep-with-next" => rules.keep_with_next.push(pattern.to_string()),
        _ => {}
    }
}

fn read_flow_rules(entries: &[(String, PdfDir)]) -> FlowRules {
    let mut rules = FlowRules::default();
    for (name, value) in entries {
        match name.as_str() {
            "break-before" => rules.break_before.extend(pattern_list(value)),
            "break-after" => rules.break_after.extend(pattern_list(value)),
            "orientation" => {
                let mut pairs = Vec::new();
                orientation_pair(value, &mut pairs);
                for (pattern, orientation) in pairs {
                    match orientation {
                        FlowOrientation::Landscape => rules.landscape.push(pattern),
                        FlowOrientation::Portrait => rules.portrait.push(pattern),
                    }
                }
            }
            "keep" => keep_pairs(value, &mut rules),
            _ => {}
        }
    }
    rules
}

// --- document configuration --------------------------------------------------

#[derive(Debug, Clone)]
enum HeaderSpec {
    Auto,
    Text(String),
    None,
}

#[derive(Debug, Clone)]
struct PdfConfig {
    body: FontFace,
    body_size: f64,
    heading: FontFace,
    heading_size: f64,
    code: FontFace,
    code_size: f64,
    page_width: f64,
    page_height: f64,
    header: HeaderSpec,
    footer: Option<String>,
    page_numbers: bool,
    rules: FlowRules,
    document_title: String,
    /// The font rules selected by a script or a locale, in declaration order.
    scoped: Vec<FontRule>,
}

impl Default for PdfConfig {
    fn default() -> Self {
        PdfConfig {
            body: FontFace {
                family: Family::Helvetica,
                bold: false,
                italic: false,
            },
            body_size: DEFAULT_BODY_SIZE,
            heading: FontFace {
                family: Family::Helvetica,
                bold: true,
                italic: false,
            },
            heading_size: DEFAULT_HEADING_SIZE,
            code: FontFace {
                family: Family::Courier,
                bold: false,
                italic: false,
            },
            code_size: DEFAULT_CODE_SIZE,
            page_width: A4_WIDTH,
            page_height: A4_HEIGHT,
            header: HeaderSpec::Auto,
            footer: None,
            page_numbers: true,
            rules: FlowRules::default(),
            document_title: String::new(),
            scoped: Vec::new(),
        }
    }
}

impl PdfConfig {
    fn base_face(&self, role: FontRole) -> FontFace {
        match role {
            FontRole::Body => self.body,
            FontRole::Heading => self.heading,
            FontRole::Code => self.code,
        }
    }

    /// The face and optional size override for a role in a locale: the base
    /// face of the role, replaced by the most specific matching script or
    /// locale font rule (a locale selector beats a script selector; a later
    /// rule beats an earlier one of the same specificity).
    fn face_for(&self, role: FontRole, locale: &str) -> (FontFace, Option<f64>) {
        let base = self.base_face(role);
        let mut best: Option<(u8, FontFace, Option<f64>)> = None;
        for rule in &self.scoped {
            if rule.role != role {
                continue;
            }
            let Some(score) = rule.selector_score(locale) else {
                continue;
            };
            if score == 0 {
                continue;
            }
            let Some(face) = resolved_face(rule, base) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(best_score, _, _)| score >= *best_score)
            {
                best = Some((score, face, rule.size));
            }
        }
        match best {
            Some((_, face, size)) => (face, size),
            None => (base, None),
        }
    }

    fn heading_size_for(&self, level: usize, configured: Option<f64>) -> f64 {
        let configured = configured.unwrap_or(self.heading_size);
        let default = match level {
            1 => 20.0,
            2 => 17.0,
            3 => 15.0,
            4 => 13.0,
            5 => 12.0,
            _ => 11.5,
        };
        if (configured - DEFAULT_HEADING_SIZE).abs() < f64::EPSILON {
            default
        } else {
            let scaled = default * (configured / DEFAULT_HEADING_SIZE);
            (scaled * 100.0).round() / 100.0
        }
    }

    fn dimensions(&self, orientation: FlowOrientation) -> (f64, f64) {
        match orientation {
            FlowOrientation::Portrait => (self.page_width, self.page_height),
            FlowOrientation::Landscape => (self.page_height, self.page_width),
        }
    }

    /// Expand a header or footer template: `$title`, `$page` and `$pages`
    /// stand for the document title, the page number and the page count.
    fn expand(template: &str, title: &str, page: usize, pages: usize) -> String {
        template
            .replace("$title", title)
            .replace("$pages", &pages.to_string())
            .replace("$page", &page.to_string())
    }

    fn header_text(&self, page: usize, pages: usize) -> String {
        match &self.header {
            HeaderSpec::Auto => self.document_title.clone(),
            HeaderSpec::None => String::new(),
            HeaderSpec::Text(template) => Self::expand(template, &self.document_title, page, pages),
        }
    }

    fn footer_text(&self, page: usize, pages: usize) -> String {
        if let Some(template) = &self.footer {
            return Self::expand(template, &self.document_title, page, pages);
        }
        if self.page_numbers {
            format!("page {page} of {pages}")
        } else {
            String::new()
        }
    }
}

/// The `pdf` fields of the document's `output` directive.
fn pdf_directive_entries(root: &Node) -> Vec<(String, PdfDir)> {
    let mut entries = Vec::new();
    for (name, value) in output_entries(root) {
        if name == "pdf" {
            if let PdfDir::Group(fields) = value {
                entries.extend(fields);
            }
        }
    }
    entries
}

fn read_config(document: &Document) -> (PdfConfig, Vec<Diagnostic>) {
    let root = &document.root;
    let entries = pdf_directive_entries(root);
    let mut config = PdfConfig::default();
    let mut diagnostics = Vec::new();
    config.document_title = document_title(root);
    config.rules = read_flow_rules(&entries);
    for (name, value) in &entries {
        match name.as_str() {
            "page-size" => {
                if let Some(text) = value.text() {
                    match text.trim().to_ascii_lowercase().as_str() {
                        "letter" | "us-letter" => {
                            config.page_width = LETTER_WIDTH;
                            config.page_height = LETTER_HEIGHT;
                        }
                        "a4" | "iso-a4" => {
                            config.page_width = A4_WIDTH;
                            config.page_height = A4_HEIGHT;
                        }
                        _ => {}
                    }
                }
            }
            "header" => {
                config.header = match value {
                    PdfDir::Bool(false) => HeaderSpec::None,
                    PdfDir::Text(text) => {
                        let trimmed = text.trim();
                        match trimmed.to_ascii_lowercase().as_str() {
                            "" | "none" | "off" | "false" => HeaderSpec::None,
                            "title" | "auto" => HeaderSpec::Auto,
                            _ => HeaderSpec::Text(trimmed.to_string()),
                        }
                    }
                    _ => config.header.clone(),
                };
            }
            "footer" => {
                config.footer = match value {
                    PdfDir::Bool(false) => Some(String::new()),
                    PdfDir::Text(text) => Some(text.trim().to_string()),
                    _ => config.footer.clone(),
                };
            }
            "page-numbers" => {
                if let Some(flag) = value.bool() {
                    config.page_numbers = flag;
                }
            }
            "font" => {
                if let PdfDir::Group(fields) = value {
                    let rule = parse_font_rule(fields);
                    if let Some(family) = &rule.family {
                        if resolve_family(family).is_none() {
                            diagnostics.push(unresolved_font_diagnostic(
                                family,
                                "document.output.pdf",
                                None,
                            ));
                            continue;
                        }
                    }
                    if rule.has_selectors() {
                        config.scoped.push(rule);
                    } else {
                        apply_font_rule(&rule, &mut config);
                    }
                }
            }
            _ => {}
        }
    }
    (config, diagnostics)
}

/// The face a font rule produces over a base face: the rule's family (with
/// any style its variant name implies), then its style and weight overrides;
/// absent fields keep the base face's.
fn resolved_face(rule: &FontRule, default_face: FontFace) -> Option<FontFace> {
    let mut family = default_face.family;
    let mut implied = None;
    if let Some(name) = &rule.family {
        let (resolved, style) = resolve_family(name)?;
        family = resolved;
        implied = style;
    }
    let mut bold = default_face.bold;
    let mut italic = default_face.italic;
    if let Some((implied_bold, implied_italic)) = implied {
        bold = implied_bold;
        italic = implied_italic;
    }
    if let Some((style_bold, style_italic)) = rule.style {
        bold = style_bold;
        italic = style_italic;
    }
    if let Some(weight_bold) = rule.weight_bold {
        bold = weight_bold;
    }
    Some(FontFace {
        family,
        bold,
        italic,
    })
}

fn apply_font_rule(rule: &FontRule, config: &mut PdfConfig) {
    let default_face = config.base_face(rule.role);
    let Some(face) = resolved_face(rule, default_face) else {
        return;
    };
    match rule.role {
        FontRole::Body => {
            config.body = face;
            if let Some(size) = rule.size {
                config.body_size = size;
            }
        }
        FontRole::Heading => {
            config.heading = face;
            if let Some(size) = rule.size {
                config.heading_size = size;
            }
        }
        FontRole::Code => {
            config.code = face;
            if let Some(size) = rule.size {
                config.code_size = size;
            }
        }
    }
}

/// The document title for the running header: the root's `title` slot, a
/// bibliographic item's title, or the first section's (possibly delegated)
/// title.
fn document_title(root: &Node) -> String {
    let locale = crate::parser::document_locale(root);
    if let Some(title) = localized_text(root.slots.get("title"), &locale) {
        return title;
    }
    let mut bibliographic = Vec::new();
    collect_bibliographic_titles(root, &locale, &mut bibliographic);
    if let Some(title) = bibliographic.into_iter().next() {
        return title;
    }
    first_section_title(root).unwrap_or_default()
}

fn collect_bibliographic_titles(node: &Node, locale: &str, out: &mut Vec<String>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            let kind = type_segment(&child.type_value);
            if (kind.contains("bibdata")
                || kind.contains("bibliographic-item")
                || kind == "standard")
                && child.slots.contains_key("title")
            {
                if let Some(title) = localized_text(child.slots.get("title"), locale) {
                    out.push(title);
                    return;
                }
            }
            collect_bibliographic_titles(child, locale, out);
            if !out.is_empty() {
                return;
            }
        }
    }
}

fn first_section_title(node: &Node) -> Option<String> {
    let locale = crate::parser::document_locale(node);
    fn walk(node: &Node, locale: &str) -> Option<String> {
        for value in &node.content {
            if let Value::Node(child) = value {
                if child.slots.contains_key("depth") {
                    if let Some(title) = localized_text(child.slots.get("title"), locale) {
                        return Some(title);
                    }
                }
                if let Some(title) = walk(child, locale) {
                    return Some(title);
                }
            }
        }
        None
    }
    walk(node, &locale)
}

// --- layout ------------------------------------------------------------------

struct PdfLine {
    face: FontFace,
    size: f64,
    text: String,
    space_before: f64,
    outline: Option<(usize, String)>,
}

/// The PDF structure type a laid-out block is tagged with
/// (selagraph/selagraph-rs#150, #181): a heading level (`H1`–`H6`), a
/// paragraph (`P`), a caption (`Caption`), a figure or a formula carrying its
/// alternative text (`/Alt`). Table cells are tagged `TH`/`TD` by the
/// marked-content writer, and their structure elements are grouped under
/// `Table`/`TR` nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PdfTag {
    Heading(usize),
    Paragraph,
    Caption,
    Figure { alt: Option<String> },
    Formula { alt: Option<String> },
}

impl PdfTag {
    fn name(&self) -> String {
        match self {
            PdfTag::Heading(level) => format!("H{}", (*level).clamp(1, 6)),
            PdfTag::Paragraph => "P".to_string(),
            PdfTag::Caption => "Caption".to_string(),
            PdfTag::Figure { .. } => "Figure".to_string(),
            PdfTag::Formula { .. } => "Formula".to_string(),
        }
    }

    fn alt(&self) -> Option<&str> {
        match self {
            PdfTag::Figure { alt } | PdfTag::Formula { alt } => alt.as_deref(),
            _ => None,
        }
    }
}

struct PdfBlock {
    lines: Vec<PdfLine>,
    props: FlowProps,
    /// The source of the block, for the source map.
    source: Option<FlowSource>,
    /// The cells of a table row block, for the source map.
    cells: Vec<FlowCell>,
    /// The structure type the block is tagged with.
    tag: PdfTag,
    /// The accessibility structure role the block carries, for the PDF
    /// structure tree (`Table`/`TR`/`TH`/`TD`, `Figure`/`Formula` alt).
    role: FlowRole,
}

fn max_chars(width: f64, size: f64, factor: f64) -> usize {
    ((width / (size * factor)).floor() as usize).max(1)
}

fn layout_blocks(blocks: &[FlowBlock], config: &PdfConfig) -> Vec<PdfBlock> {
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let tag = match &block.role {
            FlowRole::Figure { alt } => PdfTag::Figure { alt: alt.clone() },
            FlowRole::Formula { alt } => PdfTag::Formula { alt: alt.clone() },
            FlowRole::TableCaption { .. } => PdfTag::Caption,
            FlowRole::TableRow { .. } | FlowRole::None => match &block.kind {
                FlowKind::Heading { level, .. } => PdfTag::Heading(*level),
                FlowKind::Paragraph(_) | FlowKind::TableRow(_) | FlowKind::Code(_) => {
                    PdfTag::Paragraph
                }
            },
        };
        let orientation = block.props.orientation.unwrap_or(FlowOrientation::Portrait);
        let (width, _) = config.dimensions(orientation);
        let content_width = (width - 2.0 * PDF_MARGIN).max(10.0);
        let mut lines = Vec::new();
        let mut cells = Vec::new();
        match &block.kind {
            FlowKind::Heading {
                level,
                text,
                outline,
            } => {
                let (face, size_override) = config.face_for(FontRole::Heading, &block.locale);
                let size = config.heading_size_for(*level, size_override);
                let max = max_chars(content_width, size, face.char_width());
                let space_before = size * 0.5;
                for (index, line_text) in wrap_flow_text(text, max).into_iter().enumerate() {
                    lines.push(PdfLine {
                        face,
                        size,
                        text: line_text,
                        space_before: if index == 0 { space_before } else { 0.0 },
                        outline: if index == 0 && *outline {
                            Some((*level, text.clone()))
                        } else {
                            None
                        },
                    });
                }
            }
            FlowKind::Paragraph(text) => {
                let (face, size_override) = config.face_for(FontRole::Body, &block.locale);
                let size = size_override.unwrap_or(config.body_size);
                let max = max_chars(content_width, size, face.char_width());
                for (index, line_text) in wrap_flow_text(text, max).into_iter().enumerate() {
                    lines.push(PdfLine {
                        face,
                        size,
                        text: line_text,
                        space_before: if index == 0 { 4.0 } else { 0.0 },
                        outline: None,
                    });
                }
            }
            FlowKind::TableRow(row_cells) => {
                let text = row_cells
                    .iter()
                    .map(|cell| cell.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" | ");
                cells = row_cells.clone();
                let (face, size_override) = config.face_for(FontRole::Body, &block.locale);
                let size = size_override.unwrap_or(config.body_size);
                let max = max_chars(content_width, size, face.char_width());
                for (index, line_text) in wrap_flow_text(&text, max).into_iter().enumerate() {
                    lines.push(PdfLine {
                        face,
                        size,
                        text: line_text,
                        space_before: if index == 0 { 2.0 } else { 0.0 },
                        outline: None,
                    });
                }
            }
            FlowKind::Code(text) => {
                let (face, size_override) = config.face_for(FontRole::Code, &block.locale);
                let size = size_override.unwrap_or(config.code_size);
                let max = max_chars(content_width, size, face.char_width());
                let mut first = true;
                for source_line in text.split('\n') {
                    let source_line = source_line.trim_end_matches('\r');
                    let wrapped = if source_line.is_empty() {
                        vec![String::new()]
                    } else {
                        wrap_flow_text(source_line, max)
                    };
                    for line_text in wrapped {
                        lines.push(PdfLine {
                            face,
                            size,
                            text: line_text,
                            space_before: if first { 4.0 } else { 0.0 },
                            outline: None,
                        });
                        first = false;
                    }
                }
            }
        }
        out.push(PdfBlock {
            lines,
            props: block.props.clone(),
            source: block.source.clone(),
            cells,
            tag,
            role: block.role.clone(),
        });
    }
    out
}

struct PdfDraw {
    face: FontFace,
    size: f64,
    x: f64,
    y: f64,
    text: String,
    /// The layout block the draw renders, where it renders one.
    block: Option<usize>,
    /// The index of the table cell this draw renders (a table row with one
    /// line per cell emits one draw per cell so each gets its own MCID).
    cell: Option<usize>,
    /// The pagination artifact subtype of a running head or footer.
    artifact: Option<&'static str>,
}

struct PdfPage {
    orientation: FlowOrientation,
    draws: Vec<PdfDraw>,
}

#[derive(Debug, Clone)]
struct OutlineEntry {
    level: usize,
    title: String,
    page: usize,
    y: f64,
    /// The layout block of the heading, for the structure destination.
    block: usize,
}

struct Paginator<'a> {
    config: &'a PdfConfig,
    pages: Vec<PdfPage>,
    cursor: f64,
    fresh: bool,
    pending_break: bool,
    outline: Vec<OutlineEntry>,
}

impl<'a> Paginator<'a> {
    fn new(config: &'a PdfConfig) -> Self {
        Paginator {
            config,
            pages: Vec::new(),
            cursor: 0.0,
            fresh: true,
            pending_break: false,
            outline: Vec::new(),
        }
    }

    fn top(&self, orientation: FlowOrientation) -> f64 {
        let (_, height) = self.config.dimensions(orientation);
        height - PDF_BODY_TOP
    }

    fn start_page(&mut self, orientation: FlowOrientation) {
        self.pages.push(PdfPage {
            orientation,
            draws: Vec::new(),
        });
        self.cursor = self.top(orientation);
        self.fresh = true;
    }

    fn ensure_page(&mut self, orientation: FlowOrientation) {
        match self.pages.last() {
            None => self.start_page(orientation),
            Some(page) if page.orientation != orientation => {
                if page.draws.is_empty() {
                    let last = self.pages.last_mut().expect("the page exists");
                    last.orientation = orientation;
                    self.cursor = self.top(orientation);
                    self.fresh = true;
                } else {
                    self.start_page(orientation);
                }
            }
            _ => {}
        }
    }

    fn page_has_content(&self) -> bool {
        self.pages.last().is_some_and(|page| !page.draws.is_empty())
    }

    fn remaining(&self) -> f64 {
        self.cursor - PDF_BODY_BOTTOM
    }

    fn page_body(&self, orientation: FlowOrientation) -> f64 {
        let (_, height) = self.config.dimensions(orientation);
        height - PDF_BODY_TOP - PDF_BODY_BOTTOM
    }
}

fn block_height(block: &PdfBlock, skip_first_gap: bool) -> f64 {
    block
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let gap = if index == 0 && !skip_first_gap {
                line.space_before
            } else {
                0.0
            };
            gap + line.size * PDF_LINE_FACTOR
        })
        .sum()
}

fn paginate(blocks: &[PdfBlock], config: &PdfConfig) -> (Vec<PdfPage>, Vec<OutlineEntry>) {
    let mut paginator = Paginator::new(config);
    for (index, block) in blocks.iter().enumerate() {
        let orientation = block.props.orientation.unwrap_or(FlowOrientation::Portrait);
        if paginator.pending_break {
            paginator.pending_break = false;
            if paginator.page_has_content() {
                paginator.start_page(orientation);
            } else {
                paginator.ensure_page(orientation);
            }
        } else {
            paginator.ensure_page(orientation);
        }
        if block.props.break_before && paginator.page_has_content() {
            paginator.start_page(orientation);
        }
        if let Some(group) = block.props.group {
            let is_start = index == 0 || blocks[index - 1].props.group != Some(group);
            if is_start && paginator.page_has_content() {
                let mut needed = 0.0;
                for (offset, follower) in blocks[index..].iter().enumerate() {
                    if follower.props.group != Some(group) {
                        break;
                    }
                    needed += block_height(follower, offset == 0 && paginator.fresh);
                }
                if needed > paginator.remaining() && needed <= paginator.page_body(orientation) {
                    paginator.start_page(orientation);
                }
            }
        }
        if block.props.keep_with_next && paginator.page_has_content() {
            let mut needed = block_height(block, false);
            let mut next_index = index + 1;
            while next_index < blocks.len() {
                let next = &blocks[next_index];
                let next_orientation = next.props.orientation.unwrap_or(FlowOrientation::Portrait);
                if next.props.break_before || next_orientation != orientation {
                    break;
                }
                if let Some(group) = next.props.group {
                    let mut cursor = next_index;
                    while cursor < blocks.len() && blocks[cursor].props.group == Some(group) {
                        needed += block_height(&blocks[cursor], false);
                        cursor += 1;
                    }
                    break;
                }
                if next.props.keep_with_next {
                    needed += block_height(next, false);
                    next_index += 1;
                } else {
                    if let Some(line) = next.lines.first() {
                        needed += line.space_before + line.size * PDF_LINE_FACTOR;
                    }
                    break;
                }
            }
            if needed > paginator.remaining() && needed <= paginator.page_body(orientation) {
                paginator.start_page(orientation);
            }
        }
        for line in &block.lines {
            let height = line.size * PDF_LINE_FACTOR;
            if !paginator.fresh {
                let gap = line.space_before;
                if paginator.cursor - gap - height < PDF_BODY_BOTTOM {
                    paginator.start_page(orientation);
                }
            }
            let gap = if paginator.fresh {
                0.0
            } else {
                line.space_before
            };
            let baseline = paginator.cursor - gap - line.size;
            if let Some((level, title)) = &line.outline {
                paginator.outline.push(OutlineEntry {
                    level: *level,
                    title: title.clone(),
                    page: paginator.pages.len() - 1,
                    y: baseline,
                    block: index,
                });
            }
            let per_cell = matches!(block.role, FlowRole::TableRow { .. })
                && block.lines.len() == 1
                && !block.cells.is_empty();
            let page = paginator.pages.last_mut().expect("a page is open");
            if per_cell {
                // One text object per cell, at the same character positions
                // the joined ` | ` row occupied, so each cell can be wrapped
                // in its own `/TH` or `/TD` marked-content sequence.
                let advance = line.size * line.face.char_width();
                let mut x = PDF_MARGIN;
                for (cell_index, cell) in block.cells.iter().enumerate() {
                    page.draws.push(PdfDraw {
                        face: line.face,
                        size: line.size,
                        x,
                        y: baseline,
                        text: cell.text.clone(),
                        block: Some(index),
                        cell: Some(cell_index),
                        artifact: None,
                    });
                    x += (cell.text.chars().count() + 3) as f64 * advance;
                }
            } else {
                page.draws.push(PdfDraw {
                    face: line.face,
                    size: line.size,
                    x: PDF_MARGIN,
                    y: baseline,
                    text: line.text.clone(),
                    block: Some(index),
                    cell: None,
                    artifact: None,
                });
            }
            paginator.cursor = baseline - (height - line.size);
            paginator.fresh = false;
        }
        if block.props.break_after {
            paginator.pending_break = true;
        }
    }
    if paginator.pages.is_empty() {
        paginator.start_page(FlowOrientation::Portrait);
    }
    (paginator.pages, paginator.outline)
}

fn add_running_heads(config: &PdfConfig, pages: &mut [PdfPage]) {
    let total = pages.len();
    for (index, page) in pages.iter_mut().enumerate() {
        let (width, height) = config.dimensions(page.orientation);
        let number = index + 1;
        let header = config.header_text(number, total);
        if !header.is_empty() {
            page.draws.push(PdfDraw {
                face: config.body,
                size: PDF_RUNNING_SIZE,
                x: PDF_MARGIN,
                y: height - PDF_HEADER_BASELINE_FROM_TOP,
                text: header,
                block: None,
                cell: None,
                artifact: Some("Header"),
            });
        }
        let footer = config.footer_text(number, total);
        if !footer.is_empty() {
            let footer_width = footer.chars().count() as f64 * PDF_RUNNING_SIZE * 0.5;
            let x = ((width - footer_width) / 2.0).max(PDF_MARGIN);
            page.draws.push(PdfDraw {
                face: config.body,
                size: PDF_RUNNING_SIZE,
                x,
                y: PDF_FOOTER_BASELINE,
                text: footer,
                block: None,
                cell: None,
                artifact: Some("Footer"),
            });
        }
    }
}

// --- PDF writing -------------------------------------------------------------

/// The byte offsets of one draw in its page's content stream: where the text
/// object starts and where the literal string of its text starts.
struct DrawOffsets {
    start: usize,
    text_start: usize,
}

/// One marked-content sequence of a page that belongs to the structure tree:
/// the block, the table cell index where the draw is a table cell, the MCID
/// and the structure type written as the BDC tag.
#[derive(Debug, Clone)]
struct ContentMark {
    block: usize,
    cell: Option<usize>,
    mcid: usize,
}

/// The content stream of one page: one text object per draw, with the byte
/// offsets of every draw in the stream.
///
/// Every text draw is wrapped in a marked-content sequence: a block draw
/// carries `/<tag> << /MCID n >> BDC … EMC` with its structure type and the
/// page-local marked-content identifier (table cells as `TH`/`TD`, figures as
/// `Figure`, formulas as `Formula`, captions as `Caption`); a running head or
/// footer (a draw with no block) is a pagination artifact
/// `/Artifact << /Type /Pagination /Subtype /Header|Footer >> BDC … EMC`.
/// The returned `marked` list holds every structure sequence, in MCID order.
fn content_stream(
    draws: &[PdfDraw],
    resources: &BTreeMap<&'static str, String>,
    layout: &[PdfBlock],
) -> (String, Vec<DrawOffsets>, Vec<ContentMark>) {
    let mut out = String::new();
    let mut offsets = Vec::with_capacity(draws.len());
    let mut marked: Vec<ContentMark> = Vec::new();
    let mut mcid = 0usize;
    for draw in draws {
        match draw.block {
            Some(block_index) => {
                let block = layout.get(block_index);
                let tag = match (draw.cell, block.map(|block| &block.role)) {
                    (Some(_), Some(FlowRole::TableRow { header: true, .. })) => "TH".to_string(),
                    (Some(_), Some(FlowRole::TableRow { .. })) => "TD".to_string(),
                    (None, Some(FlowRole::TableRow { .. })) => "TD".to_string(),
                    _ => block
                        .map(|block| block.tag.name())
                        .unwrap_or_else(|| "P".to_string()),
                };
                out.push_str(&format!("/{tag} << /MCID {mcid} >> BDC\n"));
                marked.push(ContentMark {
                    block: block_index,
                    cell: draw.cell,
                    mcid,
                });
                mcid += 1;
            }
            None => match draw.artifact {
                Some(kind) => out.push_str(&format!(
                    "/Artifact << /Type /Pagination /Subtype /{kind} >> BDC\n"
                )),
                None => out.push_str("/Artifact BMC\n"),
            },
        }
        let start = out.len();
        out.push_str("BT\n");
        let resource = resources
            .get(draw.face.base_font())
            .map(String::as_str)
            .unwrap_or("F1");
        out.push_str(&format!("/{} {} Tf\n", resource, pdf_number(draw.size)));
        out.push_str(&format!(
            "1 0 0 1 {} {} Tm\n",
            pdf_number(draw.x),
            pdf_number(draw.y)
        ));
        out.push('(');
        let text_start = out.len();
        out.push_str(&pdf_text(&draw.text));
        out.push_str(") Tj\n");
        out.push_str("ET\n");
        out.push_str("EMC\n");
        offsets.push(DrawOffsets { start, text_start });
    }
    (out, offsets, marked)
}

fn pdf_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value:.2}")
    }
}

/// Escape a text run for a PDF literal string: `\`, `(` and `)` are escaped,
/// printable ASCII is written as-is, code points 0x80–0xFF are octal escapes
/// for the standard fonts' WinAnsi/Latin-1 encoding, and any other character
/// is substituted with `?`.
fn pdf_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\t' | '\n' | '\r' => out.push(' '),
            ' '..='~' => out.push(character),
            '\u{80}'..='\u{FF}' => out.push_str(&format!("\\{:03o}", character as u32)),
            _ => out.push('?'),
        }
    }
    out
}

struct OutlineNode {
    entry: OutlineEntry,
    parent: Option<usize>,
    children: Vec<usize>,
    prev: Option<usize>,
    next: Option<usize>,
}

struct OutlineTree {
    items: Vec<OutlineNode>,
    roots: Vec<usize>,
}

fn build_outline_tree(entries: &[OutlineEntry]) -> OutlineTree {
    let mut items: Vec<OutlineNode> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for entry in entries {
        while let Some((level, _)) = stack.last() {
            if *level >= entry.level {
                stack.pop();
            } else {
                break;
            }
        }
        let parent = stack.last().map(|(_, item)| *item);
        let index = items.len();
        let previous = match parent {
            Some(parent) => items[parent].children.last().copied(),
            None => roots.last().copied(),
        };
        if let Some(previous) = previous {
            items[previous].next = Some(index);
        }
        match parent {
            Some(parent) => items[parent].children.push(index),
            None => roots.push(index),
        }
        items.push(OutlineNode {
            entry: entry.clone(),
            parent,
            children: Vec::new(),
            prev: previous,
            next: None,
        });
        stack.push((entry.level, index));
    }
    OutlineTree { items, roots }
}

fn subtree_count(tree: &OutlineTree, index: usize) -> usize {
    let mut count = 0usize;
    let mut stack: Vec<usize> = tree.items[index].children.clone();
    while let Some(child) = stack.pop() {
        count += 1;
        stack.extend(tree.items[child].children.iter().copied());
    }
    count
}

fn outline_root_dict(tree: &OutlineTree, item_id: &dyn Fn(usize) -> usize) -> String {
    match (tree.roots.first(), tree.roots.last()) {
        (Some(first), Some(last)) => format!(
            "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {} >>",
            item_id(*first),
            item_id(*last),
            tree.items.len()
        ),
        _ => "<< /Type /Outlines >>".to_string(),
    }
}

fn outline_item_dict(
    tree: &OutlineTree,
    index: usize,
    root_id: usize,
    base_page_id: usize,
    item_id: &dyn Fn(usize) -> usize,
    struct_dest: Option<usize>,
) -> String {
    let node = &tree.items[index];
    let parent_id = match node.parent {
        Some(parent) => item_id(parent),
        None => root_id,
    };
    let mut dict = format!(
        "<< /Title ({}) /Parent {} 0 R",
        pdf_text(&node.entry.title),
        parent_id
    );
    if let Some(prev) = node.prev {
        dict.push_str(&format!(" /Prev {} 0 R", item_id(prev)));
    }
    if let Some(next) = node.next {
        dict.push_str(&format!(" /Next {} 0 R", item_id(next)));
    }
    if let (Some(first), Some(last)) = (node.children.first(), node.children.last()) {
        dict.push_str(&format!(
            " /First {} 0 R /Last {} 0 R /Count {}",
            item_id(*first),
            item_id(*last),
            subtree_count(tree, index)
        ));
    }
    let target = match struct_dest {
        // A structure destination targets the heading's structure element
        // (PDF 2.0, 12.3.2.3; PDF/UA-2, 8.8).
        Some(node_id) => format!("{node_id} 0 R"),
        None => format!("{} 0 R", base_page_id + 2 * node.entry.page),
    };
    dict.push_str(&format!(
        " /Dest [{target} /XYZ 0 {} null] >>",
        pdf_number(node.entry.y)
    ));
    dict
}

/// Where a layout block was drawn in the PDF: its first draw's position, its
/// last draw's end, the characters drawn and the first draw's text start.
struct BlockPlacement {
    page: usize,
    line: usize,
    start_offset: usize,
    end_page: usize,
    end_offset: usize,
    length: usize,
    first_text_start: usize,
}

/// The owner map of a structure tree: `(page index, MCID)` to node index.
type StructureOwnerMap = BTreeMap<(usize, usize), usize>;
/// The layout block index to structure node index map.
type BlockNodeMap = BTreeMap<usize, usize>;
/// The structure tree: its nodes, the MCID owner map and the block map.
type StructureTree = (Vec<StructNode>, StructureOwnerMap, BlockNodeMap);

/// One node of the PDF structure tree: its standard structure type, the
/// alternative text of a `Figure` or `Formula`, its parent and children, and
/// the marked-content references `(page index, mcid)` it owns.
struct StructNode {
    tag: String,
    alt: Option<String>,
    parent: Option<usize>,
    children: Vec<usize>,
    mcr: Vec<(usize, usize)>,
}

/// Build the PDF structure tree from the laid-out blocks and the marked
/// content of their pages: the `Document` root holds the headings,
/// paragraphs, captions, `Figure`/`Formula` elements, and one `Table`
/// structure element per table whose rows are `TR` elements of `TH`/`TD`
/// cells (selagraph/selagraph-rs#181). The returned owner map resolves a
/// `(page index, mcid)` to the structure node that owns it, for the
/// `/ParentTree`.
fn build_structure_tree(layout: &[PdfBlock], page_marks: &[Vec<ContentMark>]) -> StructureTree {
    let mut nodes: Vec<StructNode> = vec![StructNode {
        tag: "Document".to_string(),
        alt: None,
        parent: None,
        children: Vec::new(),
        mcr: Vec::new(),
    }];
    let mut owner: StructureOwnerMap = BTreeMap::new();
    let mut block_nodes: BlockNodeMap = BTreeMap::new();
    let mut current_table: Option<(usize, usize)> = None;
    let add_node = |nodes: &mut Vec<StructNode>, tag: &str, alt: Option<String>, parent: usize| {
        let index = nodes.len();
        nodes.push(StructNode {
            tag: tag.to_string(),
            alt,
            parent: Some(parent),
            children: Vec::new(),
            mcr: Vec::new(),
        });
        nodes[parent].children.push(index);
        index
    };
    for (block_index, block) in layout.iter().enumerate() {
        let marks: Vec<(usize, &ContentMark)> = page_marks
            .iter()
            .enumerate()
            .flat_map(|(page, marks)| {
                marks
                    .iter()
                    .filter(move |mark| mark.block == block_index)
                    .map(move |mark| (page, mark))
            })
            .collect();
        if let FlowRole::TableCaption { table } = &block.role {
            // A table caption is the first child of its Table structure
            // element (PDF/UA-2, 8.2.5.27); the Document never contains a
            // Caption directly.
            let table_node = match current_table {
                Some((current, node)) if current == *table => node,
                _ => {
                    let node = add_node(&mut nodes, "Table", None, 0);
                    current_table = Some((*table, node));
                    node
                }
            };
            let caption_node = add_node(&mut nodes, "Caption", None, table_node);
            for (page, mark) in &marks {
                nodes[caption_node].mcr.push((*page, mark.mcid));
                owner.insert((*page, mark.mcid), caption_node);
            }
            block_nodes.insert(block_index, caption_node);
            continue;
        }
        if let FlowRole::TableRow { table, header, .. } = &block.role {
            let table_node = match current_table {
                Some((current, node)) if current == *table => node,
                _ => {
                    let node = add_node(&mut nodes, "Table", None, 0);
                    current_table = Some((*table, node));
                    node
                }
            };
            let row_node = add_node(&mut nodes, "TR", None, table_node);
            let per_cell = block.lines.len() == 1 && !block.cells.is_empty() && !marks.is_empty();
            let cell_tag = if *header { "TH" } else { "TD" };
            if per_cell {
                for cell_index in 0..block.cells.len() {
                    let cell_node = add_node(&mut nodes, cell_tag, None, row_node);
                    for (page, mark) in &marks {
                        if mark.cell == Some(cell_index) {
                            nodes[cell_node].mcr.push((*page, mark.mcid));
                            owner.insert((*page, mark.mcid), cell_node);
                        }
                    }
                }
            } else {
                let cell_node = add_node(&mut nodes, "TD", None, row_node);
                for (page, mark) in &marks {
                    nodes[cell_node].mcr.push((*page, mark.mcid));
                    owner.insert((*page, mark.mcid), cell_node);
                }
            }
            continue;
        }
        let tag = block.tag.name();
        let node = add_node(&mut nodes, &tag, block.tag.alt().map(str::to_string), 0);
        block_nodes.insert(block_index, node);
        for (page, mark) in &marks {
            nodes[node].mcr.push((*page, mark.mcid));
            owner.insert((*page, mark.mcid), node);
        }
    }
    (nodes, owner, block_nodes)
}

fn write_pdf(
    config: &PdfConfig,
    pages: &[PdfPage],
    outline: &[OutlineEntry],
    layout: &[PdfBlock],
    with_map: bool,
    locale: &str,
    title: &str,
) -> (Vec<u8>, Option<MapBuilder>) {
    let page_count = pages.len();
    // Objects 1 and 2 are the catalog and the page tree, followed by the
    // embedded fonts (the base faces of the three roles first, then any face
    // a script or locale rule selected); then the pages with their content
    // streams, the info object, the outline, the XMP metadata, the structure
    // tree (StructTreeRoot, ParentTree and the structure elements) and the
    // tagged-PDF identification (selagraph/selagraph-rs#150, #181).
    let mut faces: Vec<FontFace> = Vec::new();
    let mut seen_fonts: BTreeSet<&'static str> = BTreeSet::new();
    for face in [config.body, config.heading, config.code] {
        if seen_fonts.insert(face.base_font()) {
            faces.push(face);
        }
    }
    for block in layout {
        for line in &block.lines {
            if seen_fonts.insert(line.face.base_font()) {
                faces.push(line.face);
            }
        }
    }
    // The glyph codes each face uses, for the embedded font subsets.
    let mut used_codes: BTreeMap<&'static str, BTreeSet<u8>> = BTreeMap::new();
    for face in &faces {
        used_codes.entry(face.base_font()).or_default().insert(b' ');
    }
    for page in pages {
        for draw in &page.draws {
            let codes = used_codes.entry(draw.face.base_font()).or_default();
            for character in draw.text.chars() {
                codes.insert(pdf_char_code(character));
            }
        }
    }
    let (font_objects, font_ids) = build_font_objects(&faces, &used_codes);
    let resources: BTreeMap<&'static str, String> = faces
        .iter()
        .enumerate()
        .map(|(index, face)| (face.base_font(), format!("F{}", index + 1)))
        .collect();
    let font_dictionary = faces
        .iter()
        .enumerate()
        .map(|(index, _)| format!("/F{} {} 0 R", index + 1, font_ids[index]))
        .collect::<Vec<_>>()
        .join(" ");
    let page_streams: Vec<(String, Vec<DrawOffsets>, Vec<ContentMark>)> = pages
        .iter()
        .map(|page| content_stream(&page.draws, &resources, layout))
        .collect();
    let page_marks: Vec<Vec<ContentMark>> = page_streams
        .iter()
        .map(|(_, _, marked)| marked.clone())
        .collect();
    let (struct_nodes, owner, block_nodes) = build_structure_tree(layout, &page_marks);
    let base_page_id = 3 + font_objects.len();
    let info_id = base_page_id + 2 * page_count;
    let tree = build_outline_tree(outline);
    let outline_root_id = if tree.items.is_empty() {
        None
    } else {
        Some(info_id + 1)
    };
    let item_id = |index: usize| outline_root_id.unwrap_or(0) + 1 + index;
    let after_outline = match outline_root_id {
        Some(_) => info_id + 1 + 1 + tree.items.len(),
        None => info_id + 1,
    };
    let metadata_id = after_outline;
    let struct_tree_root_id = metadata_id + 1;
    let parent_tree_id = struct_tree_root_id + 1;
    let struct_base_id = parent_tree_id + 1;
    let node_id = |index: usize| struct_base_id + index;
    let namespace_id = node_id(struct_nodes.len());

    let mut placements: Vec<Option<BlockPlacement>> = (0..layout.len()).map(|_| None).collect();
    let mut cell_placements: Vec<BTreeMap<usize, BlockPlacement>> =
        (0..layout.len()).map(|_| BTreeMap::new()).collect();
    let mut objects: Vec<Vec<u8>> = Vec::new();
    // The catalog is patched once the outline root is known.
    objects.push(Vec::new());
    let kids = (0..page_count)
        .map(|index| format!("{} 0 R", base_page_id + 2 * index))
        .collect::<Vec<_>>()
        .join(" ");
    objects.push(format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>").into_bytes());
    objects.extend(font_objects);
    for (index, page) in pages.iter().enumerate() {
        let page_id = base_page_id + 2 * index;
        debug_assert_eq!(objects.len(), page_id - 1);
        let content_id = page_id + 1;
        let (stream, offsets, _) = &page_streams[index];
        // The page's StructParents key maps to its ParentTree entry, which
        // links each marked-content MCID to its structure element.
        let struct_parents = if page_marks[index].is_empty() {
            String::new()
        } else {
            format!(" /StructParents {index}")
        };
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << {font_dictionary} >> >> /Contents {content_id} 0 R{struct_parents} >>",
                pdf_number(config.dimensions(page.orientation).0),
                pdf_number(config.dimensions(page.orientation).1)
            )
            .into_bytes(),
        );
        if with_map {
            let page_number = index + 1;
            for (draw_index, (draw, offset)) in page.draws.iter().zip(offsets).enumerate() {
                let Some(block_index) = draw.block else {
                    continue;
                };
                let Some(placement) = placements.get_mut(block_index) else {
                    continue;
                };
                let draw_end = offsets
                    .get(draw_index + 1)
                    .map(|next| next.start)
                    .unwrap_or(stream.len());
                match placement {
                    Some(placement) => {
                        placement.end_page = page_number;
                        placement.end_offset = draw_end;
                        placement.length += draw.text.chars().count();
                    }
                    None => {
                        *placement = Some(BlockPlacement {
                            page: page_number,
                            line: draw_index + 1,
                            start_offset: offset.start,
                            end_page: page_number,
                            end_offset: draw_end,
                            length: draw.text.chars().count(),
                            first_text_start: offset.text_start,
                        });
                    }
                }
                if let Some(cell_index) = draw.cell {
                    if let Some(cells) = cell_placements.get_mut(block_index) {
                        cells.insert(
                            cell_index,
                            BlockPlacement {
                                page: page_number,
                                line: draw_index + 1,
                                start_offset: offset.start,
                                end_page: page_number,
                                end_offset: draw_end,
                                length: draw.text.chars().count(),
                                first_text_start: offset.text_start,
                            },
                        );
                    }
                }
            }
        }
        let bytes = stream.as_bytes();
        let mut body = Vec::new();
        body.extend_from_slice(format!("<< /Length {} >>\nstream\n", bytes.len()).as_bytes());
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\nendstream");
        objects.push(body);
    }
    debug_assert_eq!(objects.len(), info_id - 1);
    objects.push(
        format!("<< /Producer (Selagraph) /CreationDate (D:{PDF_CREATION_DATE}) >>").into_bytes(),
    );
    if let Some(root_id) = outline_root_id {
        debug_assert_eq!(objects.len(), root_id - 1);
        objects.push(outline_root_dict(&tree, &item_id).into_bytes());
        for (index, entry) in outline.iter().enumerate() {
            let dest = block_nodes.get(&entry.block).map(|node| node_id(*node));
            objects.push(
                outline_item_dict(&tree, index, root_id, base_page_id, &item_id, dest).into_bytes(),
            );
        }
    }
    debug_assert_eq!(objects.len(), metadata_id - 1);
    let xmp = xmp_metadata(title, locale);
    objects.push(
        format!(
            "<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{}\nendstream",
            xmp.len(),
            xmp
        )
        .into_bytes(),
    );
    debug_assert_eq!(objects.len(), struct_tree_root_id - 1);
    let document_id = node_id(0);
    objects.push(
        format!(
            "<< /Type /StructTreeRoot /K [{} 0 R] /ParentTree {parent_tree_id} 0 R /ParentTreeNextKey {page_count} >>",
            document_id
        )
        .into_bytes(),
    );
    debug_assert_eq!(objects.len(), parent_tree_id - 1);
    let parent_entries: Vec<String> = page_marks
        .iter()
        .enumerate()
        .filter(|(_, marked)| !marked.is_empty())
        .map(|(page_index, marked)| {
            let refs: Vec<String> = marked
                .iter()
                .map(|mark| {
                    let node = owner.get(&(page_index, mark.mcid)).copied().unwrap_or(0);
                    format!("{} 0 R", node_id(node))
                })
                .collect();
            format!("{page_index} [{}]", refs.join(" "))
        })
        .collect();
    objects.push(format!("<< /Nums [{}] >>", parent_entries.join(" ")).into_bytes());
    debug_assert_eq!(objects.len(), struct_base_id - 1);
    for (index, node) in struct_nodes.iter().enumerate() {
        let parent = match node.parent {
            Some(parent) => node_id(parent),
            None => struct_tree_root_id,
        };
        let mut kids: Vec<String> = node
            .children
            .iter()
            .map(|child| format!("{} 0 R", node_id(*child)))
            .collect();
        for (page_index, mcid) in &node.mcr {
            let page_id = base_page_id + 2 * page_index;
            kids.push(format!("<< /Type /MCR /Pg {page_id} 0 R /MCID {mcid} >>"));
        }
        let alt = node
            .alt
            .as_ref()
            .map(|alt| format!(" /Alt ({})", pdf_text(alt)))
            .unwrap_or_default();
        // The PDF 2.0 namespace on the Document root (PDF/UA-2, 8.2.5.2).
        let namespace = if index == 0 {
            format!(" /NS {namespace_id} 0 R")
        } else {
            String::new()
        };
        objects.push(
            format!(
                "<< /Type /StructElem /S /{} /P {parent} 0 R{namespace} /K [{}]{alt} >>",
                node.tag,
                kids.join(" ")
            )
            .into_bytes(),
        );
    }
    debug_assert_eq!(objects.len(), namespace_id - 1);
    objects.push(b"<< /Type /Namespace /NS (http://iso.org/pdf2/ssn) >>".to_vec());
    let mut catalog = format!(
        "<< /Type /Catalog /Pages 2 0 R /Lang ({}) /MarkInfo << /Marked true >> /StructTreeRoot {struct_tree_root_id} 0 R /ViewerPreferences << /DisplayDocTitle true >> /Metadata {metadata_id} 0 R",
        pdf_text(locale)
    );
    if let Some(root_id) = outline_root_id {
        catalog.push_str(&format!(" /Outlines {root_id} 0 R /PageMode /UseOutlines"));
    }
    catalog.push_str(" >>");
    objects[0] = catalog.into_bytes();

    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-2.0\n");
    let mut offsets = Vec::with_capacity(objects.len() + 1);
    offsets.push(0usize);
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref_offset = out.len();
    let size = objects.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n").as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {size} /Root 1 0 R /Info {info_id} 0 R >>\nstartxref\n{xref_offset}\n%%EOF"
        )
        .as_bytes(),
    );
    let map = if with_map {
        Some(build_pdf_map(layout, &placements, &cell_placements))
    } else {
        None
    };
    (out, map)
}

fn xmp_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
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

/// The XMP metadata packet of the PDF: the document title, language, engine
/// and the PDF/UA-2 identification (`pdfuaid:part` 2).
fn xmp_metadata(title: &str, locale: &str) -> String {
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\">\n   <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>\n   <dc:language><rdf:Bag><rdf:li>{}</rdf:li></rdf:Bag></dc:language>\n   <xmp:CreatorTool>Selagraph {}</xmp:CreatorTool>\n   <pdf:Producer>Selagraph</pdf:Producer>\n   <pdfuaid:part>2</pdfuaid:part>\n   <pdfuaid:rev>2024</pdfuaid:rev>\n  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>",
        xmp_escape(title),
        xmp_escape(locale),
        crate::VERSION
    )
}

/// The source map of a laid-out PDF: every placed block maps its page and
/// content-stream byte range to its source node; every table cell maps its
/// own text object (the projection draws each cell separately so it can tag
/// the cell's marked content) to its cell source.
fn build_pdf_map(
    layout: &[PdfBlock],
    placements: &[Option<BlockPlacement>],
    cell_placements: &[BTreeMap<usize, BlockPlacement>],
) -> MapBuilder {
    let mut map = MapBuilder::default();
    for (index, block) in layout.iter().enumerate() {
        let Some(source) = &block.source else {
            continue;
        };
        let Some(placement) = placements.get(index).and_then(Option::as_ref) else {
            continue;
        };
        map.push_pdf(
            source.kind,
            &source.path,
            source.span,
            placement.page,
            placement.start_offset,
            placement.end_page,
            placement.end_offset,
            placement.line,
            placement.length,
        );
        let Some(cells) = cell_placements.get(index) else {
            continue;
        };
        if cells.is_empty() {
            continue;
        }
        for (cell_index, cell) in block.cells.iter().enumerate() {
            let Some(cell_placement) = cells.get(&cell_index) else {
                continue;
            };
            let cell_text = pdf_text(&cell.text);
            map.push_pdf(
                "table-cell",
                &source.path,
                cell.span.or(source.span),
                cell_placement.page,
                cell_placement.first_text_start,
                cell_placement.page,
                cell_placement.first_text_start + cell_text.len(),
                cell_placement.line,
                cell_text.chars().count(),
            );
        }
    }
    map
}

// --- projection --------------------------------------------------------------

/// Project a document's graph to a deterministic PDF document (see the module
/// documentation for the layout, page flow, fonts and outline).
pub(crate) fn to_pdf(document: &Document) -> Vec<u8> {
    render_pdf(document, false).0
}

/// Project a document's graph to a deterministic PDF document together with
/// its source map: every laid-out block — heading, paragraph, table row (and
/// its cells), code block, figure caption — maps a page and a byte offset in
/// that page's content stream back to its source node. The output is byte for
/// byte the output of [`to_pdf`].
pub(crate) fn to_pdf_with_map(document: &Document) -> (Vec<u8>, SourceMap) {
    let (bytes, map) = render_pdf(document, true);
    let map = map
        .map(|map| map.finish_pdf("pdf"))
        .unwrap_or_else(|| SourceMap::new("pdf", Vec::new()));
    (bytes, map)
}

/// Render a document's graph to PDF, collecting its source map when
/// `with_map` is set.
fn render_pdf(document: &Document, with_map: bool) -> (Vec<u8>, Option<MapBuilder>) {
    let presentation = numbering::presentation(document, "pdf");
    let numbering = numbering::Numbering::compute(&document.root, presentation.numbering);
    let (config, _diagnostics) = read_config(document);
    let locale = crate::parser::document_locale(&document.root);
    let mut blocks = Vec::new();
    if presentation.toc {
        toc_flow_blocks(&numbering, &mut blocks, &locale);
    }
    let mut context = FlowContext::new(&numbering, &config.rules, locale.clone());
    flow_blocks(&document.root, &mut blocks, &mut context, None, "document");
    let layout = layout_blocks(&blocks, &config);
    let (mut pages, outline) = paginate(&layout, &config);
    add_running_heads(&config, &mut pages);
    let title = document_title(&document.root);
    write_pdf(
        &config, &pages, &outline, &layout, with_map, &locale, &title,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(source: &str) -> Document {
        crate::eval::evaluate(&crate::parser::parse(source).expect("the document parses"))
            .expect("the document evaluates")
    }

    fn page_count(pdf: &[u8]) -> usize {
        String::from_utf8_lossy(pdf)
            .matches("/Type /Page /Parent")
            .count()
    }

    fn streams(pdf: &[u8]) -> Vec<String> {
        let text = String::from_utf8_lossy(pdf).into_owned();
        let mut out = Vec::new();
        let mut rest = text.as_str();
        while let Some(start) = rest.find("stream\n") {
            let after = &rest[start + "stream\n".len()..];
            let Some(end) = after.find("\nendstream") else {
                break;
            };
            // Only page content streams carry text objects; the embedded
            // Type 3 glyph streams and the ToUnicode CMaps are not pages.
            if after[..end].contains("BT\n") {
                out.push(after[..end].to_string());
            }
            rest = &after[end + "\nendstream".len()..];
        }
        out
    }

    fn sample_document() -> Document {
        document(
            "document {\n  title: \"Rice — Specification\"\n  output {\n    pdf {\n      page-size: a4\n      font {\n        family: \"Times\"\n        role: body\n        size: 12pt\n      }\n      font {\n        family: \"Helvetica\"\n        role: headings\n        style: italic\n        size: 18pt\n      }\n      font {\n        family: \"Courier\"\n        role: code\n        style: bold\n      }\n    }\n  }\n}\n\n~~ Scope\ntype: iso-standard.section.scope\nid: scope\n\nRice is a grain.\n\n~~~ Clause\ntype: iso-standard.section.clause\nid: clause-1\nbreak: page\n\n{\ntype: table\norientation: landscape\nheader-rows: 1\ntitle: Measured values\n\n| Sample | Moisture |\n| A | 14.2 % |\n}\n\nAfter the table.\n",
        )
    }

    #[test]
    fn a_rich_pdf_has_page_flow_outline_running_heads_and_fonts() {
        let doc = sample_document();
        let pdf = to_pdf(&doc);
        let text = String::from_utf8_lossy(&pdf);
        assert!(pdf.starts_with(b"%PDF-2.0"));
        assert!(pdf.ends_with(b"%%EOF"));

        // The forced break before the clause and the landscape table each
        // start a page; the content after the table returns to portrait.
        assert!(page_count(&pdf) >= 3, "pages: {}", page_count(&pdf));
        assert!(
            text.contains("/MediaBox [0 0 842 595]"),
            "the landscape table has a landscape MediaBox: {text}"
        );
        assert!(
            text.contains("/MediaBox [0 0 595 842]"),
            "the portrait pages keep A4: {text}"
        );

        // The outline lists the section titles under an /Outlines tree.
        assert!(text.contains("/Type /Outlines"), "{text}");
        assert!(text.contains("/Title (Scope)"), "{text}");
        assert!(text.contains("/Title (Clause)"), "{text}");
        assert!(text.contains("/Dest ["), "{text}");
        assert!(text.contains("/PageMode /UseOutlines"), "{text}");
        // Running header carries the document title; the footer carries page
        // numbers of the total page count.
        assert!(text.contains("(Rice ? Specification) Tj"), "{text}");
        assert!(
            text.contains(&format!("(page 1 of {}) Tj", page_count(&pdf))),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "(page {} of {}) Tj",
                page_count(&pdf),
                page_count(&pdf)
            )),
            "{text}"
        );

        // The font rules apply: family, style and size reach the resources and
        // the content streams.
        assert!(text.contains("/Name /Times-Roman"), "{text}");
        assert!(text.contains("/Name /Helvetica-Oblique"), "{text}");
        assert!(text.contains("/Name /Courier-Bold"), "{text}");
        assert!(text.contains("/F1 12 Tf"), "{text}");
        assert!(text.contains("/F2 18 Tf"), "{text}");

        // Deterministic: the same document projects to the same bytes.
        assert_eq!(to_pdf(&doc), pdf);
    }

    #[test]
    fn an_unresolved_font_is_sg_io_004() {
        let source = "document {\n  output {\n    pdf {\n      font {\n        family: \"No Such Font\"\n        role: body\n      }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let error = crate::parser::parse(source).expect_err("the font does not resolve");
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-IO-004")
            .unwrap_or_else(|| panic!("expected SG-IO-004, got {error:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("family"));
        assert_eq!(diagnostic.value.as_deref(), Some("No Such Font"));
        assert!(diagnostic.message.contains("No Such Font"));

        let recovered =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the document parses with its diagnostic");
        assert!(recovered
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-IO-004"));
        let pdf = to_pdf(&recovered.document);
        assert!(pdf.starts_with(b"%PDF-"));
    }

    #[test]
    fn an_unregistered_font_selector_code_is_sg_unresolved_009() {
        let source = "document {\n  output {\n    pdf {\n      font {\n        family: \"Times\"\n        role: body\n        script.Hirx: true\n        locale.zz: true\n        lang: { xx: true }\n      }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let recovered =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the document recovers");
        let diagnostics: Vec<_> = recovered
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "SG-Unresolved-009")
            .collect();
        assert_eq!(diagnostics.len(), 3, "{:?}", recovered.diagnostics);
        let script = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.slot.as_deref() == Some("script"))
            .expect("the script selector is reported");
        assert_eq!(script.value.as_deref(), Some("Hirx"));
        assert_eq!(script.path, "document.output.pdf");
        assert!(script.message.contains("ISO 15924"), "{script:?}");
        let locale = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.value.as_deref() == Some("zz"))
            .expect("the locale selector is reported");
        assert_eq!(locale.slot.as_deref(), Some("locale"));
        assert!(locale.message.contains("ISO 639"), "{locale:?}");
        let lang = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.value.as_deref() == Some("xx"))
            .expect("the lang group selector is reported");
        assert_eq!(lang.slot.as_deref(), Some("locale"));
    }

    #[test]
    fn registered_font_selector_codes_are_clean() {
        let source = "document {\n  output {\n    pdf {\n      font {\n        family: \"Times\"\n        role: body\n        script.Latn: true\n        script: { Jpan: true }\n        script.jpne: true\n        locale.ja: true\n        lang: fr\n      }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let document = crate::parser::parse(source).expect("registered selector codes parse");
        let (config, _) = read_config(&document);
        assert_eq!(config.scoped.len(), 1);
    }

    #[test]
    fn a_font_selector_under_another_target_names_its_target_path() {
        let source = "document {\n  output {\n    site {\n      font {\n        family: \"Source Serif\"\n        role: body\n        locale.zz: true\n      }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let recovered =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the document recovers");
        let diagnostic = recovered
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Unresolved-009")
            .unwrap_or_else(|| {
                panic!(
                    "expected SG-Unresolved-009, got {:?}",
                    recovered.diagnostics
                )
            });
        assert_eq!(diagnostic.path, "document.output.site");
        assert_eq!(diagnostic.value.as_deref(), Some("zz"));
    }

    #[test]
    fn the_font_model_resolves_families_by_name_and_generic_class() {
        let source = "document {\n  output {\n    pdf {\n      font {\n        family: \"Source Serif\"\n        role: body\n      }\n      font {\n        family: \"Source Sans\"\n        role: headings\n      }\n      font {\n        family: \"Noto Sans Mono\"\n        role: code\n      }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let doc = crate::parser::parse(source).expect("the spec's font families resolve");
        let pdf = to_pdf(&doc);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Name /Times-Roman"), "{text}");
        assert!(text.contains("/Name /Helvetica-Bold"), "{text}");
        assert!(text.contains("/Name /Courier"), "{text}");
        // A family with no standard class does not resolve.
        assert!(resolve_family("No Such Font").is_none());
        assert!(resolve_family("Source Serif").is_some());
        assert!(resolve_family("Noto Serif CJK JP").is_some());
        assert!(resolve_family("Source Sans").is_some());
    }

    #[test]
    fn a_locale_or_script_font_rule_selects_the_face_of_its_locale() {
        let source = "document {\n  output {\n    pdf {\n      font {\n        family: \"Times\"\n        role: body\n      }\n      font {\n        family: \"Courier\"\n        role: body\n        locale.ja: true\n      }\n      font {\n        family: \"Helvetica\"\n        role: body\n        script.Latn: true\n      }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let doc = crate::parser::parse(source).expect("the document parses");
        let (config, _) = read_config(&doc);
        let (ja, _) = config.face_for(FontRole::Body, "ja");
        assert_eq!(ja.family, Family::Courier);
        let (ja_jp, _) = config.face_for(FontRole::Body, "ja-JP");
        assert_eq!(ja_jp.family, Family::Courier);
        let (en, _) = config.face_for(FontRole::Body, "en");
        assert_eq!(en.family, Family::Helvetica);
        let (fr, _) = config.face_for(FontRole::Body, "fr-FR");
        assert_eq!(fr.family, Family::Helvetica);

        // A script selector selects the face for ja.
        let source = "document {\n  output {\n    pdf {\n      font {\n        family: \"Source Serif\"\n        role: body\n      }\n      font {\n        family: \"Source Sans\"\n        role: body\n        script.jpne: true\n        locale.ja: true\n      }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n";
        let doc = crate::parser::parse(source).expect("the document parses");
        let (config, _) = read_config(&doc);
        assert_eq!(config.scoped.len(), 1);
        let (ja, _) = config.face_for(FontRole::Body, "ja");
        assert_eq!(ja.family, Family::Helvetica);
        let (en, _) = config.face_for(FontRole::Body, "en");
        assert_eq!(en.family, Family::Times);
    }

    #[test]
    fn a_locale_font_rule_emits_a_scoped_font_resource() {
        let source = "document {\n  output {\n    pdf {\n      font {\n        family: \"Times\"\n        role: body\n      }\n      font {\n        family: \"Helvetica\"\n        role: body\n        locale.ja: true\n        size: 14pt\n      }\n    }\n  }\n}\n\nlocale: \"ja\"\n\n~~ Scope\n\nBody.\n";
        let doc = document(source);
        let pdf = to_pdf(&doc);
        let text = String::from_utf8_lossy(&pdf);
        assert_eq!(text.matches("/Type /Font").count(), 4, "{text}");
        assert!(text.contains("/Name /Helvetica "), "{text}");
        assert!(text.contains("/F4 14 Tf"), "{text}");
        assert_eq!(to_pdf(&doc), pdf, "the scoped font PDF is deterministic");
    }

    #[test]
    fn a_letter_page_size_is_honoured() {
        let doc = document(
            "document {\n  output {\n    pdf { page-size: letter }\n  }\n}\n\n~~ Scope\n\nBody.\n",
        );
        let pdf = to_pdf(&doc);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 612 792]"), "{text}");
        assert!(text.contains("(Scope) Tj"), "{text}");
    }

    #[test]
    fn break_before_by_type_starts_a_page() {
        let doc = document(
            "document {\n  output {\n    pdf {\n      break-before { clause: page }\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n\n~~~ Clause\ntype: iso-standard.section.clause\n\nMore.\n",
        );
        let pdf = to_pdf(&doc);
        assert_eq!(page_count(&pdf), 2);
        let pages = streams(&pdf);
        assert!(pages[0].contains("(Body.) Tj"), "{pages:?}");
        assert!(!pages[0].contains("(Clause) Tj"), "{pages:?}");
        assert!(pages[1].contains("(Clause) Tj"), "{pages:?}");
        assert!(pages[1].contains("(More.) Tj"), "{pages:?}");
    }

    #[test]
    fn a_heading_is_kept_with_the_block_that_follows_it() {
        let mut body = String::new();
        for index in 0..36 {
            body.push_str(&format!(
                "Paragraph {index} with enough words to fill one line of the page.\n\n"
            ));
        }
        let source = format!("~~ Scope\n\n{body}~~~ Clause\n\nFollows the heading.\n");
        let doc = document(&source);
        let pdf = to_pdf(&doc);
        let pages = streams(&pdf);
        let heading_page = pages
            .iter()
            .position(|stream| stream.contains("(Clause) Tj"))
            .expect("the clause heading is rendered");
        assert!(
            pages[heading_page].contains("(Follows the heading.) Tj"),
            "the heading is kept with the following paragraph: {pages:?}"
        );
    }

    #[test]
    fn figure_captions_carry_the_alternative_text() {
        let doc = document(
            "document {\n  output { numbering: true }\n}\n\n~~ Scope\n\n{\ntype: figure\nid: fig-1\ntitle: Measured\nalt: \"A bag of rice\"\n\n! grain.png\n}\n",
        );
        let pdf = to_pdf(&doc);
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("(Figure 1: Measured \\(A bag of rice\\)) Tj"),
            "{text}"
        );
    }

    #[test]
    fn orientation_by_type_makes_the_table_page_landscape() {
        let doc = document(
            "document {\n  output {\n    pdf {\n      orientation { table: landscape }\n    }\n  }\n}\n\n~~ Scope\n\nBefore.\n\n{\ntype: table\nheader-rows: 1\ntitle: Measured\n\n| A | B |\n| 1 | 2 |\n}\n\nAfter.\n",
        );
        let pdf = to_pdf(&doc);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 842 595]"), "{text}");
        assert_eq!(page_count(&pdf), 3);
        let pages = streams(&pdf);
        assert!(pages[0].contains("(Before.) Tj"), "{pages:?}");
        assert!(pages[1].contains("(Measured) Tj"), "{pages:?}");
        assert!(
            pages[1].contains("(A) Tj") && pages[1].contains("(B) Tj"),
            "{pages:?}"
        );
        assert!(
            pages[1].contains("(1) Tj") && pages[1].contains("(2) Tj"),
            "{pages:?}"
        );
        assert!(pages[2].contains("(After.) Tj"), "{pages:?}");
    }

    #[test]
    fn break_after_by_type_starts_a_page() {
        let doc = document(
            "document {\n  output {\n    pdf {\n      break-after { clause: page }\n    }\n  }\n}\n\n~~ Scope\n\nStart.\n\n~~~ Clause\ntype: iso-standard.section.clause\n\nClause body.\n\n~~~ Next\ntype: iso-standard.section.clause\n\nNext body.\n",
        );
        let pdf = to_pdf(&doc);
        assert_eq!(page_count(&pdf), 2);
        let pages = streams(&pdf);
        assert!(pages[0].contains("(Clause body.) Tj"), "{pages:?}");
        assert!(!pages[0].contains("(Next body.) Tj"), "{pages:?}");
        assert!(pages[1].contains("(Next body.) Tj"), "{pages:?}");
    }

    #[test]
    fn a_table_is_kept_together_on_one_page() {
        let mut paragraphs = String::new();
        for index in 0..29 {
            paragraphs.push_str(&format!(
                "Paragraph {index} with enough words to fill one line of the page.\n\n"
            ));
        }
        let mut table = String::from("{\ntype: table\nid: t1\ntitle: Values\n\n| K | V |\n");
        for index in 0..12 {
            table.push_str(&format!("| R{index} | {index} |\n"));
        }
        table.push_str("}\n");
        let source = format!(
            "document {{\n  output {{ numbering: true }}\n}}\n\n~~ Scope\n\n{paragraphs}{table}"
        );
        let doc = document(&source);
        let pdf = to_pdf(&doc);
        assert_eq!(page_count(&pdf), 2);
        let pages = streams(&pdf);
        let table_page = pages
            .iter()
            .position(|stream| stream.contains("(Table 1: Values) Tj"))
            .expect("the table caption is rendered");
        assert!(
            pages[table_page].contains("(R0) Tj") && pages[table_page].contains("(R11) Tj"),
            "the table rows stay with the caption: {pages:?}"
        );
    }

    #[test]
    fn header_and_footer_templates_expand() {
        let doc = document(
            "document {\n  title: \"Report\"\n  output {\n    pdf {\n      header: \"$title — page $page\"\n      footer: \"$page/$pages\"\n    }\n  }\n}\n\n~~ Scope\n\nBody.\n",
        );
        let pdf = to_pdf(&doc);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("(Report ? page 1) Tj"), "{text}");
        assert!(text.contains("(1/1) Tj"), "{text}");
    }
}

//! Shared helpers of the interoperability adapters: value access, XML
//! escaping, the XML tree helpers over [`crate::data::xml`], and the inline
//! conversion between the native Selagraph inline syntax and the XML
//! standards surfaces.
//!
//! The helpers are public within the crate and are the single place every
//! adapter reads slots, writes escaped XML, and converts inline content; the
//! adapters share them so the same node and the same inline construct map the
//! same way across NISO STS, JATS, DITA, S1000D and XLIFF.

use crate::core::{Diagnostic, Node, Value};
use crate::data::xml::{Element, XmlNode};
use crate::interop::inline::{self, Construct, Span};
use crate::projections::Loss;

/// The diagnostic code of a surface failure (R3, *Surface errors*).
pub const SURFACE_ERROR: &str = "SG-Surface-001";

/// A `SG-Surface-001` diagnostic for a surface that cannot read its source.
pub fn surface_diagnostic(surface: &str, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: SURFACE_ERROR.to_string(),
        path: "document".to_string(),
        slot: None,
        value: None,
        message: format!("{surface}: {}", message.into()),
        span: None,
    }
}

/// A scalar value as text: text, number, quantity, boolean, temporal, version
/// or formula; localized values take their first entry.
pub fn value_text(value: &Value) -> Option<String> {
    let text = match value {
        Value::Text(text) => text.clone(),
        Value::Number(number) => render_number(*number),
        Value::Boolean(flag) => flag.to_string(),
        Value::Quantity(quantity) => quantity.render(),
        Value::Temporal(temporal) => temporal.render(),
        Value::Interval(interval) => interval.render(),
        Value::Version(version) => version.render(),
        Value::Formula(formula) => formula.render(),
        Value::Localized(map) => map.values().next().cloned().unwrap_or_default(),
        _ => return None,
    };
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn render_number(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// The text of a slot, where the value is scalar.
pub fn slot_text(node: &Node, slot: &str) -> Option<String> {
    node.slots.get(slot).and_then(value_text)
}

/// The text content of a node's content values, joined by newlines.
pub fn content_text(node: &Node) -> String {
    node.content
        .iter()
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The leaf of a type value (`iso-standard.section.scope` → `scope`).
pub fn leaf(type_value: &str) -> &str {
    type_value.rsplit('.').next().unwrap_or(type_value)
}

/// Render a value as a native Selagraph value literal, for the slots of a
/// [`crate::interop::ast::Block::Typed`].
pub fn sel_value_literal(value: &Value) -> String {
    match value {
        Value::Text(text) => inline::quote_sel_string(text),
        Value::Number(number) => render_number(*number),
        Value::Boolean(flag) => flag.to_string(),
        Value::Quantity(quantity) => quantity.render(),
        Value::Temporal(temporal) => temporal.render(),
        Value::Interval(interval) => interval.render(),
        Value::Version(version) => version.render(),
        Value::Formula(formula) => format!(
            "{{ type: math.formula, surface: asciimath | {} }}",
            formula.render()
        ),
        Value::Localized(map) => {
            let entries: Vec<String> = map
                .iter()
                .map(|(locale, text)| format!("{locale}: {}", inline::quote_sel_string(text)))
                .collect();
            format!("{{ {} }}", entries.join(", "))
        }
        Value::List(items) => {
            let entries: Vec<String> = items.iter().map(sel_value_literal).collect();
            format!("[{}]", entries.join(", "))
        }
        Value::Map(map) => {
            let entries: Vec<String> = map
                .iter()
                .map(|(key, value)| format!("{key}: {}", sel_value_literal(value)))
                .collect();
            format!("{{ {} }}", entries.join(", "))
        }
        Value::Reference(reference) => format!("#{reference}"),
        Value::Expression(expression) => format!("= {expression}"),
        Value::Nil => "nil".to_string(),
        Value::Node(node) => inline::quote_sel_string(&node_text(node)),
    }
}

/// The text of a node: its content text, or its `text`, `content` or `title`
/// slot.
pub fn node_text(node: &Node) -> String {
    let content = node.content.iter().filter_map(|value| match value {
        Value::Text(text) if !text.trim().is_empty() => Some(text.trim()),
        _ => None,
    });
    let joined = content.collect::<Vec<_>>().join(" ");
    if !joined.is_empty() {
        return joined;
    }
    for key in ["text", "content", "title"] {
        if let Some(text) = slot_text(node, key) {
            return text;
        }
    }
    String::new()
}

/// Split a native table row (`| cell | cell |`) into its cells, keeping braces
/// and quoted text intact.
pub fn split_row_cells(row: &str) -> Vec<String> {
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
    if cells.first().is_some_and(|cell| cell.trim().is_empty()) {
        cells.remove(0);
    }
    if cells.last().is_some_and(|cell| cell.trim().is_empty()) {
        cells.pop();
    }
    if cells.is_empty() {
        cells.push(String::new());
    }
    cells
}

/// Escape text for XML character data.
pub fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Escape text for an XML attribute value (double-quoted).
pub fn escape_attr(text: &str) -> String {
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

/// The child elements of `element` with the local name `name`, in document
/// order.
pub fn element_children<'a>(element: &'a Element, name: &str) -> Vec<&'a Element> {
    element
        .children
        .iter()
        .filter(|child| child.local_name() == name)
        .collect()
}

/// The first child element of `element` with the local name `name`.
pub fn element_child<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
    element
        .children
        .iter()
        .find(|child| child.local_name() == name)
}

/// The first element with the local name `name` anywhere under `element`,
/// depth first.
pub fn element_find<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
    if element.local_name() == name {
        return Some(element);
    }
    for child in &element.children {
        if let Some(found) = element_find(child, name) {
            return Some(found);
        }
    }
    None
}

/// Every element with the local name `name` under `element`, depth first.
pub fn element_find_all<'a>(element: &'a Element, name: &str, out: &mut Vec<&'a Element>) {
    if element.local_name() == name {
        out.push(element);
    }
    for child in &element.children {
        element_find_all(child, name, out);
    }
}

/// The concatenated text of an element and all its descendants.
pub fn element_text_content(element: &Element) -> String {
    let mut out = String::new();
    collect_element_text(element, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_element_text(element: &Element, out: &mut String) {
    for node in &element.nodes {
        match node {
            XmlNode::Text(text) => out.push_str(text),
            XmlNode::Element(child) => {
                if !out.is_empty() && !out.chars().last().is_some_and(char::is_whitespace) {
                    out.push(' ');
                }
                collect_element_text(child, out);
                if !out.chars().last().is_some_and(char::is_whitespace) {
                    out.push(' ');
                }
            }
        }
    }
}

/// Convert the mixed content of an XML element to native Selagraph inline
/// syntax (Extension 2, *Document surfaces*): common inline elements map to
/// their native constructs and every other element keeps its text.
pub fn xml_element_inline(element: &Element) -> String {
    let mut out = String::new();
    for node in &element.nodes {
        match node {
            XmlNode::Text(text) => out.push_str(&inline::escape_sel_inline(text)),
            XmlNode::Element(child) => out.push_str(&xml_inline_element(child)),
        }
    }
    out
}

fn xml_inline_element(element: &Element) -> String {
    let name = element.local_name();
    let inner = || xml_element_inline(element);
    let text = || element_text_content(element);
    match name {
        "italic" | "i" | "emphasis" => {
            let content = inner();
            if content.trim().is_empty() {
                String::new()
            } else {
                format!("_{}_", content.trim())
            }
        }
        "bold" | "b" | "strong" => {
            let content = inner();
            if content.trim().is_empty() {
                String::new()
            } else {
                format!("**{}**", content.trim())
            }
        }
        "monospace" | "code" | "codeph" | "tt" | "literal" => {
            let content = text();
            if content.is_empty() {
                String::new()
            } else {
                format!("`{content}`")
            }
        }
        "xref" => {
            let target = element
                .attribute("rid")
                .or_else(|| element.attribute("href"))
                .or_else(|| element.attribute("internalRefId"))
                .or_else(|| element.attribute("target"))
                .unwrap_or("");
            if target.is_empty() {
                inner()
            } else {
                inline::render_xref(&inline::Xref {
                    target: target.trim_start_matches('#').to_string(),
                    slot: None,
                    locality: None,
                    style: None,
                })
            }
        }
        "ext-link" | "link" => {
            let href = element
                .attribute("xlink:href")
                .or_else(|| element.attribute("href"))
                .unwrap_or("");
            let content = inner();
            let label = if content.trim().is_empty() {
                href.to_string()
            } else {
                content.trim().to_string()
            };
            format!(
                "{{ type: link, target: {} | {} }}",
                inline::quote_sel_string(href),
                label
            )
        }
        "fn" | "footnote" => {
            let content = inner();
            let content = content.trim().to_string();
            format!("{{ type: footnote | {content} }}")
        }
        "inline-formula" | "formula" => {
            let formula = element
                .children
                .iter()
                .find(|child| matches!(child.local_name(), "tex-math" | "math"))
                .map(element_text_content)
                .filter(|text| !text.is_empty())
                .unwrap_or_else(text);
            format!(
                "{{ type: math.formula, surface: asciimath | {} }}",
                inline::escape_sel_inline(&formula)
            )
        }
        "inline-graphic" | "image" => {
            let path = element
                .attribute("xlink:href")
                .or_else(|| element.attribute("href"))
                .unwrap_or("");
            let alt = element.attribute("alt").unwrap_or("");
            format!(
                "{{ type: image, path: {} , alt: {} }}",
                inline::quote_sel_string(path),
                inline::quote_sel_string(alt)
            )
        }
        "disp-quote" | "blockquote" => inner(),
        _ => inner(),
    }
}

/// The XML flavors the adapters write the native inline syntax into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmlFlavor {
    /// JATS 1.4.
    Jats,
    /// NISO STS.
    NisoSts,
    /// DITA 1.3/2.0 preview.
    Dita,
    /// S1000D Issue 6/7.
    S1000d,
    /// XLIFF 2.2.
    Xliff,
}

impl XmlFlavor {
    /// The surface name used in loss reasons.
    pub fn name(self) -> &'static str {
        match self {
            XmlFlavor::Jats => "JATS 1.4",
            XmlFlavor::NisoSts => "NISO STS",
            XmlFlavor::Dita => "DITA 1.3/2.0 preview",
            XmlFlavor::S1000d => "S1000D Issue 6/7",
            XmlFlavor::Xliff => "XLIFF 2.2",
        }
    }
}

/// Convert native Selagraph inline text to XML character data of one flavor,
/// recording every construct the flavor cannot carry as a loss at `path`.
pub fn sel_inline_to_xml(
    text: &str,
    flavor: XmlFlavor,
    path: &str,
    losses: &mut Vec<Loss>,
) -> String {
    let mut out = String::new();
    for span in inline::parse_spans(text) {
        match span {
            Span::Text(literal) => {
                out.push_str(&sel_literal_to_xml(&literal, flavor, path, losses));
            }
            Span::Interpolation(inner) => {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: format!(
                        "the interpolation `{{{}}}` has no {} representation; it is kept as text",
                        inner.trim(),
                        flavor.name()
                    ),
                });
                out.push_str(&escape_text(&format!("{{{inner}}}")));
            }
            Span::Xref(xref) => {
                out.push_str(&xref_to_xml(&xref, flavor, path, losses));
            }
            Span::Construct(construct) => {
                out.push_str(&construct_to_xml(&construct, flavor, path, losses));
            }
        }
    }
    out
}

fn xref_to_xml(
    xref: &inline::Xref,
    flavor: XmlFlavor,
    path: &str,
    losses: &mut Vec<Loss>,
) -> String {
    let target = escape_attr(&xref.target);
    match flavor {
        XmlFlavor::Jats | XmlFlavor::NisoSts => format!(
            "<xref ref-type=\"sec\" rid=\"{target}\">{}</xref>",
            escape_text(&xref.target)
        ),
        XmlFlavor::Dita => format!(
            "<xref href=\"#{target}\">{}</xref>",
            escape_text(&xref.target)
        ),
        XmlFlavor::S1000d => {
            if xref.slot.is_some() || xref.locality.is_some() || xref.style.is_some() {
                losses.push(Loss {
                    path: path.to_string(),
                    reason:
                        "the cross-reference arguments are not carried by an S1000D internalRef"
                            .to_string(),
                });
            }
            format!("<internalRef internalRefId=\"{target}\"/>")
        }
        XmlFlavor::Xliff => {
            losses.push(Loss {
                path: path.to_string(),
                reason: "a cross-reference is flattened to its target text in XLIFF 2.2"
                    .to_string(),
            });
            escape_text(&xref.target)
        }
    }
}

fn construct_to_xml(
    construct: &Construct,
    flavor: XmlFlavor,
    path: &str,
    losses: &mut Vec<Loss>,
) -> String {
    let content = construct.content.as_deref().unwrap_or("");
    match construct.type_value.as_str() {
        "footnote" => {
            let body = sel_inline_to_xml(content, flavor, path, losses);
            match flavor {
                XmlFlavor::Jats | XmlFlavor::NisoSts => format!("<fn><p>{body}</p></fn>"),
                XmlFlavor::Dita => format!("<fn>{body}</fn>"),
                XmlFlavor::S1000d => format!("<footnote><para>{body}</para></footnote>"),
                XmlFlavor::Xliff => {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: "a footnote is flattened to its text in XLIFF 2.2".to_string(),
                    });
                    body
                }
            }
        }
        "link" => {
            let target = construct.slot("target").unwrap_or("");
            let label = if content.trim().is_empty() {
                target
            } else {
                content
            };
            let label = sel_inline_to_xml(label, flavor, path, losses);
            match flavor {
                XmlFlavor::Jats | XmlFlavor::NisoSts => format!(
                    "<ext-link ext-link-type=\"uri\" xlink:href=\"{}\">{label}</ext-link>",
                    escape_attr(target)
                ),
                XmlFlavor::Dita => format!(
                    "<xref href=\"{}\" format=\"html\" scope=\"external\">{label}</xref>",
                    escape_attr(target)
                ),
                XmlFlavor::S1000d => {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: "an external link is flattened to its label in S1000D".to_string(),
                    });
                    label
                }
                XmlFlavor::Xliff => {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: "a link is flattened to its label in XLIFF 2.2".to_string(),
                    });
                    label
                }
            }
        }
        "citation" => {
            let target = construct
                .slot("target")
                .unwrap_or("")
                .trim_start_matches('#');
            let xref = inline::Xref {
                target: target.to_string(),
                slot: None,
                locality: None,
                style: None,
            };
            xref_to_xml(&xref, flavor, path, losses)
        }
        "math.formula" => {
            let formula = inline::unescape_sel(content);
            match flavor {
                XmlFlavor::Jats | XmlFlavor::NisoSts => format!(
                    "<inline-formula><tex-math>{}</tex-math></inline-formula>",
                    escape_text(&formula)
                ),
                XmlFlavor::Dita => format!(
                    "<ph outputclass=\"formula\">{}</ph>",
                    escape_text(&formula)
                ),
                XmlFlavor::S1000d => format!(
                    "<internalRef internalRefId=\"formula\"/><emphasis emphasisType=\"em01\">{}</emphasis>",
                    escape_text(&formula)
                ),
                XmlFlavor::Xliff => {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: "a formula is flattened to its text in XLIFF 2.2".to_string(),
                    });
                    escape_text(&formula)
                }
            }
        }
        "image" => {
            let image_path = construct.slot("path").unwrap_or("");
            let alt = construct.slot("alt").unwrap_or("");
            match flavor {
                XmlFlavor::Jats | XmlFlavor::NisoSts => format!(
                    "<inline-graphic xlink:href=\"{}\" alt=\"{}\"/>",
                    escape_attr(image_path),
                    escape_attr(alt)
                ),
                XmlFlavor::Dita => {
                    format!(
                        "<image href=\"{}\" alt=\"{}\"/>",
                        escape_attr(image_path),
                        escape_attr(alt)
                    )
                }
                _ => {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: format!(
                            "an inline image is flattened to its alternative text in {}",
                            flavor.name()
                        ),
                    });
                    escape_text(alt)
                }
            }
        }
        other => {
            losses.push(Loss {
                path: path.to_string(),
                reason: format!(
                    "the inline construct `{other}` has no {} representation; it is kept as text",
                    flavor.name()
                ),
            });
            let fallback = if content.trim().is_empty() {
                inline::render_construct(construct)
            } else {
                content.to_string()
            };
            escape_text(&inline::unescape_sel(&fallback))
        }
    }
}

/// Convert shared inline shorthand in a literal run (`**strong**`, `_emphasis_`,
/// code spans) to the flavor's inline elements.
fn sel_literal_to_xml(text: &str, flavor: XmlFlavor, path: &str, losses: &mut Vec<Loss>) -> String {
    if flavor == XmlFlavor::Xliff {
        if contains_shorthand(text) {
            losses.push(Loss {
                path: path.to_string(),
                reason: "inline formatting shorthand is flattened to plain text in XLIFF 2.2"
                    .to_string(),
            });
        }
        return escape_text(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        if chars[index] == '`' {
            if let Some(end) = chars[index + 1..].iter().position(|c| *c == '`') {
                let end = index + 1 + end;
                let content: String = chars[index + 1..end].iter().collect();
                let tag = match flavor {
                    XmlFlavor::Jats | XmlFlavor::NisoSts => "monospace",
                    XmlFlavor::Dita => "codeph",
                    XmlFlavor::S1000d => "verbatim",
                    XmlFlavor::Xliff => unreachable!("handled above"),
                };
                out.push_str(&format!("<{tag}>{}</{tag}>", escape_text(&content)));
                index = end + 1;
                continue;
            }
        }
        if chars[index] == '*' && chars.get(index + 1) == Some(&'*') {
            if let Some(end) = find_pair(&chars, index + 2, "**") {
                let content: String = chars[index + 2..end].iter().collect();
                let (open, close) = match flavor {
                    XmlFlavor::Jats | XmlFlavor::NisoSts => ("<bold>", "</bold>"),
                    XmlFlavor::Dita => ("<b>", "</b>"),
                    XmlFlavor::S1000d => ("<emphasis emphasisType=\"bold\">", "</emphasis>"),
                    XmlFlavor::Xliff => unreachable!("handled above"),
                };
                out.push_str(open);
                out.push_str(&escape_text(&content));
                out.push_str(close);
                index = end + 2;
                continue;
            }
        }
        if chars[index] == '_' {
            if let Some(end) = find_pair(&chars, index + 1, "_") {
                let content: String = chars[index + 1..end].iter().collect();
                if !content.is_empty() && !content.starts_with(' ') && !content.ends_with(' ') {
                    let (open, close) = match flavor {
                        XmlFlavor::Jats | XmlFlavor::NisoSts => ("<italic>", "</italic>"),
                        XmlFlavor::Dita => ("<i>", "</i>"),
                        XmlFlavor::S1000d => ("<emphasis>", "</emphasis>"),
                        XmlFlavor::Xliff => unreachable!("handled above"),
                    };
                    out.push_str(open);
                    out.push_str(&escape_text(&content));
                    out.push_str(close);
                    index = end + 1;
                    continue;
                }
            }
        }
        let mut buffer = String::new();
        while index < chars.len() {
            if matches!(chars[index], '`' | '*' | '_') {
                break;
            }
            buffer.push(chars[index]);
            index += 1;
        }
        if !buffer.is_empty() {
            out.push_str(&escape_text(&buffer));
        } else {
            out.push_str(&escape_text(&chars[index].to_string()));
            index += 1;
        }
    }
    out
}

fn contains_shorthand(text: &str) -> bool {
    text.contains("**") || text.contains('`') || text.contains('_')
}

fn find_pair(chars: &[char], start: usize, needle: &str) -> Option<usize> {
    let needle_chars: Vec<char> = needle.chars().collect();
    let width = needle_chars.len();
    let mut index = start;
    while index + width <= chars.len() {
        if chars[index] == '\\' {
            index += 2;
            continue;
        }
        if chars[index..index + width] == needle_chars[..] {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Convert native inline content to plain text, recording a loss for every
/// construct or interpolation the surface cannot carry.
pub fn sel_inline_to_plain(
    text: &str,
    surface: &str,
    path: &str,
    losses: &mut Vec<Loss>,
) -> String {
    let mut out = String::new();
    for span in inline::parse_spans(text) {
        match span {
            Span::Text(literal) => out.push_str(&literal),
            Span::Interpolation(inner) => {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: format!(
                        "the interpolation `{{{}}}` has no {surface} representation; it is kept as text",
                        inner.trim()
                    ),
                });
                out.push_str(&format!("{{{inner}}}"));
            }
            Span::Xref(xref) => {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: format!(
                        "the cross-reference `#{target}` has no {surface} representation; it is flattened to text",
                        target = xref.target
                    ),
                });
                out.push_str(&xref.target);
            }
            Span::Construct(construct) => match construct.type_value.as_str() {
                "link" => {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: format!(
                            "the inline link has no {surface} representation; it is flattened to its label"
                        ),
                    });
                    let label = construct
                        .content
                        .as_deref()
                        .filter(|text| !text.trim().is_empty())
                        .unwrap_or_else(|| construct.slot("target").unwrap_or(""));
                    out.push_str(&inline::unescape_sel(label));
                }
                other => {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: format!(
                            "the inline construct `{other}` has no {surface} representation; it is flattened to text"
                        ),
                    });
                    if let Some(content) = &construct.content {
                        out.push_str(&inline::unescape_sel(content));
                    }
                }
            },
        }
    }
    out
}

/// Convert an XML element name to a lower-case XML-safe name (`xlink:href` →
/// `xlink-href` not needed; attributes keep their names).
pub fn is_xml_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

/// Check the root element of an XML standard document: its local name and,
/// where the document declares a namespace, that the namespace matches one of
/// the accepted fragments. Returns an error message on mismatch.
pub fn check_xml_root(
    root: &Element,
    surface: &str,
    expected_local: &[&str],
    namespace_fragments: &[&str],
) -> Result<(), String> {
    let local = root.local_name();
    if !expected_local.contains(&local) {
        return Err(format!(
            "the root element is `<{}>`, expected {}",
            local,
            expected_local
                .iter()
                .map(|name| format!("`<{name}>`"))
                .collect::<Vec<_>>()
                .join(" or ")
        ));
    }
    if let Some(namespace) = root.attribute("xmlns") {
        let namespace = namespace.to_ascii_lowercase();
        if !namespace_fragments.is_empty()
            && !namespace_fragments
                .iter()
                .any(|fragment| namespace.contains(fragment))
        {
            return Err(format!(
                "the namespace `{}` is not a {surface} namespace",
                root.attribute("xmlns").unwrap_or_default()
            ));
        }
    }
    Ok(())
}

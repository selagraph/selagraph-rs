//! Inline syntax translation between the Selagraph syntax and the surfaces
//! (Selagraph Extension 2, *Document surfaces*; Core I, *Inline constructs*).
//!
//! A Selagraph document's content text carries its inline constructs in the
//! native syntax (`{ type: footnote | … }`, `{ xref(#id) }`, the shared
//! shorthand `**strong**`, `_emphasis_`, `` `code` ``). The surfaces carry
//! their own inline forms (Markdown links, footnotes and emphasis; AsciiDoc
//! cross-references, footnotes and roles). This module reads the native
//! inline syntax into [`Span`]s and translates between the surfaces and the
//! native syntax, reporting the constructs a surface cannot carry as
//! [`crate::projections::Loss`]es.

/// One span of Selagraph inline content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    /// Literal text, with the native escapes (`\{`, `\\`, …) resolved.
    Text(String),
    /// An inline construct: `{ type: footnote | … }`.
    Construct(Construct),
    /// A cross-reference: `{ xref(#id) }`.
    Xref(Xref),
    /// Any other brace span: an interpolation `{ expr }`, kept as written.
    Interpolation(String),
}

/// An inline construct: its type, its slots and its content after the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Construct {
    /// The type value of the construct.
    pub type_value: String,
    /// The slots of the head, in declaration order, unquoted.
    pub slots: Vec<(String, String)>,
    /// The content after the bar, as native inline text, where there is one.
    pub content: Option<String>,
}

impl Construct {
    /// A construct of a type with content and no slots.
    pub fn with_content(type_value: impl Into<String>, content: impl Into<String>) -> Self {
        Construct {
            type_value: type_value.into(),
            slots: Vec::new(),
            content: Some(content.into()),
        }
    }

    /// The value of a slot, where the construct declares it.
    pub fn slot(&self, name: &str) -> Option<&str> {
        self.slots
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A cross-reference: the target identifier and its optional arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Xref {
    /// The identifier the reference names.
    pub target: String,
    /// The slot of the target (`#id.slot`), where the reference names one.
    pub slot: Option<String>,
    /// The locality argument (`locality: "table 1"`).
    pub locality: Option<String>,
    /// The style argument (`style: short`).
    pub style: Option<String>,
}

/// Parse native Selagraph inline content into its spans.
pub fn parse_spans(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans: Vec<Span> = Vec::new();
    let mut literal = String::new();
    let mut index = 0usize;
    while index < chars.len() {
        match chars[index] {
            '\\' if index + 1 < chars.len() => {
                literal.push(chars[index + 1]);
                index += 2;
            }
            '{' => match matching_brace(&chars, index) {
                Some(end) => {
                    let inner: String = chars[index + 1..end].iter().collect();
                    let trimmed = inner.trim();
                    let span = if trimmed.starts_with("type:")
                        || trimmed
                            .strip_prefix("type")
                            .is_some_and(|rest| rest.trim_start().starts_with(':'))
                    {
                        parse_construct(trimmed).map(Span::Construct)
                    } else if let Some(xref) = parse_xref(trimmed) {
                        Some(Span::Xref(xref))
                    } else if trimmed.is_empty() {
                        None
                    } else {
                        Some(Span::Interpolation(inner.clone()))
                    };
                    match span {
                        Some(span) => {
                            flush_text(&mut literal, &mut spans);
                            spans.push(span);
                        }
                        None => literal.push_str(&chars[index..=end].iter().collect::<String>()),
                    }
                    index = end + 1;
                }
                None => {
                    literal.push('{');
                    index += 1;
                }
            },
            other => {
                literal.push(other);
                index += 1;
            }
        }
    }
    flush_text(&mut literal, &mut spans);
    spans
}

fn flush_text(literal: &mut String, spans: &mut Vec<Span>) {
    if !literal.is_empty() {
        spans.push(Span::Text(std::mem::take(literal)));
    }
}

/// Find the closing brace of the span opened at `start`, honouring nesting,
/// quotes and escapes.
pub(crate) fn matching_brace(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for (offset, character) in chars[start..].iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '{' if !in_quotes => depth += 1,
            '}' if !in_quotes => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(start + offset);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_construct(inner: &str) -> Option<Construct> {
    let (head, content) = split_bar(inner);
    let pairs = declaration_pairs(head);
    let mut type_value = None;
    let mut slots = Vec::new();
    for (key, value) in pairs {
        if key == "type" {
            type_value = Some(value);
        } else {
            slots.push((key, value));
        }
    }
    let type_value = type_value?;
    if type_value.is_empty() {
        return None;
    }
    Some(Construct {
        type_value,
        slots,
        content: content.map(|text| text.trim().to_string()),
    })
}

fn parse_xref(inner: &str) -> Option<Xref> {
    let rest = inner.strip_prefix("xref(")?.strip_suffix(')')?;
    let arguments = split_commas(rest);
    let (first, others) = arguments.split_first()?;
    let first = first.trim();
    let reference = first.strip_prefix('#')?;
    let (target, slot) = match reference.split_once('.') {
        Some((target, slot)) => (target.to_string(), Some(slot.to_string())),
        None => (reference.to_string(), None),
    };
    let mut xref = Xref {
        target,
        slot,
        locality: None,
        style: None,
    };
    for argument in others {
        if let Some((key, value)) = argument.split_once(':') {
            let value = unquote(value.trim());
            match key.trim() {
                "locality" => xref.locality = Some(value.to_string()),
                "style" => xref.style = Some(value.to_string()),
                "slot" => xref.slot = Some(value.to_string()),
                _ => {}
            }
        }
    }
    Some(xref)
}

/// Split at the first top-level bar, leaving `|>` (a pipeline) alone.
fn split_bar(text: &str) -> (&str, Option<&str>) {
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '{' if !in_quotes => depth += 1,
            '}' if !in_quotes => depth = depth.saturating_sub(1),
            '|' if !in_quotes && depth == 0 => {
                if text[index..].starts_with("|>") {
                    continue;
                }
                return (&text[..index], Some(&text[index + 1..]));
            }
            _ => {}
        }
    }
    (text, None)
}

/// Split `key: value, key: value` on top-level commas.
fn declaration_pairs(head: &str) -> Vec<(String, String)> {
    split_commas(head)
        .into_iter()
        .filter_map(|part| {
            let (key, value) = part.split_once(':')?;
            Some((key.trim().to_string(), unquote(value.trim()).to_string()))
        })
        .collect()
}

fn split_commas(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut escaped = false;
    let mut current = String::new();
    for character in text.chars() {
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
            '{' | '[' | '(' if !in_quotes => {
                depth += 1;
                current.push(character);
            }
            '}' | ']' | ')' if !in_quotes => {
                depth = depth.saturating_sub(1);
                current.push(character);
            }
            ',' if !in_quotes && depth == 0 => {
                parts.push(std::mem::take(&mut current));
            }
            other => current.push(other),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

fn unquote(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .unwrap_or(text)
}

/// Quote a string value for the native inline syntax when it needs quoting.
pub fn quote_sel_value(value: &str) -> String {
    if value.starts_with('#') {
        return value.to_string();
    }
    if !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !matches!(value, "true" | "false" | "nil")
        && value.parse::<f64>().is_err()
    {
        return value.to_string();
    }
    quote_sel_string(value)
}

/// Quote a string as a native Selagraph string literal.
pub fn quote_sel_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Render a construct in the canonical native inline form.
pub fn render_construct(construct: &Construct) -> String {
    let mut head = format!("type: {}", construct.type_value);
    for (key, value) in &construct.slots {
        head.push_str(&format!(", {key}: {}", quote_sel_value(value)));
    }
    match &construct.content {
        None => format!("{{ {head} }}"),
        Some(content) if content.is_empty() => format!("{{ {head} | }}"),
        Some(content) => format!("{{ {head} | {content} }}"),
    }
}

/// Render a cross-reference in the canonical native inline form.
pub fn render_xref(xref: &Xref) -> String {
    let mut out = format!(
        "xref(#{}{}",
        xref.target,
        match &xref.slot {
            Some(slot) => format!(".{slot}"),
            None => String::new(),
        }
    );
    if let Some(locality) = &xref.locality {
        out.push_str(&format!(", locality: {}", quote_sel_string(locality)));
    }
    if let Some(style) = &xref.style {
        out.push_str(&format!(", style: {}", quote_sel_value(style)));
    }
    out.push(')');
    format!("{{ {out} }}")
}

/// Escape a literal text run for the native syntax: `\` and braces.
pub fn escape_sel_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            other => out.push(other),
        }
    }
    out
}

/// Escape a literal text run placed inside a code fence: braces must not open
/// an interpolation when the document is evaluated.
pub fn escape_sel_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            other => out.push(other),
        }
    }
    out
}

/// Resolve the native escapes of a text run (`\{` → `{`, `\\` → `\`).
pub fn unescape_sel(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        if character == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
                continue;
            }
        }
        out.push(character);
    }
    out
}

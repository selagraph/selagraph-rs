//! Shared output forms of the command line.
//!
//! The commands and the MCP server emit the same JSON shapes: a diagnostic as
//! `{file, code, path, slot, value, message, span}` ([`diagnostic_json`]), a
//! model value as JSON ([`value_json`]), and a REPL result as text
//! ([`render_result`]). The span is `{start, end, line, column}` from the
//! diagnostic's source span; a diagnostic without one falls back to the line
//! and column its message names (`line 3: …`, `line 3, column 4: …`), and is
//! `null` where the message names none.

use selagraph::core::{Diagnostic, Value};

/// The JSON form of an engine value.
///
/// Text is a string, a number a JSON number (a non-finite number is `null`), a
/// quantity its rendered text, a localized value an object of locale to text,
/// a list an array, a map an object, a reference `#id`, an expression
/// `= expression`, and a node `{type, id, locale, slots, content}` with `id`
/// and `locale` present where the node carries them.
pub fn value_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Text(text) => serde_json::Value::String(text.clone()),
        Value::Number(number) => serde_json::Number::from_f64(*number)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        Value::Quantity(quantity) => serde_json::Value::String(quantity.render()),
        Value::Boolean(boolean) => serde_json::Value::Bool(*boolean),
        Value::Nil => serde_json::Value::Null,
        Value::Localized(map) => serde_json::Value::Object(
            map.iter()
                .map(|(locale, text)| (locale.clone(), serde_json::Value::String(text.clone())))
                .collect(),
        ),
        Value::List(items) => serde_json::Value::Array(items.iter().map(value_json).collect()),
        Value::Map(map) => serde_json::Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), value_json(item)))
                .collect(),
        ),
        Value::Reference(id) => serde_json::Value::String(format!("#{id}")),
        Value::Expression(text) => serde_json::Value::String(format!("= {text}")),
        Value::Temporal(temporal) => serde_json::Value::String(temporal.render()),
        Value::Interval(interval) => serde_json::Value::String(interval.render()),
        Value::Version(version) => serde_json::Value::String(version.render()),
        Value::Formula(formula) => serde_json::Value::String(formula.render()),
        Value::Node(node) => {
            let mut object = serde_json::Map::new();
            object.insert(
                "type".to_string(),
                serde_json::Value::String(node.type_value.clone()),
            );
            if let Some(id) = &node.id {
                object.insert("id".to_string(), serde_json::Value::String(id.clone()));
            }
            if let Some(locale) = &node.locale {
                object.insert(
                    "locale".to_string(),
                    serde_json::Value::String(locale.clone()),
                );
            }
            object.insert(
                "slots".to_string(),
                serde_json::Value::Object(
                    node.slots
                        .iter()
                        .map(|(key, item)| (key.clone(), value_json(item)))
                        .collect(),
                ),
            );
            object.insert(
                "content".to_string(),
                serde_json::Value::Array(node.content.iter().map(value_json).collect()),
            );
            serde_json::Value::Object(object)
        }
    }
}

/// The line and column a diagnostic message names, where it names one.
///
/// The message forms `line 3: …` and `line 3, column 4: …` yield
/// `{"line": 3}` and `{"line": 3, "column": 4}`; a message naming no line
/// yields `None`.
pub fn diagnostic_span(message: &str) -> Option<serde_json::Value> {
    let rest = message.strip_prefix("line ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let line: u64 = digits.parse().ok()?;
    let after = &rest[digits.len()..];
    let column = after
        .strip_prefix(", column ")
        .map(|rest| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .filter(|digits| !digits.is_empty())
        .and_then(|digits| digits.parse::<u64>().ok());
    let mut span = serde_json::Map::new();
    span.insert("line".to_string(), serde_json::json!(line));
    if let Some(column) = column {
        span.insert("column".to_string(), serde_json::json!(column));
    }
    Some(serde_json::Value::Object(span))
}

/// The JSON object of a source span: `{start, end, line, column}`, the byte
/// offsets and the one-based line and character column of the start.
pub fn span_json(span: &selagraph::core::Span) -> serde_json::Value {
    serde_json::json!({
        "start": span.start,
        "end": span.end,
        "line": span.line,
        "column": span.column,
    })
}

/// The JSON object of one diagnostic: `{file, code, path, slot, value,
/// message, span}`, every key present (a missing field is `null`). The span
/// is the diagnostic's source span, or the line and column its message names
/// where it carries none.
pub fn diagnostic_json(file: &str, diagnostic: &Diagnostic) -> serde_json::Value {
    let span = match diagnostic.span {
        Some(span) => span_json(&span),
        None => diagnostic_span(&diagnostic.message).unwrap_or(serde_json::Value::Null),
    };
    serde_json::json!({
        "file": file,
        "code": diagnostic.code,
        "path": diagnostic.path,
        "slot": diagnostic.slot,
        "value": diagnostic.value,
        "message": diagnostic.message,
        "span": span,
    })
}

/// Render the value of a REPL expression for display: text as written,
/// numbers, quantities and booleans in their canonical text, `nil` as `nil`,
/// and every compound value as pretty JSON.
pub fn render_result(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Number(_) | Value::Quantity(_) | Value::Boolean(_) => {
            selagraph::eval::render_value(value)
        }
        Value::Nil => "nil".to_string(),
        other => serde_json::to_string_pretty(&value_json(other))
            .unwrap_or_else(|_| selagraph::eval::render_value(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diagnostic_span_reads_the_line_and_column_of_a_message() {
        assert_eq!(
            diagnostic_span("line 3: a brace block is opened and not closed"),
            Some(serde_json::json!({"line": 3}))
        );
        assert_eq!(
            diagnostic_span("line 3, column 4: a brace span is neither"),
            Some(serde_json::json!({"line": 3, "column": 4}))
        );
        assert_eq!(diagnostic_span("no line named"), None);
    }

    #[test]
    fn a_diagnostic_object_carries_every_key() {
        let diagnostic = Diagnostic {
            code: "SG-Lex-002".to_string(),
            path: "document".to_string(),
            slot: None,
            value: None,
            message: "line 1: a brace block is opened and not closed".to_string(),
            span: None,
        };
        let json = diagnostic_json("a.sel", &diagnostic);
        assert_eq!(json["file"], "a.sel");
        assert_eq!(json["code"], "SG-Lex-002");
        assert_eq!(json["path"], "document");
        assert!(json.get("slot").is_some_and(serde_json::Value::is_null));
        assert!(json.get("value").is_some_and(serde_json::Value::is_null));
        assert_eq!(json["span"], serde_json::json!({"line": 1}));
    }

    #[test]
    fn a_diagnostic_span_is_the_source_span() {
        let diagnostic = Diagnostic {
            code: "SG-Lex-002".to_string(),
            path: String::new(),
            slot: None,
            value: None,
            message: "a brace block is opened and not closed".to_string(),
            span: Some(selagraph::core::Span::new(4, 5, 2, 1)),
        };
        let json = diagnostic_json("a.sel", &diagnostic);
        assert_eq!(
            json["span"],
            serde_json::json!({"start": 4, "end": 5, "line": 2, "column": 1})
        );
    }

    #[test]
    fn a_value_projects_to_json() {
        let node = selagraph::core::Node::new("demo.section");
        assert_eq!(
            value_json(&Value::Quantity(selagraph::core::Quantity::new(2.5, "µg"))),
            serde_json::json!("2.5 µg")
        );
        assert_eq!(
            value_json(&Value::Reference("scope".to_string())),
            serde_json::json!("#scope")
        );
        assert_eq!(
            value_json(&Value::Node(Box::new(node)))["type"],
            "demo.section"
        );
    }

    #[test]
    fn a_result_renders_text_and_numbers_without_quotes() {
        assert_eq!(render_result(&Value::Text("hi".to_string())), "hi");
        assert_eq!(render_result(&Value::Number(2.0)), "2");
        assert_eq!(render_result(&Value::Nil), "nil");
        assert_eq!(render_result(&Value::Boolean(true)), "true");
    }
}

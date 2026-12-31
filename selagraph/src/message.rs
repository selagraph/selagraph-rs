//! Message formatting (Extension 6, *Message formatting*).
//!
//! A localized value or a slot value may be a *message*: a value that varies
//! with the locale of the node and with a count (`plural`) or a selection key
//! (`select`). The message is written as the slot text:
//!
//! ```text
//! title: {
//!   en: message(plural(1) { one: "1 clause", other: "{n} clauses" })
//!   fr: message(plural(1) { one: "1 article", other: "{n} articles" })
//! }
//! obligation: message(select(obligation) { normative: "shall", recommended: "should" })
//! ```
//!
//! [`parse`] reads a message expression into its [`Message`] tree;
//! [`resolve`] selects the variant by the locale of the node — the CLDR
//! plural category of the count for `plural`, the selector key for `select` —
//! substitutes `{n}` with the count and returns the selected text as a
//! [`Value::Text`]. The evaluator calls [`resolve`] on every message of the
//! document's slots and content, so the evaluated graph carries the selected
//! text (Core II, *Evaluation*).
//!
//! A `plural` message without the `other` variant is reported as
//! `SG-Type-002` (a required slot is not filled), an unreadable message
//! expression as `SG-Lex-003` (a construct opened and not closed) or
//! `SG-Lex-001` (a construct the grammar does not recognise), and a selector
//! of the wrong type as `SG-Type-011`.

use std::collections::BTreeMap;

use crate::core::{Diagnostic, Span, Value};
use crate::eval::expr::{self, Context};

/// A message expression (Extension 6, *Message formatting*).
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// A literal text variant.
    Text(String),
    /// `plural(<selector>) { … }`: a variant selected by the CLDR plural
    /// category of the count in the locale of the node.
    Plural {
        /// The expression that yields the count.
        selector: String,
        /// The variants by CLDR category (`zero`, `one`, `two`, `few`, `many`,
        /// `other`); `other` is required.
        variants: BTreeMap<String, Message>,
    },
    /// `select(<selector>) { … }`: a variant selected by the selector key.
    Select {
        /// The expression that yields the selector key.
        selector: String,
        /// The variants by key; `other` is the fallback.
        variants: BTreeMap<String, Message>,
    },
}

/// Whether a text is a message expression: `message(…)` (Extension 6,
/// *Message formatting*).
pub fn is_message(text: &str) -> bool {
    let trimmed = text.trim_start();
    let Some(rest) = trimmed.strip_prefix("message") else {
        return false;
    };
    rest.trim_start().starts_with('(')
}

/// Parse a message expression into its tree.
///
/// A message is `message(plural(<expr>) { <category>: <variant>, … })` or
/// `message(select(<expr>) { <key>: <variant>, … })`; a variant is a quoted
/// text, a bare text, or a nested message. A `plural` message without the
/// `other` variant is reported as `SG-Type-002` with the slot `other`; an
/// unterminated construct is `SG-Lex-003`, any other malformed form
/// `SG-Lex-001`.
pub fn parse(text: &str) -> Result<Message, Diagnostic> {
    let mut parser = Parser::new(text);
    let message = parser.parse_message()?;
    parser.skip_whitespace();
    if !parser.at_end() {
        return Err(parser.error("SG-Lex-001", "unexpected text after the message expression"));
    }
    Ok(message)
}

/// Resolve a value in `locale` over `context`: a message expression selects
/// its variant and yields the selected text as [`Value::Text`]; a localized
/// value carrying a message selects its locale entry (through the fallback
/// chain: the exact tag, its primary language, `en`, then any declared
/// entry); a list or map resolves its entries; every other value is
/// unchanged.
///
/// The selector of a `plural` or `select` is an expression over the node in
/// scope: a literal (`1`, `"normative"`) or a slot name (`obligation`).
pub fn resolve(value: &Value, locale: &str, context: &Context<'_>) -> Result<Value, Diagnostic> {
    match value {
        Value::Text(text) => {
            if !is_message(text) {
                return Ok(value.clone());
            }
            let message = parse_located(text, context)?;
            let resolved = message.resolve(locale, context, None)?;
            Ok(Value::Text(resolved))
        }
        Value::Localized(map) => {
            if !map.values().any(|text| is_message(text)) {
                return Ok(value.clone());
            }
            let mut parsed = BTreeMap::new();
            for (tag, text) in map {
                if is_message(text) {
                    parsed.insert(tag.as_str(), parse_located(text, context)?);
                }
            }
            let Some((tag, text)) = select_locale(map, locale) else {
                return Ok(value.clone());
            };
            match parsed.get(tag) {
                Some(message) => {
                    let resolved = message.resolve(locale, context, None)?;
                    Ok(Value::Text(resolved))
                }
                None => Ok(Value::Text(text.to_string())),
            }
        }
        Value::List(items) => {
            let mut resolved = Vec::with_capacity(items.len());
            for item in items {
                resolved.push(resolve(item, locale, context)?);
            }
            Ok(Value::List(resolved))
        }
        Value::Map(map) => {
            let mut resolved = BTreeMap::new();
            for (key, item) in map {
                resolved.insert(key.clone(), resolve(item, locale, context)?);
            }
            Ok(Value::Map(resolved))
        }
        _ => Ok(value.clone()),
    }
}

/// The CLDR plural category of `number` in `locale`: `zero`, `one`, `two`,
/// `few`, `many` or `other`.
///
/// The language subtag selects the rules; English (`one` for 1, `other`
/// otherwise) is the fallback for a locale with no rule. French has `one`
/// for 0 and 1; Japanese, Chinese and the other languages with no plural
/// distinction have only `other`; Russian, Polish and Arabic carry the
/// `one`/`two`/`few`/`many` categories of their CLDR rules.
pub fn plural_category(locale: &str, number: f64) -> &'static str {
    let language = locale
        .split(['-', '_'])
        .next()
        .unwrap_or(locale)
        .to_ascii_lowercase();
    let n = number.abs();
    let integer = n.fract() == 0.0;
    let i = n.trunc();
    match language.as_str() {
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" | "lo" | "my" | "km" | "yue" => "other",
        "fr" => {
            if i == 0.0 || i == 1.0 {
                "one"
            } else if integer && i != 0.0 && i % 1_000_000.0 == 0.0 {
                "many"
            } else {
                "other"
            }
        }
        "ru" | "uk" | "be" => {
            if !integer {
                return "other";
            }
            let ten = i % 10.0;
            let hundred = i % 100.0;
            if ten == 1.0 && hundred != 11.0 {
                "one"
            } else if (2.0..=4.0).contains(&ten) && !(12.0..=14.0).contains(&hundred) {
                "few"
            } else if ten == 0.0 || (5.0..=9.0).contains(&ten) || (11.0..=14.0).contains(&hundred) {
                "many"
            } else {
                "other"
            }
        }
        "pl" => {
            if !integer {
                return "other";
            }
            let ten = i % 10.0;
            let hundred = i % 100.0;
            if i == 1.0 {
                "one"
            } else if (2.0..=4.0).contains(&ten) && !(12.0..=14.0).contains(&hundred) {
                "few"
            } else if ten == 0.0
                || ten == 1.0
                || (5.0..=9.0).contains(&ten)
                || (12.0..=14.0).contains(&hundred)
            {
                "many"
            } else {
                "other"
            }
        }
        "ar" => {
            if n == 0.0 {
                "zero"
            } else if n == 1.0 {
                "one"
            } else if n == 2.0 {
                "two"
            } else if integer && (3.0..=10.0).contains(&(i % 100.0)) {
                "few"
            } else if integer && (11.0..=99.0).contains(&(i % 100.0)) {
                "many"
            } else {
                "other"
            }
        }
        _ => {
            if n == 1.0 {
                "one"
            } else {
                "other"
            }
        }
    }
}

impl Message {
    /// Resolve the message in `locale` over `context`, carrying the count of
    /// an enclosing `plural` for the `{n}` substitution.
    fn resolve(
        &self,
        locale: &str,
        context: &Context<'_>,
        count: Option<f64>,
    ) -> Result<String, Diagnostic> {
        match self {
            Message::Text(text) => Ok(substitute_count(text, count)),
            Message::Plural { selector, variants } => {
                let number = evaluate_count(selector, context)?;
                let category = plural_category(locale, number);
                let variant = variants
                    .get(category)
                    .or_else(|| variants.get("other"))
                    .ok_or_else(|| missing_other(category))?;
                variant.resolve(locale, context, Some(number))
            }
            Message::Select { selector, variants } => {
                let key = evaluate_key(selector, context)?;
                let variant = variants
                    .get(&key)
                    .or_else(|| variants.get("other"))
                    .ok_or_else(|| missing_other(&key))?;
                variant.resolve(locale, context, count)
            }
        }
    }
}

fn missing_other(key: &str) -> Diagnostic {
    Diagnostic {
        constraint: Some("plural message: the `other` variant is required".to_string()),
        suggestion: Some("Add the `other` variant.".to_string()),
        code: "SG-Type-002".to_string(),
        path: String::new(),
        slot: Some("other".to_string()),
        value: Some(key.to_string()),
        message: format!("the message has no variant for `{key}` and no `other` variant"),
        span: None,
    }
}

/// Parse a message text, locating a diagnostic at the node in scope and
/// naming the message as its value.
fn parse_located(text: &str, context: &Context<'_>) -> Result<Message, Diagnostic> {
    parse(text).map_err(|mut diagnostic| {
        diagnostic.path = context.path.clone();
        if diagnostic.value.is_none() {
            diagnostic.value = Some(text.to_string());
        }
        diagnostic
    })
}

/// The entry of a localized value in `locale`, through the fallback chain:
/// the exact tag, its primary language, `en`, then any declared entry.
fn select_locale<'a>(
    map: &'a BTreeMap<String, String>,
    locale: &str,
) -> Option<(&'a str, &'a str)> {
    if let Some((key, value)) = map.get_key_value(locale) {
        return Some((key.as_str(), value.as_str()));
    }
    let language = locale.split('-').next().unwrap_or(locale);
    if let Some((key, value)) = map.get_key_value(language) {
        return Some((key.as_str(), value.as_str()));
    }
    if let Some((key, value)) = map.get_key_value("en") {
        return Some((key.as_str(), value.as_str()));
    }
    map.iter()
        .next()
        .map(|(key, value)| (key.as_str(), value.as_str()))
}

/// Evaluate the selector of a `plural` message to its count.
fn evaluate_count(selector: &str, context: &Context<'_>) -> Result<f64, Diagnostic> {
    let value = evaluate_selector(selector, context)?;
    match value {
        Value::Number(number) => Ok(number),
        Value::Text(text) => text.trim().parse::<f64>().map_err(|_| Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Type-011".to_string(),
            path: context.path.clone(),
            slot: None,
            value: Some(text),
            message: format!("the count of `plural({selector})` is not a number"),
            span: None,
        }),
        other => Err(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Type-011".to_string(),
            path: context.path.clone(),
            slot: None,
            value: Some(selector.to_string()),
            message: format!(
                "the count of `plural({selector})` is a number, not {}",
                expr::describe_value(&other)
            ),
            span: None,
        }),
    }
}

/// Evaluate the selector of a `select` message to its key.
fn evaluate_key(selector: &str, context: &Context<'_>) -> Result<String, Diagnostic> {
    let value = evaluate_selector(selector, context)?;
    match value {
        Value::Text(text) => Ok(text.trim().to_string()),
        Value::Number(number) => Ok(number_text(number)),
        Value::Boolean(flag) => Ok(flag.to_string()),
        other => Err(Diagnostic {
            constraint: None,
            suggestion: None,
            code: "SG-Type-011".to_string(),
            path: context.path.clone(),
            slot: None,
            value: Some(selector.to_string()),
            message: format!(
                "the selector of `select({selector})` is a key, not {}",
                expr::describe_value(&other)
            ),
            span: None,
        }),
    }
}

/// Evaluate a selector expression over the node in scope: a literal, a slot
/// name (`obligation`) or any other expression of the node.
fn evaluate_selector(selector: &str, context: &Context<'_>) -> Result<Value, Diagnostic> {
    let expression = expr::parse(selector).map_err(|mut diagnostic| {
        if diagnostic.path.is_empty() {
            diagnostic.path = context.path.clone();
        }
        diagnostic
    })?;
    expression.evaluate(context).map_err(|mut diagnostic| {
        if diagnostic.path.is_empty() {
            diagnostic.path = context.path.clone();
        }
        diagnostic
    })
}

/// Substitute `{n}` with the count of an enclosing plural, where there is
/// one.
fn substitute_count(text: &str, count: Option<f64>) -> String {
    match count {
        Some(number) => text.replace("{n}", &number_text(number)),
        None => text.to_string(),
    }
}

/// The locale-neutral text of a number: `1`, `5`, `1.5`.
fn number_text(number: f64) -> String {
    if number.is_finite() && number.fract() == 0.0 && number.abs() <= 9_007_199_254_740_992.0 {
        format!("{}", number as i64)
    } else {
        format!("{number}")
    }
}

/// The parser of a message expression.
struct Parser {
    text: String,
    chars: Vec<char>,
    position: usize,
}

impl Parser {
    fn new(text: &str) -> Self {
        Parser {
            text: text.to_string(),
            chars: text.chars().collect(),
            position: 0,
        }
    }

    fn at_end(&self) -> bool {
        self.position >= self.chars.len()
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.position).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let character = self.peek()?;
        self.position += 1;
        Some(character)
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(character) if character.is_whitespace()) {
            self.position += 1;
        }
    }

    fn error(&self, code: &str, message: impl Into<String>) -> Diagnostic {
        let start = self
            .text
            .char_indices()
            .nth(self.position)
            .map(|(index, _)| index)
            .unwrap_or(self.text.len());
        let end = self.text[start..]
            .chars()
            .next()
            .map(|character| start + character.len_utf8())
            .unwrap_or(start);
        Diagnostic {
            constraint: None,
            suggestion: None,
            code: code.to_string(),
            path: String::new(),
            slot: None,
            value: None,
            message: message.into(),
            span: Some(Span::from_offsets(&self.text, start, end)),
        }
    }

    /// `message(plural(…) { … })` or `message(select(…) { … })`.
    fn parse_message(&mut self) -> Result<Message, Diagnostic> {
        self.skip_whitespace();
        let keyword = self.parse_ident();
        if keyword != "message" {
            return Err(self.error(
                "SG-Lex-001",
                format!("expected `message(…)`, found `{keyword}`"),
            ));
        }
        self.skip_whitespace();
        if self.bump() != Some('(') {
            return Err(self.error("SG-Lex-003", "a message is opened with `(` and not closed"));
        }
        self.skip_whitespace();
        let operator = self.parse_ident();
        let is_plural = match operator.as_str() {
            "plural" => true,
            "select" => false,
            other => {
                return Err(self.error(
                    "SG-Lex-001",
                    format!("a message is `plural` or `select`, not `{other}`"),
                ))
            }
        };
        self.skip_whitespace();
        if self.bump() != Some('(') {
            return Err(self.error(
                "SG-Lex-003",
                format!("`{operator}` is opened with `(` and not closed"),
            ));
        }
        let selector = self.read_selector()?;
        if selector.is_empty() {
            return Err(self.error(
                "SG-Lex-001",
                format!("a `{operator}` message needs a selector"),
            ));
        }
        self.skip_whitespace();
        if self.bump() != Some('{') {
            return Err(self.error(
                "SG-Lex-003",
                format!("`{operator}` has no variant block `{{ … }}`"),
            ));
        }
        let variants = self.parse_variants(&operator)?;
        self.skip_whitespace();
        if self.bump() != Some(')') {
            return Err(self.error("SG-Lex-003", "a message is opened and not closed"));
        }
        if is_plural && !variants.contains_key("other") {
            return Err(Diagnostic {
                constraint: Some("plural message: the `other` variant is required".to_string()),
                suggestion: Some("Add the `other` variant.".to_string()),
                code: "SG-Type-002".to_string(),
                path: String::new(),
                slot: Some("other".to_string()),
                value: None,
                message: "a `plural` message requires the `other` variant".to_string(),
                span: None,
            });
        }
        if is_plural {
            Ok(Message::Plural { selector, variants })
        } else {
            Ok(Message::Select { selector, variants })
        }
    }

    /// Read the selector expression of `plural(…)` or `select(…)` up to its
    /// closing parenthesis, respecting nested delimiters and strings.
    fn read_selector(&mut self) -> Result<String, Diagnostic> {
        let mut depth = 0usize;
        let mut in_quotes = false;
        let mut escaped = false;
        let mut text = String::new();
        while let Some(character) = self.bump() {
            if in_quotes {
                text.push(character);
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == '"' {
                    in_quotes = false;
                }
                continue;
            }
            match character {
                '"' => {
                    in_quotes = true;
                    text.push(character);
                }
                '(' | '[' | '{' => {
                    depth += 1;
                    text.push(character);
                }
                ')' if depth == 0 => return Ok(text.trim().to_string()),
                ')' | ']' | '}' => {
                    if depth == 0 {
                        return Err(
                            self.error("SG-Lex-001", "unbalanced delimiter in a message selector")
                        );
                    }
                    depth -= 1;
                    text.push(character);
                }
                _ => text.push(character),
            }
        }
        Err(self.error(
            "SG-Lex-003",
            "a message selector is opened with `(` and not closed",
        ))
    }

    /// Read the variant entries of a variant block up to and including its
    /// closing `}`.
    fn parse_variants(&mut self, operator: &str) -> Result<BTreeMap<String, Message>, Diagnostic> {
        let mut variants = BTreeMap::new();
        loop {
            self.skip_whitespace();
            match self.peek() {
                None => {
                    return Err(self.error(
                        "SG-Lex-003",
                        format!("the `{operator}` variant block is opened and not closed"),
                    ))
                }
                Some('}') => {
                    self.position += 1;
                    break;
                }
                _ => {}
            }
            let key = self.parse_key()?;
            if key.is_empty() {
                return Err(self.error("SG-Lex-001", "a message variant needs a key"));
            }
            self.skip_whitespace();
            if self.bump() != Some(':') {
                return Err(self.error(
                    "SG-Lex-001",
                    format!("a message variant is `{key}: \"text\"`"),
                ));
            }
            self.skip_whitespace();
            let value = self.parse_variant()?;
            variants.insert(key, value);
            self.skip_whitespace();
            match self.peek() {
                Some(',') => self.position += 1,
                Some('}') => {
                    self.position += 1;
                    break;
                }
                None => {
                    return Err(self.error(
                        "SG-Lex-003",
                        format!("the `{operator}` variant block is opened and not closed"),
                    ))
                }
                Some(_) => {
                    return Err(self.error("SG-Lex-001", "message variants are separated by `,`"))
                }
            }
        }
        Ok(variants)
    }

    fn parse_key(&mut self) -> Result<String, Diagnostic> {
        match self.peek() {
            Some('"') => self.parse_quoted(),
            Some(_) => Ok(self.parse_ident()),
            None => Ok(String::new()),
        }
    }

    fn parse_ident(&mut self) -> String {
        let mut name = String::new();
        while let Some(character) = self.peek() {
            if character.is_alphanumeric() || matches!(character, '_' | '-' | '.') {
                name.push(character);
                self.position += 1;
            } else {
                break;
            }
        }
        name
    }

    fn parse_quoted(&mut self) -> Result<String, Diagnostic> {
        self.position += 1;
        let mut text = String::new();
        let mut escaped = false;
        while let Some(character) = self.bump() {
            if escaped {
                text.push(character);
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                return Ok(text);
            } else {
                text.push(character);
            }
        }
        Err(self.error("SG-Lex-003", "a message string is opened and not closed"))
    }

    fn looks_like_message(&self) -> bool {
        let rest: String = self.chars[self.position..].iter().collect();
        is_message(&rest)
    }

    fn parse_variant(&mut self) -> Result<Message, Diagnostic> {
        if self.peek() == Some('"') {
            return self.parse_quoted().map(Message::Text);
        }
        if self.looks_like_message() {
            return self.parse_message();
        }
        let mut text = String::new();
        let mut depth = 0usize;
        while let Some(character) = self.peek() {
            match character {
                ',' | '}' if depth == 0 => break,
                '(' | '[' | '{' => {
                    depth += 1;
                    text.push(character);
                    self.position += 1;
                }
                ')' | ']' | '}' => {
                    depth = depth.saturating_sub(1);
                    text.push(character);
                    self.position += 1;
                }
                _ => {
                    text.push(character);
                    self.position += 1;
                }
            }
        }
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return Err(self.error("SG-Lex-001", "a message variant needs a text or a message"));
        }
        Ok(Message::Text(trimmed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve_text(source: &str, text: &str, locale: &str) -> Value {
        let document = crate::parser::parse(source).expect("the document parses");
        let context = Context::new(&document);
        resolve(&Value::Text(text.to_string()), locale, &context).expect("the message resolves")
    }

    #[test]
    fn a_plural_selects_the_english_variant_and_substitutes_the_count() {
        let one = r#"message(plural(1) { one: "1 clause", other: "{n} clauses" })"#;
        assert_eq!(
            resolve_text("", one, "en"),
            Value::Text("1 clause".to_string())
        );
        let five = r#"message(plural(5) { one: "1 clause", other: "{n} clauses" })"#;
        assert_eq!(
            resolve_text("", five, "en"),
            Value::Text("5 clauses".to_string())
        );
    }

    #[test]
    fn a_french_plural_has_one_for_zero_and_one() {
        let zero = r#"message(plural(0) { one: "{n} article", other: "{n} articles" })"#;
        assert_eq!(
            resolve_text("", zero, "fr"),
            Value::Text("0 article".to_string())
        );
        let one = r#"message(plural(1) { one: "{n} article", other: "{n} articles" })"#;
        assert_eq!(
            resolve_text("", one, "fr"),
            Value::Text("1 article".to_string())
        );
        let spec = r#"message(plural(0) { one: "1 article", other: "{n} articles" })"#;
        assert_eq!(
            resolve_text("", spec, "fr"),
            Value::Text("1 article".to_string())
        );
    }

    #[test]
    fn a_japanese_plural_has_only_other() {
        let one = r#"message(plural(1) { one: "1 clause", other: "{n} clauses" })"#;
        assert_eq!(
            resolve_text("", one, "ja"),
            Value::Text("1 clauses".to_string())
        );
        let one = r#"message(plural(1) { one: "1 clause", other: "{n} clauses" })"#;
        assert_eq!(
            resolve_text("", one, "zh-Hans"),
            Value::Text("1 clauses".to_string())
        );
    }

    #[test]
    fn plural_categories_follow_the_locale() {
        assert_eq!(plural_category("en", 1.0), "one");
        assert_eq!(plural_category("en", 5.0), "other");
        assert_eq!(plural_category("en-US", 0.0), "other");
        assert_eq!(plural_category("fr", 0.0), "one");
        assert_eq!(plural_category("fr", 1.0), "one");
        assert_eq!(plural_category("fr", 5.0), "other");
        assert_eq!(plural_category("ja", 1.0), "other");
        assert_eq!(plural_category("zh-Hans", 1.0), "other");
        assert_eq!(plural_category("ru", 1.0), "one");
        assert_eq!(plural_category("ru", 2.0), "few");
        assert_eq!(plural_category("ru", 11.0), "many");
        assert_eq!(plural_category("ru", 21.0), "one");
        assert_eq!(plural_category("pl", 1.0), "one");
        assert_eq!(plural_category("pl", 2.0), "few");
        assert_eq!(plural_category("pl", 5.0), "many");
        assert_eq!(plural_category("ar", 0.0), "zero");
        assert_eq!(plural_category("ar", 1.0), "one");
        assert_eq!(plural_category("ar", 2.0), "two");
        assert_eq!(plural_category("ar", 5.0), "few");
        assert_eq!(plural_category("ar", 15.0), "many");
        assert_eq!(plural_category("xx", 1.0), "one");
    }

    #[test]
    fn a_message_without_other_is_a_diagnostic() {
        let error = parse(r#"message(plural(1) { one: "1 clause" })"#)
            .expect_err("a plural requires other");
        assert_eq!(error.code, "SG-Type-002");
        assert_eq!(error.slot.as_deref(), Some("other"));
    }

    #[test]
    fn an_unreadable_message_is_a_diagnostic() {
        let error = parse(r#"message(plural(1) { one: "1 clause""#)
            .expect_err("the message is unterminated");
        assert_eq!(error.code, "SG-Lex-003");
        let error = parse(r#"message(plural(1) one: "1 clause", other: "clauses" })"#)
            .expect_err("the variant block is missing");
        assert_eq!(error.code, "SG-Lex-003");
    }

    #[test]
    fn a_select_selects_by_key() {
        let document =
            crate::parser::parse("obligation: normative\n").expect("the document parses");
        let context = Context::new(&document);
        let value = Value::Text(
            r#"message(select(obligation) { normative: "shall", recommended: "should" })"#
                .to_string(),
        );
        let resolved = resolve(&value, "en", &context).expect("the message resolves");
        assert_eq!(resolved, Value::Text("shall".to_string()));
    }

    #[test]
    fn a_nested_message_resolves_its_own_variant() {
        let document = crate::parser::parse("count: 5\nkind: five\n").expect("the document parses");
        let context = Context::new(&document);
        let value = Value::Text(
            r#"message(plural(count) { one: "one clause", other: message(select(kind) { five: "five clauses", other: "{n} clauses" }) })"#
                .to_string(),
        );
        let resolved = resolve(&value, "en", &context).expect("the message resolves");
        assert_eq!(resolved, Value::Text("five clauses".to_string()));
    }

    #[test]
    fn a_localized_value_resolves_the_message_of_the_locale_of_the_node() {
        let document = crate::parser::parse(
            "{\ntype: demo.section\nlocale: \"fr\"\ntitle: {\n  en: message(plural(1) { one: \"1 clause\", other: \"{n} clauses\" })\n  fr: message(plural(1) { one: \"1 article\", other: \"{n} articles\" })\n}\n}\n",
        )
        .expect("the document parses");
        let node = match document.root.content.first() {
            Some(Value::Node(node)) => node,
            other => panic!("the section node is in the graph: {other:?}"),
        };
        let title = node.slots.get("title").expect("the title slot is filled");
        let context = Context::new(&document);
        let resolved = resolve(title, "fr", &context).expect("the message resolves");
        assert_eq!(resolved, Value::Text("1 article".to_string()));
        let resolved = resolve(title, "en", &context).expect("the message resolves");
        assert_eq!(resolved, Value::Text("1 clause".to_string()));
    }
}

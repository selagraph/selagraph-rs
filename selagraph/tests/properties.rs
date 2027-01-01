//! Property tests for the engine invariants (selagraph/selagraph-rs#74).
//!
//! The properties cover the acceptance criteria of the issue:
//!
//! - `parse(format(x))` equals `parse(x)` and `format(format(x))` equals
//!   `format(x)` for documents from a small syntax-v2 generator;
//! - projections are deterministic: the same graph and target produce the
//!   same bytes, before and after a format round trip;
//! - `loss_report` names every difference the lossy targets drop (every
//!   compound slot and, for `csv`, every content-bearing node) and none for
//!   the lossless targets;
//! - `canonical(graph)` is equal for equal graphs, including documents whose
//!   slot declarations were written in a different order;
//! - message selection always returns a string for a valid message;
//! - arbitrary text never panics the parser, formatter, expression parser,
//!   message parser or the data schema validators.

mod common;

use proptest::prelude::*;
use serde_json::Value as Json;

use selagraph::canonical::canonical;
use selagraph::core::{child_path, Document, Node, Value};
use selagraph::data::schema::{validate_json_schema, validate_xsd};
use selagraph::data::xml;
use selagraph::eval::expr;
use selagraph::message;
use selagraph::parser::{parse, parse_recovering, ParseOptions};
use selagraph::projections::{loss_report, project, TARGETS};

// --- a small syntax-v2 document generator ---------------------------------

/// Slot names the generator uses. None is a structural key (`type`, `id`,
/// `nesting`, `locale`) and none repeats, so reversing the declarations of a
/// node produces the same graph.
const SLOT_KEYS: &[&str] = &[
    "title", "label", "note", "summary", "source", "mass", "ratio", "flag", "tags",
];

/// A value the generator writes in a declaration.
#[derive(Debug, Clone)]
enum SlotValue {
    Text(String),
    Number(u32),
    Boolean(bool),
    List(Vec<String>),
    Map(String, u32),
    Localized(String, String),
    Quantity(u32, String),
    Expression(u32, u32),
}

impl SlotValue {
    fn render(&self) -> String {
        match self {
            SlotValue::Text(text) => text.clone(),
            SlotValue::Number(number) => number.to_string(),
            SlotValue::Boolean(flag) => flag.to_string(),
            SlotValue::List(items) => format!("[{}]", items.join(", ")),
            SlotValue::Map(text, number) => format!("{{ alpha: {text}, beta: {number} }}"),
            SlotValue::Localized(en, fr) => format!("{{ en: \"{en}\", fr: \"{fr}\" }}"),
            SlotValue::Quantity(number, unit) => format!("{number} {unit}"),
            SlotValue::Expression(left, right) => format!("= {left} + {right}"),
        }
    }
}

/// A body item of a section.
#[derive(Debug, Clone)]
enum Body {
    Paragraph {
        text: String,
        inline: Option<String>,
    },
    List(Vec<String>),
    Table(Vec<(String, String)>),
    Fence {
        language: String,
        lines: Vec<String>,
    },
    Comment(String),
    Block {
        slots: Vec<(String, SlotValue)>,
        content: String,
    },
}

/// A section: a heading, the declarations of its head, and its body.
#[derive(Debug, Clone)]
struct Section {
    title: Option<String>,
    slots: Vec<(String, SlotValue)>,
    body: Vec<Body>,
}

/// A whole document: a title, root declarations, and sections. `reversed`
/// writes every node's slot declarations in reverse order.
#[derive(Debug, Clone)]
struct DocSpec {
    title: Option<String>,
    preamble: Vec<(String, SlotValue)>,
    sections: Vec<Section>,
}

fn word() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9]{0,6}"
}

fn words() -> impl Strategy<Value = String> {
    prop::collection::vec(word(), 1..=3).prop_map(|words| words.join(" "))
}

fn slot_value() -> impl Strategy<Value = SlotValue> {
    prop_oneof![
        words().prop_map(SlotValue::Text),
        (0u32..1000).prop_map(SlotValue::Number),
        any::<bool>().prop_map(SlotValue::Boolean),
        prop::collection::vec(word(), 1..=3).prop_map(SlotValue::List),
        (word(), 0u32..1000).prop_map(|(text, number)| SlotValue::Map(text, number)),
        (words(), words()).prop_map(|(en, fr)| SlotValue::Localized(en, fr)),
        (0u32..1000, prop::sample::select(vec!["µg", "%", "mm", "s"]))
            .prop_map(|(number, unit)| SlotValue::Quantity(number, unit.to_string())),
        (0u32..100, 0u32..100).prop_map(|(left, right)| SlotValue::Expression(left, right)),
    ]
}

fn slot_pairs() -> impl Strategy<Value = Vec<(String, SlotValue)>> {
    let keys: Vec<String> = SLOT_KEYS.iter().map(|key| (*key).to_string()).collect();
    prop::sample::subsequence(keys, 0..=4).prop_flat_map(|keys| {
        prop::collection::vec(slot_value(), keys.len())
            .prop_map(move |values| keys.iter().cloned().zip(values).collect())
    })
}

fn body_item() -> impl Strategy<Value = Body> {
    prop_oneof![
        (words(), prop::option::of(words()))
            .prop_map(|(text, inline)| Body::Paragraph { text, inline }),
        prop::collection::vec(words(), 1..=3).prop_map(Body::List),
        prop::collection::vec((word(), word()), 1..=2).prop_map(Body::Table),
        (word(), prop::collection::vec(words(), 0..=2))
            .prop_map(|(language, lines)| Body::Fence { language, lines }),
        words().prop_map(Body::Comment),
        (slot_pairs(), words()).prop_map(|(slots, content)| Body::Block { slots, content }),
    ]
}

fn section() -> impl Strategy<Value = Section> {
    (
        prop::option::of(words()),
        slot_pairs(),
        prop::collection::vec(body_item(), 0..=3),
    )
        .prop_map(|(title, slots, body)| Section { title, slots, body })
}

fn doc_spec() -> impl Strategy<Value = DocSpec> {
    (
        prop::option::of(words()),
        slot_pairs(),
        prop::collection::vec(section(), 0..=3),
    )
        .prop_map(|(title, preamble, sections)| DocSpec {
            title,
            preamble,
            sections,
        })
}

fn write_declarations(out: &mut String, slots: &[(String, SlotValue)], reversed: bool) {
    let mut lines: Vec<String> = slots
        .iter()
        .map(|(key, value)| format!("{key}: {}", value.render()))
        .collect();
    if reversed {
        lines.reverse();
    }
    for line in lines {
        out.push_str(&line);
        out.push('\n');
    }
}

fn render_body(out: &mut String, body: &Body, reversed: bool) {
    match body {
        Body::Paragraph { text, inline } => match inline {
            Some(inline) => out.push_str(&format!("{text} {{ type: footnote | {inline} }}.\n")),
            None => out.push_str(&format!("{text}.\n")),
        },
        Body::List(items) => {
            for item in items {
                out.push_str(&format!("* {item}\n"));
            }
        }
        Body::Table(rows) => {
            for (left, right) in rows {
                out.push_str(&format!("| {left} | {right} |\n"));
            }
        }
        Body::Fence { language, lines } => {
            out.push_str(&format!("```{language}\n"));
            for line in lines {
                out.push_str(line);
                out.push('\n');
            }
            out.push_str("```\n");
        }
        Body::Comment(text) => out.push_str(&format!("// {text}\n")),
        Body::Block { slots, content } => {
            out.push_str("{\n");
            out.push_str("type: demo.block\n");
            write_declarations(out, slots, reversed);
            out.push('\n');
            out.push_str(content);
            out.push('\n');
            out.push_str("}\n");
        }
    }
}

fn render_section(out: &mut String, section: &Section, reversed: bool) {
    match &section.title {
        Some(title) => out.push_str(&format!("~~ {title}\n")),
        None => out.push_str("~~\n"),
    }
    out.push_str("type: demo.section\n");
    write_declarations(out, &section.slots, reversed);
    if !section.body.is_empty() {
        out.push('\n');
    }
    for (index, body) in section.body.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        render_body(out, body, reversed);
    }
    out.push('\n');
}

fn render(spec: &DocSpec, reversed: bool) -> String {
    let mut out = String::new();
    if let Some(title) = &spec.title {
        out.push_str(&format!("= {title}\n\n"));
    }
    write_declarations(&mut out, &spec.preamble, reversed);
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
    for section in &spec.sections {
        render_section(&mut out, section, reversed);
        out.push('\n');
    }
    out
}

// --- loss report expectations -------------------------------------------------

fn is_compound(value: &Value) -> bool {
    matches!(
        value,
        Value::Localized(_) | Value::List(_) | Value::Map(_) | Value::Node(_)
    )
}

fn expected_loss_paths(node: &Node, path: &str, target: &str, out: &mut Vec<String>) {
    let leaf = node
        .type_value
        .rsplit('.')
        .next()
        .unwrap_or(&node.type_value);
    match target {
        "csv" => {
            if !node.content.is_empty() {
                out.push(path.to_string());
            }
            for (slot, value) in &node.slots {
                if is_compound(value) {
                    out.push(format!("{path}.{slot}"));
                }
            }
        }
        "text" => {
            for (slot, value) in &node.slots {
                if is_compound(value) {
                    out.push(format!("{path}.{slot}"));
                }
            }
        }
        "mathml" | "latex" | "omml" | "openmath" => {
            if node.type_value != "math.formula" && leaf != "formula" {
                out.push(path.to_string());
            }
        }
        "cml" => {
            if node.type_value != "chem.substance" && leaf != "substance" {
                out.push(path.to_string());
            }
        }
        "skos" => {
            if node.type_value != "glossarist.concept" && leaf != "concept" {
                out.push(path.to_string());
            }
        }
        "rxl"
            if node.type_value != "relaton.bibliographic-item"
                && leaf != "bibliographic-item"
                && leaf != "bibdata" =>
        {
            out.push(path.to_string());
        }
        "mermaid" | "plantuml" | "png" | "ps" => {
            let is_diagram = node.type_value == "diagram"
                || node.type_value.starts_with("diagram.")
                || node.type_value.ends_with(".diagram");
            if !is_diagram {
                out.push(path.to_string());
            }
        }
        "gml" => {
            let is_feature = node.type_value == "gml.feature"
                || (node.type_value.starts_with("gml.") && leaf == "feature");
            if !is_feature {
                out.push(path.to_string());
            }
        }
        _ => {}
    }
    for (slot, value) in &node.slots {
        let slot_path = format!("{path}.{slot}");
        expected_loss_paths_in(value, &slot_path, target, out);
    }
    for value in &node.content {
        expected_loss_paths_in(value, path, target, out);
    }
}

fn expected_loss_paths_in(value: &Value, base: &str, target: &str, out: &mut Vec<String>) {
    match value {
        Value::Node(child) => {
            let path = child_path(base, child);
            expected_loss_paths(child, &path, target, out);
        }
        Value::List(items) => {
            for item in items {
                expected_loss_paths_in(item, base, target, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                expected_loss_paths_in(item, base, target, out);
            }
        }
        _ => {}
    }
}

// --- message generation -------------------------------------------------------

fn variant_text() -> impl Strategy<Value = String> {
    (words(), any::<bool>()).prop_map(|(text, counted)| {
        if counted {
            format!("{{n}} {text}")
        } else {
            text
        }
    })
}

fn plural_message() -> impl Strategy<Value = String> {
    let categories = vec!["zero", "one", "two", "few", "many"];
    (
        prop::sample::subsequence(categories, 0..=3),
        prop::collection::vec(variant_text(), 4),
        (0u32..100).prop_map(|number| number.to_string()),
    )
        .prop_map(|(categories, texts, selector)| {
            let mut variants: Vec<String> = categories
                .iter()
                .zip(texts.iter())
                .map(|(category, text)| format!("{category}: \"{text}\""))
                .collect();
            variants.push(format!("other: \"{}\"", texts[3]));
            format!("message(plural({selector}) {{ {} }})", variants.join(", "))
        })
}

fn select_message() -> impl Strategy<Value = String> {
    let keys = vec!["alpha", "beta", "gamma"];
    (
        prop::sample::subsequence(keys, 0..=2),
        prop::collection::vec(words(), 3),
        prop::sample::select(vec!["alpha", "beta", "gamma", "delta"]),
    )
        .prop_map(|(keys, texts, selector)| {
            let mut variants: Vec<String> = keys
                .iter()
                .zip(texts.iter())
                .map(|(key, text)| format!("{key}: \"{text}\""))
                .collect();
            variants.push(format!("other: \"{}\"", texts[2]));
            format!(
                "message(select(\"{selector}\") {{ {} }})",
                variants.join(", ")
            )
        })
}

fn message_expr() -> impl Strategy<Value = String> {
    prop_oneof![plural_message(), select_message()]
}

fn arbitrary_text() -> impl Strategy<Value = String> {
    prop::collection::vec(any::<char>(), 0..=120).prop_map(|chars| chars.into_iter().collect())
}

// --- the properties -----------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn parse_of_format_equals_parse_and_format_is_idempotent(spec in doc_spec()) {
        let source = render(&spec, false);
        let document = parse(&source).unwrap_or_else(|diagnostics| {
            panic!("the generator wrote a document that does not parse: {diagnostics:?}\n{source}")
        });
        let formatted = selagraph::fmt::format(&source)
            .unwrap_or_else(|diagnostics| panic!("the generated document formats: {diagnostics:?}"));
        let reparsed = parse(&formatted)
            .unwrap_or_else(|diagnostics| panic!("the formatted document parses: {diagnostics:?}\n{formatted}"));
        prop_assert_eq!(reparsed.clone(), document.clone());
        prop_assert_eq!(selagraph::fmt::format(&formatted).unwrap(), formatted);
        prop_assert_eq!(canonical(&reparsed), canonical(&document));
    }

    #[test]
    fn projections_are_deterministic(spec in doc_spec()) {
        let source = render(&spec, false);
        let document = parse(&source).expect("the generated document parses");
        let formatted = selagraph::fmt::format(&source).expect("the generated document formats");
        let reparsed = parse(&formatted).expect("the formatted document parses");
        for target in TARGETS {
            let first = project(&document, target);
            let second = project(&document, target);
            prop_assert_eq!(&first, &second, "target {}", target);
            let from_reparsed = project(&reparsed, target);
            prop_assert_eq!(&first, &from_reparsed, "target {}", target);
            prop_assert!(first.is_ok(), "target {}: {:?}", target, first);
        }
        let unknown = project(&document, "htmk");
        prop_assert!(unknown.is_err());
    }

    #[test]
    fn loss_report_names_every_difference(spec in doc_spec()) {
        let source = render(&spec, false);
        let document = parse(&source).expect("the generated document parses");
        for target in TARGETS {
            let losses = loss_report(&document, target).expect("a known target has a report");
            prop_assert!(losses.iter().all(|loss| !loss.reason.is_empty()));
            prop_assert!(losses.iter().all(|loss| !loss.path.is_empty()));
            if matches!(
                *target,
                "niso-sts"
                    | "jats"
                    | "dita"
                    | "s1000d"
                    | "iirds"
                    | "aas-json"
                    | "linkml"
                    | "shacl"
                    | "owl"
                    | "xliff"
            ) {
                // The interoperability adapters produce their own loss reports
                // (documented per adapter and covered by the adapter tests);
                // their exact paths are not re-derived from the graph here.
                continue;
            }
            let paths: Vec<String> = losses.iter().map(|loss| loss.path.clone()).collect();
            let mut expected = Vec::new();
            match *target {
                "jsonld" => expected.push("@context".to_string()),
                "csv" | "text" | "mathml" | "latex" | "omml" | "openmath" | "cml" | "skos"
                | "rxl" | "mermaid" | "plantuml" | "gml" | "png" | "ps" => {
                    expected_loss_paths(&document.root, "document", target, &mut expected);
                }
                _ => {}
            }
            prop_assert_eq!(&paths, &expected, "target {}", target);
        }
        prop_assert!(loss_report(&document, "htmk").is_err());
    }

    #[test]
    fn canonical_is_equal_for_equal_graphs(spec in doc_spec()) {
        let forward = render(&spec, false);
        let reversed = render(&spec, true);
        let first = parse(&forward).expect("the generated document parses");
        let second = parse(&reversed).expect("the reversed document parses");
        prop_assert_eq!(&first, &second);
        prop_assert_eq!(canonical(&first), canonical(&second));
        let formatted = selagraph::fmt::format(&forward).expect("the generated document formats");
        let reparsed = parse(&formatted).expect("the formatted document parses");
        prop_assert_eq!(canonical(&first), canonical(&reparsed));
    }

    #[test]
    fn message_selection_always_returns_a_string(text in message_expr()) {
        let document = Document {
            root: Node::new("document"),
            vocabulary: Default::default(),
        };
        let context = expr::Context::new(&document);
        prop_assert!(message::parse(&text).is_ok(), "the generator wrote an invalid message: {text}");
        prop_assert!(message::is_message(&text));
        for locale in ["en", "fr", "ja", "ru", "pl", "ar", "zh-Hans"] {
            let resolved = message::resolve(&Value::Text(text.clone()), locale, &context)
                .unwrap_or_else(|diagnostic| panic!("{text}\n{locale}: {diagnostic:?}"));
            match resolved {
                Value::Text(selected) => prop_assert!(!selected.contains("{n}"), "{selected}"),
                other => prop_assert!(false, "the message resolved to {other:?}"),
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn arbitrary_text_never_panics(source in arbitrary_text()) {
        let options = ParseOptions::default();
        let recovered = parse_recovering(&source, &options);
        let _ = selagraph::fmt::format(&source);
        let _ = expr::parse(&source);
        let _ = message::parse(&source);
        let _ = validate_json_schema(&source, &Json::Null);
        if let Ok(element) = xml::parse(&source) {
            let _ = validate_xsd(&source, &element);
        }
        if let Ok(output) = recovered {
            let document = &output.document;
            let _ = canonical(document);
            let _ = selagraph::check::check(document);
            let _ = selagraph::inline::inlines(document);
            let _ = selagraph::projections::matrix(document);
            if !common::declares_limits(document) {
                let _ = selagraph::eval::evaluate_with_limits(document, &common::small_limits());
                for target in TARGETS {
                    let _ = project(document, target);
                    let _ = loss_report(document, target);
                }
            }
        }
    }
}

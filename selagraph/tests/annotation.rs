//! Extension 8: the annotation model and the CHAM profile.
//!
//! These integration tests cover the public surface of the annotation reader:
//! the graph JSON projection, the text and HTML projections, materialization
//! through the CHAM model, the locales of the diagnostics and a domain profile
//! that declares its own kinds.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use selagraph::core::{Node, Value};
use selagraph::parser::{parse_recovering, ParseOptions};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(prefix: &str) -> PathBuf {
    let unique = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "selagraph-annotation-{prefix}-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("the temp directory is created");
    dir
}

fn testsuite_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite");
    dir.is_dir().then_some(dir)
}

fn find_node<'a>(node: &'a Node, type_value: &str) -> Option<&'a Node> {
    if node.type_value == type_value {
        return Some(node);
    }
    for value in node.content.iter().chain(node.slots.values()) {
        if let Some(found) = find_node_in_value(value, type_value) {
            return Some(found);
        }
    }
    None
}

fn find_all_nodes<'a>(node: &'a Node, type_value: &str) -> Vec<&'a Node> {
    let mut out = Vec::new();
    collect_nodes(node, type_value, &mut out);
    out
}

fn collect_nodes<'a>(node: &'a Node, type_value: &str, out: &mut Vec<&'a Node>) {
    if node.type_value == type_value {
        out.push(node);
    }
    for value in node.content.iter().chain(node.slots.values()) {
        collect_nodes_in_value(value, type_value, out);
    }
}

fn collect_nodes_in_value<'a>(value: &'a Value, type_value: &str, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => collect_nodes(node, type_value, out),
        Value::List(items) => {
            for item in items {
                collect_nodes_in_value(item, type_value, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_nodes_in_value(item, type_value, out);
            }
        }
        _ => {}
    }
}

fn find_node_in_value<'a>(value: &'a Value, type_value: &str) -> Option<&'a Node> {
    match value {
        Value::Node(node) => find_node(node, type_value),
        Value::List(items) => items
            .iter()
            .find_map(|item| find_node_in_value(item, type_value)),
        Value::Map(map) => map
            .values()
            .find_map(|item| find_node_in_value(item, type_value)),
        _ => None,
    }
}

fn worked_cham_text() -> &'static str {
    "use annotation\nuse cham\n\n~~ 論語\ntype: cham.piece\nid: xue-er\n\n子曰{1}學{/1}而時習之，不亦說乎。\n\n{1|pron|學而|xué ér}\n{1|meaning|學習}\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: commentary\nlayer: commentator\noverrides: #annotation-1\n}\n\n{ type: cham.reference, target: \"xue-er#1\", kind: see-also | }\n"
}

#[test]
fn the_worked_cham_text_reads_markers_entries_and_typed_annotations() {
    let output = parse_recovering(worked_cham_text(), &ParseOptions::default())
        .expect("the worked text recovers");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert!(
        selagraph::check::check(&output.document).is_empty(),
        "{:?}",
        selagraph::check::check(&output.document)
    );

    let marker = find_node(&output.document.root, "cham.marker").expect("the marker node");
    assert_eq!(marker.id.as_deref(), Some("m1"));
    assert_eq!(marker.slots["target"], Value::Text("1".to_string()));
    assert_eq!(marker.slots["text"], Value::Text("學".to_string()));

    let annotation = find_all_nodes(&output.document.root, "cham.annotation")
        .into_iter()
        .find(|node| node.slots.contains_key("layer"))
        .expect("the typed annotation");
    assert_eq!(
        annotation.slots["kind"],
        Value::Text("commentary".to_string())
    );
    assert_eq!(
        annotation.slots["layer"],
        Value::Text("commentator".to_string())
    );

    let annotations = selagraph::annotation::annotations(&output.document);
    assert_eq!(annotations.len(), 3, "{annotations:?}");
    assert_eq!(annotations[0].kind, "pron");
    assert_eq!(annotations[0].parameter("reading"), Some("學而"));
    assert_eq!(annotations[1].kind, "meaning");
    assert_eq!(annotations[2].kind, "commentary");
    assert_eq!(annotations[2].layer.as_deref(), Some("commentator"));

    let markers = selagraph::annotation::markers(&output.document);
    assert_eq!(markers.len(), 1);
    assert_eq!(markers[0].id, "1");
    assert_eq!(markers[0].text, "學");

    let evaluated = selagraph::eval::evaluate(&output.document).expect("the text evaluates");
    assert!(find_node(&evaluated.root, "cham.marker").is_some());
    assert!(find_node(&evaluated.root, "cham.annotation").is_some());
}

#[test]
fn the_worked_cham_text_projects_to_graph_json_text_and_html() {
    let output = parse_recovering(worked_cham_text(), &ParseOptions::default())
        .expect("the worked text recovers");
    let json = String::from_utf8(
        selagraph::projections::project(&output.document, "json").expect("json is served"),
    )
    .expect("utf-8");
    assert!(json.contains("\"type\":\"cham.marker\""), "{json}");
    assert!(
        json.contains("\"type\":\"cham.annotation\"")
            || json.contains("\"type\":\"annotation.entry\""),
        "{json}"
    );
    assert!(json.contains("\"target\":\"1\""), "{json}");
    assert!(json.contains("\"kind\":\"pron\""), "{json}");
    assert!(
        json.contains("\"parameters\":[\"學而\",\"xué ér\"]"),
        "{json}"
    );

    let text = String::from_utf8(
        selagraph::projections::project(&output.document, "text").expect("text is served"),
    )
    .expect("utf-8");
    assert!(text.contains("marker 1: 學"), "{text}");
    assert!(text.contains("annotation pron -> 1: 學而 xué ér"), "{text}");

    let html = String::from_utf8(
        selagraph::projections::project(&output.document, "html").expect("html is served"),
    )
    .expect("utf-8");
    assert!(
        html.contains("class=\"annotation-marker\" data-target=\"1\""),
        "{html}"
    );
    assert!(
        html.contains("class=\"annotation\" data-kind=\"pron\" data-target=\"1\""),
        "{html}"
    );
    assert!(html.contains("學而 xué ér"), "{html}");
}

#[test]
fn the_testsuite_annotation_sample_parses_green() {
    let Some(dir) = testsuite_dir() else {
        return;
    };
    let path = dir.join("samples/annotation.sel");
    let source = fs::read_to_string(&path).expect("the sample reads");
    let output = parse_recovering(
        &source,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the sample recovers");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert!(selagraph::check::check(&output.document).is_empty());
    assert!(find_node(&output.document.root, "cham.marker").is_some());
    assert_eq!(
        selagraph::annotation::annotations(&output.document).len(),
        2
    );
}

#[test]
fn typed_cham_annotations_materialize_through_the_cham_model() {
    let Some(dir) = testsuite_dir() else {
        return;
    };
    let source = "use cham from \"models/cham/1.0.0/model.selm\"\n\n{\ntype: cham.annotation\ntarget: #m1\nkind: meaning\nlayer: commentator\n}\n";
    let output = parse_recovering(
        source,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let materialized = selagraph::materialize::materialize(&output.document, "json")
        .expect("the annotation materializes");
    let annotation = materialized
        .iter()
        .find(|item| item.type_value == "cham.annotation")
        .expect("the cham.annotation node materializes");
    assert!(
        annotation.text.contains("\"annotationKind\":\"meaning\""),
        "{}",
        annotation.text
    );
    assert!(
        annotation
            .text
            .contains("\"annotationLayer\":\"commentator\""),
        "{}",
        annotation.text
    );

    // A bracket entry is a CHAM annotation too: its target, kind and text
    // materialize through the same model mapping.
    let entry_source =
        "use cham from \"models/cham/1.0.0/model.selm\"\n\n{1}學{/1}\n\n{1|pron|學而|xué ér}\n";
    let output = parse_recovering(
        entry_source,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let materialized = selagraph::materialize::materialize(&output.document, "json")
        .expect("the entry materializes");
    let entry = materialized
        .iter()
        .find(|item| item.type_value == "cham.annotation")
        .expect("the bracket entry materializes through cham.annotation");
    assert!(
        entry.text.contains("\"annotationKind\":\"pron\""),
        "{}",
        entry.text
    );
    assert!(
        entry.text.contains("\"annotationTarget\":\"1\""),
        "{}",
        entry.text
    );
    let graph = String::from_utf8(
        selagraph::projections::project(&output.document, "json").expect("json is served"),
    )
    .expect("utf-8");
    assert!(graph.contains("學而 xué ér"), "{graph}");
}

#[test]
fn a_domain_profile_declares_its_own_kinds() {
    let dir = temp_dir("profile");
    fs::create_dir_all(dir.join("models")).expect("the models directory is created");
    let model = "lml \"1.0\"\n\nnamespace legal_annotation {\n  prefix legal_annotation\n  uri \"https://example.org/ns/legal#\"\n}\n\nmodels Legal {\n  class Annotation {\n    attribute kind, String\n  }\n}\n\nprofile legal-annotation {\n  class Annotation {\n    kind: enum(order, precedent, dissent, holding)\n  }\n}\n";
    fs::write(dir.join("models/legal.selm"), model).expect("the model file is written");

    let valid = "use legal-annotation from \"models/legal.selm\"\n\n{\ntype: legal-annotation.annotation\nkind: holding\n}\n";
    let output = parse_recovering(
        valid,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    assert!(selagraph::check::check(&output.document).is_empty());

    let invalid = "use legal-annotation from \"models/legal.selm\"\n\n{\ntype: legal-annotation.annotation\nkind: nosuchkind\n}\n";
    let output = parse_recovering(
        invalid,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("nosuchkind")),
        "{:?}",
        output.diagnostics
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_profile_only_model_synthesizes_its_classes_and_slots() {
    let dir = temp_dir("profile-only");
    fs::create_dir_all(dir.join("models")).expect("the models directory is created");
    // The model has no `models` block: every class of the profile is
    // synthesized from the profile declaration, with its `kind`, `nature`,
    // `layer` and attribute slots (Extension 8, *Declaring a new profile*).
    let model = "lml \"1.0\"\n\nnamespace legal_annotation {\n  prefix legal_annotation\n  uri \"https://example.org/ns/legal#\"\n}\n\nprofile legal-annotation {\n  class Annotation < annotation.entry {\n    kind: enum(order, precedent, dissent, holding)\n    layer: enum(author, editor)\n  }\n  class Section < annotation.annotation-section {\n    nature: enum(holding, dissent)\n  }\n  class Registry < annotation.registry {\n    cases: [string]\n  }\n  class Note {\n    text: [string]\n  }\n}\n";
    fs::write(dir.join("models/legal.selm"), model).expect("the model file is written");

    let valid = "use legal-annotation from \"models/legal.selm\"\n\n{\ntype: legal-annotation.annotation\nkind: holding\nlayer: editor\n}\n\n{\ntype: legal-annotation.section\nnature: dissent\n}\n\n{\ntype: legal-annotation.registry\nkinds: [holding]\nnames: [Brown]\ncases: [Brown, Marbury]\n}\n\n{\ntype: legal-annotation.note\ntext: [a, b]\n}\n";
    let output = parse_recovering(
        valid,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let checked = selagraph::check::check(&output.document);
    assert!(checked.is_empty(), "{:?}", checked);

    let invalid = "use legal-annotation from \"models/legal.selm\"\n\n{\ntype: legal-annotation.annotation\nkind: nosuchkind\n}\n\n{\ntype: legal-annotation.section\nnature: nosuchnature\n}\n\n{\ntype: legal-annotation.annotation\nkind: holding\nlayer: nosuchlayer\n}\n";
    let output = parse_recovering(
        invalid,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("nosuchkind")),
        "{:?}",
        output.diagnostics
    );
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("nosuchnature")),
        "{:?}",
        output.diagnostics
    );
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.value.as_deref() == Some("nosuchlayer")),
        "{:?}",
        output.diagnostics
    );
    // A registry of the profile declares kinds of that profile: a CHAM kind
    // is not a kind of the legal-annotation profile.
    let bad_registry = "use legal-annotation from \"models/legal.selm\"\n\n{\ntype: legal-annotation.registry\nkinds: [nosuchkind]\ncases: [x]\n}\n";
    let output = parse_recovering(
        bad_registry,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("nosuchkind")),
        "{:?}",
        output.diagnostics
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_profile_only_model_with_no_models_block_or_header_loads() {
    let dir = temp_dir("profile-bare");
    fs::create_dir_all(dir.join("models")).expect("the models directory is created");
    // A profile-only `.selm`: no `lml` header, no `models` block, no
    // `namespace` block. The profile classes are the module's classes.
    let model =
        "profile legal {\n  class Annotation < annotation.entry {\n    kind: enum(a, b)\n  }\n}\n";
    fs::write(dir.join("models/legal.selm"), model).expect("the model file is written");

    let valid = "use legal from \"models/legal.selm\"\n\n{\ntype: legal.annotation\nkind: a\n}\n";
    let output = parse_recovering(
        valid,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let checked = selagraph::check::check(&output.document);
    assert!(checked.is_empty(), "{:?}", checked);

    let invalid = "use legal from \"models/legal.selm\"\n\n{\ntype: legal.annotation\nkind: c\n}\n";
    let output = parse_recovering(
        invalid,
        &ParseOptions {
            base: Some(&dir),
            ..ParseOptions::default()
        },
    )
    .expect("the document recovers");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|d| d.code == "SG-Unresolved-008" && d.value.as_deref() == Some("c")),
        "{:?}",
        output.diagnostics
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_annotation_diagnostics_have_templates_in_every_shipped_locale() {
    for locale in selagraph::locales::supported_locales() {
        let lex = selagraph::locales::template(locale, "SG-Lex-006")
            .unwrap_or_else(|| panic!("{locale} has no SG-Lex-006 template"));
        let unresolved = selagraph::locales::template(locale, "SG-Unresolved-008")
            .unwrap_or_else(|| panic!("{locale} has no SG-Unresolved-008 template"));
        assert!(!lex.is_empty());
        assert!(!unresolved.is_empty());
    }
    let japanese = selagraph::locales::template("ja", "SG-Lex-006").unwrap();
    let french = selagraph::locales::template("fr", "SG-Lex-006").unwrap();
    let english = selagraph::locales::template("en", "SG-Lex-006").unwrap();
    assert_ne!(japanese, english);
    assert_ne!(french, english);
    assert!(english.contains("{value}"), "{english}");
}

#[test]
fn a_marker_that_does_not_close_is_localized_in_the_document_locale() {
    let source = "locale: ja\nuse cham\n\n子曰{1}學而時習之\n";
    let output = parse_recovering(source, &ParseOptions::default()).expect("the document recovers");
    let diagnostic = output
        .diagnostics
        .iter()
        .find(|d| d.code == "SG-Lex-006")
        .expect("the unclosed marker is reported");
    let localized = selagraph::locales::localize("ja", diagnostic);
    assert!(
        localized.message.contains("注釈マーカー"),
        "{}",
        localized.message
    );
    assert_eq!(localized.code, "SG-Lex-006");
    assert_eq!(localized.value.as_deref(), Some("1"));
}

#[test]
fn a_marker_path_outside_a_testsuite_is_read_without_a_base() {
    // The base annotation profile and the CHAM profile are built in: a
    // document that uses them parses without a model file.
    let source = "use annotation\nuse cham\n\n子曰{1}學{/1}而時習之\n\n{1|pron|學而|xué ér}\n";
    let output = parse_recovering(source, &ParseOptions::default()).expect("the document recovers");
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
}

#[test]
fn formatting_the_worked_cham_text_round_trips() {
    let differences = selagraph::fmt::round_trip(worked_cham_text(), None)
        .expect("the worked text formats and parses again");
    assert!(differences.is_empty(), "{differences:?}");
}

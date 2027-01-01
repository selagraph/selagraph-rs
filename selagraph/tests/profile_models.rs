//! The embedded canonical LML profile models (`selm`, `primmel`) against the
//! shared interchange contract: the classes, fields and enums of the published
//! profile model libraries and the conformance suite's interchange fixtures.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use selagraph::core::{Document, Node, Value};
use selagraph::lml::Vocabulary;
use selagraph::profile::{self, ProfileManifest};
use selagraph::{parser, schema};

fn testsuite_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../testsuite")
}

/// Read a fixture as canonical LF text: a Windows checkout may materialize the
/// shared fixtures with CRLF line endings while the embedded models and
/// manifests, and the canonical LML form, use LF.
fn read_normalized(path: &std::path::Path) -> String {
    fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace("\r\n", "\n")
}

fn class_slots(vocabulary: &Vocabulary, type_value: &str) -> BTreeSet<String> {
    let class = vocabulary
        .class(type_value)
        .unwrap_or_else(|| panic!("`{type_value}` is a class of the embedded profile model"));
    class.slots.keys().cloned().collect()
}

fn assert_class_fields(vocabulary: &Vocabulary, type_value: &str, expected: &[&str]) {
    let actual = class_slots(vocabulary, type_value);
    let expected: BTreeSet<String> = expected.iter().map(|field| field.to_string()).collect();
    assert_eq!(
        actual, expected,
        "the slots of `{type_value}` match the shared interchange fixture"
    );
}

fn collect_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            out.push(child);
            collect_nodes(child, out);
        }
    }
    for value in node.slots.values() {
        collect_value_nodes(value, out);
    }
}

fn collect_value_nodes<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(child) => {
            out.push(child);
            collect_nodes(child, out);
        }
        Value::List(items) => {
            for item in items {
                collect_value_nodes(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_value_nodes(item, out);
            }
        }
        _ => {}
    }
}

fn nodes_of_type<'a>(document: &'a Document, type_value: &str) -> Vec<&'a Node> {
    let mut nodes = Vec::new();
    collect_nodes(&document.root, &mut nodes);
    nodes
        .into_iter()
        .filter(|node| node.type_value == type_value)
        .collect()
}

fn slot_text(node: &Node, slot: &str) -> Option<String> {
    match node.slots.get(slot) {
        Some(Value::Text(text)) => Some(text.clone()),
        _ => None,
    }
}

#[test]
fn the_embedded_primmel_model_declares_the_shared_fixture_classes_and_fields() {
    let vocabulary = Vocabulary::builtin();
    let expected: &[(&str, &[&str])] = &[
        (
            "primmel.profile",
            &[
                "name",
                "version",
                "namespace",
                "uri",
                "evaluator",
                "constructs",
            ],
        ),
        ("primmel.subject", &["name", "kind"]),
        ("primmel.requirement", &["id", "statement", "obligation"]),
        ("primmel.limit", &["id", "expression"]),
        ("primmel.conformance-test", &["id", "requirement", "method"]),
        ("primmel.verdict", &["id", "test", "result"]),
        ("primmel.evidence", &["id", "verdict", "artifact"]),
        ("primmel.process", &["id", "state"]),
        ("primmel.state-machine", &["id", "statement"]),
        ("primmel.form", &["id", "title"]),
        ("primmel.passport", &["id", "subject"]),
    ];
    for (type_value, fields) in expected {
        assert_class_fields(&vocabulary, type_value, fields);
    }
    // The superseded embedded field names are gone.
    for (type_value, stale) in [
        ("primmel.requirement", "text"),
        ("primmel.requirement", "level"),
        ("primmel.limit", "metric"),
        ("primmel.limit", "operator"),
        ("primmel.verdict", "status"),
        ("primmel.subject", "id"),
    ] {
        assert!(
            !class_slots(&vocabulary, type_value).contains(stale),
            "`{type_value}` no longer declares the superseded slot `{stale}`"
        );
    }
    let enum_values = |type_value: &str| -> Vec<String> {
        vocabulary
            .enumeration(type_value)
            .unwrap_or_else(|| panic!("the embedded model declares the `{type_value}` enum"))
            .values
            .iter()
            .map(|value| value.name.clone())
            .collect()
    };
    assert_eq!(
        enum_values("primmel.obligation"),
        vec!["shall", "should", "may"]
    );
    assert_eq!(
        enum_values("primmel.verdict-result"),
        vec!["pass", "fail", "inconclusive"]
    );
    let kinds = enum_values("primmel.construct-kind");
    assert_eq!(
        kinds,
        vec![
            "subject",
            "requirement",
            "limit",
            "conformance-test",
            "verdict",
            "evidence",
            "process",
            "state-machine",
            "form",
            "passport",
        ]
    );
    let describe = schema::describe(&vocabulary, "primmel.requirement");
    assert_eq!(describe["type"], "primmel.requirement", "{describe}");
    assert_eq!(
        describe["slot-details"]["obligation"]["values"],
        serde_json::json!(["shall", "should", "may"])
    );
}

#[test]
fn the_embedded_selm_model_declares_the_shared_fixture_classes_and_fields() {
    let vocabulary = Vocabulary::builtin();
    let expected: &[(&str, &[&str])] = &[
        (
            "selm.profile",
            &[
                "name",
                "version",
                "namespace",
                "uri",
                "evaluator",
                "constructs",
            ],
        ),
        (
            "selm.node",
            &["type", "id", "title", "locale", "role", "slots", "parent"],
        ),
        ("selm.slot", &["name", "value"]),
        (
            "selm.region",
            &[
                "name",
                "title",
                "locale",
                "titles",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        (
            "selm.template",
            &[
                "name",
                "target",
                "slots",
                "body",
                "returns",
                "param",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        (
            "selm.view",
            &[
                "name",
                "show",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        ("selm.rule", &["name", "expression"]),
        (
            "selm.assertion",
            &[
                "expression",
                "message",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        (
            "selm.surface",
            &[
                "name",
                "parse",
                "render",
                "member",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        (
            "selm.projection",
            &[
                "name",
                "target",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        ("selm.data", &["name", "format", "schema", "source"]),
        ("selm.security", &["classification", "algorithm"]),
        ("selm.evaluation", &["mode", "budget"]),
        ("selm.annotation", &["target", "kind", "text"]),
        (
            "selm.profile-block",
            &[
                "name",
                "projection",
                "class",
                "function",
                "template_decl",
                "view",
                "assertion",
                "surface",
                "config",
                "meta",
                "shorthand",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        (
            "selm.class",
            &[
                "name",
                "parent",
                "role",
                "content",
                "kind",
                "nature",
                "layer",
                "attributes",
                "acyclic",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        ("selm.content-model", &["requires", "allows", "title"]),
        ("selm.param", &["name", "type_name", "default"]),
        (
            "selm.function",
            &[
                "name",
                "body",
                "returns",
                "param",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        (
            "selm.config",
            &[
                "option",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        ("selm.config-option", &["key", "value", "default"]),
        (
            "selm.meta",
            &[
                "slot",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        ("selm.meta-slot", &["name", "type_name"]),
        (
            "selm.shorthand",
            &[
                "name",
                "value",
                "description",
                "since",
                "deprecated_version",
                "deprecated_replacement",
            ],
        ),
        ("selm.surface-member", &["name", "value"]),
    ];
    for (type_value, fields) in expected {
        assert_class_fields(&vocabulary, type_value, fields);
    }
    // The superseded embedded class names are gone.
    for stale in [
        "selm.document-graph",
        "selm.profile-decl",
        "selm.type-decl",
        "selm.data-block",
        "selm.security-directive",
        "selm.evaluation-directive",
        "selm.projection-directive",
    ] {
        assert!(
            vocabulary.class(stale).is_none(),
            "`{stale}` is not a class of the published selm profile model"
        );
    }
    let roles: Vec<String> = vocabulary
        .enumeration("selm.role")
        .expect("the selm model declares the Role enum")
        .values
        .iter()
        .map(|value| value.name.clone())
        .collect();
    assert_eq!(
        roles,
        vec!["section", "block", "inline", "list", "table", "row", "cell"]
    );
    let kinds: Vec<String> = vocabulary
        .enumeration("selm.construct-kind")
        .expect("the selm model declares the ConstructKind enum")
        .values
        .iter()
        .map(|value| value.name.clone())
        .collect();
    assert_eq!(
        kinds,
        vec![
            "document",
            "node",
            "slot",
            "region",
            "profile",
            "template",
            "view",
            "rule",
            "assertion",
            "surface",
            "projection",
            "data",
            "security",
            "evaluation",
            "annotation",
        ]
    );
    let describe = schema::describe(&vocabulary, "selm.node");
    assert_eq!(describe["type"], "selm.node", "{describe}");
    assert_eq!(
        describe["slot-details"]["role"]["values"],
        serde_json::json!(["section", "block", "inline", "list", "table", "row", "cell"])
    );
}

#[test]
fn the_builtin_profile_manifests_match_the_published_manifests() {
    let selm = r#"lml "1.0"

require "selm/1.0"

selm::Profile "selm" {
  name = "selm"

  version = "1.0"

  namespace = "selm"

  uri = "https://www.selagraph.org/ns/selm#"

  evaluator = "selagraph"

  constructs = ["document", "node", "slot", "region", "profile", "template", "view", "rule", "assertion", "surface", "projection", "data", "security", "evaluation", "annotation"]
}
"#;
    let primmel = r#"lml "1.0"

require "primmel/1.0"

primmel::Profile "primmel" {
  name = "primmel"

  version = "1.0"

  namespace = "primmel"

  uri = "urn:primmel:vocab:"

  evaluator = "primmel"

  constructs = ["subject", "requirement", "limit", "conformance-test", "verdict", "evidence", "process", "state-machine", "form", "passport"]
}
"#;
    for (manifest, expected) in [
        (ProfileManifest::selm(), selm),
        (ProfileManifest::primmel(), primmel),
    ] {
        assert_eq!(manifest.to_lml(), expected, "the published manifest form");
        let read = ProfileManifest::from_lml(expected).expect("the published manifest reads");
        assert_eq!(read, manifest);
        assert!(manifest.validate().is_empty(), "{:?}", manifest.validate());
        let document =
            profile::parse_document(expected).expect("the published manifest parses as LML");
        assert!(
            document.diagnostics.is_empty(),
            "{:?}",
            document.diagnostics
        );
        assert_eq!(document.manifest, Some(manifest));
    }
    assert_eq!(ProfileManifest::selm().evaluator, "selagraph");
    assert_eq!(ProfileManifest::primmel().evaluator, "primmel");
    assert!(ProfileManifest::primmel().delegates_semantics());
    // The manifest declares every construct of the model, including
    // `annotation`.
    assert!(profile::reserved_constructs("selm")
        .unwrap()
        .contains(&"annotation"));
    assert!(ProfileManifest::selm()
        .constructs
        .iter()
        .any(|construct| construct == "annotation"));
}

#[test]
fn a_use_primmel_document_fills_the_shared_fixture_fields() {
    let source = r#"use primmel

{
type: primmel.subject
name: rice
kind: sample
}

{
type: primmel.requirement
id: REQ-001
statement: The mass fraction of moisture shall not exceed 15 %.
obligation: shall
}

{
type: primmel.limit
id: LIM-001
expression: "moisture <= 15 %"
}

{
type: primmel.conformance-test
id: TEST-001
requirement: REQ-001
method: test
}

{
type: primmel.verdict
id: VERDICT-001
test: TEST-001
result: pass
}

{
type: primmel.evidence
id: EVIDENCE-001
verdict: VERDICT-001
artifact: report.xml
}
"#;
    let output = parser::parse_recovering(source, &parser::ParseOptions::default())
        .expect("the Primmel document fills the embedded model");
    let unexpected: Vec<&str> = output
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code != "SG-Profile-004")
        .map(|diagnostic| diagnostic.code.as_str())
        .collect();
    assert!(
        unexpected.is_empty(),
        "the shared fixture fields fill without slot diagnostics: {:?}",
        output.diagnostics
    );
    let document = &output.document;
    let subject = nodes_of_type(document, "primmel.subject");
    assert_eq!(subject.len(), 1);
    assert_eq!(slot_text(subject[0], "name").as_deref(), Some("rice"));
    assert_eq!(slot_text(subject[0], "kind").as_deref(), Some("sample"));
    let requirement = nodes_of_type(document, "primmel.requirement");
    assert_eq!(requirement.len(), 1);
    assert_eq!(requirement[0].id.as_deref(), Some("REQ-001"));
    assert_eq!(
        slot_text(requirement[0], "statement").as_deref(),
        Some("The mass fraction of moisture shall not exceed 15 %.")
    );
    assert_eq!(
        slot_text(requirement[0], "obligation").as_deref(),
        Some("shall")
    );
    let limit = nodes_of_type(document, "primmel.limit");
    assert_eq!(limit.len(), 1);
    assert_eq!(limit[0].id.as_deref(), Some("LIM-001"));
    assert_eq!(
        slot_text(limit[0], "expression").as_deref(),
        Some("moisture <= 15 %")
    );
    let test = nodes_of_type(document, "primmel.conformance-test");
    assert_eq!(test.len(), 1);
    assert_eq!(test[0].id.as_deref(), Some("TEST-001"));
    assert_eq!(
        slot_text(test[0], "requirement").as_deref(),
        Some("REQ-001")
    );
    assert_eq!(slot_text(test[0], "method").as_deref(), Some("test"));
    let verdict = nodes_of_type(document, "primmel.verdict");
    assert_eq!(verdict.len(), 1);
    assert_eq!(verdict[0].id.as_deref(), Some("VERDICT-001"));
    assert_eq!(slot_text(verdict[0], "test").as_deref(), Some("TEST-001"));
    assert_eq!(slot_text(verdict[0], "result").as_deref(), Some("pass"));
    let evidence = nodes_of_type(document, "primmel.evidence");
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].id.as_deref(), Some("EVIDENCE-001"));
    assert_eq!(
        slot_text(evidence[0], "verdict").as_deref(),
        Some("VERDICT-001")
    );
    assert_eq!(
        slot_text(evidence[0], "artifact").as_deref(),
        Some("report.xml")
    );
    let delegated: Vec<&str> = output
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "SG-Profile-004")
        .map(|diagnostic| diagnostic.value.as_deref().unwrap_or(""))
        .collect();
    assert_eq!(
        delegated,
        vec![
            "primmel.requirement",
            "primmel.limit",
            "primmel.conformance-test",
            "primmel.verdict",
            "primmel.evidence",
        ]
    );
}

#[test]
fn a_use_selm_document_fills_the_shared_fixture_fields() {
    let source = r#"use selm

{
type: selm.node
id: scope
title: Scope
locale: en
role: section
}

{
type: selm.slot
name: term
value: rice
}

{
type: selm.region
name: iso-standard.foreword
title: Foreword
locale: en
}

{
type: selm.template
name: entry
target: Entry
}

{
type: selm.view
name: html-view
show: html
}

{
type: selm.rule
name: moisture
expression: "sample.moisture <= 15 %"
}

{
type: selm.assertion
expression: "count(samples) > 0"
message: The document declares at least one sample.
}

{
type: selm.surface
name: asciimath
parse: asciimath-parse
render: asciimath-render
}

{
type: selm.projection
name: json
target: json
}

{
type: selm.data
name: limits
format: yaml
source: limits.yaml
}

{
type: selm.security
classification: internal
algorithm: synthetic-iv
}

{
type: selm.evaluation
mode: incremental
budget: "1000"
}
"#;
    let output = parser::parse_recovering(source, &parser::ParseOptions::default())
        .expect("the Selm document fills the embedded model");
    assert!(
        output.diagnostics.is_empty(),
        "the shared fixture fields fill without diagnostics: {:?}",
        output.diagnostics
    );
    let document = &output.document;
    let node = nodes_of_type(document, "selm.node");
    assert_eq!(node.len(), 1);
    assert_eq!(node[0].id.as_deref(), Some("scope"));
    assert_eq!(slot_text(node[0], "title").as_deref(), Some("Scope"));
    assert_eq!(slot_text(node[0], "role").as_deref(), Some("section"));
    let slot = nodes_of_type(document, "selm.slot");
    assert_eq!(slot.len(), 1);
    assert_eq!(slot_text(slot[0], "name").as_deref(), Some("term"));
    assert_eq!(slot_text(slot[0], "value").as_deref(), Some("rice"));
    let region = nodes_of_type(document, "selm.region");
    assert_eq!(region.len(), 1);
    assert_eq!(
        slot_text(region[0], "name").as_deref(),
        Some("iso-standard.foreword")
    );
    assert_eq!(slot_text(region[0], "title").as_deref(), Some("Foreword"));
    assert_eq!(region[0].locale.as_deref(), Some("en"));
    let template = nodes_of_type(document, "selm.template");
    assert_eq!(slot_text(template[0], "target").as_deref(), Some("Entry"));
    let view = nodes_of_type(document, "selm.view");
    assert_eq!(slot_text(view[0], "show").as_deref(), Some("html"));
    let rule = nodes_of_type(document, "selm.rule");
    assert_eq!(
        slot_text(rule[0], "expression").as_deref(),
        Some("sample.moisture <= 15 %")
    );
    let assertion = nodes_of_type(document, "selm.assertion");
    assert_eq!(
        slot_text(assertion[0], "expression").as_deref(),
        Some("count(samples) > 0")
    );
    let surface = nodes_of_type(document, "selm.surface");
    assert_eq!(
        slot_text(surface[0], "parse").as_deref(),
        Some("asciimath-parse")
    );
    assert_eq!(
        slot_text(surface[0], "render").as_deref(),
        Some("asciimath-render")
    );
    let projection = nodes_of_type(document, "selm.projection");
    assert_eq!(slot_text(projection[0], "target").as_deref(), Some("json"));
    let data = nodes_of_type(document, "selm.data");
    assert_eq!(slot_text(data[0], "format").as_deref(), Some("yaml"));
    assert_eq!(slot_text(data[0], "source").as_deref(), Some("limits.yaml"));
    let security = nodes_of_type(document, "selm.security");
    assert_eq!(
        slot_text(security[0], "classification").as_deref(),
        Some("internal")
    );
    assert_eq!(
        slot_text(security[0], "algorithm").as_deref(),
        Some("synthetic-iv")
    );
    let evaluation = nodes_of_type(document, "selm.evaluation");
    assert_eq!(
        slot_text(evaluation[0], "mode").as_deref(),
        Some("incremental")
    );
    assert_eq!(slot_text(evaluation[0], "budget").as_deref(), Some("1000"));
}

#[test]
fn the_shared_interchange_fixtures_load_against_the_embedded_models() {
    let interchange = testsuite_dir().join("fixtures/interchange");
    if !interchange.is_dir() {
        eprintln!("skip: the testsuite submodule is not checked out");
        return;
    }
    let vocabulary = Vocabulary::builtin();
    for name in [
        "selm-profile",
        "selm-extensions",
        "primmel-profile",
        "mixed-profile",
    ] {
        let input = read_normalized(
            &interchange
                .join("canonical")
                .join(format!("{name}.input.lml")),
        );
        let canonical = read_normalized(
            &interchange
                .join("canonical")
                .join(format!("{name}.canonical.lml")),
        );
        let document = profile::parse_document(&input)
            .unwrap_or_else(|diagnostics| panic!("{name}: {diagnostics:?}"));
        assert!(
            document.diagnostics.is_empty(),
            "{name}: the fixture loads without profile diagnostics: {:?}",
            document.diagnostics
        );
        assert_eq!(document.to_canonical(), canonical, "{name}");
        let instances: Vec<&lutaml_rs::lml::LmlInstance> =
            std::iter::once(document.canonical.document.instance.as_deref())
                .flatten()
                .chain(
                    document
                        .canonical
                        .document
                        .instances
                        .iter()
                        .flat_map(|collection| collection.instances.iter()),
                )
                .collect();
        assert!(
            !instances.is_empty(),
            "{name}: the fixture declares instances"
        );
        for instance in instances {
            let Some(kind) = instance.r#type.as_deref() else {
                continue;
            };
            let Some((prefix, class)) = kind.split_once("::") else {
                continue; // a local class of the fixture document
            };
            let type_value = format!("{prefix}.{}", selagraph::lml::kebab_case(class));
            let declared = vocabulary.class(&type_value).unwrap_or_else(|| {
                panic!("{name}: `{kind}` resolves to the embedded class `{type_value}`")
            });
            for attribute in &instance.attributes {
                let slot = attribute.name_str();
                assert!(
                    declared.slots.contains_key(slot),
                    "{name}: `{type_value}.{slot}` is declared by the embedded model"
                );
            }
        }
    }
}

#[test]
fn the_shared_profile_manifests_load_against_the_embedded_manifests() {
    let interchange = testsuite_dir().join("fixtures/interchange");
    if !interchange.is_dir() {
        eprintln!("skip: the testsuite submodule is not checked out");
        return;
    }
    for (name, manifest) in [
        ("selm", ProfileManifest::selm()),
        ("primmel", ProfileManifest::primmel()),
    ] {
        let path = interchange
            .join("profiles")
            .join(name)
            .join("1.0")
            .join("manifest.lml");
        let text = read_normalized(&path);
        let read = ProfileManifest::from_lml(&text).expect("the shared manifest validates");
        assert_eq!(
            read, manifest,
            "{name}: the shared manifest is the built-in manifest"
        );
        assert_eq!(
            manifest.to_lml(),
            text,
            "{name}: the built-in manifest renders to the shared manifest"
        );
        let document = profile::parse_document(&text).expect("the shared manifest parses");
        assert!(
            document.diagnostics.is_empty(),
            "{name}: {:?}",
            document.diagnostics
        );
        assert_eq!(document.manifest, Some(manifest));
    }
}

#[test]
fn the_embedded_profile_models_match_the_testsuite_model_bytes() {
    let models = testsuite_dir().join("models");
    if !models.is_dir() {
        eprintln!("skip: the testsuite submodule is not checked out");
        return;
    }
    for name in ["selm", "primmel"] {
        let path = models.join(name).join("1.0").join("model.selm");
        let text = read_normalized(&path);
        assert_eq!(
            profile::model_for(name).as_deref(),
            Some(text.as_str()),
            "{name}: the embedded model is the published model bytes"
        );
        let manifest = read_normalized(&models.join(name).join("1.0").join("manifest.lml"));
        let builtin = match name {
            "selm" => ProfileManifest::selm(),
            _ => ProfileManifest::primmel(),
        };
        assert_eq!(
            builtin.to_lml(),
            manifest,
            "{name}: the built-in manifest renders to the published manifest bytes"
        );
    }
}

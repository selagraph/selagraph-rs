//! Canonical LML 1.0, canonical LML profiles and Primmel embedding
//! (selagraph/selagraph-rs#161-#163).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use selagraph::canonical_lml::{self, CanonicalLml};
use selagraph::profile::{self, ProfileManifest};
use selagraph::{parser, primmel, selm_profile};

static NEXT: AtomicUsize = AtomicUsize::new(0);

const FULL_LML: &str = include_str!("fixtures/lml/full.lml");

fn temp_dir(name: &str) -> PathBuf {
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "selagraph-canonical-lml-{}-{name}-{id}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("the temp dir creates");
    dir
}

#[test]
fn the_full_canonical_model_parses_and_covers_every_construct_family() {
    let parsed = CanonicalLml::parse(FULL_LML).expect("the canonical LML model parses");
    let coverage = parsed.coverage();
    for family in [
        "classes",
        "attributes",
        "attributes_with_default",
        "attributes_with_cardinality",
        "enums",
        "enum_values",
        "enum_member_fields",
        "enum_from_table",
        "data_types",
        "primitives",
        "associations",
        "operations",
        "serialization_mappings",
        "string_formats",
        "derived_fields",
        "grammars",
        "grammar_rules",
        "grammar_puts",
        "view_imports",
        "requires",
    ] {
        let count = coverage[family].as_u64().unwrap_or(0);
        assert!(count > 0, "the fixture declares `{family}`: {coverage}");
    }
    assert!(coverage["classes"].as_u64().unwrap() >= 4, "{coverage}");
    assert!(parsed.is_fixed_point(), "canonical LML is a fixed point");
    assert!(profile::validate_requires(&parsed.document.requires).is_empty());
}

#[test]
fn canonical_lml_load_dump_load_is_a_lossless_fixed_point() {
    let parsed = CanonicalLml::parse(FULL_LML).expect("parses");
    let round_trip = canonical_lml::round_trip(FULL_LML).expect("round-trips");
    assert!(round_trip.fixed_point);
    assert!(round_trip.graph_preserved);
    assert_eq!(round_trip.canonical, parsed.canonical);
    let canonical = canonical_lml::canonicalize(FULL_LML).expect("canonicalizes");
    assert_eq!(canonical, parsed.canonical);
    assert_eq!(
        canonical_lml::canonicalize(&canonical).expect("canonicalizes again"),
        canonical
    );
    // The canonical graph JSON equals the parsed graph JSON.
    assert_eq!(
        CanonicalLml::parse(&canonical)
            .expect("re-parses")
            .graph_json(),
        parsed.graph_json()
    );
}

#[test]
fn an_lml_parse_error_is_a_structured_diagnostic_with_a_span() {
    let error = CanonicalLml::parse("lml \"1.0\"\n\nclass {\n").expect_err("does not parse");
    assert_eq!(error[0].code, "SG-Lml-001");
    assert!(error[0].span.is_some(), "{:?}", error[0]);
    assert!(error[0].message.contains("line"), "{}", error[0].message);
}

#[test]
fn a_document_projects_to_canonical_lml_that_reparses() {
    let source = "~~ Scope\ntype: iso-standard.section.scope\n\nBody.\n";
    let document = parser::parse(source).expect("the document parses");
    let lml = canonical_lml::to_canonical_lml(&document);
    let parsed = CanonicalLml::parse(&lml).expect("the projection is valid LML");
    assert!(parsed.is_fixed_point(), "{lml}");
    assert_eq!(canonical_lml::to_canonical_lml(&document), lml);
    assert!(lml.contains("content"), "{lml}");
    assert!(lml.contains("Body."), "{lml}");
}

#[test]
fn the_selm_authoring_lens_round_trips_through_canonical_lml() {
    let source = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Scope {
    attribute title, String
  }
  class Sample {
    attribute mass, Quantity
  }
}

/// A documented region.
@since: "1.0"
region m.scope.title {
  title: {
    en: "Scope"
    fr: "Domaine d'application"
  }
}

/// The m profile.
profile m {
  projection html { target: "html" }

  class Scope < Base {
    role: section
    content: {
      requires: [title, statement]
      allows: [note]
      title: region(m.scope.title)
    }
    kind: enum(a, b)
  }

  fn m.fn.twice(n: number) -> number {
    n * 2
  }
  template m-entry(s: Sample) -> Sample {
    mass: s.mass
  }
  view Sample {
    show: html
  }
  assert: "count(modules.loaded) > 0"

  surface asciimath {
    parse: asciimath-parse
    render: asciimath-render
  }
  config {
    section.refsig: { default: "Clause" }
  }
  meta {
    language: string
    revdate: date
  }
  shorthand strong: "**"
}
"#;
    let canonical = selm_profile::selm_to_canonical(source).expect("the selm model compiles");
    assert!(canonical.contains("require \"selm/1.0\""), "{canonical}");
    assert!(canonical.contains("selm::Region"), "{canonical}");
    assert!(canonical.contains("selm::ProfileBlock"), "{canonical}");
    let parsed = CanonicalLml::parse(&canonical)
        .unwrap_or_else(|errors| panic!("the canonical profile parses: {errors:?}\n{canonical}"));
    assert!(parsed.is_fixed_point(), "{canonical}");
    let round_trip = selm_profile::round_trip(source).expect("the selm model round-trips");
    assert!(round_trip.fixed_point);
    assert!(round_trip.lossless);
    let decoded = selm_profile::canonical_to_selm(&canonical).expect("decodes to selm");
    assert!(decoded.contains("profile m {"), "{decoded}");
    assert!(decoded.contains("region m.scope.title {"), "{decoded}");
    assert_eq!(
        selm_profile::selm_to_canonical(&decoded).expect("re-encodes"),
        canonical,
        "the Selagraph profile round-trip is lossless"
    );
}

#[test]
fn the_builtin_profile_manifests_are_canonical_lml_fixed_points() {
    for manifest in [ProfileManifest::selm(), ProfileManifest::primmel()] {
        let lml = manifest.to_lml();
        let parsed = CanonicalLml::parse(&lml).expect("the manifest is canonical LML");
        assert!(parsed.is_fixed_point(), "{lml}");
        assert!(parsed.canonical.contains("::Profile"), "{lml}");
        let read = ProfileManifest::from_lml(&lml).expect("the manifest reads back");
        assert_eq!(read, manifest);
        assert!(manifest.validate().is_empty(), "{:?}", manifest.validate());
        assert!(lml.contains("name ="), "{lml}");
        assert!(lml.contains("constructs = ["), "{lml}");
    }
    assert!(!ProfileManifest::selm().delegates_semantics());
    assert!(ProfileManifest::primmel().delegates_semantics());
    assert_eq!(
        ProfileManifest::primmel().evaluator,
        profile::PRIMMEL_EVALUATOR
    );
}

#[test]
fn an_invalid_manifest_reports_sg_profile_001() {
    let bad = r#"lml "1.0"

selm::Profile {
  name = "selagraph"
  version = "not-a-version"
  namespace = "selm"
  uri = "https://www.selagraph.org/ns/selm#"
  evaluator = "selagraph"
  constructs = ["regions"]
}
"#;
    let error = ProfileManifest::from_lml(bad).expect_err("the manifest is invalid");
    assert!(
        error
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Profile-001"),
        "{error:?}"
    );
    let report = profile::validate_text(bad).expect("validate_text returns a report");
    assert_eq!(report["ok"], false, "{report}");
}

#[test]
fn a_foreign_profile_is_preserved_losslessly_and_delegated() {
    let source = r#"lml "1.0"

require "acme/1.0"

namespace acme {
  uri "https://acme.example/ns#"
  prefix acme
}

acme::Widget "gear" {
  color = "red"
  size = 3
}
"#;
    let document = profile::parse_document(source).expect("the foreign profile parses");
    assert_eq!(document.foreign.len(), 1);
    assert_eq!(document.foreign[0].requirement.profile, "acme");
    assert!(document.foreign[0].preserved);
    assert!(
        document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Profile-003"),
        "{:?}",
        document.diagnostics
    );
    assert_eq!(
        document.to_canonical(),
        CanonicalLml::parse(source).unwrap().canonical
    );
    assert!(document.to_canonical().contains("acme::Widget"));
    assert!(document.to_canonical().contains("color = \"red\""));
    let report = document.report();
    assert_eq!(report["foreign"][0]["delegated"], true, "{report}");
    assert_eq!(report["foreign"][0]["preserved"], true, "{report}");
}

#[test]
fn a_known_profile_requirement_checks_the_version_and_namespace() {
    let ok = r#"lml "1.0"

require "selm/1.0"

namespace selm {
  uri "https://www.selagraph.org/ns/selm#"
  prefix selm
}
"#;
    let document = profile::parse_document(ok).expect("parses");
    assert!(document.foreign.is_empty());
    assert!(
        document
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code != "SG-Profile-001"
                && diagnostic.code != "SG-Profile-002"
                && diagnostic.code != "SG-Profile-003"),
        "{:?}",
        document.diagnostics
    );
    let wrong_version = ok.replace("selm/1.0", "selm/2.0");
    let document = profile::parse_document(&wrong_version).expect("parses");
    assert!(
        document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Profile-002"),
        "{:?}",
        document.diagnostics
    );
    let missing_namespace = "lml \"1.0\"\n\nrequire \"selm/1.0\"\n";
    let document = profile::parse_document(missing_namespace).expect("parses");
    assert!(
        document
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Profile-003"),
        "{:?}",
        document.diagnostics
    );
}

#[test]
fn the_selm_profile_model_is_published_and_valid() {
    let model = selm_profile::selm_profile_model().expect("the selm model canonicalizes");
    assert!(model.contains("models Selm version \"1.0\""), "{model}");
    assert_eq!(
        profile::model_for("selm").as_deref(),
        Some(model.as_str()),
        "the embedded selm model is already in canonical form"
    );
    for class in [
        "Profile",
        "ProfileBlock",
        "Class",
        "ContentModel",
        "Param",
        "Function",
        "Config",
        "ConfigOption",
        "Meta",
        "MetaSlot",
        "Shorthand",
        "SurfaceMember",
        "Region",
        "Node",
        "Slot",
        "Template",
        "View",
        "Rule",
        "Assertion",
        "Surface",
        "Projection",
        "Data",
        "Security",
        "Evaluation",
        "Annotation",
    ] {
        assert!(
            model.contains(&format!("class {class} {{")),
            "class {class}: {model}"
        );
    }
    assert!(model.contains("enum ConstructKind"), "{model}");
    assert!(model.contains("enum Role"), "{model}");
    assert!(
        CanonicalLml::parse(&model).unwrap().is_fixed_point(),
        "the published model is a canonical LML fixed point"
    );
    // The embedded model is the published model byte for byte: its canonical
    // form equals the constant and its checksum is the registry checksum of
    // selagraph/selagraph-models registry/selm/1.0/model.selm.
    assert_eq!(model, profile::SELM_PROFILE_MODEL);
    assert_eq!(
        selagraph::registry::checksum_of(profile::SELM_PROFILE_MODEL.as_bytes()),
        "sha3-256:777bfc6136577ac67f6371ab9d3150331e659958c78d39110fb43238489e161e"
    );
    let info = selm_profile::selm_profile_info();
    assert_eq!(info["profile"]["namespace"], "selm");
    assert_eq!(info["capabilities"]["native"], true);
    let info = profile::profile_info("primmel").expect("the primmel profile is known");
    assert_eq!(info["profile"]["namespace"], "primmel");
    assert_eq!(info["profile"]["evaluator"], "primmel");
    assert_eq!(info["capabilities"]["delegated"], true);
    assert!(info["model_lml"]
        .as_str()
        .unwrap()
        .contains("class Requirement"));
}

fn selm_model_contract(
) -> std::collections::BTreeMap<String, std::collections::BTreeMap<String, bool>> {
    let model = CanonicalLml::parse(profile::SELM_PROFILE_MODEL)
        .expect("the published selm profile model parses");
    let graph = model.graph_json();
    let mut classes = std::collections::BTreeMap::new();
    for class in graph["classes"]
        .as_array()
        .expect("the model declares classes")
    {
        let name = class["name"].as_str().unwrap_or_default().to_string();
        let mut attributes = std::collections::BTreeMap::new();
        for attribute in class["attributes"]
            .as_array()
            .expect("class attributes parse")
        {
            let attribute_name = attribute["name"].as_str().unwrap_or_default().to_string();
            let required = attribute["cardinality"]["min"] == serde_json::json!("1")
                && match attribute["cardinality"]["max"].as_str() {
                    None => true,
                    Some(max) => max == "1",
                };
            attributes.insert(attribute_name, required);
        }
        classes.insert(name, attributes);
    }
    classes
}

fn collect_selm_instances<'a>(
    instance: &'a serde_json::Value,
    out: &mut Vec<&'a serde_json::Value>,
) {
    if instance["type"]
        .as_str()
        .is_some_and(|kind| kind.starts_with("selm::"))
    {
        out.push(instance);
    }
    for attribute in instance["attributes"].as_array().into_iter().flatten() {
        for nested in attribute["instances"].as_array().into_iter().flatten() {
            collect_selm_instances(nested, out);
        }
    }
    if let Some(nested) = instance.get("instance").filter(|value| !value.is_null()) {
        collect_selm_instances(nested, out);
    }
}

#[test]
fn every_selm_lens_class_and_field_is_declared_by_the_published_model() {
    let source = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Scope {
    attribute title, String
  }
  class Sample {
    attribute mass, Quantity
  }
}

/// A documented region.
@since: "1.0"
region m.scope.title {
  title: {
    en: "Scope"
    fr: "Domaine d'application"
  }
}

/// The m profile.
@since: "1.0"
@deprecated: "2.0", replacement: m.profile
profile m {
  projection html { target: "html" }

  /// A profile class.
  @since: "1.0"
  class Scope < Base {
    role: section
    content: {
      requires: [title, statement]
      allows: [note]
      title: region(m.scope.title)
    }
    kind: enum(a, b)
    nature: enum(normative, informative)
    layer: enum(core, extension)
    acyclic: [title]
  }

  /// A function.
  @since: "1.0"
  fn m.fn.twice(n: number, factor: number = "2") -> number {
    n * 2
  }
  /// A template.
  @since: "1.0"
  template m-entry(s: Sample, label: string = "note") -> Sample {
    mass: s.mass
  }
  /// A view.
  @since: "1.0"
  view Sample {
    show: html
  }
  /// An assertion.
  @since: "1.0"
  assert: "count(modules.loaded) > 0"

  /// A surface.
  @since: "1.0"
  surface asciimath {
    parse: asciimath-parse
    render: asciimath-render
  }
  /// Configuration options.
  @since: "1.0"
  config {
    section.refsig: { default: "Clause" }
    table.caption: "Table"
  }
  /// Metadata slots.
  @since: "1.0"
  meta {
    language: string
    revdate: date
  }
  /// A shorthand.
  @since: "1.0"
  shorthand strong: "**"
}
"#;
    let canonical = selm_profile::selm_to_canonical(source).expect("the selm lens compiles");
    let parsed = CanonicalLml::parse(&canonical)
        .unwrap_or_else(|errors| panic!("the canonical lens parses: {errors:?}\n{canonical}"));
    assert!(parsed.is_fixed_point(), "{canonical}");
    let graph = parsed.graph_json();
    let contract = selm_model_contract();
    let mut instances = Vec::new();
    if let Some(instance) = graph.get("instance").filter(|value| !value.is_null()) {
        collect_selm_instances(instance, &mut instances);
    }
    if let Some(collection) = graph.get("instances").filter(|value| !value.is_null()) {
        for instance in collection["instances"].as_array().into_iter().flatten() {
            collect_selm_instances(instance, &mut instances);
        }
    }
    assert!(!instances.is_empty(), "{canonical}");
    let mut seen = std::collections::BTreeSet::new();
    for instance in &instances {
        let kind = instance["type"].as_str().expect("every instance is typed");
        let class = kind.strip_prefix("selm::").unwrap_or_else(|| {
            panic!("the selm lens emits only selm:: instances, got {kind}: {canonical}")
        });
        let declared = contract.get(class).unwrap_or_else(|| {
            panic!("the selm lens emits selm::{class}, which the published model does not declare: {canonical}")
        });
        seen.insert(class.to_string());
        let used: std::collections::BTreeSet<&str> = instance["attributes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|attribute| attribute["name"].as_str())
            .collect();
        for name in &used {
            assert!(
                declared.contains_key(*name),
                "selm::{class} uses attribute {name}, which the published model does not declare: {canonical}"
            );
        }
        for (name, required) in declared {
            if *required {
                assert!(
                    used.contains(name.as_str()),
                    "the selm::{class} instance is missing required attribute {name}: {canonical}"
                );
            }
        }
    }
    for expected in [
        "ProfileBlock",
        "Projection",
        "Class",
        "ContentModel",
        "Param",
        "Function",
        "Template",
        "View",
        "Assertion",
        "Surface",
        "SurfaceMember",
        "Config",
        "ConfigOption",
        "Meta",
        "MetaSlot",
        "Shorthand",
        "Region",
    ] {
        assert!(
            seen.contains(expected),
            "the lens sample emits selm::{expected}: {seen:?}"
        );
    }
}

#[test]
fn the_selm_lens_round_trips_an_acyclic_profile_class() {
    // The `acyclic` declaration of a profile class block is the native
    // surface of the `acyclic` attribute of `selm::Class` (Extension 12): it
    // survives the canonical LML round trip even when the embedded profile
    // model does not declare the attribute yet.
    let source = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Concept {
    attribute broader, Concept
  }
}

profile m {
  class Concept {
    acyclic: [broader]
  }
}
"#;
    let canonical = selm_profile::selm_to_canonical(source).expect("the selm lens compiles");
    assert!(canonical.contains("selm::Class"), "{canonical}");
    assert!(canonical.contains("acyclic"), "{canonical}");
    let parsed = CanonicalLml::parse(&canonical)
        .unwrap_or_else(|errors| panic!("the canonical lens parses: {errors:?}\n{canonical}"));
    assert!(parsed.is_fixed_point(), "{canonical}");
    let decoded = selm_profile::canonical_to_selm(&canonical).expect("decodes to selm");
    assert!(decoded.contains("acyclic: [broader]"), "{decoded}");
    assert_eq!(
        selm_profile::selm_to_canonical(&decoded).expect("re-encodes"),
        canonical
    );
    let round_trip = selm_profile::round_trip(source).expect("the selm model round-trips");
    assert!(round_trip.fixed_point && round_trip.lossless);
    // The published selm model declares the `acyclic` attribute of
    // `selm::Class`, the canonical surface of the declaration.
    let describe = selm_profile::selm_profile_info();
    let model = describe["model_lml"].as_str().expect("the model text");
    assert!(model.contains("attribute acyclic"), "{model}");
    let vocabulary = selm_profile::vocabulary();
    assert!(vocabulary
        .class("selm.class")
        .expect("selm.class is declared")
        .slots
        .contains_key("acyclic"));
}

#[test]
fn the_primmel_profile_classes_appear_in_the_vocabulary_and_describe() {
    let source = "use primmel\n\n{\ntype: primmel.subject\nname: gauge\nkind: sample\n}\n";
    let document = parser::parse(source).expect("a Primmel data node parses");
    let vocabulary = &document.vocabulary;
    assert!(
        vocabulary.class("primmel.subject").is_some(),
        "{:?}",
        vocabulary.type_values()
    );
    assert!(vocabulary.class("primmel.requirement").is_some());
    assert!(vocabulary.enumeration("primmel.obligation").is_some());
    assert!(vocabulary.enumeration("primmel.verdict-result").is_some());
    let describe = selagraph::schema::describe(vocabulary, "primmel.requirement");
    assert_eq!(describe["type"], "primmel.requirement", "{describe}");
    let slots: Vec<&str> = describe["slots"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|slot| slot.as_str())
        .collect();
    assert_eq!(slots, vec!["id", "obligation", "statement"], "{describe}");
    let types = selagraph::eval::available_types(&document);
    assert!(
        types.iter().any(|value| value == "primmel.subject"),
        "{types:?}"
    );
    let builtin = selagraph::lml::Vocabulary::builtin();
    assert!(builtin.class("primmel.limit").is_some());
    assert!(builtin.class("primmel.evidence").is_some());
    assert!(builtin.class("selm.node").is_some());
    assert!(builtin.class("selm.slot").is_some());
}

#[test]
fn a_primmel_executable_construct_is_preserved_and_delegated() {
    let source =
        "use primmel\n\n{\ntype: primmel.requirement\nid: r1\nstatement: \"Must hold\"\nobligation: shall\n}\n";
    let output = parser::parse_recovering(source, &parser::ParseOptions::default())
        .expect("the document reads with a diagnostic");
    assert!(
        output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Profile-004"),
        "{:?}",
        output.diagnostics
    );
    let constructs = primmel::preserved_constructs(&output.document);
    assert_eq!(constructs.len(), 1);
    assert_eq!(constructs[0].type_value, "primmel.requirement");
    assert!(constructs[0].delegated);
    assert_eq!(constructs[0].profile, "primmel");
    assert!(constructs[0].span.is_some());
    let report = primmel::capability_report(Some(&output.document));
    assert_eq!(report["delegated"], true);
    assert_eq!(report["native_semantics"], false);
    assert_eq!(
        report["constructs_in_document"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn a_canonical_lml_primmel_model_imports_through_use_and_registers_a_pin() {
    let dir = temp_dir("primmel-use");
    let models = dir.join("models");
    fs::create_dir_all(&models).expect("models dir creates");
    let model = r#"lml "1.0"

require "primmel/1.0"

models primmel version "1.0" {
  namespace primmel {
    uri "urn:primmel:vocab:"
    prefix primmel
  }

  class Subject {
    attribute id, String
    attribute name, String
  }
}
"#;
    fs::write(models.join("primmel.lml"), model).expect("model writes");
    let source = "use primmel from \"models/primmel.lml\"\n\n{\ntype: primmel.subject\nid: s1\nname: gauge\n}\n";
    let document = parser::parse_with_base(source, Some(&dir)).expect("the Primmel model imports");
    assert!(document.vocabulary.class("primmel.subject").is_some());
    assert!(document.vocabulary.module("primmel").is_some());
    let pins = primmel::package_pin("1.0", "models/primmel.lml", "sha3-256:abc");
    assert_eq!(pins["profile"], "primmel");
    assert_eq!(pins["namespace_uri"], profile::PRIMMEL_PROFILE_URI);
    assert_eq!(pins["edition"], "1.0");
    assert_eq!(pins["source_hash"], "sha3-256:abc");
    let entries = selagraph::registry::resolve_lock_entries(
        Some(&dir),
        &document,
        &std::collections::BTreeMap::new(),
    )
    .expect("the Primmel package resolves into lock entries");
    let entry = &entries["primmel"];
    assert_eq!(entry.profile.as_deref(), Some("primmel"));
    assert_eq!(entry.edition.as_deref(), Some("1.0"));
    assert!(entry.checksum.starts_with("sha3-256:"));
    let text = selagraph::registry::lockfile_text(std::path::Path::new("selagraph.lock"), &entries)
        .expect("the lockfile serializes");
    assert!(text.contains("profile: primmel"), "{text}");
    assert!(
        text.contains("edition: '1.0'")
            || text.contains("edition: \"1.0\"")
            || text.contains("edition: 1.0"),
        "{text}"
    );
    let lock_path = dir.join("selagraph.lock");
    selagraph::registry::write_lockfile(&lock_path, &entries).expect("the lockfile writes");
    let reread = selagraph::registry::read_lockfile(&lock_path).expect("the lockfile reads");
    assert_eq!(reread["primmel"].profile.as_deref(), Some("primmel"));
    assert_eq!(reread["primmel"].edition.as_deref(), Some("1.0"));
    // The model's canonical LML text round-trips.
    let parsed_model = CanonicalLml::parse(model).expect("the model parses");
    assert!(parsed_model.is_fixed_point());
    remove_dir(&dir);
}

fn remove_dir(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

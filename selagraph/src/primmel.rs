//! Primmel profile embedding (selagraph/selagraph-rs#163).
//!
//! Primmel owns executable smart-standards semantics: requirements, limits,
//! OCL constraints, conformance tests, verdicts, evidence, processes, state
//! machines, forms, subjects, fragments and passports. Selagraph embeds the
//! Primmel canonical LML profile model as an external model library — exactly
//! like Relaton, Glossarist, PubID or UnitsML — and never reimplements its
//! executable semantics.
//!
//! The profile model is a canonical LML model in the `primmel` namespace
//! (`urn:primmel:vocab:`), published through:
//!
//! * the built-in module `primmel` (so `use primmel` loads its classes into
//!   the vocabulary and `types.available` / `model.describe` see them);
//! * a canonical LML file (`PRIMMEL_PROFILE_MODEL`) imported through the
//!   ordinary `use primmel from "…"` path or the model registry;
//! * the profile manifest ([`manifest`]) declaring the external evaluator
//!   (`external:primmel`) and its constructs.
//!
//! A document may fill and reference Primmel typed nodes. Primmel-only
//! constructs are preserved as typed graph data with their source provenance
//! ([`preserved_constructs`]); where a construct needs executable semantics
//! Selagraph reports [`SG-Profile-004`] and delegates to the external
//! evaluator ([`crate::evaluator`]) — it never fabricates a verdict.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use lutaml_rs::lml::LmlRuntime;
use serde_json::{json, Value as Json};

use crate::core::{Diagnostic, Document, Node, Value};
use crate::lml::{ModuleSchema, Vocabulary};
use crate::profile::{
    ProfileManifest, PRIMMEL_EVALUATOR, PRIMMEL_PROFILE_NAME, PRIMMEL_PROFILE_PREFIX,
    PRIMMEL_PROFILE_URI, PRIMMEL_PROFILE_VERSION,
};

/// The canonical LML Primmel profile model embedded by the engine.
pub const PRIMMEL_PROFILE_MODEL: &str = r#"lml "1.0"

models primmel version "1.0" {
  namespace primmel {
    uri "urn:primmel:vocab:"
    prefix "primmel"
  }

  class Profile {
    definition "The manifest of the Primmel profile."
    attribute name, String
    attribute version, String
    attribute namespace, String
    attribute uri, String
    attribute evaluator, String
    attribute constructs, String
  }

  enum RequirementLevel {
    value mandatory
    value recommended
    value permitted
    value prohibited
  }

  enum VerdictStatus {
    value pass
    value fail
    value inconclusive
    value waived
  }

  enum LimitOperator {
    value lt
    value lte
    value gt
    value gte
    value eq
    value ne
  }

  class Subject {
    definition "The subject a requirement, limit or test applies to."
    attribute id, String
    attribute name, String
    attribute kind, String
  }

  class Requirement {
    definition "An executable requirement: its text, level, subject and condition."
    attribute id, String
    attribute title, String
    attribute text, String
    attribute level, RequirementLevel
    attribute subject, String
    attribute condition, String
    attribute derived_from, String
  }

  class Limit {
    definition "A measurable limit on a subject."
    attribute id, String
    attribute metric, String
    attribute operator, LimitOperator
    attribute value, Float
    attribute unit, String
    attribute tolerance, Float
    attribute subject, String
  }

  class OclConstraint {
    definition "An OCL constraint attached to a context."
    attribute id, String
    attribute context, String
    attribute expression, String
    attribute message, String
  }

  class ConformanceTest {
    definition "A conformance test for a requirement or limit."
    attribute id, String
    attribute requirement, String
    attribute input, String
    attribute expected, String
    attribute method, String
  }

  class Evidence {
    definition "Evidence supporting or refuting a verdict."
    attribute id, String
    attribute kind, String
    attribute artifact, String
    attribute hash, String
    attribute source, String
  }

  class Verdict {
    definition "The verdict of a conformance test, with its evidence."
    attribute id, String
    attribute test, String
    attribute status, VerdictStatus
    attribute evidence, String
    attribute rationale, String
  }

  class Process {
    definition "An executable process: its steps and transitions."
    attribute id, String
    attribute name, String
    attribute steps, String
    attribute states, String
  }

  class StateMachine {
    definition "A state machine with its initial state and transitions."
    attribute id, String
    attribute states, String
    attribute initial_state, String
    attribute transition, String
  }

  class Form {
    definition "A form: its fields and submission binding."
    attribute id, String
    attribute title, String
    attribute fields, String
    attribute submission, String
  }

  class Fragment {
    definition "A reusable fragment of a Primmel package."
    attribute id, String
    attribute body, String
    attribute source, String
  }

  class Passport {
    definition "A subject passport: its subject, assertions, issuer and verdict."
    attribute id, String
    attribute subject, String
    attribute assertions, String
    attribute issued_by, String
    attribute issued_at, String
    attribute verdict, String
  }
}
"#;

/// The Primmel profile manifest: the `primmel::Profile` instance naming the
/// external evaluator.
pub fn manifest() -> ProfileManifest {
    ProfileManifest {
        name: PRIMMEL_PROFILE_NAME.to_string(),
        version: PRIMMEL_PROFILE_VERSION.to_string(),
        namespace: PRIMMEL_PROFILE_PREFIX.to_string(),
        uri: PRIMMEL_PROFILE_URI.to_string(),
        evaluator: PRIMMEL_EVALUATOR.to_string(),
        constructs: [
            "classes",
            "enums",
            "instances",
            "expressions",
            "requirements",
            "limits",
            "ocl-constraints",
            "conformance-tests",
            "verdicts",
            "evidence",
            "processes",
            "state-machines",
            "forms",
            "subjects",
            "fragments",
            "passports",
        ]
        .iter()
        .map(|name| name.to_string())
        .collect(),
    }
}

/// The classes of the Primmel profile that carry executable semantics Selagraph
/// delegates to the Primmel kernel.
pub const EXECUTABLE_CONSTRUCTS: &[&str] = &[
    "requirement",
    "limit",
    "ocl-constraint",
    "conformance-test",
    "verdict",
    "evidence",
    "process",
    "state-machine",
    "form",
    "passport",
    "expression",
];

/// The parsed Primmel model schema (cached).
pub fn module_schema() -> ModuleSchema {
    static SCHEMA: OnceLock<ModuleSchema> = OnceLock::new();
    SCHEMA
        .get_or_init(|| {
            let runtime = LmlRuntime::from_lml(PRIMMEL_PROFILE_MODEL)
                .expect("the embedded Primmel canonical LML model parses");
            let mut schema = crate::lml::module_from_runtime(PRIMMEL_PROFILE_PREFIX, &runtime);
            schema.original_source = Some(PRIMMEL_PROFILE_MODEL.to_string());
            schema
        })
        .clone()
}

/// The Primmel built-in module entry.
pub fn builtin_module() -> crate::modules::BuiltinModule {
    crate::modules::BuiltinModule {
        name: PRIMMEL_PROFILE_PREFIX.to_string(),
        schema: Some(module_schema()),
        regions: Default::default(),
    }
}

/// Whether a model source declares the Primmel profile: a `primmel` namespace
/// declaration, a `require "primmel/…"` line, or the `urn:primmel:vocab:` URI.
pub fn source_declares_primmel(source: &str) -> bool {
    source.contains("urn:primmel:vocab:")
        || source.contains("require \"primmel")
        || source.contains("namespace primmel")
}

/// Whether a type value belongs to the Primmel profile (`primmel.*`).
pub fn is_primmel_type(type_value: &str) -> bool {
    type_value == PRIMMEL_PROFILE_PREFIX
        || type_value.starts_with(&format!("{PRIMMEL_PROFILE_PREFIX}."))
}

/// Whether a Primmel type value names an executable construct whose semantics
/// belong to the Primmel kernel.
pub fn is_executable_type(type_value: &str) -> bool {
    let leaf = type_value.rsplit('.').next().unwrap_or(type_value);
    EXECUTABLE_CONSTRUCTS.contains(&leaf)
}

/// A Primmel-only construct preserved in a document graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreservedConstruct {
    /// The type value (`primmel.requirement`).
    pub type_value: String,
    /// The path of the node in the graph.
    pub path: String,
    /// The node identifier, where it carries one.
    pub id: Option<String>,
    /// The source span the node came from, where known.
    pub span: Option<crate::core::Span>,
    /// The profile the construct belongs to (`primmel`).
    pub profile: String,
    /// Whether its executable semantics are delegated to the Primmel kernel.
    pub delegated: bool,
}

/// The Primmel-only constructs of a document graph, in graph order, with their
/// provenance.
pub fn preserved_constructs(document: &Document) -> Vec<PreservedConstruct> {
    let mut out = Vec::new();
    walk(&document.root, "document", &mut out);
    out
}

fn walk(node: &Node, path: &str, out: &mut Vec<PreservedConstruct>) {
    if is_primmel_type(&node.type_value) {
        out.push(PreservedConstruct {
            type_value: node.type_value.clone(),
            path: path.to_string(),
            id: node.id.clone(),
            span: node.type_span.or(node.span),
            profile: PRIMMEL_PROFILE_PREFIX.to_string(),
            delegated: is_executable_type(&node.type_value),
        });
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (slot, value) in &node.slots {
        let child_path = format!("{path}.{slot}");
        walk_value(value, &child_path, &mut seen, out);
    }
    for (index, value) in node.content.iter().enumerate() {
        let child_path = format!("{path}.content[{index}]");
        walk_value(value, &child_path, &mut seen, out);
    }
}

fn walk_value(
    value: &Value,
    path: &str,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<PreservedConstruct>,
) {
    match value {
        Value::Node(child) => walk(child, path, out),
        Value::List(items) => {
            for (index, item) in items.iter().enumerate() {
                walk_value(item, &format!("{path}[{index}]"), seen, out);
            }
        }
        Value::Map(map) => {
            for (key, item) in map {
                if seen.insert(format!("{path}.{key}")) {
                    walk_value(item, &format!("{path}.{key}"), seen, out);
                }
            }
        }
        _ => {}
    }
}

/// The capability diagnostics of the Primmel nodes of a document: every
/// Primmel-only construct is preserved, and every executable construct is
/// delegated (`SG-Profile-004`) rather than silently evaluated.
pub fn validate_profile_nodes(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    for construct in preserved_constructs(document) {
        if !construct.delegated {
            continue;
        }
        diagnostics.push(Diagnostic {
            constraint: Some(format!(
                "profile: primmel; evaluator {}",
                PRIMMEL_EVALUATOR
            )),
            suggestion: Some(
                "Run the Primmel evaluator adapter (`selagraph evaluator`) to execute this construct."
                    .to_string(),
            ),
            code: "SG-Profile-004".to_string(),
            path: construct.path.clone(),
            slot: Some("type".to_string()),
            value: Some(construct.type_value.clone()),
            message: format!(
                "the Primmel construct `{}` is preserved and delegated to the external evaluator `{PRIMMEL_EVALUATOR}`; Selagraph does not execute Primmel semantics",
                construct.type_value
            ),
            span: construct.span,
        });
    }
}

/// A JSON capability report of the Primmel profile and the Primmel constructs a
/// document carries.
pub fn capability_report(document: Option<&Document>) -> Json {
    let constructs = document.map(preserved_constructs).unwrap_or_default();
    let evaluator = crate::evaluator::evaluator_available(PRIMMEL_EVALUATOR);
    json!({
        "profile": manifest().to_json(),
        "evaluator": PRIMMEL_EVALUATOR,
        "evaluator_available": evaluator,
        "delegated": true,
        "native_semantics": false,
        "constructs_in_document": constructs.iter().map(|construct| json!({
            "type": construct.type_value,
            "path": construct.path,
            "id": construct.id,
            "delegated": construct.delegated,
            "profile": construct.profile,
        })).collect::<Vec<_>>(),
        "diagnostics": if evaluator { Vec::<Json>::new() } else {
            vec![json!({
                "code": "SG-Evaluator-001",
                "message": format!("the semantics provider `{PRIMMEL_EVALUATOR}` is unavailable; Primmel constructs are preserved, not evaluated"),
            })]
        },
    })
}

/// The vocabulary that includes the Primmel profile classes (for callers that
/// want the Primmel types without loading a document).
pub fn vocabulary() -> Vocabulary {
    let mut vocabulary = Vocabulary::default();
    vocabulary
        .modules
        .insert(PRIMMEL_PROFILE_PREFIX.to_string(), module_schema());
    vocabulary.resolve_inheritance();
    vocabulary
}

/// Whether a module schema declares the Primmel profile.
pub fn schema_is_primmel(schema: &ModuleSchema) -> bool {
    schema
        .namespaces
        .values()
        .any(|namespace| namespace.uri.as_deref() == Some(PRIMMEL_PROFILE_URI))
        || schema
            .original_source
            .as_deref()
            .is_some_and(source_declares_primmel)
}

/// The lockfile pin metadata of a Primmel package: the profile, edition and
/// source hash. Returned as JSON for the registry/lockfile surface.
pub fn package_pin(version: &str, location: &str, checksum: &str) -> Json {
    json!({
        "profile": PRIMMEL_PROFILE_PREFIX,
        "namespace_uri": PRIMMEL_PROFILE_URI,
        "edition": PRIMMEL_PROFILE_VERSION,
        "version": version,
        "location": location,
        "source_hash": checksum,
        "evaluator": PRIMMEL_EVALUATOR,
    })
}

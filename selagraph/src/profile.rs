//! Canonical LML profiles (selagraph/selagraph-rs#162-#164).
//!
//! A profile is a versioned canonical LML model in its own namespace. The
//! interchange contract is:
//!
//! * a **profile model** is a canonical LML model file (`lml "1.0"`, a
//!   `models` block, namespaces, classes, enums, attributes, instances);
//! * a **profile manifest** is a canonical LML instance of the class
//!   `<prefix>::Profile` carrying `name`, `version`, `namespace`, `uri`,
//!   `evaluator` and `constructs`;
//! * a **document** declares the profile namespace (`namespace <prefix> { … }`)
//!   and requires a version (`require "<profile>/<version>"`).
//!
//! Two profiles are built in:
//!
//! * `selm` (`https://www.selagraph.org/ns/selm#`) — the Selagraph profile for
//!   regions, profiles, types, templates, views, assertions, surfaces, data,
//!   security, evaluation and projection directives;
//! * `primmel` (`urn:primmel:vocab:`) — the Primmel profile for executable
//!   smart-standards semantics (requirements, limits, OCL, conformance tests,
//!   verdicts, evidence, processes, state machines, forms, subjects and
//!   passports). Selagraph embeds this model and never reimplements its
//!   semantics; the manifest names the external evaluator.
//!
//! A profile that is not known is never reinterpreted: its requirement is
//! reported as foreign (`SG-Profile-003`) and its canonical LML graph is
//! preserved losslessly. A malformed manifest is `SG-Profile-001`; a
//! requirement whose version the manifest does not satisfy is
//! `SG-Profile-002`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use lutaml_rs::lml::{
    format_canonical, parse_lml, LmlAttribute, LmlDocument, LmlInstance, LmlLiteral,
};
use serde_json::{json, Value as Json};

use crate::canonical_lml::{diagnostic_json, lml_error_diagnostic, CanonicalLml};
use crate::core::Diagnostic;

/// The prefix of the Selagraph profile.
pub const SELM_PROFILE_PREFIX: &str = "selm";
/// The namespace URI of the Selagraph profile.
pub const SELM_PROFILE_URI: &str = "https://www.selagraph.org/ns/selm#";
/// The profile name of the Selagraph profile.
pub const SELM_PROFILE_NAME: &str = "selm";
/// The version of the Selagraph profile.
pub const SELM_PROFILE_VERSION: &str = "1.0";
/// The evaluator the Selagraph profile names: the engine itself.
pub const SELM_EVALUATOR: &str = "selagraph";

/// The construct names the published `selm` profile model declares (the
/// `ConstructKind` enum of `models/selm/1.0/model.selm`).
pub const SELM_MODEL_CONSTRUCTS: &[&str] = &[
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
];

/// The construct names the published `selm` profile manifest declares (the
/// `constructs` of `registry/selm/1.0/manifest.lml`): every construct of the
/// model's `ConstructKind` enum, including `annotation`.
pub const SELM_PROFILE_CONSTRUCTS: &[&str] = SELM_MODEL_CONSTRUCTS;

/// The construct names the published `primmel` profile model declares (the
/// `ConstructKind` enum of `models/primmel/1.0/model.selm`).
pub const PRIMMEL_PROFILE_CONSTRUCTS: &[&str] = &[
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
];

/// The prefix of the Primmel profile.
pub const PRIMMEL_PROFILE_PREFIX: &str = "primmel";
/// The namespace URI of the Primmel profile.
pub const PRIMMEL_PROFILE_URI: &str = "urn:primmel:vocab:";
/// The profile name of the Primmel profile.
pub const PRIMMEL_PROFILE_NAME: &str = "primmel";
/// The version of the Primmel profile.
pub const PRIMMEL_PROFILE_VERSION: &str = "1.0";
/// The evaluator the Primmel profile manifest names: the external Primmel
/// kernel (`primmel`, the reserved evaluator of `urn:primmel:vocab:`).
pub const PRIMMEL_EVALUATOR: &str = "primmel";

/// The legacy provider identifier the evaluator adapter still accepts for the
/// Primmel kernel (`external:primmel`).
pub const PRIMMEL_EVALUATOR_ALIAS: &str = "external:primmel";

/// The Selagraph profile model as canonical LML: the published model bytes of
/// `registry/selm/1.0/model.selm` (mirrored in `models/selm/1.0/model.selm`
/// of the conformance suite). It declares the `Profile` manifest, the
/// Selagraph authoring-lens classes (`ProfileBlock`, `Class`, `ContentModel`,
/// `Param`, `Function`, `Config`, `ConfigOption`, `Meta`, `MetaSlot`,
/// `Shorthand`, `SurfaceMember`) and the shared extension classes (`Node`,
/// `Slot`, `Region`, `Template`, `View`, `Rule`, `Assertion`, `Surface`,
/// `Projection`, `Data`, `Security`, `Evaluation`, `Annotation`) in the
/// `selm` namespace, together with the `ConstructKind` and `Role` enums. The
/// `Class` class carries the `acyclic` attribute: the reference slots whose
/// chains the class forbids to cycle (Extension 1, *Constraints*; Extension
/// 12, *The Selagraph profile model*), whose native surface is
/// `acyclic: [slot, …]` in a profile class block.
pub const SELM_PROFILE_MODEL: &str = r#"lml "1.0"

models Selm version "1.0" {
  namespace selm {
    uri "https://www.selagraph.org/ns/selm#"
    prefix selm
  }

  class Profile {
    attribute name {
      type String
      cardinality 1
    }

    attribute version {
      type String
      cardinality 1
    }

    attribute namespace {
      type String
      cardinality 1
    }

    attribute uri {
      type String
      cardinality 1
    }

    attribute evaluator {
      type String
      cardinality 1
    }

    attribute constructs {
      type ConstructKind
      cardinality 0..n
    }
  }

  class ProfileBlock {
    attribute name {
      type String
      cardinality 1
    }

    attribute projection {
      type Projection
      cardinality 0..n
    }

    attribute class {
      type Class
      cardinality 0..n
    }

    attribute function {
      type Function
      cardinality 0..n
    }

    attribute template_decl {
      type Template
      cardinality 0..n
    }

    attribute view {
      type View
      cardinality 0..n
    }

    attribute assertion {
      type Assertion
      cardinality 0..n
    }

    attribute surface {
      type Surface
      cardinality 0..n
    }

    attribute config, Config

    attribute meta, Meta

    attribute shorthand {
      type Shorthand
      cardinality 0..n
    }

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class Class {
    attribute name {
      type String
      cardinality 1
    }

    attribute parent, String

    attribute role, Role

    attribute content, ContentModel

    attribute kind {
      type String
      cardinality 0..n
    }

    attribute nature {
      type String
      cardinality 0..n
    }

    attribute layer {
      type String
      cardinality 0..n
    }

    attribute attributes, String

    attribute acyclic {
      type String
      cardinality 0..n
    }

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class ContentModel {
    attribute requires {
      type String
      cardinality 0..n
    }

    attribute allows {
      type String
      cardinality 0..n
    }

    attribute title, String
  }

  class Param {
    attribute name {
      type String
      cardinality 1
    }

    attribute type_name, String

    attribute default, String
  }

  class Function {
    attribute name {
      type String
      cardinality 1
    }

    attribute body {
      type String
      cardinality 1
    }

    attribute returns, String

    attribute param {
      type Param
      cardinality 0..n
    }

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class Node {
    attribute type {
      type String
      cardinality 1
    }

    attribute id, String

    attribute title, String

    attribute locale, String

    attribute role, Role

    attribute slots {
      type Slot
      cardinality 0..n
    }

    attribute parent, Node
  }

  class Slot {
    attribute name {
      type String
      cardinality 1
    }

    attribute value, String
  }

  class Region {
    attribute name {
      type String
      cardinality 1
    }

    attribute title, String

    attribute locale, String

    attribute titles, String

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class Template {
    attribute name {
      type String
      cardinality 1
    }

    attribute target, String

    attribute slots {
      type String
      cardinality 0..n
    }

    attribute body, String

    attribute returns, String

    attribute param {
      type Param
      cardinality 0..n
    }

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class View {
    attribute name {
      type String
      cardinality 1
    }

    attribute show, String

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class Rule {
    attribute name {
      type String
      cardinality 1
    }

    attribute expression {
      type String
      cardinality 1
    }
  }

  class Assertion {
    attribute expression {
      type String
      cardinality 1
    }

    attribute message, String

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class Surface {
    attribute name {
      type String
      cardinality 1
    }

    attribute parse, String

    attribute render, String

    attribute member {
      type SurfaceMember
      cardinality 0..n
    }

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class SurfaceMember {
    attribute name {
      type String
      cardinality 1
    }

    attribute value, String
  }

  class Projection {
    attribute name {
      type String
      cardinality 1
    }

    attribute target {
      type String
      cardinality 1
    }

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class Data {
    attribute name {
      type String
      cardinality 1
    }

    attribute format, String

    attribute schema, String

    attribute source, String
  }

  class Security {
    attribute classification, String

    attribute algorithm, String
  }

  class Evaluation {
    attribute mode, String

    attribute budget, String
  }

  class Annotation {
    attribute target, String

    attribute kind, String

    attribute text, String
  }

  class Config {
    attribute option {
      type ConfigOption
      cardinality 0..n
    }

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class ConfigOption {
    attribute key {
      type String
      cardinality 1
    }

    attribute value, String

    attribute default, String
  }

  class Meta {
    attribute slot {
      type MetaSlot
      cardinality 0..n
    }

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  class MetaSlot {
    attribute name {
      type String
      cardinality 1
    }

    attribute type_name, String
  }

  class Shorthand {
    attribute name {
      type String
      cardinality 1
    }

    attribute value, String

    attribute description, String

    attribute since, String

    attribute deprecated_version, String

    attribute deprecated_replacement, String
  }

  enum ConstructKind {
    value document

    value node

    value slot

    value region

    value profile

    value template

    value view

    value rule

    value assertion

    value surface

    value projection

    value data

    value security

    value evaluation

    value annotation
  }

  enum Role {
    value section

    value block

    value inline

    value list

    value table

    value row

    value cell
  }
}
"#;

/// A profile manifest: the canonical LML instance of `<prefix>::Profile`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileManifest {
    /// The profile name (`selagraph`, `primmel`).
    pub name: String,
    /// The profile version (`1.0`).
    pub version: String,
    /// The namespace prefix the profile declares (`selm`, `primmel`).
    pub namespace: String,
    /// The namespace URI of the profile.
    pub uri: String,
    /// The semantics evaluator the profile names (`selagraph`, `primmel`).
    pub evaluator: String,
    /// The construct names the profile declares.
    pub constructs: Vec<String>,
}

impl ProfileManifest {
    /// The built-in Selagraph profile manifest.
    pub fn selm() -> Self {
        ProfileManifest {
            name: SELM_PROFILE_NAME.to_string(),
            version: SELM_PROFILE_VERSION.to_string(),
            namespace: SELM_PROFILE_PREFIX.to_string(),
            uri: SELM_PROFILE_URI.to_string(),
            evaluator: SELM_EVALUATOR.to_string(),
            constructs: SELM_PROFILE_CONSTRUCTS
                .iter()
                .map(|name| name.to_string())
                .collect(),
        }
    }

    /// The built-in Primmel profile manifest.
    pub fn primmel() -> Self {
        crate::primmel::manifest()
    }

    /// The instance type of the manifest: `<prefix>::Profile`.
    pub fn instance_type(&self) -> String {
        format!("{}::Profile", self.namespace)
    }

    /// Whether the profile delegates executable semantics to an external
    /// evaluator rather than executing them natively.
    pub fn delegates_semantics(&self) -> bool {
        self.evaluator != SELM_EVALUATOR
    }

    /// Validate the manifest: required fields, version, namespace, URI,
    /// evaluator and construct names, including the reserved namespace URI
    /// and the construct set of a built-in profile model. Every defect is
    /// `SG-Profile-001`.
    pub fn validate(&self) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        let mut defect = |slot: &str, value: &str, message: String| {
            diagnostics.push(profile_diagnostic(
                "SG-Profile-001",
                slot,
                Some(value),
                message,
            ));
        };
        if self.name.trim().is_empty() {
            defect(
                "name",
                &self.name,
                "the profile manifest has no `name`".to_string(),
            );
        }
        if !valid_version(&self.version) {
            defect(
                "version",
                &self.version,
                format!(
                    "the profile manifest version `{}` is not a dotted numeric version",
                    self.version
                ),
            );
        }
        if !valid_prefix(&self.namespace) {
            defect(
                "namespace",
                &self.namespace,
                format!(
                    "the profile manifest namespace `{}` is not a lowercase prefix",
                    self.namespace
                ),
            );
        }
        if !self.uri.contains(':') || !self.uri.ends_with(['#', '/', ':']) {
            defect(
                "uri",
                &self.uri,
                format!(
                    "the profile manifest URI `{}` is not an absolute namespace URI",
                    self.uri
                ),
            );
        }
        if self.evaluator.trim().is_empty() {
            defect(
                "evaluator",
                &self.evaluator,
                "the profile manifest names no `evaluator`".to_string(),
            );
        }
        if self.constructs.is_empty() {
            defect(
                "constructs",
                "",
                "the profile manifest declares no `constructs`".to_string(),
            );
        }
        let mut seen = BTreeSet::new();
        for construct in &self.constructs {
            if construct.trim().is_empty()
                || !construct
                    .chars()
                    .all(|character| character.is_ascii_lowercase() || character == '-')
            {
                defect(
                    "constructs",
                    construct,
                    format!("the profile construct name `{construct}` is not a kebab-case name"),
                );
            }
            if !seen.insert(construct.clone()) {
                defect(
                    "constructs",
                    construct,
                    format!("the profile construct `{construct}` is declared twice"),
                );
            }
        }
        if let Some(uri) = reserved_uri(&self.namespace) {
            if self.uri != uri {
                defect(
                    "uri",
                    &self.uri,
                    format!(
                        "the profile manifest URI `{}` is not the reserved namespace URI `{uri}` for `{}`",
                        self.uri, self.namespace
                    ),
                );
            }
        }
        if let Some(constructs) = reserved_constructs(&self.namespace) {
            for construct in &self.constructs {
                if !constructs.contains(&construct.as_str()) {
                    defect(
                        "constructs",
                        construct,
                        format!(
                            "the profile construct `{construct}` is not declared by the `{}` profile model",
                            self.namespace
                        ),
                    );
                }
            }
        }
        if let Some(expected) = reserved_evaluator(&self.namespace) {
            if self.evaluator != expected {
                defect(
                    "evaluator",
                    &self.evaluator,
                    format!(
                        "the profile manifest evaluator `{}` is not the reserved evaluator `{expected}` for `{}`",
                        self.evaluator, self.namespace
                    ),
                );
            }
        }
        diagnostics
    }

    /// The canonical LML instance of the manifest.
    pub fn to_instance(&self) -> LmlInstance {
        let mut attributes = vec![
            literal_attribute("name", LmlLiteral::string(self.name.clone())),
            literal_attribute("version", LmlLiteral::string(self.version.clone())),
            literal_attribute("namespace", LmlLiteral::string(self.namespace.clone())),
            literal_attribute("uri", LmlLiteral::string(self.uri.clone())),
            literal_attribute("evaluator", LmlLiteral::string(self.evaluator.clone())),
        ];
        attributes.push(LmlAttribute {
            name: Some("constructs".to_string()),
            value: Some(LmlLiteral::array(
                self.constructs
                    .iter()
                    .map(|construct| LmlLiteral::string(construct.clone()))
                    .collect(),
            )),
            ..Default::default()
        });
        LmlInstance {
            name: Some(self.name.clone()),
            r#type: Some(self.instance_type()),
            attributes,
            ..Default::default()
        }
    }

    /// The manifest as a canonical LML document: `require "<profile>/<version>"`
    /// and the `<prefix>::Profile "<name>"` instance, the published manifest
    /// form.
    pub fn to_document(&self) -> LmlDocument {
        LmlDocument {
            lml_version: Some(crate::canonical_lml::LML_VERSION.to_string()),
            requires: vec![format!("{}/{}", self.name, self.version)],
            instance: Some(Box::new(self.to_instance())),
            ..Default::default()
        }
    }

    /// The manifest as canonical LML text (deterministic fixed point).
    pub fn to_lml(&self) -> String {
        format_canonical(&self.to_document())
    }

    /// Parse a profile manifest from canonical LML text.
    pub fn from_lml(source: &str) -> Result<Self, Vec<Diagnostic>> {
        let document = parse_lml(source).map_err(|error| vec![lml_error_diagnostic(&error)])?;
        Self::from_document(&document)
    }

    /// Find and read the `<prefix>::Profile` instance of a canonical LML
    /// document.
    pub fn from_document(document: &LmlDocument) -> Result<Self, Vec<Diagnostic>> {
        let instances: Vec<&LmlInstance> = std::iter::once(document.instance.as_deref())
            .flatten()
            .chain(
                document
                    .instances
                    .iter()
                    .flat_map(|collection| collection.instances.iter()),
            )
            .collect();
        let profile = instances.into_iter().find(|instance| {
            instance
                .r#type
                .as_deref()
                .is_some_and(|kind| kind == "Profile" || kind.ends_with("::Profile"))
        });
        let Some(instance) = profile else {
            return Err(vec![profile_diagnostic(
                "SG-Profile-001",
                "instance",
                None,
                "the document carries no `<prefix>::Profile` manifest instance".to_string(),
            )]);
        };
        let manifest = Self::from_instance(instance)?;
        let mut diagnostics = manifest.validate();
        if diagnostics.is_empty() {
            Ok(manifest)
        } else {
            diagnostics.retain(|diagnostic| diagnostic.code == "SG-Profile-001");
            Err(diagnostics)
        }
    }

    /// Read a manifest instance: `name`, `version`, `namespace`, `uri`,
    /// `evaluator` and `constructs`.
    pub fn from_instance(instance: &LmlInstance) -> Result<Self, Vec<Diagnostic>> {
        let mut diagnostics = Vec::new();
        let mut string = |slot: &str| -> Result<String, ()> {
            match attribute_string(instance, slot) {
                Some(value) => Ok(value),
                None => {
                    diagnostics.push(profile_diagnostic(
                        "SG-Profile-001",
                        slot,
                        None,
                        format!("the profile manifest has no `{slot}` attribute"),
                    ));
                    Err(())
                }
            }
        };
        let name = string("name").unwrap_or_default();
        let version = string("version").unwrap_or_default();
        let namespace = attribute_string(instance, "namespace")
            .or_else(|| {
                instance
                    .r#type
                    .as_deref()
                    .and_then(|kind| kind.split_once("::").map(|(prefix, _)| prefix.to_string()))
            })
            .unwrap_or_default();
        let uri = string("uri").unwrap_or_default();
        let evaluator = string("evaluator").unwrap_or_default();
        let constructs = attribute_strings(instance, "constructs");
        let instance_type = instance.r#type.clone().unwrap_or_default();
        if !namespace.is_empty()
            && !instance_type.is_empty()
            && instance_type != format!("{namespace}::Profile")
        {
            diagnostics.push(profile_diagnostic(
                "SG-Profile-001",
                "type",
                Some(&instance_type),
                format!(
                    "the profile manifest instance type `{instance_type}` is not `{namespace}::Profile`"
                ),
            ));
        }
        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }
        let manifest = ProfileManifest {
            name,
            version,
            namespace,
            uri,
            evaluator,
            constructs,
        };
        let diagnostics = manifest.validate();
        if diagnostics.is_empty() {
            Ok(manifest)
        } else {
            Err(diagnostics)
        }
    }

    /// The JSON description of the manifest.
    pub fn to_json(&self) -> Json {
        json!({
            "name": self.name,
            "version": self.version,
            "namespace": self.namespace,
            "uri": self.uri,
            "evaluator": self.evaluator,
            "constructs": self.constructs,
            "instance_type": self.instance_type(),
            "delegates_semantics": self.delegates_semantics(),
        })
    }
}

fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

fn valid_prefix(prefix: &str) -> bool {
    let mut chars = prefix.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    chars.all(|character| {
        character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
    })
}

/// The reserved namespace URI of a built-in profile prefix, where the prefix
/// is reserved.
pub fn reserved_uri(prefix: &str) -> Option<&'static str> {
    match prefix {
        SELM_PROFILE_PREFIX => Some(SELM_PROFILE_URI),
        PRIMMEL_PROFILE_PREFIX => Some(PRIMMEL_PROFILE_URI),
        _ => None,
    }
}

/// The construct names the published profile model of a built-in profile
/// prefix declares (its `ConstructKind` enum), where the prefix is reserved.
pub fn reserved_constructs(prefix: &str) -> Option<&'static [&'static str]> {
    match prefix {
        SELM_PROFILE_PREFIX => Some(SELM_MODEL_CONSTRUCTS),
        PRIMMEL_PROFILE_PREFIX => Some(PRIMMEL_PROFILE_CONSTRUCTS),
        _ => None,
    }
}

/// The reserved evaluator of a built-in profile prefix, where the prefix is
/// reserved (`selm` → `selagraph`, `primmel` → `primmel`).
pub fn reserved_evaluator(prefix: &str) -> Option<&'static str> {
    match prefix {
        SELM_PROFILE_PREFIX => Some(SELM_EVALUATOR),
        PRIMMEL_PROFILE_PREFIX => Some(PRIMMEL_EVALUATOR),
        _ => None,
    }
}

/// A `require "<profile>/<version>"` declaration, split into its parts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileRequirement {
    /// The raw requirement text as written.
    pub raw: String,
    /// The profile name or prefix (`selm`, `primmel`).
    pub profile: String,
    /// The version constraint (`1.0`), empty where the requirement names none.
    pub version: String,
}

/// Parse `"<profile>/<version>"`; a bare profile name is admitted with an
/// empty version.
pub fn parse_requirement(raw: &str) -> ProfileRequirement {
    let raw = raw.trim().trim_matches('"').to_string();
    match raw.rsplit_once('/') {
        Some((profile, version)) if !profile.is_empty() && !version.is_empty() => {
            let profile = profile.to_string();
            let version = version.to_string();
            ProfileRequirement {
                raw,
                profile,
                version,
            }
        }
        _ => ProfileRequirement {
            profile: raw.clone(),
            version: String::new(),
            raw,
        },
    }
}

/// The profiles the engine knows, by prefix and by manifest name.
#[derive(Debug, Clone)]
pub struct ProfileRegistry {
    manifests: Vec<ProfileManifest>,
}

impl ProfileRegistry {
    /// The built-in registry: the Selagraph and Primmel profiles.
    pub fn builtin() -> Self {
        ProfileRegistry {
            manifests: vec![ProfileManifest::selm(), ProfileManifest::primmel()],
        }
    }

    /// Every manifest, in declaration order.
    pub fn manifests(&self) -> &[ProfileManifest] {
        &self.manifests
    }

    /// The manifest of a profile, by prefix (`selm`, `primmel`) or by its
    /// manifest name (`selagraph`, `primmel`).
    pub fn manifest(&self, name_or_prefix: &str) -> Option<&ProfileManifest> {
        self.manifests.iter().find(|manifest| {
            manifest.namespace == name_or_prefix
                || manifest.name == name_or_prefix
                || manifest.instance_type() == name_or_prefix
        })
    }

    /// Resolve a requirement to a built-in manifest, or report a diagnostic:
    /// `SG-Profile-003` for a foreign profile whose semantics are refused,
    /// `SG-Profile-002` for a version the manifest does not satisfy.
    pub fn resolve(
        &self,
        requirement: &ProfileRequirement,
    ) -> Result<&ProfileManifest, Diagnostic> {
        let Some(manifest) = self.manifest(&requirement.profile) else {
            return Err(profile_diagnostic(
                "SG-Profile-003",
                "require",
                Some(&requirement.raw),
                format!(
                    "the foreign profile `{}` is preserved losslessly and its semantics are refused; Selagraph does not interpret it",
                    requirement.profile
                ),
            ));
        };
        if !requirement.version.is_empty()
            && !crate::registry::version_matches(&requirement.version, &manifest.version)
        {
            return Err(profile_diagnostic(
                "SG-Profile-002",
                "require",
                Some(&requirement.raw),
                format!(
                    "the profile `{}` requires version `{}`, but the engine provides {} `{}`",
                    requirement.profile, requirement.version, manifest.namespace, manifest.version
                ),
            ));
        }
        Ok(manifest)
    }

    /// Whether a requirement resolves to a built-in profile.
    pub fn knows(&self, requirement: &ProfileRequirement) -> bool {
        self.resolve(requirement).is_ok()
    }
}

/// The process-wide built-in profile registry.
pub fn registry() -> &'static ProfileRegistry {
    static REGISTRY: OnceLock<ProfileRegistry> = OnceLock::new();
    REGISTRY.get_or_init(ProfileRegistry::builtin)
}

/// Resolve a profile requirement against explicit manifests first (the
/// manifests a canonical LML interchange case loads), then the built-in
/// registry.
///
/// A foreign profile is `SG-Profile-003` (its data is preserved losslessly
/// and its semantics are refused); a requirement whose version the manifest
/// does not satisfy is `SG-Profile-002`; an empty requirement is
/// `SG-Profile-001`.
pub fn resolve_with<'a>(
    requirement: &ProfileRequirement,
    manifests: &'a [ProfileManifest],
) -> Result<&'a ProfileManifest, Diagnostic> {
    if requirement.profile.is_empty() {
        return Err(profile_diagnostic(
            "SG-Profile-001",
            "require",
            Some(&requirement.raw),
            "the profile requirement is empty".to_string(),
        ));
    }
    let manifest: Option<&'a ProfileManifest> = manifests
        .iter()
        .find(|manifest| {
            manifest.namespace == requirement.profile || manifest.name == requirement.profile
        })
        .or_else(|| registry().manifest(&requirement.profile));
    let Some(manifest) = manifest else {
        return Err(profile_diagnostic(
            "SG-Profile-003",
            "require",
            Some(&requirement.raw),
            format!(
                "the foreign profile `{}` is preserved losslessly and its semantics are refused; Selagraph does not interpret it",
                requirement.profile
            ),
        ));
    };
    if !requirement.version.is_empty()
        && !crate::registry::version_matches(&requirement.version, &manifest.version)
    {
        return Err(profile_diagnostic(
            "SG-Profile-002",
            "require",
            Some(&requirement.raw),
            format!(
                "the profile `{}` requires version `{}`, but the manifest provides {} `{}`",
                requirement.profile, requirement.version, manifest.namespace, manifest.version
            ),
        ));
    }
    Ok(manifest)
}

/// Validate the `require` declarations of an LML document.
pub fn validate_requires(requires: &[String]) -> Vec<Diagnostic> {
    let registry = registry();
    let mut diagnostics = Vec::new();
    for raw in requires {
        let requirement = parse_requirement(raw);
        if requirement.profile.is_empty() {
            diagnostics.push(profile_diagnostic(
                "SG-Profile-001",
                "require",
                Some(raw),
                "the profile requirement is empty".to_string(),
            ));
            continue;
        }
        if let Err(diagnostic) = registry.resolve(&requirement) {
            diagnostics.push(diagnostic);
        }
    }
    diagnostics
}

/// A namespace declared by a profile document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeclaredNamespace {
    /// The namespace name.
    pub name: Option<String>,
    /// The prefix.
    pub prefix: Option<String>,
    /// The namespace URI.
    pub uri: Option<String>,
}

/// A foreign profile requirement: its semantics are delegated, its canonical
/// LML graph preserved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignProfile {
    /// The requirement that named it.
    pub requirement: ProfileRequirement,
    /// Whether the canonical graph is preserved (always true).
    pub preserved: bool,
}

/// A profile-aware canonical LML document.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileDocument {
    /// The canonical LML document.
    pub canonical: CanonicalLml,
    /// The manifest, where the document is a manifest (or carries one).
    pub manifest: Option<ProfileManifest>,
    /// The `require` requirements of the document.
    pub requirements: Vec<ProfileRequirement>,
    /// The namespaces the document declares.
    pub namespaces: Vec<DeclaredNamespace>,
    /// Foreign profiles whose semantics are delegated.
    pub foreign: Vec<ForeignProfile>,
    /// The validation diagnostics, including delegated foreign profiles.
    pub diagnostics: Vec<Diagnostic>,
}

impl ProfileDocument {
    /// The canonical LML text (a lossless fixed point).
    pub fn to_canonical(&self) -> String {
        self.canonical.canonical.clone()
    }

    /// The JSON interchange report of the profile-aware document.
    pub fn report(&self) -> Json {
        json!({
            "canonical": self.canonical.canonical,
            "fixed_point": self.canonical.is_fixed_point(),
            "manifest": self.manifest.as_ref().map(ProfileManifest::to_json),
            "requirements": self.requirements.iter().map(|requirement| json!({
                "raw": requirement.raw,
                "profile": requirement.profile,
                "version": requirement.version,
                "known": registry().knows(requirement),
            })).collect::<Vec<_>>(),
            "namespaces": self.namespaces.iter().map(|namespace| json!({
                "name": namespace.name,
                "prefix": namespace.prefix,
                "uri": namespace.uri,
            })).collect::<Vec<_>>(),
            "foreign": self.foreign.iter().map(|foreign| json!({
                "profile": foreign.requirement.profile,
                "raw": foreign.requirement.raw,
                "preserved": foreign.preserved,
                "delegated": true,
            })).collect::<Vec<_>>(),
            "diagnostics": self.diagnostics.iter().map(diagnostic_json).collect::<Vec<_>>(),
            "ok": self.diagnostics.iter().all(|diagnostic| diagnostic.code != "SG-Profile-001" && diagnostic.code != "SG-Profile-002"),
        })
    }
}

/// Parse a profile-aware canonical LML document: the canonical LML graph, its
/// manifest (where present), its requirements and declared namespaces.
///
/// A syntax error is `Err` with `SG-Lml-001`; a foreign profile or an invalid
/// manifest is reported in [`ProfileDocument::diagnostics`] while the document
/// graph stays preserved.
pub fn parse_document(source: &str) -> Result<ProfileDocument, Vec<Diagnostic>> {
    let canonical = CanonicalLml::parse(source)?;
    let document = &canonical.document;
    let requirements: Vec<ProfileRequirement> = document
        .requires
        .iter()
        .map(|raw| parse_requirement(raw))
        .collect();
    let namespaces: Vec<DeclaredNamespace> = document
        .namespaces
        .iter()
        .map(|namespace| DeclaredNamespace {
            name: namespace.name.clone(),
            prefix: namespace.prefix.clone(),
            uri: namespace.uri.clone(),
        })
        .collect();
    let mut diagnostics = Vec::new();
    let mut foreign = Vec::new();
    let is_manifest = looks_like_manifest(document);
    for requirement in &requirements {
        match registry().resolve(requirement) {
            Ok(_) => {}
            Err(diagnostic) if diagnostic.code == "SG-Profile-003" => {
                foreign.push(ForeignProfile {
                    requirement: requirement.clone(),
                    preserved: true,
                });
                diagnostics.push(diagnostic);
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
        // A manifest is a root instance document (`require` and the
        // `<prefix>::Profile` instance); the published manifest declares no
        // `namespace` block, so the namespace check does not apply to it.
        if is_manifest {
            continue;
        }
        if let Some(manifest) = registry().manifest(&requirement.profile) {
            let declared = namespaces.iter().any(|namespace| {
                namespace.name.as_deref() == Some(manifest.namespace.as_str())
                    || namespace.prefix.as_deref() == Some(manifest.namespace.as_str())
            });
            if !declared {
                diagnostics.push(profile_diagnostic(
                    "SG-Profile-003",
                    "namespace",
                    Some(&requirement.raw),
                    format!(
                        "the document requires profile `{}` but declares no `namespace {}`",
                        requirement.raw, manifest.namespace
                    ),
                ));
            }
        }
    }
    let manifest = if is_manifest {
        match ProfileManifest::from_document(document) {
            Ok(manifest) => Some(manifest),
            Err(errors) => {
                diagnostics.extend(errors);
                None
            }
        }
    } else {
        None
    };
    diagnostics.extend(
        crate::canonical_lml::validate_document(document)
            .into_iter()
            .filter(|diagnostic| !diagnostic.code.starts_with("SG-Profile-")),
    );
    Ok(ProfileDocument {
        canonical,
        manifest,
        requirements,
        namespaces,
        foreign,
        diagnostics,
    })
}

fn looks_like_manifest(document: &LmlDocument) -> bool {
    std::iter::once(document.instance.as_deref())
        .flatten()
        .chain(
            document
                .instances
                .iter()
                .flat_map(|collection| collection.instances.iter()),
        )
        .any(|instance| {
            instance
                .r#type
                .as_deref()
                .is_some_and(|kind| kind == "Profile" || kind.ends_with("::Profile"))
        })
}

/// The JSON report of a profile manifest by name: its manifest, model and
/// capability information.
pub fn profile_info(name: &str) -> Option<Json> {
    let manifest = registry().manifest(name)?;
    Some(json!({
        "profile": manifest.to_json(),
        "manifest_lml": manifest.to_lml(),
        "model_lml": model_for(&manifest.namespace),
        "capabilities": capabilities_for(manifest),
    }))
}

/// The capability declaration of a profile: what the engine executes natively
/// and what it delegates.
pub fn capabilities_for(manifest: &ProfileManifest) -> Json {
    let evaluator_available = crate::evaluator::evaluator_available(&manifest.evaluator);
    json!({
        "profile": manifest.namespace,
        "evaluator": manifest.evaluator,
        "native": !manifest.delegates_semantics(),
        "delegated": manifest.delegates_semantics(),
        "evaluator_available": evaluator_available,
        "constructs": manifest.constructs,
        "diagnostic": if manifest.delegates_semantics() && !evaluator_available {
            Some("SG-Evaluator-001")
        } else {
            None
        },
    })
}

/// The published canonical LML model file of a profile, by prefix.
pub fn model_for(prefix: &str) -> Option<String> {
    match prefix {
        SELM_PROFILE_PREFIX => Some(SELM_PROFILE_MODEL.to_string()),
        PRIMMEL_PROFILE_PREFIX => Some(crate::primmel::PRIMMEL_PROFILE_MODEL.to_string()),
        _ => None,
    }
}

/// Every built-in profile manifest as JSON (for the `profile list` surface and
/// the MCP profile resource).
pub fn list_json() -> Json {
    let registry = registry();
    let profiles: Vec<Json> = registry
        .manifests()
        .iter()
        .map(|manifest| {
            json!({
                "profile": manifest.to_json(),
                "capabilities": capabilities_for(manifest),
            })
        })
        .collect();
    json!({
        "profiles": profiles,
        "count": profiles.len(),
    })
}

/// Validate a profile manifest text or a profile-aware canonical LML document.
/// Returns the JSON report.
pub fn validate_text(source: &str) -> Result<Json, Vec<Diagnostic>> {
    // A document may be a manifest, or contain a manifest plus requirements.
    let document = parse_document(source)?;
    if document.manifest.is_some() {
        return Ok(document.report());
    }
    if let Ok(manifest) = ProfileManifest::from_lml(source) {
        let diagnostics = manifest.validate();
        let ok = diagnostics.is_empty();
        return Ok(json!({
            "ok": ok,
            "manifest": manifest.to_json(),
            "diagnostics": diagnostics.iter().map(diagnostic_json).collect::<Vec<_>>(),
        }));
    }
    Ok(document.report())
}

pub(crate) fn profile_diagnostic(
    code: &str,
    slot: &str,
    value: Option<&str>,
    message: String,
) -> Diagnostic {
    Diagnostic {
        constraint: Some("canonical LML profile contract".to_string()),
        suggestion: None,
        code: code.to_string(),
        path: "profile".to_string(),
        slot: Some(slot.to_string()),
        value: value.map(str::to_string),
        message,
        span: None,
    }
}

/// Build an attribute holding a string literal.
pub(crate) fn literal_attribute(name: &str, value: LmlLiteral) -> LmlAttribute {
    LmlAttribute {
        name: Some(name.to_string()),
        value: Some(value),
        ..Default::default()
    }
}

/// Read a string attribute of a manifest instance.
fn attribute_string(instance: &LmlInstance, name: &str) -> Option<String> {
    instance
        .attributes
        .iter()
        .find(|attribute| attribute.name_str() == name)
        .and_then(|attribute| attribute.value.as_ref())
        .and_then(|literal| literal.as_str())
        .map(str::to_string)
}

/// Read a string-list attribute (an LML array literal).
fn attribute_strings(instance: &LmlInstance, name: &str) -> Vec<String> {
    instance
        .attributes
        .iter()
        .find(|attribute| attribute.name_str() == name)
        .and_then(|attribute| attribute.value.as_ref())
        .map(|literal| {
            literal
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_else(|| {
                    literal
                        .as_str()
                        .map(|text| vec![text.to_string()])
                        .unwrap_or_default()
                })
        })
        .unwrap_or_default()
}

/// The manifest fields as a map, for diagnostics and tooling.
pub fn manifest_field_map(manifest: &ProfileManifest) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert("name".to_string(), manifest.name.clone());
    map.insert("version".to_string(), manifest.version.clone());
    map.insert("namespace".to_string(), manifest.namespace.clone());
    map.insert("uri".to_string(), manifest.uri.clone());
    map.insert("evaluator".to_string(), manifest.evaluator.clone());
    map.insert("constructs".to_string(), manifest.constructs.join(","));
    map
}

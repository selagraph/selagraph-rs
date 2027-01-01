//! LML model schemas imported through lutaml-rs.
//!
//! A document imports a model schema with `use <module> from "<path>"` (Core
//! I, *Type values*; Extension 1, *The model file*). The model file is a
//! LutaML LML schema (`.lml`) or a Selagraph model file (`.selm`: LutaML LML
//! plus the Selagraph model extension).
//!
//! `lutaml-rs` parses the LML layer: this module hands the LutaML LML subset
//! to [`lutaml_rs::lml::LmlRuntime::from_lml`] and builds the vocabulary of
//! the document from the runtime's compiled model. No LML syntax is parsed
//! here. The Selagraph model extension — the `profile` and `region` blocks,
//! the `///` model documentation comments and the `@since` and `@deprecated`
//! annotations — is parsed by [`crate::model`], which separates it from the
//! LML subset explicitly (see that module's documentation) and returns a
//! typed AST with diagnostics (`SG-Model-004`, `SG-Model-005`). A `.lml` file
//! is handed to `lutaml-rs` verbatim; an extension declaration in a plain
//! `.lml` file is `SG-Model-004`.
//!
//! Namespaces are LML model declarations: they are not part of the document
//! profile and are read from the compiled model (`runtime.model().namespaces`).
//!
//! A class of an imported module becomes the type value
//! `<module>.<kebab-case-class-name>` (`IsoIdentifier` →
//! `rice.iso-identifier`), and its attributes become the slots of that type
//! value. The vocabulary is attached to the parsed [`Document`], so the
//! evaluator answers `types.available` and `model.describe(<type>)` from the
//! same table and the parser validates the typed nodes of the document
//! against it (R3: `SG-Unresolved-001`, `SG-Type-002`, `SG-Type-004`), and
//! reports a media node without alternative text (`SG-IO-005`, Extension 3,
//! *Accessible projections*).
//!
//! A version may be given as `use <module>@<version> from "..."` or `use
//! <module> from "..." version: "<version>"`; the constraint matches versions
//! by component prefix (Extension 1, *The model registry and the lockfile*).
//! A `use` with no `from` resolves through the model registry
//! ([`crate::registry`]).
//!
//! When a `selagraph.lock` exists in the document's directory (`base`), the
//! model bytes of an imported module are hashed and compared with the lock
//! entry: a mismatch is `SG-Model-002` and the model is not loaded.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lutaml_rs::lml::{CompiledModel, CompiledTypeRef, LmlCardinality, LmlRuntime};

use crate::core::{
    child_path, nearest_candidate, node_path, use_candidates, Diagnostic, Document, Node, Value,
};
use crate::modules::Region;

pub use crate::model::{
    extract_document_profile, extract_documentation, extract_profiles, AnnotationDecl,
    AnnotationKind, AssertDecl, ConfigDecl, ConfigOption, ContentEntry, ContentModelDecl,
    Deprecation, DerivedSlotDecl, DocCommentDecl, DocumentProfile, Documentation,
    EnumDocumentation, FunctionDecl, FunctionParam, MetaDecl, MetaSlot, ModelConstructs,
    ModelDocumentation, ModelExtension, ModelFile, ModelFileKind, NamedInstanceDecl,
    ProfileClassDecl, ProfileDecl, ProjectionDecl, RegionDecl, RoleDecl, ShorthandDecl,
    SurfaceDecl, SurfaceMember, TemplateDecl, TitleRegionDecl, TransformDecl, TransformMappingDecl,
    ViewDecl,
};

/// A vocabulary: the model schemas loaded for a document, by module name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vocabulary {
    /// The loaded modules, by the name the document imports them under.
    pub modules: BTreeMap<String, ModuleSchema>,
}

/// The classes an imported module declares.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModuleSchema {
    /// The module name: the first segment of its type values.
    pub name: String,
    /// The namespaces the model declares, by namespace name (Extension 1,
    /// *Namespaces*): each carries the prefix and base IRI a JSON-LD
    /// projection generates its `@context` from.
    pub namespaces: BTreeMap<String, NamespaceSchema>,
    /// The classes by class path (kebab-case, dotted for a nested path).
    pub classes: BTreeMap<String, ClassSchema>,
    /// The enums by enum path (kebab-case), with their values and
    /// documentation.
    pub enums: BTreeMap<String, EnumSchema>,
    /// The LML transfer text of the model (lutaml-rs `to_json`) — the
    /// compiled LML model, where the module was loaded from a model file:
    /// materialization recompiles the executable codec from it. `None` for a
    /// built-in module.
    pub source: Option<String>,
    /// The complete original model-file text verbatim, where the module was
    /// loaded from a model file: the LutaML LML and the Selagraph model
    /// extension exactly as written. `None` for a built-in module.
    pub original_source: Option<String>,
    /// The profile blocks the model declares, with their projections
    /// (Extension 3, *Declaring a projection* — the projection matrix is
    /// generated from them, R4), profile classes, functions, templates, views,
    /// assertions, surfaces, configuration, metadata and shorthands (Extension
    /// 1, *The document profile*). The engine applies all of them: projections
    /// to the matrix, region titles and class title regions to title
    /// delegation, role and content model checks, model functions in the
    /// expression language, templates and views in the template registry and
    /// default projection, assertions at evaluation, surfaces on typed nodes,
    /// configuration options and defaults, the metadata vocabulary and inline
    /// shorthands.
    pub profiles: Vec<ProfileDecl>,
    /// The regions the model declares: a localized title a heading or class
    /// delegates to (Extension 1, *Region*), by region name.
    pub regions: BTreeMap<String, Region>,
    /// The region each document-profile class binds its title to, by class
    /// path (`limit` → `rice.limit.title`).
    pub class_title_regions: BTreeMap<String, String>,
    /// The transforms the model declares, by transform name (Extension 1,
    /// *Instances, mappings and transforms*).
    pub transforms: BTreeMap<String, TransformSchema>,
    /// The version the model declares (`models M version "1.0" { … }`), where
    /// it states one (Core II, *Model versioning and deprecation*).
    pub version: Option<String>,
}

/// A named instance a model class declares (Extension 1, *Instances,
/// mappings and transforms*): `instance indica { name: "indica" }`.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedInstanceSchema {
    /// The name of the instance (`indica`).
    pub name: String,
    /// The slots the instance fills, by slot name.
    pub slots: BTreeMap<String, Value>,
}

/// A transform a model declares: it carries an instance of one model class to
/// an instance of another (Extension 1, *Instances, mappings and transforms*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformSchema {
    /// The module that declares the transform.
    pub module: String,
    /// The transform name (`rice-to-relaton`).
    pub name: String,
    /// The source type value the transform carries from, where declared.
    pub from: Option<String>,
    /// The target type value the transform carries to, where declared.
    pub to: Option<String>,
    /// The slot mappings in declaration order.
    pub mappings: Vec<TransformMappingSchema>,
    /// The source version of a migration transform, where it declares one
    /// (Core II, *Model versioning and deprecation*).
    pub from_version: Option<String>,
    /// The target version of a migration transform, where it declares one.
    pub to_version: Option<String>,
}

/// One slot mapping of a transform: the target slot and the expression
/// evaluated over the source instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransformMappingSchema {
    /// The target slot.
    pub slot: String,
    /// The expression text evaluated over the source instance.
    pub expression: String,
}

/// A function a loaded model declares in its document profile, with the
/// parameter and result types qualified in their module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionSchema {
    /// The module that declares the function.
    pub module: String,
    /// The function name as declared (`rice.fn.percent`).
    pub name: String,
    /// The parameters in declaration order, with their qualified types.
    pub parameters: Vec<(String, Option<String>)>,
    /// The qualified result type, where declared.
    pub returns: Option<String>,
    /// The body expression text between the braces.
    pub body: String,
}

/// A namespace a model declares: its name, its prefix and its base IRI
/// (`namespace rice { prefix rice uri "https://example.org/ns/rice#" }`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamespaceSchema {
    /// The name of the namespace as the model declares it.
    pub name: String,
    /// The prefix the namespace is written with, where declared.
    pub prefix: Option<String>,
    /// The base IRI of the namespace, where declared.
    pub uri: Option<String>,
}

/// A class of an imported model: a type value and its slots.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassSchema {
    /// The class name as the model declares it (`IsoIdentifier`).
    pub name: String,
    /// The type value of the class (`rice.iso-identifier`).
    pub type_value: String,
    /// The superclass as the model declares it: a class name of the same
    /// module (`Grain`), or a type value where the model qualifies it
    /// (`edoxen.meeting`).
    pub parent: Option<String>,
    /// Whether the class is abstract and is not instantiated.
    pub is_abstract: bool,
    /// The slots of the class, including inherited slots, by slot name.
    pub slots: BTreeMap<String, SlotSchema>,
    /// The slots in the order the model declares them (the attribute
    /// declaration order); a flattening uses it for its column order.
    pub slot_order: Vec<String>,
    /// The key-value field mappings the model declares for the class, in
    /// declaration order: the slot and the name it takes on the wire.
    pub field_mappings: Vec<FieldMapping>,
    /// The documentation comment (`///`) of the class, where it carries one.
    pub description: Option<String>,
    /// The `@deprecated` annotation of the class, where it carries one.
    pub deprecation: Option<Deprecation>,
    /// The named instances the class declares, by instance name.
    pub instances: BTreeMap<String, NamedInstanceSchema>,
    /// Annotations of constructs of the source schema that have no LML
    /// equivalent (Extension 1, *Schema import*).
    pub annotations: Vec<String>,
    /// Whether a node of the class admits only the slots the class declares:
    /// set for a class derived from a JSON Schema with
    /// `additionalProperties: false` or `unevaluatedProperties: false`. A
    /// slot the class does not declare on a node of a closed class is
    /// `SG-Unresolved-002`.
    pub closed: bool,
    /// The reference slots of the class whose chains the model declares
    /// acyclic (`acyclic: [slot, …]` in a profile class block; Extension 1,
    /// *Constraints*): a reference chain that follows such a slot and revisits
    /// a node is `SG-Ref-002` (Extension 5, *The constraints checked*). Empty
    /// when the model declares no acyclic slot for the class.
    pub acyclic: BTreeSet<String>,
}

/// An enum of an imported model: its values and its documentation.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumSchema {
    /// The enum name as the model declares it (`Obligation`).
    pub name: String,
    /// The type value of the enum (`rice.obligation`).
    pub type_value: String,
    /// The documentation comment (`///`) of the enum, where it carries one.
    pub description: Option<String>,
    /// The `@deprecated` annotation of the enum, where it carries one.
    pub deprecation: Option<Deprecation>,
    /// The values of the enum in declaration order, with their documentation.
    pub values: Vec<EnumValueSchema>,
}

/// A value of an enum: its name and documentation.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumValueSchema {
    /// The value name as the model declares it.
    pub name: String,
    /// The documentation comment (`///`) of the value, where it carries one.
    pub description: Option<String>,
    /// The `@deprecated` annotation of the value, where it carries one.
    pub deprecation: Option<Deprecation>,
}

/// A declared key-value field mapping: the slot and the wire name it takes
/// in a wire format (Core II, *Mappings and transforms*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldMapping {
    /// The wire format the mapping declares (`json`, `key_value`, …), where
    /// the mapping names one.
    pub format: Option<String>,
    /// The slot the mapping names.
    pub slot: String,
    /// The name the slot takes on the wire (the column name).
    pub wire_name: String,
}

/// A slot of a class: what the model declares of one attribute.
#[derive(Debug, Clone, PartialEq)]
pub struct SlotSchema {
    /// The slot name as the model declares it.
    pub name: String,
    /// The type of the slot as the model declares it.
    pub type_name: Option<String>,
    /// Whether the class requires a value for the slot (cardinality `1`,
    /// `1..n`, …).
    pub required: bool,
    /// Whether the slot holds a collection.
    pub collection: bool,
    /// The declared cardinality, where the model declares one.
    pub cardinality: Option<Cardinality>,
    /// The default value, where the model declares one.
    pub default: Option<Value>,
    /// The closed set of permitted values: an enum's values or the values
    /// declared by `values { … }`.
    pub values: Vec<String>,
    /// The pattern a text value must match, where the model declares one.
    pub pattern: Option<String>,
    /// The documentation comment (`///`) of the slot, where it carries one.
    pub description: Option<String>,
    /// The `@deprecated` annotation of the slot, where it carries one.
    pub deprecation: Option<Deprecation>,
    /// The expression that computes the slot's value from the other slots of
    /// the instance, where the slot is derived (Extension 1, *Derived slots*;
    /// Core II, *Derived slots and instances*).
    pub derive: Option<String>,
    /// The bounds a numeric, text or collection value of the slot must
    /// satisfy, imported from a source schema (Extension 1, *Schema import*).
    pub bounds: SlotBounds,
    /// The one value the slot admits, where a source schema declares a
    /// constant (`const`).
    pub const_value: Option<Value>,
}

/// The bounds a value of a slot must satisfy (Extension 1, *Schema import*):
/// the numeric range, the text length range and the collection size range a
/// source schema declares, plus the item uniqueness and multiple-of
/// constraints.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlotBounds {
    /// The inclusive lower bound of a numeric value.
    pub minimum: Option<f64>,
    /// The inclusive upper bound of a numeric value.
    pub maximum: Option<f64>,
    /// The exclusive lower bound of a numeric value.
    pub exclusive_minimum: Option<f64>,
    /// The exclusive upper bound of a numeric value.
    pub exclusive_maximum: Option<f64>,
    /// The numeric value must be a multiple of this number.
    pub multiple_of: Option<f64>,
    /// The minimum length of a text value, in characters.
    pub min_length: Option<u64>,
    /// The maximum length of a text value, in characters.
    pub max_length: Option<u64>,
    /// The minimum number of items of a collection value.
    pub min_items: Option<u64>,
    /// The maximum number of items of a collection value.
    pub max_items: Option<u64>,
    /// Whether every item of a collection value is distinct.
    pub unique_items: bool,
}

impl SlotBounds {
    /// Whether the bounds constrain nothing.
    pub fn is_empty(&self) -> bool {
        self.minimum.is_none()
            && self.maximum.is_none()
            && self.exclusive_minimum.is_none()
            && self.exclusive_maximum.is_none()
            && self.multiple_of.is_none()
            && self.min_length.is_none()
            && self.max_length.is_none()
            && self.min_items.is_none()
            && self.max_items.is_none()
            && !self.unique_items
    }
}

/// A declared cardinality: the minimum and the maximum tokens as the model
/// writes them (`0`, `1`, `n`). A `max` of `None` with a `min` means the
/// cardinality is exactly `min`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cardinality {
    /// The lower bound, as written.
    pub min: Option<String>,
    /// The upper bound, as written.
    pub max: Option<String>,
}

impl Vocabulary {
    /// The vocabulary of the built-in modules the engine ships with a model
    /// schema (the `rice` module): the classes available to a document that
    /// imports no model file.
    pub fn builtin() -> Self {
        crate::modules::ModuleLibrary::builtin().vocabulary()
    }

    /// Whether the vocabulary holds no module.
    pub fn is_empty(&self) -> bool {
        self.modules.is_empty()
    }

    /// The module loaded under `name`.
    pub fn module(&self, name: &str) -> Option<&ModuleSchema> {
        self.modules.get(name)
    }

    /// The class a type value resolves to: the first segment names a loaded
    /// module and the remaining segments are the class path in it (Core I,
    /// *Type values*).
    pub fn class(&self, type_value: &str) -> Option<&ClassSchema> {
        let (module, class_path) = type_value.split_once('.')?;
        self.modules.get(module)?.classes.get(class_path)
    }

    /// The enum a type value resolves to: the first segment names a loaded
    /// module and the remaining segments are the enum path in it.
    pub fn enumeration(&self, type_value: &str) -> Option<&EnumSchema> {
        let (module, class_path) = type_value.split_once('.')?;
        self.modules.get(module)?.enums.get(class_path)
    }

    /// Whether a module is loaded under `name`.
    pub fn has_module(&self, name: &str) -> bool {
        self.modules.contains_key(name)
    }

    /// The title of the region `name` (`iso-standard.foreword`) in `locale`,
    /// resolved in the loaded model that declares the region.
    pub fn region_title(&self, name: &str, locale: &str) -> Option<String> {
        let name = name.trim();
        let (module_name, rest) = name.split_once('.')?;
        let module = self.modules.get(module_name)?;
        let region = module.region(rest).or_else(|| module.region(name))?;
        region.title(locale).map(str::to_string)
    }

    /// The region the class of `type_value` binds its title to, where its
    /// model's document profile declares one.
    pub fn class_title_region(&self, type_value: &str) -> Option<String> {
        let (module_name, class_path) = type_value.split_once('.')?;
        let module = self.modules.get(module_name)?;
        module
            .class_title_regions
            .get(class_path)
            .cloned()
            .or_else(|| {
                self.class_content_model(type_value)
                    .and_then(|content| content.title)
                    .map(|title| title.region)
            })
    }

    /// The named instance `name` of the class `type_value` declares, where
    /// the vocabulary declares one (Extension 1, *Instances, mappings and
    /// transforms*).
    pub fn instance(&self, type_value: &str, name: &str) -> Option<&NamedInstanceSchema> {
        self.class(type_value)?.instances.get(name)
    }

    /// The transform named `name`: its declared name, a module-qualified
    /// name (`rice.to-relaton`), or a name whose dots spell hyphens.
    pub fn transform(&self, name: &str) -> Option<&TransformSchema> {
        let name = name.trim();
        for module in self.modules.values() {
            if let Some(transform) = module.transforms.get(name) {
                return Some(transform);
            }
        }
        if let Some((module_name, transform_name)) = name.split_once('.') {
            if let Some(module) = self.modules.get(module_name) {
                if let Some(transform) = module.transforms.get(transform_name) {
                    return Some(transform);
                }
            }
        }
        let normalized = name.replace('.', "-");
        for module in self.modules.values() {
            if let Some(transform) = module.transforms.get(&normalized) {
                return Some(transform);
            }
        }
        None
    }

    /// Every transform the loaded models declare, in module and declaration
    /// order.
    pub fn transforms(&self) -> Vec<&TransformSchema> {
        self.modules
            .values()
            .flat_map(|module| module.transforms.values())
            .collect()
    }

    /// The type name `name` qualified in `module` where it names a class of
    /// the module: `Sample` in module `rice` becomes `rice.sample`; a scalar
    /// type name, a collection form and a name already qualified are kept.
    pub fn qualify_type_name(&self, module: &str, name: &str) -> String {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return trimmed.to_string();
        }
        if let Some(inner) = trimmed
            .strip_prefix('[')
            .and_then(|inner| inner.strip_suffix(']'))
        {
            return format!("[{}]", self.qualify_type_name(module, inner));
        }
        if let Some(inner) = trimmed.strip_suffix("[]") {
            return format!("{}[]", self.qualify_type_name(module, inner));
        }
        if trimmed.contains('.') || is_scalar_type_name(trimmed) {
            return trimmed.to_string();
        }
        if let Some(schema) = self.modules.get(module) {
            if let Some(path) = schema.class_path_for(trimmed) {
                return format!("{module}.{path}");
            }
        }
        trimmed.to_string()
    }

    /// The role a profile class declares for the type value, following the
    /// profile class `parent` chain and the model superclass chain.
    pub fn class_role(&self, type_value: &str) -> Option<String> {
        let (module_name, class_path) = type_value.split_once('.')?;
        if let Some(role) = profile_role_in_chain(self, module_name, class_path) {
            return Some(role);
        }
        for ancestor in self.superclasses(type_value) {
            if let Some((module, path)) = ancestor.split_once('.') {
                if let Some(role) = profile_role_in_chain(self, module, path) {
                    return Some(role);
                }
            }
        }
        None
    }

    /// The content model a profile class declares for the type value,
    /// following the profile class `parent` chain and the model superclass
    /// chain.
    pub fn class_content_model(&self, type_value: &str) -> Option<ContentModelDecl> {
        let (module_name, class_path) = type_value.split_once('.')?;
        if let Some(content) = profile_content_in_chain(self, module_name, class_path) {
            return Some(content);
        }
        for ancestor in self.superclasses(type_value) {
            if let Some((module, path)) = ancestor.split_once('.') {
                if let Some(content) = profile_content_in_chain(self, module, path) {
                    return Some(content);
                }
            }
        }
        None
    }

    /// The reference slots the model declares acyclic for `type_value`: the
    /// slots whose chains must not revisit a node (Extension 1,
    /// *Constraints*). They are declared by profile class blocks
    /// (`acyclic: [slot, …]`), inherited along the profile class parent chain
    /// and the model superclass chain; a model that declares no acyclic slot
    /// admits every reference chain, including a bidirectional one (Core II,
    /// *References and back-references*).
    pub fn class_acyclic_slots(&self, type_value: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        if let Some((module_name, class_path)) = type_value.split_once('.') {
            out.extend(profile_acyclic_in_chain(self, module_name, class_path));
        }
        if let Some(class) = self.class(type_value) {
            out.extend(class.acyclic.iter().cloned());
        }
        for ancestor in self.superclasses(type_value) {
            if let Some((module_name, class_path)) = ancestor.split_once('.') {
                out.extend(profile_acyclic_in_chain(self, module_name, class_path));
            }
            if let Some(class) = self.class(&ancestor) {
                out.extend(class.acyclic.iter().cloned());
            }
        }
        out
    }

    /// The functions the loaded models declare in their document profiles,
    /// in module and declaration order, with the parameter and result types
    /// qualified in their module.
    pub fn functions(&self) -> Vec<FunctionSchema> {
        let mut out = Vec::new();
        for module in self.modules.values() {
            for profile in &module.profiles {
                for function in &profile.functions {
                    out.push(FunctionSchema {
                        module: module.name.clone(),
                        name: function.name.clone(),
                        parameters: function
                            .params
                            .iter()
                            .map(|parameter| {
                                (
                                    parameter.name.clone(),
                                    parameter
                                        .type_name
                                        .as_deref()
                                        .map(|name| self.qualify_type_name(&module.name, name)),
                                )
                            })
                            .collect(),
                        returns: function
                            .returns
                            .as_deref()
                            .map(|name| self.qualify_type_name(&module.name, name)),
                        body: function.body.clone(),
                    });
                }
            }
        }
        out
    }

    /// The function a name declares in a loaded model profile, with its types
    /// qualified in its module.
    pub fn function(&self, name: &str) -> Option<FunctionSchema> {
        self.functions()
            .into_iter()
            .find(|function| function.name == name)
    }

    /// The surface declarations a loaded module declares in its profiles.
    pub fn module_surfaces(&self, module: &str) -> Vec<&SurfaceDecl> {
        let Some(schema) = self.modules.get(module) else {
            return Vec::new();
        };
        schema
            .profiles
            .iter()
            .flat_map(|profile| profile.surfaces.iter())
            .collect()
    }

    /// The configuration options a module declares in its profiles, with
    /// their defaults; `None` when no profile of the module declares a
    /// `config` block.
    pub fn module_config_declared(&self, module: &str) -> Option<BTreeMap<String, Value>> {
        let schema = self.modules.get(module)?;
        let mut declared: Option<BTreeMap<String, Value>> = None;
        for profile in &schema.profiles {
            if let Some(config) = &profile.config {
                let map = declared.get_or_insert_with(BTreeMap::new);
                for option in &config.options {
                    let default = option
                        .default
                        .as_deref()
                        .map(parse_config_value)
                        .unwrap_or(Value::Nil);
                    map.insert(option.key.clone(), default);
                }
            }
        }
        declared
    }

    /// The configuration options the document sets in its module block for
    /// `module`, flattened by dotted key (`section.refsig: Clause` →
    /// `section.refsig`).
    pub fn document_module_config(
        &self,
        document: &Document,
        module: &str,
    ) -> BTreeMap<String, Value> {
        let mut out = BTreeMap::new();
        for value in document
            .root
            .slots
            .values()
            .chain(document.root.content.iter())
        {
            collect_module_config_value(value, module, &mut out);
        }
        out
    }

    /// The effective configuration of `module` for a document: the defaults
    /// the module declares overlaid with the options the document sets.
    pub fn resolve_module_config(
        &self,
        document: &Document,
        module: &str,
    ) -> BTreeMap<String, Value> {
        let mut out = self.module_config_declared(module).unwrap_or_default();
        out.extend(self.document_module_config(document, module));
        out
    }

    /// The metadata slots a module declares in its profiles; `None` when no
    /// profile declares a `meta` block.
    pub fn module_meta_slots(&self, module: &str) -> Option<Vec<MetaSlot>> {
        let schema = self.modules.get(module)?;
        let mut slots: Option<Vec<MetaSlot>> = None;
        for profile in &schema.profiles {
            if let Some(meta) = &profile.meta {
                slots
                    .get_or_insert_with(Vec::new)
                    .extend(meta.slots.iter().cloned());
            }
        }
        slots
    }

    /// Every metadata slot the loaded modules declare in their profiles.
    pub fn all_meta_slots(&self) -> Vec<MetaSlot> {
        let mut slots = Vec::new();
        for module in self.modules.values() {
            for profile in &module.profiles {
                if let Some(meta) = &profile.meta {
                    slots.extend(meta.slots.iter().cloned());
                }
            }
        }
        slots
    }

    /// Every type value the vocabulary declares, in module and class order.
    pub fn type_values(&self) -> Vec<String> {
        let mut out = Vec::new();
        for module in self.modules.values() {
            for class in module.classes.values() {
                out.push(class.type_value.clone());
            }
        }
        out
    }

    /// The type value a type name names relative to `module`: a qualified
    /// name is a type value of a loaded module (`edoxen.meeting`), a bare
    /// name is a class of `module` matched by class name or class path
    /// (`Grain` → `rice.grain`).
    pub fn resolve_type_name(&self, module: &str, name: &str) -> Option<String> {
        let name = name.trim();
        let name = name.strip_suffix("[]").unwrap_or(name).trim();
        if name.is_empty() {
            return None;
        }
        if name.contains('.') {
            return self.class(name).map(|class| class.type_value.clone());
        }
        let schema = self.modules.get(module)?;
        schema
            .class_path_for(name)
            .map(|path| format!("{module}.{path}"))
    }

    /// The superclasses of a type value, nearest first, followed through the
    /// loaded vocabulary. A cycle in the `parent` declarations stops the
    /// walk.
    pub fn superclasses(&self, type_value: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        seen.insert(type_value.to_string());
        let mut current = type_value.to_string();
        while let Some((module_name, _)) = current.split_once('.') {
            let Some(class) = self.class(&current) else {
                break;
            };
            let Some(module) = self.modules.get(module_name) else {
                break;
            };
            let Some(parent) = module.parent_type_value(class) else {
                break;
            };
            if !seen.insert(parent.clone()) {
                break;
            }
            out.push(parent.clone());
            current = parent;
        }
        out
    }

    /// Whether `subtype` is `supertype` or inherits from it: a subclass
    /// satisfies a slot or parameter typed by its superclass (Core II,
    /// *Inheritance*; Extension 4, *A subclass argument*).
    pub fn is_subtype(&self, subtype: &str, supertype: &str) -> bool {
        if type_matches(subtype, supertype) {
            return true;
        }
        self.superclasses(subtype)
            .iter()
            .any(|ancestor| type_matches(ancestor, supertype))
    }

    /// Resolve the superclass chains across the loaded modules: every class
    /// inherits the slots, slot order and field mappings of its ancestors.
    /// A cycle in the declarations stops the walk.
    pub fn resolve_inheritance(&mut self) {
        let snapshot = self.clone();
        for module in self.modules.values_mut() {
            for class in module.classes.values_mut() {
                let ancestors: Vec<&ClassSchema> = snapshot
                    .superclasses(&class.type_value)
                    .into_iter()
                    .filter_map(|ancestor| snapshot.class(&ancestor))
                    .collect();
                merge_inheritance(class, &ancestors);
            }
        }
    }
}

impl ModuleSchema {
    /// The class at `class_path` (kebab-case, dotted for a nested path).
    pub fn class(&self, class_path: &str) -> Option<&ClassSchema> {
        self.classes.get(class_path)
    }

    /// The class path in this module a type name names: a class path, a class
    /// name (`Grain`), or the kebab-case spelling of a class name.
    pub fn class_path_for(&self, name: &str) -> Option<String> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        if self.classes.contains_key(name) {
            return Some(name.to_string());
        }
        let kebab = class_path(name);
        if self.classes.contains_key(&kebab) {
            return Some(kebab);
        }
        self.classes
            .iter()
            .find(|(_, class)| class.name == name)
            .map(|(path, _)| path.clone())
    }

    /// The region `name` of this module: the name as declared, a name
    /// qualified with the module name, or a declared name qualified with the
    /// module name looked up by its suffix.
    pub fn region(&self, name: &str) -> Option<&Region> {
        let name = name.trim();
        if let Some(region) = self.regions.get(name) {
            return Some(region);
        }
        let full = format!("{}.{name}", self.name);
        if let Some(region) = self.regions.get(&full) {
            return Some(region);
        }
        let prefix = format!("{}.", self.name);
        name.strip_prefix(&prefix)
            .and_then(|rest| self.regions.get(rest))
    }

    /// The path in this module an enum name names: an enum path, an enum name
    /// (`Obligation`), or the kebab-case spelling of an enum name.
    pub fn enum_path_for(&self, name: &str) -> Option<String> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        if self.enums.contains_key(name) {
            return Some(name.to_string());
        }
        let kebab = class_path(name);
        if self.enums.contains_key(&kebab) {
            return Some(kebab);
        }
        self.enums
            .iter()
            .find(|(_, enumeration)| enumeration.name == name)
            .map(|(path, _)| path.clone())
    }

    /// The type value of the superclass of `class`: a qualified parent is a
    /// type value already (`edoxen.meeting`), a bare parent names a class of
    /// this module.
    pub fn parent_type_value(&self, class: &ClassSchema) -> Option<String> {
        let parent = class.parent.as_deref()?.trim();
        if parent.is_empty() {
            return None;
        }
        if parent.contains('.') {
            return Some(parent.to_string());
        }
        let path = self
            .class_path_for(parent)
            .unwrap_or_else(|| class_path(parent));
        Some(format!("{}.{path}", self.name))
    }
}

/// Whether a type name is one of the scalar or built-in type names that are
/// never qualified in a module.
fn is_scalar_type_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "string"
            | "str"
            | "text"
            | "number"
            | "integer"
            | "int"
            | "float"
            | "double"
            | "decimal"
            | "boolean"
            | "bool"
            | "quantity"
            | "date"
            | "time"
            | "datetime"
            | "date_time"
            | "nil"
            | "null"
            | "content"
            | "any"
            | "value"
            | "map"
            | "list"
            | "object"
    )
}

/// A profile class block of a module by class path.
fn profile_class_by_path<'a>(module: &'a ModuleSchema, path: &str) -> Option<&'a ProfileClassDecl> {
    module
        .profiles
        .iter()
        .flat_map(|profile| profile.classes.iter())
        .find(|class| class_path(&class.name) == path)
}

/// The type value a profile class's `parent` name names, resolved in the
/// loaded vocabulary where the parent is a class of this or another module.
fn resolve_profile_parent(
    vocabulary: &Vocabulary,
    module_name: &str,
    parent: &str,
) -> Option<String> {
    let trimmed = parent.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((prefix, rest)) = trimmed.split_once('.') {
        if let Some(path) = vocabulary
            .module(prefix)
            .and_then(|module| module.class_path_for(rest))
        {
            return Some(format!("{prefix}.{path}"));
        }
        return Some(trimmed.to_string());
    }
    let module = vocabulary.module(module_name)?;
    let path = module
        .class_path_for(trimmed)
        .unwrap_or_else(|| class_path(trimmed));
    Some(format!("{module_name}.{path}"))
}

/// The enum values a profile class declares for the member `slot` (`kind`,
/// `nature` or `layer`), following the profile class and model class parent
/// chains; a class's own declaration overrides an inherited one.
pub(crate) fn profile_enum_value(
    vocabulary: &Vocabulary,
    type_value: &str,
    slot: &str,
) -> Option<Vec<String>> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut current = Some(type_value.to_string());
    while let Some(current_type) = current {
        if !seen.insert(current_type.clone()) {
            break;
        }
        let Some((module_name, path)) = current_type.split_once('.') else {
            break;
        };
        let Some(module) = vocabulary.module(module_name) else {
            break;
        };
        if let Some(class) = profile_class_by_path(module, path) {
            let own = match slot {
                "kind" => class.kind.as_ref(),
                "nature" => class.nature.as_ref(),
                "layer" => class.layer.as_ref(),
                _ => None,
            };
            if let Some(values) = own {
                return Some(values.clone());
            }
            current = class
                .parent
                .as_deref()
                .and_then(|parent| resolve_profile_parent(vocabulary, module_name, parent));
            continue;
        }
        if let Some(class) = module.class(path) {
            current = class
                .parent
                .as_deref()
                .and_then(|parent| resolve_profile_parent(vocabulary, module_name, parent));
            continue;
        }
        break;
    }
    None
}

/// Every type value of the loaded vocabulary whose profile class declares (or
/// inherits) an enum for `slot` (`kind` or `nature`), with its values.
pub(crate) fn profile_enums(vocabulary: &Vocabulary, slot: &str) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for (module_name, module) in &vocabulary.modules {
        let mut paths: BTreeSet<String> = module.classes.keys().cloned().collect();
        for profile in &module.profiles {
            for class in &profile.classes {
                paths.insert(class_path(&class.name));
            }
        }
        for path in paths {
            let type_value = format!("{module_name}.{path}");
            if let Some(values) = profile_enum_value(vocabulary, &type_value, slot) {
                out.insert(type_value, values);
            }
        }
    }
    out
}

/// A slot declared by an annotation profile class attribute (`cases:
/// [string]`): leading `[T]` or trailing `T[]` declares a collection.
fn profile_type_slot(name: &str, type_text: &str) -> SlotSchema {
    let trimmed = type_text.trim();
    let (collection, inner) = if let Some(inner) = trimmed
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
    {
        (true, inner.trim())
    } else if let Some(inner) = trimmed.strip_suffix("[]") {
        (true, inner.trim())
    } else {
        (false, trimmed)
    };
    let type_name = (!inner.is_empty()).then(|| inner.to_string());
    SlotSchema {
        name: name.to_string(),
        type_name,
        required: false,
        collection,
        cardinality: collection.then(|| Cardinality {
            min: Some("0".to_string()),
            max: Some("n".to_string()),
        }),
        default: None,
        values: Vec::new(),
        pattern: None,
        description: None,
        deprecation: None,
        derive: None,
        bounds: SlotBounds::default(),
        const_value: None,
    }
}

fn add_profile_slot(class: &mut ClassSchema, name: &str, slot: SlotSchema) {
    class.slots.insert(name.to_string(), slot);
    if !class.slot_order.iter().any(|candidate| candidate == name) {
        class.slot_order.push(name.to_string());
    }
}

/// Merge a profile class declaration into its model class: the attributes
/// become slots, and `kind`, `nature` and `layer` enums close the slots of
/// the same name. A declaration of the same slot overrides the earlier one
/// (profile inheritance and overrides).
fn merge_profile_class_decl(class: &mut ClassSchema, declaration: &ProfileClassDecl) {
    if let Some(values) = &declaration.kind {
        let mut slot = class
            .slots
            .get("kind")
            .cloned()
            .unwrap_or_else(|| profile_type_slot("kind", "String"));
        slot.name = "kind".to_string();
        slot.values = values.clone();
        add_profile_slot(class, "kind", slot);
    }
    if let Some(values) = &declaration.nature {
        let mut slot = class
            .slots
            .get("nature")
            .cloned()
            .unwrap_or_else(|| profile_type_slot("nature", "String"));
        slot.name = "nature".to_string();
        slot.values = values.clone();
        add_profile_slot(class, "nature", slot);
    }
    if let Some(values) = &declaration.layer {
        let mut slot = class
            .slots
            .get("layer")
            .cloned()
            .unwrap_or_else(|| profile_type_slot("layer", "String"));
        slot.name = "layer".to_string();
        slot.values = values.clone();
        add_profile_slot(class, "layer", slot);
    }
    for (name, type_text) in &declaration.attributes {
        add_profile_slot(class, name, profile_type_slot(name, type_text));
    }
    if let Some(slots) = &declaration.acyclic {
        class.acyclic.extend(slots.iter().cloned());
    }
}

/// Synthesize the classes an annotation profile declares without a
/// corresponding LML `models` class (Extension 8, *Declaring a new profile*):
/// a profile class block becomes a class of the module, with the `kind`,
/// `nature`, `layer` and attribute declarations merged into its slots. A
/// profile class that does name a model class merges its declarations into
/// that class instead; declared parent classes are resolved by inheritance.
fn synthesize_profile_classes(schema: &mut ModuleSchema) {
    let module = schema.name.clone();
    let profiles = schema.profiles.clone();
    for profile in &profiles {
        for declaration in &profile.classes {
            let path = class_path(&declaration.name);
            let type_value = format!("{module}.{path}");
            let class = schema.classes.entry(path).or_insert_with(|| ClassSchema {
                name: declaration.name.clone(),
                type_value: type_value.clone(),
                parent: declaration.parent.clone(),
                is_abstract: false,
                slots: BTreeMap::new(),
                slot_order: Vec::new(),
                field_mappings: Vec::new(),
                description: declaration.documentation.description.clone(),
                deprecation: declaration.documentation.deprecated.clone(),
                instances: BTreeMap::new(),
                annotations: Vec::new(),
                closed: false,
                acyclic: BTreeSet::new(),
            });
            if class.type_value.is_empty() {
                class.type_value = type_value;
            }
            if declaration.parent.is_some() {
                class.parent = declaration.parent.clone();
            }
            merge_profile_class_decl(class, declaration);
        }
    }
    resolve_local_inheritance(&mut schema.classes);
}

/// The class path of a profile class's `parent` name within its module.
fn profile_parent_path(module: &ModuleSchema, parent: &str) -> String {
    let trimmed = parent.trim();
    if let Some(rest) = trimmed.strip_prefix(&format!("{}.", module.name)) {
        return class_path(rest);
    }
    if let Some(path) = module.class_path_for(trimmed) {
        return path;
    }
    class_path(trimmed)
}

/// The role a profile class declares for `path` in `module_name`, following
/// the profile class `parent` chain.
fn profile_role_in_chain(vocabulary: &Vocabulary, module_name: &str, path: &str) -> Option<String> {
    let module = vocabulary.modules.get(module_name)?;
    let mut current = Some(path.to_string());
    let mut seen = BTreeSet::new();
    while let Some(path) = current {
        if !seen.insert(path.clone()) {
            break;
        }
        let Some(class) = profile_class_by_path(module, &path) else {
            break;
        };
        if let Some(role) = &class.role {
            return Some(role.role.clone());
        }
        current = class
            .parent
            .as_ref()
            .map(|parent| profile_parent_path(module, parent));
    }
    None
}

/// The content model a profile class declares for `path` in `module_name`,
/// following the profile class `parent` chain.
fn profile_content_in_chain(
    vocabulary: &Vocabulary,
    module_name: &str,
    path: &str,
) -> Option<ContentModelDecl> {
    let module = vocabulary.modules.get(module_name)?;
    let mut current = Some(path.to_string());
    let mut seen = BTreeSet::new();
    while let Some(path) = current {
        if !seen.insert(path.clone()) {
            break;
        }
        let Some(class) = profile_class_by_path(module, &path) else {
            break;
        };
        if let Some(content) = &class.content {
            return Some(content.clone());
        }
        current = class
            .parent
            .as_ref()
            .map(|parent| profile_parent_path(module, parent));
    }
    None
}

/// The slots a profile class declares acyclic (`acyclic: [slot, …]`),
/// following the profile class `parent` chain.
fn profile_acyclic_in_chain(
    vocabulary: &Vocabulary,
    module_name: &str,
    path: &str,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut current = Some((module_name.to_string(), path.to_string()));
    let mut seen: BTreeSet<String> = BTreeSet::new();
    while let Some((module, path)) = current {
        if !seen.insert(format!("{module}.{path}")) {
            break;
        }
        let Some(schema) = vocabulary.modules.get(&module) else {
            break;
        };
        let Some(class) = profile_class_by_path(schema, &path) else {
            break;
        };
        if let Some(slots) = &class.acyclic {
            out.extend(slots.iter().cloned());
        }
        current = class.parent.as_deref().and_then(|parent| {
            let resolved = resolve_profile_parent(vocabulary, &module, parent)?;
            let (next_module, next_path) = resolved.split_once('.')?;
            Some((next_module.to_string(), next_path.to_string()))
        });
    }
    out
}

/// A configuration default written in a profile `config` block as a value.
fn parse_config_value(text: &str) -> Value {
    let trimmed = text.trim();
    if trimmed == "true" {
        return Value::Boolean(true);
    }
    if trimmed == "false" {
        return Value::Boolean(false);
    }
    if trimmed == "nil" {
        return Value::Nil;
    }
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
    {
        return Value::Text(inner.to_string());
    }
    if let Ok(number) = trimmed.parse::<f64>() {
        if number.is_finite() {
            return Value::Number(number);
        }
    }
    Value::Text(trimmed.to_string())
}

/// Collect the module configuration block of `module` in a document value.
fn collect_module_config_value(value: &Value, module: &str, out: &mut BTreeMap<String, Value>) {
    match value {
        Value::Node(node) => {
            if node.type_value == module {
                for (key, value) in &node.slots {
                    flatten_config_value(key, value, out);
                }
                return;
            }
            for child in node.slots.values() {
                collect_module_config_value(child, module, out);
            }
            for child in &node.content {
                collect_module_config_value(child, module, out);
            }
        }
        Value::List(items) => {
            for item in items {
                collect_module_config_value(item, module, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_module_config_value(item, module, out);
            }
        }
        _ => {}
    }
}

/// Flatten one configuration entry into its dotted key: a nested group node
/// or map contributes its children under `path.<key>`.
fn flatten_config_value(path: &str, value: &Value, out: &mut BTreeMap<String, Value>) {
    match value {
        Value::Node(node) if !node.slots.is_empty() => {
            for (key, value) in &node.slots {
                flatten_config_value(&format!("{path}.{key}"), value, out);
            }
        }
        Value::Map(map) if !map.is_empty() => {
            for (key, value) in map {
                flatten_config_value(&format!("{path}.{key}"), value, out);
            }
        }
        other => {
            out.insert(path.to_string(), other.clone());
        }
    }
}

/// Whether a type value is `expected` or lies under it in the dotted type
/// namespace (`a.b.c` under `a.b`).
fn type_matches(candidate: &str, expected: &str) -> bool {
    candidate == expected || candidate.starts_with(&format!("{expected}."))
}

/// Merge the ancestors of a class into it, root first: inherited slots fill
/// slots the class does not declare, inherited field mappings precede the
/// class's own mappings (a mapping of the same slot and format overridden),
/// and the ancestor slot order precedes the class's own order.
fn merge_inheritance(class: &mut ClassSchema, ancestors: &[&ClassSchema]) {
    if ancestors.is_empty() {
        return;
    }
    let own_slots = std::mem::take(&mut class.slots);
    let own_order = std::mem::take(&mut class.slot_order);
    let own_mappings = std::mem::take(&mut class.field_mappings);
    for ancestor in ancestors.iter().rev() {
        class.acyclic.extend(ancestor.acyclic.iter().cloned());
        for (name, slot) in &ancestor.slots {
            class.slots.insert(name.clone(), slot.clone());
        }
        for slot in &ancestor.slot_order {
            if !class.slot_order.contains(slot) {
                class.slot_order.push(slot.clone());
            }
        }
        for mapping in &ancestor.field_mappings {
            merge_field_mapping(&mut class.field_mappings, mapping.clone());
        }
    }
    for (name, slot) in own_slots {
        class.slots.insert(name, slot);
    }
    for slot in own_order {
        if !class.slot_order.contains(&slot) {
            class.slot_order.push(slot);
        }
    }
    for slot in class.slots.keys() {
        if !class.slot_order.contains(slot) {
            class.slot_order.push(slot.clone());
        }
    }
    for mapping in own_mappings {
        merge_field_mapping(&mut class.field_mappings, mapping);
    }
}

/// Merge one field mapping into a list: a mapping of the same slot and wire
/// format is overridden in place, any other is appended.
fn merge_field_mapping(mappings: &mut Vec<FieldMapping>, mapping: FieldMapping) {
    if let Some(existing) = mappings
        .iter_mut()
        .find(|candidate| candidate.format == mapping.format && candidate.slot == mapping.slot)
    {
        existing.wire_name = mapping.wire_name;
    } else {
        mappings.push(mapping);
    }
}

/// The ancestors of a class within its own module, nearest first, guarded
/// against cycles. A qualified parent (a type value of another module) is
/// resolved by [`Vocabulary::resolve_inheritance`], not here.
fn local_ancestors<'a>(
    classes: &'a BTreeMap<String, ClassSchema>,
    path: &str,
) -> Vec<&'a ClassSchema> {
    let mut chain = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    seen.insert(path.to_string());
    let Some(start) = classes.get(path) else {
        return chain;
    };
    let mut parent = start.parent.clone();
    while let Some(name) = parent {
        let name = name.trim();
        if name.is_empty() || name.contains('.') {
            break;
        }
        let found = classes.iter().find_map(|(candidate, class)| {
            (candidate == name || class.name == name || *candidate == kebab_case(name))
                .then(|| candidate.clone())
        });
        let Some(found_path) = found else {
            break;
        };
        if !seen.insert(found_path.clone()) {
            break;
        }
        let Some(ancestor) = classes.get(&found_path) else {
            break;
        };
        chain.push(ancestor);
        parent = ancestor.parent.clone();
    }
    chain
}

/// Resolve the superclass chains of a module's classes.
fn resolve_local_inheritance(classes: &mut BTreeMap<String, ClassSchema>) {
    let snapshot = classes.clone();
    for (path, class) in classes.iter_mut() {
        let ancestors = local_ancestors(&snapshot, path);
        merge_inheritance(class, &ancestors);
    }
}

/// Build the vocabulary of one imported module from a loaded LML runtime.
pub fn module_from_runtime(module: &str, runtime: &LmlRuntime) -> ModuleSchema {
    module_from_runtime_with(
        module,
        runtime,
        &ModelDocumentation::default(),
        &ModelConstructs::default(),
    )
}

/// Build the vocabulary of one imported module from a loaded LML runtime and
/// the documentation read from the model's source.
fn module_from_runtime_with(
    module: &str,
    runtime: &LmlRuntime,
    documentation: &ModelDocumentation,
    constructs: &ModelConstructs,
) -> ModuleSchema {
    let model = runtime.model();
    let mut classes = BTreeMap::new();
    for (name, class) in &model.classes {
        let class_path = class_path(name);
        let type_value = format!("{module}.{class_path}");
        let class_docs = documentation.classes.get(name);
        let mut slots = BTreeMap::new();
        for attribute in &class.attributes {
            let values = if attribute.values.is_empty() {
                enum_values(model, &attribute.resolved_type)
            } else {
                attribute.values.clone()
            };
            let type_name = attribute.type_name.clone().or_else(|| {
                let resolved = attribute.resolved_type.type_name();
                (!resolved.is_empty()).then_some(resolved)
            });
            let slot_docs = documentation
                .attributes
                .get(name)
                .and_then(|attributes| attributes.get(&attribute.name));
            slots.insert(
                attribute.name.clone(),
                SlotSchema {
                    name: attribute.name.clone(),
                    type_name,
                    required: attribute.required,
                    collection: attribute.collection,
                    cardinality: attribute.cardinality.as_ref().map(Cardinality::from_lml),
                    default: attribute
                        .default
                        .as_ref()
                        .map(|literal| value_from_json(&literal.0)),
                    values,
                    pattern: attribute.pattern.clone(),
                    description: slot_docs
                        .and_then(|docs| docs.description.clone())
                        .or_else(|| non_empty_text(attribute.definition.as_deref())),
                    deprecation: slot_docs.and_then(|docs| docs.deprecated.clone()),
                    derive: None,
                    bounds: SlotBounds::default(),
                    const_value: None,
                },
            );
        }
        let slot_order: Vec<String> = class
            .attributes
            .iter()
            .map(|attribute| attribute.name.clone())
            .collect();
        let field_mappings: Vec<FieldMapping> = class
            .key_value_mappings
            .iter()
            .filter_map(|mapping| {
                let slot = mapping.to.clone()?;
                let wire_name = mapping
                    .wire
                    .clone()
                    .filter(|wire| !wire.is_empty())
                    .unwrap_or_else(|| slot.clone());
                Some(FieldMapping {
                    format: mapping.format.clone(),
                    slot,
                    wire_name,
                })
            })
            .collect();
        classes.insert(
            class_path,
            ClassSchema {
                name: name.clone(),
                type_value,
                parent: class.parent.clone(),
                is_abstract: class.is_abstract,
                slots,
                slot_order,
                field_mappings,
                description: class_docs
                    .and_then(|docs| docs.description.clone())
                    .or_else(|| non_empty_text(class.definition.as_deref())),
                deprecation: class_docs.and_then(|docs| docs.deprecated.clone()),
                instances: BTreeMap::new(),
                annotations: Vec::new(),
                closed: false,
                acyclic: BTreeSet::new(),
            },
        );
    }
    // Attach the model's derived slots and named instances to the classes
    // they declare.
    for declaration in &constructs.derived_slots {
        let path = class_path(&declaration.class_name);
        if let Some(class) = classes.get_mut(&path) {
            if let Some(slot) = class.slots.get_mut(&declaration.attribute) {
                slot.derive = Some(declaration.expression.clone());
            }
        }
    }
    for declaration in &constructs.instances {
        let path = class_path(&declaration.class_name);
        if let Some(class) = classes.get_mut(&path) {
            class.instances.insert(
                declaration.name.clone(),
                NamedInstanceSchema {
                    name: declaration.name.clone(),
                    slots: declaration.slots.clone(),
                },
            );
        }
    }
    attach_runtime_instances(module, runtime, &mut classes);
    resolve_local_inheritance(&mut classes);
    let mut enums = BTreeMap::new();
    for (name, enumeration) in &model.enums {
        let class_path = class_path(name);
        let type_value = format!("{module}.{class_path}");
        let enum_docs = documentation.enums.get(name);
        let values = enumeration
            .values
            .iter()
            .map(|value| {
                let value_docs = enum_docs.and_then(|docs| docs.values.get(value));
                EnumValueSchema {
                    name: value.clone(),
                    description: value_docs.and_then(|docs| docs.description.clone()),
                    deprecation: value_docs.and_then(|docs| docs.deprecated.clone()),
                }
            })
            .collect();
        enums.insert(
            class_path,
            EnumSchema {
                name: name.clone(),
                type_value,
                description: enum_docs
                    .and_then(|docs| docs.documentation.description.clone())
                    .or_else(|| non_empty_text(enumeration.definition.as_deref())),
                deprecation: enum_docs.and_then(|docs| docs.documentation.deprecated.clone()),
                values,
            },
        );
    }
    let namespaces = model
        .namespaces
        .iter()
        .map(|(name, namespace)| {
            (
                name.clone(),
                NamespaceSchema {
                    name: name.clone(),
                    prefix: namespace.prefix.clone(),
                    uri: namespace.uri.clone(),
                },
            )
        })
        .collect();
    ModuleSchema {
        name: module.to_string(),
        namespaces,
        classes,
        enums,
        source: runtime.to_json().ok(),
        original_source: None,
        profiles: Vec::new(),
        regions: BTreeMap::new(),
        class_title_regions: BTreeMap::new(),
        transforms: constructs
            .transforms
            .iter()
            .map(|declaration| {
                (
                    declaration.name.clone(),
                    TransformSchema {
                        module: module.to_string(),
                        name: declaration.name.clone(),
                        from: declaration.from.clone(),
                        to: declaration.to.clone(),
                        mappings: declaration
                            .mappings
                            .iter()
                            .map(|mapping| TransformMappingSchema {
                                slot: mapping.slot.clone(),
                                expression: mapping.expression.clone(),
                            })
                            .collect(),
                        from_version: declaration.from_version.clone(),
                        to_version: declaration.to_version.clone(),
                    },
                )
            })
            .collect(),
        version: runtime.model().versions.get(module).cloned().or_else(|| {
            let mut versions = runtime.model().versions.values();
            let first = versions.next()?;
            versions.next().is_none().then(|| first.clone())
        }),
    }
}

/// Attach the named instances a model declares at its top level (`instances
/// { … }` collections and top-level `instance` declarations) to the classes
/// they name (Extension 1, *Instances, mappings and transforms*). The LutaML
/// runtime reads these declarations; each typed instance is a named instance
/// of its class, exposed through `model.instance`, `model.instances` and
/// `model.describe`.
fn attach_runtime_instances(
    module: &str,
    runtime: &LmlRuntime,
    classes: &mut BTreeMap<String, ClassSchema>,
) {
    for instance in runtime.hydrate_all() {
        let Some(name) = instance.name.clone() else {
            continue;
        };
        let type_name = instance
            .type_name
            .as_deref()
            .or(instance.isa.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let Some(type_name) = type_name else {
            continue;
        };
        let Some(path) = resolve_instance_class(type_name, classes) else {
            continue;
        };
        let slots = instance_slots(module, &instance, classes);
        if let Some(class) = classes.get_mut(&path) {
            class
                .instances
                .insert(name.clone(), NamedInstanceSchema { name, slots });
        }
    }
}

/// The class path in the module's classes a top-level instance's type names:
/// a class path, a class name, or a type value qualified with the module.
fn resolve_instance_class(name: &str, classes: &BTreeMap<String, ClassSchema>) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidates: Vec<String> = vec![
        class_path(trimmed),
        trimmed.to_string(),
        class_path(
            trimmed
                .rsplit_once('.')
                .map(|(_, rest)| rest)
                .unwrap_or(trimmed),
        ),
    ];
    for candidate in &candidates {
        if classes.contains_key(candidate) {
            return Some(candidate.clone());
        }
    }
    classes
        .iter()
        .find(|(_, class)| class.name == trimmed || class.type_value == trimmed)
        .map(|(path, _)| path.clone())
}

/// The slot values of a hydrated top-level instance, converting nested
/// instances and reference values to the engine's value model.
fn instance_slots(
    module: &str,
    instance: &lutaml_rs::lml::HydratedInstance,
    classes: &BTreeMap<String, ClassSchema>,
) -> BTreeMap<String, Value> {
    let mut slots = BTreeMap::new();
    for (name, attribute) in &instance.attributes {
        if matches!(name.as_str(), "Comment" | "definition") {
            continue;
        }
        let value = if let Some(literal) = &attribute.value {
            if literal.as_value().is_null() {
                continue;
            }
            value_from_json(literal.as_value())
        } else if !attribute.instances.is_empty() {
            Value::List(
                attribute
                    .instances
                    .iter()
                    .map(|nested| hydrated_instance_value(module, nested, classes))
                    .collect(),
            )
        } else if let Some(reference) = &attribute.reference {
            Value::Reference(reference.clone())
        } else {
            continue;
        };
        slots.insert(name.clone(), value);
    }
    slots
}

/// A nested instance value: a node of its class where the type resolves,
/// otherwise a map of its slots.
fn hydrated_instance_value(
    module: &str,
    instance: &lutaml_rs::lml::HydratedInstance,
    classes: &BTreeMap<String, ClassSchema>,
) -> Value {
    let slots = instance_slots(module, instance, classes);
    let type_name = instance
        .type_name
        .as_deref()
        .or(instance.isa.as_deref())
        .and_then(|name| resolve_instance_class(name, classes));
    match type_name {
        Some(path) => {
            let mut node = Node::new(format!("{module}.{path}"));
            node.slots = slots;
            Value::Node(Box::new(node))
        }
        None => Value::Map(slots),
    }
}

/// A non-empty trimmed definition text, where the model declares one.
fn non_empty_text(text: Option<&str>) -> Option<String> {
    let text = text?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

impl Cardinality {
    fn from_lml(cardinality: &LmlCardinality) -> Self {
        Cardinality {
            min: cardinality.min.clone(),
            max: cardinality.max.clone(),
        }
    }
}

fn enum_values(model: &CompiledModel, resolved: &CompiledTypeRef) -> Vec<String> {
    match resolved {
        CompiledTypeRef::Model(name) => model
            .enums
            .get(name)
            .map(|enumeration| enumeration.values.clone())
            .unwrap_or_default(),
        CompiledTypeRef::Collection(inner) => enum_values(model, inner),
        CompiledTypeRef::Builtin(_) | CompiledTypeRef::Unknown(_) => Vec::new(),
    }
}

fn value_from_json(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Nil,
        serde_json::Value::Bool(flag) => Value::Boolean(*flag),
        serde_json::Value::Number(number) => Value::Number(number.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(text) => Value::Text(text.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(value_from_json).collect()),
        serde_json::Value::Object(map) => Value::Map(
            map.iter()
                .map(|(key, value)| (key.clone(), value_from_json(value)))
                .collect(),
        ),
    }
}

/// The type-value spelling of a class name (Core I, *Type values*): case
/// boundaries become hyphens and the name is lowercase — `IsoIdentifier` →
/// `iso-identifier`, `XMLParser` → `xml-parser`.
pub fn kebab_case(name: &str) -> String {
    let characters: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (index, character) in characters.iter().enumerate() {
        if matches!(character, '_' | '-' | ' ' | '.') {
            if !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            continue;
        }
        if character.is_uppercase() {
            let previous = index.checked_sub(1).map(|position| characters[position]);
            let next = characters.get(index + 1).copied();
            let boundary = match previous {
                None => false,
                Some(previous) if previous.is_lowercase() || previous.is_ascii_digit() => true,
                Some(previous) if previous.is_uppercase() => {
                    next.is_some_and(|next| next.is_lowercase())
                }
                _ => false,
            };
            if boundary && !out.is_empty() && !out.ends_with('-') {
                out.push('-');
            }
            out.extend(character.to_lowercase());
        } else {
            out.extend(character.to_lowercase());
        }
    }
    out.trim_matches('-').to_string()
}

/// The class path of a class name: each dot-separated segment is spelled in
/// kebab case and the segments are kept (`Section.Scope` → `section.scope`,
/// `IsoIdentifier` → `iso-identifier`).
pub fn class_path(name: &str) -> String {
    let name = name.trim();
    if !name.contains('.') {
        return kebab_case(name);
    }
    name.split('.')
        .map(kebab_case)
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join(".")
}

/// One `use` line: the module name, the path given with `from`, where one is
/// given, and the version constraint given after `@` or with `version:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseStatement {
    /// The module name: the first token of the line, before any `@version`.
    pub module: String,
    /// The path after `from "…"`, where the import names one.
    pub from: Option<String>,
    /// The version constraint: after `@` on the module name (`rice@1.2.0`) or
    /// with `version: "…"`. The `version:` form wins where both appear.
    pub version: Option<String>,
}

/// Parse the rest-of-line text of a `use` statement: `rice from
/// "models/rice.lml"`, `rice@1.2.0 from "models/rice.lml"`, `rice from
/// "models/rice.lml" version: "1.0"`, `rice@1.2.0`, or `iso-standard`.
pub fn parse_use_statement(text: &str) -> Option<UseStatement> {
    let trimmed = text.trim();
    let (token, mut rest) = match trimmed.split_once(char::is_whitespace) {
        Some((token, rest)) => (token, rest.trim()),
        None => (trimmed, ""),
    };
    if token.is_empty() {
        return None;
    }
    let (module, mut version) = match token.split_once('@') {
        Some((module, version)) => {
            if module.is_empty() {
                return None;
            }
            (module, (!version.is_empty()).then(|| version.to_string()))
        }
        None => (token, None),
    };
    let mut from = None;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("from") {
            if after.starts_with(char::is_whitespace) {
                if let Some((path, remaining)) = take_quoted(after.trim_start()) {
                    from = Some(path);
                    rest = remaining.trim();
                    continue;
                }
            }
        }
        if let Some(after) = rest.strip_prefix("version:") {
            if let Some((value, remaining)) = take_quoted(after.trim_start()) {
                version = Some(value);
                rest = remaining.trim();
                continue;
            }
        }
        break;
    }
    Some(UseStatement {
        module: module.to_string(),
        from,
        version,
    })
}

/// A double-quoted string at the start of `text`: its value and the text
/// after the closing quote.
fn take_quoted(text: &str) -> Option<(String, &str)> {
    let mut characters = text.char_indices();
    let (_, quote) = characters.next()?;
    if quote != '"' {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for (index, character) in characters {
        if escaped {
            out.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => return Some((out, &text[index + 1..])),
            other => out.push(other),
        }
    }
    None
}

/// Load the model schemas the document imports: a `use <module> from
/// "<path>"` resolves relative to `base` — the directory of the document —
/// and a `use <module>` without `from` resolves through the model registry
/// ([`crate::registry`]).
///
/// Every path that cannot be resolved or loaded is a diagnostic: a relative
/// path with no base is `SG-Unresolved-003`, a path that does not exist is
/// `SG-IO-001`, a file that cannot be read is `SG-IO-002`, and a file that
/// does not load as LML is `SG-Lex-001`. When a `selagraph.lock` exists in
/// `base` and carries an entry for the module, the model bytes are hashed and
/// a mismatch with the lock entry's checksum is `SG-Model-002` and the model
/// is not loaded. The path of a `use` with a suffix other than `.lml` or
/// `.selm` is left to the model layer.
///
/// The load goes through the engine's vocabulary cache ([`crate::cache`]): a
/// document whose `use` set, lockfile and model files are unchanged reuses the
/// vocabulary without reading the model files again.
pub fn load_imports(
    root: &Node,
    base: Option<&Path>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vocabulary {
    crate::cache::load_imports(root, base, diagnostics)
}

/// The result of loading a document's imports without the vocabulary cache.
pub(crate) struct ImportLoad {
    /// The vocabulary of the loaded modules.
    pub vocabulary: Vocabulary,
    /// The diagnostics of resolving and loading the imports, including a
    /// malformed lockfile.
    pub diagnostics: Vec<Diagnostic>,
    /// The model files the load consulted — the resolved model files and the
    /// expected paths of `use` declarations whose model did not resolve — so
    /// a change to any of them invalidates a cached vocabulary.
    pub files: Vec<PathBuf>,
    /// How many model files were resolved, read and loaded.
    pub model_loads: u64,
    /// Whether the result depends only on the `use` set, the lockfile and
    /// `files`; `false` when a named import may resolve through the mutable
    /// model registry.
    pub cacheable: bool,
}

/// Load the model schemas the `use` statements name, reading every model file,
/// and report which files the result depends on.
pub(crate) fn load_imports_uncached(
    statements: &[UseStatement],
    base: Option<&Path>,
) -> ImportLoad {
    let mut vocabulary = Vocabulary::default();
    let mut diagnostics = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut model_loads = 0u64;
    let mut cacheable = true;
    let lock = crate::registry::read_lockfile_for(base, &mut diagnostics);
    let config = crate::registry::effective_config();
    let builtin = crate::modules::ModuleLibrary::builtin();
    let local_registries = crate::registry::local_registry_dirs(base, &config);
    for statement in statements {
        watch_import(
            statement,
            &mut ImportWatch {
                base,
                lock: &lock,
                config: &config,
                local_registries: &local_registries,
                builtin: &builtin,
                files: &mut files,
                cacheable: &mut cacheable,
            },
        );
        match crate::registry::resolve_import_with_config(statement, base, &lock, &config) {
            Ok(crate::registry::ImportResolution::Resolved(resolved)) => {
                model_loads += 1;
                if !files.contains(&resolved.path) {
                    files.push(resolved.path.clone());
                }
                match load_module(
                    &statement.module,
                    &resolved.location,
                    &resolved.bytes,
                    Some(&resolved.path),
                    &mut files,
                    &mut diagnostics,
                ) {
                    Ok(module) => {
                        vocabulary.modules.insert(statement.module.clone(), module);
                    }
                    Err(errors) => diagnostics.extend(errors),
                }
            }
            Ok(crate::registry::ImportResolution::Skipped) => {}
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    ImportLoad {
        vocabulary,
        diagnostics,
        files,
        model_loads,
        cacheable,
    }
}

/// The state the import watcher reads and updates.
struct ImportWatch<'a> {
    base: Option<&'a Path>,
    lock: &'a BTreeMap<String, crate::registry::LockEntry>,
    config: &'a crate::registry::RegistryConfig,
    local_registries: &'a [(PathBuf, crate::registry::RegistrySource)],
    builtin: &'a crate::modules::ModuleLibrary,
    files: &'a mut Vec<PathBuf>,
    cacheable: &'a mut bool,
}

/// Record the file path a `use` statement depends on, even where the file is
/// missing so its creation invalidates the cache, and mark the load uncacheable
/// where a named import may resolve through the model registry.
fn watch_import(statement: &UseStatement, watch: &mut ImportWatch<'_>) {
    let ImportWatch {
        base,
        lock,
        config,
        local_registries,
        builtin,
        files,
        cacheable,
    } = watch;
    let base = *base;
    if let Some(from) = statement.from.as_deref() {
        if is_import_path(from) {
            if let Some(path) = crate::registry::from_path(from, base) {
                if !files.contains(&path) {
                    files.push(path);
                }
            }
        }
        return;
    }
    if builtin.has_module(&statement.module) {
        let registry_has_module = local_registries
            .iter()
            .any(|(directory, _)| directory.join(&statement.module).is_dir());
        if !registry_has_module && !lock.contains_key(&statement.module) {
            return;
        }
    }
    if !local_registries.is_empty() || config.url.is_some() {
        **cacheable = false;
        return;
    }
    if let Some(entry) = lock.get(&statement.module) {
        if crate::registry::registry_is_http_url(&entry.location) {
            **cacheable = false;
            return;
        }
        let path = crate::registry::model_path(&entry.location, base);
        if !files.contains(&path) {
            files.push(path);
        }
    }
}

/// The `use` statements a document declares, in document order.
pub(crate) fn collect_use_statements(node: &Node) -> Vec<UseStatement> {
    let mut out = Vec::new();
    collect_use_statements_into(node, &mut out);
    out
}

fn collect_use_statements_into(node: &Node, out: &mut Vec<UseStatement>) {
    for value in &node.content {
        if let Value::Node(child) = value {
            if child.type_value == "use" {
                if let Some(Value::Text(text)) = child.content.first() {
                    if let Some(statement) = parse_use_statement(text) {
                        out.push(statement);
                    }
                }
            }
            collect_use_statements_into(child, out);
        }
    }
}

/// Whether an import path names a model file: `.lml` (a plain LutaML LML
/// schema) or `.selm` (a Selagraph model file: LutaML LML plus the Selagraph
/// model extension).
pub(crate) fn is_model_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("lml") || extension.eq_ignore_ascii_case("selm")
        })
}

/// Whether an import path names a schema in a non-LML schema language that
/// the engine imports as a model (Extension 1, *Schema import*): XML Schema
/// (`.xsd`), JSON Schema (`.json`), RELAX NG (`.rng`, `.rnc`), EXPRESS
/// (`.expr`, `.exp`) or UML/XMI (`.xmi`, `.uml`). A path with any other
/// suffix is still a schema import so an unsupported schema language is
/// reported as `SG-Schema-002` (Extension 1, *Schema import*, SHALL 2).
pub(crate) fn is_schema_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| !matches!(extension.to_ascii_lowercase().as_str(), "lml" | "selm"))
}

/// Whether an import path names a file the import loader resolves: a model
/// file or a schema file.
pub(crate) fn is_import_path(path: &str) -> bool {
    is_model_path(path) || is_schema_path(path)
}

fn load_module(
    module: &str,
    location: &str,
    bytes: &[u8],
    path: Option<&Path>,
    dependencies: &mut Vec<PathBuf>,
    _diagnostics: &mut Vec<Diagnostic>,
) -> Result<ModuleSchema, Vec<Diagnostic>> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        vec![import_diagnostic(
            "SG-IO-002",
            location,
            format!("`use {module} from \"{location}\"`: the model file is not UTF-8 text"),
        )]
    })?;
    let kind = crate::model::ModelFileKind::for_location(location);
    if kind == crate::model::ModelFileKind::Schema {
        return crate::model_import::import_schema_at(module, location, text, path, dependencies);
    }
    let model_file = crate::model::ModelFile::parse(text, kind);
    if !model_file.diagnostics.is_empty() {
        return Err(model_file.diagnostics);
    }
    let runtime = LmlRuntime::from_lml(&model_file.lml).map_err(|error| {
        let code = if error.kind == lutaml_rs::lml::LmlErrorKind::Io {
            "SG-IO-002"
        } else {
            "SG-Lex-001"
        };
        vec![import_diagnostic(
            code,
            location,
            format!("`use {module} from \"{location}\"`: the model file does not load: {error}"),
        )]
    })?;
    let mut schema = module_from_runtime_with(
        module,
        &runtime,
        &model_file.documentation,
        &model_file.constructs,
    );
    let profile = model_file.document_profile();
    schema.profiles = profile.profiles;
    schema.regions = profile.regions;
    schema.class_title_regions = profile.class_title_regions;
    schema.original_source = Some(text.to_string());
    synthesize_profile_classes(&mut schema);
    let construct_diagnostics = validate_constructs(&schema, &model_file.constructs, location);
    if !construct_diagnostics.is_empty() {
        return Err(construct_diagnostics);
    }
    let acyclic_diagnostics = validate_profile_acyclic(&schema, location);
    if !acyclic_diagnostics.is_empty() {
        return Err(acyclic_diagnostics);
    }
    Ok(schema)
}

/// Check that every slot a profile class block declares `acyclic` names a
/// slot of the class (Extension 1, *Constraints*): a name that is not a slot
/// of the class is `SG-Model-004`.
fn validate_profile_acyclic(schema: &ModuleSchema, location: &str) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for profile in &schema.profiles {
        for declaration in &profile.classes {
            let Some(names) = &declaration.acyclic else {
                continue;
            };
            let path = class_path(&declaration.name);
            let class = schema.classes.get(&path);
            for name in names {
                let declared = class.is_some_and(|class| class.slots.contains_key(name));
                if !declared {
                    diagnostics.push(import_diagnostic(
                        "SG-Model-004",
                        location,
                        format!(
                            "`use {} from \"{location}\"`: the `acyclic` declaration of profile class `{}` names `{name}`, which is not a slot of the class",
                            schema.name, declaration.name
                        ),
                    ));
                }
            }
        }
    }
    diagnostics
}

/// Check that every derived slot and named instance declaration of a model
/// names a class and attribute the model declares: a declaration that names
/// neither is `SG-Model-004`.
fn validate_constructs(
    schema: &ModuleSchema,
    constructs: &ModelConstructs,
    location: &str,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for declaration in &constructs.derived_slots {
        let path = class_path(&declaration.class_name);
        match schema.classes.get(&path) {
            None => diagnostics.push(import_diagnostic(
                "SG-Model-004",
                location,
                format!(
                    "`use {} from \"{location}\"`: the derived slot `{}` names no class `{}`",
                    schema.name, declaration.attribute, declaration.class_name
                ),
            )),
            Some(class) if !class.slots.contains_key(&declaration.attribute) => {
                diagnostics.push(import_diagnostic(
                    "SG-Model-004",
                    location,
                    format!(
                        "`use {} from \"{location}\"`: the derived slot `{}` names no attribute of `{}`",
                        schema.name, declaration.attribute, declaration.class_name
                    ),
                ))
            }
            Some(_) => {}
        }
    }
    for declaration in &constructs.transforms {
        match (&declaration.from_version, &declaration.to_version) {
            (Some(_), None) | (None, Some(_)) => diagnostics.push(import_diagnostic(
                "SG-Model-004",
                location,
                format!(
                    "`use {} from \"{location}\"`: the migration transform `{}` declares only one of its versions",
                    schema.name, declaration.name
                ),
            )),
            (Some(from), Some(to))
                if crate::registry::compare_versions(from, to) != std::cmp::Ordering::Less =>
            {
                diagnostics.push(import_diagnostic(
                    "SG-Model-004",
                    location,
                    format!(
                        "`use {} from \"{location}\"`: the migration transform `{}` does not move from a version to a later version (`{from}` to `{to}`)",
                        schema.name, declaration.name
                    ),
                ))
            }
            _ => {}
        }
    }
    for declaration in &constructs.instances {
        let path = class_path(&declaration.class_name);
        match schema.classes.get(&path) {
            None => diagnostics.push(import_diagnostic(
                "SG-Model-004",
                location,
                format!(
                    "`use {} from \"{location}\"`: the named instance `{}` names no class `{}`",
                    schema.name, declaration.name, declaration.class_name
                ),
            )),
            Some(class) => {
                for slot in declaration.slots.keys() {
                    if !class.slots.contains_key(slot) {
                        diagnostics.push(import_diagnostic(
                            "SG-Model-004",
                            location,
                            format!(
                                "`use {} from \"{location}\"`: the named instance `{}` fills `{slot}`, which is no attribute of `{}`",
                                schema.name, declaration.name, declaration.class_name
                            ),
                        ));
                    }
                }
            }
        }
    }
    diagnostics
}

pub(crate) fn import_diagnostic(code: &str, from: &str, message: String) -> Diagnostic {
    let (constraint, suggestion) = if code == "SG-Unresolved-003" {
        (
            Some("module: a module name or a path given with `from`".to_string()),
            Some("Correct the module name or give its path with `from`.".to_string()),
        )
    } else {
        (None, None)
    };
    Diagnostic {
        constraint,
        suggestion,
        code: code.to_string(),
        path: String::new(),
        slot: None,
        value: Some(from.to_string()),
        message,
        span: None,
    }
}

/// Resolve the slot-first components of the document (Core I, *Slot-first
/// components*): a group keyed by a class-valued slot name
/// (`verification { … }`) fills that slot, and its class is the class the
/// slot's type names — the component node takes that class's type value.
///
/// A component whose `type:` already names a class is left as authored, and a
/// group whose key names no slot of the parent class is left for
/// [`validate`] to report.
pub fn resolve_slot_components(document: &mut Document) {
    let vocabulary = document.vocabulary.clone();
    resolve_components_node(&mut document.root, &vocabulary);
}

fn resolve_components_node(node: &mut Node, vocabulary: &Vocabulary) {
    if vocabulary.class(&node.type_value).is_some() {
        let slots: Vec<(String, String)> = {
            let class = vocabulary
                .class(&node.type_value)
                .expect("the class is in the vocabulary");
            class
                .slots
                .iter()
                .filter_map(|(name, slot)| {
                    slot_class_type(vocabulary, &class.type_value, slot.type_name.as_deref())
                        .map(|expected| (name.clone(), expected))
                })
                .collect()
        };
        for (name, expected) in slots {
            if let Some(value) = node.slots.get_mut(&name) {
                resolve_component_value(value, &name, &expected);
            }
        }
    }
    for value in node.slots.values_mut() {
        resolve_components_value(value, vocabulary);
    }
    for value in &mut node.content {
        resolve_components_value(value, vocabulary);
    }
}

fn resolve_components_value(value: &mut Value, vocabulary: &Vocabulary) {
    match value {
        Value::Node(child) => resolve_components_node(child, vocabulary),
        Value::List(items) => {
            for item in items {
                resolve_components_value(item, vocabulary);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                resolve_components_value(item, vocabulary);
            }
        }
        _ => {}
    }
}

fn resolve_component_value(value: &mut Value, slot_name: &str, expected: &str) {
    match value {
        Value::Node(child) => {
            if child.type_value == slot_name {
                child.type_value = expected.to_string();
            }
        }
        Value::List(items) => {
            for item in items {
                resolve_component_value(item, slot_name, expected);
            }
        }
        Value::Map(map) => {
            for item in map.values_mut() {
                resolve_component_value(item, slot_name, expected);
            }
        }
        _ => {}
    }
}

/// Validate the document's typed nodes against the loaded vocabulary
/// (Extension 5; R3): `SG-Unresolved-001` for a type value whose first
/// segment names a loaded model but whose class resolves to no class of that
/// model, `SG-Type-002` for a required slot that is not filled, and
/// `SG-Type-004` for a value outside the permitted values of its slot.
///
/// A media node (`figure`, `image` or `media`) without non-empty alternative
/// text is reported as `SG-IO-005` (Extension 3, *Accessible projections*:
/// a conforming processor SHALL report a media node without its required
/// alternative text as a diagnostic), naming the slot `alt`.
///
/// Only what the loaded LML declares is checked here: a type value naming no
/// loaded model and an unknown slot name are left to the full validator. The
/// document-level constraints — identifiers, attachment resources, references,
/// CURIEs, language and script registers, cardinality, patterns and the
/// lexical spans — are reported by [`crate::validate::validate`].
pub fn validate(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    validate_node(
        &document.root,
        "document",
        &document.vocabulary,
        diagnostics,
    );
    validate_inline_roles(document, diagnostics);
    validate_module_configs(document, diagnostics);
    validate_metadata(document, diagnostics);
    crate::primmel::validate_profile_nodes(document, diagnostics);
    crate::validate::validate(document, diagnostics);
}

/// Whether a node is a media node: a `figure`, `image` or `media` class,
/// either as the whole type value or as its last segment.
fn is_media_node(node: &Node) -> bool {
    let type_value = node.type_value.as_str();
    let leaf = type_value.rsplit('.').next().unwrap_or(type_value);
    matches!(leaf, "figure" | "image" | "media")
}

/// Whether a media node carries alternative text: a non-empty `alt` slot
/// (a non-empty text, or a localized value with a non-empty entry).
fn has_alternative_text(node: &Node) -> bool {
    match node.slots.get("alt") {
        Some(Value::Text(text)) => !text.trim().is_empty(),
        Some(Value::Localized(map)) => map.values().any(|text| !text.trim().is_empty()),
        _ => false,
    }
}

fn validate_media_alt(node: &Node, path: &str, diagnostics: &mut Vec<Diagnostic>) {
    if !is_media_node(node) || has_alternative_text(node) {
        return;
    }
    diagnostics.push(Diagnostic {
        constraint: Some(format!("{}.alt: required", node.type_value)),
        suggestion: Some("Add the `alt` slot with alternative text.".to_string()),
        code: "SG-IO-005".to_string(),
        path: path.to_string(),
        slot: Some("alt".to_string()),
        value: Some(node.type_value.clone()),
        message: format!(
            "the media node `{}` declares no alternative text",
            node.type_value
        ),
        span: node.type_span_or_span(),
    });
}

fn validate_node(
    node: &Node,
    path: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    validate_node_inner(node, path, vocabulary, false, diagnostics);
}

/// Whether a node is a table data block: its `format` slot is `table`
/// (Extension 2, *The table format*). The node's type names the type of its
/// rows; the rows are the instances, so the container's own class checks
/// (required slots, role and content model) do not apply to it.
pub(crate) fn is_table_data_block(node: &Node) -> bool {
    match node.slots.get("format") {
        Some(Value::Text(format)) if format.trim().eq_ignore_ascii_case("table") => true,
        Some(Value::Text(format))
            if matches!(
                format.trim().to_ascii_lowercase().as_str(),
                "json" | "yaml" | "lml" | "toml"
            ) =>
        {
            !node.content.is_empty()
                && node
                    .content
                    .iter()
                    .all(|value| matches!(value, Value::Node(_)))
                && node
                    .slots
                    .keys()
                    .all(|key| matches!(key.as_str(), "format" | "schema"))
        }
        _ => false,
    }
}

/// Whether a node is a data block whose format the engine does not read: its
/// content is preserved as written and its slots are not filled, so the class
/// checks of the node's type do not apply to it (SG-Surface-002 is reported
/// by the data reader).
pub(crate) fn is_unsupported_data_block(node: &Node) -> bool {
    matches!(
        node.slots.get("format"),
        Some(Value::Text(format))
            if !matches!(
                format.trim().to_ascii_lowercase().as_str(),
                "json" | "yaml" | "xml" | "table" | "lml" | "toml"
            )
    )
}

fn validate_node_inner(
    node: &Node,
    path: &str,
    vocabulary: &Vocabulary,
    table_row: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    validate_media_alt(node, path, diagnostics);
    let table_container = is_table_data_block(node);
    let skip_class = table_container || is_unsupported_data_block(node);
    if let Some((module_name, class_path)) = node.type_value.split_once('.') {
        if let Some(module) = vocabulary.module(module_name) {
            match module.class(class_path) {
                // A `<module>.meta { … }` metadata block is named by its
                // module, not typed as a class; validate_metadata checks it.
                None if class_path == "meta" && node.type_span.is_none() => {}
                None => {
                    let class_path = node
                        .type_value
                        .split_once('.')
                        .map(|(_, path)| path)
                        .unwrap_or(class_path);
                    let candidates: Vec<&str> =
                        module.classes.keys().map(|class| class.as_str()).collect();
                    let suggestion = nearest_candidate(class_path, candidates.iter().copied())
                        .map(|candidate| format!("Use \"{module_name}.{candidate}\"."));
                    diagnostics.push(Diagnostic {
                        constraint: Some(format!(
                            "type: {module_name}.<class>; loaded model `{module_name}` declares: {}",
                            candidates.join(", ")
                        )),
                        suggestion,
                        code: "SG-Unresolved-001".to_string(),
                        path: path.to_string(),
                        slot: None,
                        value: Some(node.type_value.clone()),
                        message: format!(
                            "the type value `{}` resolves to no class of the model `{module_name}`",
                            node.type_value
                        ),
                        span: node.type_span_or_span(),
                    })
                }
                Some(class) if !skip_class => {
                    validate_role(node, path, vocabulary, diagnostics);
                    validate_content_model(node, path, vocabulary, diagnostics);
                    validate_surface(node, path, module_name, vocabulary, diagnostics);
                    validate_slots(node, path, class, vocabulary, table_row, diagnostics);
                }
                Some(_) => {}
            }
        }
    }
    for (slot, value) in &node.slots {
        validate_value(value, &format!("{path}.{slot}"), vocabulary, diagnostics);
    }
    for value in &node.content {
        match value {
            Value::Node(child) => {
                let child_path = child_path(path, child);
                validate_node_inner(child, &child_path, vocabulary, table_container, diagnostics);
            }
            other => validate_value(other, path, vocabulary, diagnostics),
        }
    }
}

/// The diagnostic of a used deprecated class or slot (R3, `SG-Type-013`,
/// Extension 1, *Versioning*): the message names the replacement the model
/// declares, where it names one; the use remains valid. Emitted by the static
/// checker ([`crate::check`]), not at parse time, so a document using a
/// deprecated declaration still parses.
pub(crate) fn deprecation_diagnostic(
    path: &str,
    slot: Option<String>,
    value: &str,
    subject: &str,
    deprecation: &Deprecation,
    span: Option<crate::core::Span>,
) -> Diagnostic {
    let suggestion = deprecation
        .replacement
        .as_deref()
        .map(str::trim)
        .filter(|replacement| !replacement.is_empty())
        .map(|replacement| format!("Use \"{replacement}\"."));
    Diagnostic {
        constraint: Some(format!("deprecated: {subject}")),
        suggestion,
        code: "SG-Type-013".to_string(),
        path: path.to_string(),
        slot,
        value: Some(value.to_string()),
        message: deprecation_message(subject, deprecation),
        span,
    }
}

pub(crate) fn deprecation_message(subject: &str, deprecation: &Deprecation) -> String {
    let mut message = format!("{subject} is deprecated");
    if let Some(version) = deprecation
        .version
        .as_deref()
        .map(str::trim)
        .filter(|version| !version.is_empty())
    {
        message.push_str(&format!(" since version {version}"));
    }
    if let Some(replacement) = deprecation
        .replacement
        .as_deref()
        .map(str::trim)
        .filter(|replacement| !replacement.is_empty())
    {
        message.push_str(&format!("; use `{replacement}`"));
    }
    message
}

fn validate_value(
    value: &Value,
    path: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    match value {
        Value::Node(child) => {
            let child_path = child_path(path, child);
            validate_node(child, &child_path, vocabulary, diagnostics);
        }
        Value::List(items) => {
            for item in items {
                validate_value(item, path, vocabulary, diagnostics);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                validate_value(item, path, vocabulary, diagnostics);
            }
        }
        Value::Text(_)
        | Value::Number(_)
        | Value::Quantity(_)
        | Value::Boolean(_)
        | Value::Nil
        | Value::Localized(_)
        | Value::Reference(_)
        | Value::Expression(_)
        | Value::Temporal(_)
        | Value::Interval(_)
        | Value::Version(_)
        | Value::Formula(_) => {}
    }
}

/// Whether a node fills a class slot of the same name through its structural
/// keys: the parser keeps `type`, `id` and `locale` on the node itself, and
/// materialization maps the node identifier into an `id` slot. A profile class
/// that declares one of these names (the `selm` profile's `Node.type` and the
/// `primmel` profile's `id` slots) reads the structural value as that slot.
fn structural_slot_filled(node: &Node, name: &str) -> bool {
    match name {
        "type" => node.type_span.is_some(),
        "id" => node.id.is_some(),
        "locale" => node.locale.is_some(),
        _ => false,
    }
}

fn validate_slots(
    node: &Node,
    path: &str,
    class: &ClassSchema,
    vocabulary: &Vocabulary,
    skip_required: bool,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if class.closed {
        let declared: Vec<&str> = class.slots.keys().map(String::as_str).collect();
        for name in node.slots.keys() {
            if class.slots.contains_key(name) {
                continue;
            }
            let suggestion = crate::core::nearest_candidate(name, declared.iter().copied())
                .map(|nearest| format!("Use \"{nearest}\"."));
            diagnostics.push(Diagnostic {
                constraint: Some(format!(
                    "{}.slots: enum({})",
                    class.type_value,
                    declared.join(", ")
                )),
                suggestion,
                code: "SG-Unresolved-002".to_string(),
                path: format!("{path}.{name}"),
                slot: Some(name.clone()),
                value: Some(name.clone()),
                message: format!(
                    "`{name}` resolves to no slot of `{}`: the schema admits no additional property",
                    class.type_value
                ),
                span: node.slot_span(name),
            });
        }
    }
    for slot in class.slots.values() {
        let filled = node
            .slots
            .get(&slot.name)
            .is_some_and(|value| !matches!(value, Value::Nil))
            || structural_slot_filled(node, &slot.name);
        if slot.required && !filled && !skip_required && slot.derive.is_none() {
            diagnostics.push(Diagnostic {
                constraint: Some(format!("{}.{}: required", class.type_value, slot.name)),
                suggestion: Some(format!("Add the slot `{}`.", slot.name)),
                code: "SG-Type-002".to_string(),
                path: path.to_string(),
                slot: Some(slot.name.clone()),
                value: None,
                message: format!(
                    "`{}` is a required slot of `{}` and is not filled",
                    slot.name, class.type_value
                ),
                span: node.type_span_or_span(),
            });
            continue;
        }
        if let Some(value) = node.slots.get(&slot.name) {
            if let Some(expected) =
                slot_class_type(vocabulary, &class.type_value, slot.type_name.as_deref())
            {
                for candidate in slot_node_types(value) {
                    if !vocabulary.is_subtype(candidate, &expected) {
                        diagnostics.push(Diagnostic {
                            constraint: Some(format!(
                                "{}.{}: {}",
                                class.type_value, slot.name, slot.type_name.as_deref().unwrap_or(&expected)
                            )),
                            suggestion: Some(format!("Use a `{expected}`.")),
                            code: "SG-Type-001".to_string(),
                            path: format!("{path}.{}", slot.name),
                            slot: Some(slot.name.clone()),
                            value: Some(candidate.to_string()),
                            message: format!(
                                "`{candidate}` is not a `{expected}`, the type of slot `{}` of `{}`",
                                slot.name, class.type_value
                            ),
                            span: node.slot_span(&slot.name),
                        });
                    }
                }
            }
        }
        if let Some(value) = node.slots.get(&slot.name) {
            validate_slot_value_constraints(
                slot,
                value,
                &class.type_value,
                &format!("{path}.{}", slot.name),
                node.slot_span(&slot.name),
                diagnostics,
            );
        }
        if slot.values.is_empty() {
            continue;
        }
        // An annotation section's nature is checked by the annotation profile
        // as `SG-Unresolved-008` (Extension 8, *Layers, sections and
        // natures*), not as a plain enum value.
        if is_annotation_nature_slot(class, slot) {
            continue;
        }
        // A profile-declared kind enum is checked by the annotation profile
        // as `SG-Unresolved-008` (Extension 8, *Kinds: an open enumeration*).
        if is_profile_kind_slot(class, slot, vocabulary) {
            continue;
        }
        // A bracket annotation entry (`{1|kind|…}`) carries its kind for the
        // annotation profile to validate as `SG-Unresolved-008`.
        if slot.name == "kind"
            && node.slots.contains_key("parameters")
            && class.type_value.ends_with(".annotation")
        {
            continue;
        }
        let Some(value) = node.slots.get(&slot.name) else {
            continue;
        };
        for candidate in value_texts(value) {
            if !slot.values.iter().any(|allowed| allowed == &candidate) {
                let allowed: Vec<&str> = slot.values.iter().map(String::as_str).collect();
                let suggestion = nearest_candidate(&candidate, allowed.iter().copied())
                    .map(|nearest| format!("Use \"{nearest}\"."))
                    .unwrap_or_else(|| use_candidates(&allowed));
                diagnostics.push(Diagnostic {
                    constraint: Some(format!(
                        "{}.{}: enum({})",
                        class.type_value,
                        slot.name,
                        slot.values.join(", ")
                    )),
                    suggestion: Some(suggestion),
                    code: "SG-Type-004".to_string(),
                    path: format!("{path}.{}", slot.name),
                    slot: Some(slot.name.clone()),
                    value: Some(candidate.clone()),
                    message: format!(
                        "`{candidate}` is not a permitted value of `{}` of `{}`: {}",
                        slot.name,
                        class.type_value,
                        slot.values.join(", ")
                    ),
                    span: node.slot_span(&slot.name),
                });
            }
        }
    }
}

/// Check the bounds and constant constraint of a slot against its value:
/// `SG-Type-016` for a value outside the numeric, text-length or
/// collection-size bounds, `SG-Type-004` for a value that is not the slot's
/// constant.
pub(crate) fn validate_slot_value_constraints(
    slot: &SlotSchema,
    value: &Value,
    class_type_value: &str,
    path: &str,
    span: Option<crate::core::Span>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if let Some(constant) = &slot.const_value {
        let equal = match (constant, value) {
            (Value::Text(left), Value::Text(right)) => left == right,
            (Value::Number(left), Value::Number(right)) => left == right,
            (Value::Boolean(left), Value::Boolean(right)) => left == right,
            _ => false,
        };
        if !equal {
            diagnostics.push(Diagnostic {
                code: "SG-Type-004".to_string(),
                path: path.to_string(),
                slot: Some(slot.name.clone()),
                value: Some(value_texts(value).join(", ")),
                message: format!(
                    "`{}` is not the constant value `{}` of `{}` of `{}`",
                    value_texts(value).join(", "),
                    value_texts(constant).join(", "),
                    slot.name,
                    class_type_value
                ),
                constraint: None,
                suggestion: None,
                span,
            });
        }
    }
    if slot.bounds.is_empty() {
        return;
    }
    check_bounds_value(
        slot,
        &slot.bounds,
        value,
        class_type_value,
        path,
        span,
        diagnostics,
    );
}

fn check_bounds_value(
    slot: &SlotSchema,
    bounds: &SlotBounds,
    value: &Value,
    class_type_value: &str,
    path: &str,
    span: Option<crate::core::Span>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut report = |message: String, value_text: String| {
        diagnostics.push(Diagnostic {
            code: "SG-Type-016".to_string(),
            path: path.to_string(),
            slot: Some(slot.name.clone()),
            value: Some(value_text),
            message,
            constraint: None,
            suggestion: None,
            span,
        });
    };
    match value {
        Value::Number(number) => {
            let number = *number;
            if let Some(minimum) = bounds.minimum {
                if number < minimum {
                    report(
                        format!(
                            "`{number}` is below the minimum `{minimum}` of `{}` of `{class_type_value}`",
                            slot.name
                        ),
                        number.to_string(),
                    );
                }
            }
            if let Some(maximum) = bounds.maximum {
                if number > maximum {
                    report(
                        format!(
                            "`{number}` is above the maximum `{maximum}` of `{}` of `{class_type_value}`",
                            slot.name
                        ),
                        number.to_string(),
                    );
                }
            }
            if let Some(minimum) = bounds.exclusive_minimum {
                if number <= minimum {
                    report(
                        format!(
                            "`{number}` is not above the exclusive minimum `{minimum}` of `{}` of `{class_type_value}`",
                            slot.name
                        ),
                        number.to_string(),
                    );
                }
            }
            if let Some(maximum) = bounds.exclusive_maximum {
                if number >= maximum {
                    report(
                        format!(
                            "`{number}` is not below the exclusive maximum `{maximum}` of `{}` of `{class_type_value}`",
                            slot.name
                        ),
                        number.to_string(),
                    );
                }
            }
            if let Some(multiple) = bounds.multiple_of {
                if multiple > 0.0 {
                    let quotient = number / multiple;
                    if (quotient - quotient.round()).abs() > 1e-9 {
                        report(
                            format!(
                                "`{number}` is not a multiple of `{multiple}` of `{}` of `{class_type_value}`",
                                slot.name
                            ),
                            number.to_string(),
                        );
                    }
                }
            }
        }
        Value::Text(text) => {
            let length = text.chars().count() as u64;
            if let Some(minimum) = bounds.min_length {
                if length < minimum {
                    report(
                        format!(
                            "`{text}` is shorter than the minimum length `{minimum}` of `{}` of `{class_type_value}`",
                            slot.name
                        ),
                        text.clone(),
                    );
                }
            }
            if let Some(maximum) = bounds.max_length {
                if length > maximum {
                    report(
                        format!(
                            "`{text}` is longer than the maximum length `{maximum}` of `{}` of `{class_type_value}`",
                            slot.name
                        ),
                        text.clone(),
                    );
                }
            }
        }
        Value::List(items) => {
            let length = items.len() as u64;
            if let Some(minimum) = bounds.min_items {
                if length < minimum {
                    report(
                        format!(
                            "the collection has {length} items, fewer than the minimum `{minimum}` of `{}` of `{class_type_value}`",
                            slot.name
                        ),
                        length.to_string(),
                    );
                }
            }
            if let Some(maximum) = bounds.max_items {
                if length > maximum {
                    report(
                        format!(
                            "the collection has {length} items, more than the maximum `{maximum}` of `{}` of `{class_type_value}`",
                            slot.name
                        ),
                        length.to_string(),
                    );
                }
            }
            if bounds.unique_items {
                'outer: for (index, item) in items.iter().enumerate() {
                    if items[..index].iter().any(|seen| seen == item) {
                        report(
                            format!(
                                "the collection has a repeated item of `{}` of `{class_type_value}`",
                                slot.name
                            ),
                            value_texts(item).join(", "),
                        );
                        break 'outer;
                    }
                }
            }
            let item_bounds = SlotBounds {
                min_items: None,
                max_items: None,
                unique_items: false,
                ..bounds.clone()
            };
            for item in items {
                check_bounds_value(
                    slot,
                    &item_bounds,
                    item,
                    class_type_value,
                    path,
                    span,
                    diagnostics,
                );
            }
        }
        _ => {}
    }
}

/// Whether a slot is the nature of an annotation section, whose value the
/// annotation profile validates.
fn is_annotation_nature_slot(class: &ClassSchema, slot: &SlotSchema) -> bool {
    slot.name == "nature"
        && (class.type_value.ends_with(".annotation-section")
            || class.type_value.ends_with(".section")
            || class.type_value == "annotation.section"
            || class.type_value == "annotation.annotation-section")
}

/// Whether a slot is the kind of an annotation class whose profile declares a
/// kind enum: the annotation profile reports a value outside the enum
/// (`SG-Unresolved-008`), so the plain enum check does not repeat it.
fn is_profile_kind_slot(class: &ClassSchema, slot: &SlotSchema, vocabulary: &Vocabulary) -> bool {
    slot.name == "kind" && profile_enum_value(vocabulary, &class.type_value, "kind").is_some()
}

/// The structural kind of a node for the role check and the content model:
/// a heading is a section, a table or list shape is its kind, and any other
/// node is a block.
fn node_structural_kind(node: &Node) -> &'static str {
    if node.slots.contains_key("depth") {
        return "section";
    }
    let leaf = node
        .type_value
        .rsplit('.')
        .next()
        .unwrap_or(node.type_value.as_str());
    if leaf == "table"
        || matches!(node.slots.get("format"), Some(Value::Text(format)) if format == "table")
    {
        return "table";
    }
    if leaf == "list" {
        return "list";
    }
    "block"
}

/// Check the role a profile class declares against the construct the node is:
/// a heading is a section, a table or list its own kind, and any other node a
/// block (`SG-Type-008`).
fn validate_role(
    node: &Node,
    path: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(role) = vocabulary.class_role(&node.type_value) else {
        return;
    };
    let expected = node_structural_kind(node);
    if role != expected {
        diagnostics.push(Diagnostic {
            constraint: Some(format!("{}.role: {expected}", node.type_value)),
            suggestion: Some(format!("Type the construct with a class of the role `{expected}`.")),
            code: "SG-Type-008".to_string(),
            path: path.to_string(),
            slot: None,
            value: Some(role.clone()),
            message: format!(
                "the type value `{}` has the role `{role}`, which does not fit this `{expected}` construct",
                node.type_value
            ),
            span: node.type_span_or_span(),
        });
    }
}

/// Whether a node is a declaration or control node that a content model does
/// not govern.
fn is_control_node(node: &Node) -> bool {
    matches!(
        node.type_value.as_str(),
        "let"
            | "assert"
            | "use"
            | "include"
            | "data"
            | "rule"
            | "for"
            | "repeat"
            | "if"
            | "template"
            | "view"
            | "meta"
            | "preamble"
    )
}

fn has_title(node: &Node) -> bool {
    match node.slots.get("title") {
        Some(Value::Text(text)) => !text.trim().is_empty(),
        Some(Value::Localized(map)) => map.values().any(|text| !text.trim().is_empty()),
        Some(Value::Nil) | None => false,
        Some(_) => true,
    }
}

/// Whether a content-model entry names text content (`statement`,
/// `paragraph`, `text`, `content`, `prose`).
fn entry_matches_text(entry: &str) -> bool {
    matches!(
        entry.trim().to_ascii_lowercase().as_str(),
        "statement" | "paragraph" | "text" | "content" | "prose"
    )
}

/// Resolve a content-model entry naming a class of `module`.
fn content_entry_class(vocabulary: &Vocabulary, module: &str, entry: &str) -> Option<String> {
    let entry = entry.trim();
    if entry.is_empty() {
        return None;
    }
    if entry.contains('.') {
        return vocabulary
            .class(entry)
            .map(|class| class.type_value.clone());
    }
    let schema = vocabulary.module(module)?;
    let path = schema.class_path_for(entry)?;
    vocabulary
        .class(&format!("{module}.{path}"))
        .map(|class| class.type_value.clone())
}

/// Whether a child node matches a content-model entry: its class (or a
/// superclass), its role or its structural kind, or the class leaf.
pub(crate) fn entry_matches_child(
    entry: &str,
    child: &Node,
    module: &str,
    vocabulary: &Vocabulary,
) -> bool {
    let entry = entry.trim();
    if entry.is_empty() || entry == "title" {
        return false;
    }
    let type_value = child.type_value.as_str();
    if type_value == entry {
        return true;
    }
    let leaf = type_value.rsplit('.').next().unwrap_or(type_value);
    let entry_path = class_path(entry);
    if leaf == entry || leaf == entry_path {
        return true;
    }
    if let Some(expected) = content_entry_class(vocabulary, module, entry) {
        if vocabulary.is_subtype(type_value, &expected) {
            return true;
        }
    }
    if let Some(role) = vocabulary.class_role(type_value) {
        if role == entry {
            return true;
        }
    }
    node_structural_kind(child) == entry
}

/// Whether the content of a node satisfies a required content-model entry.
fn content_satisfies(node: &Node, entry: &str, module: &str, vocabulary: &Vocabulary) -> bool {
    for value in &node.content {
        match value {
            Value::Node(child) if !is_control_node(child) => {
                if entry_matches_child(entry, child, module, vocabulary) {
                    return true;
                }
            }
            Value::Text(text) if !text.trim().is_empty() && entry_matches_text(entry) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Check the `requires` and `allows` content model of a profile class against
/// the node's content: a missing required child is `SG-Type-007`, a child the
/// model does not admit is `SG-Type-006`.
fn validate_content_model(
    node: &Node,
    path: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(content) = vocabulary.class_content_model(&node.type_value) else {
        return;
    };
    if content.requires.is_empty() && content.allows.is_empty() {
        return;
    }
    let module = node
        .type_value
        .split_once('.')
        .map(|(module, _)| module)
        .unwrap_or("");
    for required in &content.requires {
        let entry = required.name.trim();
        if entry == "title" {
            if !has_title(node) {
                diagnostics.push(Diagnostic {
                    constraint: Some(format!("{}.content: requires(title)", node.type_value)),
                    suggestion: Some("Give the node a title or delegate it to a region.".to_string()),
                    code: "SG-Type-007".to_string(),
                    path: path.to_string(),
                    slot: Some("title".to_string()),
                    value: Some(entry.to_string()),
                    message: format!(
                        "`{}` requires a title, and the node fills no title and delegates to no region",
                        node.type_value
                    ),
                    span: node.type_span_or_span(),
                });
            }
            continue;
        }
        if !content_satisfies(node, entry, module, vocabulary) {
            diagnostics.push(Diagnostic {
                constraint: Some(format!(
                    "{}.content: requires({})",
                    node.type_value,
                    content
                        .requires
                        .iter()
                        .map(|required| required.name.trim())
                        .collect::<Vec<_>>()
                        .join(", ")
                )),
                suggestion: Some(format!("Add the required child `{entry}`.")),
                code: "SG-Type-007".to_string(),
                path: path.to_string(),
                slot: Some(entry.to_string()),
                value: Some(entry.to_string()),
                message: format!(
                    "`{}` requires the child `{entry}`, and the node content does not carry it",
                    node.type_value
                ),
                span: node.type_span_or_span(),
            });
        }
    }
    let mut allowed: Vec<&str> = content
        .allows
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    allowed.extend(content.requires.iter().map(|entry| entry.name.as_str()));
    for value in &node.content {
        match value {
            Value::Node(child) if !is_control_node(child) => {
                if !allowed
                    .iter()
                    .any(|entry| entry_matches_child(entry, child, module, vocabulary))
                {
                    let suggestion = nearest_candidate(
                        child
                            .type_value
                            .rsplit('.')
                            .next()
                            .unwrap_or(&child.type_value),
                        allowed.iter().copied(),
                    )
                    .map(|nearest| format!("Use \"{nearest}\"."));
                    diagnostics.push(Diagnostic {
                        constraint: Some(format!(
                            "{}.content: allows({})",
                            node.type_value,
                            allowed.join(", ")
                        )),
                        suggestion,
                        code: "SG-Type-006".to_string(),
                        path: child_path(path, child),
                        slot: None,
                        value: Some(child.type_value.clone()),
                        message: format!(
                            "`{}` is not allowed in the content of `{}`: the allowed children are {}",
                            child.type_value,
                            node.type_value,
                            allowed.join(", ")
                        ),
                        span: child.type_span_or_span(),
                    });
                }
            }
            Value::Text(text)
                if !text.trim().is_empty()
                    && !allowed.iter().any(|entry| entry_matches_text(entry)) =>
            {
                let preview: String = text.trim().chars().take(40).collect();
                diagnostics.push(Diagnostic {
                    constraint: Some(format!(
                        "{}.content: allows({})",
                        node.type_value,
                        allowed.join(", ")
                    )),
                    suggestion: None,
                    code: "SG-Type-006".to_string(),
                    path: path.to_string(),
                    slot: None,
                    value: Some(preview),
                    message: format!(
                        "the text is not allowed in the content of `{}`: the allowed children are {}",
                        node.type_value,
                        allowed.join(", ")
                    ),
                    span: node.span,
                });
            }
            _ => {}
        }
    }
}

/// Check that the surface a node of a module's model names is one the module
/// declares in its document profile (`SG-Unresolved-008`).
fn validate_surface(
    node: &Node,
    path: &str,
    module: &str,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let Some(Value::Text(surface)) = node.slots.get("surface") else {
        return;
    };
    let surfaces = vocabulary.module_surfaces(module);
    if surfaces.is_empty() {
        return;
    }
    let name = surface.trim();
    if surfaces.iter().any(|declared| declared.name == name) {
        return;
    }
    let names: Vec<&str> = surfaces
        .iter()
        .map(|declared| declared.name.as_str())
        .collect();
    let suggestion =
        nearest_candidate(name, names.iter().copied()).map(|nearest| format!("Use \"{nearest}\"."));
    diagnostics.push(Diagnostic {
        constraint: Some(format!("{module}.surface: enum({})", names.join(", "))),
        suggestion,
        code: "SG-Unresolved-008".to_string(),
        path: format!("{path}.surface"),
        slot: Some("surface".to_string()),
        value: Some(name.to_string()),
        message: format!(
            "the surface `{name}` resolves to no surface the model `{module}` declares: {}",
            names.join(", ")
        ),
        span: node.slot_span("surface"),
    });
}

/// Check inline constructs typed by a class whose profile role is not
/// `inline` (`SG-Type-008`).
fn validate_inline_roles(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    for inline in crate::inline::inlines(document) {
        if let Some(role) = document.vocabulary.class_role(&inline.type_value) {
            if role != "inline" {
                diagnostics.push(Diagnostic {
                    constraint: Some(format!("{}.role: inline", inline.type_value)),
                    suggestion: Some(
                        "Type the inline construct with a class whose role is `inline`."
                            .to_string(),
                    ),
                    code: "SG-Type-008".to_string(),
                    path: String::new(),
                    slot: None,
                    value: Some(inline.type_value.clone()),
                    message: format!(
                        "the inline construct `{}` has the role `{role}`, not `inline`",
                        inline.type_value
                    ),
                    span: None,
                });
            }
        }
    }
}

/// Check that every configuration option a document sets in a module block is
/// declared by a `config` block of the module's profiles (`SG-Unresolved-012`).
fn validate_module_configs(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    for module in document.vocabulary.modules.keys() {
        let Some(declared) = document.vocabulary.module_config_declared(module) else {
            continue;
        };
        let settings = document.vocabulary.document_module_config(document, module);
        for key in settings.keys() {
            if !declared.contains_key(key) {
                let declared_names: Vec<&str> = declared.keys().map(String::as_str).collect();
                let suggestion = nearest_candidate(key, declared_names.iter().copied())
                    .map(|nearest| format!("Use \"{nearest}\"."));
                diagnostics.push(Diagnostic {
                    constraint: Some(format!(
                        "{module}.config: enum({})",
                        declared_names.join(", ")
                    )),
                    suggestion,
                    code: "SG-Unresolved-012".to_string(),
                    path: format!("document.{module}.{key}"),
                    slot: Some(key.clone()),
                    value: Some(key.clone()),
                    message: format!(
                        "the module `{module}` declares no configuration option `{key}`"
                    ),
                    span: None,
                });
            }
        }
    }
}

/// Collect every metadata node of a document (`meta` and `<module>.meta`).
fn collect_meta_nodes<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
    if node.type_value == "meta" || node.type_value.ends_with(".meta") {
        out.push(node);
    }
    for value in node.slots.values() {
        collect_meta_nodes_in_value(value, out);
    }
    for value in &node.content {
        collect_meta_nodes_in_value(value, out);
    }
}

fn collect_meta_nodes_in_value<'a>(value: &'a Value, out: &mut Vec<&'a Node>) {
    match value {
        Value::Node(node) => collect_meta_nodes(node, out),
        Value::List(items) => {
            for item in items {
                collect_meta_nodes_in_value(item, out);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_meta_nodes_in_value(item, out);
            }
        }
        _ => {}
    }
}

/// Whether a metadata value fits the declared metadata slot type.
fn temporal_is(value: &Value, predicate: impl Fn(&crate::algebra::Temporal) -> bool) -> bool {
    match value {
        Value::Temporal(temporal) => predicate(temporal.as_ref()),
        _ => false,
    }
}

fn meta_value_matches(
    vocabulary: &Vocabulary,
    module: &str,
    type_name: &str,
    value: &Value,
) -> bool {
    let trimmed = type_name.trim();
    let (base, collection) = if let Some(inner) = trimmed
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
    {
        (inner.trim(), true)
    } else if let Some(inner) = trimmed.strip_suffix("[]") {
        (inner.trim(), true)
    } else {
        (trimmed, false)
    };
    if collection {
        return match value {
            Value::List(items) => items
                .iter()
                .all(|item| meta_value_matches(vocabulary, module, base, item)),
            _ => false,
        };
    }
    match base.to_ascii_lowercase().as_str() {
        "string" | "str" | "text" | "uri" | "token" | "email" | "symbol" => {
            matches!(value, Value::Text(_) | Value::Localized(_))
        }
        "date" => {
            matches!(value, Value::Text(_) | Value::Localized(_))
                || temporal_is(value, |temporal| {
                    matches!(temporal, crate::algebra::Temporal::Date(_))
                })
        }
        "time" => {
            matches!(value, Value::Text(_) | Value::Localized(_))
                || temporal_is(value, |temporal| {
                    matches!(temporal, crate::algebra::Temporal::Time(_))
                })
        }
        "datetime" | "date_time" | "date_with_timezone" | "date_time_with_timezone" => {
            matches!(value, Value::Text(_) | Value::Localized(_))
                || temporal_is(value, |temporal| {
                    matches!(temporal, crate::algebra::Temporal::DateTime(_))
                })
        }
        "duration" | "day_time_duration" | "year_month_duration" => {
            temporal_is(value, |temporal| {
                matches!(temporal, crate::algebra::Temporal::Duration(_))
            })
        }
        "interval" => matches!(value, Value::Interval(_)),
        "version" => matches!(value, Value::Version(_)),
        "formula" => matches!(value, Value::Formula(_)),
        "number" | "integer" | "int" | "float" | "double" | "decimal" => {
            matches!(value, Value::Number(_))
        }
        "boolean" | "bool" => matches!(value, Value::Boolean(_)),
        "quantity" => matches!(value, Value::Quantity(_)),
        "nil" | "null" => matches!(value, Value::Nil),
        "map" | "object" => matches!(value, Value::Map(_) | Value::Node(_)),
        "list" => matches!(value, Value::List(_)),
        _ => {
            // A class-typed metadata slot accepts a nested node or map; a
            // scalar value is checked against the enum or scalar fallback.
            match value {
                Value::Node(_) | Value::Map(_) => true,
                _ => {
                    if let Some(schema) = vocabulary.module(module) {
                        if schema.class_path_for(base).is_none() {
                            matches!(value, Value::Text(_))
                        } else {
                            false
                        }
                    } else {
                        matches!(value, Value::Text(_))
                    }
                }
            }
        }
    }
}

/// Check the document's metadata nodes against the metadata vocabulary the
/// loaded model profiles declare: an undeclared slot is `SG-Unresolved-002`,
/// a value of the wrong type is `SG-Type-001`.
fn validate_metadata(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    let mut nodes = Vec::new();
    collect_meta_nodes(&document.root, &mut nodes);
    for node in nodes {
        let (module, schema) = if let Some(module) = node.type_value.strip_suffix(".meta") {
            if document.vocabulary.has_module(module) {
                (
                    module,
                    match document.vocabulary.module_meta_slots(module) {
                        Some(slots) => Some(slots),
                        None => continue,
                    },
                )
            } else {
                continue;
            }
        } else if node.type_value == "meta" {
            let slots = document.vocabulary.all_meta_slots();
            if slots.is_empty() {
                continue;
            }
            ("", Some(slots))
        } else {
            continue;
        };
        let Some(schema) = schema else {
            continue;
        };
        let path = node_path(&document.root, node).unwrap_or_else(|| "document.meta".to_string());
        for (name, value) in &node.slots {
            let Some(slot) = schema.iter().find(|slot| slot.name == *name) else {
                let declared_names: Vec<&str> =
                    schema.iter().map(|slot| slot.name.as_str()).collect();
                let suggestion = nearest_candidate(name, declared_names.iter().copied())
                    .map(|nearest| format!("Use \"{nearest}\"."));
                diagnostics.push(Diagnostic {
                    constraint: Some(format!(
                        "{}.meta: slots({})",
                        node.type_value,
                        declared_names.join(", ")
                    )),
                    suggestion,
                    code: "SG-Unresolved-002".to_string(),
                    path: format!("{path}.{name}"),
                    slot: Some(name.clone()),
                    value: Some(node.type_value.clone()),
                    message: format!(
                        "`{name}` resolves to no metadata slot the model declares{}",
                        if module.is_empty() {
                            String::new()
                        } else {
                            format!(" (`{module}`)")
                        }
                    ),
                    span: node.slot_span(name),
                });
                continue;
            };
            if !meta_value_matches(&document.vocabulary, module, &slot.type_name, value) {
                diagnostics.push(Diagnostic {
                    constraint: Some(format!("{}.{name}: {}", node.type_value, slot.type_name)),
                    suggestion: Some(format!("Use a `{}`.", slot.type_name)),
                    code: "SG-Type-001".to_string(),
                    path: format!("{path}.{name}"),
                    slot: Some(name.clone()),
                    value: Some(slot.type_name.clone()),
                    message: format!(
                        "`{name}` is not a `{}`, the type of the metadata slot of `{}`",
                        slot.type_name, node.type_value
                    ),
                    span: node.slot_span(name),
                });
            }
        }
    }
}

/// The type value of a class a slot requires: the slot type resolved in the
/// module of the node's class, where it names a loaded class. A primitive,
/// an enum or a type of an unloaded model names no class and is not checked
/// here.
pub(crate) fn slot_class_type(
    vocabulary: &Vocabulary,
    class_type_value: &str,
    type_name: Option<&str>,
) -> Option<String> {
    let type_name = type_name?.trim();
    let type_name = type_name.strip_suffix("[]").unwrap_or(type_name).trim();
    if type_name.is_empty() {
        return None;
    }
    let (module_name, _) = class_type_value.split_once('.')?;
    if type_name.contains('.') {
        return vocabulary
            .class(type_name)
            .map(|class| class.type_value.clone());
    }
    let module = vocabulary.module(module_name)?;
    module
        .class_path_for(type_name)
        .map(|path| format!("{module_name}.{path}"))
}

/// The type values of the nodes a slot value holds: the node itself, or the
/// nodes of a list or map value.
fn slot_node_types(value: &Value) -> Vec<&str> {
    match value {
        Value::Node(node) => vec![node.type_value.as_str()],
        Value::List(items) => items.iter().flat_map(slot_node_types).collect(),
        Value::Map(map) => map.values().flat_map(slot_node_types).collect(),
        _ => Vec::new(),
    }
}

fn value_texts(value: &Value) -> Vec<String> {
    match value {
        Value::Text(text) => vec![text.clone()],
        Value::Number(number) => vec![number.to_string()],
        Value::Quantity(quantity) => vec![quantity.render()],
        Value::Temporal(temporal) => vec![temporal.render()],
        Value::Interval(interval) => vec![interval.render()],
        Value::Version(version) => vec![version.render()],
        Value::Formula(formula) => vec![formula.render()],
        Value::Boolean(flag) => vec![flag.to_string()],
        Value::List(items) => items.iter().flat_map(value_texts).collect(),
        Value::Node(_)
        | Value::Nil
        | Value::Localized(_)
        | Value::Map(_)
        | Value::Reference(_)
        | Value::Expression(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// A fresh temporary directory with a model file name written under
    /// `models/`.
    fn temp_model_file(lml: &str, file: &str) -> (PathBuf, PathBuf) {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-lml-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join(file), lml).expect("the model file is written");
        (dir, models.join(file))
    }

    /// A fresh temporary directory with a plain LML schema at `models/m.lml`.
    fn temp_model(lml: &str) -> (PathBuf, PathBuf) {
        temp_model_file(lml, "m.lml")
    }

    /// A fresh temporary directory with a Selagraph model file at
    /// `models/m.selm`.
    fn temp_selm(lml: &str) -> (PathBuf, PathBuf) {
        temp_model_file(lml, "m.selm")
    }

    const MODEL: &str = r#"lml "1.0"

models M {
  class IsoIdentifier {
    attribute docnumber, String { cardinality 1 }
    attribute edition, Integer
  }

  class Requirement {
    attribute obligation, Obligation { cardinality 1 }
    attribute statement, String { cardinality 1 }
    attribute kind, String { values { general, special } }

    attribute note {
      type String
      default = "none"
    }
  }

  enum Obligation {
    value normative
    value informative
  }
}
"#;

    #[test]
    fn a_selm_model_file_loads_like_an_lml_schema() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-selm-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join("rice.selm"), MODEL).expect("the model file is written");
        let document = crate::parser::parse_with_base(
            "use rice from \"models/rice.selm\"\n\n{\ntype: rice.iso-identifier\ndocnumber: 712\n}\n",
            Some(&dir),
        )
        .expect("the document and its model import parse");
        assert!(
            document.vocabulary.class("rice.iso-identifier").is_some(),
            "the .selm model loads the vocabulary"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn class_names_become_kebab_case_type_values() {
        assert_eq!(kebab_case("IsoIdentifier"), "iso-identifier");
        assert_eq!(kebab_case("Sample"), "sample");
        assert_eq!(kebab_case("XMLParser"), "xml-parser");
        assert_eq!(kebab_case("GlazeTechnique"), "glaze-technique");
        assert_eq!(kebab_case("ISOStandardDocument"), "iso-standard-document");
    }

    #[test]
    fn a_profile_declaration_names_its_projections_and_targets() {
        let source = "lml \"1.0\"\n\n// a model profile\nprofile math {\n  projection mathml { target: \"mathml\" }\n  projection svg {\n    target: \"svg\"\n  }\n}\n\nmodels Math {\n  class Formula { attribute body, String }\n}\n";
        let (profiles, stripped) = extract_profiles(source);
        assert_eq!(profiles.len(), 1);
        let profile = &profiles[0];
        assert_eq!(profile.name, "math");
        assert_eq!(profile.span.line, 4);
        assert!(profile.span.start < profile.span.end);
        assert_eq!(profile.projections.len(), 2);
        assert_eq!(profile.projections[0].name, "mathml");
        assert_eq!(profile.projections[0].target, "mathml");
        assert!(profile.projections[0].span.start < profile.projections[0].span.end);
        assert_eq!(profile.projections[1].name, "svg");
        assert_eq!(profile.projections[1].target, "svg");
        let stripped = stripped.expect("the profile block is removed from the source");
        assert!(!stripped.contains("projection"), "{stripped}");
        assert!(!stripped.contains("profile math"), "{stripped}");
        assert!(stripped.contains("class Formula"), "{stripped}");
        assert_eq!(stripped.lines().count(), source.lines().count());
    }

    #[test]
    fn a_model_with_a_profile_loads_and_carries_its_projections() {
        let lml = "lml \"1.0\"\n\nprofile m {\n  projection card { target: \"html\" }\n}\n\nmodels M {\n  class Sample {\n    attribute mass, String\n  }\n}\n";
        let (dir, _) = temp_selm(lml);
        let source = "use m from \"models/m.selm\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let module = document
            .vocabulary
            .module("m")
            .expect("the module is loaded");
        assert_eq!(module.profiles.len(), 1);
        assert_eq!(module.profiles[0].name, "m");
        assert_eq!(module.profiles[0].projections[0].name, "card");
        assert_eq!(module.profiles[0].projections[0].target, "html");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_model_without_a_profile_has_no_profiles() {
        let (dir, _) = temp_model(MODEL);
        let source = "use m from \"models/m.lml\"\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        assert!(document.vocabulary.module("m").unwrap().profiles.is_empty());
        let (profiles, stripped) = extract_profiles("models M {\n  class Sample {}\n}\n");
        assert!(profiles.is_empty());
        assert!(stripped.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn doc_comments_and_deprecation_annotations_attach_to_declarations() {
        let source = "lml \"1.0\"\n\nmodels M {\n  /// A requirement.\n  /// It has two lines.\n  class Requirement {\n    /// The statement text.\n    attribute statement, String\n\n    /// Old kind.\n    @deprecated: \"1.1\", replacement: requirement.statement\n    attribute kind, String\n  }\n\n  /// The obligation.\n  enum Obligation {\n    /// Normative.\n    value normative\n    @deprecated: \"1.2\"\n    value informative\n  }\n}\n";
        let (docs, cleaned) = extract_documentation(source);
        assert_eq!(
            docs.classes["Requirement"].description.as_deref(),
            Some("A requirement.\nIt has two lines.")
        );
        assert!(docs.classes["Requirement"].deprecated.is_none());
        let attributes = &docs.attributes["Requirement"];
        assert_eq!(
            attributes["statement"].description.as_deref(),
            Some("The statement text.")
        );
        let kind = attributes["kind"]
            .deprecated
            .as_ref()
            .expect("the attribute is deprecated");
        assert_eq!(kind.version.as_deref(), Some("1.1"));
        assert_eq!(kind.replacement.as_deref(), Some("requirement.statement"));
        let obligation = &docs.enums["Obligation"];
        assert_eq!(
            obligation.documentation.description.as_deref(),
            Some("The obligation.")
        );
        assert_eq!(
            obligation.values["normative"].description.as_deref(),
            Some("Normative.")
        );
        assert_eq!(
            obligation.values["informative"]
                .deprecated
                .as_ref()
                .and_then(|deprecation| deprecation.version.as_deref()),
            Some("1.2")
        );
        let cleaned = cleaned.expect("the annotation lines are removed from the LML text");
        assert_eq!(cleaned.lines().count(), source.lines().count());
        assert!(
            cleaned.contains("/// A requirement."),
            "the doc comments stay in the LML text: {cleaned}"
        );
        assert!(!cleaned.contains("@deprecated"), "{cleaned}");
        assert!(cleaned.contains("class Requirement {"), "{cleaned}");
    }

    #[test]
    fn a_model_with_no_annotations_keeps_its_source_unchanged() {
        let source = "lml \"1.0\"\n\nmodels M {\n  /// A sample.\n  class Sample {\n    attribute mass, String\n  }\n}\n";
        let (docs, cleaned) = extract_documentation(source);
        assert_eq!(
            docs.classes["Sample"].description.as_deref(),
            Some("A sample.")
        );
        assert!(cleaned.is_none());
    }

    const DOCUMENTED_MODEL: &str = r#"lml "1.0"

models M {
  /// A requirement states what a sample must satisfy.
  class Requirement {
    /// The statement text.
    attribute statement, String { cardinality 1 }

    /// The kind of requirement.
    @deprecated: "1.1", replacement: statement
    attribute kind, Obligation
  }

  /// How a requirement binds.
  enum Obligation {
    /// Required.
    value normative
    /// Optional.
    value informative
  }

  /// A retired class.
  @deprecated: "1.2", replacement: requirement
  class LegacyRequirement {
    attribute note, String
  }
}
"#;

    #[test]
    fn doc_comments_load_into_the_vocabulary() {
        let (dir, _) = temp_selm(DOCUMENTED_MODEL);
        let document = crate::parser::parse_with_base("use m from \"models/m.selm\"\n", Some(&dir))
            .expect("the document and its model import parse");
        let requirement = document
            .vocabulary
            .class("m.requirement")
            .expect("the class is loaded");
        assert_eq!(
            requirement.description.as_deref(),
            Some("A requirement states what a sample must satisfy.")
        );
        assert!(requirement.deprecation.is_none());
        assert_eq!(
            requirement.slots["statement"].description.as_deref(),
            Some("The statement text.")
        );
        let kind = &requirement.slots["kind"];
        assert_eq!(
            kind.description.as_deref(),
            Some("The kind of requirement.")
        );
        let deprecation = kind.deprecation.as_ref().expect("the slot is deprecated");
        assert_eq!(deprecation.version.as_deref(), Some("1.1"));
        assert_eq!(deprecation.replacement.as_deref(), Some("statement"));
        assert_eq!(
            kind.values,
            vec!["normative".to_string(), "informative".to_string()]
        );
        let legacy = document
            .vocabulary
            .class("m.legacy-requirement")
            .expect("the deprecated class is still loaded");
        assert_eq!(legacy.description.as_deref(), Some("A retired class."));
        let deprecation = legacy
            .deprecation
            .as_ref()
            .expect("the class is deprecated");
        assert_eq!(deprecation.version.as_deref(), Some("1.2"));
        assert_eq!(deprecation.replacement.as_deref(), Some("requirement"));
        let obligation = document
            .vocabulary
            .enumeration("m.obligation")
            .expect("the enum is loaded");
        assert_eq!(
            obligation.description.as_deref(),
            Some("How a requirement binds.")
        );
        assert_eq!(obligation.values.len(), 2);
        assert_eq!(obligation.values[0].name, "normative");
        assert_eq!(
            obligation.values[0].description.as_deref(),
            Some("Required.")
        );
        assert_eq!(obligation.values[1].name, "informative");
        assert_eq!(
            obligation.values[1].description.as_deref(),
            Some("Optional.")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_deprecated_class_is_sg_type_013_with_its_replacement() {
        let (dir, _) = temp_selm(DOCUMENTED_MODEL);
        let document = crate::parser::parse_with_base(
            "use m from \"models/m.selm\"\n\n{\ntype: m.legacy-requirement\nnote: old\n}\n",
            Some(&dir),
        )
        .expect("a deprecated class still parses; the use remains valid");
        let diagnostics = crate::check::check(&document);
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-013")
            .unwrap_or_else(|| panic!("expected SG-Type-013, got {diagnostics:?}"));
        assert_eq!(diagnostic.slot, None);
        assert_eq!(diagnostic.value.as_deref(), Some("m.legacy-requirement"));
        assert!(
            diagnostic.message.contains("requirement"),
            "the message names the replacement: {}",
            diagnostic.message
        );
        assert!(diagnostic.message.contains("1.2"), "{}", diagnostic.message);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_deprecated_slot_is_sg_type_013_with_its_replacement() {
        let (dir, _) = temp_selm(DOCUMENTED_MODEL);
        let document = crate::parser::parse_with_base(
            "use m from \"models/m.selm\"\n\n{\ntype: m.requirement\nstatement: Keep it dry\nkind: normative\n}\n",
            Some(&dir),
        )
        .expect("a deprecated slot is still a valid slot");
        let diagnostics = crate::check::check(&document);
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-013")
            .unwrap_or_else(|| panic!("expected SG-Type-013, got {diagnostics:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("kind"));
        assert_eq!(diagnostic.value.as_deref(), Some("m.requirement"));
        assert!(
            diagnostic.message.contains("statement"),
            "the message names the replacement: {}",
            diagnostic.message
        );
        assert!(diagnostic.message.contains("1.1"), "{}", diagnostic.message);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_document_using_no_deprecated_declaration_is_not_sg_type_013() {
        let (dir, _) = temp_selm(DOCUMENTED_MODEL);
        let document = crate::parser::parse_with_base(
            "use m from \"models/m.selm\"\n\n{\ntype: m.requirement\nstatement: Keep it dry\n}\n",
            Some(&dir),
        )
        .expect("the document uses no deprecated declaration");
        assert!(document.vocabulary.class("m.requirement").is_some());
        assert!(crate::check::check(&document)
            .iter()
            .all(|diagnostic| diagnostic.code != "SG-Type-013"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn model_describe_and_json_schema_carry_documentation_and_deprecation() {
        let (dir, _) = temp_selm(DOCUMENTED_MODEL);
        let document = crate::parser::parse_with_base("use m from \"models/m.selm\"\n", Some(&dir))
            .expect("the document and its model import parse");
        let description =
            crate::eval::evaluate_expression(&document, "model.describe(\"m.requirement\")")
                .expect("model.describe evaluates");
        let Value::Map(description) = description else {
            panic!("model.describe returns a map");
        };
        assert_eq!(
            description.get("description"),
            Some(&Value::Text(
                "A requirement states what a sample must satisfy.".to_string()
            ))
        );
        assert!(!description.contains_key("deprecated"));
        let Some(Value::Map(details)) = description.get("slot-details") else {
            panic!("the description carries slot-details");
        };
        let Some(Value::Map(statement)) = details.get("statement") else {
            panic!("statement has a slot detail");
        };
        assert_eq!(
            statement.get("description"),
            Some(&Value::Text("The statement text.".to_string()))
        );
        let Some(Value::Map(kind)) = details.get("kind") else {
            panic!("kind has a slot detail");
        };
        assert_eq!(
            kind.get("description"),
            Some(&Value::Text("The kind of requirement.".to_string()))
        );
        assert_eq!(kind.get("deprecated"), Some(&Value::Boolean(true)));
        assert_eq!(
            kind.get("deprecated-version"),
            Some(&Value::Text("1.1".to_string()))
        );
        assert_eq!(
            kind.get("replacement"),
            Some(&Value::Text("statement".to_string()))
        );
        let Some(Value::Map(value_details)) = kind.get("value-details") else {
            panic!("kind carries its enum value details");
        };
        let Some(Value::Map(normative)) = value_details.get("normative") else {
            panic!("normative carries documentation");
        };
        assert_eq!(
            normative.get("description"),
            Some(&Value::Text("Required.".to_string()))
        );

        let schema = crate::eval::evaluate_expression(
            &document,
            "project(model.describe(\"m.requirement\"), target: json-schema)",
        )
        .expect("the schema projection evaluates");
        let Value::Map(schema) = schema else {
            panic!("the schema projection is a map");
        };
        assert_eq!(
            schema.get("description"),
            Some(&Value::Text(
                "A requirement states what a sample must satisfy.".to_string()
            ))
        );
        let Some(Value::Map(properties)) = schema.get("properties") else {
            panic!("the schema carries properties");
        };
        let Some(Value::Map(statement)) = properties.get("statement") else {
            panic!("statement is a property");
        };
        assert_eq!(
            statement.get("description"),
            Some(&Value::Text("The statement text.".to_string()))
        );
        let Some(Value::Map(kind)) = properties.get("kind") else {
            panic!("kind is a property");
        };
        assert_eq!(
            kind.get("description"),
            Some(&Value::Text("The kind of requirement.".to_string()))
        );
        assert_eq!(kind.get("deprecated"), Some(&Value::Boolean(true)));

        let enumeration =
            crate::eval::evaluate_expression(&document, "model.describe(\"m.obligation\")")
                .expect("model.describe evaluates the enum");
        let Value::Map(enumeration) = enumeration else {
            panic!("an enum description is a map");
        };
        assert_eq!(enumeration.get("enum"), Some(&Value::Boolean(true)));
        assert_eq!(
            enumeration.get("description"),
            Some(&Value::Text("How a requirement binds.".to_string()))
        );
        assert_eq!(
            enumeration.get("values"),
            Some(&Value::List(vec![
                Value::Text("normative".to_string()),
                Value::Text("informative".to_string()),
            ]))
        );
        let Some(Value::Map(value_details)) = enumeration.get("value-details") else {
            panic!("the enum carries value details");
        };
        let Some(Value::Map(informative)) = value_details.get("informative") else {
            panic!("informative carries documentation");
        };
        assert_eq!(
            informative.get("description"),
            Some(&Value::Text("Optional.".to_string()))
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_use_statement_parses_its_module_path_and_version() {
        let statement = parse_use_statement("rice from \"models/rice.lml\"").unwrap();
        assert_eq!(statement.module, "rice");
        assert_eq!(statement.from.as_deref(), Some("models/rice.lml"));
        assert_eq!(statement.version, None);

        let statement =
            parse_use_statement("rice from \"models/rice.lml\" version: \"1.0\"").unwrap();
        assert_eq!(statement.module, "rice");
        assert_eq!(statement.from.as_deref(), Some("models/rice.lml"));
        assert_eq!(statement.version.as_deref(), Some("1.0"));

        let statement = parse_use_statement("iso-standard").unwrap();
        assert_eq!(statement.module, "iso-standard");
        assert_eq!(statement.from, None);

        let statement = parse_use_statement("rice@1.2.0 from \"models/rice.lml\"").unwrap();
        assert_eq!(statement.module, "rice");
        assert_eq!(statement.from.as_deref(), Some("models/rice.lml"));
        assert_eq!(statement.version.as_deref(), Some("1.2.0"));

        let statement = parse_use_statement("rice@1.2.0").unwrap();
        assert_eq!(statement.module, "rice");
        assert_eq!(statement.from, None);
        assert_eq!(statement.version.as_deref(), Some("1.2.0"));

        let statement =
            parse_use_statement("rice@1 from \"models/rice.lml\" version: \"1.0\"").unwrap();
        assert_eq!(statement.module, "rice");
        assert_eq!(statement.version.as_deref(), Some("1.0"));
    }

    #[test]
    fn an_lml_schema_import_builds_the_vocabulary() {
        let (dir, _) = temp_model(MODEL);
        let source =
            "use m from \"models/m.lml\"\n\n{\ntype: m.iso-identifier\ndocnumber: 712\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let class = document
            .vocabulary
            .class("m.iso-identifier")
            .expect("the class is in the vocabulary");
        assert_eq!(class.name, "IsoIdentifier");
        assert!(class.slots["docnumber"].required);
        assert!(!class.slots["edition"].required);
        assert_eq!(
            class.slots["docnumber"].type_name.as_deref(),
            Some("String")
        );
        assert_eq!(
            document.vocabulary.class("m.requirement").unwrap().slots["obligation"].values,
            vec!["normative".to_string(), "informative".to_string()]
        );
        assert_eq!(
            document.vocabulary.class("m.requirement").unwrap().slots["kind"].values,
            vec!["general".to_string(), "special".to_string()]
        );
        assert_eq!(
            document.vocabulary.class("m.requirement").unwrap().slots["note"].default,
            Some(Value::Text("none".to_string()))
        );
        // The evaluator reads the same vocabulary: the document's node types
        // (`use`, `m.iso-identifier`) and the vocabulary's classes.
        let value = crate::eval::evaluate_expression(&document, "types.available |> count")
            .expect("types.available evaluates");
        assert_eq!(value, Value::Number(3.0));
        let value = crate::eval::evaluate_expression(
            &document,
            "model.describe(\"m.iso-identifier\").slots |> count",
        )
        .expect("model.describe evaluates");
        assert_eq!(value, Value::Number(2.0));
        let value = crate::eval::evaluate_expression(
            &document,
            "model.describe(\"m.requirement\").slots |> count",
        )
        .expect("model.describe evaluates");
        assert_eq!(value, Value::Number(4.0));
        std::fs::remove_dir_all(&dir).ok();
    }

    const PROJECT_MODEL: &str = r#"lml "1.0"

models M {
  class Requirement {
    attribute statement, String { cardinality 1 }
    attribute kind, String { values { general, special } }
    attribute tags, String { cardinality 0..n }
    attribute code, String { pattern /^REQ-[0-9]+$/ }
    attribute note {
      type String
      default = "none"
    }

    mapping key_value {
      map statementText to: statement
    }
  }
}
"#;

    #[test]
    fn model_describe_reports_slot_details_and_mappings() {
        let (dir, _) = temp_model(PROJECT_MODEL);
        let source = "use m from \"models/m.lml\"\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let description =
            crate::eval::evaluate_expression(&document, "model.describe(\"m.requirement\")")
                .expect("model.describe evaluates");
        let Value::Map(description) = description else {
            panic!("model.describe returns a map");
        };
        assert_eq!(
            description.get("type"),
            Some(&Value::Text("m.requirement".to_string()))
        );
        assert_eq!(
            description.get("class"),
            Some(&Value::Text("Requirement".to_string()))
        );
        assert_eq!(
            description.get("model"),
            Some(&Value::Text("m".to_string()))
        );
        assert_eq!(description.get("abstract"), Some(&Value::Boolean(false)));
        let Some(Value::Map(details)) = description.get("slot-details") else {
            panic!("the description carries slot-details");
        };
        let Some(Value::Map(statement)) = details.get("statement") else {
            panic!("statement has a slot detail");
        };
        assert_eq!(
            statement.get("type"),
            Some(&Value::Text("String".to_string()))
        );
        assert_eq!(statement.get("required"), Some(&Value::Boolean(true)));
        assert_eq!(statement.get("collection"), Some(&Value::Boolean(false)));
        let Some(Value::Map(kind)) = details.get("kind") else {
            panic!("kind has a slot detail");
        };
        assert_eq!(kind.get("required"), Some(&Value::Boolean(false)));
        assert_eq!(
            kind.get("values"),
            Some(&Value::List(vec![
                Value::Text("general".to_string()),
                Value::Text("special".to_string()),
            ]))
        );
        let Some(Value::Map(tags)) = details.get("tags") else {
            panic!("tags has a slot detail");
        };
        assert_eq!(tags.get("collection"), Some(&Value::Boolean(true)));
        let Some(Value::Map(code)) = details.get("code") else {
            panic!("code has a slot detail");
        };
        assert_eq!(
            code.get("pattern"),
            Some(&Value::Text("^REQ-[0-9]+$".to_string()))
        );
        let Some(Value::Map(note)) = details.get("note") else {
            panic!("note has a slot detail");
        };
        assert_eq!(note.get("default"), Some(&Value::Text("none".to_string())));
        let Some(Value::List(mappings)) = description.get("mappings") else {
            panic!("the description carries mappings");
        };
        assert_eq!(mappings.len(), 1);
        let Value::Map(mapping) = &mappings[0] else {
            panic!("a mapping is a map");
        };
        assert_eq!(
            mapping.get("slot"),
            Some(&Value::Text("statement".to_string()))
        );
        assert_eq!(
            mapping.get("wire"),
            Some(&Value::Text("statementText".to_string()))
        );
        assert!(mapping.contains_key("format"), "{mapping:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn project_model_describe_to_json_schema() {
        let (dir, _) = temp_model(PROJECT_MODEL);
        let source = "use m from \"models/m.lml\"\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let value = crate::eval::evaluate_expression(
            &document,
            "project(model.describe(\"m.requirement\"), target: json-schema)",
        )
        .expect("the schema projection evaluates");
        let Value::Map(schema) = &value else {
            panic!("the schema projection is a map");
        };
        assert_eq!(
            schema.get("$schema"),
            Some(&Value::Text(
                "https://json-schema.org/draft/2020-12/schema".to_string()
            ))
        );
        assert_eq!(schema.get("type"), Some(&Value::Text("object".to_string())));
        assert_eq!(
            schema.get("title"),
            Some(&Value::Text("m.requirement".to_string()))
        );
        let Some(Value::Map(properties)) = schema.get("properties") else {
            panic!("the schema carries properties");
        };
        let Some(Value::Map(statement)) = properties.get("statement") else {
            panic!("statement is a property");
        };
        assert_eq!(
            statement.get("type"),
            Some(&Value::Text("string".to_string()))
        );
        let Some(Value::Map(kind)) = properties.get("kind") else {
            panic!("kind is a property");
        };
        assert_eq!(
            kind.get("enum"),
            Some(&Value::List(vec![
                Value::Text("general".to_string()),
                Value::Text("special".to_string()),
            ]))
        );
        let Some(Value::Map(code)) = properties.get("code") else {
            panic!("code is a property");
        };
        assert_eq!(
            code.get("pattern"),
            Some(&Value::Text("^REQ-[0-9]+$".to_string()))
        );
        let Some(Value::Map(tags)) = properties.get("tags") else {
            panic!("tags is a property");
        };
        assert_eq!(tags.get("type"), Some(&Value::Text("array".to_string())));
        let Some(Value::Map(items)) = tags.get("items") else {
            panic!("the collection schema has items");
        };
        assert_eq!(items.get("type"), Some(&Value::Text("string".to_string())));
        let Some(Value::Map(note)) = properties.get("note") else {
            panic!("note is a property");
        };
        assert_eq!(note.get("default"), Some(&Value::Text("none".to_string())));
        assert_eq!(
            schema.get("required"),
            Some(&Value::List(vec![Value::Text("statement".to_string())]))
        );
        let quoted = crate::eval::evaluate_expression(
            &document,
            "project(model.describe(\"m.requirement\"), target: \"json-schema\")",
        )
        .expect("the quoted target evaluates");
        assert_eq!(value, quoted);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn project_an_unknown_target_is_sg_unresolved_006() {
        let (dir, _) = temp_model(PROJECT_MODEL);
        let source = "use m from \"models/m.lml\"\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let error = crate::eval::evaluate_expression(
            &document,
            "project(model.describe(\"m.requirement\"), target: rxl)",
        )
        .unwrap_err();
        assert_eq!(error.len(), 1);
        assert_eq!(error[0].code, "SG-Unresolved-006");
        assert_eq!(error[0].value.as_deref(), Some("rxl"));
        assert!(error[0].message.contains("rxl"), "{error:?}");
        let error = crate::eval::evaluate_expression(
            &document,
            "project(\"not a description\", target: json-schema)",
        )
        .unwrap_err();
        assert_eq!(error[0].code, "SG-Eval-005");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_type_value_that_resolves_to_no_class_is_sg_unresolved_001() {
        let (dir, _) = temp_model(MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.nope\n}\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Unresolved-001")
            .unwrap_or_else(|| panic!("expected SG-Unresolved-001, got {error:?}"));
        assert_eq!(diagnostic.value.as_deref(), Some("m.nope"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_required_slot_is_sg_type_002() {
        let (dir, _) = temp_model(MODEL);
        let source =
            "use m from \"models/m.lml\"\n\n{\ntype: m.requirement\nobligation: normative\n}\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-002")
            .unwrap_or_else(|| panic!("expected SG-Type-002, got {error:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("statement"));
        assert_eq!(
            diagnostic.span.map(|span| (span.line, span.column)),
            Some((4, 7)),
            "the span points at the node's type value: {diagnostic:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_value_outside_a_permitted_set_is_sg_type_004() {
        let (dir, _) = temp_model(MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.requirement\nobligation: shall\nstatement: Rice.\n}\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-004")
            .unwrap_or_else(|| panic!("expected SG-Type-004, got {error:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("obligation"));
        assert_eq!(diagnostic.value.as_deref(), Some("shall"));
        assert_eq!(
            diagnostic.constraint.as_deref(),
            Some("m.requirement.obligation: enum(normative, informative)")
        );
        assert_eq!(diagnostic.suggestion.as_deref(), Some("Use \"normative\"."));
        assert_eq!(
            diagnostic.span.map(|span| (span.line, span.column)),
            Some((5, 13)),
            "the span points at the offending slot value: {diagnostic:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_relative_import_with_no_base_is_reported() {
        let error = crate::parser::parse("use m from \"models/m.lml\"\n").unwrap_err();
        let import = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Unresolved-003")
            .unwrap_or_else(|| panic!("expected SG-Unresolved-003, got {error:?}"));
        assert_eq!(
            import.constraint.as_deref(),
            Some("module: a module name or a path given with `from`")
        );
        assert_eq!(
            import.suggestion.as_deref(),
            Some("Correct the module name or give its path with `from`.")
        );
    }

    #[test]
    fn a_missing_model_file_is_sg_io_001() {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-lml-missing-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("the temp directory is created");
        let source = "use m from \"models/m.lml\"\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-IO-001"),
            "got {error:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    const INHERITANCE_MODEL: &str = r#"lml "1.0"

models M {
  class Grain {
    attribute variety, String { cardinality 1 }

    attribute note {
      type String
      default = "none"
    }

    mapping key_value {
      map grainVariety to: variety
    }
  }

  class MilledGrain < Grain {
    attribute degree, String { cardinality 1 }

    mapping key_value {
      map millingDegree to: degree
    }
  }

  class FinerGrain < MilledGrain {
    attribute fineness, String
  }

  class Bag {
    attribute contents, Grain { cardinality 0..n }
  }

  class Pebble {
    attribute size, String
  }
}
"#;

    #[test]
    fn a_subclass_inherits_slots_defaults_and_mappings_through_the_chain() {
        let (dir, _) = temp_model(INHERITANCE_MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.finer-grain\nvariety: basmati\ndegree: 60\nfineness: fine\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let class = document
            .vocabulary
            .class("m.finer-grain")
            .expect("the subclass is in the vocabulary");
        for slot in ["variety", "note", "degree", "fineness"] {
            assert!(
                class.slots.contains_key(slot),
                "inherited slot `{slot}` is missing: {:?}",
                class.slots.keys().collect::<Vec<_>>()
            );
        }
        let position = |name: &str| {
            class
                .slot_order
                .iter()
                .position(|slot| slot == name)
                .unwrap_or_else(|| panic!("slot `{name}` is not in the slot order"))
        };
        assert!(position("variety") < position("degree"));
        assert!(position("degree") < position("fineness"));
        assert_eq!(
            class.slots["note"].default,
            Some(Value::Text("none".to_string()))
        );
        assert!(class.slots["variety"].required);
        assert!(class.slots["degree"].required);
        let mapping = |slot: &str| {
            class
                .field_mappings
                .iter()
                .find(|mapping| mapping.slot == slot)
                .map(|mapping| mapping.wire_name.as_str())
        };
        assert_eq!(mapping("variety"), Some("grainVariety"));
        assert_eq!(mapping("degree"), Some("millingDegree"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_inherited_required_slot_is_sg_type_002() {
        let (dir, _) = temp_model(INHERITANCE_MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.finer-grain\ndegree: 60\nfineness: fine\n}\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-002")
            .unwrap_or_else(|| panic!("expected SG-Type-002, got {error:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("variety"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_subclass_satisfies_a_slot_typed_by_its_superclass() {
        let (dir, _) = temp_model(INHERITANCE_MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.bag\ncontents {\n  type: m.milled-grain\n  variety: basmati\n  degree: 60\n}\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("a subclass value satisfies a slot typed by its superclass");
        assert!(document.vocabulary.class("m.bag").is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_value_of_an_unrelated_class_in_a_typed_slot_is_sg_type_001() {
        let (dir, _) = temp_model(INHERITANCE_MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.bag\ncontents {\n  type: m.pebble\n  size: 2\n}\n}\n";
        let error = crate::parser::parse_with_base(source, Some(&dir)).unwrap_err();
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-Type-001")
            .unwrap_or_else(|| panic!("expected SG-Type-001, got {error:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("contents"));
        assert_eq!(diagnostic.value.as_deref(), Some("m.pebble"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_subtype_operator_follows_the_superclass_chain() {
        let (dir, _) = temp_model(INHERITANCE_MODEL);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.finer-grain\nvariety: basmati\ndegree: 60\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let value = crate::eval::evaluate_expression(&document, "\"m.finer-grain\" <: m.grain")
            .expect("the subtype test evaluates");
        assert_eq!(value, Value::Boolean(true));
        let value = crate::eval::evaluate_expression(&document, "\"m.milled-grain\" <: m.grain")
            .expect("the subtype test evaluates");
        assert_eq!(value, Value::Boolean(true));
        let value = crate::eval::evaluate_expression(&document, "\"m.pebble\" <: m.grain")
            .expect("the subtype test evaluates");
        assert_eq!(value, Value::Boolean(false));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_cycle_in_the_superclass_declarations_stops_the_walk() {
        let (dir, _) = temp_model(
            "lml \"1.0\"\n\nmodels M {\n  class LoopA < LoopB {\n    attribute a, String\n  }\n\n  class LoopB < LoopA {\n    attribute b, String\n  }\n}\n",
        );
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.loop-a\na: one\nb: two\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("a cyclic superclass declaration reads without looping");
        let class = document
            .vocabulary
            .class("m.loop-a")
            .expect("the class is in the vocabulary");
        assert!(class.slots.contains_key("b"));
        assert!(!document.vocabulary.is_subtype("m.loop-a", "m.nosuch"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_figure_with_alt_text_parses_without_diagnostics() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\n{\ntype: figure\nid: fig-1\nalt: \"Moisture loss in hulling\"\n\n! grain.png\n}\n";
        let document =
            crate::parser::parse(source).expect("a figure carrying alt parses without diagnostics");
        let figure = match &document.root.content[0] {
            Value::Node(scope) => match &scope.content[0] {
                Value::Node(node) => node,
                other => panic!("expected a node, got {other:?}"),
            },
            other => panic!("expected a node, got {other:?}"),
        };
        assert_eq!(figure.type_value, "figure");
        assert_eq!(
            figure.slots.get("alt"),
            Some(&Value::Text("Moisture loss in hulling".to_string()))
        );
    }

    #[test]
    fn a_figure_without_alt_text_is_sg_io_005() {
        let source = "~~ Scope\ntype: iso-standard.section.scope\n\n{\ntype: figure\nid: fig-1\n\n! grain.png\n}\n";
        let error = crate::parser::parse(source).expect_err("the figure declares no alt");
        let diagnostic = error
            .iter()
            .find(|diagnostic| diagnostic.code == "SG-IO-005")
            .unwrap_or_else(|| panic!("expected SG-IO-005, got {error:?}"));
        assert_eq!(diagnostic.slot.as_deref(), Some("alt"));
        assert_eq!(
            diagnostic.path,
            "document.iso-standard.section.scope.#fig-1"
        );
        assert_eq!(diagnostic.value.as_deref(), Some("figure"));

        let recovered =
            crate::parser::parse_recovering(source, &crate::parser::ParseOptions::default())
                .expect("the document still parses");
        assert!(recovered
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-IO-005"));
        assert!(recovered.document.root.content.len() == 1);
    }

    #[test]
    fn a_media_node_with_empty_alt_text_is_sg_io_005() {
        for source in [
            "{\ntype: figure\nid: fig-1\nalt: \"\"\n\n! grain.png\n}\n",
            "{\ntype: figure\nid: fig-1\nalt: \"   \"\n\n! grain.png\n}\n",
            "{\ntype: image\nid: img-1\n\n! grain.png\n}\n",
            "{\ntype: iso-standard.media\nid: media-1\n\n! grain.mp4\n}\n",
        ] {
            let error = crate::parser::parse(source)
                .expect_err("the media node carries no alternative text");
            let diagnostic = error
                .iter()
                .find(|diagnostic| diagnostic.code == "SG-IO-005")
                .unwrap_or_else(|| panic!("expected SG-IO-005, got {error:?}"));
            assert_eq!(diagnostic.slot.as_deref(), Some("alt"));
        }
    }

    #[test]
    fn a_dotted_class_name_is_a_dotted_class_path() {
        assert_eq!(class_path("Section.Scope"), "section.scope");
        assert_eq!(class_path("Section.Clause"), "section.clause");
        assert_eq!(class_path("IsoIdentifier"), "iso-identifier");
        assert_eq!(class_path("Section"), "section");
    }

    const NESTED_MODEL: &str = r#"lml "1.0"

namespace iso_standard {
  prefix iso
  uri "https://www.selagraph.org/ns/iso-standard#"
}

models IsoStandard {
  class Section {
    attribute title, String
  }

  class Section.Scope < Section {
    attribute id, String
  }
}

region iso-standard.scope.title {
  title: {
    en: "Scope"
    fr: "Domaine d'application"
  }
}

profile iso-standard {
  class Section.Scope {
    role: section
    content: {
      requires: title
      title: region(iso-standard.scope.title)
    }
  }

  projection html { target: "html" }
}
"#;

    #[test]
    fn a_nested_class_path_and_a_canonical_namespace_load() {
        let (dir, _) = temp_selm(NESTED_MODEL);
        let source =
            "use iso-standard from \"models/m.selm\"\n\n~~\ntype: iso-standard.section.scope\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let class = document
            .vocabulary
            .class("iso-standard.section.scope")
            .expect("the dotted class path resolves");
        assert_eq!(class.name, "Section.Scope");
        assert!(class.slots.contains_key("title"));
        let module = document
            .vocabulary
            .module("iso-standard")
            .expect("the module is loaded");
        assert_eq!(
            module.namespaces["iso_standard"].uri.as_deref(),
            Some("https://www.selagraph.org/ns/iso-standard#")
        );
        assert_eq!(
            module.namespaces["iso_standard"].prefix.as_deref(),
            Some("iso")
        );
        assert_eq!(module.profiles[0].projections[0].target, "html");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_model_region_resolves_the_title_and_the_profile_class_binds_it() {
        let (dir, _) = temp_selm(NESTED_MODEL);
        let source = "locale: \"fr\"\n\nuse iso-standard from \"models/m.selm\"\n\n~~\ntype: iso-standard.section.scope\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("the document and its model import parse");
        let scope = document
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "iso-standard.section.scope" => Some(node),
                _ => None,
            })
            .expect("the scope node is in the graph");
        assert_eq!(scope.type_value, "iso-standard.section.scope");
        assert_eq!(
            scope.slots.get("title"),
            Some(&Value::Text("Domaine d'application".to_string()))
        );
        let literal = crate::parser::parse_with_base(
            "use iso-standard from \"models/m.selm\"\n\n~~ Scope of test\ntype: iso-standard.section.scope\ntitle-from: iso-standard.scope.title\n",
            Some(&dir),
        )
        .expect("the document parses");
        let scope = literal
            .root
            .content
            .iter()
            .find_map(|value| match value {
                Value::Node(node) if node.type_value == "iso-standard.section.scope" => Some(node),
                _ => None,
            })
            .expect("the scope node is in the graph");
        assert_eq!(
            scope.slots.get("title"),
            Some(&Value::Text("Scope of test".to_string())),
            "a literal title overrides the region"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_canonical_block_namespace_loads() {
        let (dir, _) = temp_model(
            "lml \"1.0\"\n\nnamespace legal_annotation {\n  prefix legal_annotation\n  uri \"https://example.org/ns/legal#\"\n}\n\nmodels Legal {\n  class Entry {\n    attribute kind, String\n  }\n}\n",
        );
        let source = "use legal from \"models/m.lml\"\n\n{\ntype: legal.entry\nkind: holding\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("a canonical block namespace loads");
        let module = document
            .vocabulary
            .module("legal")
            .expect("the module loads");
        assert_eq!(
            module.namespaces["legal_annotation"].uri.as_deref(),
            Some("https://example.org/ns/legal#")
        );
        assert_eq!(
            module.namespaces["legal_annotation"].prefix.as_deref(),
            Some("legal_annotation")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    const EXTENDED_MODEL: &str = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  /// A sample of rice.
  class Sample {
    /// The mass of the sample.
    attribute mass, String { cardinality 1 }
  }
}

region m.scope {
  title: {
    en: "Scope"
    fr: "Domaine d'application"
  }
}

profile m {
  projection html { target: "html" }
  projection json { target: "json" }

  class Sample {
    role: section
    content: {
      requires: [title, statement]
      allows: [note, table]
      title: region(m.scope)
    }
  }

  fn m.fn.percent(mass: quantity) -> quantity {
    convert(mass * 100, to: "%")
  }

  template entry(s: Sample) -> Sample {
    mass: s.mass
  }

  view Sample {
    show: html
  }

  assert: "count(modules.loaded) > 0"

  surface asciimath {
    parse: ...
    render: ...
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

    #[test]
    fn an_imported_model_retains_its_original_source_and_reads_namespaces_from_the_runtime() {
        let (dir, _) = temp_selm(EXTENDED_MODEL);
        let document = crate::parser::parse_with_base("use m from \"models/m.selm\"\n", Some(&dir))
            .expect("the document and its model import parse");
        let module = document
            .vocabulary
            .module("m")
            .expect("the module is loaded");
        assert_eq!(module.original_source.as_deref(), Some(EXTENDED_MODEL));
        assert_eq!(
            module.namespaces["m"].uri.as_deref(),
            Some("https://example.org/ns/m#")
        );
        assert_eq!(module.namespaces["m"].prefix.as_deref(), Some("m"));
        let transfer = module.source.as_deref().expect("the LML transfer is kept");
        let runtime = LmlRuntime::from_json(transfer).expect("the LML transfer text recompiles");
        assert!(
            runtime.model().namespaces.contains_key("m"),
            "the LML transfer keeps the namespaces"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_imported_model_carries_every_document_profile_construct() {
        let (dir, _) = temp_selm(EXTENDED_MODEL);
        let document = crate::parser::parse_with_base("use m from \"models/m.selm\"\n", Some(&dir))
            .expect("the document and its model import parse");
        let module = document
            .vocabulary
            .module("m")
            .expect("the module is loaded");
        assert_eq!(module.profiles.len(), 1);
        let profile = &module.profiles[0];
        assert_eq!(profile.name, "m");
        let targets: Vec<&str> = profile
            .projections
            .iter()
            .map(|projection| projection.target.as_str())
            .collect();
        assert_eq!(targets, vec!["html", "json"]);
        let class = &profile.classes[0];
        assert_eq!(class.name, "Sample");
        assert_eq!(
            class.role.as_ref().map(|role| role.role.as_str()),
            Some("section")
        );
        let content = class.content.as_ref().expect("the content model is kept");
        let requires: Vec<&str> = content.requires.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(requires, vec!["title", "statement"]);
        let allows: Vec<&str> = content.allows.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(allows, vec!["note", "table"]);
        assert_eq!(
            content.title.as_ref().map(|title| title.region.as_str()),
            Some("m.scope")
        );
        let function = &profile.functions[0];
        assert_eq!(function.name, "m.fn.percent");
        assert_eq!(function.params[0].name, "mass");
        assert_eq!(function.params[0].type_name.as_deref(), Some("quantity"));
        assert_eq!(function.returns.as_deref(), Some("quantity"));
        assert_eq!(function.body, "convert(mass * 100, to: \"%\")");
        let template = &profile.templates[0];
        assert_eq!(template.name, "entry");
        assert_eq!(template.params[0].name, "s");
        assert_eq!(template.params[0].type_name.as_deref(), Some("Sample"));
        assert_eq!(template.returns.as_deref(), Some("Sample"));
        assert_eq!(template.body, "mass: s.mass");
        assert_eq!(profile.views[0].type_value, "Sample");
        assert_eq!(profile.views[0].show, "html");
        assert_eq!(
            profile.assertions[0].expression,
            "count(modules.loaded) > 0"
        );
        let surface = &profile.surfaces[0];
        assert_eq!(surface.name, "asciimath");
        assert_eq!(surface.members.len(), 2);
        assert_eq!(
            profile.config.as_ref().expect("config is kept").options[0]
                .default
                .as_deref(),
            Some("Clause")
        );
        let meta = profile.meta.as_ref().expect("meta is kept");
        assert_eq!(meta.slots[0].name, "language");
        assert_eq!(meta.slots[1].type_name, "date");
        assert_eq!(profile.shorthands[0].name, "strong");
        assert_eq!(profile.shorthands[0].value, "**");
        assert_eq!(module.regions["m.scope"].titles["en"], "Scope");
        assert_eq!(module.class_title_regions["sample"], "m.scope");
        assert_eq!(
            module.classes["sample"].description.as_deref(),
            Some("A sample of rice.")
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_malformed_model_extension_is_sg_model_004_not_sg_lex_001() {
        let (dir, _) =
            temp_selm("lml \"1.0\"\n\nprofile m {\n  projection html { target: \"html\" }\n");
        let error = crate::parser::parse_with_base("use m from \"models/m.selm\"\n", Some(&dir))
            .expect_err("the unterminated profile block is a diagnostic");
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Model-004"),
            "{error:?}"
        );
        assert!(
            error
                .iter()
                .all(|diagnostic| diagnostic.code != "SG-Lex-001"),
            "{error:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unknown_profile_member_import_is_sg_model_005() {
        let (dir, _) = temp_selm(
            "lml \"1.0\"\n\nprofile m {\n  projection html { target: \"html\" }\n  bogus: value\n}\n",
        );
        let error = crate::parser::parse_with_base("use m from \"models/m.selm\"\n", Some(&dir))
            .expect_err("the unknown profile member is a diagnostic");
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Model-005"),
            "{error:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_extension_in_a_plain_lml_import_is_sg_model_004() {
        let (dir, _) = temp_model(
            "lml \"1.0\"\n\nprofile m {\n  projection html { target: \"html\" }\n}\n\nmodels M {\n  class Sample { attribute mass, String }\n}\n",
        );
        let error = crate::parser::parse_with_base("use m from \"models/m.lml\"\n", Some(&dir))
            .expect_err("an extension in a plain .lml file is a diagnostic");
        assert!(
            error.iter().any(|diagnostic| {
                diagnostic.code == "SG-Model-004" && diagnostic.message.contains(".selm")
            }),
            "{error:?}"
        );
        assert!(
            error
                .iter()
                .all(|diagnostic| diagnostic.code != "SG-Lex-001"),
            "{error:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

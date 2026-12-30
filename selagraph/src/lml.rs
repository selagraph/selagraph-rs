//! LML model schemas imported through lutaml-rs.
//!
//! A document imports a model schema with `use <module> from "<path>.lml"`
//! (Core I, *Type values*; Extension 1, *The model file*). The schema is
//! written in the LutaML Model Language: this module loads it with
//! [`lutaml_rs::lml::LmlRuntime`] and builds the vocabulary of the document
//! from the runtime's compiled model — no LML syntax is re-read here.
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
//! A model import is a `use <module> from "<path>"` whose path carries the
//! `.lml` suffix (an imported LML schema) or the `.selm` suffix (a Selagraph
//! model file, G3): both are LML and load the same way. A version may be given
//! as `use <module>@<version> from "..."` or `use <module> from "..." version:
//! "<version>"`; the constraint matches versions by component prefix (Extension
//! 1, *The model registry and the lockfile*). A `use` with no `from` resolves
//! through the model registry ([`crate::registry`]).
//!
//! When a `selagraph.lock` exists in the document's directory (`base`), the
//! model bytes of an imported module are hashed and compared with the lock
//! entry: a mismatch is `SG-Model-002` and the model is not loaded.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use lutaml_rs::lml::{CompiledModel, CompiledTypeRef, LmlCardinality, LmlRuntime};

use crate::core::{child_path, Diagnostic, Document, Node, Value};
use crate::modules::Region;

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
    /// The LML transfer text of the model (lutaml-rs `to_json`), where the
    /// module was loaded from a model file: materialization recompiles the
    /// executable codec from it. `None` for a built-in module.
    pub source: Option<String>,
    /// The profiles the model declares: the projection declarations its
    /// document profile carries (Extension 3, *Declaring a projection*). The
    /// projection matrix is generated from them (R4).
    pub profiles: Vec<ProfileDecl>,
    /// The regions the model declares: a localized title a heading or class
    /// delegates to (Extension 1, *Region*), by region name.
    pub regions: BTreeMap<String, Region>,
    /// The region each document-profile class binds its title to, by class
    /// path (`limit` → `rice.limit.title`).
    pub class_title_regions: BTreeMap<String, String>,
}

/// A profile declaration of a model: `profile <name> { … }`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileDecl {
    /// The name of the profile.
    pub name: String,
    /// The projections the profile declares.
    pub projections: Vec<ProjectionDecl>,
}

/// A projection declaration of a model: `projection <name> { target: "…" }`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectionDecl {
    /// The name of the projection.
    pub name: String,
    /// The target the projection serves.
    pub target: String,
}

/// A namespace a model declares: its name, its prefix and its base IRI
/// (`namespace rice prefix rice iri "https://example.org/ns/rice#"`).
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

/// Documentation attached to a model declaration: the `///` doc comment lines
/// that precede it and the Core II annotations it carries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Documentation {
    /// The doc comment text: the `///` lines joined with newlines, where the
    /// declaration carries any.
    pub description: Option<String>,
    /// The `@deprecated` annotation, where the declaration carries one.
    pub deprecated: Option<Deprecation>,
}

impl Documentation {
    /// Whether the declaration carries neither documentation nor a
    /// deprecation annotation.
    pub fn is_empty(&self) -> bool {
        self.description.is_none() && self.deprecated.is_none()
    }
}

/// A `@deprecated` annotation (Core II, *Model versioning and deprecation*):
/// the version at which a declaration is deprecated and the replacement the
/// annotation names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deprecation {
    /// The version at which the declaration is deprecated (`"1.1"`).
    pub version: Option<String>,
    /// The replacement the annotation names (`rice.limit`).
    pub replacement: Option<String>,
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
        module.class_title_regions.get(class_path).cloned()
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
    module_from_runtime_with(module, runtime, &ModelDocumentation::default())
}

/// Build the vocabulary of one imported module from a loaded LML runtime and
/// the documentation read from the model's source.
fn module_from_runtime_with(
    module: &str,
    runtime: &LmlRuntime,
    documentation: &ModelDocumentation,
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
            },
        );
    }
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
        profiles: Vec::new(),
        regions: BTreeMap::new(),
        class_title_regions: BTreeMap::new(),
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
    let registry = crate::registry::registry_dir();
    let builtin = crate::modules::ModuleLibrary::builtin();
    for statement in statements {
        watch_import(
            statement,
            base,
            &lock,
            registry.as_deref(),
            &builtin,
            &mut files,
            &mut cacheable,
        );
        match crate::registry::resolve_import_with_registry(
            statement,
            base,
            &lock,
            registry.as_deref(),
        ) {
            Ok(crate::registry::ImportResolution::Resolved(resolved)) => {
                model_loads += 1;
                if !files.contains(&resolved.path) {
                    files.push(resolved.path.clone());
                }
                match load_module(&statement.module, &resolved.location, &resolved.bytes) {
                    Ok(module) => {
                        vocabulary.modules.insert(statement.module.clone(), module);
                    }
                    Err(diagnostic) => diagnostics.push(diagnostic),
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

/// Record the file path a `use` statement depends on, even where the file is
/// missing so its creation invalidates the cache, and mark the load uncacheable
/// where a named import may resolve through the model registry.
fn watch_import(
    statement: &UseStatement,
    base: Option<&Path>,
    lock: &BTreeMap<String, crate::registry::LockEntry>,
    registry: Option<&Path>,
    builtin: &crate::modules::ModuleLibrary,
    files: &mut Vec<PathBuf>,
    cacheable: &mut bool,
) {
    if let Some(from) = statement.from.as_deref() {
        if is_model_path(from) {
            if let Some(path) = crate::registry::from_path(from, base) {
                if !files.contains(&path) {
                    files.push(path);
                }
            }
        }
        return;
    }
    if builtin.has_module(&statement.module) {
        let registry_has_module = registry
            .map(|directory| directory.join(&statement.module).is_dir())
            .unwrap_or(false);
        if !registry_has_module && !lock.contains_key(&statement.module) {
            return;
        }
    }
    if registry.is_some() {
        *cacheable = false;
        return;
    }
    if let Some(entry) = lock.get(&statement.module) {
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

/// Whether an import path names a model file: `.lml` (an imported LML
/// schema) or `.selm` (a Selagraph model file, G3).
pub(crate) fn is_model_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("lml") || extension.eq_ignore_ascii_case("selm")
        })
}

fn load_module(module: &str, location: &str, bytes: &[u8]) -> Result<ModuleSchema, Diagnostic> {
    let text = std::str::from_utf8(bytes).map_err(|_| {
        import_diagnostic(
            "SG-IO-002",
            location,
            format!("`use {module} from \"{location}\"`: the model file is not UTF-8 text"),
        )
    })?;
    let (profile, stripped) = extract_document_profile(text);
    let source = stripped.as_deref().unwrap_or(text);
    let (documentation, cleaned) = extract_documentation(source);
    let parse_source = cleaned.as_deref().unwrap_or(source);
    let runtime = LmlRuntime::from_lml(parse_source).map_err(|error| {
        let code = if error.kind == lutaml_rs::lml::LmlErrorKind::Io {
            "SG-IO-002"
        } else {
            "SG-Lex-001"
        };
        import_diagnostic(
            code,
            location,
            format!("`use {module} from \"{location}\"`: the model file does not load: {error}"),
        )
    })?;
    let mut schema = module_from_runtime_with(module, &runtime, &documentation);
    schema.profiles = profile.profiles;
    schema.regions = profile.regions;
    schema.class_title_regions = profile.class_title_regions;
    for (name, namespace) in profile.namespaces {
        schema.namespaces.insert(name, namespace);
    }
    Ok(schema)
}

/// The document profile a model declares: its `profile <name> { … }` blocks
/// (with their projection declarations), its `region <name> { title: { … } }`
/// blocks and the region each document-profile class binds its title to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentProfile {
    /// The profiles the model declares, in declaration order.
    pub profiles: Vec<ProfileDecl>,
    /// The regions the model declares, by region name.
    pub regions: BTreeMap<String, Region>,
    /// The region a class of the profile binds its title to, by class path.
    pub class_title_regions: BTreeMap<String, String>,
    /// The namespaces the model declares, by namespace name (Extension 1,
    /// *Namespaces*).
    pub namespaces: BTreeMap<String, NamespaceSchema>,
}

/// Read the `profile` declarations of a model's LML source (Extension 3,
/// *Declaring a projection*): each `profile <name> { … }` block, with the
/// `projection <name> { target: "…" }` blocks it declares.
///
/// The LML runtime does not read `profile` blocks yet, so the function also
/// returns the source without them (its line count kept, a block replaced by
/// the newlines it spans), which is what the runtime loads. Returns `None` as
/// the source when the model declares no profile.
pub fn extract_profiles(source: &str) -> (Vec<ProfileDecl>, Option<String>) {
    let (profile, stripped) = extract_document_profile(source);
    (profile.profiles, stripped)
}

/// Read the document profile of a model's LML source (Extension 1, *The
/// document profile*): the `profile` blocks and their projection
/// declarations, the `region` blocks with their localized titles, and the
/// region each class of a profile binds its title to (`title:
/// region(<name>)`).
///
/// The LML runtime reads neither `profile` nor `region` blocks, so the
/// function also returns the source without them (its line count kept, a
/// block replaced by the newlines it spans), which is what the runtime loads.
/// Returns `None` as the source when the model declares no profile or region.
pub fn extract_document_profile(source: &str) -> (DocumentProfile, Option<String>) {
    let bytes = source.as_bytes();
    let mut profile = DocumentProfile::default();
    let mut removed: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'"' => {
                index = skip_lml_string(bytes, index);
            }
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => {
                if depth == 0 && keyword_at(bytes, index, "namespace") {
                    if let Some((name, namespace, end)) = parse_namespace(bytes, index) {
                        profile.namespaces.insert(name, namespace);
                        removed.push((index, end));
                        index = end;
                        continue;
                    }
                }
                if depth == 0 && keyword_at(bytes, index, "profile") {
                    if let Some((parsed, end)) = parse_profile_block(bytes, index) {
                        profile.profiles.extend(parsed.profiles);
                        profile.regions.extend(parsed.regions);
                        profile
                            .class_title_regions
                            .extend(parsed.class_title_regions);
                        removed.push((index, end));
                        index = end;
                        continue;
                    }
                }
                if depth == 0 && keyword_at(bytes, index, "region") {
                    if let Some((name, region, end)) = parse_region_block(bytes, index) {
                        profile.regions.insert(name, region);
                        removed.push((index, end));
                        index = end;
                        continue;
                    }
                }
                index += 1;
            }
        }
    }
    if removed.is_empty() {
        return (profile, None);
    }
    let mut cleaned = String::with_capacity(source.len());
    let mut cursor = 0usize;
    for (start, end) in removed {
        cleaned.push_str(&source[cursor..start]);
        cleaned.extend(
            source[start..end]
                .bytes()
                .filter(|byte| *byte == b'\n')
                .map(|_| '\n'),
        );
        cursor = end;
    }
    cleaned.push_str(&source[cursor..]);
    (profile, Some(cleaned))
}

fn skip_lml_string(bytes: &[u8], start: usize) -> usize {
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'"' => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

fn skip_lml_comment(bytes: &[u8], index: usize) -> Option<usize> {
    if bytes[index..].starts_with(b"//") {
        let mut end = index + 2;
        while end < bytes.len() && bytes[end] != b'\n' {
            end += 1;
        }
        Some(end)
    } else if bytes[index..].starts_with(b"/*") {
        let mut end = index + 2;
        while end + 1 < bytes.len() && !(bytes[end] == b'*' && bytes[end + 1] == b'/') {
            end += 1;
        }
        Some((end + 2).min(bytes.len()))
    } else {
        None
    }
}

fn skip_lml_trivia(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() {
        if bytes[index].is_ascii_whitespace() || bytes[index] == b';' {
            index += 1;
        } else if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
        } else {
            break;
        }
    }
    index
}

fn keyword_at(bytes: &[u8], index: usize, keyword: &str) -> bool {
    if !bytes[index..].starts_with(keyword.as_bytes()) {
        return false;
    }
    let before = index == 0
        || !(bytes[index - 1].is_ascii_alphanumeric()
            || bytes[index - 1] == b'_'
            || bytes[index - 1] == b'-');
    let after_index = index + keyword.len();
    let after = after_index >= bytes.len()
        || !(bytes[after_index].is_ascii_alphanumeric() || bytes[after_index] == b'_');
    before && after
}

fn read_lml_identifier(bytes: &[u8], mut index: usize) -> (String, usize) {
    let start = index;
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric()
            || bytes[index] == b'_'
            || bytes[index] == b'-'
            || bytes[index] == b'.')
    {
        index += 1;
    }
    (
        String::from_utf8_lossy(&bytes[start..index]).into_owned(),
        index,
    )
}

/// The index just past the `}` matching the `{` at `open`.
fn matching_lml_brace(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = open;
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'"' => index = skip_lml_string(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth -= 1;
                index += 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => index += 1,
        }
    }
    None
}

/// A namespace declaration of a model in either the block form
/// (`namespace rice { prefix rice; uri "…" }`) or the one-line form
/// (`namespace rice prefix rice iri "…"`). The name and the prefix may carry
/// a hyphen (`legal-annotation`).
fn parse_namespace(bytes: &[u8], start: usize) -> Option<(String, NamespaceSchema, usize)> {
    let index = skip_lml_trivia(bytes, start + "namespace".len());
    let (name, next) = read_lml_identifier(bytes, index);
    if name.is_empty() {
        return None;
    }
    let after_name = skip_lml_line_space(bytes, next);
    if bytes.get(after_name) == Some(&b'{') {
        let end = matching_lml_brace(bytes, after_name)?;
        let body = &bytes[after_name + 1..end - 1];
        let (prefix, uri) = parse_namespace_body(body);
        return Some((name.clone(), NamespaceSchema { name, prefix, uri }, end));
    }
    let mut prefix = None;
    let mut uri = None;
    let mut cursor = after_name;
    while cursor < bytes.len() {
        cursor = skip_lml_line_space(bytes, cursor);
        if cursor >= bytes.len() || matches!(bytes[cursor], b'\n' | b'\r' | b';' | b'{' | b'}') {
            break;
        }
        let (key, after_key) = read_lml_identifier(bytes, cursor);
        if key.is_empty() {
            break;
        }
        let value_start = skip_lml_line_space(bytes, after_key);
        let value_start = if bytes.get(value_start) == Some(&b':') {
            skip_lml_line_space(bytes, value_start + 1)
        } else {
            value_start
        };
        let (value, after_value) = read_lml_namespace_value(bytes, value_start)?;
        match key.as_str() {
            "prefix" => prefix = Some(value),
            "uri" | "iri" => uri = Some(value),
            _ => {}
        }
        cursor = after_value;
    }
    Some((name.clone(), NamespaceSchema { name, prefix, uri }, cursor))
}

fn read_lml_namespace_value(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    if matches!(bytes.get(start), Some(b'"') | Some(b'\'')) {
        return read_lml_quoted(bytes, start);
    }
    let mut index = start;
    while index < bytes.len()
        && !bytes[index].is_ascii_whitespace()
        && !matches!(bytes[index], b';' | b'{' | b'}' | b',')
    {
        index += 1;
    }
    if index == start {
        return None;
    }
    Some((
        String::from_utf8_lossy(&bytes[start..index]).into_owned(),
        index,
    ))
}

fn parse_namespace_body(bytes: &[u8]) -> (Option<String>, Option<String>) {
    let mut prefix = None;
    let mut uri = None;
    let mut index = 0usize;
    while index < bytes.len() {
        index = skip_lml_trivia(bytes, index);
        if index >= bytes.len() || bytes[index] == b'}' {
            break;
        }
        let (key, next) = read_lml_identifier(bytes, index);
        if key.is_empty() {
            index += 1;
            continue;
        }
        let mut cursor = skip_lml_line_space(bytes, next);
        if bytes.get(cursor) == Some(&b':') {
            cursor = skip_lml_line_space(bytes, cursor + 1);
        }
        match read_lml_namespace_value(bytes, cursor) {
            Some((value, after)) => {
                match key.as_str() {
                    "prefix" => prefix = Some(value),
                    "uri" | "iri" => uri = Some(value),
                    _ => {}
                }
                index = after;
            }
            None => index = next,
        }
    }
    (prefix, uri)
}

fn skip_lml_line_space(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && matches!(bytes[index], b' ' | b'\t') {
        index += 1;
    }
    index
}

fn parse_profile_block(bytes: &[u8], start: usize) -> Option<(DocumentProfile, usize)> {
    let mut index = skip_lml_trivia(bytes, start + "profile".len());
    let (name, next) = read_lml_identifier(bytes, index);
    if name.is_empty() {
        return None;
    }
    index = skip_lml_trivia(bytes, next);
    if bytes.get(index) != Some(&b'{') {
        return None;
    }
    let end = matching_lml_brace(bytes, index)?;
    let body = &bytes[index + 1..end - 1];
    let projections = parse_projection_blocks(body);
    let regions = parse_region_blocks(body);
    let class_title_regions = parse_class_title_regions(body);
    Some((
        DocumentProfile {
            profiles: vec![ProfileDecl { name, projections }],
            regions,
            class_title_regions,
            namespaces: BTreeMap::new(),
        },
        end,
    ))
}

/// The `region <name> { title: { … } }` blocks of a profile body.
fn parse_region_blocks(bytes: &[u8]) -> BTreeMap<String, Region> {
    let mut regions = BTreeMap::new();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'"' => index = skip_lml_string(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => {
                if depth == 0 && keyword_at(bytes, index, "region") {
                    if let Some((name, region, end)) = parse_region_block(bytes, index) {
                        regions.insert(name, region);
                        index = end;
                        continue;
                    }
                }
                index += 1;
            }
        }
    }
    regions
}

/// A `region <name> { title: { <locale>: "<title>", … } }` block: its name,
/// its region and the index just past its closing brace.
fn parse_region_block(bytes: &[u8], start: usize) -> Option<(String, Region, usize)> {
    let mut index = skip_lml_trivia(bytes, start + "region".len());
    let (name, next) = read_lml_identifier(bytes, index);
    if name.is_empty() {
        return None;
    }
    index = skip_lml_trivia(bytes, next);
    if bytes.get(index) != Some(&b'{') {
        return None;
    }
    let end = matching_lml_brace(bytes, index)?;
    let body = &bytes[index + 1..end - 1];
    let titles = parse_region_titles(body);
    Some((name, Region { titles }, end))
}

/// The localized titles of a region body: the `title: { <locale>: "…" }`
/// entries.
fn parse_region_titles(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut titles = BTreeMap::new();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'"' | b'\'' => index = skip_lml_quoted_string(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => {
                if depth == 0 && keyword_at(bytes, index, "title") {
                    let mut cursor = skip_lml_trivia(bytes, index + "title".len());
                    if bytes.get(cursor) == Some(&b':') {
                        cursor = skip_lml_trivia(bytes, cursor + 1);
                    }
                    if bytes.get(cursor) == Some(&b'{') {
                        if let Some(end) = matching_lml_brace(bytes, cursor) {
                            titles.extend(parse_locale_titles(&bytes[cursor + 1..end - 1]));
                            index = end;
                            continue;
                        }
                    }
                }
                index += 1;
            }
        }
    }
    titles
}

/// The `<locale>: "<title>"` entries of a localized value body.
fn parse_locale_titles(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut titles = BTreeMap::new();
    let mut index = 0usize;
    while index < bytes.len() {
        index = skip_lml_trivia(bytes, index);
        if index >= bytes.len() {
            break;
        }
        match bytes[index] {
            b',' => {
                index += 1;
                continue;
            }
            b'"' | b'\'' => {
                let Some((key, next)) = read_lml_quoted(bytes, index) else {
                    break;
                };
                index = next;
                if let Some(next) = parse_locale_value(bytes, &key, &mut titles, index) {
                    index = next;
                } else {
                    break;
                }
            }
            _ => {
                let start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && !matches!(bytes[index], b':' | b',' | b'{' | b'}' | b'"' | b'\'')
                {
                    index += 1;
                }
                if index == start {
                    index += 1;
                    continue;
                }
                let key = String::from_utf8_lossy(&bytes[start..index]).into_owned();
                if let Some(next) = parse_locale_value(bytes, &key, &mut titles, index) {
                    index = next;
                } else {
                    break;
                }
            }
        }
    }
    titles
}

/// Read the `: "<title>"` value of one locale entry and insert it.
fn parse_locale_value(
    bytes: &[u8],
    key: &str,
    titles: &mut BTreeMap<String, String>,
    mut index: usize,
) -> Option<usize> {
    index = skip_lml_trivia(bytes, index);
    if bytes.get(index) == Some(&b':') {
        index = skip_lml_trivia(bytes, index + 1);
    }
    if matches!(bytes.get(index), Some(b'"') | Some(b'\'')) {
        let (value, next) = read_lml_quoted(bytes, index)?;
        titles.insert(key.to_string(), value);
        Some(next)
    } else {
        let start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b',' | b'}' | b'{')
        {
            index += 1;
        }
        if index == start {
            return None;
        }
        let value = String::from_utf8_lossy(&bytes[start..index]).into_owned();
        titles.insert(key.to_string(), value);
        Some(index)
    }
}

/// The class declarations of a profile body that bind their title to a
/// region (`content: { title: region(<name>) }`), by class path.
fn parse_class_title_regions(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'"' => index = skip_lml_string(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => {
                if depth == 0 && keyword_at(bytes, index, "class") {
                    let start = skip_lml_trivia(bytes, index + "class".len());
                    let (name, next) = read_lml_identifier(bytes, start);
                    if !name.is_empty() {
                        if let Some(brace) = find_class_body_brace(bytes, next) {
                            if let Some(end) = matching_lml_brace(bytes, brace) {
                                let body = &bytes[brace + 1..end - 1];
                                if let Some(region) = find_title_region(body) {
                                    out.insert(class_path(&name), region);
                                }
                                index = end;
                                continue;
                            }
                        }
                    }
                }
                index += 1;
            }
        }
    }
    out
}

/// The index of the `{` that opens the body of a class header starting at
/// `start`.
fn find_class_body_brace(bytes: &[u8], mut index: usize) -> Option<usize> {
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'{' => return Some(index),
            b'}' | b';' => return None,
            b'"' => index = skip_lml_string(bytes, index),
            _ => index += 1,
        }
    }
    None
}

/// The region name of the first `title: region(<name>)` declaration in a
/// class body.
fn find_title_region(bytes: &[u8]) -> Option<String> {
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'"' | b'\'' => index = skip_lml_quoted_string(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => {
                if keyword_at(bytes, index, "title") {
                    let mut cursor = skip_lml_trivia(bytes, index + "title".len());
                    if bytes.get(cursor) == Some(&b':') {
                        cursor = skip_lml_trivia(bytes, cursor + 1);
                    }
                    if keyword_at(bytes, cursor, "region") {
                        cursor = skip_lml_trivia(bytes, cursor + "region".len());
                        if bytes.get(cursor) == Some(&b'(') {
                            let (name, next) = read_lml_identifier(bytes, cursor + 1);
                            let close = skip_lml_trivia(bytes, next);
                            if !name.is_empty() && bytes.get(close) == Some(&b')') {
                                return Some(name);
                            }
                        }
                    }
                }
                index += 1;
            }
        }
    }
    None
}

/// The index just past a quoted string at `start` (single or double quotes).
fn skip_lml_quoted_string(bytes: &[u8], start: usize) -> usize {
    let Some(quote) = bytes.get(start) else {
        return bytes.len();
    };
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            ch if ch == *quote => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

/// A quoted string at `start` (single or double quotes): its unescaped text
/// and the index just past the closing quote.
fn read_lml_quoted(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    let quote = *bytes.get(start)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            ch if ch == quote => {
                let text = unescape_lml_quoted(&bytes[start + 1..index]);
                return Some((text, index + 1));
            }
            _ => index += 1,
        }
    }
    None
}

fn unescape_lml_quoted(raw: &[u8]) -> String {
    let mut out = String::new();
    let mut index = 0usize;
    while index < raw.len() {
        if raw[index] == b'\\' && index + 1 < raw.len() {
            match raw[index + 1] {
                b'n' => out.push('\n'),
                b't' => out.push('\t'),
                other => out.push_str(&String::from_utf8_lossy(&[other])),
            }
            index += 2;
            continue;
        }
        let start = index;
        while index < raw.len() && raw[index] != b'\\' {
            index += 1;
        }
        out.push_str(&String::from_utf8_lossy(&raw[start..index]));
    }
    out
}

fn parse_projection_blocks(bytes: &[u8]) -> Vec<ProjectionDecl> {
    let mut projections = Vec::new();
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'"' => index = skip_lml_string(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => {
                if depth == 0 && keyword_at(bytes, index, "projection") {
                    if let Some((projection, end)) = parse_projection_block(bytes, index) {
                        projections.push(projection);
                        index = end;
                        continue;
                    }
                }
                index += 1;
            }
        }
    }
    projections
}

fn parse_projection_block(bytes: &[u8], start: usize) -> Option<(ProjectionDecl, usize)> {
    let mut index = skip_lml_trivia(bytes, start + "projection".len());
    let (name, next) = read_lml_identifier(bytes, index);
    if name.is_empty() {
        return None;
    }
    index = skip_lml_trivia(bytes, next);
    if bytes.get(index) != Some(&b'{') {
        return None;
    }
    let end = matching_lml_brace(bytes, index)?;
    let body = &bytes[index + 1..end - 1];
    let target = find_target_value(body)?;
    Some((ProjectionDecl { name, target }, end))
}

/// The value of the `target` key of a projection block body.
fn find_target_value(bytes: &[u8]) -> Option<String> {
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_lml_comment(bytes, index) {
            index = next;
            continue;
        }
        match bytes[index] {
            b'"' => index = skip_lml_string(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            _ => {
                if depth == 0 && keyword_at(bytes, index, "target") {
                    let mut cursor = skip_lml_trivia(bytes, index + "target".len());
                    if bytes.get(cursor) == Some(&b':') {
                        cursor = skip_lml_trivia(bytes, cursor + 1);
                        if bytes.get(cursor) == Some(&b'"') {
                            let end = skip_lml_string(bytes, cursor);
                            let raw = std::str::from_utf8(&bytes[cursor + 1..end - 1]).ok()?;
                            return Some(raw.to_string());
                        }
                        let (value, _) = read_lml_identifier(bytes, cursor);
                        if !value.is_empty() {
                            return Some(value);
                        }
                    }
                }
                index += 1;
            }
        }
    }
    None
}

/// The documentation a model's source declares, by declaration: classes,
/// attributes, enums and enum values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelDocumentation {
    /// Class documentation by the class name as the model declares it.
    pub classes: BTreeMap<String, Documentation>,
    /// Attribute documentation by class name and attribute name.
    pub attributes: BTreeMap<String, BTreeMap<String, Documentation>>,
    /// Enum documentation by the enum name as the model declares it.
    pub enums: BTreeMap<String, EnumDocumentation>,
}

/// The documentation of an enum: its own and that of its values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnumDocumentation {
    /// The documentation of the enum declaration.
    pub documentation: Documentation,
    /// The value documentation by value name.
    pub values: BTreeMap<String, Documentation>,
}

/// Collect the documentation a model's LML source declares: `///` doc
/// comments preceding a class, enum, attribute or enum value declaration, and
/// Core II annotations (`@deprecated: "1.1", replacement: …`) attached to
/// them.
///
/// The LML runtime does not keep doc comments on the compiled model, so the
/// engine reads them from the model source as it does for `profile`
/// declarations. Like [`extract_profiles`], the function returns the source
/// without the annotation lines (the runtime does not read `@…` annotations;
/// each line is replaced by spaces of the same length so line and column
/// positions and every diagnostic are kept) as `Some` when the source
/// declares any annotation and `None` otherwise. The `///` comment lines are
/// left untouched in the source the runtime loads: they are ordinary LML line
/// comments.
pub fn extract_documentation(source: &str) -> (ModelDocumentation, Option<String>) {
    let (tokens, annotation_spans) = tokenize_model_documentation(source);
    let mut documentation = ModelDocumentation::default();
    let mut frames: Vec<DocFrame> = Vec::new();
    let mut pending = DocumentationBuilder::default();
    let mut pending_frame: Option<DocFrame> = None;
    let mut newline_after_pending_frame = false;
    let mut last_was_newline = false;
    let mut index = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        let is_newline = matches!(token, DocToken::Newline);
        if !is_newline {
            if newline_after_pending_frame && !matches!(token, DocToken::LBrace) {
                pending_frame = None;
            }
            newline_after_pending_frame = false;
            if !matches!(token, DocToken::Doc(_)) && !matches!(token, DocToken::Annotation(_)) {
                last_was_newline = false;
            }
        }
        match token {
            DocToken::Newline => {
                if last_was_newline && !pending.is_empty() {
                    pending = DocumentationBuilder::default();
                }
                last_was_newline = true;
                if pending_frame.is_some() {
                    newline_after_pending_frame = true;
                }
                index += 1;
                continue;
            }
            DocToken::Doc(text) => {
                last_was_newline = false;
                pending.lines.push(text.clone());
            }
            DocToken::Annotation(raw) => {
                last_was_newline = false;
                if let Some(deprecation) = parse_deprecated_annotation(raw) {
                    pending.deprecated = Some(deprecation);
                }
            }
            DocToken::Word(word) => {
                let frame = frames.last().cloned();
                match word.as_str() {
                    "class"
                        if matches!(
                            frame,
                            None | Some(DocFrame::Container) | Some(DocFrame::Class(_))
                        ) =>
                    {
                        if let Some((name, next)) = read_declared_name(&tokens, index + 1) {
                            let docs = pending.take();
                            if !docs.is_empty() {
                                documentation.classes.insert(name.clone(), docs);
                            }
                            pending_frame = Some(DocFrame::Class(name));
                            index = next;
                            continue;
                        }
                    }
                    "enum"
                        if matches!(
                            frame,
                            None | Some(DocFrame::Container) | Some(DocFrame::Class(_))
                        ) =>
                    {
                        if let Some((name, next)) = read_declared_name(&tokens, index + 1) {
                            let docs = pending.take();
                            if !docs.is_empty() {
                                documentation
                                    .enums
                                    .entry(name.clone())
                                    .or_default()
                                    .documentation = docs;
                            }
                            pending_frame = Some(DocFrame::Enum(name));
                            index = next;
                            continue;
                        }
                    }
                    "attribute" if matches!(frame, Some(DocFrame::Class(_))) => {
                        if let Some((name, next)) = read_declared_name(&tokens, index + 1) {
                            let class = match &frame {
                                Some(DocFrame::Class(class)) => class.clone(),
                                _ => unreachable!("the guard checked the frame is a class"),
                            };
                            let docs = pending.take();
                            if !docs.is_empty() {
                                documentation
                                    .attributes
                                    .entry(class)
                                    .or_default()
                                    .insert(name, docs);
                            }
                            pending_frame = Some(DocFrame::Attribute);
                            index = next;
                            continue;
                        }
                    }
                    "value" if matches!(frame, Some(DocFrame::Enum(_))) => {
                        if let Some((name, next)) = read_declared_name(&tokens, index + 1) {
                            let enum_name = match &frame {
                                Some(DocFrame::Enum(enum_name)) => enum_name.clone(),
                                _ => unreachable!("the guard checked the frame is an enum"),
                            };
                            let docs = pending.take();
                            if !docs.is_empty() {
                                documentation
                                    .enums
                                    .entry(enum_name)
                                    .or_default()
                                    .values
                                    .insert(name, docs);
                            }
                            pending_frame = Some(DocFrame::Other);
                            index = next;
                            continue;
                        }
                    }
                    "models" | "package" => {
                        if !pending.is_empty() {
                            pending = DocumentationBuilder::default();
                        }
                        pending_frame = Some(DocFrame::Container);
                    }
                    "profile" | "mapping" | "namespace" | "data_type" | "datatype"
                    | "primitive" | "diagram" | "association" | "operation" | "constraint"
                    | "definition" | "from_table" => {
                        let ignored = !pending.is_empty();
                        if ignored {
                            pending = DocumentationBuilder::default();
                        }
                        if matches!(
                            word.as_str(),
                            "profile"
                                | "mapping"
                                | "namespace"
                                | "data_type"
                                | "datatype"
                                | "primitive"
                                | "diagram"
                                | "association"
                        ) {
                            pending_frame = Some(DocFrame::Other);
                        }
                    }
                    _ => match frame {
                        Some(DocFrame::Class(class)) => {
                            if next_is_colon(&tokens, index + 1) {
                                let docs = pending.take();
                                if !docs.is_empty() {
                                    documentation
                                        .attributes
                                        .entry(class)
                                        .or_default()
                                        .insert(word.clone(), docs);
                                }
                                pending_frame = Some(DocFrame::Attribute);
                            } else if !pending.is_empty() {
                                pending = DocumentationBuilder::default();
                            }
                        }
                        Some(DocFrame::Enum(enum_name)) => {
                            if !is_enum_block_keyword(word) {
                                let docs = pending.take();
                                if !docs.is_empty() {
                                    documentation
                                        .enums
                                        .entry(enum_name)
                                        .or_default()
                                        .values
                                        .insert(word.clone(), docs);
                                }
                            } else if !pending.is_empty() {
                                pending = DocumentationBuilder::default();
                            }
                        }
                        _ => {
                            if !pending.is_empty() {
                                pending = DocumentationBuilder::default();
                            }
                        }
                    },
                }
            }
            DocToken::LBrace => {
                frames.push(pending_frame.take().unwrap_or(DocFrame::Other));
            }
            DocToken::RBrace => {
                frames.pop();
                pending_frame = None;
                if !pending.is_empty() {
                    pending = DocumentationBuilder::default();
                }
            }
            DocToken::Semi => {
                pending_frame = None;
            }
            DocToken::Str | DocToken::Colon | DocToken::Comma | DocToken::Other => {}
        }
        index += 1;
    }
    if annotation_spans.is_empty() {
        return (documentation, None);
    }
    let mut bytes = source.as_bytes().to_vec();
    for (start, end) in annotation_spans {
        for byte in &mut bytes[start..end] {
            if *byte != b'\n' && *byte != b'\r' {
                *byte = b' ';
            }
        }
    }
    let cleaned = String::from_utf8(bytes).ok();
    (documentation, cleaned)
}

/// A declaration context of the documentation scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DocFrame {
    /// A group of declarations (`models`, `package`).
    Container,
    /// A class body, by declared class name.
    Class(String),
    /// An enum body, by declared enum name.
    Enum(String),
    /// An attribute body: not scanned for declarations.
    Attribute,
    /// Any other block (`mapping`, `profile`, a value body, …).
    Other,
}

/// The tokens of the documentation scanner.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DocToken {
    Word(String),
    Str,
    Doc(String),
    Annotation(String),
    LBrace,
    RBrace,
    Colon,
    Comma,
    Semi,
    Newline,
    Other,
}

/// The accumulation of the `///` lines and `@deprecated` annotation that
/// precede the next declaration.
#[derive(Debug, Clone, Default)]
struct DocumentationBuilder {
    lines: Vec<String>,
    deprecated: Option<Deprecation>,
}

impl DocumentationBuilder {
    fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.deprecated.is_none()
    }

    fn take(&mut self) -> Documentation {
        let lines = std::mem::take(&mut self.lines);
        let deprecated = self.deprecated.take();
        let text = lines.join("\n");
        let text = text.trim();
        Documentation {
            description: (!text.is_empty()).then(|| text.to_string()),
            deprecated,
        }
    }
}

/// Tokenize a model source for the documentation scanner, returning the
/// tokens and the byte ranges of the `@…` annotation lines.
fn tokenize_model_documentation(source: &str) -> (Vec<DocToken>, Vec<(usize, usize)>) {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut annotation_spans = Vec::new();
    let mut index = 0usize;
    let mut at_line_start = true;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'\n' => {
                tokens.push(DocToken::Newline);
                at_line_start = true;
                index += 1;
            }
            _ if byte.is_ascii_whitespace() => {
                index += 1;
            }
            b'/' if bytes[index..].starts_with(b"///") && !bytes[index..].starts_with(b"////") => {
                let start = index + 3;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'\n' {
                    end += 1;
                }
                let raw = &source[start..end];
                let raw = raw.strip_suffix('\r').unwrap_or(raw);
                let text = raw.strip_prefix(' ').unwrap_or(raw);
                tokens.push(DocToken::Doc(text.trim_end().to_string()));
                at_line_start = false;
                index = end;
            }
            b'/' if bytes[index..].starts_with(b"//") => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                tokens.push(DocToken::Other);
                at_line_start = false;
            }
            b'/' if bytes[index..].starts_with(b"/*") => {
                index += 2;
                while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    index += 1;
                }
                index = (index + 2).min(bytes.len());
                tokens.push(DocToken::Other);
                at_line_start = false;
            }
            b'"' | b'\'' => {
                let quote = byte;
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        index += 2;
                        continue;
                    }
                    if bytes[index] == quote {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
                tokens.push(DocToken::Str);
                at_line_start = false;
            }
            b'@' if at_line_start => {
                let start = index + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != b'\n' {
                    end += 1;
                }
                let raw = &source[start..end];
                let raw = raw.strip_suffix('\r').unwrap_or(raw);
                tokens.push(DocToken::Annotation(raw.to_string()));
                annotation_spans.push((index, end));
                at_line_start = false;
                index = end;
            }
            b'{' => {
                tokens.push(DocToken::LBrace);
                at_line_start = false;
                index += 1;
            }
            b'}' => {
                tokens.push(DocToken::RBrace);
                at_line_start = false;
                index += 1;
            }
            b':' => {
                tokens.push(DocToken::Colon);
                at_line_start = false;
                index += 1;
            }
            b',' => {
                tokens.push(DocToken::Comma);
                at_line_start = false;
                index += 1;
            }
            b';' => {
                tokens.push(DocToken::Semi);
                at_line_start = false;
                index += 1;
            }
            _ if byte.is_ascii_alphanumeric() || byte == b'_' => {
                let start = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric()
                        || matches!(bytes[index], b'_' | b'-' | b'.'))
                {
                    index += 1;
                }
                tokens.push(DocToken::Word(source[start..index].to_string()));
                at_line_start = false;
            }
            _ => {
                tokens.push(DocToken::Other);
                at_line_start = false;
                index += 1;
            }
        }
    }
    (tokens, annotation_spans)
}

/// The name declared after a declaration keyword (`class Foo`, `attribute
/// bar`): the next word token, skipping newlines and trivia.
fn read_declared_name(tokens: &[DocToken], mut index: usize) -> Option<(String, usize)> {
    while index < tokens.len() {
        match &tokens[index] {
            DocToken::Word(name) => return Some((name.clone(), index + 1)),
            DocToken::Newline | DocToken::Doc(_) | DocToken::Annotation(_) | DocToken::Other => {
                index += 1
            }
            _ => return None,
        }
    }
    None
}

/// Whether the next non-newline token is a colon: the attribute shorthand
/// `<name>: <Type>`.
fn next_is_colon(tokens: &[DocToken], mut index: usize) -> bool {
    while index < tokens.len() {
        match &tokens[index] {
            DocToken::Newline => index += 1,
            DocToken::Colon => return true,
            _ => return false,
        }
    }
    false
}

/// Whether a word is a block keyword of an enum body and not a bare value.
fn is_enum_block_keyword(word: &str) -> bool {
    matches!(
        word,
        "definition"
            | "class"
            | "enum"
            | "attribute"
            | "mapping"
            | "value"
            | "from_table"
            | "member_fields"
    )
}

/// The deprecation a `@deprecated` annotation line declares. The annotation
/// is `@deprecated`, `@deprecated: "1.1"`, or `@deprecated: "1.1",
/// replacement: rice.limit` (Core II, *Model versioning and deprecation*).
fn parse_deprecated_annotation(raw: &str) -> Option<Deprecation> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let name_end = trimmed
        .find(|character: char| character == ':' || character.is_whitespace())
        .unwrap_or(trimmed.len());
    let name = trimmed[..name_end].trim();
    if !name.eq_ignore_ascii_case("deprecated") {
        return None;
    }
    let rest = trimmed[name_end..].trim_start();
    let rest = rest.strip_prefix(':').map(str::trim_start).unwrap_or(rest);
    if rest.is_empty() {
        return Some(Deprecation::default());
    }
    let mut deprecation = Deprecation::default();
    for (position, segment) in split_annotation_segments(rest).into_iter().enumerate() {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        if let Some((key, value)) = split_annotation_key_value(segment) {
            let value = unquote_annotation_value(value.trim());
            match key.trim().to_ascii_lowercase().as_str() {
                "version" | "since" => {
                    if !value.is_empty() && deprecation.version.is_none() {
                        deprecation.version = Some(value);
                    }
                }
                "replacement" | "replaced-by" | "replaced_by" | "use" | "by"
                    if !value.is_empty() =>
                {
                    deprecation.replacement = Some(value);
                }
                _ => {}
            }
        } else if position == 0 && deprecation.version.is_none() {
            let value = unquote_annotation_value(segment);
            if value.eq_ignore_ascii_case("false") {
                return None;
            }
            if !value.is_empty() && !value.eq_ignore_ascii_case("true") {
                deprecation.version = Some(value);
            }
        }
    }
    Some(deprecation)
}

/// Split an annotation's arguments on commas outside quotes.
fn split_annotation_segments(text: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' if quote.is_some() => escaped = true,
            '"' | '\'' => match quote {
                Some(open) if open == character => quote = None,
                None => quote = Some(character),
                _ => {}
            },
            ',' if quote.is_none() => {
                segments.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    segments.push(&text[start..]);
    segments
}

/// Split a `key: value` annotation argument outside quotes.
fn split_annotation_key_value(text: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' if quote.is_some() => escaped = true,
            '"' | '\'' => match quote {
                Some(open) if open == character => quote = None,
                None => quote = Some(character),
                _ => {}
            },
            ':' if quote.is_none() => return Some((&text[..index], &text[index + 1..])),
            _ => {}
        }
    }
    None
}

/// Strip the matching quotes of an annotation value.
fn unquote_annotation_value(value: &str) -> String {
    let trimmed = value.trim();
    for quote in ['"', '\''] {
        if trimmed.len() >= 2 && trimmed.starts_with(quote) && trimmed.ends_with(quote) {
            let inner = &trimmed[1..trimmed.len() - 1];
            let escaped = format!("\\{quote}");
            let replacement = quote.to_string();
            return inner.replace(&escaped, &replacement);
        }
    }
    trimmed.to_string()
}

pub(crate) fn import_diagnostic(code: &str, from: &str, message: String) -> Diagnostic {
    Diagnostic {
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
/// Only what the loaded LML declares is checked: a type value naming no
/// loaded model, an unknown slot name, cardinality and patterns are left to
/// the full validator.
pub fn validate(document: &Document, diagnostics: &mut Vec<Diagnostic>) {
    validate_node(
        &document.root,
        "document",
        &document.vocabulary,
        diagnostics,
    );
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
    validate_media_alt(node, path, diagnostics);
    if let Some((module_name, class_path)) = node.type_value.split_once('.') {
        if let Some(module) = vocabulary.module(module_name) {
            match module.class(class_path) {
                None => diagnostics.push(Diagnostic {
                    code: "SG-Unresolved-001".to_string(),
                    path: path.to_string(),
                    slot: None,
                    value: Some(node.type_value.clone()),
                    message: format!(
                        "the type value `{}` resolves to no class of the model `{module_name}`",
                        node.type_value
                    ),
                    span: node.type_span_or_span(),
                }),
                Some(class) => validate_slots(node, path, class, vocabulary, diagnostics),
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
                validate_node(child, &child_path, vocabulary, diagnostics);
            }
            other => validate_value(other, path, vocabulary, diagnostics),
        }
    }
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
        | Value::Expression(_) => {}
    }
}

fn validate_slots(
    node: &Node,
    path: &str,
    class: &ClassSchema,
    vocabulary: &Vocabulary,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for slot in class.slots.values() {
        let filled = node
            .slots
            .get(&slot.name)
            .is_some_and(|value| !matches!(value, Value::Nil));
        if slot.required && !filled {
            diagnostics.push(Diagnostic {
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
        if slot.values.is_empty() {
            continue;
        }
        let Some(value) = node.slots.get(&slot.name) else {
            continue;
        };
        for candidate in value_texts(value) {
            if !slot.values.iter().any(|allowed| allowed == &candidate) {
                diagnostics.push(Diagnostic {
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

/// The type value of a class a slot requires: the slot type resolved in the
/// module of the node's class, where it names a loaded class. A primitive,
/// an enum or a type of an unloaded model names no class and is not checked
/// here.
fn slot_class_type(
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

    /// A fresh temporary directory with `models/m.lml` written under it.
    fn temp_model(lml: &str) -> (PathBuf, PathBuf) {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("selagraph-lml-{}-{unique}", std::process::id()));
        let models = dir.join("models");
        std::fs::create_dir_all(&models).expect("the temp directory is created");
        std::fs::write(models.join("m.lml"), lml).expect("the model file is written");
        (dir, models.join("m.lml"))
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
        assert_eq!(
            profiles,
            vec![ProfileDecl {
                name: "math".to_string(),
                projections: vec![
                    ProjectionDecl {
                        name: "mathml".to_string(),
                        target: "mathml".to_string(),
                    },
                    ProjectionDecl {
                        name: "svg".to_string(),
                        target: "svg".to_string(),
                    },
                ],
            }]
        );
        let stripped = stripped.expect("the profile block is removed from the source");
        assert!(!stripped.contains("projection"), "{stripped}");
        assert!(!stripped.contains("profile math"), "{stripped}");
        assert!(stripped.contains("class Formula"), "{stripped}");
        assert_eq!(stripped.lines().count(), source.lines().count());
    }

    #[test]
    fn a_model_with_a_profile_loads_and_carries_its_projections() {
        let lml = "lml \"1.0\"\n\nprofile m {\n  projection card { target: \"html\" }\n}\n\nmodels M {\n  class Sample {\n    attribute mass, String\n  }\n}\n";
        let (dir, _) = temp_model(lml);
        let source = "use m from \"models/m.lml\"\n\n{\ntype: m.sample\nmass: 2.5 µg\n}\n";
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
        let (dir, _) = temp_model(DOCUMENTED_MODEL);
        let document = crate::parser::parse_with_base("use m from \"models/m.lml\"\n", Some(&dir))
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
    fn model_describe_and_json_schema_carry_documentation_and_deprecation() {
        let (dir, _) = temp_model(DOCUMENTED_MODEL);
        let document = crate::parser::parse_with_base("use m from \"models/m.lml\"\n", Some(&dir))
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
            diagnostic.span.map(|span| (span.line, span.column)),
            Some((5, 13)),
            "the span points at the offending slot value: {diagnostic:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_relative_import_with_no_base_is_reported() {
        let error = crate::parser::parse("use m from \"models/m.lml\"\n").unwrap_err();
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.code == "SG-Unresolved-003"),
            "got {error:?}"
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

namespace iso-standard prefix iso iri "https://www.selagraph.org/ns/iso-standard#"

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
    fn a_nested_class_path_and_the_one_line_namespace_load() {
        let (dir, _) = temp_model(NESTED_MODEL);
        let source =
            "use iso-standard from \"models/m.lml\"\n\n~~\ntype: iso-standard.section.scope\n";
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
            module.namespaces["iso-standard"].uri.as_deref(),
            Some("https://www.selagraph.org/ns/iso-standard#")
        );
        assert_eq!(
            module.namespaces["iso-standard"].prefix.as_deref(),
            Some("iso")
        );
        assert_eq!(module.profiles[0].projections[0].target, "html");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_model_region_resolves_the_title_and_the_profile_class_binds_it() {
        let (dir, _) = temp_model(NESTED_MODEL);
        let source = "locale: \"fr\"\n\nuse iso-standard from \"models/m.lml\"\n\n~~\ntype: iso-standard.section.scope\n";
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
            "use iso-standard from \"models/m.lml\"\n\n~~ Scope of test\ntype: iso-standard.section.scope\ntitle-from: iso-standard.scope.title\n",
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
    fn a_hyphenated_namespace_declaration_loads() {
        let (dir, _) = temp_model(
            "lml \"1.0\"\n\nnamespace legal-annotation prefix legal-annotation iri \"https://example.org/ns/legal#\"\n\nmodels Legal {\n  class Entry {\n    attribute kind, String\n  }\n}\n",
        );
        let source = "use legal from \"models/m.lml\"\n\n{\ntype: legal.entry\nkind: holding\n}\n";
        let document = crate::parser::parse_with_base(source, Some(&dir))
            .expect("a hyphenated namespace loads");
        let module = document
            .vocabulary
            .module("legal")
            .expect("the module loads");
        assert_eq!(
            module.namespaces["legal-annotation"].uri.as_deref(),
            Some("https://example.org/ns/legal#")
        );
        assert_eq!(
            module.namespaces["legal-annotation"].prefix.as_deref(),
            Some("legal-annotation")
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

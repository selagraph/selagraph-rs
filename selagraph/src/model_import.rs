//! Schema import as a model (Extension 1, *Schema import*; Core II, *Schema
//! import*).
//!
//! A model may be derived from a schema that is not written in LML: XML
//! Schema (XSD), RELAX NG, JSON Schema, EXPRESS or UML/XMI. The import
//! produces the LML part of the model only — its classes, slots and
//! constraints — and records every construct of the source schema that has no
//! LML equivalent as an annotation on the derived class. Unsupported constructs
//! are never silently ignored: each schema language maps what LML can express
//! (for example RELAX NG compact data facets — `pattern` is enforced as the
//! slot pattern and the remaining facets are annotated — and EXPRESS
//! collection bounds and uniqueness), and every remaining `SELECT`, clause,
//! operation, association, unknown name class or datatype, or JSON Schema
//! keyword (`not`, `patternProperties`, `propertyNames`, `dependentRequired`,
//! `dependentSchemas`, `unevaluatedItems`, `contains`, `minContains`,
//! `maxContains`, `minProperties`, `maxProperties`, `format`, content
//! keywords, `unevaluatedProperties` other than `false`, …) is recorded in the
//! derived class's `annotations` and exposed by `model.describe`. The JSON
//! Schema keywords LML can enforce are enforced: `not` with a string
//! `const`/`enum` filters the slot values, and `additionalProperties: false`
//! and `unevaluatedProperties: false` close the derived class
//! (`SG-Unresolved-002` for an undeclared slot).
//!
//! The engine supports every schema language Extension 1 names: XML Schema
//! (`.xsd`), RELAX NG in XML and compact syntax (`.rng`, `.rnc`), JSON
//! Schema (`.json`), EXPRESS (`.expr`, `.exp`) and UML/XMI (`.xmi`, `.uml`):
//! the source is read into an intermediate derived model, rendered as LutaML
//! LML, and compiled by `lutaml-rs` through the same path a `.lml` model file
//! takes ([`crate::lml`]), so a schema-derived module validates, describes and
//! materializes like any other model. External schema references — XSD
//! `include`/`import`, JSON Schema external `$ref` files, RELAX NG
//! `include`/`externalRef` files and RNC `include` files — resolve relative to
//! the schema's directory through the engine's virtual file map
//! ([`crate::vfs`]). A schema language the processor does not support, and a
//! schema that cannot be read, resolved or derived, is `SG-Schema-002`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

use serde_json::Value as Json;

use crate::core::{Diagnostic, Value};
use crate::data::xml::Element;
use crate::lml::{class_path, ModuleSchema, SlotBounds};

mod express;
mod relax_ng;
mod uml;

/// A schema language named by the suffix of an import path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaLanguage {
    /// XML Schema (`.xsd`).
    Xsd,
    /// JSON Schema (`.json`).
    JsonSchema,
    /// RELAX NG in XML syntax (`.rng`).
    Rng,
    /// RELAX NG in compact syntax (`.rnc`).
    Rnc,
    /// EXPRESS (`.expr`, `.exp`).
    Express,
    /// UML/XMI (`.xmi`, `.uml`).
    Xmi,
    /// Any other suffix.
    Unsupported(String),
}

impl SchemaLanguage {
    /// The language the suffix of `location` names.
    pub fn for_location(location: &str) -> Self {
        let extension = std::path::Path::new(location)
            .extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase());
        match extension.as_deref() {
            Some("xsd") => SchemaLanguage::Xsd,
            Some("json") => SchemaLanguage::JsonSchema,
            Some("rng") => SchemaLanguage::Rng,
            Some("rnc") => SchemaLanguage::Rnc,
            Some("expr") | Some("exp") => SchemaLanguage::Express,
            Some("xmi") | Some("uml") => SchemaLanguage::Xmi,
            other => SchemaLanguage::Unsupported(other.unwrap_or("none").to_string()),
        }
    }

    /// The name of the language, for a diagnostic.
    pub fn label(&self) -> &str {
        match self {
            SchemaLanguage::Xsd => "XML Schema",
            SchemaLanguage::JsonSchema => "JSON Schema",
            SchemaLanguage::Rng => "RELAX NG (XML syntax)",
            SchemaLanguage::Rnc => "RELAX NG (compact syntax)",
            SchemaLanguage::Express => "EXPRESS",
            SchemaLanguage::Xmi => "UML/XMI",
            SchemaLanguage::Unsupported(_) => "unsupported schema language",
        }
    }

    /// Whether the engine derives a model from the language.
    pub fn is_supported(&self) -> bool {
        matches!(
            self,
            SchemaLanguage::Xsd
                | SchemaLanguage::JsonSchema
                | SchemaLanguage::Rng
                | SchemaLanguage::Rnc
                | SchemaLanguage::Express
                | SchemaLanguage::Xmi
        )
    }
}

/// A class of a derived schema model.
#[derive(Debug, Clone, Default)]
struct DerivedClass {
    name: String,
    parent: Option<String>,
    description: Option<String>,
    annotations: Vec<String>,
    slots: Vec<DerivedSlot>,
    is_abstract: bool,
    /// Whether the source schema forbids properties beyond the declared ones
    /// (`additionalProperties: false`, `unevaluatedProperties: false`).
    closed: bool,
}

/// An enum derived from a schema source (EXPRESS enumerations, UML
/// enumerations): rendered as a LML enum declaration.
#[derive(Debug, Clone, Default)]
struct DerivedEnum {
    name: String,
    description: Option<String>,
    values: Vec<String>,
}

/// A slot of a derived schema model.
#[derive(Debug, Clone, Default)]
struct DerivedSlot {
    name: String,
    type_name: String,
    required: bool,
    collection: bool,
    pattern: Option<String>,
    values: Vec<String>,
    default: Option<Value>,
    description: Option<String>,
    bounds: SlotBounds,
    const_value: Option<Value>,
}

/// The model a schema import derives.
#[derive(Debug, Clone, Default)]
struct DerivedModel {
    uri: Option<String>,
    classes: Vec<DerivedClass>,
    enums: Vec<DerivedEnum>,
}

/// Import the schema at `location` (whose text is `text`) as the module
/// `module` (Extension 1, *Schema import*). External references resolve
/// against the schema's own directory where the caller knows it.
pub fn import_schema(
    module: &str,
    location: &str,
    text: &str,
) -> Result<ModuleSchema, Vec<Diagnostic>> {
    let mut dependencies = Vec::new();
    import_schema_at(module, location, text, None, &mut dependencies)
}

/// Import the schema at `location` (whose text is `text`), resolving external
/// references relative to `path`, the file the schema was read from.
/// `dependencies` receives every external schema file the import read, so a
/// vocabulary cache can watch them.
pub fn import_schema_at(
    module: &str,
    location: &str,
    text: &str,
    path: Option<&Path>,
    dependencies: &mut Vec<PathBuf>,
) -> Result<ModuleSchema, Vec<Diagnostic>> {
    let language = SchemaLanguage::for_location(location);
    if !language.is_supported() {
        let label = match &language {
            SchemaLanguage::Unsupported(extension) => format!("`.{extension}`"),
            other => other.label().to_string(),
        };
        return Err(vec![schema_diagnostic(
            location,
            format!(
                "the schema language {label} is not supported by this processor (supported: XML Schema, RELAX NG XML and compact, JSON Schema, EXPRESS, UML/XMI)"
            ),
        )]);
    }
    let derived = match language {
        SchemaLanguage::Xsd => derive_xsd(module, location, text, path, dependencies),
        SchemaLanguage::JsonSchema => {
            derive_json_schema(module, location, text, path, dependencies)
        }
        SchemaLanguage::Rng => relax_ng::derive_rng(module, location, text, path, dependencies),
        SchemaLanguage::Rnc => relax_ng::derive_rnc(module, location, text, path, dependencies),
        SchemaLanguage::Express => express::derive_express(location, text, path, dependencies),
        SchemaLanguage::Xmi => uml::derive_xmi(location, text),
        SchemaLanguage::Unsupported(_) => unreachable!("the language was checked as supported"),
    }?;
    compile_derived(module, location, &derived)
}

fn schema_diagnostic(location: &str, detail: String) -> Diagnostic {
    Diagnostic {
        constraint: None,
        suggestion: None,
        code: "SG-Schema-002".to_string(),
        path: String::new(),
        slot: None,
        value: Some(location.to_string()),
        message: format!("the schema `{location}` cannot be imported: {detail}"),
        span: None,
    }
}

fn compile_derived(
    module: &str,
    location: &str,
    derived: &DerivedModel,
) -> Result<ModuleSchema, Vec<Diagnostic>> {
    if derived.classes.is_empty() {
        return Err(vec![schema_diagnostic(
            location,
            "the schema declares no type to derive a class from".to_string(),
        )]);
    }
    let lml = render_lml(module, derived);
    let runtime = lutaml_rs::lml::LmlRuntime::from_lml(&lml).map_err(|error| {
        vec![schema_diagnostic(
            location,
            format!("the derived model does not compile: {error}"),
        )]
    })?;
    let mut schema = crate::lml::module_from_runtime(module, &runtime);
    // Attach the descriptions, annotations and slot details of the source
    // schema to the compiled classes.
    let declared_names: BTreeSet<&str> = derived
        .classes
        .iter()
        .map(|class| class.name.as_str())
        .collect();
    for class in &derived.classes {
        let path = class_path(&class.name);
        let Some(target) = schema.classes.get_mut(&path) else {
            continue;
        };
        if let Some(description) = &class.description {
            if target.description.is_none() {
                target.description = Some(description.clone());
            }
        }
        if class.is_abstract {
            target.is_abstract = true;
        }
        if class.closed {
            target.closed = true;
        }
        for annotation in &class.annotations {
            if !target.annotations.contains(annotation) {
                target.annotations.push(annotation.clone());
            }
        }
        if let Some(parent) = &class.parent {
            if !declared_names.contains(parent.as_str()) {
                let annotation = format!("the base class `{parent}` resolves to no derived class");
                if !target.annotations.contains(&annotation) {
                    target.annotations.push(annotation);
                }
            }
        }
        for slot in &class.slots {
            if let Some(target_slot) = target.slots.get_mut(&slot.name) {
                if let Some(description) = &slot.description {
                    target_slot.description = Some(description.clone());
                }
                if !slot.bounds.is_empty() {
                    merge_bounds(&mut target_slot.bounds, &slot.bounds);
                }
                if let Some(constant) = &slot.const_value {
                    target_slot.const_value = Some(constant.clone());
                }
            }
        }
    }
    for enumeration in &derived.enums {
        let path = class_path(&enumeration.name);
        let Some(target) = schema.enums.get_mut(&path) else {
            continue;
        };
        if target.description.is_none() {
            if let Some(description) = &enumeration.description {
                target.description = Some(description.clone());
            }
        }
    }
    Ok(schema)
}

// ---------------------------------------------------------------------------
// JSON Schema
// ---------------------------------------------------------------------------

/// A loaded JSON Schema document.
#[derive(Debug, Clone)]
struct JsonDoc {
    base: Option<PathBuf>,
    schema: Json,
    defs: BTreeMap<String, Json>,
}

/// A class scheduled for derivation from a JSON schema object.
#[derive(Debug, Clone)]
struct PendingJsonClass {
    key: String,
    name: String,
    schema: Json,
    description: Option<String>,
    doc_id: String,
}

/// The resolution of a `$ref` chain: the final schema, the document it
/// belongs to, and the canonical key of the referenced definition where the
/// schema was a reference.
struct RefResolution {
    schema: Json,
    doc_id: String,
    key: Option<String>,
}

struct JsonDeriver {
    location: String,
    docs: BTreeMap<String, JsonDoc>,
    class_names: BTreeMap<String, String>,
    model: DerivedModel,
    pending: VecDeque<PendingJsonClass>,
    dependencies: Vec<PathBuf>,
}

/// Derive a model from a JSON Schema document.
fn derive_json_schema(
    module: &str,
    location: &str,
    text: &str,
    path: Option<&Path>,
    dependencies: &mut Vec<PathBuf>,
) -> Result<DerivedModel, Vec<Diagnostic>> {
    let root: Json = serde_json::from_str(text).map_err(|error| {
        vec![schema_diagnostic(
            location,
            format!("the JSON schema does not load: {error}"),
        )]
    })?;
    let object = root.as_object().ok_or_else(|| {
        vec![schema_diagnostic(
            location,
            "the JSON schema root is not an object".to_string(),
        )]
    })?;
    let base = path
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| {
            Path::new(location)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(Path::to_path_buf)
        });
    let root_id = path
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| location.to_string());
    let defs = json_defs(&root);
    let root_doc = JsonDoc {
        base,
        schema: root.clone(),
        defs: defs.clone(),
    };
    let mut docs = BTreeMap::new();
    docs.insert(root_id.clone(), root_doc);
    let mut deriver = JsonDeriver {
        location: location.to_string(),
        docs,
        class_names: BTreeMap::new(),
        model: DerivedModel::default(),
        pending: VecDeque::new(),
        dependencies: Vec::new(),
    };
    let root_name = json_root_class_name(module, location, object);
    // A root `$ref` to a local or external object definition derives that
    // definition's class as the root.
    if let Some(reference) = object.get("$ref").and_then(Json::as_str) {
        let resolved = deriver.resolve_ref_chain(&root_id, &root)?;
        if !is_json_object_like(&resolved.schema) {
            return Err(vec![schema_diagnostic(
                location,
                format!("the schema reference `{reference}` resolves to no object definition"),
            )]);
        }
        let key = resolved
            .key
            .clone()
            .unwrap_or_else(|| format!("{root_id}#"));
        deriver.schedule_class(&key, &resolved.schema, Some(&root_name), &resolved.doc_id);
    } else if is_json_object_like(&root) || json_has_object_composition(&root) {
        let key = format!("{root_id}#");
        deriver.schedule_class(&key, &root, Some(&root_name), &root_id);
    }
    // Derive every object definition of the root document (whether referenced
    // or not).
    let def_names: Vec<String> = defs.keys().cloned().collect();
    for name in def_names {
        let Some(schema) = defs.get(&name).cloned() else {
            continue;
        };
        let key = format!("{root_id}#def:{name}");
        if deriver.class_names.contains_key(&key) {
            continue;
        }
        if is_json_object_like(&schema) || json_has_object_composition(&schema) {
            deriver.schedule_class(&key, &schema, None, &root_id);
        }
    }
    deriver.drain_pending()?;
    if deriver.model.classes.is_empty() {
        return Err(vec![schema_diagnostic(
            location,
            "the JSON schema declares no object type to derive a class from".to_string(),
        )]);
    }
    deriver.model.uri = object
        .get("$id")
        .and_then(Json::as_str)
        .or_else(|| object.get("id").and_then(Json::as_str))
        .map(str::to_string);
    dependencies.extend(deriver.dependencies.clone());
    Ok(deriver.model)
}

fn json_defs(root: &Json) -> BTreeMap<String, Json> {
    let mut defs = BTreeMap::new();
    if let Some(object) = root.as_object() {
        for key in ["$defs", "definitions"] {
            if let Some(entries) = object.get(key).and_then(Json::as_object) {
                for (name, schema) in entries {
                    defs.insert(name.clone(), schema.clone());
                }
            }
        }
    }
    defs
}

fn is_object_schema(object: &serde_json::Map<String, Json>) -> bool {
    match object.get("type") {
        Some(Json::String(kind)) => kind == "object",
        Some(Json::Array(kinds)) => kinds.iter().any(|kind| kind.as_str() == Some("object")),
        _ => object.contains_key("properties"),
    }
}

/// Whether a schema derives an object class: it declares properties, an
/// object type, or an `allOf` composition of object schemas.
fn is_json_object_like(schema: &Json) -> bool {
    let Some(object) = schema.as_object() else {
        return false;
    };
    if object.get("properties").is_some() || is_object_schema(object) {
        return true;
    }
    if let Some(branches) = object.get("allOf").and_then(Json::as_array) {
        if branches.is_empty() {
            return false;
        }
        let mut object_branch = false;
        for branch in branches {
            if branch.get("$ref").is_some()
                || is_json_object_like(branch)
                || branch.get("properties").is_some()
            {
                object_branch = true;
            } else if branch
                .get("type")
                .and_then(Json::as_str)
                .is_some_and(|kind| {
                    matches!(
                        kind,
                        "string" | "number" | "integer" | "boolean" | "array" | "null"
                    )
                })
            {
                return false;
            }
        }
        if object_branch {
            return true;
        }
        return object
            .get("type")
            .and_then(Json::as_str)
            .is_none_or(|kind| kind == "object");
    }
    false
}

/// Whether a schema declares `oneOf`/`anyOf` alternatives that include an
/// object schema.
fn json_has_object_composition(schema: &Json) -> bool {
    for keyword in ["oneOf", "anyOf"] {
        if let Some(branches) = schema.get(keyword).and_then(Json::as_array) {
            if branches
                .iter()
                .any(|branch| branch.get("$ref").is_some() || is_json_object_like(branch))
            {
                return true;
            }
        }
    }
    false
}

fn json_required(schema: &Json) -> BTreeSet<String> {
    schema
        .get("required")
        .and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Json::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

impl JsonDeriver {
    fn unique_class_name(&self, base: &str) -> String {
        if !self.class_names.values().any(|name| name == base) {
            return base.to_string();
        }
        for index in 2.. {
            let candidate = format!("{base}_{index}");
            if !self.class_names.values().any(|name| name == &candidate) {
                return candidate;
            }
        }
        unreachable!("the loop returns a unique name")
    }

    fn schedule_class(
        &mut self,
        key: &str,
        schema: &Json,
        forced_name: Option<&str>,
        doc_id: &str,
    ) -> String {
        if let Some(name) = self.class_names.get(key) {
            return name.clone();
        }
        let base = match forced_name {
            Some(name) => sanitize_name(name, "Model"),
            None => json_class_hint(key, schema),
        };
        let name = self.unique_class_name(&base);
        self.class_names.insert(key.to_string(), name.clone());
        let description = schema
            .get("description")
            .and_then(Json::as_str)
            .map(str::to_string);
        self.pending.push_back(PendingJsonClass {
            key: key.to_string(),
            name: name.clone(),
            schema: schema.clone(),
            description,
            doc_id: doc_id.to_string(),
        });
        name
    }

    fn drain_pending(&mut self) -> Result<(), Vec<Diagnostic>> {
        while let Some(pending) = self.pending.pop_front() {
            let mut annotations = Vec::new();
            for annotation in json_unsupported_annotations(&pending.schema) {
                push_unique(&mut annotations, annotation);
            }
            let (parent, slots) = self.object_body(
                &pending.name,
                &pending.schema,
                &pending.doc_id,
                &mut annotations,
            )?;
            let _ = pending.key;
            self.model.classes.push(DerivedClass {
                name: pending.name,
                parent,
                description: pending.description,
                annotations,
                slots,
                is_abstract: false,
                closed: json_closed(&pending.schema),
            });
        }
        Ok(())
    }

    fn object_body(
        &mut self,
        parent: &str,
        schema: &Json,
        doc_id: &str,
        annotations: &mut Vec<String>,
    ) -> Result<(Option<String>, Vec<DerivedSlot>), Vec<Diagnostic>> {
        let mut parent_class: Option<String> = None;
        let mut slots: Vec<DerivedSlot> = Vec::new();
        let mut required = json_required(schema);
        if let Some(properties) = schema.get("properties") {
            match properties.as_object() {
                Some(properties) => {
                    self.add_properties(
                        parent,
                        properties,
                        &required,
                        doc_id,
                        &mut slots,
                        annotations,
                    )?;
                }
                None => push_unique(
                    annotations,
                    "the `properties` keyword is not an object".to_string(),
                ),
            }
        }
        if let Some(branches) = schema.get("allOf").and_then(Json::as_array) {
            for (index, branch) in branches.iter().enumerate() {
                let resolved = self.resolve_ref_chain(doc_id, branch)?;
                if !is_json_object_like(&resolved.schema) {
                    push_unique(
                        annotations,
                        format!(
                            "the `allOf` branch {} of `{parent}` has no LML equivalent",
                            index + 1
                        ),
                    );
                    continue;
                }
                let branch_required = json_required(&resolved.schema);
                required.extend(branch_required.iter().cloned());
                if branch.get("$ref").is_some() {
                    if let Some(key) = resolved.key.as_deref() {
                        let class_name =
                            self.schedule_class(key, &resolved.schema, None, &resolved.doc_id);
                        if parent_class.is_none() {
                            parent_class = Some(class_name);
                            continue;
                        }
                    }
                }
                if let Some(properties) =
                    resolved.schema.get("properties").and_then(Json::as_object)
                {
                    self.add_properties(
                        parent,
                        properties,
                        &branch_required,
                        &resolved.doc_id,
                        &mut slots,
                        annotations,
                    )?;
                }
                if resolved.schema.get("allOf").is_some() {
                    let (nested_parent, nested_slots) =
                        self.object_body(parent, &resolved.schema, &resolved.doc_id, annotations)?;
                    if parent_class.is_none() {
                        parent_class = nested_parent;
                    } else if let Some(nested_parent) = nested_parent {
                        push_unique(
                            annotations,
                            format!(
                                "the `allOf` branch of `{parent}` inherits `{nested_parent}`, which has no LML equivalent alongside another base"
                            ),
                        );
                    }
                    for slot in nested_slots {
                        push_or_merge_slot(&mut slots, slot);
                    }
                }
            }
        }
        for keyword in ["oneOf", "anyOf"] {
            if let Some(branches) = schema.get(keyword).and_then(Json::as_array) {
                let mut names = Vec::new();
                for (index, branch) in branches.iter().enumerate() {
                    let resolved = self.resolve_ref_chain(doc_id, branch)?;
                    if is_json_object_like(&resolved.schema) {
                        let name = match resolved.key.as_deref() {
                            Some(key) => {
                                self.schedule_class(key, &resolved.schema, None, &resolved.doc_id)
                            }
                            None => {
                                let nested = format!(
                                    "{parent}_{}",
                                    sanitize_name(&format!("variant_{}", index + 1), "Value")
                                );
                                let nested = self.unique_class_name(&nested);
                                self.schedule_class(
                                    &format!("inline:{nested}"),
                                    &resolved.schema,
                                    Some(&nested),
                                    &resolved.doc_id,
                                )
                            }
                        };
                        names.push(name);
                    } else {
                        names.push(json_type_label(&resolved.schema));
                    }
                }
                push_unique(
                    annotations,
                    format!(
                        "the schema declares `{keyword}` alternatives ({}), which has no LML equivalent",
                        names.join(", ")
                    ),
                );
            }
        }
        if schema.get("if").is_some()
            || schema.get("then").is_some()
            || schema.get("else").is_some()
        {
            push_unique(
                annotations,
                "the schema declares a conditional `if`/`then`/`else`, which has no LML equivalent; the properties of `then` and `else` are derived as optional slots".to_string(),
            );
            for key in ["then", "else"] {
                if let Some(branch) = schema.get(key) {
                    let resolved = self.resolve_ref_chain(doc_id, branch)?;
                    if let Some(properties) =
                        resolved.schema.get("properties").and_then(Json::as_object)
                    {
                        let optional = BTreeSet::new();
                        self.add_properties(
                            parent,
                            properties,
                            &optional,
                            &resolved.doc_id,
                            &mut slots,
                            annotations,
                        )?;
                    }
                }
            }
        }
        let mut seen = BTreeSet::new();
        slots.retain(|slot| seen.insert(slot.name.clone()));
        for slot in &mut slots {
            if required.contains(&slot.name) {
                slot.required = true;
            }
        }
        for name in &required {
            if !slots.iter().any(|slot| slot.name == *name) {
                push_unique(
                    annotations,
                    format!(
                        "the required property `{name}` is not declared in `properties`; it derives no LML slot"
                    ),
                );
            }
        }
        Ok((parent_class, slots))
    }

    fn add_properties(
        &mut self,
        parent: &str,
        properties: &serde_json::Map<String, Json>,
        required: &BTreeSet<String>,
        doc_id: &str,
        slots: &mut Vec<DerivedSlot>,
        annotations: &mut Vec<String>,
    ) -> Result<(), Vec<Diagnostic>> {
        for (prop, prop_schema) in properties {
            let slot_name = sanitize_slot_name(prop);
            if slot_name != *prop {
                push_unique(
                    annotations,
                    format!("the property `{prop}` was renamed to `{slot_name}` for LML"),
                );
            }
            let slot = self.property_slot(
                parent,
                &slot_name,
                prop_schema,
                required.contains(prop),
                doc_id,
                annotations,
            )?;
            push_or_merge_slot(slots, slot);
        }
        Ok(())
    }

    fn property_slot(
        &mut self,
        parent: &str,
        slot_name: &str,
        schema: &Json,
        required: bool,
        doc_id: &str,
        annotations: &mut Vec<String>,
    ) -> Result<DerivedSlot, Vec<Diagnostic>> {
        let mut slot = DerivedSlot {
            name: slot_name.to_string(),
            type_name: "String".to_string(),
            required,
            ..Default::default()
        };
        let resolution = self.resolve_ref_chain(doc_id, schema)?;
        let resolved = resolution.schema;
        let current_doc = resolution.doc_id;
        // A `$ref` to an object definition types the slot by that class.
        if let Some(key) = resolution.key.as_deref() {
            if is_json_object_like(&resolved) {
                let class_name = self.schedule_class(key, &resolved, None, &current_doc);
                slot.type_name = class_name;
                if let Some(description) = resolved.get("description").and_then(Json::as_str) {
                    slot.description = Some(description.to_string());
                }
                self.apply_slot_constraints(&mut slot, slot_name, &resolved, annotations);
                return Ok(slot);
            }
        }
        // An inline object (or an `allOf` object composition) derives a
        // nested class named after the parent and property.
        if resolution.key.is_none()
            && (is_json_object_like(&resolved) || json_has_object_composition(&resolved))
        {
            let base_name = format!("{parent}_{}", sanitize_name(slot_name, "Value"));
            let nested_name = self.unique_class_name(&base_name);
            let key = format!("inline:{nested_name}");
            let _ = self.schedule_class(&key, &resolved, Some(&nested_name), &current_doc);
            slot.type_name = nested_name;
            if let Some(description) = resolved.get("description").and_then(Json::as_str) {
                slot.description = Some(description.to_string());
            }
            self.apply_slot_constraints(&mut slot, slot_name, &resolved, annotations);
            return Ok(slot);
        }
        let mut kinds = json_type_kinds(&resolved);
        if kinds.is_empty() {
            if let Some(kind) = json_const_or_enum_kind(&resolved) {
                kinds.push(kind.to_string());
            }
        }
        let is_array = kinds.iter().any(|kind| kind == "array")
            || resolved.get("items").is_some()
            || resolved.get("prefixItems").is_some();
        if is_array {
            slot.collection = true;
            let prefix_items = resolved.get("prefixItems").and_then(Json::as_array);
            let items = resolved.get("items");
            let tuple = prefix_items.is_some() || items.is_some_and(Json::is_array);
            if tuple {
                let positions: Vec<&Json> = prefix_items
                    .map(|items| items.iter().collect())
                    .unwrap_or_else(|| {
                        items
                            .and_then(Json::as_array)
                            .map(|items| items.iter().collect())
                            .unwrap_or_default()
                    });
                let labels: Vec<String> = positions
                    .iter()
                    .map(|position| json_type_label(position))
                    .collect();
                push_unique(
                    annotations,
                    format!(
                        "the array property `{slot_name}` declares a tuple of {} positions ({}) via `{}`, which has no LML equivalent",
                        positions.len(),
                        labels.join(", "),
                        if prefix_items.is_some() {
                            "prefixItems"
                        } else {
                            "items"
                        }
                    ),
                );
                let types: BTreeSet<String> = positions
                    .iter()
                    .map(|position| json_label_to_type(&json_type_label(position)))
                    .collect();
                slot.type_name = if types.len() == 1 {
                    types
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| "String".to_string())
                } else {
                    "String".to_string()
                };
                if items == Some(&Json::Bool(false)) {
                    push_unique(
                        annotations,
                        format!(
                            "the array property `{slot_name}` forbids additional items, which has no LML equivalent"
                        ),
                    );
                }
                if let Some(first) = positions.first() {
                    self.apply_item_constraints(
                        &mut slot,
                        slot_name,
                        first,
                        &current_doc,
                        annotations,
                    )?;
                }
            } else if let Some(items_schema) = items {
                if items_schema == &Json::Bool(false) {
                    push_unique(
                        annotations,
                        format!("the array property `{slot_name}` admits no items"),
                    );
                } else if items_schema == &Json::Bool(true) {
                    push_unique(
                        annotations,
                        format!(
                            "the array property `{slot_name}` admits any item; the item type is `String`"
                        ),
                    );
                } else {
                    let item = self.property_slot(
                        parent,
                        slot_name,
                        items_schema,
                        false,
                        &current_doc,
                        annotations,
                    )?;
                    copy_slot_constraints(&mut slot, &item);
                }
            } else {
                push_unique(
                    annotations,
                    format!("the array property `{slot_name}` declares no `items`"),
                );
            }
        } else {
            let mut union_handled = false;
            if resolved.get("oneOf").is_some() || resolved.get("anyOf").is_some() {
                union_handled = self.apply_json_union(
                    parent,
                    &mut slot,
                    slot_name,
                    &resolved,
                    &current_doc,
                    annotations,
                )?;
            }
            if !union_handled {
                let non_null: Vec<String> = kinds
                    .iter()
                    .filter(|kind| kind.as_str() != "null")
                    .cloned()
                    .collect();
                if non_null.len() > 1 {
                    push_unique(
                        annotations,
                        format!(
                            "the property `{slot_name}` declares multiple types ({}), which has no LML equivalent",
                            non_null.join(", ")
                        ),
                    );
                }
                let kind = non_null
                    .first()
                    .map(String::as_str)
                    .unwrap_or_else(|| json_const_or_enum_kind(&resolved).unwrap_or("string"));
                slot.type_name = json_kind_to_type_name(kind);
            }
        }
        self.apply_slot_constraints(&mut slot, slot_name, &resolved, annotations);
        Ok(slot)
    }

    fn apply_item_constraints(
        &mut self,
        slot: &mut DerivedSlot,
        slot_name: &str,
        item_schema: &Json,
        doc_id: &str,
        annotations: &mut Vec<String>,
    ) -> Result<(), Vec<Diagnostic>> {
        let item = self.property_slot("", slot_name, item_schema, false, doc_id, annotations)?;
        copy_slot_constraints(slot, &item);
        Ok(())
    }

    /// Apply the union of `oneOf` or `anyOf` alternatives to a property slot:
    /// scalar alternatives of one type adopt that type, object alternatives
    /// derive variant classes, and the alternatives are recorded as an
    /// annotation (the record has no LML equivalent).
    fn apply_json_union(
        &mut self,
        parent: &str,
        slot: &mut DerivedSlot,
        slot_name: &str,
        schema: &Json,
        doc_id: &str,
        annotations: &mut Vec<String>,
    ) -> Result<bool, Vec<Diagnostic>> {
        for keyword in ["oneOf", "anyOf"] {
            let Some(branches) = schema.get(keyword).and_then(Json::as_array) else {
                continue;
            };
            if branches.is_empty() {
                continue;
            }
            if branches.len() == 1 {
                let resolved = self.resolve_ref_chain(doc_id, &branches[0])?;
                if is_json_object_like(&resolved.schema) {
                    let name = match resolved.key.as_deref() {
                        Some(key) => {
                            self.schedule_class(key, &resolved.schema, None, &resolved.doc_id)
                        }
                        None => {
                            let nested = format!("{parent}_{}", sanitize_name(slot_name, "Value"));
                            let nested = self.unique_class_name(&nested);
                            self.schedule_class(
                                &format!("inline:{nested}"),
                                &resolved.schema,
                                Some(&nested),
                                &resolved.doc_id,
                            )
                        }
                    };
                    slot.type_name = name;
                } else {
                    let kinds = json_type_kinds(&resolved.schema);
                    if let Some(kind) = kinds
                        .iter()
                        .find(|kind| kind.as_str() != "null")
                        .map(String::as_str)
                    {
                        slot.type_name = json_kind_to_type_name(kind);
                    }
                }
                self.apply_slot_constraints(slot, slot_name, &resolved.schema, annotations);
                return Ok(true);
            }
            let mut labels = Vec::new();
            let mut scalar_types = Vec::new();
            let mut all_scalar = true;
            let mut first_class: Option<String> = None;
            let mut union_values: Vec<String> = Vec::new();
            let mut all_string_values = true;
            for (index, branch) in branches.iter().enumerate() {
                let resolved = self.resolve_ref_chain(doc_id, branch)?;
                if is_json_object_like(&resolved.schema) {
                    let name = match resolved.key.as_deref() {
                        Some(key) => {
                            self.schedule_class(key, &resolved.schema, None, &resolved.doc_id)
                        }
                        None => {
                            let nested = format!(
                                "{parent}_{}_{}",
                                sanitize_name(slot_name, "Value"),
                                index + 1
                            );
                            let nested = self.unique_class_name(&nested);
                            self.schedule_class(
                                &format!("inline:{nested}"),
                                &resolved.schema,
                                Some(&nested),
                                &resolved.doc_id,
                            )
                        }
                    };
                    if first_class.is_none() {
                        first_class = Some(name.clone());
                    }
                    labels.push(name);
                    all_scalar = false;
                } else {
                    let label = json_type_label(&resolved.schema);
                    let kinds = json_type_kinds(&resolved.schema);
                    let kind = kinds
                        .iter()
                        .find(|kind| kind.as_str() != "null")
                        .map(String::as_str)
                        .or_else(|| json_const_or_enum_kind(&resolved.schema))
                        .unwrap_or("string");
                    scalar_types.push(kind.to_string());
                    if let Some(values) = json_branch_string_values(&resolved.schema) {
                        union_values.extend(values);
                    } else {
                        all_string_values = false;
                    }
                    labels.push(label);
                }
            }
            if all_scalar {
                let unique: BTreeSet<&String> = scalar_types.iter().collect();
                if unique.len() == 1 {
                    slot.type_name = json_kind_to_type_name(&scalar_types[0]);
                    if all_string_values && !union_values.is_empty() {
                        let mut values = Vec::new();
                        for value in union_values {
                            if !values.contains(&value) {
                                values.push(value);
                            }
                        }
                        slot.values = values;
                    }
                } else {
                    slot.type_name = "String".to_string();
                }
                push_unique(
                    annotations,
                    format!(
                        "the property `{slot_name}` declares `{keyword}` alternatives ({}), which has no LML equivalent",
                        labels.join(", ")
                    ),
                );
            } else {
                if let Some(name) = first_class {
                    slot.type_name = name;
                }
                push_unique(
                    annotations,
                    format!(
                        "the property `{slot_name}` declares `{keyword}` alternatives ({}), which has no LML equivalent; the slot is typed `{}`",
                        labels.join(", "),
                        slot.type_name
                    ),
                );
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn apply_slot_constraints(
        &self,
        slot: &mut DerivedSlot,
        slot_name: &str,
        schema: &Json,
        annotations: &mut Vec<String>,
    ) {
        if let Some(pattern) = schema.get("pattern").and_then(Json::as_str) {
            if slot.type_name == "String" {
                slot.pattern = Some(pattern.to_string());
            } else {
                push_unique(
                    annotations,
                    format!(
                        "the pattern of the property `{slot_name}` is ignored: the property is not a string"
                    ),
                );
            }
        }
        if let Some(enumeration) = schema.get("enum").and_then(Json::as_array) {
            let mut values = Vec::new();
            let mut all_strings = true;
            for item in enumeration {
                if let Some(value) = item.as_str() {
                    values.push(value.to_string());
                } else {
                    all_strings = false;
                }
            }
            if all_strings {
                if slot.values.is_empty() {
                    slot.values = values;
                }
            } else {
                push_unique(
                    annotations,
                    format!(
                        "the enum of the property `{slot_name}` has non-string values, which have no LML equivalent"
                    ),
                );
            }
        }
        if let Some(constant) = schema.get("const") {
            match json_scalar_value(constant) {
                Some(value) => {
                    slot.const_value = Some(value);
                    if let Some(kind) = json_const_or_enum_kind(schema) {
                        slot.type_name = json_kind_to_type_name(kind);
                    }
                }
                None => push_unique(
                    annotations,
                    format!(
                        "the const of the property `{slot_name}` is not a scalar and has no LML equivalent"
                    ),
                ),
            }
        } else if let Some(default) = schema.get("default").and_then(json_scalar_value) {
            slot.default = Some(default);
        } else if schema.get("default").is_some() {
            push_unique(
                annotations,
                format!(
                    "the default of the property `{slot_name}` is not a scalar and has no LML equivalent"
                ),
            );
        }
        let bounds = json_slot_bounds(schema);
        merge_bounds(&mut slot.bounds, &bounds);
        if let Some(description) = schema.get("description").and_then(Json::as_str) {
            if slot.description.is_none() {
                slot.description = Some(description.to_string());
            }
        }
        if schema.get("if").is_some()
            || schema.get("then").is_some()
            || schema.get("else").is_some()
        {
            push_unique(
                annotations,
                format!(
                    "the property `{slot_name}` declares a conditional `if`/`then`/`else`, which has no LML equivalent"
                ),
            );
        }
        let not_schema = schema.get("not");
        let not_handled = apply_json_not(slot, slot_name, not_schema, annotations);
        for keyword in json_unsupported_keywords(schema) {
            if keyword == "not" && not_handled {
                continue;
            }
            push_unique(
                annotations,
                format!("the property `{slot_name}` uses `{keyword}`, which has no LML equivalent"),
            );
        }
    }

    fn resolve_ref_chain(
        &mut self,
        doc_id: &str,
        schema: &Json,
    ) -> Result<RefResolution, Vec<Diagnostic>> {
        let mut current_doc = doc_id.to_string();
        let mut current = schema.clone();
        let mut last_key = None;
        let mut seen = BTreeSet::new();
        while let Some((reference, keyword)) = current
            .get("$ref")
            .and_then(Json::as_str)
            .map(|reference| (reference.to_string(), "$ref"))
            .or_else(|| {
                current
                    .get("$dynamicRef")
                    .and_then(Json::as_str)
                    .map(|reference| (reference.to_string(), "$dynamicRef"))
            })
            .or_else(|| {
                current
                    .get("$recursiveRef")
                    .and_then(Json::as_str)
                    .map(|reference| (reference.to_string(), "$recursiveRef"))
            })
        {
            let siblings = current.as_object().cloned().unwrap_or_default();
            let (next_doc, key, target) = self.resolve_ref(&current_doc, &reference)?;
            let cycle_key = format!("{keyword}:{key}");
            if !seen.insert(cycle_key) {
                return Err(vec![schema_diagnostic(
                    &self.location,
                    format!("the schema reference `{reference}` is cyclic"),
                )]);
            }
            let mut merged = target;
            merge_json_siblings(&mut merged, &siblings);
            current_doc = next_doc;
            current = merged;
            last_key = Some(key);
        }
        Ok(RefResolution {
            schema: current,
            doc_id: current_doc,
            key: last_key,
        })
    }

    fn resolve_ref(
        &mut self,
        current_doc: &str,
        reference: &str,
    ) -> Result<(String, String, Json), Vec<Diagnostic>> {
        let (file, fragment) = match reference.split_once('#') {
            Some((file, fragment)) => (file, Some(fragment)),
            None => (reference, None),
        };
        let doc_id = if file.is_empty() {
            current_doc.to_string()
        } else {
            if file.starts_with("http://") || file.starts_with("https://") {
                return Err(vec![schema_diagnostic(
                    &self.location,
                    format!(
                        "the external schema reference `{reference}` is not a local schema file"
                    ),
                )]);
            }
            let base = self.docs.get(current_doc).and_then(|doc| doc.base.clone());
            let resolved = crate::vfs::resolve_path(base.as_deref(), file);
            self.load_external_doc(&resolved)?
        };
        let fragment = fragment.unwrap_or("");
        let root_anchor = !fragment.is_empty()
            && !fragment.starts_with('/')
            && self.docs.get(&doc_id).is_some_and(|doc| {
                ["$anchor", "$dynamicAnchor"].iter().any(|keyword| {
                    doc.schema.get(*keyword).and_then(Json::as_str) == Some(fragment)
                })
            });
        let canonical = if fragment.is_empty() || root_anchor {
            format!("{doc_id}#")
        } else if let Some(name) = fragment
            .strip_prefix("/$defs/")
            .or_else(|| fragment.strip_prefix("/definitions/"))
            .filter(|name| !name.contains('/'))
        {
            format!("{doc_id}#def:{name}")
        } else if !fragment.starts_with('/') {
            format!("{doc_id}#anchor:{fragment}")
        } else {
            format!("{doc_id}#{fragment}")
        };
        let target = {
            let doc = self.docs.get(&doc_id).ok_or_else(|| {
                vec![schema_diagnostic(
                    &self.location,
                    format!("the schema reference `{reference}` resolves to no loaded schema"),
                )]
            })?;
            if fragment.is_empty() {
                doc.schema.clone()
            } else if let Some(name) = fragment
                .strip_prefix("/$defs/")
                .or_else(|| fragment.strip_prefix("/definitions/"))
                .filter(|name| !name.contains('/'))
            {
                doc.defs.get(name).cloned().ok_or_else(|| {
                    vec![schema_diagnostic(
                        &self.location,
                        format!("the schema reference `{reference}` resolves to no definition"),
                    )]
                })?
            } else if !fragment.starts_with('/') {
                json_anchor(&doc.schema, fragment).ok_or_else(|| {
                    vec![schema_diagnostic(
                        &self.location,
                        format!(
                            "the schema reference `{reference}` resolves to no anchor `{fragment}`"
                        ),
                    )]
                })?
            } else {
                json_pointer(&doc.schema, fragment).ok_or_else(|| {
                    vec![schema_diagnostic(
                        &self.location,
                        format!("the schema reference `{reference}` resolves to no definition"),
                    )]
                })?
            }
        };
        Ok((doc_id, canonical, target))
    }

    fn load_external_doc(&mut self, path: &Path) -> Result<String, Vec<Diagnostic>> {
        let id = path.to_string_lossy().into_owned();
        if self.docs.contains_key(&id) {
            return Ok(id);
        }
        let text = crate::vfs::read_text(path).ok_or_else(|| {
            vec![schema_diagnostic(
                &self.location,
                format!("the referenced schema `{id}` cannot be read"),
            )]
        })?;
        let root: Json = serde_json::from_str(&text).map_err(|error| {
            vec![schema_diagnostic(
                &self.location,
                format!("the referenced schema `{id}` does not load: {error}"),
            )]
        })?;
        if !root.is_object() {
            return Err(vec![schema_diagnostic(
                &self.location,
                format!("the referenced schema `{id}` root is not an object"),
            )]);
        }
        if !self.dependencies.contains(&path.to_path_buf()) {
            self.dependencies.push(path.to_path_buf());
        }
        let base = path.parent().map(Path::to_path_buf);
        let defs = json_defs(&root);
        self.docs.insert(
            id.clone(),
            JsonDoc {
                base,
                schema: root,
                defs,
            },
        );
        Ok(id)
    }
}

fn push_unique(annotations: &mut Vec<String>, annotation: String) {
    if !annotations.contains(&annotation) {
        annotations.push(annotation);
    }
}

fn push_or_merge_slot(slots: &mut Vec<DerivedSlot>, slot: DerivedSlot) {
    if let Some(existing) = slots.iter_mut().find(|existing| existing.name == slot.name) {
        existing.required |= slot.required;
        return;
    }
    slots.push(slot);
}

fn copy_slot_constraints(target: &mut DerivedSlot, source: &DerivedSlot) {
    target.type_name = source.type_name.clone();
    if source.pattern.is_some() {
        target.pattern = source.pattern.clone();
    }
    if !source.values.is_empty() {
        target.values = source.values.clone();
    }
    if source.const_value.is_some() {
        target.const_value = source.const_value.clone();
    }
    merge_bounds(&mut target.bounds, &source.bounds);
    if target.description.is_none() {
        target.description = source.description.clone();
    }
}

fn merge_bounds(target: &mut SlotBounds, source: &SlotBounds) {
    if target.minimum.is_none() {
        target.minimum = source.minimum;
    }
    if target.maximum.is_none() {
        target.maximum = source.maximum;
    }
    if target.exclusive_minimum.is_none() {
        target.exclusive_minimum = source.exclusive_minimum;
    }
    if target.exclusive_maximum.is_none() {
        target.exclusive_maximum = source.exclusive_maximum;
    }
    if target.multiple_of.is_none() {
        target.multiple_of = source.multiple_of;
    }
    if target.min_length.is_none() {
        target.min_length = source.min_length;
    }
    if target.max_length.is_none() {
        target.max_length = source.max_length;
    }
    if target.min_items.is_none() {
        target.min_items = source.min_items;
    }
    if target.max_items.is_none() {
        target.max_items = source.max_items;
    }
    target.unique_items |= source.unique_items;
}

fn json_slot_bounds(schema: &Json) -> SlotBounds {
    let mut bounds = SlotBounds::default();
    if let Some(minimum) = schema.get("minimum").and_then(Json::as_f64) {
        bounds.minimum = Some(minimum);
        if schema.get("exclusiveMinimum") == Some(&Json::Bool(true)) {
            bounds.minimum = None;
            bounds.exclusive_minimum = Some(minimum);
        }
    }
    if let Some(maximum) = schema.get("maximum").and_then(Json::as_f64) {
        bounds.maximum = Some(maximum);
        if schema.get("exclusiveMaximum") == Some(&Json::Bool(true)) {
            bounds.maximum = None;
            bounds.exclusive_maximum = Some(maximum);
        }
    }
    if let Some(value) = schema.get("exclusiveMinimum").and_then(Json::as_f64) {
        bounds.exclusive_minimum = Some(value);
    }
    if let Some(value) = schema.get("exclusiveMaximum").and_then(Json::as_f64) {
        bounds.exclusive_maximum = Some(value);
    }
    if let Some(value) = schema.get("multipleOf").and_then(Json::as_f64) {
        bounds.multiple_of = Some(value);
    }
    if let Some(value) = schema.get("minLength").and_then(Json::as_u64) {
        bounds.min_length = Some(value);
    }
    if let Some(value) = schema.get("maxLength").and_then(Json::as_u64) {
        bounds.max_length = Some(value);
    }
    if let Some(value) = schema.get("minItems").and_then(Json::as_u64) {
        bounds.min_items = Some(value);
    }
    if let Some(value) = schema.get("maxItems").and_then(Json::as_u64) {
        bounds.max_items = Some(value);
    }
    if schema.get("uniqueItems") == Some(&Json::Bool(true)) {
        bounds.unique_items = true;
    }
    bounds
}

fn merge_json_siblings(target: &mut Json, original: &serde_json::Map<String, Json>) {
    let Some(target_object) = target.as_object_mut() else {
        return;
    };
    for (key, value) in original {
        if matches!(key.as_str(), "$ref" | "$dynamicRef" | "$recursiveRef") {
            continue;
        }
        match key.as_str() {
            "properties" => {
                if let (Some(existing), Some(added)) = (
                    target_object
                        .get_mut("properties")
                        .and_then(Json::as_object_mut),
                    value.as_object(),
                ) {
                    for (name, schema) in added {
                        existing.insert(name.clone(), schema.clone());
                    }
                } else if !target_object.contains_key("properties") {
                    target_object.insert(key.clone(), value.clone());
                }
            }
            "required" => {
                if let (Some(existing), Some(added)) = (
                    target_object
                        .get_mut("required")
                        .and_then(Json::as_array_mut),
                    value.as_array(),
                ) {
                    for name in added {
                        if !existing.contains(name) {
                            existing.push(name.clone());
                        }
                    }
                } else if !target_object.contains_key("required") {
                    target_object.insert(key.clone(), value.clone());
                }
            }
            _ => {
                target_object
                    .entry(key.clone())
                    .or_insert_with(|| value.clone());
            }
        }
    }
}

fn json_type_kinds(schema: &Json) -> Vec<String> {
    match schema.get("type") {
        Some(Json::String(kind)) => vec![kind.clone()],
        Some(Json::Array(items)) => items
            .iter()
            .filter_map(Json::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn json_const_or_enum_kind(schema: &Json) -> Option<&'static str> {
    if let Some(constant) = schema.get("const") {
        return match constant {
            Json::String(_) => Some("string"),
            Json::Number(number) if number.is_i64() || number.is_u64() => Some("integer"),
            Json::Number(_) => Some("number"),
            Json::Bool(_) => Some("boolean"),
            _ => None,
        };
    }
    if let Some(items) = schema.get("enum").and_then(Json::as_array) {
        if !items.is_empty() {
            let mut kinds = BTreeSet::new();
            for item in items {
                let kind = match item {
                    Json::String(_) => "string",
                    Json::Number(number) if number.is_i64() || number.is_u64() => "integer",
                    Json::Number(_) => "number",
                    Json::Bool(_) => "boolean",
                    _ => return None,
                };
                kinds.insert(kind);
            }
            if kinds.len() == 1 {
                return kinds.into_iter().next();
            }
        }
    }
    None
}

fn json_branch_string_values(schema: &Json) -> Option<Vec<String>> {
    if let Some(value) = schema.get("const").and_then(Json::as_str) {
        return Some(vec![value.to_string()]);
    }
    if let Some(items) = schema.get("enum").and_then(Json::as_array) {
        let mut values = Vec::new();
        for item in items {
            values.push(item.as_str()?.to_string());
        }
        return Some(values);
    }
    None
}

fn json_type_label(schema: &Json) -> String {
    let kinds = json_type_kinds(schema);
    let non_null: Vec<&str> = kinds
        .iter()
        .map(String::as_str)
        .filter(|kind| *kind != "null")
        .collect();
    if !non_null.is_empty() {
        return non_null.join(" | ");
    }
    if let Some(kind) = json_const_or_enum_kind(schema) {
        return kind.to_string();
    }
    if is_json_object_like(schema) {
        return "object".to_string();
    }
    if schema.get("items").is_some() || schema.get("prefixItems").is_some() {
        return "array".to_string();
    }
    "any".to_string()
}

fn json_label_to_type(label: &str) -> String {
    if label.contains('|') || label == "any" {
        return "String".to_string();
    }
    json_kind_to_type_name(label)
}

fn json_kind_to_type_name(kind: &str) -> String {
    match kind {
        "integer" => "Integer".to_string(),
        "number" => "Number".to_string(),
        "boolean" => "Boolean".to_string(),
        "object" | "array" => "String".to_string(),
        _ => "String".to_string(),
    }
}

fn json_pointer(root: &Json, pointer: &str) -> Option<Json> {
    let mut current = root;
    for segment in pointer.trim_start_matches('/').split('/') {
        if segment.is_empty() {
            continue;
        }
        let segment = segment.replace("~1", "/").replace("~0", "~");
        current = match current {
            Json::Object(map) => map.get(&segment)?,
            Json::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current.clone())
}

/// The schema carrying the `$anchor` or `$dynamicAnchor` named `name` in
/// `root`, in document order.
fn json_anchor(root: &Json, name: &str) -> Option<Json> {
    match root {
        Json::Object(map) => {
            for keyword in ["$anchor", "$dynamicAnchor"] {
                if map.get(keyword).and_then(Json::as_str) == Some(name) {
                    return Some(root.clone());
                }
            }
            for value in map.values() {
                if let Some(found) = json_anchor(value, name) {
                    return Some(found);
                }
            }
            None
        }
        Json::Array(items) => items.iter().find_map(|item| json_anchor(item, name)),
        _ => None,
    }
}

/// Whether a derived object class is closed: its source schema forbids
/// properties beyond the declared ones through `additionalProperties: false`
/// or `unevaluatedProperties: false`, directly or in an `allOf` branch.
fn json_closed(schema: &Json) -> bool {
    let direct = matches!(schema.get("additionalProperties"), Some(Json::Bool(false)))
        || matches!(schema.get("unevaluatedProperties"), Some(Json::Bool(false)));
    if direct {
        return true;
    }
    schema
        .get("allOf")
        .and_then(Json::as_array)
        .is_some_and(|branches| branches.iter().any(json_closed))
}

fn json_scalar_value(value: &Json) -> Option<Value> {
    match value {
        Json::String(text) => Some(Value::Text(text.clone())),
        Json::Number(number) => Some(Value::Number(number.as_f64()?)),
        Json::Bool(flag) => Some(Value::Boolean(*flag)),
        _ => None,
    }
}

fn json_unsupported_keywords(schema: &Json) -> Vec<&'static str> {
    const UNSUPPORTED: &[&str] = &[
        "not",
        "patternProperties",
        "propertyNames",
        "dependentRequired",
        "dependentSchemas",
        "unevaluatedItems",
        "contains",
        "minProperties",
        "maxProperties",
        "format",
        "contentEncoding",
        "contentMediaType",
        "contentSchema",
        "minContains",
        "maxContains",
    ];
    let mut keywords: Vec<&'static str> = UNSUPPORTED
        .iter()
        .copied()
        .filter(|keyword| schema.get(*keyword).is_some())
        .collect();
    // `unevaluatedProperties: false` closes the derived class and is enforced
    // (`json_closed`); any other value has no LML equivalent.
    if schema
        .get("unevaluatedProperties")
        .is_some_and(|value| value != &Json::Bool(false))
    {
        keywords.push("unevaluatedProperties");
    }
    keywords
}

fn json_unsupported_annotations(schema: &Json) -> Vec<String> {
    let mut annotations = Vec::new();
    if let Some(object) = schema.as_object() {
        if object.get("additionalProperties") == Some(&Json::Bool(false)) {
            annotations.push("`additionalProperties: false` has no LML equivalent".to_string());
        } else if object
            .get("additionalProperties")
            .is_some_and(|value| value.is_object())
        {
            annotations
                .push("`additionalProperties` as a schema has no LML equivalent".to_string());
        }
        if object.get("unevaluatedProperties") == Some(&Json::Bool(false)) {
            annotations.push(
                "`unevaluatedProperties: false` closes the derived class and is enforced"
                    .to_string(),
            );
        }
        for keyword in json_unsupported_keywords(schema) {
            annotations.push(format!("the keyword `{keyword}` has no LML equivalent"));
        }
    }
    annotations
}

/// Enforce the simple `not` constraints LML can express: the exclusion of
/// values a slot's enum admits (`not: {const: …}` or `not: {enum: […]}`).
/// Returns whether the `not` was enforced; otherwise the caller records the
/// construct as an annotation.
fn apply_json_not(
    slot: &mut DerivedSlot,
    slot_name: &str,
    not_schema: Option<&Json>,
    annotations: &mut Vec<String>,
) -> bool {
    let Some(not_schema) = not_schema else {
        return false;
    };
    let excluded: Vec<String> =
        if let Some(constant) = not_schema.get("const").and_then(Json::as_str) {
            vec![constant.to_string()]
        } else if let Some(values) = not_schema.get("enum").and_then(Json::as_array) {
            let mut excluded = Vec::new();
            for value in values {
                match value.as_str() {
                    Some(text) => excluded.push(text.to_string()),
                    None => return false,
                }
            }
            excluded
        } else {
            return false;
        };
    if slot.values.is_empty() {
        return false;
    }
    let removed: Vec<String> = slot
        .values
        .iter()
        .filter(|value| excluded.contains(value))
        .cloned()
        .collect();
    if removed.is_empty() {
        push_unique(
            annotations,
            format!(
                "the `not` of the property `{slot_name}` excludes no value of its enum and has no LML equivalent"
            ),
        );
        return false;
    }
    slot.values.retain(|value| !excluded.contains(value));
    push_unique(
        annotations,
        format!(
            "the property `{slot_name}` excludes {} through `not`",
            removed
                .iter()
                .map(|value| format!("`{value}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    true
}

fn json_class_hint(key: &str, schema: &Json) -> String {
    if let Some((_, fragment)) = key.split_once('#') {
        if let Some(name) = fragment.strip_prefix("def:") {
            return sanitize_name(name, "Model");
        }
        if let Some(name) = fragment.rsplit('/').next().filter(|name| !name.is_empty()) {
            if name != "$defs" && name != "definitions" {
                return sanitize_name(name, "Model");
            }
        }
        if fragment.is_empty() || fragment == "$defs" || fragment == "definitions" {
            if let Some(title) = schema.get("title").and_then(Json::as_str) {
                let name = sanitize_name(title, "");
                if !name.is_empty() && name != "Model" {
                    return name;
                }
            }
        }
    }
    sanitize_name("Model", "Model")
}

fn json_root_class_name(
    module: &str,
    location: &str,
    object: &serde_json::Map<String, Json>,
) -> String {
    if let Some(title) = object.get("title").and_then(Json::as_str) {
        let trimmed = title.trim();
        let segment = trimmed
            .strip_prefix(&format!("{module}."))
            .unwrap_or(trimmed)
            .rsplit('.')
            .next()
            .unwrap_or(trimmed);
        let name = sanitize_name(segment, "");
        if !name.is_empty() && name != "Model" {
            return name;
        }
    }
    let stem = std::path::Path::new(location)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Document");
    let stem = stem.trim_end_matches(".schema");
    sanitize_name(stem, "Document")
}

/// Sanitize a name into a LML identifier-ish name, keeping case and hyphens.
fn sanitize_name(name: &str, fallback: &str) -> String {
    let mut out = String::new();
    for character in name.trim().chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            out.push(character);
        } else if character == '.' || character == '-' || character.is_whitespace() {
            out.push('_');
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        fallback.to_string()
    } else if out
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
    {
        format!("_{out}")
    } else {
        out.to_string()
    }
}

fn sanitize_slot_name(name: &str) -> String {
    let mut out = String::new();
    for character in name.trim().chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
            out.push(character);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "value".to_string()
    } else if out
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
    {
        format!("_{out}")
    } else {
        out
    }
}

// ---------------------------------------------------------------------------
// XML Schema
// ---------------------------------------------------------------------------

/// The declarations of an XML Schema document and every schema it includes or
/// imports, merged by local name.
#[derive(Debug, Clone, Default)]
struct XsdRegistry {
    uri: Option<String>,
    simple_types: BTreeMap<String, Element>,
    complex_types: Vec<(String, Element)>,
    groups: BTreeMap<String, Element>,
    attribute_groups: BTreeMap<String, Element>,
    top_elements: BTreeMap<String, Element>,
    element_order: Vec<String>,
    top_attributes: BTreeMap<String, Element>,
    substitutions: BTreeMap<String, Vec<String>>,
    schema_annotations: Vec<String>,
}

/// Derive a model from an XML Schema document.
fn derive_xsd(
    _module: &str,
    location: &str,
    text: &str,
    path: Option<&Path>,
    dependencies: &mut Vec<PathBuf>,
) -> Result<DerivedModel, Vec<Diagnostic>> {
    let root_key = xsd_visited_key(path, location);
    let mut visited = BTreeSet::new();
    visited.insert(root_key);
    let base = path
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| {
            Path::new(location)
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(Path::to_path_buf)
        });
    let mut registry = XsdRegistry::default();
    load_xsd_into(
        &mut registry,
        location,
        text,
        base,
        &mut visited,
        dependencies,
    )?;
    if registry.complex_types.is_empty() && registry.top_elements.is_empty() {
        return Err(vec![schema_diagnostic(
            location,
            "the XML schema declares no type to derive a class from".to_string(),
        )]);
    }
    let mut deriver = XsdDeriver {
        registry: &registry,
        class_names: BTreeMap::new(),
        element_class_names: BTreeMap::new(),
        derived_names: BTreeSet::new(),
        extra_classes: Vec::new(),
        model: DerivedModel {
            uri: registry.uri.clone(),
            classes: Vec::new(),
            enums: Vec::new(),
        },
    };
    for (name, _) in &registry.complex_types {
        deriver
            .class_names
            .insert(name.clone(), sanitize_name(name, "Model"));
    }
    let complex_types = registry.complex_types.clone();
    for (name, element) in &complex_types {
        let class_name = deriver
            .class_names
            .get(name)
            .cloned()
            .unwrap_or_else(|| sanitize_name(name, "Model"));
        let class = deriver.derive_complex_type(&class_name, element);
        deriver.push_class(class);
    }
    let element_order = registry.element_order.clone();
    for name in &element_order {
        let Some(element) = registry.top_elements.get(name).cloned() else {
            continue;
        };
        let class_name = sanitize_name(name, "Model");
        deriver
            .element_class_names
            .insert(name.clone(), class_name.clone());
        let class = deriver.derive_top_element(&class_name, name, &element);
        deriver.push_class(class);
    }
    let mut classes = deriver.model.classes;
    classes.extend(deriver.extra_classes);
    apply_substitution_groups(&registry, &mut classes, &deriver.element_class_names);
    for annotation in &registry.schema_annotations {
        if let Some(first) = classes.first_mut() {
            push_unique(&mut first.annotations, annotation.clone());
        }
    }
    Ok(DerivedModel {
        uri: registry.uri.clone(),
        classes,
        enums: Vec::new(),
    })
}

fn xsd_visited_key(path: Option<&Path>, location: &str) -> PathBuf {
    match path {
        Some(path) => std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
        None => PathBuf::from(location),
    }
}

fn load_xsd_into(
    registry: &mut XsdRegistry,
    location: &str,
    text: &str,
    base: Option<PathBuf>,
    visited: &mut BTreeSet<PathBuf>,
    dependencies: &mut Vec<PathBuf>,
) -> Result<(), Vec<Diagnostic>> {
    let root = crate::data::xml::parse(text).map_err(|error| {
        vec![schema_diagnostic(
            location,
            format!("the XML schema does not load: {error}"),
        )]
    })?;
    if root.local_name() != "schema" {
        return Err(vec![schema_diagnostic(
            location,
            "the schema root is not an XML Schema element".to_string(),
        )]);
    }
    if registry.uri.is_none() {
        registry.uri = root.attribute("targetNamespace").map(str::to_string);
    }
    for child in &root.children {
        match child.local_name() {
            "simpleType" => {
                if let Some(name) = child.attribute("name") {
                    registry
                        .simple_types
                        .entry(name.to_string())
                        .or_insert_with(|| child.clone());
                }
            }
            "complexType" => {
                if let Some(name) = child.attribute("name") {
                    if !registry
                        .complex_types
                        .iter()
                        .any(|(known, _)| known == name)
                    {
                        registry
                            .complex_types
                            .push((name.to_string(), child.clone()));
                    }
                }
            }
            "group" => {
                if let Some(name) = child.attribute("name") {
                    registry
                        .groups
                        .entry(name.to_string())
                        .or_insert_with(|| child.clone());
                }
            }
            "attributeGroup" => {
                if let Some(name) = child.attribute("name") {
                    registry
                        .attribute_groups
                        .entry(name.to_string())
                        .or_insert_with(|| child.clone());
                }
            }
            "element" => {
                if let Some(name) = child.attribute("name") {
                    if !registry.top_elements.contains_key(name) {
                        registry
                            .top_elements
                            .insert(name.to_string(), child.clone());
                        registry.element_order.push(name.to_string());
                    }
                    if let Some(head) = child.attribute("substitutionGroup") {
                        let head_local = crate::data::xml::local_name(head).to_string();
                        let members = registry.substitutions.entry(head_local).or_default();
                        if !members.iter().any(|member| member == name) {
                            members.push(name.to_string());
                        }
                    }
                }
            }
            "attribute" => {
                if let Some(name) = child.attribute("name") {
                    registry
                        .top_attributes
                        .entry(name.to_string())
                        .or_insert_with(|| child.clone());
                }
            }
            "include" | "import" => {
                let keyword = child.local_name();
                if let Some(schema_location) = child.attribute("schemaLocation") {
                    let resolved = crate::vfs::resolve_path(base.as_deref(), schema_location);
                    let key = std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone());
                    if !visited.insert(key) {
                        continue;
                    }
                    let Some(included_text) = crate::vfs::read_text(&resolved) else {
                        return Err(vec![schema_diagnostic(
                            location,
                            format!("the schema `{keyword}` of `{schema_location}` cannot be read"),
                        )]);
                    };
                    if !dependencies.contains(&resolved) {
                        dependencies.push(resolved.clone());
                    }
                    let child_base = resolved.parent().map(Path::to_path_buf);
                    load_xsd_into(
                        registry,
                        schema_location,
                        &included_text,
                        child_base,
                        visited,
                        dependencies,
                    )?;
                } else if keyword == "import" {
                    let namespace = child.attribute("namespace").unwrap_or("").to_string();
                    registry.schema_annotations.push(format!(
                        "the schema imports the namespace `{namespace}` with no `schemaLocation`, so its types are not derived"
                    ));
                } else {
                    registry
                        .schema_annotations
                        .push("the schema includes no `schemaLocation`".to_string());
                }
            }
            "redefine" | "override" => registry.schema_annotations.push(format!(
                "the schema declares `{}`, which has no LML equivalent",
                child.local_name()
            )),
            "annotation" => {}
            other => registry.schema_annotations.push(format!(
                "the schema-level construct `{other}` has no LML equivalent"
            )),
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
struct SimpleType {
    type_name: String,
    pattern: Option<String>,
    values: Vec<String>,
    description: Option<String>,
    collection: bool,
    bounds: SlotBounds,
    annotations: Vec<String>,
}

fn xsd_documentation(element: &Element) -> Option<String> {
    let annotation = element.child("annotation")?;
    let documentation = annotation.child("documentation")?;
    let text = documentation.text().trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn xsd_scalar_type(base: &str) -> String {
    let local = crate::data::xml::local_name(base);
    match local {
        "integer" | "int" | "long" | "short" | "byte" | "nonNegativeInteger"
        | "positiveInteger" | "negativeInteger" | "nonPositiveInteger" | "unsignedInt"
        | "unsignedLong" | "unsignedShort" | "unsignedByte" => "Integer".to_string(),
        "decimal" | "double" | "float" => "Number".to_string(),
        "boolean" => "Boolean".to_string(),
        _ => "String".to_string(),
    }
}

fn occurrence_min(element: &Element) -> u32 {
    element
        .attribute("minOccurs")
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(1)
}

fn occurrence_max(element: &Element) -> String {
    element
        .attribute("maxOccurs")
        .unwrap_or("1")
        .trim()
        .to_string()
}

#[derive(Debug, Clone, Copy)]
struct ContentCtx {
    required: bool,
    collection: bool,
}

impl Default for ContentCtx {
    fn default() -> Self {
        ContentCtx {
            required: true,
            collection: false,
        }
    }
}

struct XsdDeriver<'a> {
    registry: &'a XsdRegistry,
    class_names: BTreeMap<String, String>,
    element_class_names: BTreeMap<String, String>,
    derived_names: BTreeSet<String>,
    extra_classes: Vec<DerivedClass>,
    model: DerivedModel,
}

impl XsdDeriver<'_> {
    fn push_class(&mut self, class: DerivedClass) {
        if self.derived_names.insert(class_path(&class.name)) {
            self.model.classes.push(class);
        }
    }

    fn lookup_class_name(&self, name: &str) -> Option<String> {
        let local = crate::data::xml::local_name(name);
        self.class_names
            .get(name)
            .or_else(|| self.class_names.get(local))
            .or_else(|| self.element_class_names.get(name))
            .or_else(|| self.element_class_names.get(local))
            .cloned()
    }

    fn derive_top_element(
        &mut self,
        class_name: &str,
        name: &str,
        element: &Element,
    ) -> DerivedClass {
        let mut class = DerivedClass {
            name: class_name.to_string(),
            parent: None,
            description: xsd_documentation(element),
            annotations: Vec::new(),
            slots: Vec::new(),
            is_abstract: element.attribute("abstract") == Some("true"),
            closed: false,
        };
        if let Some(complex) = element.child("complexType") {
            let derived = self.derive_complex_type(class_name, complex);
            class.slots = derived.slots;
            class.parent = derived.parent;
            class.description = derived.description.or(class.description);
            class.annotations.extend(derived.annotations);
            class.is_abstract = class.is_abstract || derived.is_abstract;
        } else if let Some(type_name) = element.attribute("type") {
            if let Some(complex_class) = self.lookup_class_name(type_name) {
                class.parent = Some(complex_class);
            } else {
                let mut slot = DerivedSlot {
                    name: "value".to_string(),
                    type_name: "String".to_string(),
                    required: true,
                    description: xsd_documentation(element),
                    ..Default::default()
                };
                self.apply_simple_constraint(&mut slot, type_name, &mut class.annotations);
                if let Some(fixed) = element.attribute("fixed") {
                    slot.default = Some(Value::Text(fixed.to_string()));
                    class.annotations.push(format!(
                        "the element `{name}` declares a fixed value, carried as a default"
                    ));
                } else if let Some(default) = element.attribute("default") {
                    slot.default = Some(Value::Text(default.to_string()));
                }
                class.annotations.push(format!(
                    "the element `{name}` has simple content and became a `value` slot"
                ));
                class.slots.push(slot);
            }
        } else if let Some(simple) = element.child("simpleType") {
            let mut slot = DerivedSlot {
                name: "value".to_string(),
                type_name: "String".to_string(),
                required: true,
                description: xsd_documentation(element),
                ..Default::default()
            };
            self.apply_inline_simple_type(&mut slot, simple, &mut class.annotations);
            if let Some(fixed) = element.attribute("fixed") {
                slot.default = Some(Value::Text(fixed.to_string()));
                class.annotations.push(format!(
                    "the element `{name}` declares a fixed value, carried as a default"
                ));
            } else if let Some(default) = element.attribute("default") {
                slot.default = Some(Value::Text(default.to_string()));
            }
            class.annotations.push(format!(
                "the element `{name}` has simple content and became a `value` slot"
            ));
            class.slots.push(slot);
        } else {
            class.annotations.push(format!(
                "the element `{name}` declares no type and derives no slot"
            ));
        }
        class
    }

    fn derive_complex_type(&mut self, class_name: &str, complex: &Element) -> DerivedClass {
        let mut class = DerivedClass {
            name: class_name.to_string(),
            parent: None,
            description: xsd_documentation(complex),
            annotations: Vec::new(),
            slots: Vec::new(),
            is_abstract: complex.attribute("abstract") == Some("true"),
            closed: false,
        };
        if complex.attribute("mixed") == Some("true") {
            class
                .annotations
                .push("the content model is mixed, which has no LML equivalent".to_string());
        }
        self.derive_complex_children(&mut class, complex);
        class
    }

    fn derive_complex_children(&mut self, class: &mut DerivedClass, parent: &Element) {
        for child in &parent.children {
            match child.local_name() {
                "sequence" | "all" | "choice" | "element" | "group" => {
                    self.derive_content_node(class, child, ContentCtx::default(), 0);
                }
                "attribute" => {
                    let mut annotations = Vec::new();
                    if let Some(slot) = self.attribute_slot(child, &mut annotations, 0) {
                        class.slots.push(slot);
                    }
                    for annotation in annotations {
                        push_unique(&mut class.annotations, annotation);
                    }
                }
                "attributeGroup" => self.add_attribute_group(class, child, 0),
                "anyAttribute" => push_unique(
                    &mut class.annotations,
                    "the construct `anyAttribute` has no LML equivalent".to_string(),
                ),
                "complexContent" => self.derive_complex_content(class, child),
                "simpleContent" => self.derive_simple_content(class, child),
                "annotation" => {}
                "assert" | "any" => push_unique(
                    &mut class.annotations,
                    format!(
                        "the construct `{}` has no LML equivalent",
                        child.local_name()
                    ),
                ),
                _ => {}
            }
        }
    }

    fn derive_content_node(
        &mut self,
        class: &mut DerivedClass,
        node: &Element,
        ctx: ContentCtx,
        depth: usize,
    ) {
        if depth > 32 {
            push_unique(
                &mut class.annotations,
                "the content model nests past the depth bound".to_string(),
            );
            return;
        }
        match node.local_name() {
            "element" => {
                if let Some(slot) = self.element_slot(class, node, ctx, depth) {
                    class.slots.push(slot);
                }
            }
            "sequence" | "all" => {
                let child_ctx = ContentCtx {
                    required: ctx.required && occurrence_min(node) > 0,
                    collection: ctx.collection || occurrence_max(node) != "1",
                };
                for child in &node.children {
                    self.derive_content_node(class, child, child_ctx, depth + 1);
                }
            }
            "choice" => {
                push_unique(
                    &mut class.annotations,
                    "the content model `choice` has no LML equivalent; its elements are optional slots"
                        .to_string(),
                );
                let children: Vec<&Element> = node
                    .children
                    .iter()
                    .filter(|child| child.local_name() != "annotation")
                    .collect();
                if children.len() == 1 {
                    let only = children[0];
                    let only_ctx = ContentCtx {
                        required: ctx.required
                            && occurrence_min(node) > 0
                            && occurrence_min(only) > 0,
                        collection: ctx.collection
                            || occurrence_max(node) != "1"
                            || occurrence_max(only) != "1",
                    };
                    self.derive_content_node(class, only, only_ctx, depth + 1);
                } else {
                    let child_ctx = ContentCtx {
                        required: false,
                        collection: ctx.collection || occurrence_max(node) != "1",
                    };
                    for child in children {
                        self.derive_content_node(class, child, child_ctx, depth + 1);
                    }
                }
            }
            "group" => self.derive_group_ref(class, node, ctx, depth),
            "any" => push_unique(
                &mut class.annotations,
                "the wildcard `any` has no LML equivalent".to_string(),
            ),
            "annotation" => {}
            _ => {}
        }
    }

    fn derive_group_ref(
        &mut self,
        class: &mut DerivedClass,
        group_ref: &Element,
        ctx: ContentCtx,
        depth: usize,
    ) {
        let ref_name = group_ref.attribute("ref").unwrap_or("");
        let local = crate::data::xml::local_name(ref_name);
        let Some(group) = self
            .registry
            .groups
            .get(local)
            .or_else(|| self.registry.groups.get(ref_name))
            .cloned()
        else {
            push_unique(
                &mut class.annotations,
                format!("the group reference `{ref_name}` resolves to no group"),
            );
            return;
        };
        let child_ctx = ContentCtx {
            required: ctx.required && occurrence_min(group_ref) > 0,
            collection: ctx.collection || occurrence_max(group_ref) != "1",
        };
        for child in &group.children {
            self.derive_content_node(class, child, child_ctx, depth + 1);
        }
    }

    fn element_slot(
        &mut self,
        class: &mut DerivedClass,
        element: &Element,
        ctx: ContentCtx,
        _depth: usize,
    ) -> Option<DerivedSlot> {
        let name = element
            .attribute("name")
            .or_else(|| element.attribute("ref").map(crate::data::xml::local_name))?;
        let required = ctx.required && occurrence_min(element) > 0;
        let collection = ctx.collection || occurrence_max(element) != "1";
        let mut slot = DerivedSlot {
            name: sanitize_slot_name(name),
            type_name: "String".to_string(),
            required,
            collection,
            description: xsd_documentation(element),
            ..Default::default()
        };
        if slot.name != name {
            push_unique(
                &mut class.annotations,
                format!(
                    "the element `{name}` was renamed to `{}` for LML",
                    slot.name
                ),
            );
        }
        if let Some(fixed) = element.attribute("fixed") {
            slot.default = Some(Value::Text(fixed.to_string()));
            push_unique(
                &mut class.annotations,
                format!("the element `{name}` declares a fixed value, carried as a default"),
            );
        } else if let Some(default) = element.attribute("default") {
            slot.default = Some(Value::Text(default.to_string()));
        }
        if let Some(ref_name) = element.attribute("ref") {
            let local = crate::data::xml::local_name(ref_name);
            if let Some(class_name) = self
                .element_class_names
                .get(local)
                .or_else(|| self.element_class_names.get(ref_name))
                .cloned()
                .or_else(|| {
                    self.class_names
                        .get(local)
                        .or_else(|| self.class_names.get(ref_name))
                        .cloned()
                })
            {
                slot.type_name = class_name;
            } else {
                push_unique(
                    &mut class.annotations,
                    format!("the element reference `{ref_name}` names no derived class"),
                );
            }
            if let Some(members) = self.registry.substitutions.get(local) {
                if !members.is_empty() {
                    push_unique(
                        &mut class.annotations,
                        format!(
                            "the element reference `{local}` admits the substitution group members: {}",
                            members.join(", ")
                        ),
                    );
                }
            }
            return Some(slot);
        }
        if let Some(type_name) = element.attribute("type").map(str::to_string) {
            if let Some(complex) = self.lookup_class_name(&type_name) {
                slot.type_name = complex;
            } else {
                self.apply_simple_constraint(&mut slot, &type_name, &mut class.annotations);
            }
        } else if let Some(simple) = element.child("simpleType") {
            self.apply_inline_simple_type(&mut slot, simple, &mut class.annotations);
        } else if let Some(complex) = element.child("complexType") {
            let nested_name = format!("{}_{}", class.name, sanitize_name(name, "Value"));
            if self.derived_names.insert(class_path(&nested_name)) {
                let nested = self.derive_complex_type(&nested_name, complex);
                push_unique(
                    &mut class.annotations,
                    format!("the element `{name}` declares a nested type `{nested_name}`"),
                );
                self.extra_classes.push(nested);
            }
            slot.type_name = nested_name;
        } else {
            push_unique(
                &mut class.annotations,
                format!("the element `{name}` declares no type"),
            );
        }
        Some(slot)
    }

    fn attribute_slot(
        &self,
        attribute: &Element,
        annotations: &mut Vec<String>,
        depth: usize,
    ) -> Option<DerivedSlot> {
        if depth > 32 {
            annotations.push("the attribute declarations nest past the depth bound".to_string());
            return None;
        }
        if let Some(reference) = attribute.attribute("ref") {
            let local = crate::data::xml::local_name(reference);
            let Some(referenced) = self
                .registry
                .top_attributes
                .get(local)
                .or_else(|| self.registry.top_attributes.get(reference))
                .cloned()
            else {
                annotations.push(format!(
                    "the attribute reference `{reference}` resolves to no attribute"
                ));
                return None;
            };
            let mut slot = self.attribute_slot(&referenced, annotations, depth + 1)?;
            if attribute.attribute("use") == Some("required") {
                slot.required = true;
            }
            if let Some(default) = attribute.attribute("default") {
                slot.default = Some(Value::Text(default.to_string()));
            }
            if let Some(fixed) = attribute.attribute("fixed") {
                slot.default = Some(Value::Text(fixed.to_string()));
                annotations.push(format!(
                    "the attribute `{}` declares a fixed value, carried as a default",
                    slot.name
                ));
            }
            return Some(slot);
        }
        let name = attribute.attribute("name")?;
        let required = attribute.attribute("use") == Some("required");
        let mut slot = DerivedSlot {
            name: sanitize_slot_name(name),
            type_name: "String".to_string(),
            required,
            description: xsd_documentation(attribute),
            ..Default::default()
        };
        if slot.name != name {
            annotations.push(format!(
                "the attribute `{name}` was renamed to `{}` for LML",
                slot.name
            ));
        }
        if let Some(type_name) = attribute.attribute("type") {
            self.apply_simple_constraint(&mut slot, type_name, annotations);
        } else if let Some(simple) = attribute.child("simpleType") {
            self.apply_inline_simple_type(&mut slot, simple, annotations);
        }
        if let Some(default) = attribute.attribute("default") {
            slot.default = Some(Value::Text(default.to_string()));
        }
        if let Some(fixed) = attribute.attribute("fixed") {
            slot.default = Some(Value::Text(fixed.to_string()));
            annotations.push(format!(
                "the attribute `{name}` declares a fixed value, carried as a default"
            ));
        }
        Some(slot)
    }

    fn add_attribute_group(&mut self, class: &mut DerivedClass, group_ref: &Element, depth: usize) {
        if depth > 32 {
            push_unique(
                &mut class.annotations,
                "the attribute groups nest past the depth bound".to_string(),
            );
            return;
        }
        let ref_name = group_ref.attribute("ref").unwrap_or("");
        let local = crate::data::xml::local_name(ref_name);
        let Some(group) = self
            .registry
            .attribute_groups
            .get(local)
            .or_else(|| self.registry.attribute_groups.get(ref_name))
            .cloned()
        else {
            push_unique(
                &mut class.annotations,
                format!(
                    "the attribute group reference `{ref_name}` resolves to no attribute group"
                ),
            );
            return;
        };
        for child in &group.children {
            match child.local_name() {
                "attribute" => {
                    let mut annotations = Vec::new();
                    if let Some(slot) = self.attribute_slot(child, &mut annotations, depth + 1) {
                        class.slots.push(slot);
                    }
                    for annotation in annotations {
                        push_unique(&mut class.annotations, annotation);
                    }
                }
                "attributeGroup" => self.add_attribute_group(class, child, depth + 1),
                "anyAttribute" => push_unique(
                    &mut class.annotations,
                    "the construct `anyAttribute` has no LML equivalent".to_string(),
                ),
                _ => {}
            }
        }
    }

    fn derive_complex_content(&mut self, class: &mut DerivedClass, child: &Element) {
        if let Some(extension) = child.child("extension") {
            if let Some(base) = extension.attribute("base") {
                self.apply_content_base(class, base, "extension");
            } else {
                push_unique(
                    &mut class.annotations,
                    "the complex content extension names no base".to_string(),
                );
            }
            self.derive_complex_children(class, extension);
        } else if let Some(restriction) = child.child("restriction") {
            if let Some(base) = restriction.attribute("base") {
                self.apply_content_base(class, base, "restriction");
            } else {
                push_unique(
                    &mut class.annotations,
                    "the complex content restriction names no base".to_string(),
                );
            }
            push_unique(
                &mut class.annotations,
                "the content restriction has no LML equivalent; its children are derived as slots"
                    .to_string(),
            );
            self.derive_complex_children(class, restriction);
        } else {
            push_unique(
                &mut class.annotations,
                "the construct `complexContent` has no LML equivalent".to_string(),
            );
        }
    }

    fn apply_content_base(&self, class: &mut DerivedClass, base: &str, kind: &str) {
        if let Some(base_class) = self.lookup_class_name(base) {
            class.parent = Some(base_class);
        } else {
            push_unique(
                &mut class.annotations,
                format!("the complex content {kind} base `{base}` resolves to no derived class"),
            );
        }
    }

    fn derive_simple_content(&mut self, class: &mut DerivedClass, child: &Element) {
        let (body, kind) = if let Some(extension) = child.child("extension") {
            (extension, "extension")
        } else if let Some(restriction) = child.child("restriction") {
            (restriction, "restriction")
        } else {
            push_unique(
                &mut class.annotations,
                "the construct `simpleContent` has no LML equivalent".to_string(),
            );
            return;
        };
        if let Some(base) = body.attribute("base").map(str::to_string) {
            if let Some(base_class) = self.lookup_class_name(&base) {
                class.parent = Some(base_class.clone());
                push_unique(
                    &mut class.annotations,
                    format!("the simple content {kind} derives from `{base_class}`"),
                );
            } else {
                let mut slot = DerivedSlot {
                    name: "value".to_string(),
                    type_name: "String".to_string(),
                    required: false,
                    ..Default::default()
                };
                self.apply_simple_constraint(&mut slot, &base, &mut class.annotations);
                if !class.slots.iter().any(|existing| existing.name == "value") {
                    class.slots.push(slot);
                }
                push_unique(
                    &mut class.annotations,
                    "the simple content became a `value` slot".to_string(),
                );
            }
        } else {
            push_unique(
                &mut class.annotations,
                format!("the simple content {kind} names no base"),
            );
        }
        for nested in &body.children {
            match nested.local_name() {
                "attribute" => {
                    let mut annotations = Vec::new();
                    if let Some(slot) = self.attribute_slot(nested, &mut annotations, 0) {
                        class.slots.push(slot);
                    }
                    for annotation in annotations {
                        push_unique(&mut class.annotations, annotation);
                    }
                }
                "attributeGroup" => self.add_attribute_group(class, nested, 0),
                "anyAttribute" => push_unique(
                    &mut class.annotations,
                    "the construct `anyAttribute` has no LML equivalent".to_string(),
                ),
                "annotation" => {}
                _ => {}
            }
        }
    }

    fn apply_simple_constraint(
        &self,
        slot: &mut DerivedSlot,
        type_name: &str,
        annotations: &mut Vec<String>,
    ) {
        let local = crate::data::xml::local_name(type_name);
        if let Some(simple) = self
            .registry
            .simple_types
            .get(type_name)
            .or_else(|| self.registry.simple_types.get(local))
        {
            let mut seen = BTreeSet::new();
            seen.insert(local.to_string());
            let resolved = self.xsd_simple_type(simple, 0, &mut seen);
            self.apply_simple_type_to_slot(slot, &resolved, annotations);
        } else {
            slot.type_name = xsd_scalar_type(type_name);
        }
    }

    fn apply_inline_simple_type(
        &self,
        slot: &mut DerivedSlot,
        simple: &Element,
        annotations: &mut Vec<String>,
    ) {
        let mut seen = BTreeSet::new();
        let resolved = self.xsd_simple_type(simple, 0, &mut seen);
        self.apply_simple_type_to_slot(slot, &resolved, annotations);
    }

    fn apply_simple_type_to_slot(
        &self,
        slot: &mut DerivedSlot,
        resolved: &SimpleType,
        annotations: &mut Vec<String>,
    ) {
        slot.type_name = resolved.type_name.clone();
        if resolved.pattern.is_some() {
            slot.pattern = resolved.pattern.clone();
        }
        if !resolved.values.is_empty() {
            slot.values = resolved.values.clone();
        }
        if resolved.collection {
            slot.collection = true;
        }
        merge_bounds(&mut slot.bounds, &resolved.bounds);
        if slot.description.is_none() {
            slot.description = resolved.description.clone();
        }
        for annotation in &resolved.annotations {
            push_unique(
                annotations,
                format!("the slot `{}` {annotation}", slot.name),
            );
        }
    }

    fn xsd_simple_type(
        &self,
        simple: &Element,
        depth: usize,
        seen: &mut BTreeSet<String>,
    ) -> SimpleType {
        let mut result = SimpleType {
            type_name: "String".to_string(),
            description: xsd_documentation(simple),
            ..Default::default()
        };
        if depth > 32 {
            result
                .annotations
                .push("nests past the depth bound".to_string());
            return result;
        }
        if let Some(restriction) = simple.child("restriction") {
            if let Some(base) = restriction.attribute("base").map(str::to_string) {
                let base_local = crate::data::xml::local_name(&base).to_string();
                if let Some(named) = self
                    .registry
                    .simple_types
                    .get(&base)
                    .or_else(|| self.registry.simple_types.get(&base_local))
                {
                    if seen.insert(base_local.clone()) {
                        let resolved = self.xsd_simple_type(named, depth + 1, seen);
                        seen.remove(&base_local);
                        merge_simple_type(&mut result, &resolved);
                    }
                } else {
                    result.type_name = xsd_scalar_type(&base);
                }
            } else if let Some(inline) = restriction.child("simpleType") {
                let resolved = self.xsd_simple_type(inline, depth + 1, seen);
                merge_simple_type(&mut result, &resolved);
            }
            self.apply_simple_facets(&mut result, restriction);
        } else if let Some(union) = simple.child("union") {
            let mut labels = Vec::new();
            let mut members: Vec<SimpleType> = Vec::new();
            if let Some(member_types) = union.attribute("memberTypes") {
                for member in member_types.split_whitespace() {
                    let local = crate::data::xml::local_name(member).to_string();
                    if let Some(named) = self
                        .registry
                        .simple_types
                        .get(member)
                        .or_else(|| self.registry.simple_types.get(&local))
                    {
                        if seen.insert(local.clone()) {
                            let resolved = self.xsd_simple_type(named, depth + 1, seen);
                            seen.remove(&local);
                            members.push(resolved);
                        }
                    } else {
                        members.push(SimpleType {
                            type_name: xsd_scalar_type(member),
                            ..Default::default()
                        });
                    }
                    labels.push(member.to_string());
                }
            }
            for inline in union
                .children
                .iter()
                .filter(|child| child.local_name() == "simpleType")
            {
                let resolved = self.xsd_simple_type(inline, depth + 1, seen);
                labels.push(resolved.type_name.clone());
                members.push(resolved);
            }
            if labels.is_empty() {
                labels.push("any".to_string());
            }
            let types: BTreeSet<&str> = members
                .iter()
                .map(|member| member.type_name.as_str())
                .collect();
            result.type_name = if types.len() == 1 {
                members
                    .first()
                    .map(|member| member.type_name.clone())
                    .unwrap_or_else(|| "String".to_string())
            } else {
                "String".to_string()
            };
            if !members.is_empty() && members.iter().all(|member| !member.values.is_empty()) {
                for member in &members {
                    for value in &member.values {
                        if !result.values.contains(value) {
                            result.values.push(value.clone());
                        }
                    }
                }
            }
            for member in &members {
                for annotation in &member.annotations {
                    push_unique(&mut result.annotations, annotation.clone());
                }
            }
            result.annotations.push(format!(
                "is a union of {} (type `{}`), which has no LML equivalent",
                labels.join(", "),
                result.type_name
            ));
        } else if let Some(list) = simple.child("list") {
            let item = if let Some(item_type) = list.attribute("itemType") {
                let local = crate::data::xml::local_name(item_type).to_string();
                if let Some(named) = self
                    .registry
                    .simple_types
                    .get(item_type)
                    .or_else(|| self.registry.simple_types.get(&local))
                {
                    if seen.insert(local.clone()) {
                        let resolved = self.xsd_simple_type(named, depth + 1, seen);
                        seen.remove(&local);
                        resolved
                    } else {
                        SimpleType {
                            type_name: "String".to_string(),
                            ..Default::default()
                        }
                    }
                } else {
                    SimpleType {
                        type_name: xsd_scalar_type(item_type),
                        ..Default::default()
                    }
                }
            } else if let Some(inline) = list.child("simpleType") {
                self.xsd_simple_type(inline, depth + 1, seen)
            } else {
                SimpleType {
                    type_name: "String".to_string(),
                    ..Default::default()
                }
            };
            merge_simple_type(&mut result, &item);
            result.collection = true;
            result.annotations.push(format!(
                "is a list of `{}` and became a collection slot",
                item.type_name
            ));
        }
        result
    }

    fn apply_simple_facets(&self, result: &mut SimpleType, restriction: &Element) {
        let mut saw_enumeration = false;
        for child in &restriction.children {
            match child.local_name() {
                "pattern" => {
                    if let Some(value) = child.attribute("value") {
                        result.pattern = Some(value.to_string());
                    }
                }
                "enumeration" => {
                    if let Some(value) = child.attribute("value") {
                        if !saw_enumeration {
                            result.values.clear();
                            saw_enumeration = true;
                        }
                        if !result.values.iter().any(|known| known == value) {
                            result.values.push(value.to_string());
                        }
                    }
                }
                "minInclusive" => {
                    if let Some(value) = child
                        .attribute("value")
                        .and_then(|value| value.trim().parse::<f64>().ok())
                    {
                        result.bounds.minimum = Some(value);
                    }
                }
                "maxInclusive" => {
                    if let Some(value) = child
                        .attribute("value")
                        .and_then(|value| value.trim().parse::<f64>().ok())
                    {
                        result.bounds.maximum = Some(value);
                    }
                }
                "minExclusive" => {
                    if let Some(value) = child
                        .attribute("value")
                        .and_then(|value| value.trim().parse::<f64>().ok())
                    {
                        result.bounds.exclusive_minimum = Some(value);
                    }
                }
                "maxExclusive" => {
                    if let Some(value) = child
                        .attribute("value")
                        .and_then(|value| value.trim().parse::<f64>().ok())
                    {
                        result.bounds.exclusive_maximum = Some(value);
                    }
                }
                "minLength" => {
                    if let Some(value) = child
                        .attribute("value")
                        .and_then(|value| value.trim().parse::<u64>().ok())
                    {
                        result.bounds.min_length = Some(value);
                    }
                }
                "maxLength" => {
                    if let Some(value) = child
                        .attribute("value")
                        .and_then(|value| value.trim().parse::<u64>().ok())
                    {
                        result.bounds.max_length = Some(value);
                    }
                }
                "length" => {
                    if let Some(value) = child
                        .attribute("value")
                        .and_then(|value| value.trim().parse::<u64>().ok())
                    {
                        result.bounds.min_length = Some(value);
                        result.bounds.max_length = Some(value);
                    }
                }
                "totalDigits" | "fractionDigits" | "whiteSpace" => {
                    result.annotations.push(format!(
                        "uses the facet `{}`, which has no LML equivalent",
                        child.local_name()
                    ))
                }
                _ => {}
            }
        }
    }
}

fn merge_simple_type(result: &mut SimpleType, source: &SimpleType) {
    if result.type_name == "String" || result.type_name.is_empty() {
        result.type_name = source.type_name.clone();
    }
    if source.pattern.is_some() {
        result.pattern = source.pattern.clone();
    }
    for value in &source.values {
        if !result.values.contains(value) {
            result.values.push(value.clone());
        }
    }
    if result.description.is_none() {
        result.description = source.description.clone();
    }
    result.collection |= source.collection;
    merge_bounds(&mut result.bounds, &source.bounds);
    for annotation in &source.annotations {
        push_unique(&mut result.annotations, annotation.clone());
    }
}

fn apply_substitution_groups(
    registry: &XsdRegistry,
    classes: &mut [DerivedClass],
    element_class_names: &BTreeMap<String, String>,
) {
    for (head, members) in &registry.substitutions {
        let head_class = element_class_names.get(head).cloned().or_else(|| {
            classes
                .iter()
                .find(|class| class.name == *head)
                .map(|class| class.name.clone())
        });
        for member in members {
            let Some(member_name) = element_class_names.get(member).cloned() else {
                continue;
            };
            let Some(index) = classes.iter().position(|class| class.name == member_name) else {
                continue;
            };
            let Some(head_class) = head_class.as_deref() else {
                classes[index].annotations.push(format!(
                    "the substitution group head `{head}` resolves to no derived class"
                ));
                continue;
            };
            if classes[index].parent.as_deref() == Some(head_class) {
                continue;
            }
            let old_parent = classes[index].parent.clone();
            let mut added = Vec::new();
            if let Some(old_parent) = &old_parent {
                let slots = flatten_class_slots(classes, old_parent, &mut BTreeSet::new());
                let existing: BTreeSet<String> = classes[index]
                    .slots
                    .iter()
                    .map(|slot| slot.name.clone())
                    .collect();
                added = slots
                    .into_iter()
                    .filter(|slot| !existing.contains(&slot.name))
                    .collect();
                classes[index].annotations.push(format!(
                    "the element `{member}` belongs to the substitution group of `{head}`; the slots of its type `{old_parent}` are flattened into the subclass `{head_class}`"
                ));
            }
            classes[index].slots.extend(added);
            classes[index].parent = Some(head_class.to_string());
            classes[index].annotations.push(format!(
                "the element `{member}` belongs to the substitution group of `{head}` and derives as a subclass of `{head_class}`"
            ));
        }
    }
}

fn flatten_class_slots(
    classes: &[DerivedClass],
    parent: &str,
    seen: &mut BTreeSet<String>,
) -> Vec<DerivedSlot> {
    let Some(class) = classes
        .iter()
        .find(|class| class.name == parent || class_path(&class.name) == class_path(parent))
    else {
        return Vec::new();
    };
    if !seen.insert(class.name.clone()) {
        return Vec::new();
    }
    let mut slots = class.slots.clone();
    if let Some(next) = &class.parent {
        for slot in flatten_class_slots(classes, next, seen) {
            if !slots.iter().any(|existing| existing.name == slot.name) {
                slots.push(slot);
            }
        }
    }
    slots
}

// ---------------------------------------------------------------------------
// LML rendering
// ---------------------------------------------------------------------------

fn render_lml(module: &str, model: &DerivedModel) -> String {
    let mut out = String::new();
    out.push_str("lml \"1.0\"\n\n");
    if let Some(uri) = &model.uri {
        let namespace = sanitize_name(module, "model").replace('-', "_");
        out.push_str(&format!(
            "namespace {namespace} {{\n  prefix {namespace}\n  uri \"{}\"\n}}\n\n",
            escape_lml(uri)
        ));
    }
    let declared_names: BTreeSet<&str> = model
        .classes
        .iter()
        .map(|class| class.name.as_str())
        .collect();
    out.push_str("models SchemaDerived {\n");
    for class in &model.classes {
        let parent = class
            .parent
            .as_deref()
            .filter(|parent| declared_names.contains(parent));
        let header = match (class.is_abstract, parent) {
            (true, Some(parent)) => format!("abstract class {} < {} {{", class.name, parent),
            (true, None) => format!("abstract class {} {{", class.name),
            (false, Some(parent)) => format!("class {} < {} {{", class.name, parent),
            (false, None) => format!("class {} {{", class.name),
        };
        out.push_str("  ");
        out.push_str(&header);
        out.push('\n');
        for slot in &class.slots {
            out.push_str(&format!("    attribute {}, {}", slot.name, slot.type_name));
            let mut options: Vec<String> = Vec::new();
            if slot.required && slot.collection {
                options.push("cardinality 1..n".to_string());
            } else if slot.required {
                options.push("cardinality 1".to_string());
            } else if slot.collection {
                options.push("cardinality 0..n".to_string());
            }
            if let Some(pattern) = &slot.pattern {
                options.push(format!("pattern \"{}\"", escape_lml(pattern)));
            }
            if !slot.values.is_empty() {
                let values: Vec<String> = slot
                    .values
                    .iter()
                    .map(|value| render_lml_word(value))
                    .collect();
                options.push(format!("values {{ {} }}", values.join(", ")));
            }
            if let Some(default) = &slot.default {
                if let Some(literal) = render_lml_literal(default) {
                    options.push(format!("default = {literal}"));
                }
            }
            if !options.is_empty() {
                out.push_str(&format!(" {{ {} }}", options.join(" ")));
            }
            out.push('\n');
        }
        out.push_str("  }\n");
    }
    for enumeration in &model.enums {
        out.push_str(&format!("  enum {} {{\n", enumeration.name));
        for value in &enumeration.values {
            out.push_str(&format!("    value {}\n", render_lml_word(value)));
        }
        out.push_str("  }\n");
    }
    out.push_str("}\n");
    out
}

fn render_lml_word(word: &str) -> String {
    let simple = !word.is_empty()
        && word
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'));
    if simple {
        word.to_string()
    } else {
        format!("\"{}\"", escape_lml(word))
    }
}

fn escape_lml(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn render_lml_literal(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(format!("\"{}\"", escape_lml(text))),
        Value::Number(number) => Some(format!("{number}")),
        Value::Boolean(flag) => Some(flag.to_string()),
        _ => None,
    }
}

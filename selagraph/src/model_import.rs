//! Schema import as a model (Extension 1, *Schema import*; Core II, *Schema
//! import*).
//!
//! A model may be derived from a schema that is not written in LML: XML
//! Schema (XSD), RELAX NG, JSON Schema, EXPRESS or UML/XMI. The import
//! produces the LML part of the model only — its classes, slots and
//! constraints — and records every construct of the source schema that has no
//! LML equivalent as an annotation on the derived class.
//!
//! The engine supports XML Schema (`.xsd`) and JSON Schema (`.json`): the
//! source is read into an intermediate derived model, rendered as LutaML LML,
//! and compiled by `lutaml-rs` through the same path a `.lml` model file takes
//! ([`crate::lml`]), so a schema-derived module validates, describes and
//! materializes like any other model. A schema language the processor does not
//! support — RELAX NG, EXPRESS, UML/XMI, or a language with another suffix —
//! is `SG-Schema-002`, and so is a schema that cannot be read.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::Value as Json;

use crate::core::{Diagnostic, Value};
use crate::lml::{class_path, ModuleSchema};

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
        matches!(self, SchemaLanguage::Xsd | SchemaLanguage::JsonSchema)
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
}

/// The model a schema import derives.
#[derive(Debug, Clone, Default)]
struct DerivedModel {
    uri: Option<String>,
    classes: Vec<DerivedClass>,
}

/// Import the schema at `location` (whose text is `text`) as the module
/// `module` (Extension 1, *Schema import*).
pub fn import_schema(
    module: &str,
    location: &str,
    text: &str,
) -> Result<ModuleSchema, Vec<Diagnostic>> {
    let language = SchemaLanguage::for_location(location);
    let derived = if !language.is_supported() {
        return Err(vec![schema_diagnostic(
            location,
            format!(
                "the schema language {} is not supported by this processor (supported: XML Schema, JSON Schema)",
                language.label()
            ),
        )]);
    } else {
        match language {
            SchemaLanguage::Xsd => derive_xsd(module, location, text),
            SchemaLanguage::JsonSchema => derive_json_schema(module, location, text),
            _ => unreachable!("the language was checked as supported"),
        }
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
        for annotation in &class.annotations {
            target.annotations.push(annotation.clone());
        }
        for slot in &class.slots {
            if let Some(target_slot) = target.slots.get_mut(&slot.name) {
                if let Some(description) = &slot.description {
                    target_slot.description = Some(description.clone());
                }
            }
        }
    }
    Ok(schema)
}

// ---------------------------------------------------------------------------
// JSON Schema
// ---------------------------------------------------------------------------

/// Derive a model from a JSON Schema document.
fn derive_json_schema(
    module: &str,
    location: &str,
    text: &str,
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
    let mut deriver = JsonDeriver {
        location: location.to_string(),
        uri: object
            .get("$id")
            .and_then(Json::as_str)
            .or_else(|| object.get("id").and_then(Json::as_str))
            .map(str::to_string),
        defs: BTreeMap::new(),
        class_names: BTreeMap::new(),
        model: DerivedModel::default(),
        pending: VecDeque::new(),
    };
    // Collect `$defs` and `definitions`: object definitions become classes,
    // simple definitions stay constraint sources for `$ref`.
    for key in ["$defs", "definitions"] {
        if let Some(defs) = object.get(key).and_then(Json::as_object) {
            for (name, schema) in defs {
                deriver.defs.insert(name.clone(), schema.clone());
            }
        }
    }
    let root_name = json_root_class_name(module, location, object);
    // A root `$ref` to a local object definition derives that definition's
    // class as the root.
    if let Some(reference) = object.get("$ref").and_then(Json::as_str) {
        if let Some(key) = json_ref_key(reference) {
            if let Some(def) = deriver.defs.get(&key).cloned() {
                let _ = deriver.schedule_object_class(&key, &def, Some(&root_name))?;
            } else {
                return Err(vec![schema_diagnostic(
                    location,
                    format!("the schema reference `{reference}` resolves to no definition"),
                )]);
            }
        } else {
            return Err(vec![schema_diagnostic(
                location,
                format!("the schema reference `{reference}` is not a local definition"),
            )]);
        }
    } else if object.get("properties").is_some() || is_object_schema(object) {
        let key = "__root".to_string();
        let _ = deriver.schedule_object_class(&key, &root, Some(&root_name))?;
    }
    // Derive every object definition (whether referenced or not).
    let def_names: Vec<String> = deriver.defs.keys().cloned().collect();
    for key in def_names {
        let schema = deriver.defs.get(&key).cloned().unwrap_or(Json::Null);
        let is_object =
            schema.get("properties").is_some() || schema.as_object().is_some_and(is_object_schema);
        if is_object && !deriver.class_names.contains_key(&key) {
            deriver.schedule_object_class(&key, &schema, None)?;
        }
    }
    deriver.drain_pending()?;
    if deriver.model.classes.is_empty() {
        return Err(vec![schema_diagnostic(
            location,
            "the JSON schema declares no object type to derive a class from".to_string(),
        )]);
    }
    deriver.model.uri = deriver.uri.clone();
    Ok(deriver.model)
}

fn is_object_schema(object: &serde_json::Map<String, Json>) -> bool {
    match object.get("type") {
        Some(Json::String(kind)) => kind == "object",
        Some(Json::Array(kinds)) => kinds.iter().any(|kind| kind.as_str() == Some("object")),
        _ => object.contains_key("properties"),
    }
}

fn json_ref_key(reference: &str) -> Option<String> {
    reference
        .strip_prefix("#/$defs/")
        .or_else(|| reference.strip_prefix("#/definitions/"))
        .map(str::to_string)
}

struct JsonDeriver {
    location: String,
    uri: Option<String>,
    defs: BTreeMap<String, Json>,
    class_names: BTreeMap<String, String>,
    model: DerivedModel,
    pending: VecDeque<(String, String, Json, Option<String>)>,
}

impl JsonDeriver {
    fn schedule_object_class(
        &mut self,
        key: &str,
        schema: &Json,
        forced_name: Option<&str>,
    ) -> Result<Option<String>, Vec<Diagnostic>> {
        if let Some(name) = self.class_names.get(key) {
            return Ok(Some(name.clone()));
        }
        let name = forced_name
            .map(str::to_string)
            .unwrap_or_else(|| sanitize_name(key, "Model"));
        self.class_names.insert(key.to_string(), name.clone());
        let description = schema
            .get("description")
            .and_then(Json::as_str)
            .map(str::to_string);
        self.pending
            .push_back((key.to_string(), name.clone(), schema.clone(), description));
        Ok(Some(name))
    }

    fn drain_pending(&mut self) -> Result<(), Vec<Diagnostic>> {
        while let Some((key, name, schema, description)) = self.pending.pop_front() {
            let mut annotations = json_unsupported_annotations(&schema);
            let slots = self.object_slots(&name, &schema, &mut annotations)?;
            self.model.classes.push(DerivedClass {
                name,
                parent: None,
                description,
                annotations,
                slots,
            });
            let _ = key;
        }
        Ok(())
    }

    fn object_slots(
        &mut self,
        parent: &str,
        schema: &Json,
        annotations: &mut Vec<String>,
    ) -> Result<Vec<DerivedSlot>, Vec<Diagnostic>> {
        let object = match schema.as_object() {
            Some(object) => object,
            None => return Ok(Vec::new()),
        };
        let required: BTreeSet<String> = object
            .get("required")
            .and_then(Json::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Json::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let mut slots = Vec::new();
        if let Some(properties) = object.get("properties").and_then(Json::as_object) {
            for (prop, prop_schema) in properties {
                let slot_name = sanitize_slot_name(prop);
                if slot_name != *prop {
                    annotations.push(format!(
                        "the property `{prop}` was renamed to `{slot_name}` for LML"
                    ));
                }
                let slot = self.property_slot(
                    parent,
                    &slot_name,
                    prop_schema,
                    required.contains(prop),
                    annotations,
                )?;
                slots.push(slot);
            }
        } else if object.get("properties").is_some() {
            annotations.push("the `properties` keyword is not an object".to_string());
        }
        Ok(slots)
    }

    fn property_slot(
        &mut self,
        parent: &str,
        slot_name: &str,
        schema: &Json,
        required: bool,
        annotations: &mut Vec<String>,
    ) -> Result<DerivedSlot, Vec<Diagnostic>> {
        let mut slot = DerivedSlot {
            name: slot_name.to_string(),
            type_name: "String".to_string(),
            required,
            ..Default::default()
        };
        // Resolve local `$ref` chains: an object definition becomes a class
        // type; a simple definition supplies the slot's constraints.
        let mut resolved = schema.clone();
        let mut seen = BTreeSet::new();
        while let Some(reference) = resolved.get("$ref").and_then(Json::as_str) {
            let Some(key) = json_ref_key(reference) else {
                annotations.push(format!(
                    "the property `{slot_name}` uses the unsupported schema reference `{reference}`"
                ));
                return Ok(slot);
            };
            if !seen.insert(key.clone()) {
                return Err(vec![schema_diagnostic(
                    &self.location,
                    format!("the schema reference `{reference}` is cyclic"),
                )]);
            }
            let Some(def) = self.defs.get(&key).cloned() else {
                return Err(vec![schema_diagnostic(
                    &self.location,
                    format!("the schema reference `{reference}` resolves to no definition"),
                )]);
            };
            let is_object =
                def.get("properties").is_some() || def.as_object().is_some_and(is_object_schema);
            if is_object {
                let class_name = match self.class_names.get(&key) {
                    Some(name) => name.clone(),
                    None => {
                        let name = sanitize_name(&key, "Model");
                        self.class_names.insert(key.clone(), name.clone());
                        let description = def
                            .get("description")
                            .and_then(Json::as_str)
                            .map(str::to_string);
                        self.pending.push_back((
                            key.clone(),
                            name.clone(),
                            def.clone(),
                            description,
                        ));
                        name
                    }
                };
                slot.type_name = class_name;
                if let Some(description) = resolved.get("description").and_then(Json::as_str) {
                    slot.description = Some(description.to_string());
                }
                return Ok(slot);
            }
            resolved = def;
        }
        // Inline object: derive a nested class named after the parent and
        // property.
        if resolved.get("properties").is_some()
            || resolved
                .get("type")
                .and_then(Json::as_str)
                .is_some_and(|kind| kind == "object")
        {
            let nested_name = format!("{parent}_{}", sanitize_name(slot_name, "Value"));
            let _ = self.schedule_object_class(
                &format!("inline:{nested_name}"),
                &resolved,
                Some(&nested_name),
            )?;
            slot.type_name = nested_name;
            if let Some(description) = resolved.get("description").and_then(Json::as_str) {
                slot.description = Some(description.to_string());
            }
            return Ok(slot);
        }
        // Collection: `type: array`.
        let kinds = json_type_kinds(&resolved);
        if kinds.iter().any(|kind| kind == "array") {
            slot.collection = true;
            if let Some(items) = resolved.get("items") {
                if items.is_array() {
                    annotations.push(format!(
                        "the property `{slot_name}` declares tuple `items`, which has no LML equivalent"
                    ));
                } else if items.get("properties").is_some()
                    || items
                        .get("type")
                        .and_then(Json::as_str)
                        .is_some_and(|kind| kind == "object")
                {
                    let nested_name = format!("{parent}_{}", sanitize_name(slot_name, "Value"));
                    let _ = self.schedule_object_class(
                        &format!("inline:{nested_name}"),
                        items,
                        Some(&nested_name),
                    )?;
                    slot.type_name = nested_name;
                } else {
                    let item = self.property_slot(parent, slot_name, items, false, annotations)?;
                    slot.type_name = item.type_name;
                    slot.pattern = item.pattern;
                    slot.values = item.values;
                    if slot.description.is_none() {
                        slot.description = item.description;
                    }
                }
            } else {
                annotations.push(format!(
                    "the array property `{slot_name}` declares no `items`"
                ));
            }
        } else {
            let non_null: Vec<&str> = kinds
                .iter()
                .map(String::as_str)
                .filter(|kind| *kind != "null")
                .collect();
            if non_null.len() > 1 {
                annotations.push(format!(
                    "the property `{slot_name}` declares multiple types ({}), which has no LML equivalent",
                    non_null.join(", ")
                ));
            }
            let kind = non_null.first().copied().unwrap_or("string");
            slot.type_name = match kind {
                "integer" => "Integer".to_string(),
                "number" => "Number".to_string(),
                "boolean" => "Boolean".to_string(),
                "object" | "array" => "String".to_string(),
                _ => "String".to_string(),
            };
        }
        if let Some(pattern) = resolved.get("pattern").and_then(Json::as_str) {
            if slot.type_name == "String" {
                slot.pattern = Some(pattern.to_string());
            } else {
                annotations.push(format!(
                    "the pattern of the property `{slot_name}` is ignored: the property is not a string"
                ));
            }
        }
        if let Some(enumeration) = resolved.get("enum").and_then(Json::as_array) {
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
                slot.values = values;
            } else {
                annotations.push(format!(
                    "the enum of the property `{slot_name}` has non-string values, which have no LML equivalent"
                ));
            }
        }
        if let Some(default) = resolved.get("default").and_then(json_scalar_value) {
            slot.default = Some(default);
        } else if resolved.get("default").is_some() {
            annotations.push(format!(
                "the default of the property `{slot_name}` is not a scalar and has no LML equivalent"
            ));
        }
        if let Some(description) = resolved.get("description").and_then(Json::as_str) {
            slot.description = Some(description.to_string());
        }
        for keyword in json_unsupported_keywords(&resolved) {
            annotations.push(format!(
                "the property `{slot_name}` uses `{keyword}`, which has no LML equivalent"
            ));
        }
        Ok(slot)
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
        "oneOf",
        "anyOf",
        "allOf",
        "not",
        "if",
        "then",
        "else",
        "patternProperties",
        "propertyNames",
        "dependentRequired",
        "dependentSchemas",
        "unevaluatedProperties",
        "unevaluatedItems",
        "contains",
        "prefixItems",
        "uniqueItems",
        "const",
        "multipleOf",
        "exclusiveMinimum",
        "exclusiveMaximum",
        "minItems",
        "maxItems",
        "minLength",
        "maxLength",
        "minimum",
        "maximum",
    ];
    UNSUPPORTED
        .iter()
        .copied()
        .filter(|keyword| schema.get(*keyword).is_some())
        .collect()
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
        for keyword in json_unsupported_keywords(schema) {
            annotations.push(format!("the keyword `{keyword}` has no LML equivalent"));
        }
    }
    annotations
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
        if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
            out.push(character);
        } else if character == '.' || character.is_whitespace() {
            out.push('_');
        }
    }
    let out = out.trim_matches('-');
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

/// Derive a model from an XML Schema document.
fn derive_xsd(_module: &str, location: &str, text: &str) -> Result<DerivedModel, Vec<Diagnostic>> {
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
    let mut simple_types: BTreeMap<String, SimpleType> = BTreeMap::new();
    for child in &root.children {
        if child.local_name() == "simpleType" {
            if let Some(name) = child.attribute("name") {
                simple_types.insert(name.to_string(), xsd_simple_type(child));
            }
        }
    }
    let mut model = DerivedModel {
        uri: root.attribute("targetNamespace").map(str::to_string),
        classes: Vec::new(),
    };
    let mut class_names: BTreeMap<String, String> = BTreeMap::new();
    // Named complex types become classes.
    for child in &root.children {
        if child.local_name() == "complexType" {
            if let Some(name) = child.attribute("name") {
                let class_name = sanitize_name(name, "Model");
                class_names.insert(name.to_string(), class_name.clone());
            }
        }
    }
    let mut derived_names: BTreeSet<String> = BTreeSet::new();
    let mut extra_classes: Vec<DerivedClass> = Vec::new();
    for child in &root.children {
        if child.local_name() == "complexType" {
            if let Some(name) = child.attribute("name") {
                let class_name = class_names
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| sanitize_name(name, "Model"));
                let class = derive_xsd_complex_type(
                    &class_name,
                    child,
                    &simple_types,
                    &class_names,
                    &mut derived_names,
                    &mut extra_classes,
                );
                model.classes.push(class);
            }
        }
    }
    // Top-level elements become classes: an element with an inline complex
    // type derives the class of that type; an element naming a complex type
    // derives a class extending it; an element with simple content becomes a
    // class with a `value` slot.
    for child in &root.children {
        if child.local_name() != "element" {
            continue;
        }
        let Some(name) = child.attribute("name") else {
            continue;
        };
        let class_name = sanitize_name(name, "Model");
        let mut annotations = Vec::new();
        let class = if let Some(complex) = child.child("complexType") {
            derive_xsd_complex_type(
                &class_name,
                complex,
                &simple_types,
                &class_names,
                &mut derived_names,
                &mut extra_classes,
            )
        } else if let Some(type_name) = child.attribute("type") {
            let local = crate::data::xml::local_name(type_name);
            if let Some(class) = class_names
                .get(type_name)
                .or_else(|| class_names.get(local))
            {
                DerivedClass {
                    name: class_name.clone(),
                    parent: Some(class.clone()),
                    description: xsd_documentation(child),
                    annotations,
                    slots: Vec::new(),
                }
            } else {
                let mut slot = DerivedSlot {
                    name: "value".to_string(),
                    type_name: "String".to_string(),
                    required: true,
                    ..Default::default()
                };
                apply_xsd_simple_constraint(&mut slot, type_name, &simple_types);
                annotations.push(format!(
                    "the element `{name}` has simple content and became a `value` slot"
                ));
                DerivedClass {
                    name: class_name.clone(),
                    parent: None,
                    description: xsd_documentation(child),
                    annotations,
                    slots: vec![slot],
                }
            }
        } else if let Some(simple) = child.child("simpleType") {
            let mut slot = DerivedSlot {
                name: "value".to_string(),
                type_name: "String".to_string(),
                required: true,
                ..Default::default()
            };
            apply_xsd_simple_type(&mut slot, simple, &simple_types);
            annotations.push(format!(
                "the element `{name}` has simple content and became a `value` slot"
            ));
            DerivedClass {
                name: class_name.clone(),
                parent: None,
                description: xsd_documentation(child),
                annotations,
                slots: vec![slot],
            }
        } else {
            DerivedClass {
                name: class_name.clone(),
                parent: None,
                description: xsd_documentation(child),
                annotations: vec![format!(
                    "the element `{name}` declares no type and derives no slot"
                )],
                slots: Vec::new(),
            }
        };
        if derived_names.insert(class_path(&class.name)) {
            model.classes.push(class);
        }
    }
    model.classes.extend(extra_classes);
    Ok(model)
}

#[derive(Debug, Clone, Default)]
struct SimpleType {
    type_name: String,
    pattern: Option<String>,
    values: Vec<String>,
    description: Option<String>,
}

fn xsd_simple_type(simple: &crate::data::xml::Element) -> SimpleType {
    let mut result = SimpleType {
        type_name: "String".to_string(),
        ..Default::default()
    };
    if let Some(restriction) = simple.child("restriction") {
        let base = restriction.attribute("base").unwrap_or("xs:string");
        result.type_name = xsd_scalar_type(base);
        for child in &restriction.children {
            match child.local_name() {
                "pattern" => {
                    if let Some(value) = child.attribute("value") {
                        result.pattern = Some(value.to_string());
                    }
                }
                "enumeration" => {
                    if let Some(value) = child.attribute("value") {
                        result.values.push(value.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    result.description = xsd_documentation(simple);
    result
}

fn xsd_scalar_type(base: &str) -> String {
    let local = crate::data::xml::local_name(base);
    match local {
        "integer" | "int" | "long" | "short" | "byte" | "nonNegativeInteger"
        | "positiveInteger" | "negativeInteger" | "nonPositiveInteger" | "unsignedInt"
        | "unsignedLong" => "Integer".to_string(),
        "decimal" | "double" | "float" => "Number".to_string(),
        "boolean" => "Boolean".to_string(),
        _ => "String".to_string(),
    }
}

fn xsd_documentation(element: &crate::data::xml::Element) -> Option<String> {
    let annotation = element.child("annotation")?;
    let documentation = annotation.child("documentation")?;
    let text = documentation.text().trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn apply_xsd_simple_constraint(
    slot: &mut DerivedSlot,
    type_name: &str,
    simple_types: &BTreeMap<String, SimpleType>,
) {
    let local = crate::data::xml::local_name(type_name);
    if let Some(simple) = simple_types
        .get(type_name)
        .or_else(|| simple_types.get(local))
    {
        slot.type_name = simple.type_name.clone();
        slot.pattern = simple.pattern.clone();
        slot.values = simple.values.clone();
        if slot.description.is_none() {
            slot.description = simple.description.clone();
        }
    } else {
        slot.type_name = xsd_scalar_type(type_name);
    }
}

fn apply_xsd_simple_type(
    slot: &mut DerivedSlot,
    simple: &crate::data::xml::Element,
    _simple_types: &BTreeMap<String, SimpleType>,
) {
    let constraint = xsd_simple_type(simple);
    slot.type_name = constraint.type_name;
    if constraint.pattern.is_some() {
        slot.pattern = constraint.pattern;
    }
    if !constraint.values.is_empty() {
        slot.values = constraint.values;
    }
    if slot.description.is_none() {
        slot.description = constraint.description;
    }
}

#[allow(clippy::too_many_arguments)]
fn derive_xsd_complex_type(
    class_name: &str,
    complex: &crate::data::xml::Element,
    simple_types: &BTreeMap<String, SimpleType>,
    class_names: &BTreeMap<String, String>,
    derived_names: &mut BTreeSet<String>,
    extra_classes: &mut Vec<DerivedClass>,
) -> DerivedClass {
    let mut class = DerivedClass {
        name: class_name.to_string(),
        parent: None,
        description: xsd_documentation(complex),
        annotations: Vec::new(),
        slots: Vec::new(),
    };
    for child in &complex.children {
        match child.local_name() {
            "sequence" | "all" => {
                derive_xsd_content_children(
                    &mut class,
                    child,
                    false,
                    simple_types,
                    class_names,
                    derived_names,
                    extra_classes,
                );
            }
            "choice" => {
                class.annotations.push(
                    "the content model `choice` has no LML equivalent; its elements are optional slots"
                        .to_string(),
                );
                derive_xsd_content_children(
                    &mut class,
                    child,
                    true,
                    simple_types,
                    class_names,
                    derived_names,
                    extra_classes,
                );
            }
            "attribute" => {
                if let Some(slot) = xsd_attribute_slot(child, simple_types) {
                    class.slots.push(slot);
                }
            }
            "complexContent" | "simpleContent" => {
                if let Some(extension) = child.child("extension") {
                    if let Some(base) = extension.attribute("base") {
                        let local = crate::data::xml::local_name(base);
                        class.parent = Some(
                            class_names
                                .get(base)
                                .or_else(|| class_names.get(local))
                                .cloned()
                                .unwrap_or_else(|| sanitize_name(local, "Base")),
                        );
                    }
                    for nested in &extension.children {
                        match nested.local_name() {
                            "sequence" | "all" => derive_xsd_content_children(
                                &mut class,
                                nested,
                                false,
                                simple_types,
                                class_names,
                                derived_names,
                                extra_classes,
                            ),
                            "choice" => {
                                class.annotations.push(
                                    "the content model `choice` has no LML equivalent; its elements are optional slots"
                                        .to_string(),
                                );
                                derive_xsd_content_children(
                                    &mut class,
                                    nested,
                                    true,
                                    simple_types,
                                    class_names,
                                    derived_names,
                                    extra_classes,
                                );
                            }
                            "attribute" => {
                                if let Some(slot) = xsd_attribute_slot(nested, simple_types) {
                                    class.slots.push(slot);
                                }
                            }
                            "attributeGroup" | "anyAttribute" => class.annotations.push(format!(
                                "the construct `{}` has no LML equivalent",
                                nested.local_name()
                            )),
                            _ => {}
                        }
                    }
                } else if let Some(restriction) = child.child("restriction") {
                    class.annotations.push(
                        "the content restriction has no LML equivalent; its children are derived as slots"
                            .to_string(),
                    );
                    for nested in &restriction.children {
                        if nested.local_name() == "sequence" || nested.local_name() == "all" {
                            derive_xsd_content_children(
                                &mut class,
                                nested,
                                false,
                                simple_types,
                                class_names,
                                derived_names,
                                extra_classes,
                            );
                        } else if nested.local_name() == "attribute" {
                            if let Some(slot) = xsd_attribute_slot(nested, simple_types) {
                                class.slots.push(slot);
                            }
                        }
                    }
                } else {
                    class.annotations.push(format!(
                        "the construct `{}` has no LML equivalent",
                        child.local_name()
                    ));
                }
            }
            "attributeGroup" | "anyAttribute" | "group" | "any" | "assert" => {
                class.annotations.push(format!(
                    "the construct `{}` has no LML equivalent",
                    child.local_name()
                ));
            }
            _ => {}
        }
    }
    class
}

#[allow(clippy::too_many_arguments)]
fn derive_xsd_content_children(
    class: &mut DerivedClass,
    parent: &crate::data::xml::Element,
    force_optional: bool,
    simple_types: &BTreeMap<String, SimpleType>,
    class_names: &BTreeMap<String, String>,
    derived_names: &mut BTreeSet<String>,
    extra_classes: &mut Vec<DerivedClass>,
) {
    for child in &parent.children {
        match child.local_name() {
            "element" => {
                if let Some(slot) = xsd_element_slot(
                    class,
                    child,
                    force_optional,
                    simple_types,
                    class_names,
                    derived_names,
                    extra_classes,
                ) {
                    class.slots.push(slot);
                }
            }
            "choice" => {
                class.annotations.push(
                    "the content model `choice` has no LML equivalent; its elements are optional slots"
                        .to_string(),
                );
                derive_xsd_content_children(
                    class,
                    child,
                    true,
                    simple_types,
                    class_names,
                    derived_names,
                    extra_classes,
                );
            }
            "sequence" | "all" => {
                derive_xsd_content_children(
                    class,
                    child,
                    force_optional,
                    simple_types,
                    class_names,
                    derived_names,
                    extra_classes,
                );
            }
            "any" => class
                .annotations
                .push("the wildcard `any` has no LML equivalent".to_string()),
            "group" => class.annotations.push(format!(
                "the group reference `{}` has no LML equivalent",
                child.attribute("ref").unwrap_or("")
            )),
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn xsd_element_slot(
    class: &mut DerivedClass,
    element: &crate::data::xml::Element,
    force_optional: bool,
    simple_types: &BTreeMap<String, SimpleType>,
    class_names: &BTreeMap<String, String>,
    derived_names: &mut BTreeSet<String>,
    extra_classes: &mut Vec<DerivedClass>,
) -> Option<DerivedSlot> {
    let name = element
        .attribute("name")
        .or_else(|| element.attribute("ref").map(crate::data::xml::local_name))?;
    let min_occurs: u32 = element
        .attribute("minOccurs")
        .and_then(|value| value.parse().ok())
        .unwrap_or(1);
    let max_occurs = element.attribute("maxOccurs").unwrap_or("1");
    let collection = max_occurs != "1";
    let required = min_occurs > 0 && !force_optional;
    let mut slot = DerivedSlot {
        name: sanitize_slot_name(name),
        type_name: "String".to_string(),
        required,
        collection,
        description: xsd_documentation(element),
        ..Default::default()
    };
    if slot.name != name {
        class.annotations.push(format!(
            "the element `{name}` was renamed to `{}` for LML",
            slot.name
        ));
    }
    if let Some(fixed) = element.attribute("fixed") {
        slot.default = Some(Value::Text(fixed.to_string()));
        class.annotations.push(format!(
            "the element `{name}` declares a fixed value, carried as a default"
        ));
    }
    if element.attribute("ref").is_some() {
        let ref_name = element.attribute("ref").unwrap_or("");
        let local = crate::data::xml::local_name(ref_name);
        if let Some(resolved) = class_names.get(ref_name).or_else(|| class_names.get(local)) {
            slot.type_name = resolved.clone();
        } else {
            class.annotations.push(format!(
                "the element reference `{ref_name}` names no derived complex type"
            ));
        }
        return Some(slot);
    }
    if let Some(type_name) = element.attribute("type") {
        let local = crate::data::xml::local_name(type_name);
        if let Some(complex) = class_names
            .get(type_name)
            .or_else(|| class_names.get(local))
        {
            slot.type_name = complex.clone();
        } else {
            apply_xsd_simple_constraint(&mut slot, type_name, simple_types);
        }
    } else if let Some(simple) = element.child("simpleType") {
        apply_xsd_simple_type(&mut slot, simple, simple_types);
    } else if let Some(complex) = element.child("complexType") {
        let nested_name = format!("{}_{}", class.name, sanitize_name(name, "Value"));
        if derived_names.insert(class_path(&nested_name)) {
            let nested = derive_xsd_complex_type(
                &nested_name,
                complex,
                simple_types,
                class_names,
                derived_names,
                extra_classes,
            );
            class.annotations.push(format!(
                "the element `{name}` declares a nested type `{nested_name}`"
            ));
            extra_classes.push(nested);
        }
        slot.type_name = nested_name;
    } else {
        class
            .annotations
            .push(format!("the element `{name}` declares no type"));
    }
    Some(slot)
}

fn xsd_attribute_slot(
    attribute: &crate::data::xml::Element,
    simple_types: &BTreeMap<String, SimpleType>,
) -> Option<DerivedSlot> {
    let name = attribute.attribute("name")?;
    let required = attribute.attribute("use") == Some("required");
    let mut slot = DerivedSlot {
        name: sanitize_slot_name(name),
        type_name: "String".to_string(),
        required,
        collection: false,
        description: xsd_documentation(attribute),
        ..Default::default()
    };
    if let Some(type_name) = attribute.attribute("type") {
        apply_xsd_simple_constraint(&mut slot, type_name, simple_types);
    } else if let Some(simple) = attribute.child("simpleType") {
        apply_xsd_simple_type(&mut slot, simple, simple_types);
    }
    if let Some(default) = attribute.attribute("default") {
        slot.default = Some(Value::Text(default.to_string()));
    }
    Some(slot)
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
    out.push_str("models SchemaDerived {\n");
    for class in &model.classes {
        match &class.parent {
            Some(parent) => out.push_str(&format!("  class {} < {} {{\n", class.name, parent)),
            None => out.push_str(&format!("  class {} {{\n", class.name)),
        }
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

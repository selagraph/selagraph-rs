//! Shared vocabulary and instance-type helpers of the semantic adapters
//! (SHACL, OWL, LinkML): the IRI of a Selagraph type or slot, the XML Schema
//! datatype a model slot type maps to, and the type/slot inventory of a
//! document that loads no model.

use std::collections::{BTreeMap, BTreeSet};

use crate::core::{Document, Node, Value};
use crate::lml::{ClassSchema, ModuleSchema, SlotSchema};

/// The default namespace IRI a module without a declared namespace uses.
pub const DEFAULT_NAMESPACE: &str = "https://www.selagraph.org/ns/";

/// The namespace IRI of a module: the URL of its first declared namespace,
/// or `https://www.selagraph.org/ns/<module>#`.
pub fn module_namespace(document: &Document, module: &str) -> String {
    if let Some(schema) = document.vocabulary.module(module) {
        if let Some(uri) = schema
            .namespaces
            .values()
            .find_map(|namespace| namespace.uri.clone())
        {
            if !uri.trim().is_empty() {
                return uri;
            }
        }
    }
    format!("{DEFAULT_NAMESPACE}{module}#")
}

/// The IRI of a type value: the module's namespace plus the class path, or
/// `https://www.selagraph.org/ns/selagraph#<type>` for an unqualified type.
pub fn type_iri(document: &Document, type_value: &str) -> String {
    match type_value.split_once('.') {
        Some((module, class_path)) => {
            format!("{}{class_path}", module_namespace(document, module))
        }
        None => format!("{DEFAULT_NAMESPACE}selagraph#{type_value}"),
    }
}

/// The IRI of a slot: the namespace of the module of `type_value` plus the
/// slot name.
pub fn slot_iri(document: &Document, type_value: &str, slot: &str) -> String {
    match type_value.split_once('.') {
        Some((module, _)) => format!("{}{slot}", module_namespace(document, module)),
        None => format!("{DEFAULT_NAMESPACE}selagraph#{slot}"),
    }
}

/// The XML Schema datatype IRI of a model slot type name.
pub fn xsd_datatype(type_name: Option<&str>) -> String {
    let name = type_name.unwrap_or("String").trim().to_ascii_lowercase();
    let local = match name.as_str() {
        "string" | "text" | "name" | "codestring" => "string",
        "integer" | "int" | "natural" | "positiveinteger" => "integer",
        "number" | "decimal" | "float" | "double" | "quantity" => "decimal",
        "boolean" | "bool" => "boolean",
        "date" => "date",
        "datetime" => "dateTime",
        "time" => "time",
        "duration" => "duration",
        "anyuri" | "uri" | "iri" => "anyURI",
        _ => {
            return format!(
                "{DEFAULT_NAMESPACE}selagraph#{}",
                type_name.unwrap_or("String")
            )
        }
    };
    format!("http://www.w3.org/2001/XMLSchema#{local}")
}

/// Whether the slot type name names a scalar XML Schema datatype this module
/// maps (`String`, `Integer`, ...).
pub fn is_scalar_type(type_name: Option<&str>) -> bool {
    let name = type_name.unwrap_or("String").trim().to_ascii_lowercase();
    matches!(
        name.as_str(),
        "string"
            | "text"
            | "name"
            | "integer"
            | "int"
            | "natural"
            | "positiveinteger"
            | "number"
            | "decimal"
            | "float"
            | "double"
            | "quantity"
            | "boolean"
            | "bool"
            | "date"
            | "datetime"
            | "time"
            | "duration"
            | "anyuri"
            | "uri"
            | "iri"
    )
}

/// A type appearing in a document: its type value and the slots its nodes
/// fill (in encounter order).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstanceType {
    /// The type value.
    pub type_value: String,
    /// The slot names used by nodes of the type.
    pub slots: BTreeSet<String>,
    /// Whether a node of the type was the document root.
    pub root: bool,
}

/// The types and slots a document's graph uses, in encounter order (a
/// `BTreeMap` keyed by type value, deterministic).
pub fn instance_types(document: &Document) -> BTreeMap<String, InstanceType> {
    let mut types: BTreeMap<String, InstanceType> = BTreeMap::new();
    collect_node_types(&document.root, true, &mut types);
    types
}

fn collect_node_types(node: &Node, root: bool, types: &mut BTreeMap<String, InstanceType>) {
    let entry = types
        .entry(node.type_value.clone())
        .or_insert_with(|| InstanceType {
            type_value: node.type_value.clone(),
            ..InstanceType::default()
        });
    entry.root |= root;
    for slot in node.slots.keys() {
        entry.slots.insert(slot.clone());
    }
    for value in node.slots.values() {
        collect_value_types(value, types);
    }
    for value in &node.content {
        collect_value_types(value, types);
    }
}

fn collect_value_types(value: &Value, types: &mut BTreeMap<String, InstanceType>) {
    match value {
        Value::Node(node) => collect_node_types(node, false, types),
        Value::List(items) => {
            for item in items {
                collect_value_types(item, types);
            }
        }
        Value::Map(map) => {
            for item in map.values() {
                collect_value_types(item, types);
            }
        }
        _ => {}
    }
}

/// The classes of every loaded model, in module and class name order.
pub fn model_classes(document: &Document) -> Vec<(&ModuleSchema, &ClassSchema)> {
    let mut classes = Vec::new();
    for module in document.vocabulary.modules.values() {
        for class in module.classes.values() {
            classes.push((module, class));
        }
    }
    classes
}

/// Whether a class slot is a collection.
pub fn slot_multivalued(slot: &SlotSchema) -> bool {
    slot.collection
        || slot
            .cardinality
            .as_ref()
            .and_then(|cardinality| cardinality.max.as_deref())
            .and_then(|max| max.trim().parse::<usize>().ok())
            .is_some_and(|max| max > 1)
}

/// Whether a slot type name resolves to a class of the loaded vocabulary.
pub fn class_for_type_name<'a>(
    document: &'a Document,
    type_name: Option<&str>,
) -> Option<&'a ClassSchema> {
    let name = type_name?;
    for module in document.vocabulary.modules.values() {
        if let Some(class) = module.classes.get(name) {
            return Some(class);
        }
    }
    document.vocabulary.class(name)
}

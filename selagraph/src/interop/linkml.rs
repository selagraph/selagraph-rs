//! The LinkML surface (Linked Data Modeling Language schema YAML; Extension
//! 2, *Document surfaces*).
//!
//! [`parse`] reads a LinkML schema (YAML, or JSON, which YAML reads) — its
//! `id`, `name`, `title`, `description`, `prefixes`, `imports`, `classes`
//! (with `slots`, `attributes`, `slot_usage`, `is_a`, `abstract`),
//! `slots` (`range`, `required`, `multivalued`, `identifier`, `pattern`,
//! bounds), `enums` (with `permissible_values`) and `types` — into a
//! `linkml.schema` document carrying `linkml.prefix`, `linkml.class`,
//! `linkml.slot`, `linkml.slot-usage`, `linkml.attribute`, `linkml.enum`,
//! `linkml.permissible-value` and `linkml.type` nodes.
//!
//! [`write()`] projects a `linkml.schema` document back to the LinkML schema
//! YAML, and projects any other model graph to a LinkML schema generated from
//! its loaded model classes, slots and enums (or, where the document loads no
//! model, from the types and slots its graph uses): each class becomes a
//! LinkML class with its slots as attributes (`range` mapped from the slot
//! type, `required`, `multivalued`, `description`, `pattern`, bounds), each
//! enum becomes a LinkML enum and each namespace a prefix.
//!
//! Survives a round trip of a `linkml.schema`: schema metadata, prefixes,
//! imports, classes (description, superclass, abstract flag, slot lists,
//! slot usage, attributes), slots, enums, permissible values and types. For a
//! generic model graph, the classes, slots, ranges and enums survive; instance
//! content is reported as a loss at `document`, and schema features not
//! mapped here (rules, subsets, derived slots, enumerated slot values, named
//! instances, field mappings) are reported at their path.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value as Json};

use crate::core::{child_path, Document, Node, Value};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline;
use crate::interop::support::value_text;
use crate::interop::vocab::{instance_types, model_classes};
use crate::projections::Loss;

// --- import -----------------------------------------------------------------

/// Read a LinkML schema (YAML or JSON) into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    let value: Json = serde_yaml_ng::from_str(source)
        .map_err(|error| format!("the LinkML YAML reads: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "the LinkML schema is not a mapping".to_string())?;
    if !["id", "name", "classes", "slots", "enums", "types"]
        .iter()
        .any(|key| object.contains_key(*key))
    {
        return Err(
            "the document is not a LinkML schema (no id, name, classes, slots, enums or types)"
                .to_string(),
        );
    }
    let mut doc = SurfaceDoc {
        root_type: Some("linkml.schema".to_string()),
        ..SurfaceDoc::default()
    };
    doc.prefixes
        .push(("linkml".to_string(), "https://w3id.org/linkml/".to_string()));
    doc.prefixes.push((
        "xsd".to_string(),
        "http://www.w3.org/2001/XMLSchema#".to_string(),
    ));
    for key in [
        "id",
        "name",
        "title",
        "description",
        "default_prefix",
        "default_range",
    ] {
        if let Some(value) = object.get(key) {
            if let Some(text) = json_scalar(value) {
                let slot = if key == "id" {
                    "schema-id".to_string()
                } else {
                    key.replace('_', "-")
                };
                doc.root_slots.push((slot, inline::quote_sel_string(&text)));
            }
        }
    }
    if let Some(imports) = object.get("imports") {
        if let Some(rendered) = json_list_literal(imports) {
            doc.root_slots.push(("imports".to_string(), rendered));
        }
    }
    let known_top = [
        "id",
        "name",
        "title",
        "description",
        "default_prefix",
        "default_range",
        "imports",
        "prefixes",
        "classes",
        "slots",
        "enums",
        "types",
    ];
    for key in object.keys() {
        if !known_top.contains(&key.as_str()) {
            doc.losses.push(Loss {
                path: format!("linkml.{key}"),
                reason: format!(
                    "the LinkML schema key `{key}` has no linkml.schema slot; it is not carried"
                ),
            });
        }
    }
    if let Some(prefixes) = object.get("prefixes").and_then(Json::as_object) {
        for (prefix, value) in prefixes {
            let iri = match value {
                Json::String(text) => text.clone(),
                Json::Object(map) => map
                    .get("prefix_reference")
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_string(),
                _ => String::new(),
            };
            doc.prefixes.push((prefix.clone(), iri.clone()));
            doc.blocks.push(Block::Typed {
                type_value: "linkml.prefix".to_string(),
                id: None,
                title: Some(inline::quote_sel_string(prefix)),
                slots: vec![("uri".to_string(), inline::quote_sel_string(&iri))],
                blocks: Vec::new(),
            });
        }
    }
    if let Some(classes) = object.get("classes").and_then(Json::as_object) {
        for (name, definition) in classes {
            let Some(definition) = definition.as_object() else {
                continue;
            };
            let mut slots = Vec::new();
            let mut blocks = Vec::new();
            for key in ["description", "is_a", "class_uri", "title"] {
                if let Some(text) = definition.get(key).and_then(json_scalar) {
                    slots.push((key.replace('_', "-"), inline::quote_sel_string(&text)));
                }
            }
            if let Some(flag) = definition.get("abstract").and_then(Json::as_bool) {
                slots.push(("abstract".to_string(), flag.to_string()));
            }
            if let Some(list) = definition.get("slots") {
                if let Some(rendered) = json_list_literal(list) {
                    slots.push(("slots".to_string(), rendered));
                }
            }
            if let Some(usage) = definition.get("slot_usage").and_then(Json::as_object) {
                for (slot_name, rule) in usage {
                    let Some(rule) = rule.as_object() else {
                        continue;
                    };
                    blocks.push(linkml_field_block(
                        "linkml.slot-usage",
                        slot_name,
                        rule,
                        &format!("classes.{name}.slot_usage.{slot_name}"),
                        &mut doc.losses,
                    ));
                }
            }
            if let Some(attributes) = definition.get("attributes").and_then(Json::as_object) {
                for (attribute, rule) in attributes {
                    let Some(rule) = rule.as_object() else {
                        continue;
                    };
                    blocks.push(linkml_field_block(
                        "linkml.attribute",
                        attribute,
                        rule,
                        &format!("classes.{name}.attributes.{attribute}"),
                        &mut doc.losses,
                    ));
                }
            }
            let known = [
                "description",
                "is_a",
                "class_uri",
                "title",
                "abstract",
                "slots",
                "slot_usage",
                "attributes",
            ];
            for key in definition.keys() {
                if !known.contains(&key.as_str()) {
                    doc.losses.push(Loss {
                        path: format!("classes.{name}.{key}"),
                        reason: format!(
                            "the LinkML class key `{key}` has no linkml.class slot; it is not carried"
                        ),
                    });
                }
            }
            doc.blocks.push(Block::Typed {
                type_value: "linkml.class".to_string(),
                id: None,
                title: Some(inline::quote_sel_string(name)),
                slots,
                blocks,
            });
        }
    }
    if let Some(slots_map) = object.get("slots").and_then(Json::as_object) {
        for (name, definition) in slots_map {
            let Some(definition) = definition.as_object() else {
                continue;
            };
            let block = linkml_field_block(
                "linkml.slot",
                name,
                definition,
                &format!("slots.{name}"),
                &mut doc.losses,
            );
            doc.blocks.push(block);
        }
    }
    if let Some(enums) = object.get("enums").and_then(Json::as_object) {
        for (name, definition) in enums {
            let Some(definition) = definition.as_object() else {
                continue;
            };
            let mut slots = Vec::new();
            if let Some(description) = definition.get("description").and_then(json_scalar) {
                slots.push((
                    "description".to_string(),
                    inline::quote_sel_string(&description),
                ));
            }
            let mut blocks = Vec::new();
            if let Some(values) = definition
                .get("permissible_values")
                .and_then(Json::as_object)
            {
                for (value, info) in values {
                    let mut value_slots = Vec::new();
                    if let Some(description) = info
                        .as_object()
                        .and_then(|info| info.get("description"))
                        .and_then(json_scalar)
                    {
                        value_slots.push((
                            "description".to_string(),
                            inline::quote_sel_string(&description),
                        ));
                    }
                    blocks.push(Block::Typed {
                        type_value: "linkml.permissible-value".to_string(),
                        id: None,
                        title: Some(inline::quote_sel_string(value)),
                        slots: value_slots,
                        blocks: Vec::new(),
                    });
                }
            }
            for key in definition.keys() {
                if !matches!(key.as_str(), "description" | "permissible_values") {
                    doc.losses.push(Loss {
                        path: format!("enums.{name}.{key}"),
                        reason: format!(
                            "the LinkML enum key `{key}` has no linkml.enum slot; it is not carried"
                        ),
                    });
                }
            }
            doc.blocks.push(Block::Typed {
                type_value: "linkml.enum".to_string(),
                id: None,
                title: Some(inline::quote_sel_string(name)),
                slots,
                blocks,
            });
        }
    }
    if let Some(types) = object.get("types").and_then(Json::as_object) {
        for (name, definition) in types {
            let Some(definition) = definition.as_object() else {
                continue;
            };
            let block = linkml_field_block(
                "linkml.type",
                name,
                definition,
                &format!("types.{name}"),
                &mut doc.losses,
            );
            doc.blocks.push(block);
        }
    }
    Ok(doc)
}

fn linkml_field_block(
    type_value: &str,
    name: &str,
    fields: &Map<String, Json>,
    path: &str,
    losses: &mut Vec<Loss>,
) -> Block {
    let known = [
        "range",
        "description",
        "required",
        "multivalued",
        "identifier",
        "pattern",
        "minimum_value",
        "maximum_value",
        "minimum_cardinality",
        "maximum_cardinality",
        "title",
        "base",
        "uri",
        "notes",
        "comments",
    ];
    let mut slots = Vec::new();
    for (key, value) in fields {
        if !known.contains(&key.as_str()) {
            losses.push(Loss {
                path: format!("{path}.{key}"),
                reason: format!(
                    "the LinkML field `{key}` has no slot on `{type_value}`; it is not carried"
                ),
            });
            continue;
        }
        let slot_name = key.replace('_', "-");
        match value {
            Json::String(text) => slots.push((slot_name, inline::quote_sel_string(text))),
            Json::Bool(flag) => slots.push((slot_name, flag.to_string())),
            Json::Number(number) => slots.push((slot_name, number.to_string())),
            Json::Array(items) => {
                if let Some(rendered) = json_list_literal(&Json::Array(items.clone())) {
                    slots.push((slot_name, rendered));
                }
            }
            _ => {}
        }
    }
    Block::Typed {
        type_value: type_value.to_string(),
        id: None,
        title: Some(inline::quote_sel_string(name)),
        slots,
        blocks: Vec::new(),
    }
}

fn json_scalar(value: &Json) -> Option<String> {
    match value {
        Json::String(text) => Some(text.clone()),
        Json::Number(number) => Some(number.to_string()),
        Json::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn json_list_literal(value: &Json) -> Option<String> {
    match value {
        Json::Array(items) => {
            let rendered: Vec<String> = items
                .iter()
                .filter_map(|item| match item {
                    Json::String(text) => Some(inline::quote_sel_string(text)),
                    Json::Number(number) => Some(number.to_string()),
                    Json::Bool(flag) => Some(flag.to_string()),
                    _ => None,
                })
                .collect();
            Some(format!("[{}]", rendered.join(", ")))
        }
        Json::String(text) => Some(format!("[{}]", inline::quote_sel_string(text))),
        _ => None,
    }
}

// --- export -----------------------------------------------------------------

/// Project a model graph to a LinkML schema YAML with its loss report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    let (schema, losses) = if document.root.type_value == "linkml.schema"
        || document.root.content.iter().any(
            |value| matches!(value, Value::Node(node) if node.type_value.starts_with("linkml.")),
        ) {
        write_linkml_document(document)
    } else {
        write_generated_schema(document)
    };
    let yaml =
        serde_yaml_ng::to_string(&schema).unwrap_or_else(|error| format!("id: error\n# {error}\n"));
    (yaml, losses)
}

fn write_linkml_document(document: &Document) -> (Json, Vec<Loss>) {
    let mut object = Map::new();
    let mut losses = Vec::new();
    for (slot, value) in &document.root.slots {
        match slot.as_str() {
            "schema-id" => {
                if let Some(text) = value_text(value) {
                    object.insert("id".to_string(), Json::String(text));
                }
            }
            "id" | "name" | "title" | "description" => {
                if let Some(text) = value_text(value) {
                    object.insert(slot.clone(), Json::String(text));
                }
            }
            "default-prefix" => {
                if let Some(text) = value_text(value) {
                    object.insert("default_prefix".to_string(), Json::String(text));
                }
            }
            "default-range" => {
                if let Some(text) = value_text(value) {
                    object.insert("default_range".to_string(), Json::String(text));
                }
            }
            "imports" => {
                if let Value::List(items) = value {
                    let imports: Vec<Json> = items
                        .iter()
                        .filter_map(value_text)
                        .map(Json::String)
                        .collect();
                    object.insert("imports".to_string(), Json::Array(imports));
                } else if let Some(text) = value_text(value) {
                    object.insert("imports".to_string(), json!([text]));
                }
            }
            "meta" | "prefixes" => {}
            other => losses.push(Loss {
                path: format!("document.{other}"),
                reason: format!("the linkml.schema slot `{other}` is not carried"),
            }),
        }
    }
    let mut prefixes = Map::new();
    let mut classes = Map::new();
    let mut slots = Map::new();
    let mut enums = Map::new();
    let mut types = Map::new();
    for value in &document.root.content {
        let Value::Node(node) = value else {
            continue;
        };
        let path = child_path("document", node);
        match node.type_value.as_str() {
            "linkml.prefix" => {
                let prefix = node
                    .slots
                    .get("title")
                    .and_then(value_text)
                    .or_else(|| node.id.clone())
                    .unwrap_or_default();
                if let Some(uri) = node.slots.get("uri").and_then(value_text) {
                    prefixes.insert(prefix, Json::String(uri));
                }
            }
            "linkml.class" => {
                let name = node
                    .slots
                    .get("title")
                    .and_then(value_text)
                    .or_else(|| node.id.clone())
                    .unwrap_or_default();
                let mut class = Map::new();
                for key in ["description", "is-a", "class-uri", "title"] {
                    if let Some(text) = node.slots.get(key).and_then(value_text) {
                        let json_key = if key == "is-a" {
                            "is_a".to_string()
                        } else {
                            key.replace('-', "_")
                        };
                        class.insert(json_key, Json::String(text));
                    }
                }
                if let Some(Value::Boolean(flag)) = node.slots.get("abstract") {
                    class.insert("abstract".to_string(), Json::Bool(*flag));
                }
                if let Some(Value::List(items)) = node.slots.get("slots") {
                    let names: Vec<Json> = items
                        .iter()
                        .filter_map(value_text)
                        .map(Json::String)
                        .collect();
                    class.insert("slots".to_string(), Json::Array(names));
                }
                let mut slot_usage = Map::new();
                let mut attributes = Map::new();
                for child in &node.content {
                    let Value::Node(child) = child else {
                        continue;
                    };
                    match child.type_value.as_str() {
                        "linkml.slot-usage" => {
                            let key = child
                                .slots
                                .get("title")
                                .and_then(value_text)
                                .or_else(|| child.id.clone())
                                .unwrap_or_default();
                            slot_usage
                                .insert(key, linkml_node_to_json(child, &mut losses, &path));
                        }
                        "linkml.attribute" => {
                            let key = child
                                .slots
                                .get("title")
                                .and_then(value_text)
                                .or_else(|| child.id.clone())
                                .unwrap_or_default();
                            attributes
                                .insert(key, linkml_node_to_json(child, &mut losses, &path));
                        }
                        other => losses.push(Loss {
                            path: child_path(&path, child),
                            reason: format!(
                                "a linkml.class carries slot-usage and attribute children; `{other}` is not carried"
                            ),
                        }),
                    }
                }
                if !slot_usage.is_empty() {
                    class.insert("slot_usage".to_string(), Json::Object(slot_usage));
                }
                if !attributes.is_empty() {
                    class.insert("attributes".to_string(), Json::Object(attributes));
                }
                classes.insert(name, Json::Object(class));
            }
            "linkml.slot" | "linkml.type" => {
                let name = node
                    .slots
                    .get("title")
                    .and_then(value_text)
                    .or_else(|| node.id.clone())
                    .unwrap_or_default();
                let json = linkml_node_to_json(node, &mut losses, &path);
                if node.type_value == "linkml.slot" {
                    slots.insert(name, json);
                } else {
                    types.insert(name, json);
                }
            }
            "linkml.enum" => {
                let name = node
                    .slots
                    .get("title")
                    .and_then(value_text)
                    .or_else(|| node.id.clone())
                    .unwrap_or_default();
                let mut enum_object = Map::new();
                if let Some(description) = node.slots.get("description").and_then(value_text) {
                    enum_object.insert("description".to_string(), Json::String(description));
                }
                let mut values = Map::new();
                for child in &node.content {
                    let Value::Node(child) = child else {
                        continue;
                    };
                    if child.type_value != "linkml.permissible-value" {
                        losses.push(Loss {
                            path: child_path(&path, child),
                            reason: format!(
                                "a linkml.enum carries linkml.permissible-value children; `{}` is not carried",
                                child.type_value
                            ),
                        });
                        continue;
                    }
                    let value_name = child
                        .slots
                        .get("title")
                        .and_then(value_text)
                        .or_else(|| child.id.clone())
                        .unwrap_or_default();
                    let info = linkml_node_to_json(child, &mut losses, &path);
                    values.insert(value_name, info);
                }
                enum_object.insert("permissible_values".to_string(), Json::Object(values));
                enums.insert(name, Json::Object(enum_object));
            }
            other => losses.push(Loss {
                path,
                reason: format!("a linkml.schema carries linkml.* nodes; `{other}` is not carried"),
            }),
        }
    }
    if !prefixes.is_empty() {
        object.insert("prefixes".to_string(), Json::Object(prefixes));
    }
    if !classes.is_empty() {
        object.insert("classes".to_string(), Json::Object(classes));
    }
    if !slots.is_empty() {
        object.insert("slots".to_string(), Json::Object(slots));
    }
    if !enums.is_empty() {
        object.insert("enums".to_string(), Json::Object(enums));
    }
    if !types.is_empty() {
        object.insert("types".to_string(), Json::Object(types));
    }
    (Json::Object(object), losses)
}

fn linkml_node_to_json(node: &Node, losses: &mut Vec<Loss>, parent: &str) -> Json {
    let mut object = Map::new();
    for (slot, value) in &node.slots {
        if slot == "title" {
            continue;
        }
        let json_key = match slot.as_str() {
            "is-a" => "is_a".to_string(),
            other => other.replace('-', "_"),
        };
        match value {
            Value::Text(text) => {
                object.insert(json_key, Json::String(text.clone()));
            }
            Value::Number(number) => {
                if let Some(number) = serde_json::Number::from_f64(*number) {
                    object.insert(json_key, Json::Number(number));
                }
            }
            Value::Boolean(flag) => {
                object.insert(json_key, Json::Bool(*flag));
            }
            Value::List(items) => {
                let values: Vec<Json> = items
                    .iter()
                    .filter_map(value_text)
                    .map(Json::String)
                    .collect();
                object.insert(json_key, Json::Array(values));
            }
            other => {
                if let Some(text) = value_text(other) {
                    object.insert(json_key, Json::String(text));
                } else {
                    losses.push(Loss {
                        path: format!("{parent}.{}", node.type_value),
                        reason: format!("the value of slot `{slot}` is not carried"),
                    });
                }
            }
        }
    }
    for value in &node.content {
        if let Value::Text(text) = value {
            if !text.trim().is_empty() {
                losses.push(Loss {
                    path: parent.to_string(),
                    reason: "the node content is not carried by a LinkML schema field".to_string(),
                });
            }
        }
    }
    Json::Object(object)
}

fn write_generated_schema(document: &Document) -> (Json, Vec<Loss>) {
    let mut losses = Vec::new();
    let mut prefixes = Map::new();
    prefixes.insert(
        "linkml".to_string(),
        Json::String("https://w3id.org/linkml/".to_string()),
    );
    prefixes.insert(
        "selagraph".to_string(),
        Json::String("https://www.selagraph.org/ns/selagraph#".to_string()),
    );
    let mut classes = Map::new();
    let mut enums = Map::new();
    let model = model_classes(document);
    if !model.is_empty() {
        for (module, class) in &model {
            for namespace in module.namespaces.values() {
                if let Some(uri) = &namespace.uri {
                    let prefix = namespace
                        .prefix
                        .clone()
                        .unwrap_or_else(|| namespace.name.clone());
                    prefixes.insert(prefix, Json::String(uri.clone()));
                }
            }
            let class_name = linkml_class_name(&class.name);
            let mut definition = Map::new();
            if let Some(description) = &class.description {
                if !description.trim().is_empty() {
                    definition.insert(
                        "description".to_string(),
                        Json::String(description.trim().to_string()),
                    );
                }
            }
            if let Some(parent) = &class.parent {
                let parent_name = if parent.contains('.') {
                    linkml_class_name(parent.rsplit('.').next().unwrap_or(parent))
                } else {
                    linkml_class_name(parent)
                };
                definition.insert("is_a".to_string(), Json::String(parent_name));
            }
            if class.is_abstract {
                definition.insert("abstract".to_string(), Json::Bool(true));
            }
            if !class.instances.is_empty() {
                losses.push(Loss {
                    path: format!("linkml.{}", class.type_value),
                    reason: format!(
                        "the {} named instances of the class are not LinkML schema constructs",
                        class.instances.len()
                    ),
                });
            }
            let mut attributes = Map::new();
            let slot_names: Vec<String> = if class.slot_order.is_empty() {
                class.slots.keys().cloned().collect()
            } else {
                class.slot_order.clone()
            };
            for slot_name in slot_names {
                let Some(slot) = class.slots.get(&slot_name) else {
                    continue;
                };
                let mut attribute = Map::new();
                if let Some(type_name) = &slot.type_name {
                    let target =
                        crate::interop::vocab::class_for_type_name(document, Some(type_name));
                    let range = match target {
                        Some(target) => linkml_class_name(&target.name),
                        None => linkml_range(type_name).to_string(),
                    };
                    attribute.insert("range".to_string(), Json::String(range));
                }
                if let Some(description) = &slot.description {
                    if !description.trim().is_empty() {
                        attribute.insert(
                            "description".to_string(),
                            Json::String(description.trim().to_string()),
                        );
                    }
                }
                if slot.required {
                    attribute.insert("required".to_string(), Json::Bool(true));
                }
                if slot.collection {
                    attribute.insert("multivalued".to_string(), Json::Bool(true));
                }
                if let Some(pattern) = &slot.pattern {
                    attribute.insert("pattern".to_string(), Json::String(pattern.clone()));
                }
                if let Some(minimum) = slot.bounds.minimum.and_then(serde_json::Number::from_f64) {
                    attribute.insert("minimum_value".to_string(), Json::Number(minimum));
                }
                if let Some(maximum) = slot.bounds.maximum.and_then(serde_json::Number::from_f64) {
                    attribute.insert("maximum_value".to_string(), Json::Number(maximum));
                }
                if slot.derive.is_some() {
                    losses.push(Loss {
                        path: format!("linkml.{}.{}", class.type_value, slot.name),
                        reason: "the derived slot expression has no LinkML schema equivalent"
                            .to_string(),
                    });
                }
                if !slot.values.is_empty() {
                    losses.push(Loss {
                        path: format!("linkml.{}.{}", class.type_value, slot.name),
                        reason: "the enumerated slot values are not emitted as a LinkML enum"
                            .to_string(),
                    });
                }
                if slot.const_value.is_some() {
                    losses.push(Loss {
                        path: format!("linkml.{}.{}", class.type_value, slot.name),
                        reason: "a constant slot value has no LinkML schema equivalent".to_string(),
                    });
                }
                if !class.field_mappings.is_empty() {
                    losses.push(Loss {
                        path: format!("linkml.{}", class.type_value),
                        reason: "the key-value field mappings are not LinkML schema constructs"
                            .to_string(),
                    });
                }
                attributes.insert(slot.name.clone(), Json::Object(attribute));
            }
            if !attributes.is_empty() {
                definition.insert("attributes".to_string(), Json::Object(attributes));
            }
            classes.insert(class_name, Json::Object(definition));
        }
        for module in document.vocabulary.modules.values() {
            for enumeration in module.enums.values() {
                let mut definition = Map::new();
                let mut values = Map::new();
                for value in &enumeration.values {
                    let mut info = Map::new();
                    if let Some(description) = &value.description {
                        if !description.trim().is_empty() {
                            info.insert(
                                "description".to_string(),
                                Json::String(description.trim().to_string()),
                            );
                        }
                    }
                    values.insert(value.name.clone(), Json::Object(info));
                }
                definition.insert("permissible_values".to_string(), Json::Object(values));
                enums.insert(
                    linkml_class_name(&enumeration.name),
                    Json::Object(definition),
                );
            }
        }
    } else {
        for (type_value, info) in instance_types(document) {
            let class_name =
                linkml_class_name(type_value.rsplit('.').next().unwrap_or(&type_value));
            let mut definition = Map::new();
            let mut attributes = Map::new();
            for slot in &info.slots {
                let mut attribute = Map::new();
                attribute.insert("range".to_string(), Json::String("string".to_string()));
                attributes.insert(slot.clone(), Json::Object(attribute));
            }
            if !attributes.is_empty() {
                definition.insert("attributes".to_string(), Json::Object(attributes));
            }
            classes.insert(class_name, Json::Object(definition));
        }
    }
    let mut schema = Map::new();
    schema.insert(
        "id".to_string(),
        Json::String("https://www.selagraph.org/ns/selagraph".to_string()),
    );
    schema.insert("name".to_string(), Json::String("selagraph".to_string()));
    schema.insert(
        "default_prefix".to_string(),
        Json::String("selagraph".to_string()),
    );
    schema.insert(
        "default_range".to_string(),
        Json::String("string".to_string()),
    );
    schema.insert("prefixes".to_string(), Json::Object(prefixes));
    schema.insert(
        "imports".to_string(),
        Json::Array(vec![Json::String("linkml:types".to_string())]),
    );
    schema.insert("classes".to_string(), Json::Object(classes));
    if !enums.is_empty() {
        schema.insert("enums".to_string(), Json::Object(enums));
    }
    losses.push(Loss {
        path: "document".to_string(),
        reason:
            "the LinkML schema describes the classes and slots of the vocabulary or of the document's types; instance content is not emitted"
                .to_string(),
    });
    (Json::Object(schema), losses)
}

fn linkml_class_name(name: &str) -> String {
    let mut out = String::new();
    let mut uppercase = true;
    for character in name.chars() {
        if character == '-' || character == '_' || character == ' ' {
            uppercase = true;
        } else if uppercase {
            out.extend(character.to_uppercase());
            uppercase = false;
        } else {
            out.push(character);
        }
    }
    if out.is_empty() {
        "Class".to_string()
    } else {
        out
    }
}

fn linkml_range(type_name: &str) -> &'static str {
    match type_name.trim().to_ascii_lowercase().as_str() {
        "string" | "text" | "name" => "string",
        "integer" | "int" | "natural" | "positiveinteger" => "integer",
        "number" | "decimal" | "float" | "double" | "quantity" => "decimal",
        "boolean" | "bool" => "boolean",
        "date" => "date",
        "datetime" => "datetime",
        "time" => "time",
        "anyuri" | "uri" | "iri" => "uri",
        _ => "string",
    }
}

/// The exported LinkML class map used by the adapter's tests and documented
/// fidelity: the classes, slots and enums of a generated schema, keyed by
/// name.
pub fn generated_class_names(document: &Document) -> BTreeMap<String, Vec<String>> {
    let (schema, _) = write_generated_schema(document);
    let mut out = BTreeMap::new();
    if let Some(classes) = schema.get("classes").and_then(Json::as_object) {
        for (name, definition) in classes {
            let slots = definition
                .get("attributes")
                .and_then(Json::as_object)
                .map(|attributes| attributes.keys().cloned().collect())
                .unwrap_or_default();
            out.insert(name.clone(), slots);
        }
    }
    out
}

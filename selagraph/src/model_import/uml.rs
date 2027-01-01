//! UML/XMI schema import (Extension 1, *Schema import*).
//!
//! A UML class model serialized as XMI is read into the derived model: every
//! `uml:Class`, `uml:Interface` and `uml:DataType` becomes a class,
//! `ownedAttribute` elements become slots with their type and multiplicity,
//! `generalization` becomes a class parent, and `uml:Enumeration` becomes an
//! LML enum. Operations, associations and other constructs with no LML
//! equivalent are recorded as annotations on the derived class (Extension 1,
//! *Schema import*, SHALL 3).

use std::collections::{BTreeMap, BTreeSet};

use super::*;

#[derive(Debug, Clone)]
struct XmiAttribute {
    name: String,
    type_ref: Option<String>,
    collection: bool,
    required: bool,
    annotations: Vec<String>,
}

#[derive(Debug, Clone)]
struct XmiClass {
    id: Option<String>,
    name: String,
    parent_ref: Option<String>,
    attributes: Vec<XmiAttribute>,
    annotations: Vec<String>,
    description: Option<String>,
    is_abstract: bool,
}

#[derive(Debug, Clone)]
struct XmiEnum {
    id: Option<String>,
    name: String,
    values: Vec<String>,
}

#[derive(Debug, Default)]
struct XmiModel {
    classes: Vec<XmiClass>,
    enums: Vec<XmiEnum>,
    primitives: BTreeMap<String, String>,
    annotations: Vec<String>,
}

fn xmi_id(element: &Element) -> Option<String> {
    element
        .attributes
        .iter()
        .find(|(key, _)| key.as_str() == "xmi:id" || key.ends_with(":id") || key.as_str() == "id")
        .map(|(_, value)| value.clone())
}

fn xmi_type_ref(element: &Element) -> Option<String> {
    element.attributes.get("type").cloned().or_else(|| {
        element
            .attributes
            .iter()
            .find(|(key, _)| key.as_str() != "xmi:type" && key.ends_with(":type"))
            .map(|(_, value)| value.clone())
    })
}

fn local_after_colon(value: &str) -> &str {
    value
        .rsplit_once(':')
        .map(|(_, local)| local)
        .unwrap_or(value)
}

fn xmi_element_kind(element: &Element) -> Option<&str> {
    match element.local_name() {
        "Class" => Some("Class"),
        "Interface" => Some("Interface"),
        "DataType" => Some("DataType"),
        "PrimitiveType" => Some("PrimitiveType"),
        "Enumeration" => Some("Enumeration"),
        "Association" => Some("Association"),
        "packagedElement" | "nestedClassifier" | "ownedClassifier" | "ownedMember" => {
            let type_name = element
                .attributes
                .iter()
                .find(|(key, _)| key.as_str() == "xmi:type" || key.ends_with(":type"))
                .map(|(_, value)| local_after_colon(value).to_string());
            match type_name.as_deref() {
                Some("Class") => Some("Class"),
                Some("Interface") => Some("Interface"),
                Some("DataType") => Some("DataType"),
                Some("PrimitiveType") => Some("PrimitiveType"),
                Some("Enumeration") => Some("Enumeration"),
                Some("Association") => Some("Association"),
                _ => None,
            }
        }
        _ => None,
    }
}

fn xmi_multiplicity(element: &Element) -> (bool, bool) {
    let mut lower: u32 = 1;
    let mut upper: Option<u32> = Some(1);
    for child in &element.children {
        match child.local_name() {
            "lowerValue" => {
                if let Some(value) = child.attribute("value") {
                    lower = value.trim().parse().unwrap_or(0);
                }
            }
            "upperValue" => {
                if let Some(value) = child.attribute("value") {
                    let trimmed = value.trim();
                    upper = if trimmed == "*"
                        || trimmed == "-1"
                        || trimmed.eq_ignore_ascii_case("unbounded")
                    {
                        None
                    } else {
                        trimmed.parse().ok().or(Some(1))
                    };
                }
            }
            _ => {}
        }
    }
    let collection = upper.is_none_or(|upper| upper > 1);
    let required = lower > 0;
    (collection, required)
}

fn walk_xmi(element: &Element, model: &mut XmiModel) {
    if matches!(
        element.local_name(),
        "packagedElement" | "nestedClassifier" | "ownedClassifier" | "ownedMember"
    ) && xmi_element_kind(element).is_none()
    {
        let type_name = element
            .attributes
            .iter()
            .find(|(key, _)| key.as_str() == "xmi:type" || key.ends_with(":type"))
            .map(|(_, value)| local_after_colon(value).to_string())
            .unwrap_or_default();
        if !type_name.is_empty() && !matches!(type_name.as_str(), "Package" | "Model") {
            let name = element.attribute("name").unwrap_or("").trim();
            model.annotations.push(format!(
                "the UML `{type_name}` `{name}` has no LML equivalent; its nested declarations are visited"
            ));
        }
        if type_name == "Package" || type_name == "Model" {
            let _ = type_name;
        }
    }
    match xmi_element_kind(element) {
        Some("Class") | Some("Interface") | Some("DataType") => {
            let name = element.attribute("name").unwrap_or("").trim().to_string();
            if name.is_empty() {
                model.annotations.push(format!(
                    "the UML {} declares no name and is not derived",
                    local_after_colon(element.local_name())
                ));
            } else {
                let mut class = XmiClass {
                    id: xmi_id(element),
                    name: name.clone(),
                    parent_ref: None,
                    attributes: Vec::new(),
                    annotations: Vec::new(),
                    description: None,
                    is_abstract: element.attribute("isAbstract") == Some("true"),
                };
                for child in &element.children {
                    match child.local_name() {
                        "ownedAttribute" | "attribute" | "ownedEnd" => {
                            let attr_name =
                                child.attribute("name").unwrap_or("").trim().to_string();
                            if attr_name.is_empty() {
                                continue;
                            }
                            let (collection, required) = xmi_multiplicity(child);
                            let mut annotations = Vec::new();
                            if child.attribute("isDerived") == Some("true")
                                || child.attribute("isDerivedUnion") == Some("true")
                            {
                                annotations.push(format!(
                                    "the attribute `{attr_name}` is derived, which has no LML equivalent"
                                ));
                            }
                            if child.attribute("aggregation") == Some("composite") {
                                annotations.push(format!(
                                    "the attribute `{attr_name}` is a composite aggregation, which has no LML equivalent"
                                ));
                            }
                            for (field, label) in [
                                ("defaultValue", "default value"),
                                ("isStatic", "static flag"),
                                ("isReadOnly", "read-only flag"),
                                ("isOrdered", "ordered flag"),
                                ("isUnique", "unique flag"),
                                ("visibility", "visibility"),
                            ] {
                                if child.attribute(field).is_some() {
                                    annotations.push(format!(
                                        "the {label} of attribute `{attr_name}` has no LML equivalent"
                                    ));
                                }
                            }
                            for grandchild in &child.children {
                                if !matches!(grandchild.local_name(), "lowerValue" | "upperValue") {
                                    annotations.push(format!(
                                        "the UML construct `{}` on attribute `{attr_name}` has no LML equivalent",
                                        grandchild.local_name()
                                    ));
                                }
                            }
                            class.attributes.push(XmiAttribute {
                                name: attr_name,
                                type_ref: xmi_type_ref(child),
                                collection,
                                required,
                                annotations,
                            });
                        }
                        "ownedOperation" => {
                            let operation = child.attribute("name").unwrap_or("").trim();
                            class
                                .annotations
                                .push(format!("the operation `{operation}` has no LML equivalent"));
                            for parameter in &child.children {
                                if matches!(parameter.local_name(), "ownedParameter" | "parameter")
                                {
                                    class.annotations.push(format!(
                                        "the parameter `{}` of operation `{operation}` has no LML equivalent",
                                        parameter.attribute("name").unwrap_or("").trim()
                                    ));
                                }
                            }
                        }
                        "generalization" => {
                            if let Some(general) = child.attribute("general") {
                                class.parent_ref = Some(general.to_string());
                            } else {
                                class.annotations.push(format!(
                                    "a generalization of `{name}` declares no `general` and is not derived"
                                ));
                            }
                        }
                        "ownedComment" => {
                            let body = element_text(child);
                            if !body.is_empty() && class.description.is_none() {
                                class.description = Some(body);
                            }
                        }
                        "ownedRule" => {
                            let rule_name = child.attribute("name").unwrap_or("").trim();
                            class.annotations.push(format!(
                                "the constraint `{rule_name}` of `{name}` has no LML equivalent"
                            ));
                        }
                        other => {
                            class.annotations.push(format!(
                                "the UML construct `{other}` on `{name}` has no LML equivalent"
                            ));
                        }
                    }
                }
                model.classes.push(class);
            }
        }
        Some("Enumeration") => {
            let name = element.attribute("name").unwrap_or("").trim().to_string();
            if !name.is_empty() {
                let mut values = Vec::new();
                for child in &element.children {
                    if child.local_name() == "ownedLiteral" {
                        if let Some(value) = child.attribute("name") {
                            let trimmed = value.trim();
                            if !trimmed.is_empty() {
                                values.push(trimmed.to_string());
                            }
                        }
                    }
                }
                model.enums.push(XmiEnum {
                    id: xmi_id(element),
                    name,
                    values,
                });
            }
        }
        Some("PrimitiveType") => {
            if let (Some(id), Some(name)) = (xmi_id(element), element.attribute("name")) {
                model
                    .primitives
                    .insert(id, uml_scalar_type(name).to_string());
            }
        }
        Some("Association") => {
            let name = element
                .attribute("name")
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or("(unnamed)");
            model
                .annotations
                .push(format!("the association `{name}` has no LML equivalent"));
        }
        _ => {}
    }
    for child in &element.children {
        walk_xmi(child, model);
    }
}

fn uml_scalar_type(name: &str) -> &'static str {
    let local = local_after_colon(name);
    match local.to_ascii_lowercase().as_str() {
        "integer" | "int" | "int64" | "long" | "short" | "byte" | "unsignedint"
        | "positiveinteger" => "Integer",
        "real" | "float" | "double" | "decimal" | "number" => "Number",
        "boolean" | "bool" => "Boolean",
        _ => "String",
    }
}

fn element_text(element: &Element) -> String {
    let mut text = String::new();
    for node in &element.nodes {
        match node {
            crate::data::xml::XmlNode::Text(chunk) => text.push_str(chunk),
            crate::data::xml::XmlNode::Element(child) => text.push_str(&element_text(child)),
        }
    }
    text.trim().to_string()
}

fn is_uml_primitive(name: &str) -> bool {
    let local = local_after_colon(name);
    matches!(
        local.to_ascii_lowercase().as_str(),
        "integer"
            | "int"
            | "int64"
            | "long"
            | "short"
            | "byte"
            | "unsignedint"
            | "positiveinteger"
            | "real"
            | "float"
            | "double"
            | "decimal"
            | "number"
            | "boolean"
            | "bool"
            | "string"
            | "char"
            | "date"
            | "datetime"
            | "time"
            | "anyuri"
    )
}

pub(super) fn derive_xmi(location: &str, text: &str) -> Result<DerivedModel, Vec<Diagnostic>> {
    let root = crate::data::xml::parse(text).map_err(|error| {
        vec![schema_diagnostic(
            location,
            format!("the UML/XMI schema does not load: {error}"),
        )]
    })?;
    let local = root.local_name();
    if !matches!(
        local,
        "XMI" | "Model" | "Package" | "Class" | "packagedElement"
    ) {
        return Err(vec![schema_diagnostic(
            location,
            format!("the XML root `{local}` is not a UML/XMI model"),
        )]);
    }
    let mut model = XmiModel::default();
    walk_xmi(&root, &mut model);
    if model.classes.is_empty() {
        return Err(vec![schema_diagnostic(
            location,
            "the UML/XMI schema declares no class to derive a class from".to_string(),
        )]);
    }
    // Unique names for classes and enumerations.
    let mut used = BTreeSet::new();
    let mut unique = |base: &str, fallback: &str| {
        let base = sanitize_name(base, fallback);
        if used.insert(base.clone()) {
            return base;
        }
        for index in 2.. {
            let candidate = format!("{base}_{index}");
            if used.insert(candidate.clone()) {
                return candidate;
            }
        }
        unreachable!("the loop returns a unique name")
    };
    let mut class_names: BTreeMap<String, String> = BTreeMap::new();
    let mut enum_names: BTreeMap<String, String> = BTreeMap::new();
    let mut id_names: BTreeMap<String, String> = BTreeMap::new();
    for class in &model.classes {
        let name = unique(&class.name, "Class");
        class_names.insert(class.name.clone(), name.clone());
        if let Some(id) = &class.id {
            id_names.insert(id.clone(), name);
        }
    }
    let mut enums = Vec::new();
    for enumeration in &model.enums {
        let name = unique(&enumeration.name, "Enum");
        enum_names.insert(enumeration.name.clone(), name.clone());
        if let Some(id) = &enumeration.id {
            id_names.insert(id.clone(), name.clone());
        }
        enums.push(DerivedEnum {
            name,
            description: None,
            values: enumeration.values.clone(),
        });
    }
    for (id, scalar) in &model.primitives {
        id_names.insert(id.clone(), scalar.clone());
    }
    let mut classes = Vec::new();
    for class in &model.classes {
        let name = class_names
            .get(&class.name)
            .cloned()
            .unwrap_or_else(|| sanitize_name(&class.name, "Class"));
        let parent = class.parent_ref.as_ref().and_then(|general| {
            if let Some(mapped) = id_names.get(general) {
                if class_names.values().any(|candidate| candidate == mapped) {
                    return Some(mapped.clone());
                }
            }
            class_names
                .iter()
                .find(|(candidate, _)| candidate.eq_ignore_ascii_case(general))
                .map(|(_, mapped)| mapped.clone())
                .or_else(|| {
                    model
                        .classes
                        .iter()
                        .find(|candidate| candidate.id.as_deref() == Some(general.as_str()))
                        .and_then(|candidate| class_names.get(&candidate.name).cloned())
                })
        });
        let mut annotations = class.annotations.clone();
        if let Some(parent_ref) = &class.parent_ref {
            if parent.is_none() {
                annotations.push(format!(
                    "the generalization `{parent_ref}` resolves to no class in the schema"
                ));
            }
        }
        let mut slots = Vec::new();
        for attribute in &class.attributes {
            let slot_name = sanitize_slot_name(&attribute.name);
            if slot_name != attribute.name {
                push_unique(
                    &mut annotations,
                    format!(
                        "the attribute `{}` was renamed to `{slot_name}` for LML",
                        attribute.name
                    ),
                );
            }
            let type_name = resolve_xmi_type(
                attribute.type_ref.as_deref(),
                &id_names,
                &class_names,
                &enum_names,
                &model,
                &mut annotations,
                &attribute.name,
            );
            for annotation in &attribute.annotations {
                push_unique(&mut annotations, annotation.clone());
            }
            slots.push(DerivedSlot {
                name: slot_name,
                type_name,
                required: attribute.required,
                collection: attribute.collection,
                ..Default::default()
            });
        }
        classes.push(DerivedClass {
            name,
            parent,
            description: class.description.clone(),
            annotations,
            slots,
            is_abstract: class.is_abstract,
            closed: false,
        });
    }
    if let Some(first) = classes.first_mut() {
        for annotation in model.annotations {
            push_unique(&mut first.annotations, annotation);
        }
    }
    Ok(DerivedModel {
        uri: None,
        classes,
        enums,
    })
}

fn resolve_xmi_type(
    type_ref: Option<&str>,
    id_names: &BTreeMap<String, String>,
    class_names: &BTreeMap<String, String>,
    enum_names: &BTreeMap<String, String>,
    _model: &XmiModel,
    annotations: &mut Vec<String>,
    attribute: &str,
) -> String {
    let Some(type_ref) = type_ref else {
        return "String".to_string();
    };
    if let Some(mapped) = id_names.get(type_ref) {
        return mapped.clone();
    }
    if let Some(mapped) = class_names
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(type_ref))
        .map(|(_, mapped)| mapped.clone())
    {
        return mapped;
    }
    if let Some(mapped) = enum_names
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(type_ref))
        .map(|(_, mapped)| mapped.clone())
    {
        return mapped;
    }
    if is_uml_primitive(type_ref) {
        return uml_scalar_type(type_ref).to_string();
    }
    push_unique(
        annotations,
        format!(
            "the type `{type_ref}` of attribute `{attribute}` resolves to no type in the schema; the slot is `String`"
        ),
    );
    "String".to_string()
}

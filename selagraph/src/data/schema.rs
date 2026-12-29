//! Schema validation of data blocks (Extension 2, *Data with a schema*).
//!
//! A data block validated against a JSON Schema reads the schema as a JSON
//! value and checks `type`, `pattern`, `enum`, `required`, `properties`,
//! `additionalProperties`, `items` and local `$ref`s. One validated against
//! an XML Schema reads the schema as XML and checks the declared element, its
//! sequence of children and the patterns of the named simple types.

use std::collections::BTreeMap;

use serde_json::Value as Json;

use super::xml::{self, Element};

/// A violation of a schema: the slot the value belongs to, the value and a
/// message naming the constraint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// The slot the violating value belongs to, where it names one.
    pub slot: Option<String>,
    /// The violating value, where one is stated.
    pub value: Option<String>,
    /// The message, naming the slot and the constraint.
    pub message: String,
}

/// Validate `data` against the JSON Schema `schema_text`.
pub fn validate_json_schema(schema_text: &str, data: &Json) -> Result<Vec<Violation>, String> {
    let schema: Json = serde_json::from_str(schema_text)
        .map_err(|error| format!("the schema does not load: {error}"))?;
    let mut violations = Vec::new();
    validate_json(&schema, &schema, data, "", &mut violations);
    Ok(violations)
}

fn validate_json(schema: &Json, root: &Json, value: &Json, path: &str, out: &mut Vec<Violation>) {
    let schema = match schema.get("$ref").and_then(Json::as_str) {
        Some(reference) => match resolve_reference(root, reference) {
            Some(resolved) => resolved,
            None => {
                out.push(Violation {
                    slot: slot_name(path),
                    value: None,
                    message: format!(
                        "`{}`: the schema reference `{reference}` resolves to no definition",
                        display_path(path)
                    ),
                });
                return;
            }
        },
        None => schema,
    };
    if let Some(expected) = schema.get("type").and_then(Json::as_str) {
        if !has_type(value, expected) {
            out.push(Violation {
                slot: slot_name(path),
                value: Some(render_json(value)),
                message: format!(
                    "`{}`: the schema requires a {expected}, got {}",
                    display_path(path),
                    json_kind(value)
                ),
            });
            return;
        }
    }
    if let Some(pattern) = schema.get("pattern").and_then(Json::as_str) {
        if let Some(text) = value.as_str() {
            match regex::Regex::new(pattern) {
                Ok(regex) => {
                    if !regex.is_match(text) {
                        out.push(Violation {
                            slot: slot_name(path),
                            value: Some(text.to_string()),
                            message: format!(
                                "`{}`: `{text}` does not match the pattern `{pattern}`",
                                display_path(path)
                            ),
                        });
                    }
                }
                Err(error) => out.push(Violation {
                    slot: slot_name(path),
                    value: None,
                    message: format!("the schema pattern `{pattern}` does not compile: {error}"),
                }),
            }
        }
    }
    if let Some(enumeration) = schema.get("enum").and_then(Json::as_array) {
        if !enumeration.iter().any(|candidate| candidate == value) {
            out.push(Violation {
                slot: slot_name(path),
                value: Some(render_json(value)),
                message: format!(
                    "`{}`: {} is not one of the permitted values",
                    display_path(path),
                    render_json(value)
                ),
            });
        }
    }
    if let Some(object) = value.as_object() {
        if let Some(required) = schema.get("required").and_then(Json::as_array) {
            for item in required {
                if let Some(name) = item.as_str() {
                    if !object.contains_key(name) {
                        let child = join_path(path, name);
                        out.push(Violation {
                            slot: Some(name.to_string()),
                            value: None,
                            message: format!(
                                "`{}`: the required property `{name}` is missing",
                                display_path(&child)
                            ),
                        });
                    }
                }
            }
        }
        let properties = schema.get("properties").and_then(Json::as_object);
        if let Some(properties) = properties {
            for (key, property_schema) in properties {
                if let Some(property_value) = object.get(key) {
                    validate_json(
                        property_schema,
                        root,
                        property_value,
                        &join_path(path, key),
                        out,
                    );
                }
            }
        }
        match schema.get("additionalProperties") {
            Some(Json::Bool(false)) => {
                for key in object.keys() {
                    if !properties.is_some_and(|properties| properties.contains_key(key)) {
                        let child = join_path(path, key);
                        out.push(Violation {
                            slot: Some(key.clone()),
                            value: Some(render_json(&object[key])),
                            message: format!(
                                "`{}`: `{key}` is not declared by the schema",
                                display_path(&child)
                            ),
                        });
                    }
                }
            }
            Some(additional) if additional.is_object() => {
                for (key, property_value) in object {
                    if !properties.is_some_and(|properties| properties.contains_key(key)) {
                        validate_json(additional, root, property_value, &join_path(path, key), out);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(items) = value.as_array() {
        if let Some(item_schema) = schema.get("items") {
            for (index, item) in items.iter().enumerate() {
                validate_json(item_schema, root, item, &format!("{path}[{index}]"), out);
            }
        }
    }
}

fn resolve_reference<'a>(root: &'a Json, reference: &str) -> Option<&'a Json> {
    let pointer = reference.strip_prefix('#')?;
    if pointer.is_empty() {
        return Some(root);
    }
    root.pointer(pointer)
}

fn has_type(value: &Json, expected: &str) -> bool {
    match expected {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => {
            value.is_i64()
                || value.is_u64()
                || value.as_f64().is_some_and(|number| number.fract() == 0.0)
        }
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn json_kind(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "a boolean",
        Json::Number(_) => "a number",
        Json::String(_) => "a string",
        Json::Array(_) => "an array",
        Json::Object(_) => "an object",
    }
}

fn render_json(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn join_path(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn display_path(path: &str) -> &str {
    if path.is_empty() {
        "(root)"
    } else {
        path
    }
}

fn slot_name(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let segment = path.rsplit('.').next().unwrap_or(path);
    Some(segment.split('[').next().unwrap_or(segment).to_string())
}

/// Validate `data` against the XML Schema `schema_text` (XSD).
pub fn validate_xsd(schema_text: &str, data: &Element) -> Result<Vec<Violation>, String> {
    let schema =
        xml::parse(schema_text).map_err(|error| format!("the schema does not load: {error}"))?;
    if schema.local_name() != "schema" {
        return Err("the schema root is not an XML Schema element".to_string());
    }
    let mut violations = Vec::new();
    let mut simple_types: BTreeMap<String, String> = BTreeMap::new();
    for child in &schema.children {
        if child.local_name() == "simpleType" {
            if let (Some(name), Some(pattern)) = (child.attribute("name"), xsd_pattern(child)) {
                simple_types.insert(name.to_string(), pattern);
            }
        }
    }
    let declaration = schema
        .children
        .iter()
        .filter(|child| child.local_name() == "element")
        .find(|child| child.attribute("name") == Some(data.local_name()));
    let Some(declaration) = declaration else {
        violations.push(Violation {
            slot: None,
            value: Some(data.local_name().to_string()),
            message: format!("the schema declares no element `{}`", data.local_name()),
        });
        return Ok(violations);
    };
    let Some(complex) = declaration.child("complexType") else {
        return Ok(violations);
    };
    let Some(sequence) = complex.child("sequence") else {
        return Ok(violations);
    };
    let declared: Vec<&Element> = sequence
        .children
        .iter()
        .filter(|child| child.local_name() == "element")
        .collect();
    for expected in &declared {
        let Some(name) = expected.attribute("name") else {
            continue;
        };
        let Some(actual) = data
            .children
            .iter()
            .find(|child| child.local_name() == name)
        else {
            violations.push(Violation {
                slot: Some(name.to_string()),
                value: None,
                message: format!("`{name}` is required by the schema and is missing"),
            });
            continue;
        };
        let text = actual.text();
        let pattern = expected
            .attribute("type")
            .and_then(|type_name| simple_types.get(type_name).cloned())
            .or_else(|| expected.child("simpleType").and_then(xsd_pattern));
        if let Some(pattern) = pattern {
            validate_pattern(&pattern, text, name, &mut violations);
        }
    }
    for actual in &data.children {
        if !declared
            .iter()
            .any(|expected| expected.attribute("name") == Some(actual.local_name()))
        {
            violations.push(Violation {
                slot: Some(actual.local_name().to_string()),
                value: Some(actual.text().to_string()),
                message: format!("`{}` is not declared by the schema", actual.local_name()),
            });
        }
    }
    Ok(violations)
}

fn xsd_pattern(simple: &Element) -> Option<String> {
    let restriction = simple.child("restriction")?;
    let pattern = restriction.child("pattern")?;
    pattern.attribute("value").map(str::to_string)
}

fn validate_pattern(pattern: &str, text: &str, slot: &str, violations: &mut Vec<Violation>) {
    let anchored = format!("^(?:{pattern})$");
    match regex::Regex::new(&anchored) {
        Ok(regex) => {
            if !regex.is_match(text) {
                violations.push(Violation {
                    slot: Some(slot.to_string()),
                    value: Some(text.to_string()),
                    message: format!("`{slot}`: `{text}` does not match the pattern `{pattern}`"),
                });
            }
        }
        Err(error) => violations.push(Violation {
            slot: Some(slot.to_string()),
            value: None,
            message: format!("the schema pattern `{pattern}` does not compile: {error}"),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_schema_reports_a_value_of_the_wrong_type() {
        let schema = r##"{
            "type": "object",
            "properties": {
                "mass": {"$ref": "#/$defs/quantity"},
                "moisture": {"$ref": "#/$defs/quantity"}
            },
            "required": ["mass", "moisture"],
            "additionalProperties": false,
            "$defs": {
                "quantity": {
                    "type": "string",
                    "pattern": "^[0-9]+(\\.[0-9]+)?( ± [0-9]+(\\.[0-9]+)?)? [^ ]+$"
                }
            }
        }"##;
        let valid: Json =
            serde_json::from_str(r#"{"mass": "2.5 µg", "moisture": "15 %"}"#).unwrap();
        assert!(validate_json_schema(schema, &valid).unwrap().is_empty());
        let invalid: Json = serde_json::from_str(r#"{"mass": "2.5 µg", "moisture": 15}"#).unwrap();
        let violations = validate_json_schema(schema, &invalid).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].slot.as_deref(), Some("moisture"));
    }

    #[test]
    fn an_xsd_schema_accepts_valid_values_and_rejects_a_bad_pattern() {
        let schema = r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" elementFormDefault="qualified">
  <xs:element name="sample">
    <xs:complexType>
      <xs:sequence>
        <xs:element name="mass" type="quantity"/>
        <xs:element name="moisture" type="quantity"/>
      </xs:sequence>
    </xs:complexType>
  </xs:element>
  <xs:simpleType name="quantity">
    <xs:restriction base="xs:string">
      <xs:pattern value="[0-9]+(\.[0-9]+)?( ± [0-9]+(\.[0-9]+)?)? [^ ]+"/>
    </xs:restriction>
  </xs:simpleType>
</xs:schema>"#;
        let valid =
            xml::parse("<sample><mass>2.5 µg</mass><moisture>15 %</moisture></sample>").unwrap();
        assert!(validate_xsd(schema, &valid).unwrap().is_empty());
        let invalid =
            xml::parse("<sample><mass>2.5</mass><moisture>15 %</moisture></sample>").unwrap();
        let violations = validate_xsd(schema, &invalid).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].slot.as_deref(), Some("mass"));
    }
}

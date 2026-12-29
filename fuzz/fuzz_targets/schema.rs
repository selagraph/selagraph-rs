#![no_main]

//! Fuzz target `schema`: the data schema validators — the JSON Schema
//! validator, the XSD validator and the XML reader they share.
//!
//! The input is read as schema text and validated against `null`; a text that
//! parses as JSON is also fed to the validator as its own schema and data,
//! and a text that parses as XML is validated against itself and against the
//! fixed XSD below, so the validator's constraint paths run over arbitrary
//! data shapes.

use libfuzzer_sys::fuzz_target;
use serde_json::Value as Json;

use selagraph::data::schema::{validate_json_schema, validate_xsd};
use selagraph::data::xml;

const FIXED_JSON_SCHEMA: &str = r#"{"type":"object","required":["id","n"],"properties":{"id":{"type":"string","pattern":"^[a-z]+$"},"n":{"type":"number"},"tags":{"type":"array","items":{"type":"string"}}},"additionalProperties":false,"definitions":{"item":{"type":"object","required":["id"]}}}"#;

const FIXED_XSD: &str = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"><xs:simpleType name="code"><xs:restriction base="xs:string"><xs:pattern value="[A-Z]{2}-[0-9]+"/></xs:restriction></xs:simpleType><xs:element name="sample"><xs:complexType><xs:sequence><xs:element name="mass" type="xs:decimal"/><xs:element name="code" type="code"/></xs:sequence></xs:complexType></xs:element></xs:schema>"#;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    let _ = validate_json_schema(&text, &Json::Null);
    if let Ok(json) = serde_json::from_str::<Json>(&text) {
        let _ = validate_json_schema(&text, &json);
        let _ = validate_json_schema(FIXED_JSON_SCHEMA, &json);
    }
    let _ = xml::parse(&text);
    if let Ok(element) = xml::parse(&text) {
        let _ = validate_xsd(&text, &element);
        let _ = validate_xsd(FIXED_XSD, &element);
    }
});

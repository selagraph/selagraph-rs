//! Schema import coverage tests (selagraph/selagraph-rs#182): explicit
//! diagnostics/annotations for the unsupported constructs of RELAX NG,
//! EXPRESS and UML/XMI, the mapped constructs (RNC data facets, EXPRESS
//! collection bounds), and every Extension 1 JSON Schema keyword that is
//! enforced or diagnosed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use selagraph::core::{Document, Value};
use selagraph::{eval, materialize, parser};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempModel {
    dir: PathBuf,
}

impl TempModel {
    fn with_files(files: &[(&str, &str)]) -> Self {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-schema-coverage-{}-{unique}",
            std::process::id()
        ));
        for (path, contents) in files {
            let path = dir.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("the directory is created");
            }
            std::fs::write(&path, contents).expect("the file is written");
        }
        TempModel { dir }
    }

    fn base(&self) -> &Path {
        &self.dir
    }

    fn parse(&self, document: &str) -> Result<Document, Vec<selagraph::Diagnostic>> {
        parser::parse_with_base(document, Some(self.base()))
    }
}

impl Drop for TempModel {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

fn codes(diagnostics: &[selagraph::Diagnostic]) -> Vec<&str> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

fn annotations(document: &Document, type_value: &str) -> Vec<String> {
    let described =
        eval::evaluate_expression(document, &format!("model.describe(\"{type_value}\")"))
            .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    match description.get("annotations") {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::Text(text) => Some(text.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn has_annotation(document: &Document, type_value: &str, needle: &str) -> bool {
    annotations(document, type_value)
        .iter()
        .any(|annotation| annotation.contains(needle))
}

// --- JSON Schema ------------------------------------------------------------

#[test]
fn json_schema_unevaluated_properties_false_is_enforced() {
    let schema = r#"{
  "title": "closed",
  "type": "object",
  "properties": {"name": {"type": "string"}},
  "unevaluatedProperties": false
}"#;
    let model = TempModel::with_files(&[("schemas/closed.schema.json", schema)]);
    let valid = model
        .parse("use closed from \"schemas/closed.schema.json\"\n\n{\ntype: closed.closed\nname: ok\n}\n")
        .expect("the declared slot is admitted");
    let class = valid
        .vocabulary
        .module("closed")
        .and_then(|module| module.class("closed"))
        .expect("the class");
    assert!(class.closed);
    let list = annotations(&valid, "closed.closed");
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("unevaluatedProperties")),
        "{list:?}"
    );
    assert!(
        !list
            .iter()
            .any(|annotation| annotation.contains("no LML equivalent")),
        "an enforced keyword is not reported as unsupported: {list:?}"
    );
    let error = model
        .parse("use closed from \"schemas/closed.schema.json\"\n\n{\ntype: closed.closed\nname: ok\nextra: no\n}\n")
        .expect_err("an undeclared property is rejected");
    assert!(codes(&error).contains(&"SG-Unresolved-002"), "{error:?}");
}

#[test]
fn json_schema_remaining_keywords_are_all_diagnosed_in_describe() {
    let schema = r#"{
  "title": "demo",
  "type": "object",
  "properties": {
    "labels": {
      "type": "object",
      "patternProperties": {"^[a-z]+$": {"type": "string"}}
    },
    "list": {
      "type": "array",
      "items": {"type": "string"},
      "contains": {"const": "x"},
      "minContains": 1,
      "maxContains": 2,
      "unevaluatedItems": false
    },
    "kind": {"type": "string", "format": "email"},
    "value": {"type": "string", "minLength": 2, "not": {"enum": ["no", "none"]}}
  },
  "propertyNames": {"pattern": "^[a-z]+$"},
  "dependentRequired": {"kind": ["labels"]},
  "dependentSchemas": {"kind": {"description": "conditional"}},
  "minProperties": 1,
  "maxProperties": 10
}"#;
    let model = TempModel::with_files(&[("schemas/demo.schema.json", schema)]);
    let document = model
        .parse("use demo from \"schemas/demo.schema.json\"\n")
        .expect("the schema imports");
    let described = annotations(&document, "demo.demo");
    for keyword in [
        "propertyNames",
        "dependentRequired",
        "dependentSchemas",
        "unevaluatedItems",
        "contains",
        "minContains",
        "maxContains",
        "minProperties",
        "maxProperties",
        "format",
    ] {
        assert!(
            described
                .iter()
                .any(|annotation| annotation.contains(keyword)),
            "the `{keyword}` keyword is diagnosed in model.describe: {described:?}"
        );
    }
    let nested = annotations(&document, "demo.demo-labels");
    assert!(
        nested
            .iter()
            .any(|annotation| annotation.contains("patternProperties")),
        "the `patternProperties` keyword is diagnosed on the inline object class: {nested:?}"
    );
    // `not` with an enum of strings is recorded explicitly when no enum
    // exists to filter.
    assert!(
        described
            .iter()
            .any(|annotation| annotation.contains("not")),
        "{described:?}"
    );
}

#[test]
fn json_schema_not_excludes_enum_values_positive_and_negative() {
    let schema = r##"{
  "title": "node",
  "type": "object",
  "properties": {
    "kind": {"type": "string", "enum": ["a", "b", "c"], "not": {"const": "b"}},
    "any": {"type": "string", "not": {"const": "x"}}
  }
}"##;
    let model = TempModel::with_files(&[("schemas/node.schema.json", schema)]);
    let document = model
        .parse("use node from \"schemas/node.schema.json\"\n")
        .expect("the schema imports");
    let kind = document
        .vocabulary
        .module("node")
        .and_then(|module| module.class("node"))
        .map(|class| class.slots["kind"].values.clone())
        .expect("the kind slot");
    assert_eq!(kind, vec!["a", "c"]);
    assert!(has_annotation(
        &document,
        "node.node",
        "excludes `b` through `not`"
    ));
    assert!(has_annotation(&document, "node.node", "`not`"));
    let valid = model
        .parse("use node from \"schemas/node.schema.json\"\n\n{\ntype: node.node\nkind: a\n}\n")
        .expect("an allowed value parses");
    assert!(materialize::materialize(&valid, "json").is_ok());
    let invalid = model
        .parse("use node from \"schemas/node.schema.json\"\n\n{\ntype: node.node\nkind: b\n}\n")
        .expect("the graph parses; validation happens at materialization");
    let error = materialize::materialize(&invalid, "json")
        .expect_err("the excluded enum value is rejected");
    assert!(
        error
            .iter()
            .any(|diagnostic| matches!(diagnostic.code.as_str(), "SG-Type-004" | "SG-Type-005")),
        "{error:?}"
    );
}

#[test]
fn json_schema_dynamic_ref_edge_cases_are_explicit() {
    let unresolved = r##"{
  "title": "node",
  "type": "object",
  "properties": {"next": {"$dynamicRef": "#missing"}}
}"##;
    let model = TempModel::with_files(&[("schemas/bad-dynamic.schema.json", unresolved)]);
    let error = model
        .parse("use node from \"schemas/bad-dynamic.schema.json\"\n")
        .expect_err("an unresolved dynamic anchor is SG-Schema-002");
    assert!(codes(&error).contains(&"SG-Schema-002"), "{error:?}");
    assert!(
        error
            .iter()
            .any(|diagnostic| diagnostic.message.contains("anchor")),
        "{error:?}"
    );

    let pointer = r##"{
  "title": "node",
  "type": "object",
  "properties": {"next": {"$dynamicRef": "#/$defs/item"}},
  "$defs": {"item": {"type": "object", "properties": {"label": {"type": "string"}}}}
}"##;
    let model = TempModel::with_files(&[("schemas/pointer.schema.json", pointer)]);
    let document = model
        .parse("use node from \"schemas/pointer.schema.json\"\n")
        .expect("a dynamic reference to a definition resolves");
    let class = document
        .vocabulary
        .module("node")
        .and_then(|module| module.class("node"))
        .expect("the root class");
    assert_eq!(class.slots["next"].type_name.as_deref(), Some("item"));

    let dynamic = r##"{
  "title": "tree",
  "type": "object",
  "$defs": {
    "node": {"$dynamicAnchor": "node", "type": "object", "properties": {"label": {"type": "string"}}}
  },
  "properties": {"child": {"$dynamicRef": "#node"}}
}"##;
    let model = TempModel::with_files(&[("schemas/tree.schema.json", dynamic)]);
    let document = model
        .parse("use tree from \"schemas/tree.schema.json\"\n")
        .expect("a dynamic anchor in $defs resolves");
    let described = eval::evaluate_expression(&document, "model.describe(\"tree.tree\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    assert!(matches!(
        description.get("annotations"),
        Some(Value::List(_)) | None
    ));
}

// --- RELAX NG / RNC ---------------------------------------------------------

#[test]
fn rnc_data_facets_map_pattern_and_diagnose_the_rest() {
    let rnc = r#"start = element sample {
  element code { xsd:string { pattern = "^[A-Z]+$" } },
  element name { xsd:string { minLength = 2, maxLength = 8 } }
}
"#;
    let model = TempModel::with_files(&[("schemas/sample.rnc", rnc)]);
    let document = model
        .parse("use sample from \"schemas/sample.rnc\"\n")
        .expect("the RNC schema imports");
    let module = document.vocabulary.module("sample").expect("the module");
    let sample = module.class("sample").expect("the class");
    assert_eq!(sample.slots["code"].pattern.as_deref(), Some("^[A-Z]+$"));
    assert!(sample.slots["name"].pattern.is_none());
    let list = annotations(&document, "sample.sample");
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("minLength")),
        "the minLength facet is diagnosed: {list:?}"
    );
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("maxLength")),
        "the maxLength facet is diagnosed: {list:?}"
    );
    let described = eval::evaluate_expression(&document, "model.describe(\"sample.sample\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    let Value::Map(details) = description.get("slot-details").expect("slot-details") else {
        panic!("expected slot-details");
    };
    let Value::Map(code) = details.get("code").expect("code detail") else {
        panic!("expected code detail");
    };
    assert_eq!(
        code.get("pattern"),
        Some(&Value::Text("^[A-Z]+$".to_string()))
    );
}

#[test]
fn rnc_unsupported_constructs_are_annotated() {
    let rnc = r#"namespace x = "https://example.org/x"
datatypes xsd = "https://example.org/xsd"
start = element sample {
  element (a | b) { text },
  grammar { start = element nested { text } }
}
"#;
    let model = TempModel::with_files(&[("schemas/sample.rnc", rnc)]);
    let document = model
        .parse("use sample from \"schemas/sample.rnc\"\n")
        .expect("the RNC schema imports");
    let list = annotations(&document, "sample.sample");
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("namespace")),
        "{list:?}"
    );
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("datatypes")),
        "{list:?}"
    );
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("nested `grammar`")),
        "{list:?}"
    );
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("name-class choice")),
        "{list:?}"
    );
}

#[test]
fn rng_unsupported_constructs_are_annotated() {
    let rng = r#"<grammar xmlns="http://relaxng.org/ns/structure/1.0">
  <start>
    <element name="sample">
      <optional><value>fixed</value></optional>
      <element name="amount"><data type="custom:money"/></element>
      <element name="wild"><anyName/></element>
    </element>
  </start>
</grammar>
"#;
    let model = TempModel::with_files(&[("schemas/sample.rng", rng)]);
    let document = model
        .parse("use sample from \"schemas/sample.rng\"\n")
        .expect("the RNG schema imports");
    let list = annotations(&document, "sample.sample");
    assert!(
        list.iter().any(|annotation| annotation.contains("`value`")),
        "{list:?}"
    );
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("custom:money")),
        "{list:?}"
    );
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("name class")),
        "{list:?}"
    );
}

// --- EXPRESS ----------------------------------------------------------------

#[test]
fn express_collection_bounds_and_unsupported_clauses_are_explicit() {
    let schema = r#"SCHEMA paddy;
TYPE tags = LIST [1:5] OF UNIQUE STRING;
END_TYPE;
ENTITY paddy
  SUPERTYPE OF (ONEOF(grain));
  code : STRING(12);
  labels : tags;
END_ENTITY;
ENTITY grain SUBTYPE OF (paddy);
  variety : missing_type;
END_ENTITY;
END_SCHEMA;
"#;
    let model = TempModel::with_files(&[("schemas/sample.exp", schema)]);
    let document = model
        .parse("use sample from \"schemas/sample.exp\"\n")
        .expect("the EXPRESS schema imports");
    let module = document.vocabulary.module("sample").expect("the module");
    let paddy = module.class("paddy").expect("the class");
    assert!(paddy.slots["labels"].collection);
    assert_eq!(paddy.slots["labels"].bounds.min_items, Some(1));
    assert_eq!(paddy.slots["labels"].bounds.max_items, Some(5));
    assert!(paddy.slots["labels"].bounds.unique_items);
    let list = annotations(&document, "sample.paddy");
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("SUPERTYPE")),
        "{list:?}"
    );
    assert!(
        list.iter()
            .any(|annotation| annotation.contains("STRING length")),
        "{list:?}"
    );
    let grain = annotations(&document, "sample.grain");
    assert!(
        grain
            .iter()
            .any(|annotation| annotation.contains("missing_type")),
        "{grain:?}"
    );
    let described = eval::evaluate_expression(&document, "model.describe(\"sample.paddy\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    let Value::Map(details) = description.get("slot-details").expect("slot-details") else {
        panic!("expected slot-details");
    };
    let Value::Map(labels) = details.get("labels").expect("labels detail") else {
        panic!("expected labels detail");
    };
    assert_eq!(labels.get("min-items"), Some(&Value::Number(1.0)));
    assert_eq!(labels.get("max-items"), Some(&Value::Number(5.0)));
    assert_eq!(labels.get("unique-items"), Some(&Value::Boolean(true)));
}

// --- UML/XMI ----------------------------------------------------------------

#[test]
fn uml_unsupported_constructs_are_annotated() {
    let schema = r#"<?xml version="1.0" encoding="UTF-8"?>
<xmi:XMI xmlns:xmi="http://www.omg.org/spec/XMI/20131001" xmlns:uml="http://www.omg.org/spec/UML/20161101">
  <uml:Model xmi:id="model" name="Paddy">
    <packagedElement xmi:type="uml:Class" xmi:id="cls_paddy" name="Paddy">
      <ownedAttribute name="mass" type="uml:PrimitiveTypes::Real" defaultValue="1.5" isReadOnly="true"/>
      <ownedComment><body>A paddy sample.</body></ownedComment>
      <ownedRule name="massPositive"/>
      <ownedConnector name="link"/>
    </packagedElement>
    <packagedElement xmi:type="uml:Class" xmi:id="cls_grain" name="Grain">
      <generalization/>
    </packagedElement>
    <packagedElement xmi:type="uml:Actor" xmi:id="actor" name="Farmer"/>
  </uml:Model>
</xmi:XMI>
"#;
    let model = TempModel::with_files(&[("schemas/sample.xmi", schema)]);
    let document = model
        .parse("use sample from \"schemas/sample.xmi\"\n")
        .expect("the UML/XMI schema imports");
    let module = document.vocabulary.module("sample").expect("the module");
    let paddy = module.class("paddy").expect("the class");
    assert_eq!(
        paddy.description.as_deref(),
        Some("A paddy sample."),
        "ownedComment maps to the class description"
    );
    let list = annotations(&document, "sample.paddy");
    for needle in [
        "default value",
        "read-only flag",
        "constraint `massPositive`",
        "ownedConnector",
    ] {
        assert!(
            list.iter().any(|annotation| annotation.contains(needle)),
            "the `{needle}` construct is diagnosed: {list:?}"
        );
    }
    let grain = annotations(&document, "sample.grain");
    assert!(
        grain
            .iter()
            .any(|annotation| annotation.contains("generalization")),
        "{grain:?}"
    );
    let described = eval::evaluate_expression(&document, "model.describe(\"sample.paddy\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    assert_eq!(
        description.get("description"),
        Some(&Value::Text("A paddy sample.".to_string()))
    );
    assert!(matches!(
        description.get("annotations"),
        Some(Value::List(_))
    ));
}

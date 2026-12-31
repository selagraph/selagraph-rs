//! End-to-end tests of the Extension 1 / Core II model mechanisms: derived
//! slots, named instances, transforms and schema import (schema import as a
//! model).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use selagraph::core::{Document, Value};
use selagraph::{eval, materialize, parser, transform};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct TempModel {
    dir: PathBuf,
}

impl TempModel {
    fn new(model: &str) -> Self {
        Self::with_files(&[("models/m.selm", model)])
    }

    fn with_files(files: &[(&str, &str)]) -> Self {
        let unique = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "selagraph-mechanisms-{}-{unique}",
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

const DERIVED_MODEL: &str = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Grain {
    attribute length, Number
    attribute width, Number
    attribute aspect, Number derive: "length / width"
    attribute doubled, Number { derive: "aspect * 2" }
    attribute read, Number
  }
}
"#;

fn codes(diagnostics: &[selagraph::Diagnostic]) -> Vec<&str> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code.as_str())
        .collect()
}

#[test]
fn a_derived_slot_is_computed_when_read_and_not_written_back() {
    let model = TempModel::new(DERIVED_MODEL);
    let document = model
        .parse("use m from \"models/m.selm\"\n\n{\ntype: m.grain\nid: g1\nlength: 4\nwidth: 2\nread: = this.aspect\n}\n")
        .expect("the document parses");
    let evaluated = eval::evaluate(&document).expect("the document evaluates");
    let grain = evaluated
        .root
        .content
        .iter()
        .find_map(|value| match value {
            Value::Node(node) if node.type_value == "m.grain" => Some(node),
            _ => None,
        })
        .expect("the grain is in the graph");
    assert_eq!(grain.slots.get("read"), Some(&Value::Number(2.0)));
    assert!(
        !grain.slots.contains_key("aspect"),
        "a derived slot is not written back into the document: {:?}",
        grain.slots
    );
    assert!(!grain.slots.contains_key("doubled"));
}

#[test]
fn a_derived_slot_depends_on_another_derived_slot() {
    let model = TempModel::new(DERIVED_MODEL);
    let document = model
        .parse("use m from \"models/m.selm\"\n\n{\ntype: m.grain\nid: g1\nlength: 4\nwidth: 2\nread: = this.doubled\n}\n")
        .expect("the document parses");
    let evaluated = eval::evaluate(&document).expect("the document evaluates");
    let grain = evaluated
        .root
        .content
        .iter()
        .find_map(|value| match value {
            Value::Node(node) if node.type_value == "m.grain" => Some(node),
            _ => None,
        })
        .expect("the grain is in the graph");
    assert_eq!(grain.slots.get("read"), Some(&Value::Number(4.0)));
}

#[test]
fn a_derived_slot_cycle_is_sg_type_015() {
    let model = TempModel::new(
        r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Loop {
    attribute a, Number derive: "b"
    attribute b, Number derive: "a"
    attribute read, Number
  }
}
"#,
    );
    let document = model
        .parse("use m from \"models/m.selm\"\n\n{\ntype: m.loop\nid: l1\nread: = this.a\n}\n")
        .expect("the document parses");
    let error = eval::evaluate(&document).expect_err("the derived slots are cyclic");
    assert!(codes(&error).contains(&"SG-Type-015"), "{error:?}");
}

#[test]
fn a_derived_slot_is_pure_and_bounded() {
    let impure = TempModel::new(&DERIVED_MODEL.replace(
        "attribute doubled, Number { derive: \"aspect * 2\" }",
        "attribute doubled, Number derive: \"count(sections)\"",
    ));
    let document = impure
        .parse("use m from \"models/m.selm\"\n\n{\ntype: m.grain\nid: g1\nlength: 4\nwidth: 2\nread: = this.doubled\n}\n")
        .expect("the document parses");
    let error = eval::evaluate(&document).expect_err("a derived slot cannot read the document");
    assert!(codes(&error).contains(&"SG-Eval-005"), "{error:?}");

    let budget = TempModel::new(DERIVED_MODEL);
    let document = budget
        .parse("limits {\n  steps: 2\n}\n\nuse m from \"models/m.selm\"\n\n{\ntype: m.grain\nid: g1\nlength: 4\nwidth: 2\nread: = this.doubled\n}\n")
        .expect("the document parses");
    let error = eval::evaluate(&document).expect_err("the derived evaluation exceeds the budget");
    assert!(codes(&error).contains(&"SG-Eval-001"), "{error:?}");
}

#[test]
fn a_derived_slot_of_the_wrong_type_is_sg_type_001() {
    let model = TempModel::new(
        r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Bad {
    attribute a, Number derive: "\"text\""
  }
}
"#,
    );
    let document = model
        .parse("use m from \"models/m.selm\"\n\n{\ntype: m.bad\nread: = this.a\n}\n")
        .expect("the document parses");
    let error = eval::evaluate(&document).expect_err("the derived value is not a number");
    assert!(codes(&error).contains(&"SG-Type-001"), "{error:?}");
}

#[test]
fn materialization_computes_a_derived_slot_without_changing_the_document() {
    let model = TempModel::new(
        r#"lml "1.0"

models M {
  class Grain {
    attribute length, Number
    attribute width, Number
    attribute aspect, Number derive: "length / width"
  }
}
"#,
    );
    let document = model
        .parse("use m from \"models/m.selm\"\n\n{\ntype: m.grain\nlength: 4\nwidth: 2\n}\n")
        .expect("the document parses");
    let materialized =
        materialize::materialize(&document, "json").expect("the document materializes");
    assert!(
        materialized[0].text.contains("\"aspect\":2"),
        "{}",
        materialized[0].text
    );
    let grain = document
        .root
        .content
        .iter()
        .find_map(|value| match value {
            Value::Node(node) if node.type_value == "m.grain" => Some(node),
            _ => None,
        })
        .expect("the grain is in the graph");
    assert!(!grain.slots.contains_key("aspect"));
}

#[test]
fn model_describe_reports_the_derived_slot() {
    let model = TempModel::new(DERIVED_MODEL);
    let document = model
        .parse("use m from \"models/m.selm\"\n")
        .expect("the model imports");
    let value = eval::evaluate_expression(&document, "model.describe(\"m.grain\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = value else {
        panic!("expected a map");
    };
    let Some(Value::Map(details)) = description.get("slot-details") else {
        panic!("the description carries slot-details");
    };
    let Some(Value::Map(aspect)) = details.get("aspect") else {
        panic!("the aspect slot detail is present");
    };
    assert_eq!(
        aspect.get("derive"),
        Some(&Value::Text("length / width".into()))
    );
}

const INSTANCE_MODEL: &str = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Variety {
    attribute name, String
    attribute rank, Number derive: "1 + 1"

    instance indica { name: "indica" }
    instance japonica: { name: "japonica" }
  }
}
"#;

#[test]
fn named_instances_are_read_from_the_model() {
    let model = TempModel::new(INSTANCE_MODEL);
    let document = model
        .parse("use m from \"models/m.selm\"\n")
        .expect("the model imports");
    let vocabulary = &document.vocabulary;
    let variety = vocabulary.class("m.variety").expect("the class is loaded");
    assert!(variety.instances.contains_key("indica"));
    assert!(variety.instances.contains_key("japonica"));
    assert!(
        !variety.slots.contains_key("instance"),
        "the instance declaration is not a slot: {:?}",
        variety.slots.keys().collect::<Vec<_>>()
    );

    let instance =
        eval::evaluate_expression(&document, "model.instance(\"m.variety\", \"indica\")")
            .expect("the named instance reads");
    let Value::Node(node) = instance else {
        panic!("expected a node, got {instance:?}");
    };
    assert_eq!(node.type_value, "m.variety");
    assert_eq!(node.slots.get("name"), Some(&Value::Text("indica".into())));

    let rank =
        eval::evaluate_expression(&document, "model.instance(\"m.variety\", \"indica\").rank")
            .expect("a derived slot of a named instance reads");
    assert_eq!(rank, Value::Number(2.0));

    let names = eval::evaluate_expression(&document, "model.instances(\"m.variety\")")
        .expect("model.instances lists the names");
    assert_eq!(
        names,
        Value::List(vec![
            Value::Text("indica".into()),
            Value::Text("japonica".into()),
        ])
    );

    let missing =
        eval::evaluate_expression(&document, "model.instance(\"m.variety\", \"basmati\")")
            .expect_err("the class declares no such instance");
    assert_eq!(missing[0].code, "SG-Unresolved-014");
}

#[test]
fn model_describe_reports_the_named_instances() {
    let model = TempModel::new(INSTANCE_MODEL);
    let document = model
        .parse("use m from \"models/m.selm\"\n")
        .expect("the model imports");
    let value = eval::evaluate_expression(&document, "model.describe(\"m.variety\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = value else {
        panic!("expected a map");
    };
    let Some(Value::Map(instances)) = description.get("instances") else {
        panic!("the description carries instances");
    };
    let Some(Value::Map(indica)) = instances.get("indica") else {
        panic!("indica is described");
    };
    assert_eq!(indica.get("name"), Some(&Value::Text("indica".into())));
}

const TRANSFORM_MODEL: &str = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Item {
    attribute title, String
    attribute amount, Number
  }
  class Record {
    attribute title, String
    attribute total, Number
  }
}

transform item-to-record {
  from: m.item
  to: m.record
  title: title
  total: amount * 2
}
"#;

fn mapped_value(document: &Document, type_value: &str, slot: &str) -> Option<Value> {
    document.root.content.iter().find_map(|value| match value {
        Value::Node(node) if node.type_value == type_value => node.slots.get(slot).cloned(),
        _ => None,
    })
}

#[test]
fn a_declared_transform_carries_a_document_instance_to_the_target_type() {
    let model = TempModel::new(TRANSFORM_MODEL);
    let document = model
        .parse(
            "use m from \"models/m.selm\"\n\n{\ntype: m.item\nid: i1\ntitle: Rice\namount: 3\n}\n",
        )
        .expect("the document parses");
    let transformed =
        transform::apply_transform(&document, "item-to-record").expect("the transform applies");
    let node = transformed
        .root
        .content
        .iter()
        .find_map(|value| match value {
            Value::Node(node) if node.type_value == "m.record" => Some(node),
            _ => None,
        })
        .expect("the record is in the graph");
    assert_eq!(node.id.as_deref(), Some("i1"));
    assert_eq!(node.slots.get("title"), Some(&Value::Text("Rice".into())));
    assert_eq!(node.slots.get("total"), Some(&Value::Number(6.0)));
    // The original document is unchanged.
    assert!(mapped_value(&document, "m.item", "title").is_some());
    assert!(mapped_value(&transformed, "m.item", "title").is_none());
}

#[test]
fn a_transform_applies_inline_through_the_expression_and_the_node_declaration() {
    let model = TempModel::new(TRANSFORM_MODEL);
    let document = model
        .parse(
            "use m from \"models/m.selm\"\n\n{\ntype: m.item\nid: i1\ntitle: Rice\namount: 3\n}\n",
        )
        .expect("the document parses");
    let value = eval::evaluate_expression(&document, "transform(#i1, \"item-to-record\")")
        .expect("the inline transform evaluates");
    let Value::Node(node) = value else {
        panic!("expected a node, got {value:?}");
    };
    assert_eq!(node.type_value, "m.record");
    assert_eq!(node.slots.get("total"), Some(&Value::Number(6.0)));

    let declared = model
        .parse("use m from \"models/m.selm\"\n\n{\ntype: m.item\nid: i1\ntitle: Rice\namount: 3\ntransform: item-to-record\n}\n")
        .expect("the document parses");
    let evaluated = eval::evaluate(&declared).expect("the declaration applies in evaluation");
    assert_eq!(
        mapped_value(&evaluated, "m.record", "total"),
        Some(Value::Number(6.0))
    );
}

#[test]
fn a_bare_transform_infers_its_modules_from_its_name() {
    let two = TempModel::with_files(&[
        (
            "models/a.selm",
            "lml \"1.0\"\n\nmodels A {\n  class One {\n    attribute name, String\n  }\n}\n\ntransform a-to-b\n",
        ),
        (
            "models/b.selm",
            "lml \"1.0\"\n\nmodels B {\n  class One {\n    attribute name, String\n  }\n}\n",
        ),
    ]);
    let document = two
        .parse("use a from \"models/a.selm\"\nuse b from \"models/b.selm\"\n\n{\ntype: a.one\nname: rice\n}\n")
        .expect("the document parses");
    let transformed =
        transform::apply_transform(&document, "a-to-b").expect("the inferred transform applies");
    assert_eq!(
        mapped_value(&transformed, "b.one", "name"),
        Some(Value::Text("rice".into()))
    );
}

#[test]
fn transform_diagnostics_are_reported() {
    let model = TempModel::new(TRANSFORM_MODEL);
    let document = model
        .parse(
            "use m from \"models/m.selm\"\n\n{\ntype: m.item\nid: i1\ntitle: Rice\namount: 3\n}\n",
        )
        .expect("the document parses");
    let unknown = transform::apply_transform(&document, "nosuch").expect_err("no such transform");
    assert_eq!(unknown[0].code, "SG-Unresolved-013");

    let record = model
        .parse(
            "use m from \"models/m.selm\"\n\n{\ntype: m.record\nid: r1\ntitle: Rice\ntotal: 6\n}\n",
        )
        .expect("the document parses");
    let wrong = transform::transform_value(&record, record_node(&record), "item-to-record")
        .expect_err("the record is not a source instance");
    assert_eq!(wrong.code, "SG-Type-001");

    let missing = TempModel::new(
        r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Item {
    attribute title, String
  }
  class Record {
    attribute title, String
    attribute total, Number { cardinality 1 }
  }
}

transform item-to-record {
  from: m.item
  to: m.record
  title: title
}
"#,
    );
    let document = missing
        .parse("use m from \"models/m.selm\"\n\n{\ntype: m.item\nid: i1\ntitle: Rice\n}\n")
        .expect("the document parses");
    let error = transform::apply_transform(&document, "item-to-record")
        .expect_err("the required target slot is not mapped");
    assert!(codes(&error).contains(&"SG-Type-002"), "{error:?}");
}

fn record_node(document: &Document) -> &selagraph::core::Node {
    document
        .root
        .content
        .iter()
        .find_map(|value| match value {
            Value::Node(node) if node.type_value == "m.record" => Some(node.as_ref()),
            _ => None,
        })
        .expect("the record is in the graph")
}

#[test]
fn a_json_schema_is_imported_as_a_model() {
    let schema = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://example.org/schemas/sample.schema.json",
  "title": "sample",
  "type": "object",
  "properties": {
    "mass": {"$ref": "#/$defs/quantity"},
    "moisture": {"$ref": "#/$defs/quantity"},
    "grain": {
      "type": "object",
      "description": "The grain of the sample.",
      "properties": {"variety": {"type": "string"}},
      "required": ["variety"]
    },
    "tags": {"type": "array", "items": {"type": "string"}}
  },
  "required": ["mass", "moisture"],
  "additionalProperties": false,
  "$defs": {
    "quantity": {
      "type": "string",
      "pattern": "^[0-9]+(\\.[0-9]+)? [a-z]+$",
      "description": "A number with a unit."
    }
  }
}"##;
    let model = TempModel::with_files(&[("schemas/sample.schema.json", schema)]);
    let document = model
        .parse("use sample from \"schemas/sample.schema.json\"\n")
        .expect("the schema imports");
    let module = document
        .vocabulary
        .module("sample")
        .expect("the module is loaded");
    let sample = module.class("sample").expect("the root class is derived");
    assert!(sample.slots["mass"].required);
    assert!(sample.slots["mass"].pattern.is_some());
    assert_eq!(
        sample.slots["mass"].description.as_deref(),
        Some("A number with a unit.")
    );
    assert!(sample.slots["moisture"].required);
    assert!(!sample.slots["grain"].required);
    assert!(sample.slots["tags"].collection);
    let grain = module
        .class("sample-grain")
        .expect("the nested class is derived");
    assert!(grain.slots["variety"].required);
    assert!(
        sample
            .annotations
            .iter()
            .any(|annotation| annotation.contains("additionalProperties")),
        "{:?}",
        sample.annotations
    );
    assert_eq!(
        module.namespaces["sample"].uri.as_deref(),
        Some("https://example.org/schemas/sample.schema.json")
    );

    let described = eval::evaluate_expression(&document, "model.describe(\"sample.sample\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    assert!(matches!(
        description.get("annotations"),
        Some(Value::List(_))
    ));
}

#[test]
fn a_json_schema_derived_model_validates_and_materializes() {
    let schema = r##"{
  "title": "sample",
  "type": "object",
  "properties": {
    "mass": {"$ref": "#/$defs/quantity"}
  },
  "required": ["mass"],
  "$defs": {
    "quantity": {"type": "string", "pattern": "^[0-9]+ [^ ]+$"}
  }
}"##;
    let model = TempModel::with_files(&[("schemas/sample.schema.json", schema)]);
    let document = model
        .parse("use sample from \"schemas/sample.schema.json\"\n\n{\ntype: sample.sample\nmass: 2 µg\n}\n")
        .expect("the document parses");
    let materialized =
        materialize::materialize(&document, "json").expect("the derived model materializes");
    assert!(
        materialized[0].text.contains("2 µg"),
        "{}",
        materialized[0].text
    );

    let invalid = model
        .parse("use sample from \"schemas/sample.schema.json\"\n\n{\ntype: sample.sample\nmass: heavy\n}\n")
        .expect("the document parses");
    let error = materialize::materialize(&invalid, "json")
        .expect_err("the pattern constraint rejects the value");
    assert!(codes(&error).contains(&"SG-Type-005"), "{error:?}");
}

#[test]
fn an_xml_schema_is_imported_as_a_model() {
    let schema = r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="https://example.org/ns/s#" elementFormDefault="qualified">
  <xs:simpleType name="quantity">
    <xs:restriction base="xs:string">
      <xs:pattern value="[0-9]+(\.[0-9]+)?( ± [0-9]+(\.[0-9]+)?)? [^ ]+"/>
    </xs:restriction>
  </xs:simpleType>
  <xs:complexType name="Grain">
    <xs:sequence>
      <xs:element name="variety" type="xs:string"/>
    </xs:sequence>
  </xs:complexType>
  <xs:element name="sample">
    <xs:complexType>
      <xs:sequence>
        <xs:element name="mass" type="quantity"/>
        <xs:element name="moisture" type="quantity" minOccurs="0"/>
        <xs:element name="grain" type="Grain" minOccurs="0" maxOccurs="unbounded"/>
      </xs:sequence>
      <xs:attribute name="code" type="xs:string" use="required"/>
    </xs:complexType>
  </xs:element>
</xs:schema>
"#;
    let model = TempModel::with_files(&[("schemas/sample.xsd", schema)]);
    let document = model
        .parse("use sample from \"schemas/sample.xsd\"\n")
        .expect("the XML schema imports");
    let module = document
        .vocabulary
        .module("sample")
        .expect("the module is loaded");
    let sample = module
        .class("sample")
        .expect("the element class is derived");
    assert!(sample.slots["mass"].required);
    assert!(sample.slots["mass"].pattern.is_some());
    assert!(!sample.slots["moisture"].required);
    assert!(sample.slots["grain"].collection);
    assert!(!sample.slots["grain"].required);
    assert_eq!(sample.slots["grain"].type_name.as_deref(), Some("Grain"));
    assert!(sample.slots["code"].required);
    let grain = module
        .class("grain")
        .expect("the named complex type is derived");
    assert!(grain.slots["variety"].required);
    assert_eq!(
        module.namespaces["sample"].uri.as_deref(),
        Some("https://example.org/ns/s#")
    );

    let document = model
        .parse("use sample from \"schemas/sample.xsd\"\n\n{\ntype: sample.sample\nid: s1\ncode: S1\nmass: 2.5 µg\n}\n")
        .expect("the document parses against the derived vocabulary");
    assert!(document.vocabulary.class("sample.sample").is_some());
}

#[test]
fn an_unsupported_schema_language_is_sg_schema_002() {
    let model = TempModel::with_files(&[
        ("schemas/sample.rng", "<element name=\"sample\"/>"),
        ("schemas/sample.rnc", "element sample { text }"),
        ("schemas/sample.expr", "ENTITY sample;"),
        ("schemas/sample.xmi", "<xmi:XMI/>"),
    ]);
    for path in [
        "schemas/sample.rng",
        "schemas/sample.rnc",
        "schemas/sample.expr",
        "schemas/sample.xmi",
    ] {
        let source = format!("use sample from \"{path}\"\n");
        let error = model
            .parse(&source)
            .expect_err("the language is not supported");
        assert!(
            codes(&error).contains(&"SG-Schema-002"),
            "{path}: {error:?}"
        );
    }
}

#[test]
fn a_malformed_schema_is_sg_schema_002() {
    let model = TempModel::with_files(&[
        ("schemas/bad.json", "{ not json"),
        ("schemas/no-object.json", "{\n  \"type\": \"string\"\n}"),
        ("schemas/bad.xsd", "<xs:schema"),
        ("schemas/not-schema.xsd", "<root/>"),
    ]);
    for path in [
        "schemas/bad.json",
        "schemas/no-object.json",
        "schemas/bad.xsd",
        "schemas/not-schema.xsd",
    ] {
        let source = format!("use sample from \"{path}\"\n");
        let error = model
            .parse(&source)
            .expect_err("the schema cannot be imported");
        assert!(
            codes(&error).contains(&"SG-Schema-002"),
            "{path}: {error:?}"
        );
    }
}

#[test]
fn an_unsupported_json_schema_construct_is_annotated_on_the_derived_class() {
    let schema = r#"{
  "title": "sample",
  "type": "object",
  "properties": {
    "either": {"oneOf": [{"type": "string"}, {"type": "number"}]}
  }
}"#;
    let model = TempModel::with_files(&[("schemas/sample.schema.json", schema)]);
    let document = model
        .parse("use sample from \"schemas/sample.schema.json\"\n")
        .expect("the schema imports with an annotation");
    let module = document
        .vocabulary
        .module("sample")
        .expect("the module is loaded");
    let sample = module.class("sample").expect("the class is derived");
    assert!(
        sample
            .annotations
            .iter()
            .any(|annotation| annotation.contains("oneOf")),
        "{:?}",
        sample.annotations
    );
}

#[test]
fn model_file_kinds_distinguish_schemas_from_plain_lml() {
    use selagraph::model::ModelFileKind;
    assert_eq!(ModelFileKind::for_location("m.lml"), ModelFileKind::Lml);
    assert_eq!(ModelFileKind::for_location("m.selm"), ModelFileKind::Selm);
    assert_eq!(
        ModelFileKind::for_location("s/sample.xsd"),
        ModelFileKind::Schema
    );
    assert_eq!(
        ModelFileKind::for_location("s/sample.schema.json"),
        ModelFileKind::Schema
    );
}

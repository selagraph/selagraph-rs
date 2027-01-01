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
        (
            "schemas/sample.proto",
            "message Sample { string mass = 1; }",
        ),
        ("schemas/sample.avro", "{}"),
        ("schemas/sample.txt", "plain text"),
    ]);
    for path in [
        "schemas/sample.proto",
        "schemas/sample.avro",
        "schemas/sample.txt",
    ] {
        let source = format!("use sample from \"{path}\"\n");
        let error = model
            .parse(&source)
            .expect_err("the language is not supported");
        assert!(
            codes(&error).contains(&"SG-Schema-002"),
            "{path}: {error:?}"
        );
        assert!(
            error
                .iter()
                .any(|diagnostic| diagnostic.message.contains("not supported")),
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
        (
            "schemas/bad.rng",
            "<grammar><start><ref name=\"missing\"/></start></grammar>",
        ),
        ("schemas/empty.rng", "<element name=\"sample\"/>"),
        ("schemas/bad.rnc", "start = element sample { "),
        ("schemas/bad.expr", "ENTITY sample"),
        ("schemas/no-entity.expr", "SCHEMA empty; END_SCHEMA;"),
        ("schemas/bad.xmi", "<xmi:XMI"),
        (
            "schemas/no-class.xmi",
            "<xmi:XMI><uml:Model name=\"Empty\"/></xmi:XMI>",
        ),
    ]);
    for path in [
        "schemas/bad.json",
        "schemas/no-object.json",
        "schemas/bad.xsd",
        "schemas/not-schema.xsd",
        "schemas/bad.rng",
        "schemas/empty.rng",
        "schemas/bad.rnc",
        "schemas/bad.expr",
        "schemas/no-entity.expr",
        "schemas/bad.xmi",
        "schemas/no-class.xmi",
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

// ---------------------------------------------------------------------------
// Schema import: JSON Schema composition, constraints and external references
// ---------------------------------------------------------------------------

impl TempModel {
    fn parse_recovering(&self, document: &str) -> selagraph::parser::ParseOutput {
        parser::parse_recovering(
            document,
            &selagraph::parser::ParseOptions {
                base: Some(self.base()),
                ..Default::default()
            },
        )
        .expect("the document recovers")
    }
}

#[test]
fn a_json_schema_all_of_composes_slots_and_inheritance() {
    let schema = r##"{
  "title": "sample",
  "allOf": [
    {"$ref": "#/$defs/base"},
    {
      "type": "object",
      "properties": {
        "moisture": {"type": "number"},
        "note": {"type": "string"}
      },
      "required": ["moisture"]
    }
  ],
  "properties": {"code": {"type": "string"}},
  "required": ["code"],
  "$defs": {
    "base": {
      "type": "object",
      "properties": {"mass": {"type": "string"}},
      "required": ["mass"]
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
    assert_eq!(sample.parent.as_deref(), Some("base"));
    assert!(sample.slots.contains_key("mass"));
    assert!(sample.slots["mass"].required);
    assert!(sample.slots["code"].required);
    assert!(sample.slots["moisture"].required);
    assert!(!sample.slots["note"].required);

    let valid = model
        .parse(
            "use sample from \"schemas/sample.schema.json\"\n\n{\ntype: sample.sample\nid: s1\nmass: 2 µg\ncode: S1\nmoisture: 4\n}\n",
        )
        .expect("the composed class validates");
    let materialized =
        materialize::materialize(&valid, "json").expect("the composed class materializes");
    assert!(
        materialized[0].text.contains("moisture"),
        "{}",
        materialized[0].text
    );
    assert!(
        materialized[0].text.contains("mass"),
        "{}",
        materialized[0].text
    );

    let missing = model
        .parse("use sample from \"schemas/sample.schema.json\"\n\n{\ntype: sample.sample\nid: s2\nmass: 2 µg\ncode: S1\n}\n")
        .expect_err("a required slot of an allOf branch is required");
    assert!(codes(&missing).contains(&"SG-Type-002"), "{missing:?}");
}

#[test]
fn a_json_schema_one_of_derives_variants_and_records_the_union() {
    let schema = r##"{
  "title": "sample",
  "type": "object",
  "properties": {
    "tag": {"anyOf": [
      {"type": "string", "enum": ["a", "b"]},
      {"type": "string", "enum": ["c"]}
    ]},
    "detail": {"oneOf": [
      {"type": "object", "properties": {"width": {"type": "number"}}, "required": ["width"]},
      {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}
    ]}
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
    assert_eq!(sample.slots["tag"].type_name.as_deref(), Some("String"));
    assert_eq!(sample.slots["tag"].values, vec!["a", "b", "c"]);
    assert!(
        sample
            .annotations
            .iter()
            .any(|annotation| annotation.contains("anyOf")),
        "{:?}",
        sample.annotations
    );
    let detail = module
        .class("sample-detail")
        .expect("the object union derives a class");
    assert!(
        detail
            .annotations
            .iter()
            .any(|annotation| annotation.contains("oneOf")),
        "{:?}",
        detail.annotations
    );
    assert!(
        module
            .classes
            .values()
            .any(|class| class.slots.contains_key("width")),
        "the oneOf object variants are derived as classes"
    );
    assert!(
        module
            .classes
            .values()
            .any(|class| class.slots.contains_key("name")),
        "the oneOf object variants are derived as classes"
    );
}

#[test]
fn a_json_schema_conditional_derives_optional_slots() {
    let schema = r##"{
  "title": "sample",
  "type": "object",
  "properties": {"kind": {"type": "string"}},
  "if": {"properties": {"kind": {"const": "wide"}}},
  "then": {"properties": {"width": {"type": "number"}}, "required": ["width"]},
  "else": {"properties": {"height": {"type": "number"}}}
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
    assert!(!sample.slots["width"].required);
    assert!(!sample.slots["height"].required);
    assert!(
        sample
            .annotations
            .iter()
            .any(|annotation| annotation.contains("conditional")),
        "{:?}",
        sample.annotations
    );
    model
        .parse("use sample from \"schemas/sample.schema.json\"\n\n{\ntype: sample.sample\nid: s1\nkind: narrow\n}\n")
        .expect("the conditional does not make its branches required");
}

#[test]
fn a_json_schema_derives_tuple_and_bound_constraints() {
    let schema = r##"{
  "title": "sample",
  "type": "object",
  "properties": {
    "pair": {
      "type": "array",
      "prefixItems": [{"type": "string"}, {"type": "number"}],
      "items": false,
      "minItems": 2,
      "maxItems": 2
    },
    "tags": {"type": "array", "items": {"type": "string", "minLength": 2}, "uniqueItems": true},
    "score": {"type": "number", "minimum": 0, "maximum": 100, "multipleOf": 5},
    "code": {"type": "string", "minLength": 2, "maxLength": 4},
    "kind": {"const": "fixed"},
    "count": {"const": 3}
  },
  "required": ["score"]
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
    assert!(sample.slots["pair"].collection);
    assert_eq!(sample.slots["pair"].bounds.min_items, Some(2));
    assert_eq!(sample.slots["pair"].bounds.max_items, Some(2));
    assert!(sample.slots["tags"].bounds.unique_items);
    assert_eq!(sample.slots["tags"].bounds.min_length, Some(2));
    assert_eq!(sample.slots["score"].bounds.minimum, Some(0.0));
    assert_eq!(sample.slots["score"].bounds.maximum, Some(100.0));
    assert_eq!(sample.slots["score"].bounds.multiple_of, Some(5.0));
    assert_eq!(sample.slots["code"].bounds.min_length, Some(2));
    assert_eq!(sample.slots["code"].bounds.max_length, Some(4));
    assert_eq!(
        sample.slots["kind"].const_value,
        Some(Value::Text("fixed".into()))
    );
    assert_eq!(sample.slots["count"].const_value, Some(Value::Number(3.0)));
    assert!(
        sample
            .annotations
            .iter()
            .any(|annotation| annotation.contains("prefixItems")),
        "{:?}",
        sample.annotations
    );

    let described = eval::evaluate_expression(&document, "model.describe(\"sample.sample\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    let Some(Value::Map(details)) = description.get("slot-details") else {
        panic!("the description carries slot-details");
    };
    let Some(Value::Map(score)) = details.get("score") else {
        panic!("the score detail is present");
    };
    assert_eq!(score.get("minimum"), Some(&Value::Number(0.0)));
    assert_eq!(score.get("maximum"), Some(&Value::Number(100.0)));
    assert_eq!(score.get("multiple-of"), Some(&Value::Number(5.0)));
    let Some(Value::Map(code)) = details.get("code") else {
        panic!("the code detail is present");
    };
    assert_eq!(code.get("min-length"), Some(&Value::Number(2.0)));
    assert_eq!(code.get("max-length"), Some(&Value::Number(4.0)));
    let Some(Value::Map(kind)) = details.get("kind") else {
        panic!("the kind detail is present");
    };
    assert_eq!(kind.get("const"), Some(&Value::Text("fixed".into())));

    let schema_json =
        selagraph::schema::json_schema(&document.vocabulary, "sample.sample").expect("schema");
    let Some(serde_json::Value::Object(properties)) = schema_json.get("properties") else {
        panic!("the projection has properties");
    };
    let Some(serde_json::Value::Object(score_schema)) = properties.get("score") else {
        panic!("the score schema is present");
    };
    assert_eq!(score_schema.get("minimum"), Some(&serde_json::json!(0.0)));
    assert_eq!(
        score_schema.get("multipleOf"),
        Some(&serde_json::json!(5.0))
    );
    let Some(serde_json::Value::Object(code_schema)) = properties.get("code") else {
        panic!("the code schema is present");
    };
    assert_eq!(code_schema.get("minLength"), Some(&serde_json::json!(2)));
    let Some(serde_json::Value::Object(pair_schema)) = properties.get("pair") else {
        panic!("the pair schema is present");
    };
    assert_eq!(pair_schema.get("minItems"), Some(&serde_json::json!(2)));
}

#[test]
fn json_schema_bounds_and_const_are_validated_and_materialized() {
    let schema = r##"{
  "title": "sample",
  "type": "object",
  "properties": {
    "score": {"type": "number", "minimum": 0, "maximum": 100, "multipleOf": 5},
    "code": {"type": "string", "minLength": 2, "maxLength": 4},
    "tags": {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 2, "uniqueItems": true},
    "kind": {"const": "fixed"}
  }
}"##;
    let model = TempModel::with_files(&[("schemas/sample.schema.json", schema)]);
    let valid = model
        .parse(
            "use sample from \"schemas/sample.schema.json\"\n\n{\ntype: sample.sample\nid: s1\nscore: 25\ncode: AB\nkind: fixed\n}\n",
        )
        .expect("the bounded document is valid");

    for (slot_line, expected) in [
        ("score: 200\ncode: AB\nkind: fixed", "maximum"),
        ("score: 3\ncode: AB\nkind: fixed", "multiple"),
        ("score: 25\ncode: A\nkind: fixed", "length"),
        ("score: 25\ncode: ABCDE\nkind: fixed", "length"),
        ("score: 25\ncode: AB\nkind: wrong", "constant"),
    ] {
        let source = format!(
            "use sample from \"schemas/sample.schema.json\"\n\n{{\ntype: sample.sample\nid: s1\n{slot_line}\n}}\n"
        );
        let output = model.parse_recovering(&source);
        let reported: Vec<&selagraph::Diagnostic> = output
            .diagnostics
            .iter()
            .filter(|diagnostic| matches!(diagnostic.code.as_str(), "SG-Type-016" | "SG-Type-004"))
            .collect();
        assert!(
            !reported.is_empty(),
            "{slot_line}: {:?}",
            output.diagnostics
        );
        assert!(
            reported
                .iter()
                .any(|diagnostic| diagnostic.message.contains(expected)),
            "{slot_line}: {:?}",
            reported
                .iter()
                .map(|diagnostic| &diagnostic.message)
                .collect::<Vec<_>>()
        );
    }

    let invalid_items = model
        .parse_recovering(
            "use sample from \"schemas/sample.schema.json\"\n\n{\ntype: sample.sample\nid: s1\nscore: 25\ncode: AB\nkind: fixed\ntags: [a, a, b]\n}\n",
        );
    assert!(
        invalid_items
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Type-016"),
        "{:?}",
        invalid_items.diagnostics
    );
    let refused = materialize::materialize(&invalid_items.document, "json")
        .expect_err("materialization refuses a collection beyond its bounds");
    assert!(codes(&refused).contains(&"SG-Type-016"), "{refused:?}");

    let mut mutated = valid.clone();
    assert!(set_typed_node_slot(
        &mut mutated,
        "sample.sample",
        "score",
        Value::Number(200.0)
    ));
    let error =
        materialize::materialize(&mutated, "json").expect_err("materialization checks the bounds");
    assert!(codes(&error).contains(&"SG-Type-016"), "{error:?}");
}

fn set_typed_node_slot(
    document: &mut Document,
    type_value: &str,
    slot: &str,
    new_value: Value,
) -> bool {
    fn walk(
        node: &mut selagraph::core::Node,
        type_value: &str,
        slot: &str,
        new_value: &Value,
    ) -> bool {
        if node.type_value == type_value && node.slots.contains_key(slot) {
            node.slots.insert(slot.to_string(), new_value.clone());
            return true;
        }
        for value in node.slots.values_mut() {
            match value {
                Value::Node(child) => {
                    if walk(child, type_value, slot, new_value) {
                        return true;
                    }
                }
                Value::List(items) => {
                    for item in items {
                        if let Value::Node(child) = item {
                            if walk(child, type_value, slot, new_value) {
                                return true;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        for value in &mut node.content {
            if let Value::Node(child) = value {
                if walk(child, type_value, slot, new_value) {
                    return true;
                }
            }
        }
        false
    }
    walk(&mut document.root, type_value, slot, &new_value)
}

#[test]
fn a_json_schema_resolves_external_references_relative_to_its_file() {
    let main = r##"{
  "title": "sample",
  "type": "object",
  "properties": {
    "mass": {"$ref": "common.schema.json#/$defs/quantity"},
    "grain": {"$ref": "grain.schema.json"}
  },
  "required": ["mass"]
}"##;
    let common = r##"{
  "$defs": {
    "quantity": {"type": "string", "pattern": "^[0-9]+ [a-z]+$"}
  }
}"##;
    let grain = r##"{
  "title": "Grade",
  "type": "object",
  "properties": {"variety": {"type": "string"}},
  "required": ["variety"]
}"##;
    let model = TempModel::with_files(&[
        ("schemas/main.schema.json", main),
        ("schemas/common.schema.json", common),
        ("schemas/grain.schema.json", grain),
    ]);
    let document = model
        .parse("use sample from \"schemas/main.schema.json\"\n")
        .expect("the schema imports its external references");
    let module = document
        .vocabulary
        .module("sample")
        .expect("the module is loaded");
    let sample = module.class("sample").expect("the root class is derived");
    assert!(sample.slots["mass"].pattern.is_some());
    assert_eq!(sample.slots["grain"].type_name.as_deref(), Some("Grade"));
    let grade = module
        .class("grade")
        .expect("the external root class is derived");
    assert!(grade.slots["variety"].required);

    let invalid = model
        .parse("use sample from \"schemas/main.schema.json\"\n\n{\ntype: sample.sample\nid: s1\nmass: heavy\n}\n")
        .expect("the document parses");
    let error = materialize::materialize(&invalid, "json")
        .expect_err("the pattern of the external definition is applied");
    assert!(codes(&error).contains(&"SG-Type-005"), "{error:?}");

    let missing = TempModel::with_files(&[(
        "schemas/main.schema.json",
        r##"{"title":"sample","type":"object","properties":{"x":{"$ref":"absent.schema.json"}}}"##,
    )]);
    let error = missing
        .parse("use sample from \"schemas/main.schema.json\"\n")
        .expect_err("a missing external schema cannot be imported");
    assert!(codes(&error).contains(&"SG-Schema-002"), "{error:?}");
}

// ---------------------------------------------------------------------------
// Schema import: XML Schema include/import, groups, substitution groups,
// simple-type unions and lists, content-model cardinality and simple content
// ---------------------------------------------------------------------------

const XSD_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="https://example.org/ns/t#">
  <xs:complexType name="Grain">
    <xs:sequence>
      <xs:element name="variety" type="xs:string"/>
    </xs:sequence>
  </xs:complexType>
  <xs:group name="MetaGroup">
    <xs:sequence>
      <xs:element name="origin" type="xs:string"/>
      <xs:element name="year" type="xs:int" minOccurs="0" maxOccurs="unbounded"/>
    </xs:sequence>
  </xs:group>
  <xs:attributeGroup name="CodeAttrs">
    <xs:attribute name="code" type="xs:string" use="required"/>
    <xs:attribute name="lang" type="xs:string"/>
  </xs:attributeGroup>
</xs:schema>
"#;

#[test]
fn an_xml_schema_includes_and_imports_external_files_groups_and_simple_types() {
    let main = r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="https://example.org/ns/s#">
  <xs:include schemaLocation="types.xsd"/>
  <xs:simpleType name="codeList">
    <xs:list itemType="xs:string"/>
  </xs:simpleType>
  <xs:simpleType name="measure">
    <xs:restriction base="xs:decimal">
      <xs:minInclusive value="0"/>
      <xs:maxInclusive value="100"/>
    </xs:restriction>
  </xs:simpleType>
  <xs:simpleType name="either">
    <xs:union memberTypes="xs:int xs:string"/>
  </xs:simpleType>
  <xs:element name="sample">
    <xs:complexType>
      <xs:sequence>
        <xs:element name="grain" type="Grain" maxOccurs="unbounded"/>
        <xs:group ref="MetaGroup" minOccurs="0"/>
      </xs:sequence>
      <xs:attributeGroup ref="CodeAttrs"/>
      <xs:attribute name="mass" type="measure"/>
      <xs:attribute name="codes" type="codeList"/>
      <xs:attribute name="either" type="either"/>
    </xs:complexType>
  </xs:element>
</xs:schema>
"#;
    let model =
        TempModel::with_files(&[("schemas/main.xsd", main), ("schemas/types.xsd", XSD_TYPES)]);
    let document = model
        .parse("use sample from \"schemas/main.xsd\"\n")
        .expect("the included schema imports");
    let module = document
        .vocabulary
        .module("sample")
        .expect("the module is loaded");
    let sample = module
        .class("sample")
        .expect("the root element class is derived");
    assert!(sample.slots["grain"].collection);
    assert!(sample.slots["grain"].required);
    assert_eq!(sample.slots["grain"].type_name.as_deref(), Some("Grain"));
    let grain = module
        .class("grain")
        .expect("the included complex type is derived");
    assert!(grain.slots["variety"].required);
    assert!(
        !sample.slots["origin"].required,
        "the group reference is optional"
    );
    assert!(sample.slots["year"].collection);
    assert!(!sample.slots["year"].required);
    assert!(sample.slots["code"].required);
    assert!(!sample.slots["lang"].required);
    assert_eq!(sample.slots["mass"].type_name.as_deref(), Some("Number"));
    assert_eq!(sample.slots["mass"].bounds.minimum, Some(0.0));
    assert_eq!(sample.slots["mass"].bounds.maximum, Some(100.0));
    assert!(sample.slots["codes"].collection);
    assert!(
        sample
            .annotations
            .iter()
            .any(|annotation| annotation.contains("list")),
        "{:?}",
        sample.annotations
    );
    assert!(
        sample
            .annotations
            .iter()
            .any(|annotation| annotation.contains("union")),
        "{:?}",
        sample.annotations
    );

    let valid = model
        .parse(
            "use sample from \"schemas/main.xsd\"\n\n{\ntype: sample.sample\nid: s1\ncode: S1\nmass: 50\n\ngrain {\nid: g1\nvariety: Basmati\n}\n}\n",
        )
        .expect("the derived bounds accept a valid measure");
    let materialized = materialize::materialize(&valid, "json");
    assert!(materialized.is_ok(), "{:?}", materialized.err());
    let output = model.parse_recovering(
        "use sample from \"schemas/main.xsd\"\n\n{\ntype: sample.sample\nid: s1\ncode: S1\nmass: 200\n\ngrain {\nid: g1\nvariety: Basmati\n}\n}\n",
    );
    assert!(
        output
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Type-016"),
        "{:?}",
        output.diagnostics
    );

    let missing = TempModel::with_files(&[(
        "schemas/main.xsd",
        r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema"><xs:include schemaLocation="absent.xsd"/></xs:schema>"#,
    )]);
    let error = missing
        .parse("use sample from \"schemas/main.xsd\"\n")
        .expect_err("a missing included schema cannot be imported");
    assert!(codes(&error).contains(&"SG-Schema-002"), "{error:?}");

    let imported = r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="https://example.org/ns/i#">
  <xs:import namespace="https://example.org/ns/t#" schemaLocation="types.xsd"/>
  <xs:element name="batch">
    <xs:complexType>
      <xs:sequence>
        <xs:element name="grain" type="Grain"/>
      </xs:sequence>
    </xs:complexType>
  </xs:element>
</xs:schema>
"#;
    let imported_model = TempModel::with_files(&[
        ("schemas/imported.xsd", imported),
        ("schemas/types.xsd", XSD_TYPES),
    ]);
    let imported_document = imported_model
        .parse("use batch from \"schemas/imported.xsd\"\n")
        .expect("the imported schema imports");
    let batch_module = imported_document
        .vocabulary
        .module("batch")
        .expect("the module is loaded");
    assert!(
        batch_module.class("grain").is_some(),
        "the imported complex type is derived: {:?}",
        batch_module.classes.keys().collect::<Vec<_>>()
    );
}

#[test]
fn an_xml_schema_substitution_group_member_is_a_subclass_of_its_head() {
    let schema = r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="https://example.org/ns/sh#">
  <xs:complexType name="ShapeType">
    <xs:sequence><xs:element name="color" type="xs:string"/></xs:sequence>
  </xs:complexType>
  <xs:complexType name="CircleType">
    <xs:sequence><xs:element name="radius" type="xs:decimal"/></xs:sequence>
  </xs:complexType>
  <xs:element name="shape" type="ShapeType" abstract="true"/>
  <xs:element name="circle" type="CircleType" substitutionGroup="shape"/>
  <xs:element name="drawing">
    <xs:complexType>
      <xs:sequence>
        <xs:element ref="shape" maxOccurs="unbounded"/>
      </xs:sequence>
    </xs:complexType>
  </xs:element>
</xs:schema>
"#;
    let model = TempModel::with_files(&[("schemas/shapes.xsd", schema)]);
    let document = model
        .parse("use shape from \"schemas/shapes.xsd\"\n")
        .expect("the schema imports");
    let module = document
        .vocabulary
        .module("shape")
        .expect("the module is loaded");
    let shape = module
        .class("shape")
        .expect("the head element class is derived");
    assert!(shape.is_abstract);
    let circle = module
        .class("circle")
        .expect("the member element class is derived");
    assert_eq!(circle.parent.as_deref(), Some("shape"));
    assert!(
        module.vocabulary_is_subtype("shape.circle", "shape.shape"),
        "the substitution group member is a subtype of its head"
    );
    assert!(circle.slots.contains_key("radius"));
    assert!(circle.slots.contains_key("color"));
    assert!(
        circle
            .annotations
            .iter()
            .any(|annotation| annotation.contains("substitution group")),
        "{:?}",
        circle.annotations
    );
    let drawing = module
        .class("drawing")
        .expect("the drawing class is derived");
    assert_eq!(drawing.slots["shape"].type_name.as_deref(), Some("shape"));
    assert!(
        drawing
            .annotations
            .iter()
            .any(|annotation| annotation.contains("substitution group members: circle")),
        "{:?}",
        drawing.annotations
    );

    model
        .parse(
            "use shape from \"schemas/shapes.xsd\"\n\n{\ntype: shape.drawing\nid: d1\n\nshape {\ntype: shape.circle\nid: c1\nradius: 2.5\ncolor: red\n}\n}\n",
        )
        .expect("a substitution member fills the head slot");
    let wrong = model.parse_recovering(
        "use shape from \"schemas/shapes.xsd\"\n\n{\ntype: shape.drawing\nid: d1\n\nshape {\ntype: shape.drawing\nid: d2\n}\n}\n",
    );
    assert!(
        wrong
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SG-Type-001"),
        "{:?}",
        wrong.diagnostics
    );
}

trait VocabularyTestExt {
    fn vocabulary_is_subtype(&self, subtype: &str, supertype: &str) -> bool;
}

impl VocabularyTestExt for selagraph::lml::ModuleSchema {
    fn vocabulary_is_subtype(&self, subtype: &str, supertype: &str) -> bool {
        let vocabulary = selagraph::lml::Vocabulary {
            modules: std::iter::once((self.name.clone(), self.clone())).collect(),
        };
        vocabulary.is_subtype(subtype, supertype)
    }
}

#[test]
fn an_xml_schema_content_model_and_simple_content_edges_are_derived() {
    let schema = r#"<?xml version="1.0" encoding="UTF-8"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="https://example.org/ns/c#">
  <xs:complexType name="ContentModel">
    <xs:sequence minOccurs="0" maxOccurs="unbounded">
      <xs:element name="item" type="xs:string"/>
    </xs:sequence>
    <xs:choice maxOccurs="unbounded">
      <xs:element name="stringValue" type="xs:string"/>
      <xs:element name="numberValue" type="xs:decimal"/>
    </xs:choice>
    <xs:all>
      <xs:element name="a" type="xs:string" minOccurs="0"/>
      <xs:element name="b" type="xs:string"/>
    </xs:all>
  </xs:complexType>
  <xs:complexType name="BaseType">
    <xs:sequence><xs:element name="title" type="xs:string"/></xs:sequence>
  </xs:complexType>
  <xs:complexType name="DerivedType">
    <xs:complexContent>
      <xs:extension base="BaseType">
        <xs:sequence><xs:element name="note" type="xs:string" minOccurs="0"/></xs:sequence>
      </xs:extension>
    </xs:complexContent>
  </xs:complexType>
  <xs:complexType name="RestrictedType">
    <xs:complexContent>
      <xs:restriction base="BaseType">
        <xs:sequence><xs:element name="title" type="xs:string"/></xs:sequence>
      </xs:restriction>
    </xs:complexContent>
  </xs:complexType>
  <xs:complexType name="PriceType">
    <xs:simpleContent>
      <xs:extension base="xs:decimal">
        <xs:attribute name="currency" type="xs:string" use="required"/>
      </xs:extension>
    </xs:simpleContent>
  </xs:complexType>
  <xs:complexType name="DiscountedPriceType">
    <xs:simpleContent>
      <xs:extension base="PriceType">
        <xs:attribute name="discount" type="xs:decimal"/>
      </xs:extension>
    </xs:simpleContent>
  </xs:complexType>
  <xs:element name="content" type="ContentModel"/>
  <xs:element name="derived" type="DerivedType"/>
  <xs:element name="restricted" type="RestrictedType"/>
  <xs:element name="price" type="PriceType"/>
  <xs:element name="discounted" type="DiscountedPriceType"/>
</xs:schema>
"#;
    let model = TempModel::with_files(&[("schemas/content.xsd", schema)]);
    let document = model
        .parse("use content from \"schemas/content.xsd\"\n")
        .expect("the schema imports");
    let module = document
        .vocabulary
        .module("content")
        .expect("the module is loaded");
    let content = module
        .class("content")
        .expect("the element class is derived");
    assert!(content.slots["item"].collection);
    assert!(!content.slots["item"].required);
    assert!(content.slots["stringValue"].collection);
    assert!(!content.slots["stringValue"].required);
    assert!(content.slots["numberValue"].collection);
    assert!(!content.slots["a"].required);
    assert!(content.slots["b"].required);
    let content_model = module
        .class("content-model")
        .expect("the content complex type is derived");
    assert!(
        content_model
            .annotations
            .iter()
            .any(|annotation| annotation.contains("choice")),
        "{:?}",
        content_model.annotations
    );

    let derived = module
        .class("derived-type")
        .expect("the extended class is derived");
    assert_eq!(derived.parent.as_deref(), Some("BaseType"));
    assert!(derived.slots.contains_key("title"));
    assert!(derived.slots.contains_key("note"));
    assert!(!derived.slots["note"].required);
    let derived_element = module
        .class("derived")
        .expect("the element class is derived");
    assert_eq!(derived_element.parent.as_deref(), Some("DerivedType"));
    assert!(derived_element.slots.contains_key("title"));
    let restricted = module
        .class("restricted-type")
        .expect("the restricted class is derived");
    assert_eq!(restricted.parent.as_deref(), Some("BaseType"));
    assert!(
        restricted
            .annotations
            .iter()
            .any(|annotation| annotation.contains("restriction")),
        "{:?}",
        restricted.annotations
    );

    let price_type = module
        .class("price-type")
        .expect("the simple content class is derived");
    assert_eq!(
        price_type.slots["value"].type_name.as_deref(),
        Some("Number")
    );
    assert!(price_type.slots["currency"].required);
    let discounted = module
        .class("discounted-price-type")
        .expect("the simple content extension class is derived");
    assert_eq!(discounted.parent.as_deref(), Some("PriceType"));
    assert!(discounted.slots.contains_key("value"));
    assert!(discounted.slots.contains_key("currency"));
    assert!(discounted.slots.contains_key("discount"));
}

// ---------------------------------------------------------------------------
// Top-level instances, model versions and migration ordering
// ---------------------------------------------------------------------------

const TOP_LEVEL_INSTANCES_MODEL: &str = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class Variety {
    attribute name, String
    attribute rank, Number derive: "2"
  }
}

instances {
  Variety "indica" {
    name = "indica"
  }
  m.variety "japonica" {
    name = "japonica"
  }
}

instance m.variety "basmati" {
  name = "basmati"
}
"#;

#[test]
fn top_level_lml_instances_are_projected_onto_their_classes() {
    let model = TempModel::new(TOP_LEVEL_INSTANCES_MODEL);
    let document = model
        .parse("use m from \"models/m.selm\"\n")
        .expect("the model imports");
    let vocabulary = &document.vocabulary;
    let variety = vocabulary.class("m.variety").expect("the class is loaded");
    assert!(variety.instances.contains_key("indica"));
    assert!(variety.instances.contains_key("japonica"));
    assert!(variety.instances.contains_key("basmati"));

    let instance =
        eval::evaluate_expression(&document, "model.instance(\"m.variety\", \"indica\")")
            .expect("the top-level named instance reads");
    let Value::Node(node) = instance else {
        panic!("expected a node, got {instance:?}");
    };
    assert_eq!(node.type_value, "m.variety");
    assert_eq!(node.slots.get("name"), Some(&Value::Text("indica".into())));
    let rank =
        eval::evaluate_expression(&document, "model.instance(\"m.variety\", \"basmati\").rank")
            .expect("a derived slot of a top-level instance reads");
    assert_eq!(rank, Value::Number(2.0));
    let names = eval::evaluate_expression(&document, "model.instances(\"m.variety\")")
        .expect("model.instances lists the names");
    assert_eq!(
        names,
        Value::List(vec![
            Value::Text("basmati".into()),
            Value::Text("indica".into()),
            Value::Text("japonica".into()),
        ])
    );
    let described = eval::evaluate_expression(&document, "model.describe(\"m.variety\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    let Some(Value::Map(instances)) = description.get("instances") else {
        panic!("the description carries instances");
    };
    assert!(instances.contains_key("indica"));
    assert!(instances.contains_key("japonica"));
    assert!(instances.contains_key("basmati"));
}

const MIGRATION_MODEL: &str = r#"lml "1.0"

namespace m {
  prefix m
  uri "https://example.org/ns/m#"
}

models M {
  class ItemV1 {
    attribute name, String
  }
  class ItemV2 {
    attribute name, String
    attribute doubled, Number
  }
  class ItemV3 {
    attribute name, String
    attribute doubled, Number
    attribute quadrupled, Number
  }
}

transform two-to-three {
  from: m.item-v2
  to: m.item-v3
  from-version: "2.0"
  to-version: "3.0"
  name: name
  doubled: doubled
  quadrupled: doubled * 2
}

transform one-to-two {
  from: m.item-v1
  to: m.item-v2
  from-version: "1.0"
  to-version: "2.0"
  name: name
  doubled: 2
}
"#;

#[test]
fn migration_transforms_apply_in_version_order() {
    let model = TempModel::new(MIGRATION_MODEL);
    let document = model
        .parse(
            "use m from \"models/m.selm\" version: \"1.0\"\n\n{\ntype: m.item-v1\nid: i1\nname: Rice\n}\n",
        )
        .expect("the document parses");
    let chain = transform::migration_chain(&document.vocabulary, "m", "1.0", "3.0")
        .expect("the chain resolves");
    let names: Vec<&str> = chain
        .iter()
        .map(|transform| transform.name.as_str())
        .collect();
    assert_eq!(names, vec!["one-to-two", "two-to-three"]);

    let migrated = transform::migrate(&document, "3.0").expect("the document migrates");
    let node = migrated
        .root
        .content
        .iter()
        .find_map(|value| match value {
            Value::Node(node) if node.type_value == "m.item-v3" => Some(node),
            _ => None,
        })
        .expect("the migrated node is in the graph");
    assert_eq!(node.type_value, "m.item-v3");
    assert_eq!(node.slots.get("name"), Some(&Value::Text("Rice".into())));
    assert_eq!(node.slots.get("doubled"), Some(&Value::Number(2.0)));
    assert_eq!(node.slots.get("quadrupled"), Some(&Value::Number(4.0)));

    let gap = transform::migrate(&document, "4.0").expect_err("no migration reaches 4.0");
    assert!(codes(&gap).contains(&"SG-Model-006"), "{gap:?}");

    let unchanged =
        transform::migrate(&document, "1.0").expect("migrating to the current version is a no-op");
    assert!(unchanged.root.content.iter().any(|value| matches!(
        value,
        Value::Node(node) if node.type_value == "m.item-v1"
    )));
}

// ---------------------------------------------------------------------------
// Schema import: RELAX NG, EXPRESS, UML/XMI and the remaining JSON Schema
// keywords
// ---------------------------------------------------------------------------

const RNG_SAMPLE: &str = r#"<grammar xmlns="http://relaxng.org/ns/structure/1.0" datatypeLibrary="http://www.w3.org/2001/XMLSchema-datatypes">
  <start>
    <ref name="sample"/>
  </start>
  <define name="sample">
    <element name="sample">
      <attribute name="code"><text/></attribute>
      <element name="mass"><data type="decimal"/></element>
      <optional><element name="moisture"><data type="decimal"/></element></optional>
      <zeroOrMore><ref name="grain"/></zeroOrMore>
      <choice><element name="note"><text/></element></choice>
    </element>
  </define>
  <define name="grain">
    <element name="grain">
      <attribute name="variety"><text/></attribute>
    </element>
  </define>
</grammar>
"#;

const RNC_SAMPLE: &str = r#"start = sample
sample = element sample {
  attribute code { text },
  element mass { xsd:decimal },
  element moisture { xsd:decimal }?,
  element grain { attribute variety { text } }*,
  element note { text }?
}
"#;

#[test]
fn a_relax_ng_xml_schema_is_imported_as_a_model() {
    let model = TempModel::with_files(&[("schemas/sample.rng", RNG_SAMPLE)]);
    let document = model
        .parse("use sample from \"schemas/sample.rng\"\n")
        .expect("the RELAX NG schema imports");
    let module = document
        .vocabulary
        .module("sample")
        .expect("the module is loaded");
    let sample = module.class("sample").expect("the root class is derived");
    assert!(sample.slots["code"].required);
    assert_eq!(sample.slots["code"].type_name.as_deref(), Some("String"));
    assert_eq!(sample.slots["mass"].type_name.as_deref(), Some("Number"));
    assert!(sample.slots["mass"].required);
    assert!(!sample.slots["moisture"].required);
    assert_eq!(
        sample.slots["moisture"].type_name.as_deref(),
        Some("Number")
    );
    assert!(sample.slots["grain"].collection);
    assert!(!sample.slots["grain"].required);
    assert_eq!(sample.slots["grain"].type_name.as_deref(), Some("grain"));
    assert!(sample
        .annotations
        .iter()
        .any(|annotation| annotation.contains("choice")));
    let grain = module.class("grain").expect("the grain class is derived");
    assert!(grain.slots["variety"].required);

    let described = eval::evaluate_expression(&document, "model.describe(\"sample.sample\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    assert!(matches!(
        description.get("annotations"),
        Some(Value::List(_))
    ));
    let Value::Map(details) = description.get("slot-details").expect("slot-details") else {
        panic!("expected slot-details");
    };
    let Value::Map(grain_detail) = details.get("grain").expect("grain detail") else {
        panic!("expected grain detail");
    };
    assert_eq!(grain_detail.get("collection"), Some(&Value::Boolean(true)));
}

#[test]
fn a_relax_ng_compact_schema_derives_the_same_model() {
    let rng = TempModel::with_files(&[("schemas/sample.rng", RNG_SAMPLE)]);
    let rnc = TempModel::with_files(&[("schemas/sample.rnc", RNC_SAMPLE)]);
    let from_rng = rng
        .parse("use sample from \"schemas/sample.rng\"\n")
        .expect("the RNG schema imports");
    let from_rnc = rnc
        .parse("use sample from \"schemas/sample.rnc\"\n")
        .expect("the RNC schema imports");
    let rng_module = from_rng.vocabulary.module("sample").expect("rng module");
    let rnc_module = from_rnc.vocabulary.module("sample").expect("rnc module");
    let rng_sample = rng_module.class("sample").expect("rng sample");
    let rnc_sample = rnc_module.class("sample").expect("rnc sample");
    assert_eq!(
        rng_sample
            .slots
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        rnc_sample
            .slots
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        rnc_sample.slots["mass"].type_name.as_deref(),
        Some("Number")
    );
    assert!(!rnc_sample.slots["moisture"].required);
    assert!(rnc_sample.slots["grain"].collection);
}

#[test]
fn an_express_schema_is_imported_as_a_model() {
    let schema = r#"SCHEMA paddy;
TYPE quantity = REAL;
END_TYPE;
TYPE colour = ENUMERATION OF (red, green);
END_TYPE;
TYPE choice = SELECT (paddy, quantity);
END_TYPE;
ENTITY paddy;
  code : STRING;
  mass : quantity;
  moisture : OPTIONAL REAL;
  tags : LIST [0:?] OF STRING;
  colour : colour;
  pick : choice;
END_ENTITY;
ENTITY grain
  SUBTYPE OF (paddy);
  variety : STRING;
END_ENTITY;
END_SCHEMA;
"#;
    let model = TempModel::with_files(&[("schemas/sample.exp", schema)]);
    let document = model
        .parse("use sample from \"schemas/sample.exp\"\n")
        .expect("the EXPRESS schema imports");
    let module = document
        .vocabulary
        .module("sample")
        .expect("the module is loaded");
    let paddy = module.class("paddy").expect("the entity class is derived");
    assert!(paddy.slots["code"].required);
    assert_eq!(paddy.slots["mass"].type_name.as_deref(), Some("Number"));
    assert!(!paddy.slots["moisture"].required);
    assert!(paddy.slots["tags"].collection);
    assert!(!paddy.slots["tags"].required);
    assert_eq!(paddy.slots["colour"].type_name.as_deref(), Some("colour"));
    assert_eq!(paddy.slots["colour"].values, vec!["red", "green"]);
    assert!(paddy
        .annotations
        .iter()
        .any(|annotation| annotation.contains("SELECT")));
    let grain = module.class("grain").expect("the subtype class is derived");
    assert_eq!(grain.parent.as_deref(), Some("paddy"));
    assert!(grain.slots["variety"].required);
    let colour = module.enums.get("colour").expect("the enum is derived");
    assert_eq!(
        colour
            .values
            .iter()
            .map(|value| value.name.as_str())
            .collect::<Vec<_>>(),
        vec!["red", "green"]
    );
    let described = eval::evaluate_expression(&document, "model.describe(\"sample.colour\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    assert_eq!(
        description.get("values"),
        Some(&Value::List(vec![
            Value::Text("red".to_string()),
            Value::Text("green".to_string())
        ]))
    );
}

#[test]
fn a_uml_xmi_schema_is_imported_as_a_model() {
    let schema = r#"<?xml version="1.0" encoding="UTF-8"?>
<xmi:XMI xmlns:xmi="http://www.omg.org/spec/XMI/20131001" xmlns:uml="http://www.omg.org/spec/UML/20161101">
  <uml:Model xmi:id="model" name="Paddy">
    <packagedElement xmi:type="uml:Class" xmi:id="cls_paddy" name="Paddy">
      <ownedAttribute xmi:type="uml:Property" xmi:id="a_mass" name="mass" type="cls_quantity"/>
      <ownedAttribute xmi:type="uml:Property" xmi:id="a_tags" name="tags" type="uml:PrimitiveTypes::String">
        <lowerValue xmi:type="uml:LiteralInteger" value="0"/>
        <upperValue xmi:type="uml:LiteralUnlimitedNatural" value="*"/>
      </ownedAttribute>
      <ownedOperation name="weigh"/>
    </packagedElement>
    <packagedElement xmi:type="uml:Class" xmi:id="cls_quantity" name="Quantity">
      <ownedAttribute xmi:type="uml:Property" name="value" type="uml:PrimitiveTypes::Real"/>
    </packagedElement>
    <packagedElement xmi:type="uml:Class" xmi:id="cls_grain" name="Grain">
      <generalization general="cls_paddy"/>
      <ownedAttribute name="variety" type="uml:PrimitiveTypes::String"/>
    </packagedElement>
    <packagedElement xmi:type="uml:Enumeration" xmi:id="enum_colour" name="Colour">
      <ownedLiteral name="red"/>
      <ownedLiteral name="green"/>
    </packagedElement>
  </uml:Model>
</xmi:XMI>
"#;
    let model = TempModel::with_files(&[("schemas/sample.xmi", schema)]);
    let document = model
        .parse("use sample from \"schemas/sample.xmi\"\n")
        .expect("the UML/XMI schema imports");
    let module = document
        .vocabulary
        .module("sample")
        .expect("the module is loaded");
    let paddy = module.class("paddy").expect("the class is derived");
    assert_eq!(paddy.slots["mass"].type_name.as_deref(), Some("Quantity"));
    assert!(paddy.slots["mass"].required);
    assert!(paddy.slots["tags"].collection);
    assert!(!paddy.slots["tags"].required);
    assert!(
        paddy
            .annotations
            .iter()
            .any(|annotation| annotation.contains("operation")),
        "{:?}",
        paddy.annotations
    );
    let grain = module.class("grain").expect("the subclass is derived");
    assert_eq!(grain.parent.as_deref(), Some("Paddy"));
    assert_eq!(grain.slots["variety"].type_name.as_deref(), Some("String"));
    let quantity = module
        .class("quantity")
        .expect("the quantity class is derived");
    assert_eq!(quantity.slots["value"].type_name.as_deref(), Some("Number"));
    let colour = module.enums.get("colour").expect("the enum is derived");
    assert_eq!(
        colour
            .values
            .iter()
            .map(|value| value.name.as_str())
            .collect::<Vec<_>>(),
        vec!["red", "green"]
    );
}

#[test]
fn json_schema_dynamic_refs_resolve_and_not_filters_enum_values() {
    let schema = r##"{
  "title": "node",
  "type": "object",
  "$dynamicAnchor": "node",
  "properties": {
    "next": {"$dynamicRef": "#node"},
    "kind": {"type": "string", "enum": ["a", "b", "c"], "not": {"const": "b"}}
  }
}"##;
    let model = TempModel::with_files(&[("schemas/node.schema.json", schema)]);
    let document = model
        .parse("use node from \"schemas/node.schema.json\"\n")
        .expect("the schema imports");
    let module = document.vocabulary.module("node").expect("the module");
    let node = module.class("node").expect("the root class");
    assert_eq!(node.slots["next"].type_name.as_deref(), Some("node"));
    assert_eq!(node.slots["kind"].values, vec!["a", "c"]);
    assert!(node
        .annotations
        .iter()
        .any(|annotation| annotation.contains("excludes `b` through `not`")));
    assert!(!node
        .annotations
        .iter()
        .any(|annotation| annotation.contains("$dynamicRef")));
}

#[test]
fn json_schema_additional_properties_false_closes_the_derived_class() {
    let schema = r#"{
  "title": "closed",
  "type": "object",
  "properties": {"name": {"type": "string"}},
  "additionalProperties": false
}"#;
    let model = TempModel::with_files(&[("schemas/closed.schema.json", schema)]);
    let valid = model
        .parse("use closed from \"schemas/closed.schema.json\"\n\n{\ntype: closed.closed\nname: ok\n}\n")
        .expect("the declared slot is admitted");
    let module = valid.vocabulary.module("closed").expect("the module");
    let class = module.class("closed").expect("the class");
    assert!(class.closed);
    assert!(class
        .annotations
        .iter()
        .any(|annotation| annotation == "`additionalProperties: false` has no LML equivalent"));

    let error = model
        .parse("use closed from \"schemas/closed.schema.json\"\n\n{\ntype: closed.closed\nname: ok\nextra: no\n}\n")
        .expect_err("an undeclared property is rejected");
    assert!(codes(&error).contains(&"SG-Unresolved-002"), "{error:?}");
    assert!(
        error
            .iter()
            .any(|diagnostic| diagnostic.slot.as_deref() == Some("extra")),
        "{error:?}"
    );
}

#[test]
fn json_schema_remaining_keywords_are_recorded_as_annotations() {
    let schema = r#"{
  "title": "demo",
  "type": "object",
  "properties": {
    "labels": {
      "type": "object",
      "patternProperties": {"^[a-z]+$": {"type": "string"}}
    },
    "list": {"type": "array", "items": {"type": "string"}, "contains": {"const": "x"}},
    "kind": {"type": "string"}
  },
  "propertyNames": {"pattern": "^[a-z]+$"},
  "dependentRequired": {"kind": ["labels"]}
}"#;
    let model = TempModel::with_files(&[("schemas/demo.schema.json", schema)]);
    let document = model
        .parse("use demo from \"schemas/demo.schema.json\"\n")
        .expect("the schema imports");
    let module = document.vocabulary.module("demo").expect("the module");
    let demo = module.class("demo").expect("the class");
    assert!(demo
        .annotations
        .iter()
        .any(|annotation| annotation.contains("propertyNames")));
    assert!(demo
        .annotations
        .iter()
        .any(|annotation| annotation.contains("dependentRequired")));
    let labels = module
        .class("demo-labels")
        .expect("the inline object class");
    assert!(labels
        .annotations
        .iter()
        .any(|annotation| annotation.contains("patternProperties")));
    assert!(demo
        .annotations
        .iter()
        .any(|annotation| annotation.contains("contains")));

    let described = eval::evaluate_expression(&document, "model.describe(\"demo.demo\")")
        .expect("model.describe evaluates");
    let Value::Map(description) = described else {
        panic!("expected a map");
    };
    let Some(Value::List(annotations)) = description.get("annotations") else {
        panic!("the description carries annotations");
    };
    assert!(annotations.iter().any(
        |annotation| matches!(annotation, Value::Text(text) if text.contains("propertyNames"))
    ));
}

#[test]
fn json_schema_recursive_ref_resolves_to_the_root_class() {
    let schema = r##"{
  "title": "node",
  "type": "object",
  "$recursiveAnchor": true,
  "properties": {
    "child": {"$recursiveRef": "#"},
    "label": {"type": "string"}
  }
}"##;
    let model = TempModel::with_files(&[("schemas/node.schema.json", schema)]);
    let document = model
        .parse("use node from \"schemas/node.schema.json\"\n")
        .expect("the schema imports");
    let module = document.vocabulary.module("node").expect("the module");
    let node = module.class("node").expect("the root class");
    assert_eq!(node.slots["child"].type_name.as_deref(), Some("node"));
    assert!(node
        .annotations
        .iter()
        .all(|annotation| !annotation.contains("$recursiveRef")));
}
